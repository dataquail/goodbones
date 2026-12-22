#!/usr/bin/env node
// Both `architecture` bins over one repository, compared (epic #162; CI's `engines-agree`).
// The `--json` of `check`, `conformance` and `campaigns status` must be equal as JSON values, and
// the text of `check`, `conformance`, `coverage` and `explain` byte for byte, each with the same
// exit code and stderr. So must the documents `goodbones-browser build` and `architecture browse
// build` write for the page, with what each prints.
//
// Two bins that fail alike do not agree: each output must also be the report it claims to be, from
// a process that ended by itself with an exit code the command may have. Over this repository,
// whose policy holds, that is 0; over another, 1 too, which is what findings are.
//
//   pnpm run build:packages && cargo build -p goodbones-cli
//   pnpm run parity:bins
//   node scripts/rust-parity/diff-bins.mjs [repo] [root...]
//
// With no repo, this repository. `GOODBONES_BIN` names the Rust bin; without it, the newer of the
// release and the debug build.

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual } from "node:util";

const self = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const [repoArgument, ...roots] = process.argv.slice(2);
const repo = path.resolve(repoArgument ?? self);
const out = path.join(self, "target/parity");
const SHOWN = 10;

const fail = (message) => {
  console.error(message);
  process.exit(2);
};

const built = ["target/release/architecture", "target/debug/architecture"]
  .map((file) => path.join(self, file))
  .filter((file) => existsSync(file))
  .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs);

const tsBin = path.join(self, "packages/cli/build/esm/main.js");
const browserBin = path.join(self, "packages/browser/build/esm/main.js");
const page = path.join(self, "packages/browser/build/site");
const rustBin =
  process.env.GOODBONES_BIN === undefined
    ? built[0]
    : path.resolve(self, process.env.GOODBONES_BIN);

for (const file of [tsBin, browserBin, page]) {
  if (!existsSync(file)) fail(`${file} is missing: pnpm run build:packages`);
}

if (rustBin === undefined || !existsSync(rustBin)) {
  fail(`${rustBin ?? "the Rust bin"} is missing: cargo build -p goodbones-cli`);
}

console.log(`typescript  ${path.relative(self, tsBin)}`);
console.log(`rust        ${path.relative(self, rustBin)}`);

// One clock for every run, so a campaign does not turn stale between the two.
const env = {
  ...process.env,
  ARCHITECTURE_NOW: process.env.ARCHITECTURE_NOW ?? new Date().toISOString(),
};

const run = (bin, args) => {
  const [command, argv] = bin.endsWith(".js") ? [process.execPath, [bin, ...args]] : [bin, args];
  const { status, signal, error, stdout, stderr } = spawnSync(command, argv, {
    cwd: repo,
    env,
    encoding: "utf8",
    maxBuffer: 1 << 30,
  });

  return { status, signal, error, stdout: stdout ?? "", stderr: stderr ?? "" };
};

const jsonOf = (text) => {
  try {
    return JSON.parse(text);
  } catch {
    return undefined;
  }
};

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

// The paths two JSON values differ at, as `$.violations[3].line`.
const differencesOf = (ts, rust, at = "$") => {
  if (isDeepStrictEqual(ts, rust)) return [];

  if (Array.isArray(ts) && Array.isArray(rust)) {
    const length = Math.max(ts.length, rust.length);

    return Array.from({ length }, (_, index) =>
      differencesOf(ts[index], rust[index], `${at}[${index}]`),
    ).flat();
  }

  if (isObject(ts) && isObject(rust)) {
    return [...new Set([...Object.keys(ts), ...Object.keys(rust)])].flatMap((key) =>
      differencesOf(ts[key], rust[key], `${at}.${key}`),
    );
  }

  const brief = (value) => (JSON.stringify(value) ?? "nothing").slice(0, 120);

  return [`${at}: ${brief(ts)} / ${brief(rust)}`];
};

const lineDifferencesOf = (ts, rust) => {
  const [left, right] = [ts.split("\n"), rust.split("\n")];
  const at = left.findIndex((line, index) => line !== right[index]);
  const line = at === -1 ? left.length : at;

  return [
    `line ${line + 1}: ${JSON.stringify(left[line] ?? null)} / ${JSON.stringify(right[line] ?? null)}`,
  ];
};

const codes = repo === self ? [0] : [0, 1];

// What is wrong with one bin's answer on its own.
const faultsOf = (name, result, json, shape) => {
  if (result.error !== undefined) return [`${name} did not run: ${result.error.message}`];
  if (result.signal !== null) return [`${name} was killed by ${result.signal}`];

  const faults = [];

  if (!codes.includes(result.status)) {
    faults.push(`${name} exited ${result.status}, not ${codes.join(" or ")}`);
  }

  const value = json ? jsonOf(result.stdout) : result.stdout;

  if (value === undefined || !shape(value)) {
    faults.push(`${name} did not print the report: ${JSON.stringify(result.stdout.slice(0, 120))}`);
  }

  return faults;
};

let failed = 0;

const compare = (args, json, shape) =>
  compareAnswers(args.join(" "), run(tsBin, args), run(rustBin, args), json, shape);

const compareAnswers = (label, ts, rust, json, shape) => {
  const problems = [
    ...faultsOf("typescript", ts, json, shape),
    ...faultsOf("rust", rust, json, shape),
  ];

  if (ts.status !== rust.status) problems.push(`exit ${ts.status} / ${rust.status}`);

  const [left, right] = json ? [jsonOf(ts.stdout), jsonOf(rust.stdout)] : [ts.stdout, rust.stdout];

  if (!isDeepStrictEqual(left, right)) {
    const at = json ? differencesOf(left, right) : lineDifferencesOf(left, right);
    problems.push(...at.slice(0, SHOWN));
    if (at.length > SHOWN) problems.push(`and ${at.length - SHOWN} more`);
  }

  if (ts.stderr !== rust.stderr) {
    problems.push(`stderr: ${JSON.stringify(ts.stderr)} / ${JSON.stringify(rust.stderr)}`);
  }

  console.log(`${problems.length === 0 ? "same     " : "DIFFERENT"}  ${label}`);

  if (problems.length > 0) {
    failed += 1;
    const file = path.join(out, label.replaceAll(/[^\w.-]+/gu, "_"));
    mkdirSync(out, { recursive: true });

    for (const [name, result] of Object.entries({ ts, rust })) {
      writeFileSync(`${file}.${name}.stdout`, result.stdout);
      writeFileSync(`${file}.${name}.stderr`, result.stderr);
    }

    for (const problem of problems) console.log(`  ${problem}`);
    console.log(`  typescript / rust; whole outputs in ${path.relative(self, file)}.*`);
  }

  return left;
};

rmSync(out, { recursive: true, force: true });

const checked = compare(
  ["check", "--json", ...roots],
  true,
  (value) =>
    value?.files > 0 &&
    Array.isArray(value.violations) &&
    isObject(value.coverage) &&
    "ok" in value,
);
compare(
  ["conformance", "--json", ...roots],
  true,
  (value) => value?.files > 0 && isObject(value.coverage) && "residue" in value,
);
compare(["check", ...roots], false, (text) => /^\d+ files, \d+ violations/mu.test(text));
compare(["conformance", ...roots], false, (text) => /^cycles: \d+$/mu.test(text));
compare(["coverage", ...roots], false, (text) => /^ +imports +\d+\/\d+/mu.test(text));

// Over another repository, only where it runs a campaign.
if (repo === self || Object.keys(checked?.campaigns ?? {}).length > 0) {
  compare(
    ["campaigns", "status", "--json"],
    true,
    (value) => isObject(value) && Object.keys(value).length > 0,
  );
}

// A file of each kind of finding, the campaigns' ledgered hits among them.
const kinds = new Map((checked?.violations ?? []).map((one) => [one.kind, one.file]));
const explained = new Set(kinds.values());

if (repo === self) explained.add("packages/core/src/core/imports.ts");

for (const file of explained) {
  compare(["explain", file, ...roots], false, (text) => text.includes(file));
}

// The page's three documents, each bin writing the whole site to the same place in turn.
const site = path.join(out, "site");
const exported = (bin, args) => {
  const result = run(bin, [...args, "--out", site, ...(roots.length > 0 ? roots : ["packages"])]);
  const read = (name) => {
    const file = path.join(site, "__goodbones", `${name}.json`);

    return existsSync(file) ? readFileSync(file, "utf8") : "";
  };
  const documents = Object.fromEntries(
    ["atlas", "campaigns", "status"].map((name) => [name, read(name)]),
  );
  rmSync(site, { recursive: true, force: true });

  return { result, documents };
};
const tsSite = exported(browserBin, ["build"]);
const rustSite = exported(rustBin, ["browse", "build", "--page", page]);

compareAnswers("browse build", tsSite.result, rustSite.result, false, (text) =>
  /^wrote .+: \d+ files, \d+ campaigns/u.test(text),
);

for (const [name, shape] of Object.entries({
  atlas: (value) => value?.version === 1 && value.files?.length > 0 && value.edges?.length > 0,
  campaigns: (value) => value?.version === 1 && Array.isArray(value.campaigns),
  status: (value) => value?.live === false,
})) {
  const answer = ({ result, documents }) => ({ ...result, stdout: documents[name] });
  compareAnswers(`browse build ${name}.json`, answer(tsSite), answer(rustSite), true, shape);
}

console.log(failed === 0 ? "The engines agree." : `The engines differ on ${failed}.`);
process.exit(failed === 0 ? 0 : 1);
