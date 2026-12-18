#!/usr/bin/env node
// Dev-only (epic #162, Decision 1): what the TypeScript core's `inferManifest` and `candidatesOf`
// answer, for the Rust core's differential test. It imports the built core and changes nothing.
//
//   pnpm exec nx build @goodbones/core
//   node scripts/rust-parity/dump-infer.mjs     # rewrites crates/goodbones-core/tests/fixtures/infer/cases.json
//
// Each case is an input (files, edges, roots, packages, depth) and options. The dump replays
// `infer --yes`: candidates are asked for round by round, each accepted with its tightening,
// and every round's candidates are recorded, then the manifest, as YAML, with its counts. The
// inputs are the core's own test fixtures and a seeded set of generated trees.

import { writeFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const core = await import(path.join(root, "packages/core/build/esm/index.js"));

const local = (p) => ({ kind: "local", path: p });
const external = (name) => ({ kind: "external", package: name });
const builtin = (p) => ({ kind: "builtin", path: p });

const APP = {
  "src/server.ts": [
    local("src/modules/auth/index.ts"),
    local("src/modules/billing/index.ts"),
    external("effect"),
    builtin("node:fs"),
  ],
  "src/modules/auth/index.ts": [local("src/modules/auth/commands/login.handler.ts")],
  "src/modules/auth/commands/login.handler.ts": [
    local("src/modules/auth/domain/user.ts"),
    local("src/platform/db.ts"),
  ],
  "src/modules/auth/domain/user.ts": [],
  "src/modules/billing/index.ts": [local("src/modules/billing/commands/charge.handler.ts")],
  "src/modules/billing/commands/charge.handler.ts": [
    local("src/modules/billing/domain/invoice.ts"),
    local("src/modules/auth/index.ts"),
    local("src/platform/db.ts"),
  ],
  "src/modules/billing/domain/invoice.ts": [external("effect")],
  "src/modules/billing/domain/deep/nested.ts": [local("src/modules/billing/domain/invoice.ts")],
  "src/modules/shared-kernel/util.ts": [],
  "src/platform/db.ts": [local("vitest.shared.ts")],
};

const MONOREPO = {
  "packages/core/vitest.config.ts": [],
  "packages/core/src/index.ts": [],
  "packages/core/src/domain/x.ts": [],
  "packages/core/src/domain/deep/y.ts": [local("packages/core/src/domain/x.ts")],
  "packages/cli/src/main.ts": [
    local("packages/core/src/index.ts"),
    local("packages/core/src/domain/x.ts"),
  ],
};

const RING = {
  "lib/a/x.ts": [local("lib/b/y.ts"), external("effect")],
  "lib/b/y.ts": [local("lib/a/x.ts"), external("effect")],
  "lib/c/z.ts": [local("lib/a/x.ts"), external("effect")],
  "lib/index.ts": [local("lib/c/z.ts")],
};

const FLAT = {
  "src/features/a/a.handler.ts": [],
  "src/features/a/a.test.ts": [],
  "src/features/b/b.handler.ts": [],
  "src/features/b/b.test.ts": [],
  "src/features/c/readme.ts": [],
  "src/handlers/a.handler.ts": [],
  "src/handlers/b.handler.ts": [],
};

// A seeded generator: folders that share shapes, and edges among their files.
const random = (seed) => () => {
  seed = (seed * 1103515245 + 12345) % 2147483648;
  return seed / 2147483648;
};

const generated = (seed) => {
  const next = random(seed);
  const pick = (list) => list[Math.floor(next() * list.length)];
  const layers = [
    "modules",
    "entities",
    "features",
    "boxes",
    "branches",
    "data",
    "2fa",
    "use-cases",
  ];
  const leaves = ["commands", "domain", "queries", "infra", "api"];
  const stereotypes = ["index.ts", "x.module.ts", "y.service.ts", "z.test.ts", "readme.ts"];
  const files = [];
  const top = pick(["src", "lib", "app"]);
  for (const layer of [pick(layers), pick(layers)]) {
    const members = ["alpha", "beta", "gamma", "delta", "Épsilon"].slice(
      0,
      2 + Math.floor(next() * 4),
    );
    for (const member of members) {
      for (const stereotype of stereotypes) {
        if (next() < 0.6) files.push(`${top}/${layer}/${member}/${stereotype}`);
      }
      for (const leaf of leaves) {
        if (next() < 0.5) files.push(`${top}/${layer}/${member}/${leaf}/${pick(stereotypes)}`);
        if (next() < 0.2) files.push(`${top}/${layer}/${member}/${leaf}/deep/${pick(stereotypes)}`);
      }
    }
  }
  files.push(`${top}/main.ts`);
  const unique = [...new Set(files)].sort();
  const edges = {};
  for (const file of unique) {
    const targets = [];
    const count = Math.floor(next() * 4);
    for (let i = 0; i < count; i += 1) {
      const roll = next();
      if (roll < 0.7) targets.push(local(pick(unique)));
      else if (roll < 0.85) targets.push(external(pick(["effect", "react", "@scope/pkg"])));
      else targets.push(builtin(pick(["node:fs", "node:path"])));
    }
    edges[file] = targets;
  }
  return { edges, roots: [top], packages: next() < 0.5 ? [{ root: "", source: top }] : [] };
};

const OPTIONS = {
  generalize: [],
  collapse: false,
  date: "2026-09-07",
  resolve: {
    scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
    unresolved: "error",
  },
  baseline: ".architecture-baseline.json",
  hasCycles: false,
};

const cases = [];

const run = (name, edges, { roots, packages, depth }, overrides = {}, answer = "yes") => {
  const files = Object.keys(edges).sort();
  const input = { files, targetsOf: (file) => edges[file] ?? [], roots, packages, depth };
  const rounds = [];
  const accepted = [];
  if (answer === "yes") {
    for (;;) {
      const candidates = core.candidatesOf(input, accepted);
      rounds.push(candidates);
      const [next] = candidates;
      if (next === undefined) break;
      accepted.push({
        parent: next.parent,
        members: next.members,
        capture: next.capture,
        crossReach: next.crossReach,
      });
    }
  }
  const options = { ...OPTIONS, ...overrides, generalize: accepted };
  const inferred = core.inferManifest(input, options);
  cases.push({
    name,
    input: { files, targets: edges, roots, packages, depth },
    options: { ...overrides, answer },
    rounds,
    yaml: core.formatManifestYaml(inferred.manifest),
    nodes: inferred.nodes,
    files: inferred.files,
  });
};

for (const answer of ["yes", "exhaustive"]) {
  for (const depth of [0, 1, 2, 3]) {
    for (const collapse of [false, true]) {
      const tag = `${answer} depth ${depth}${collapse ? " collapsed" : ""}`;
      run(
        `app ${tag}`,
        APP,
        { roots: ["src"], packages: [{ root: "", source: "src" }], depth },
        { collapse },
        answer,
      );
      run(
        `monorepo ${tag}`,
        MONOREPO,
        {
          roots: ["packages"],
          packages: [
            { root: "packages/core", source: "packages/core/src" },
            { root: "packages/cli", source: "packages/cli/src" },
          ],
          depth,
        },
        { collapse },
        answer,
      );
      run(`ring ${tag}`, RING, { roots: ["lib"], packages: [], depth }, { collapse }, answer);
      run(`flat ${tag}`, FLAT, { roots: ["src"], packages: [], depth }, { collapse }, answer);
      for (let seed = 1; seed <= 6; seed += 1) {
        const tree = generated(seed * 7919);
        run(`generated ${seed} ${tag}`, tree.edges, { ...tree, depth }, { collapse }, answer);
      }
    }
  }
}
run(
  "app with aliases",
  APP,
  { roots: ["src"], packages: [], depth: 2 },
  { aliases: { "@": "src", "@m": "src/modules" } },
);
run("app with cycles", APP, { roots: ["src"], packages: [], depth: 2 }, { hasCycles: true });
run("two roots", { ...APP, ...RING }, { roots: ["src", "lib"], packages: [], depth: 1 });

const out = path.join(root, "crates/goodbones-core/tests/fixtures/infer/cases.json");
writeFileSync(out, `${JSON.stringify(cases)}\n`);
console.log(`${cases.length} cases written to ${path.relative(root, out)}`);
