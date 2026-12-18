#!/usr/bin/env node
// Dev-only (epic #162, #169): both `architecture` bins over one repository, compared. `check
// --json` and `conformance --json` must be equal as JSON values, and the text of both, of
// `coverage` and of `explain` byte for byte, each with the same exit code and stderr.
//
//   pnpm run build:packages && cargo build --release -p goodbones-cli
//   node scripts/rust-parity/diff-bins.mjs [repo] [root...]
//
// With no repo, this repository.

import { spawnSync } from "node:child_process";
import { existsSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { isDeepStrictEqual } from "node:util";
import { fileURLToPath } from "node:url";

const self = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const [repoArgument, ...roots] = process.argv.slice(2);
const repo = path.resolve(repoArgument ?? self);
const tsBin = path.join(self, "packages/cli/build/esm/main.js");
const release = path.join(self, "target/release/architecture");
const rustBin = existsSync(release) ? release : path.join(self, "target/debug/architecture");

const run = (bin, args) => {
  const command = bin.endsWith(".js") ? process.execPath : bin;
  const argv = bin.endsWith(".js") ? [bin, ...args] : args;
  const result = spawnSync(command, argv, { cwd: repo, encoding: "utf8", maxBuffer: 1 << 30 });

  return { status: result.status, stdout: result.stdout, stderr: result.stderr };
};

const jsonOf = (text) => {
  try {
    return JSON.parse(text || "null");
  } catch {
    return text;
  }
};

let failed = 0;

const compare = (args, json) => {
  const ts = run(tsBin, args);
  const rust = run(rustBin, args);
  const same = json
    ? isDeepStrictEqual(jsonOf(ts.stdout), jsonOf(rust.stdout))
    : ts.stdout === rust.stdout;
  const ok = same && ts.status === rust.status && ts.stderr === rust.stderr;
  console.log(`${ok ? "same" : "DIFFERENT"}  ${args.join(" ")}  (exit ${ts.status})`);

  if (!ok) {
    failed += 1;
    const at = path.join(self, "target", `parity-${args[0]}${json ? "-json" : ""}`);
    writeFileSync(`${at}.ts.out`, ts.stdout);
    writeFileSync(`${at}.rust.out`, rust.stdout);
    console.log(`  exit ${ts.status} / ${rust.status}; stdout in ${at}.{ts,rust}.out`);

    if (ts.stderr !== rust.stderr) console.log(`  stderr:\n${ts.stderr}\n  ---\n${rust.stderr}`);
  }

  return ts;
};

const checked = compare(["check", "--json", ...roots], true);
compare(["conformance", "--json", ...roots], true);
compare(["check", ...roots], false);
compare(["conformance", ...roots], false);
compare(["coverage", ...roots], false);

// One file of each kind of finding, the campaigns' ledgered hits among them.
const violations = jsonOf(checked.stdout)?.violations ?? [];
const kinds = new Map(violations.map((one) => [one.kind, one.file]));
for (const file of new Set(kinds.values())) compare(["explain", file, ...roots], false);

process.exit(failed === 0 ? 0 : 1);
