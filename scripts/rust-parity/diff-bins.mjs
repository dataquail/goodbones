#!/usr/bin/env node
// Dev-only (epic #162, #169): both `architecture` bins over one repository, compared. `check
// --json` and `conformance --json` must be equal as JSON values, and `coverage` (which has no
// `--json`) byte for byte, each with the same exit code and stderr.
//
//   pnpm run build:packages && cargo build --release -p goodbones-cli
//   node scripts/rust-parity/diff-bins.mjs [repo] [root...]
//
// With no repo, this repository. Its manifest has a `campaigns` key the Rust bin refuses until
// #172, so both bins read a copy with `campaigns` and `ledger` taken out, written beside the
// original (its `include`s resolve as they do there) and deleted afterwards.

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { isDeepStrictEqual } from "node:util";
import { fileURLToPath } from "node:url";

const self = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const { parse, stringify } = await import(
  path.join(self, "packages/core/node_modules/yaml/dist/index.js")
);

const [repoArgument, ...roots] = process.argv.slice(2);
const repo = path.resolve(repoArgument ?? self);
const tsBin = path.join(self, "packages/cli/build/esm/main.js");
const release = path.join(self, "target/release/architecture");
const rustBin = existsSync(release) ? release : path.join(self, "target/debug/architecture");

const CAMPAIGN_KEYS = ["campaigns", "ledger"];
const original = ["architecture.yaml", "architecture.yml", "architecture.json"]
  .map((name) => path.join(repo, name))
  .find((one) => existsSync(one));

if (original === undefined) {
  console.error(`no data manifest in ${repo}`);
  process.exit(2);
}

const manifest = parse(readFileSync(original, "utf8"), { merge: true });
const stripped = CAMPAIGN_KEYS.filter((key) => key in manifest);
let config;

if (stripped.length > 0) {
  for (const key of stripped) delete manifest[key];
  config = path.join(path.dirname(original), ".architecture-parity.yaml");
  writeFileSync(config, stringify(manifest));
}

const run = (bin, args) => {
  const command = bin.endsWith(".js") ? process.execPath : bin;
  const argv = bin.endsWith(".js") ? [bin, ...args] : args;
  const result = spawnSync(command, argv, {
    cwd: repo,
    encoding: "utf8",
    maxBuffer: 1 << 30,
    env: {
      ...process.env,
      ...(config === undefined ? {} : { ARCHITECTURE_CONFIG: path.relative(repo, config) }),
    },
  });

  return { status: result.status, stdout: result.stdout, stderr: result.stderr };
};

const CASES = [
  { args: ["check", "--json", ...roots], json: true },
  { args: ["conformance", "--json", ...roots], json: true },
  { args: ["coverage", ...roots], json: false },
];

let failed = 0;

try {
  if (stripped.length > 0) {
    console.log(`(${path.basename(original)} read without ${stripped.join(", ")})`);
  }

  for (const { args, json } of CASES) {
    const ts = run(tsBin, args);
    const rust = run(rustBin, args);
    const same = json
      ? isDeepStrictEqual(JSON.parse(ts.stdout || "null"), JSON.parse(rust.stdout || "null"))
      : ts.stdout === rust.stdout;
    const ok = same && ts.status === rust.status && ts.stderr === rust.stderr;
    console.log(`${ok ? "same" : "DIFFERENT"}  ${args.join(" ")}  (exit ${ts.status})`);

    if (!ok) {
      failed += 1;
      const at = path.join(self, "target", `parity-${args[0]}`);
      writeFileSync(`${at}.ts.out`, ts.stdout);
      writeFileSync(`${at}.rust.out`, rust.stdout);
      console.log(`  exit ${ts.status} / ${rust.status}; stdout in ${at}.{ts,rust}.out`);

      if (ts.stderr !== rust.stderr) console.log(`  stderr:\n${ts.stderr}\n  ---\n${rust.stderr}`);
    }
  }
} finally {
  if (config !== undefined) rmSync(config, { force: true });
}

process.exit(failed === 0 ? 0 : 1);
