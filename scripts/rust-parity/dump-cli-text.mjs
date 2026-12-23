#!/usr/bin/env node
// Dev-only (epic #273, #279): what the TypeScript bin prints for the verbs that no other corpus
// holds to the letter (`check`, `coverage`, `conformance`, `explain`, `facts`, `infer`, `init`,
// `migrate`), and what it refuses, as a corpus the Rust tests replay.
//
//   pnpm run build:packages
//   node scripts/rust-parity/dump-cli-text.mjs               # rewrites the corpus
//   node scripts/rust-parity/dump-cli-text.mjs --bin <path>  # holds another bin to it
//
// Replayed by `crates/goodbones-cli/tests/campaign_verbs_corpus.rs`.

import { campaign, finish, manifest, scenario, syntax } from "./verbs-corpus.mjs";

const RESOLVE = {
  scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
  unresolved: "off",
};

// A rule of every family, and a tier no file is under.
const POLICY = {
  resolve: RESOLVE,
  baseline: ".architecture-baseline.json",
  graph: {
    cycles: [{ name: "no-cycles", message: "These files import each other.", within: "lib/**" }],
  },
  exports: [
    {
      name: "no-factories",
      message: "A factory is built at a composition root.",
      module: "lib/**",
      symbols: ["makeBus"],
    },
  ],
  tree: {
    "src/": {
      message: "src/ admits a port and a view.",
      imports: { message: "src/ may reach only itself.", allow: ["src/**"] },
      children: {
        "*.repository.ts": {
          message: "A port needs its adapter.",
          requires: ["{base}-live.ts"],
          members: [
            {
              message: 'Port method "{name}" is not in the vocabulary.',
              subject: "members",
              declares: ["type", "interface"],
              in: "*RepositoryShape",
              allow: ["findOne"],
            },
          ],
        },
        "*.view.tsx": {
          surface: [{ message: "A view exports nothing named.", kinds: ["named"] }],
          members: [
            {
              message: "`{name}` puts state in the View.",
              subject: "calls",
              match: "use[A-Z]*",
              allow: ["useAtomValue"],
            },
          ],
        },
        "ghost/": {
          layout: "open",
          imports: { message: "ghost/ may reach lib/.", allow: ["lib/**"] },
          children: {},
        },
      },
    },
  },
};

const SOURCES = {
  "src/thing.repository.ts":
    'import { makeBus } from "../lib/bus.ts";\nexport type ThingRepositoryShape = { findOneById: () => void };\nexport const x = makeBus;\n',
  "src/thing.view.tsx": "export const V = () => useState(0);\n",
  "lib/a.ts": 'import "./b.ts";\nexport const a = 1;\n',
  "lib/b.ts": 'import "./a.ts";\nexport const b = 1;\n',
  "lib/bus.ts": "export const makeBus = 1;\n",
  "etc/stray.ts": "export const stray = 1;\n",
  "etc/forms.ts":
    'import whole, { a as b } from "../lib/a.ts";\nimport * as all from "../lib/b.ts";\nimport type { T } from "nowhere";\nexport * from "../lib/bus.ts";\nexport default class Forms {\n  run() {\n    all.go(whole, b);\n  }\n}\n',
};

const ROOTS = ["src", "lib", "etc"];
const within = (limits) => ({ ...POLICY, limits });

scenario("every family over a small tree", { "architecture.yaml": POLICY, ...SOURCES }, (steps) => {
  const { run, write } = steps;
  run("check", "src", "lib");
  run("check", "--json", ...ROOTS);
  run("coverage", "src", "lib");
  run("coverage", ...ROOTS);
  run("conformance", ...ROOTS);
  run("conformance", "--json", ...ROOTS);
  for (const file of Object.keys(SOURCES)) {
    run("explain", file, ...ROOTS);
    run("facts", file);
  }
  run("explain", "src/ghost/a.ts", ...ROOTS);
  run("explain", "src/new.ts", ...ROOTS);
  run("facts", "--json", "etc/forms.ts");
  // The target of `--against` admits what the tree does today.
  write({
    "target.yaml": {
      ...POLICY,
      tree: {
        "src/": {
          ...POLICY.tree["src/"],
          imports: { message: "src/ may reach lib/.", allow: ["src/**", "lib/**"] },
        },
      },
    },
  });
  run("conformance", "--against", "target.yaml", "src", "lib");
  run("conformance", "--json", "--against", "target.yaml", "src", "lib");
  run("baseline", "src", "lib");
  run("check", "src", "lib");
  run("conformance", "src", "lib");
  write({ "src/thing.view.tsx": "export default () => null;\n" });
  run("check", "src", "lib");
});

scenario(
  "what the limits hold",
  { "architecture.yaml": within({ coverage: { imports: 0.5 } }), ...SOURCES },
  ({ run, write }) => {
    const over = (limits) => {
      write({ "architecture.yaml": within(limits) });
      run("check", ...ROOTS);
      run("coverage", ...ROOTS);
      run("conformance", ...ROOTS);
    };
    over({ coverage: { imports: 0.9, structure: 0.1 } });
    over({ unreached: { imports: 2, members: 7 } });
    over({ conformance: { residue: 0, vacant: 0, slack: 0, concentration: 0 } });
    over({ conformance: { residue: 9, vacant: 1, slack: 9, concentration: 3 } });
    over({
      outside: ["lib/**", "etc/**"],
      coverage: { imports: 1 },
      unreached: { imports: 0 },
      conformance: { residue: 0 },
    });
  },
);

scenario(
  "imports that resolve to nothing",
  {
    "architecture.yaml": { ...POLICY, resolve: { ...RESOLVE, unresolved: "error" } },
    "src/a.ts": 'import "./gone.ts";\nimport "nowhere";\n',
  },
  ({ run }) => {
    run("check", "src");
    run("check", "--json", "src");
    run("explain", "src/a.ts", "src");
  },
);

scenario(
  "what the command line refuses",
  { "architecture.yaml": { resolve: RESOLVE, tree: { "src/": { layout: "open", children: {} } } } },
  ({ run, write }) => {
    write({ "src/a.ts": "export {};\n" });
    run("explain");
    run("facts");
    run("facts", "src/gone.ts");
    run("frobnicate");
    run("conformance", "--against");
    run("conformance", "--against", "--json");
    run("conformance", "--against", "gone.yaml", "src");
    run("check", "--against", "architecture.yaml", "src");
    run("check", "nowhere");
    run("baseline", "src");
    run("campaigns", "src");
    run("campaigns", "init");
    run("campaigns", "attest");
    run("campaigns", "note");
    run("objectives", "clear", "src");
  },
  { refused: true },
);

scenario(
  "a starter, and a second one refused",
  { "src/a.ts": "export {};\n" },
  ({ run }) => {
    run("check", "src");
    run("init");
    run("init");
    run("check", "src");
    run("migrate");
  },
  { refused: true },
);

scenario(
  "a module manifest migrated",
  {
    "architecture.config.mjs": `export default ${JSON.stringify(POLICY)};\n`,
    ...SOURCES,
  },
  ({ run, write }) => {
    run("check", "src", "lib");
    run("migrate");
    run("migrate");
    run("check", "src", "lib");
    write({ "architecture.config.mjs": null });
    run("check", "src", "lib");
    write({
      "architecture.yaml": null,
      "architecture.config.mjs": "export default { tree: 1 };\n",
    });
    run("migrate");
    write({
      "architecture.config.mjs": `export const resolve = ${JSON.stringify(RESOLVE)};\nexport const tree = { "src/": { message: "m", imports: { message: "m", allow: ["src/**"] } } };\n`,
    });
    run("check", "src", "lib");
  },
  { refused: true },
);

scenario(
  "what infer writes, notes and refuses",
  {
    "package.json": '{ "name": "app", "type": "module" }\n',
    "tsconfig.json": '{ "compilerOptions": { "baseUrl": "." } }\n',
    "src/server.ts":
      'import { login } from "./modules/auth/index.ts";\nimport * as fs from "node:fs";\nexport const s = [login, fs];\n',
    "src/modules/auth/index.ts":
      'import { db } from "../../platform/db.ts";\nexport const login = db;\n',
    "src/modules/billing/index.ts":
      'import { login } from "../auth/index.ts";\nexport const charge = login;\n',
    "src/modules/shared-kernel/util.ts": 'import "nope-not-here";\nexport const u = 1;\n',
    "src/platform/db.ts": "export const db = 1;\n",
  },
  ({ run }) => {
    run("infer", "--bogus");
    run("infer", "--depth", "x");
    run("infer", "--depth");
    run("infer", "--root");
    run("infer", "--root", "nope");
    run("infer", "--tsconfig", "tsconfig.nope.json");
    run("infer");
    run("infer", "--yes");
    run("infer", "--exhaustive", "--depth", "2", "src");
    run("infer", "--yes", "--write");
    run("infer", "--yes", "--write");
    run("check", "src");
  },
  { refused: true },
);

// The function says so when it is asked about src/a.ts, which is what the cheaper term beside it
// decides alone where a file is what is held out. Where a declaration is, the function is where the
// candidates come from, and it is asked.
const asking = (holdout, match) => ({
  "architecture.yaml": {
    resolve: RESOLVE,
    campaigns: {
      ordered: {
        scope: ["src/**"],
        objectives: {
          one: { holdout, match, probes: { fires: [{ path: "src/b.ts", source: "" }] } },
        },
      },
    },
    tree: { "src/": { layout: "open", children: {} } },
  },
});

scenario(
  "a cheap term spares the function beside it",
  {
    "asked.mjs":
      'export const asked = ({ file }) => {\n  if (file === "src/a.ts") throw new Error("the function was asked");\n  return [{ subject: "f" }];\n};\nexport const named = () => [{ subject: "f" }];\n',
    "src/a.ts": "export {};\n",
  },
  ({ run, write }) => {
    const fn = { fn: "./asked.mjs#asked" };
    const named = { fn: "./asked.mjs#named" };
    write(asking("file", { all: [fn, { path: { file: "^src/b" } }] }));
    run("check", "src");
    write(asking("file", { any: [fn, { path: { file: "^src/" } }] }));
    run("check", "src");
    write(asking("declaration", { any: [named, { path: { file: "^src/" } }] }));
    run("check", "src");
  },
  { refused: true },
);

scenario(
  "a history over a commit whose ledger does not decode",
  {
    "architecture.yaml": manifest({
      "no-throw": campaign({ throws: syntax("throw $X", "throw 1;") }),
    }),
    "src/a.ts": "throw 1;\n",
  },
  ({ run, write, git, commit, read }) => {
    const at = ".architecture-campaigns/no-throw/throws.json";
    git("init", "-q", "-b", "main");
    run("objectives", "clear", "src");
    commit("feat: first");
    const kept = read(at);
    write({ [at]: "{ not a ledger" });
    commit("feat: second");
    write({ [at]: kept });
    run("campaigns", "history", "src");
    run("campaigns", "history", "--json", "src");
  },
);

scenario(
  "a manifest named by the environment",
  { "architecture.config.mjs": `export default ${JSON.stringify(POLICY)};\n`, ...SOURCES },
  ({ run, runIn, write }) => {
    const module = { ARCHITECTURE_CONFIG: "architecture.config.mjs" };
    runIn(module, "migrate");
    // Edited by hand since, so a second `migrate` would lose the edit.
    write({ "architecture.yaml": { resolve: RESOLVE, tree: {} } });
    runIn(module, "migrate");
    runIn({ ARCHITECTURE_CONFIG: "architecture.yaml" }, "check", "src");
    write({ "architecture.toml": "", "architecture.yaml": null, "architecture.config.mjs": null });
    runIn({ ARCHITECTURE_CONFIG: "architecture.toml" }, "check", "src");
    run("check", "src");
  },
  { refused: true },
);

// No rule is broken here, so a limit is all that can fail the run.
scenario(
  "a limit that is all a run breaks",
  {
    "src/a.port.ts": "export const port = 1;\n",
    "src/b.view.ts": "export const view = () => 1;\n",
    "lib/alone.ts": "export const alone = 1;\n",
  },
  ({ run, write }) => {
    const under = (limits) => {
      write({
        "architecture.yaml": {
          resolve: RESOLVE,
          tree: {
            "src/": {
              layout: "open",
              children: {
                "*.port.ts": {
                  surface: [{ message: "A port has no default.", kinds: ["default"] }],
                },
                "*.view.ts": {
                  members: [{ message: "No state.", subject: "calls", match: "use[A-Z]*" }],
                },
              },
            },
          },
          limits,
        },
      });
      run("check", "src", "lib");
      run("check", "--json", "src", "lib");
    };
    under({ coverage: { surface: 0.3, members: 0.3 }, unreached: { surface: 2 } });
    run("conformance", "--json", "src", "lib");
    under({ coverage: { surface: 0.4 } });
    under({ unreached: { members: 1 } });
    under({ conformance: { residue: 0 } });
  },
  { refused: true },
);

// What is there already names the aliases, the resolver and the folders to walk.
scenario(
  "infer over a repository that has a manifest",
  {
    "architecture.yaml": {
      aliases: { "@app": "src/app", "@lib": "src/lib" },
      resolve: { ...RESOLVE, unresolved: "error" },
      tree: {
        "@app/": { layout: "open", children: {} },
        "@lib/": { layout: "open", children: {} },
      },
    },
    "src/app/main.ts": 'import "../lib/util.js";\nexport {};\n',
    "src/lib/util.ts": "export {};\n",
    "other/aside.ts": "export {};\n",
  },
  ({ run }) => {
    run("infer", "--exhaustive");
    run("infer", "--exhaustive", "src/lib");
  },
);

finish("../../../goodbones-cli/tests/fixtures/cli-text.json");
