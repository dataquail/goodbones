#!/usr/bin/env node
// Dev-only (epic #162, Decision 1): what the TypeScript engine reports over a whole tree, as
// JSON, for the Rust core's differential tests of the graph family, coverage, the conformance
// measures, the check report, the conformance snapshot and the baseline (#168). It imports the
// built packages and changes none of them.
//
//   pnpm exec nx run-many -t build -p @goodbones/core @goodbones/typescript @goodbones/cli
//   LANG=en_US.UTF-8 node scripts/rust-parity/dump-tree.mjs <case-dir>             # print one case
//   LANG=en_US.UTF-8 node scripts/rust-parity/dump-tree.mjs --write <corpus-dir>   # rewrite every expected.json
//   node scripts/rust-parity/dump-tree.mjs --repo <manifest-case> <out-dir> [roots...]
//
// `LANG` matters: the snapshot orders violations of one height by `localeCompare`, which reads
// the process's locale. The Rust engine answers with the root collation, which `en` is.
//
// A case is a directory holding `case.json`:
//
//   {
//     "manifest": "<dir, relative to the case, holding the manifest and what it includes>",
//     "evaluation": "<an evaluations case dir, relative to the case, to borrow files from>",
//     "files": { "<file>": { specifiers, bindings: [[specifier, [binding]]], memberSites, exportSites } },
//     "resolve": { "<file>" | "*": { "<specifier>": { path, kind, package? } } },
//     "exists": ["<path>"],
//     "baseline": "<the baseline file's text>",
//     "roots": ["<root>"]
//   }
//
// The tree is materialized in a temporary directory: the manifest and its includes, every file
// (empty, since its facts come from the case), and the baseline at the path the manifest names.
// The policy is loaded as the CLI loads it, then given the case's facts, resolutions and existing
// siblings, and with no campaigns (the family is #172's); the CLI's own `checkReport`,
// `snapshotOf` and `collectFindings` run over it. `expected.json` is the walk, the check report,
// the snapshot, the coverage report, the bytes `architecture baseline` writes, the cycles, the
// heights, and what each authored probe's snippet read as.

import { execFileSync } from "node:child_process";
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const core = await import(path.join(root, "packages/core/build/esm/index.js"));
const testing = await import(path.join(root, "packages/core/build/esm/testing.js"));
const pack = await import(path.join(root, "packages/typescript/build/esm/index.js"));
const report = await import(path.join(root, "packages/cli/build/esm/report.js"));
const findingsOf = await import(path.join(root, "packages/cli/build/esm/findings.js"));
const none = await import(path.join(root, "packages/cli/build/esm/campaigns/none.js"));
const Result = await import(path.join(root, "packages/core/node_modules/effect/dist/Result.js"));

const plain = (value) => JSON.parse(JSON.stringify(value));

const unwrap = (result) => {
  if (Result.isFailure(result)) throw new Error(result.failure.message ?? String(result.failure));

  return result.success;
};

const emptyFacts = () => ({ specifiers: [], bindings: [], memberSites: [], exportSites: [] });

// The facts as `case.json` writes them, as the core reads them.
const factsOf = (file, json) => ({
  specifiers: json.specifiers ?? [],
  bindings: new Map(json.bindings ?? []),
  memberSites: (json.memberSites ?? []).map((site) => ({ ...site, file })),
  exportSites: (json.exportSites ?? []).map((site) => ({ ...site, file })),
});

const resolverOf = (table) => ({
  resolve: (fromFile, specifier) => {
    const target = table[fromFile]?.[specifier] ?? table["*"]?.[specifier];

    return target === undefined
      ? Result.fail({ fromFile, specifier, detail: "not staged in the case" })
      : Result.succeed(target);
  },
});

// The stand-in for @goodbones/campaigns: it claims the family's keys and loads nothing.
const campaignsStandIn = {
  id: "campaigns",
  manifestKeys: ["campaigns", "ledger"],
  decode: (slice) => Result.succeed(slice),
  load: () => Result.succeed({ value: null }),
};

const MANIFEST = /^architecture\.(ya?ml|json)$/;

const specOf = (dir) => {
  const spec = JSON.parse(readFileSync(path.join(dir, "case.json"), "utf8"));

  if (spec.evaluation === undefined) return spec;
  const borrowed = JSON.parse(readFileSync(path.join(dir, spec.evaluation, "case.json"), "utf8"));

  return {
    files: borrowed.files,
    resolve: borrowed.resolve,
    exists: borrowed.exists,
    ...spec,
  };
};

export const dumpCase = async (dir) => {
  const spec = specOf(dir);
  const manifestDir = path.resolve(dir, spec.manifest);
  const tree = realpathSync(mkdtempSync(path.join(os.tmpdir(), "goodbones-tree-")));

  try {
    cpSync(manifestDir, tree, {
      recursive: true,
      filter: (from) => !/(^|\/)(expected|case)\.json$/.test(from),
    });

    for (const file of Object.keys(spec.files ?? {})) {
      const at = path.join(tree, file);

      if (existsSync(at)) continue;
      mkdirSync(path.dirname(at), { recursive: true });
      writeFileSync(at, "");
    }

    const manifestName = readdirSync(manifestDir).find((name) => MANIFEST.test(name));
    const manifestPath = path.join(tree, manifestName);
    const read = await core.readManifestFile(manifestPath);

    if (spec.baseline !== undefined && typeof read.manifest.baseline === "string") {
      writeFileSync(path.join(tree, read.manifest.baseline), spec.baseline);
    }

    // What each authored probe's snippet reads as, so the Rust test's fake extractor answers
    // the same.
    const probeFacts = [];
    const real = pack.typescriptLanguage();
    const language = {
      ...real,
      extractor: {
        factsOf: (file, text) => {
          const facts = real.extractor.factsOf(file, text);
          probeFacts.push({
            file,
            source: text,
            facts: {
              specifiers: [...facts.specifiers],
              bindings: [...facts.bindings.entries()],
              memberSites: facts.memberSites,
              exportSites: facts.exportSites,
            },
          });

          return facts;
        },
      },
      makeResolver: () => Result.succeed(resolverOf(spec.resolve ?? {})),
    };
    const loaded = unwrap(
      core.loadPolicy({
        repoRoot: tree,
        configPath: manifestPath,
        manifest: read.manifest,
        locate: read.locate,
        languages: [language],
        fileSystem: core.makeFileSystemLive(tree),
        extensions: [campaignsStandIn],
        uninstalled: [],
        now: 0,
      }),
    );
    const staged = spec.files ?? {};
    const policy = {
      ...loaded,
      extractor: { factsOf: (file) => factsOf(file, staged[file] ?? emptyFacts()) },
      fileSystem: testing.makeFileSystemFake(spec.exists ?? []),
      campaigns: none.noCampaigns,
    };
    const roots = spec.roots ?? ["."];

    const walked = core.listSourceFiles(tree, roots, policy.languages);
    const counted = core.countedFiles(walked, report.outsideOf(policy));
    const findings = findingsOf.collectFindings(policy, roots, { graph: true });
    const graph = findings.graph;

    return plain({
      probeFacts,
      walked,
      check: report.checkReport(policy, roots, manifestPath),
      snapshot: report.snapshotOf(policy, roots, manifestPath),
      coverage: {
        walked: walked.length,
        outside: walked.length - counted.length,
        coverage: core.coverageOf(policy, counted),
      },
      baselineFile: core.serializeBaseline(core.baselineOf(findings.violations)),
      cycles: core.cyclesIn(graph),
      heights: Object.fromEntries(core.heightOf(graph)),
    });
  } finally {
    rmSync(tree, { recursive: true, force: true });
  }
};

// Folders the walker steps over, as `listSourceFiles` does.
const SKIPPED = new Set([
  "node_modules",
  "build",
  "dist",
  ".next",
  ".git",
  "storybook-static",
  "coverage",
]);

// This repository's own files under `roots`, read and resolved by the TypeScript pack. Every file
// keeps all its specifiers, each resolved, since the graph resolves every one; the rest of its
// facts only as far as a rule selecting it reads them. Only the siblings a parity rule asks about
// are recorded as existing.
const repoCase = async (manifestCase, out, roots) => {
  const expected = JSON.parse(readFileSync(path.join(manifestCase, "expected.json"), "utf8"));
  const language = pack.typescriptLanguage();
  const config = expected.config;
  const listed = execFileSync("git", ["ls-files", "--", ...roots], { cwd: root, encoding: "utf8" })
    .split("\n")
    .filter((file) => file !== "")
    .filter((file) => !file.split("/").some((segment) => SKIPPED.has(segment)))
    .filter((file) => language.extensions.includes(path.extname(file)))
    .filter((file) => !language.ignoredFiles.some((pattern) => pattern.test(path.basename(file))));
  const scopes = config.resolve.scopes.map((scope) => ({
    files: new RegExp(scope.files),
    resolver: unwrap(language.makeResolver(root, scope)),
  }));
  const compiled = {
    exports: unwrap(core.compileExportRules(expected.lowered.exports ?? [])),
    members: unwrap(core.compileMemberRules(expected.lowered.members ?? [])),
    surface: unwrap(core.compileSurfaceRules(expected.lowered.surface ?? [])),
    structure: unwrap(core.compileStructure(expected.lowered.structure)),
  };
  const asked = new Set();
  const probe = {
    exists: (one) => {
      asked.add(one);

      return true;
    },
    readText: () => null,
    list: () => [],
  };
  const files = {};
  const resolve = {};

  for (const file of listed) {
    core.evaluateStructure(compiled.structure, probe, file);
    const facts = language.extractor.factsOf(file, readFileSync(path.join(root, file), "utf8"));
    const exports = core.exportRulesSelecting(compiled.exports, file).length > 0;
    const subjects = new Set(
      core.memberRulesSelecting(compiled.members, file).map((rule) => rule.subject),
    );
    const surface = core.surfaceRulesSelecting(compiled.surface, file).length > 0;
    files[file] = {
      specifiers: [...facts.specifiers],
      bindings: exports ? [...facts.bindings.entries()] : [],
      memberSites: facts.memberSites
        .filter((site) => subjects.has(site.subject))
        .map(({ file: _file, ...site }) => site),
      exportSites: surface ? facts.exportSites.map(({ file: _file, ...site }) => site) : [],
    };
    const scope = scopes.find((one) => one.files.test(file));

    for (const specifier of facts.specifiers) {
      const resolved = scope?.resolver.resolve(file, specifier);

      if (resolved !== undefined && !Result.isFailure(resolved)) {
        (resolve[file] ??= {})[specifier] = plain(resolved.success);
      }
    }
  }

  const baseline =
    typeof config.baseline === "string" && existsSync(path.join(root, config.baseline))
      ? readFileSync(path.join(root, config.baseline), "utf8")
      : undefined;

  mkdirSync(out, { recursive: true });
  writeFileSync(
    path.join(out, "case.json"),
    `${JSON.stringify({
      manifest: path.relative(out, manifestCase),
      roots,
      ...(baseline === undefined ? {} : { baseline }),
      exists: [...asked].filter((one) => existsSync(path.join(root, one))).sort(),
      files,
      resolve,
    })}\n`,
  );
};

const casesUnder = (dir) =>
  existsSync(path.join(dir, "case.json"))
    ? [dir]
    : readdirSync(dir)
        .map((name) => path.join(dir, name))
        .filter((one) => statSync(one).isDirectory())
        .flatMap(casesUnder);

const [first, ...rest] = process.argv.slice(2);

if (first === "--write") {
  for (const dir of casesUnder(path.resolve(rest[0]))) {
    writeFileSync(
      path.join(dir, "expected.json"),
      `${JSON.stringify(await dumpCase(dir), null, 2)}\n`,
    );
    process.stdout.write(`${path.relative(root, dir)}\n`);
  }
} else if (first === "--repo") {
  const [manifestCase, out, ...roots] = rest;
  await repoCase(
    path.resolve(manifestCase),
    path.resolve(out),
    roots.length > 0 ? roots : ["packages"],
  );
} else if (first !== undefined) {
  process.stdout.write(`${JSON.stringify(await dumpCase(path.resolve(first)), null, 2)}\n`);
} else {
  process.stderr.write(
    "usage: dump-tree.mjs <case-dir> | --write <corpus-dir> | --repo <manifest-case> <out> [roots...]\n",
  );
  process.exitCode = 2;
}
