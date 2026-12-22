#!/usr/bin/env node
// Dev-only (epic #273, #276): what `goodbones-browser build` writes over small repositories, as a
// corpus the Rust `browse build` is held to: the three documents under `__goodbones/`, the exit
// code, stdout and stderr. The clock is pinned, so `generatedAt` is compared too.
//
//   pnpm run build:packages
//   node --experimental-strip-types scripts/rust-parity/dump-browse.mjs   # rewrites the corpus
//
// Replayed by `crates/goodbones-cli/src/browse_corpus_tests.rs`. This repository, the largest case, is
// `diff-bins.mjs`'s.

import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const self = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const bin = path.join(self, "packages/browser/build/esm/main.js");
const out = path.join(self, "crates/goodbones-cli/tests/fixtures/browse.json");
const { stringify } = await import(
  path.join(self, "packages/core/node_modules/yaml/dist/index.js")
);

const NOW = "2026-09-01T00:00:00.000Z";

// The e2e fixture is TypeScript whose relative imports say `.js`.
register(
  `data:text/javascript,${encodeURIComponent(`
    export const resolve = (specifier, context, next) =>
      next(specifier.startsWith(".") && context.parentURL?.endsWith(".ts")
        ? specifier.replace(/\\.js$/, ".ts") : specifier, context);
  `)}`,
);

const { typescript } = await import(path.join(self, "e2e/src/profile.ts"));
const { EVERY_FAMILY_ROOTS, everyFamilyFiles, everyFamilyManifest } = await import(
  path.join(self, "e2e/src/fixtures/every-family.ts")
);

const support = typescript.support({ zod: [], effect: ["Schema"] });

const everyFamily = {
  name: "the e2e browser fixture",
  roots: EVERY_FAMILY_ROOTS,
  files: {
    ...typescript.support({}),
    ...Object.fromEntries(
      Object.entries(everyFamilyFiles).map(([file, content]) => [
        file,
        typeof content === "string" ? content : typescript.render(content),
      ]),
    ),
    "architecture.yaml": stringify(everyFamilyManifest(typescript)),
  },
};

// No campaigns, and one of everything a node may say: an included file, aliases, a fragment,
// alternatives, captures, `reset`, `unrestricted`, `deny`, `importedBy`, a parity rule met and
// not, and each kind of edge there is. The names sort one way by code unit and another as
// `localeCompare` has it.
const everyNode = {
  name: "no campaigns, and every kind of node",
  roots: ["src"],
  files: {
    ...support,
    "architecture.yaml": `# The manifest is drawn as it is written: this comment too.
resolve:
  scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }]
  unresolved: error
  ignoreUnresolved: ["^virtual:"]
baseline: baseline.json
aliases:
  "@src": src
defs:
  shared-kit:
    allow: ["@src/kit/**", "shared.ts"]
    external: [zod]
exports:
  - { name: no-make, message: "No factories: {name}.", module: "src/kit/**", symbols: [make] }
graph:
  cycles: [{ name: no-cycles, message: "A cycle.", within: "src/**" }]
  orphans: [{ name: no-orphans, message: "An orphan.", within: "src/kit/**", entry: ["src/kit/a.ts"] }]
  reach:
    - { name: kit-reaches-no-feature, message: "The kit is below.", from: "src/kit/**", to: "src/features/**" }
tree:
  "@src/": { include: rules/src.yaml }
`,
    "rules/src.yaml": `message: "The source."
layout: open
imports:
  use: shared-kit
  message: "Not on the list: {name}."
children:
  "kit/":
    layout: open
    imports: { reset: true, message: "The kit stands alone.", allow: ["src/kit/**"] }
    importedBy: { message: "The kit is the features'.", allow: ["src/features/**"] }
    children: {}
  "features/":
    message: "One folder a feature."
    imports: { allow: ["node:fs"], external: [effect, unused-pkg] }
    children:
      "{feature}/":
        partial: true
        imports: { message: "One's own, and no other's.", allow: ["src/features/{feature}/**"] }
        children:
          "*.port.ts":
            requires: ["{base}-live.ts"]
            members: [{ message: "Not {name}.", subject: members, declares: [type], in: "*Port", allow: [find], probe: { source: "export type P = { x(): void }; export type AnyPort = { dump(): void };", name: dump } }]
          "*-live.ts": {}
          "index.ts|main.ts":
            surface: [{ message: "No default.", kinds: [default] }]
            imports:
              message: "Nothing private."
              deny: [{ match: ["src/features/*/private/**"], message: "Private: {name}." }]
  "wild/":
    layout: open
    imports: { unrestricted: true }
    children: {}
  "**/": { layout: open, children: {} }
`,
    "baseline.json": `${JSON.stringify(
      {
        version: 1,
        entries: [
          "surface|src/features/{feature}/index.ts/surface-0|src/features/cart/index.ts|default",
        ],
      },
      null,
      2,
    )}\n`,
    "shared.ts": "export const shared = 1;\n",
    "outside.ts": "export const outside = 1;\n",
    "src/app.ts": `import { a } from "./kit/a.js";\nimport { shared } from "../shared.js";\nimport { index } from "zod";\nimport { index as effect } from "effect";\nexport const app = [a, shared, index, effect];\n`,
    "src/kit/a.ts": `import { b } from "./b.js";\nimport { cart } from "../features/cart/index.js";\nexport const a = [b, cart];\n`,
    "src/kit/b.ts": `import { a } from "./a.js";\nexport const b = () => a;\nexport const make = 1;\n`,
    "src/kit/Zed.ts": "export const zed = 1;\n",
    "src/kit/über.ts": "export const uber = 1;\n",
    "src/features/cart/index.ts": [
      `import { readFileSync } from "node:fs";`,
      `import { join } from "node:path";`,
      `import * as Schema from "effect/Schema";`,
      `import { index } from "effect";`,
      `import { index as z } from "zod";`,
      `import { make } from "../../kit/b.js";`,
      `import { make as again } from "../../kit/b";`,
      `import { shared } from "../../../shared.js";`,
      `import { outside } from "../../../outside.js";`,
      `import { secret } from "./private/secret.js";`,
      `import { gone } from "./gone.js";`,
      `import { made } from "virtual:made";`,
      `export const cart = [readFileSync, join, Schema, index, z, make, again, shared, outside, secret, gone, made];`,
      `export default cart;`,
      ``,
    ].join("\n"),
    "src/features/cart/private/secret.ts": "export const secret = 1;\n",
    "src/features/cart/store.port.ts": "export type StorePort = { find(): void; dump(): void };\n",
    "src/features/cart/store.port-live.ts": `import type { StorePort } from "./store.port.js";\nexport const live: StorePort | null = null;\n`,
    "src/features/pay/bank.port.ts": "export type BankPort = { find(): void };\n",
    "src/features/pay/main.ts": `import { outside } from "../../../outside.js";\nimport "unlisted";\nexport const pay = outside;\n`,
    "src/wild/x.ts": `import { outside } from "../../outside.js";\nimport "zod";\nexport const x = outside;\n`,
    "node_modules/unlisted/package.json": `${JSON.stringify({ name: "unlisted", version: "1.0.0", main: "index.js" })}\n`,
    "node_modules/unlisted/index.js": "module.exports = 1;\n",
  },
};

// A file under two of the roots is walked, and judged, once for each.
const overlapping = [
  ["a root inside another", ["src", "src/kit"]],
  ["a root given twice", ["src", "src"]],
].map(([name, roots]) => ({ ...everyNode, name, roots }));

// Only the nudge weighs work done ahead of the plan, and a phase's own word on a touch, but the page loads the same manifest.
const ahead = {
  name: "an objective with its own onAhead",
  roots: ["src"],
  files: {
    "tsconfig.json": "{}\n",
    "architecture.yaml": `resolve:
  scopes: [{ files: "^src/", language: typescript, options: { tsconfig: tsconfig.json } }]
tree:
  "src/": { layout: open, children: {} }
campaigns:
  port:
    why: "Two languages."
    how: "Port one file at a time."
    scope: ["src/**"]
    onAhead: ratchet
    phases:
      - { id: fenced, intent: "Fenced off.", attested: true, onTouch: advise }
      - { id: ported, objectives: [port-it, no-todo], onTouch: paydown }
    objectives:
      port-it:
        holdout: file
        onAhead: ignore
        match: { path: { file: "\\\\.old\\\\.ts$" } }
        probes: { fires: [{ path: src/x.old.ts }], ignores: [{ path: src/x.ts }] }
      no-todo:
        holdout: file
        match: { content: { regex: TODO } }
        probes: { fires: [{ path: src/x.ts, source: "// TODO" }], ignores: [{ path: src/x.ts, source: "" }] }
`,
    "src/a.old.ts": "export const a = 1;\n",
    "src/b.ts": "// TODO\nexport const b = 1;\n",
  },
};

const LEDGER = ".architecture-campaigns/legacy-to-modern/out-of-legacy.json";

const unreadable = [
  // A folder in the ledger's place is unreadable to anyone the tests run as, root included.
  ["a folder where a ledger should be", { [`${LEDGER}/kept`]: "" }],
  ["a ledger that is not JSON", { [LEDGER]: "{ not json\n" }],
].map(([name, broken]) => ({ ...everyFamily, name, files: { ...everyFamily.files, ...broken } }));

// Repositories that run campaigns, with the ledgers the bin's own verbs wrote.
const recorded = JSON.parse(
  readFileSync(
    path.join(self, "crates/goodbones-campaigns/tests/fixtures/cli-campaigns.json"),
    "utf8",
  ),
);

const running = [
  ["the minimal campaign", "stale, and a renamed declaration"],
  ["sectors on a ladder", "a sector born"],
  ["files every sector shares", "the shared files grew"],
  ["scalar objectives", "conceded"],
  ["a ledger in the first layout", "read as the one objective's"],
].map(([name, what]) => {
  const { states } = recorded.find((one) => one.name === name);
  const last = states.findIndex((one) => one.what === what);
  if (last === -1) throw new Error(`no state "${what}" in "${name}"`);
  const files = {};
  for (const state of states.slice(0, last + 1)) {
    for (const [file, text] of Object.entries(state.files)) {
      if (text === null) delete files[file];
      else files[file] = text;
    }
  }
  return { name: `${name}, ${what}`, now: states[last].now, roots: ["src"], files };
});

const scenarios = [everyFamily, everyNode, ahead, ...overlapping, ...unreadable, ...running].map(
  ({ name, now = NOW, roots, files }) => {
    // The page names a repository by its folder, so the folder's name is fixed.
    const above = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-browse-")));
    const root = path.join(above, "repo");

    for (const [file, text] of Object.entries(files)) {
      mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
      writeFileSync(path.join(root, file), text);
    }

    const env = { ...process.env, ARCHITECTURE_NOW: now, LC_ALL: "C" };
    delete env.ARCHITECTURE_CONFIG;
    const { status, stdout, stderr } = spawnSync(
      process.execPath,
      [bin, "build", "--out", "site", ...roots],
      { cwd: root, env, encoding: "utf8" },
    );
    const said = (text) => text.replaceAll(root, "<repo>");
    const written = (document) => {
      const file = path.join(root, "site/__goodbones", `${document}.json`);
      return existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : null;
    };
    const documents = Object.fromEntries(
      ["atlas", "campaigns", "status"].map((one) => [one, written(one)]),
    );
    rmSync(above, { recursive: true, force: true });
    console.log(`${status}  ${name}${status === 0 ? "" : said(stderr).trimEnd()}`);

    return {
      name,
      now,
      roots,
      files,
      status,
      stdout: said(stdout),
      stderr: said(stderr),
      documents,
    };
  },
);

mkdirSync(path.dirname(out), { recursive: true });
writeFileSync(out, `${JSON.stringify(scenarios, null, 1)}\n`);
console.log(`${scenarios.length} scenarios written to ${path.relative(self, out)}`);
