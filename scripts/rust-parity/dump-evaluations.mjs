#!/usr/bin/env node
// Dev-only (epic #162, Decision 1): what the TypeScript engine's per-file families make of given
// facts, as JSON, for the Rust core's differential tests (#166). It imports the built packages and
// changes none of them; no parser runs on a case's files.
//
//   pnpm exec nx run-many -t build -p @goodbones/core @goodbones/typescript
//   node scripts/rust-parity/dump-evaluations.mjs <case-dir>              # print one case
//   node scripts/rust-parity/dump-evaluations.mjs --write <corpus-dir>    # rewrite every expected.json
//   node scripts/rust-parity/dump-evaluations.mjs --probes <manifest-case> <out-dir>
//   node scripts/rust-parity/dump-evaluations.mjs --edges <manifest-case> <edges.json> <out-dir>
//   node scripts/rust-parity/dump-evaluations.mjs --repo <manifest-case> <out-dir> [roots...]
//
// A case is a directory holding `case.json`:
//
//   {
//     "lowered": { … } | "loweredFrom": "<path to a manifest case's expected.json>",
//     "probeFacts": [{ "file", "source", "facts" }],        // what a probe's snippet reads as
//     "files": { "<file>": { specifiers, bindings: [[specifier, [binding]]], memberSites, exportSites } },
//     "resolve": { "<file>" | "*": { "<specifier>": { path, kind, package? } } },
//     "exists": ["<path>"],
//     "unresolved": "error" | "off",
//     "ignoreUnresolved": ["<regex>"]
//   }
//
// The rules are the lowered rules a manifest case of #165's corpus recorded (or written inline),
// compiled by the TypeScript core. Each file is evaluated as `collectFindings` in
// `packages/cli/src/findings.ts` evaluates it, in the order `files` lists them. `expected.json` is
// the violations with their fingerprints, the unresolved and observed edges, and the rules of
// each family that fail their own probe.
//
// `--probes` writes a case whose files are every rule's own probe, as facts. `--edges` writes one
// from rows of `[label, from, to]` (omni-template's `scripts/architecture-edges.mjs`). `--repo`
// writes one from this repository's own files under the given roots, read by the TypeScript pack.

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const core = await import(path.join(root, "packages/core/build/esm/index.js"));
const testing = await import(path.join(root, "packages/core/build/esm/testing.js"));
const Result = await import(path.join(root, "packages/core/node_modules/effect/dist/Result.js"));

const plain = (value) => JSON.parse(JSON.stringify(value));

const unwrap = (result) => {
  if (Result.isFailure(result)) throw new Error(result.failure.message ?? String(result.failure));

  return result.success;
};

// The facts as `case.json` writes them, as the core reads them.
const factsOf = (file, json) => ({
  specifiers: json.specifiers ?? [],
  bindings: new Map(json.bindings ?? []),
  memberSites: (json.memberSites ?? []).map((site) => ({ ...site, file })),
  exportSites: (json.exportSites ?? []).map((site) => ({ ...site, file })),
});

const factsJson = (facts) => ({
  specifiers: [...facts.specifiers],
  bindings: [...facts.bindings.entries()],
  memberSites: facts.memberSites,
  exportSites: facts.exportSites,
});

const resolverOf = (table) => ({
  resolve: (fromFile, specifier) => {
    const target = table[fromFile]?.[specifier] ?? table["*"]?.[specifier];

    return target === undefined
      ? Result.fail({ fromFile, specifier, detail: "not staged in the case" })
      : Result.succeed(target);
  },
});

const loweredOf = (dir, spec) => {
  if (spec.lowered !== undefined)
    return { lowered: spec.lowered, probeFacts: spec.probeFacts ?? [] };
  const from = JSON.parse(readFileSync(path.resolve(dir, spec.loweredFrom), "utf8"));

  return {
    lowered: from.lowered,
    probeFacts: [...(from.probeFacts ?? []), ...(spec.probeFacts ?? [])],
  };
};

const compile = (lowered) => ({
  imports: unwrap(core.compileImportRules(lowered.imports ?? [])),
  exports: unwrap(core.compileExportRules(lowered.exports ?? [])),
  members: unwrap(core.compileMemberRules(lowered.members ?? [])),
  surface: unwrap(core.compileSurfaceRules(lowered.surface ?? [])),
  structure: unwrap(core.compileStructure(lowered.structure)),
});

// The per-file loop of `collectFindings`, over given facts: a copy of the `for (const file of
// files)` body in `packages/cli/src/findings.ts`, which it must follow statement for statement.
// The real function is not called because it walks the repository and reads each file from disk,
// and a case is facts with no files behind them. So a reorder there (structure, surface, members,
// then per specifier the import and its bindings) leaves this corpus green until it is copied
// here; change both, and `evaluate_file_use_case` in
// `crates/goodbones-core/src/modules/policy/use_cases/evaluate_file.rs` with them.
const evaluate = (compiled, spec) => {
  const fileSystem = testing.makeFileSystemFake(spec.exists ?? []);
  const resolver = resolverOf(spec.resolve ?? {});
  const ignore = (spec.ignoreUnresolved ?? []).map((one) => new RegExp(one));
  const violations = [];
  const unresolved = [];
  const edges = [];

  for (const [file, json] of Object.entries(spec.files ?? {})) {
    violations.push(...core.evaluateStructure(compiled.structure, fileSystem, file));

    const imports = core.rulesSelecting(compiled.imports, file);
    const exports = core.exportRulesSelecting(compiled.exports, file);
    const members = core.memberRulesSelecting(compiled.members, file);
    const surface = core.surfaceRulesSelecting(compiled.surface, file);

    if (imports.length + exports.length + members.length + surface.length === 0) continue;
    const facts = factsOf(file, json);

    violations.push(...core.evaluateSurface(surface, file, facts.exportSites));

    for (const site of facts.memberSites)
      violations.push(...core.evaluateMemberSite(members, site));

    for (const specifier of facts.specifiers) {
      if (imports.length > 0) {
        const resolved = resolver.resolve(file, specifier);

        if (Result.isFailure(resolved)) {
          if (spec.unresolved === "off") continue;

          if (ignore.some((pattern) => pattern.test(specifier))) continue;
          unresolved.push({ file, specifier, detail: resolved.failure.detail });
          continue;
        }

        edges.push({ importer: file, target: resolved.success });
        violations.push(...core.evaluateResolvedEdge(imports, file, resolved.success));
      }

      const exported = core.evaluateSelectedBindings(exports, resolver, {
        importer: file,
        specifier,
        bindings: facts.bindings.get(specifier) ?? [],
      });

      if (!Result.isFailure(exported)) {
        for (const { violation } of exported.success) violations.push(violation);
      }
    }
  }

  return { violations, unresolved, edges };
};

const probeFailuresOf = (compiled, probeFacts) => {
  const staged = Object.fromEntries(
    probeFacts.map((one) => [one.source, factsOf(one.file, one.facts)]),
  );
  const extractor = testing.makeFactExtractorFake(staged);
  const names = (rules) => rules.map((rule) => rule.name);

  return {
    imports: names(core.rulesFailingTheirProbe(compiled.imports)),
    exports: names(core.exportRulesFailingTheirProbe(compiled.exports, extractor)),
    members: names(core.memberRulesFailingTheirProbe(compiled.members, extractor)),
    surface: names(core.surfaceRulesFailingTheirProbe(compiled.surface, extractor)),
    structure: [...core.structureRulesFailingTheirProbe(compiled.structure)],
  };
};

export const dumpCase = (dir) => {
  const spec = JSON.parse(readFileSync(path.join(dir, "case.json"), "utf8"));
  const { lowered, probeFacts } = loweredOf(dir, spec);
  const compiled = compile(lowered);
  const { violations, unresolved, edges } = evaluate(compiled, spec);

  return plain({
    violations,
    fingerprints: violations.map(core.fingerprintOf),
    unresolved,
    edges,
    probeFailures: probeFailuresOf(compiled, probeFacts),
  });
};

// The npm layout, as the TypeScript resolver reports a path: the package after the last
// `node_modules/`, a `node:` name a builtin, anything else local.
const targetOfPath = (target) => {
  if (target.startsWith("node:")) return { path: target, kind: "builtin" };
  let pkg;

  for (const match of target.matchAll(/(?:^|\/)node_modules\/((?:@[^/]+\/)?[^/]+)/g))
    pkg = match[1];

  return pkg === undefined
    ? { path: target, kind: "local" }
    : { path: target, kind: "external", package: pkg };
};

const emptyFacts = () => ({ specifiers: [], bindings: [], memberSites: [], exportSites: [] });

const merge = (into, facts) => {
  for (const specifier of facts.specifiers) {
    if (!into.specifiers.includes(specifier)) into.specifiers.push(specifier);
  }

  for (const [specifier, bindings] of facts.bindings) {
    const held = into.bindings.find(([one]) => one === specifier);

    if (held === undefined) into.bindings.push([specifier, [...bindings]]);
    else held[1].push(...bindings);
  }

  into.memberSites.push(...facts.memberSites.map(({ file: _file, ...site }) => site));
  into.exportSites.push(...facts.exportSites.map(({ file: _file, ...site }) => site));
};

const writeCase = (dir, spec, indent = 2) => {
  mkdirSync(dir, { recursive: true });
  writeFileSync(path.join(dir, "case.json"), `${JSON.stringify(spec, null, indent)}\n`);
};

// Every rule's own probe, as the facts of the file it names: an import probe is a specifier
// resolving to its target, an export probe a binding (or what its snippet reads as), a member
// probe a site, a surface probe its sites, a structure probe a file that exists alone.
const probesCase = (manifestCase, out) => {
  const expected = JSON.parse(readFileSync(path.join(manifestCase, "expected.json"), "utf8"));
  const lowered = expected.lowered;
  const parsed = new Map((expected.probeFacts ?? []).map((one) => [one.source, one.facts]));
  const files = {};
  const resolve = {};
  const fileOf = (file) => (files[file] ??= emptyFacts());
  const table = (file) => (resolve[file] ??= {});

  for (const rule of lowered.imports ?? []) {
    const specifier = `zz:${rule.name}`;
    const to = rule.probe.to;
    merge(fileOf(rule.probe.from), {
      specifiers: [specifier],
      bindings: [],
      memberSites: [],
      exportSites: [],
    });
    table(rule.probe.from)[specifier] =
      typeof to === "string"
        ? { path: to, kind: "local" }
        : "external" in to
          ? { path: to.external, kind: "external", package: to.external }
          : { path: to.builtin, kind: "builtin" };
  }

  for (const rule of lowered.exports ?? []) {
    const from = rule.probe.from;
    const facts =
      rule.probe.source === undefined
        ? {
            specifiers: [`zz:${rule.name}`],
            bindings: [
              [
                `zz:${rule.name}`,
                [{ symbol: rule.probe.symbol, kind: rule.probe.kind ?? "named" }],
              ],
            ],
            memberSites: [],
            exportSites: [],
          }
        : { ...emptyFacts(), ...parsed.get(rule.probe.source) };
    merge(fileOf(from), { ...facts, bindings: new Map(facts.bindings) });

    for (const specifier of facts.specifiers) table(from)[specifier] = targetOfPath(rule.probe.to);
  }

  for (const rule of lowered.members ?? []) {
    const facts =
      rule.probe.source === undefined
        ? {
            ...emptyFacts(),
            memberSites: [
              {
                subject: rule.subject,
                name: rule.probe.name,
                ...(rule.probe.in === undefined ? {} : { in: rule.probe.in }),
                ...(rule.probe.declares === undefined
                  ? rule.declares === undefined
                    ? {}
                    : { declares: rule.declares[0] }
                  : { declares: rule.probe.declares }),
              },
            ],
          }
        : { ...emptyFacts(), ...parsed.get(rule.probe.source) };
    merge(fileOf(rule.probe.from), { ...facts, bindings: new Map(facts.bindings) });

    for (const specifier of facts.specifiers)
      table(rule.probe.from)[specifier] ??= { path: `zz/${specifier}`, kind: "local" };
  }

  for (const rule of lowered.surface ?? []) {
    const facts =
      rule.probe.source === undefined
        ? {
            ...emptyFacts(),
            exportSites: (rule.probe.sites ?? []).map((site) => ({
              name: site.name,
              kind: site.kind,
              declares: site.declares ?? "other",
              reexport: site.reexport ?? false,
            })),
          }
        : { ...emptyFacts(), ...parsed.get(rule.probe.source) };
    merge(fileOf(rule.probe.from), { ...facts, bindings: new Map(facts.bindings) });

    for (const specifier of facts.specifiers)
      table(rule.probe.from)[specifier] ??= { path: `zz/${specifier}`, kind: "local" };
  }

  const structure = lowered.structure ?? {};

  for (const rule of [
    ...(structure.roots ?? []),
    ...(structure.folders ?? []),
    ...(structure.parity ?? []),
    ...(structure.naming ?? []),
  ]) {
    fileOf(rule.probe.path);
  }

  writeCase(out, {
    loweredFrom: path.relative(out, path.join(manifestCase, "expected.json")),
    files,
    resolve,
    exists: Object.keys(files),
  });
};

// Rows of `[label, from, to]`: each `from` imports each of its `to`s, resolved as the TypeScript
// resolver reports a path.
const edgesCase = (manifestCase, rowsFile, out) => {
  const rows = JSON.parse(readFileSync(rowsFile, "utf8"));
  const files = {};
  const resolve = {};

  for (const [index, [, from, to]] of rows.entries()) {
    const specifier = `zz:row-${String(index)}`;
    (files[from] ??= emptyFacts()).specifiers.push(specifier);
    (resolve[from] ??= {})[specifier] = targetOfPath(to);
  }

  writeCase(out, {
    loweredFrom: path.relative(out, path.join(manifestCase, "expected.json")),
    files,
    resolve,
    exists: Object.keys(files),
  });
};

// This repository's own files under `roots`, read and resolved by the TypeScript pack, so the
// case is the policy over the code it governs. Only the siblings a parity rule asks about are
// recorded as existing (or not).
const repoCase = async (manifestCase, out, roots) => {
  const pack = await import(path.join(root, "packages/typescript/build/esm/index.js"));
  const expected = JSON.parse(readFileSync(path.join(manifestCase, "expected.json"), "utf8"));
  const language = pack.typescriptLanguage();
  const config = JSON.parse(JSON.stringify(expected.config));
  const listed = execFileSync("git", ["ls-files", "--", ...roots], { cwd: root, encoding: "utf8" })
    .split("\n")
    .filter((file) => language.extensions.includes(path.extname(file)))
    .filter((file) => !language.ignoredFiles.some((pattern) => pattern.test(file)));
  const scopes = config.resolve.scopes.map((scope) => ({
    files: new RegExp(scope.files),
    resolver: unwrap(language.makeResolver(root, scope)),
  }));
  const compiled = compile(expected.lowered);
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
    // Only what a rule selecting the file reads, so the case stays small and its answer the same.
    const imports = core.rulesSelecting(compiled.imports, file).length > 0;
    const exports = core.exportRulesSelecting(compiled.exports, file).length > 0;
    const subjects = new Set(
      core.memberRulesSelecting(compiled.members, file).map((rule) => rule.subject),
    );
    const surface = core.surfaceRulesSelecting(compiled.surface, file).length > 0;
    const read = factsJson(facts);
    files[file] = {
      specifiers: imports || exports ? read.specifiers : [],
      bindings: exports ? read.bindings : [],
      memberSites: read.memberSites.filter((site) => subjects.has(site.subject)),
      exportSites: surface ? read.exportSites : [],
    };
    const scope = scopes.find((one) => one.files.test(file));

    for (const specifier of files[file].specifiers) {
      const resolved = scope?.resolver.resolve(file, specifier);

      if (resolved !== undefined && !Result.isFailure(resolved)) {
        (resolve[file] ??= {})[specifier] = plain(resolved.success);
      }
    }
  }

  for (const one of Object.values(files)) {
    for (const site of [...one.memberSites, ...one.exportSites]) delete site.file;
  }

  writeCase(
    out,
    {
      loweredFrom: path.relative(out, path.join(manifestCase, "expected.json")),
      files,
      resolve,
      exists: [...asked].filter((one) => existsSync(path.join(root, one))).sort(),
      ...(config.resolve.unresolved === undefined ? {} : { unresolved: config.resolve.unresolved }),
      ...(config.resolve.ignoreUnresolved === undefined
        ? {}
        : { ignoreUnresolved: config.resolve.ignoreUnresolved }),
    },
    0,
  );
};

const casesUnder = (dir) =>
  readdirSync(dir)
    .map((name) => path.join(dir, name))
    .filter((one) => statSync(one).isDirectory())
    .flatMap((one) => (existsSync(path.join(one, "case.json")) ? [one] : casesUnder(one)));

const [first, ...rest] = process.argv.slice(2);

if (first === "--write") {
  for (const dir of casesUnder(path.resolve(rest[0]))) {
    const dumped = dumpCase(dir);
    writeFileSync(path.join(dir, "expected.json"), `${JSON.stringify(dumped, null, 2)}\n`);
    process.stdout.write(
      `${path.relative(root, dir)}: ${String(dumped.violations.length)} violations\n`,
    );
  }
} else if (first === "--probes") {
  probesCase(path.resolve(rest[0]), path.resolve(rest[1]));
} else if (first === "--edges") {
  edgesCase(path.resolve(rest[0]), path.resolve(rest[1]), path.resolve(rest[2]));
} else if (first === "--repo") {
  await repoCase(path.resolve(rest[0]), path.resolve(rest[1]), rest.slice(2));
} else if (first !== undefined) {
  process.stdout.write(`${JSON.stringify(dumpCase(path.resolve(first)), null, 2)}\n`);
} else {
  process.stderr.write(
    "usage: dump-evaluations.mjs <case-dir> | --write <corpus-dir> | --probes <manifest-case> <out> | --edges <manifest-case> <rows.json> <out> | --repo <manifest-case> <out> [roots...]\n",
  );
  process.exitCode = 2;
}
