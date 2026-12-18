#!/usr/bin/env node
// Dev-only (epic #162, Decision 1): dumps what the TypeScript pack reads and resolves for every
// source file of a repository, so the Rust pack (`crates/goodbones-typescript`) can be compared
// with it file by file. Nothing here is published, and nothing under `packages/*/src` changes.
//
//   node scripts/rust-parity/ts-pack-dump.mjs <root> [--within <dir>]… [--widen <.ext>]… [--scopes <json>] [--out <file>]
//                                         [--root-as <text>]
//
// `--root-as` writes the header's root as given (a committed dump names no machine's path).
// `--widen` walks an extension the pack does not claim, as a campaign's `scope.extensions` does.
// The scopes are the root manifest's `resolve.scopes` unless `--scopes` names them. The first
// line of the dump is `{ root, scopes }`; every other line is one file: `facts`, the text
// `architecture facts --json` prints for it, and `resolutions`, one per specifier, each
// `{ specifier, target }` or `{ specifier, unresolved }` (the detail).
//
// Needs the packages built (`pnpm run build:packages`): it loads `build/esm`, as the bin does.

import { readFileSync, realpathSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const packages = path.resolve(here, "../../packages");
const core = await import(path.join(packages, "core/build/esm/index.js"));
const pack = await import(path.join(packages, "typescript/build/esm/index.js"));

const usage = () => {
  process.stderr.write(
    "usage: ts-pack-dump.mjs <root> [--within <dir>]… [--widen <.ext>]… [--scopes <json>] [--out <file>] [--root-as <text>]\n",
  );
  process.exit(2);
};

const args = process.argv.slice(2);
let root;
const within = [];
const widened = [];
let scopesArg;
let out;
let rootAs;

for (let at = 0; at < args.length; at += 1) {
  const arg = args[at];
  const next = () => args[++at] ?? usage();

  if (arg === "--within") within.push(next());
  else if (arg === "--widen") widened.push(next());
  else if (arg === "--scopes") scopesArg = next();
  else if (arg === "--out") out = next();
  else if (arg === "--root-as") rootAs = next();
  else if (root === undefined) root = arg;
  else usage();
}

if (root === undefined) usage();
const repoRoot = realpathSync(path.resolve(root));

const scopesOf = async () => {
  if (scopesArg !== undefined) return JSON.parse(scopesArg);
  const { manifest } = await core.readManifestFile(core.findManifestFile(repoRoot));

  return manifest.resolve?.scopes ?? [];
};

const scopes = (await scopesOf()).filter((scope) => scope.language === pack.TYPESCRIPT);
const language = pack.typescriptLanguage();
const resolvers = scopes.map((scope) => {
  const made = language.makeResolver(repoRoot, scope);

  if (made._tag === "Failure") throw new Error(made.failure.message);

  return { matches: new RegExp(scope.files), resolver: made.success };
});

const resolutionOf = (file, specifier) => {
  const found = resolvers.find(({ matches }) => matches.test(file));

  if (found === undefined) {
    return {
      specifier,
      unresolved: "no resolve scope in the architecture config matches this file",
    };
  }
  const outcome = found.resolver.resolve(file, specifier);

  return outcome._tag === "Success"
    ? { specifier, target: outcome.success }
    : { specifier, unresolved: outcome.failure.detail };
};

// The same document `packages/cli/src/interface/facts.command.ts` prints.
const factsJson = (file, read) =>
  JSON.stringify(
    {
      file,
      edges: read.specifiers.map((specifier) => ({
        specifier,
        bindings: read.bindings.get(specifier) ?? [],
      })),
      memberSites: read.memberSites,
      exportSites: read.exportSites,
    },
    null,
    2,
  );

const files = core.listSourceFiles(
  repoRoot,
  within.length === 0 ? ["."] : within,
  [language],
  widened,
);
const lines = [JSON.stringify({ root: rootAs ?? repoRoot, scopes })];

for (const file of files) {
  const read = language.extractor.factsOf(file, readFileSync(path.join(repoRoot, file), "utf8"));
  lines.push(
    JSON.stringify({
      file,
      facts: factsJson(file, read),
      resolutions: read.specifiers.map((specifier) => resolutionOf(file, specifier)),
    }),
  );
}

const text = `${lines.join("\n")}\n`;

if (out === undefined) process.stdout.write(text);
else writeFileSync(out, text);
process.stderr.write(`ts-pack-dump: ${files.length} files from ${repoRoot}\n`);
