#!/usr/bin/env node
// Dev-only (epic #162, #172): what the TypeScript bin says of repositories that run campaigns,
// with ledgers its own verbs wrote, as a corpus the Rust tests replay. Each scenario is a list of
// states; a state is the files changed since the last one, the clock, and for each command its
// exit code, stdout and stderr.
//
//   pnpm run build:packages
//   node scripts/rust-parity/dump-cli-campaigns.mjs   # rewrites the corpus
//
// Replayed by `crates/goodbones-cli/tests/campaigns_corpus.rs` (the bin) and by
// `crates/goodbones-campaigns/tests/ledger_bytes.rs` (every ledger, read and written back).

import { spawnSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const self = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const bin = path.join(self, "packages/cli/build/esm/main.js");
const out = path.join(self, "crates/goodbones-campaigns/tests/fixtures/cli-campaigns.json");
const { stringify } = await import(
  path.join(self, "packages/core/node_modules/yaml/dist/index.js")
);

const mapper = (name) =>
  import(
    path.join(
      self,
      "packages/campaigns/build/esm/modules/ledgers/infrastructure/repositories",
      `${name}.mapper.js`,
    )
  );
const ledgers = await mapper("ledger");
const records = await mapper("sector-record");
const plans = await mapper("plan");

// A ledger file as its repository saves it again once read. The order of keys is the schema's
// then, which is not always the one a verb wrote it in the first time (a note's is not).
const resaved = (at, text) => {
  const pick = at.includes("/sectors/")
    ? [records.decodeSectorRecord, records.serializeSectorRecord]
    : at.endsWith("/plan.json")
      ? [plans.decodePlanRecord, plans.serializePlanRecord]
      : ledgers.isMeasureLedger(JSON.parse(text))
        ? [ledgers.decodeMeasureLedger, ledgers.serializeMeasureLedger]
        : [ledgers.decodeLedger, ledgers.serializeLedger];
  return pick[1](pick[0](JSON.parse(text)).success);
};

const NOW = "2026-09-01T00:00:00Z";

const treeOf = (root, under = "") =>
  Object.fromEntries(
    readdirSync(path.join(root, under), { withFileTypes: true })
      .sort((a, b) => (a.name < b.name ? -1 : 1))
      .flatMap((entry) => {
        const at = path.posix.join(under, entry.name);
        return entry.isDirectory()
          ? Object.entries(treeOf(root, at))
          : [[at, readFileSync(path.join(root, at), "utf8")]];
      }),
  );

const scenarios = [];

const scenario = (name, files, play, round = true) => {
  const root = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-campaigns-")));
  const states = [];
  let last = {};
  let now = NOW;

  const run = (args) => {
    const env = { ...process.env, ARCHITECTURE_NOW: now, LC_ALL: "C" };
    delete env.ARCHITECTURE_CONFIG;
    const done = spawnSync(process.execPath, [bin, ...args], { cwd: root, encoding: "utf8", env });
    return {
      args,
      status: done.status,
      stdout: done.stdout.replaceAll(root, "<repo>"),
      stderr: done.stderr.replaceAll(root, "<repo>"),
    };
  };

  const write = (changed) => {
    for (const [at, text] of Object.entries(changed)) {
      const full = path.join(root, at);
      if (text === null) rmSync(full, { recursive: true, force: true });
      else {
        mkdirSync(path.dirname(full), { recursive: true });
        writeFileSync(full, typeof text === "string" ? text : stringify(text));
      }
    }
  };

  const steps = {
    write,
    at: (instant) => {
      now = instant;
    },
    read: (at) => readFileSync(path.join(root, at), "utf8"),
    // A verb that writes: it has to have worked, or the scenario says nothing.
    verb: (...args) => {
      const done = run(args);
      if (done.status !== 0)
        throw new Error(`${name}: ${args.join(" ")}\n${done.stdout}${done.stderr}`);
    },
    compare: (what, ...explained) => {
      const tree = treeOf(root);
      const files = {};
      for (const [at, text] of Object.entries(tree)) if (last[at] !== text) files[at] = text;
      for (const at of Object.keys(last)) if (!(at in tree)) files[at] = null;
      last = tree;
      const again = {};
      if (round) {
        for (const [at, text] of Object.entries(files)) {
          if (text === null || !at.startsWith(".architecture-campaigns/")) continue;
          const saved = resaved(at, text);
          if (saved !== text) again[at] = saved;
        }
      }
      states.push({
        what,
        now,
        files,
        ...(Object.keys(again).length === 0 ? {} : { resaved: again }),
        runs: [
          ["check", "--json", "src"],
          ["check", "src"],
          ["conformance", "--json", "src"],
          ["conformance", "src"],
          ...explained.map((file) => ["explain", file, "src"]),
        ].map(run),
      });
    },
  };

  try {
    write({ "tsconfig.json": "{}\n", ...files });
    play(steps);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }

  scenarios.push({ name, states });

  // A refusal nothing meant is a scenario that compares one sentence ten times.
  for (const { what, runs } of states) {
    const refused = runs.find((one) => one.stderr.includes("Invalid:"));
    if (refused !== undefined) console.log(`refused: ${name} · ${what}\n${refused.stderr}`);
  }
};

const manifest = (campaigns, extra = {}) => ({
  resolve: {
    scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
    unresolved: "off",
  },
  campaigns,
  tree: { "src/": { layout: "open", children: {} } },
  ...extra,
});

const campaign = (objectives, extra = {}) => ({
  title: "A campaign",
  why: "Because of the mud. It is deep.",
  how: "Dig.",
  scope: ["src/**"],
  staleAfter: "14d",
  objectives,
  ...extra,
});

const syntax = (pattern, source, extra = {}) => ({
  intent: `No ${pattern}. None at all.`,
  holdout: "match",
  match: { syntax: { pattern } },
  probes: { fires: [{ path: "src/a.ts", source }] },
  ...extra,
});

const lines = (count) =>
  Array.from({ length: count }, (_, i) => `export const a${String(i)} = ${String(i)};`).join("\n") +
  "\n";

const THROWS = syntax("throw $X", "throw 1;");

// ---------------------------------------------------------------- one sector

scenario(
  "the minimal campaign",
  {
    "architecture.yaml": manifest({
      "no-throw": campaign({ throws: THROWS }, { owner: "@team/platform", onComplete: "remove" }),
      legacy: campaign({
        out: {
          holdout: "file",
          match: { path: { file: "^src/legacy/" } },
          probes: { fires: [{ path: "src/legacy/a.ts" }], ignores: [{ path: "src/a.ts" }] },
        },
        declared: syntax("throw $X", "function f() { throw 1; }", { holdout: "declaration" }),
      }),
    }),
    "src/a.ts":
      "export function f() {\n  throw 1;\n}\nexport function g() {\n  throw 2;\n  throw 2;\n}\n",
    "src/legacy/b.ts": "export const b = 1;\n",
    "src/é.ts": "throw 'ü';\n",
  },
  ({ write, at, verb, read, compare }) => {
    compare("no ledger", "src/a.ts", "src/legacy/b.ts", "tsconfig.json");
    verb("objectives", "clear", "src");
    compare("cleared", "src/a.ts", "src/é.ts");
    write({ "src/c.ts": "export const c = () => {\n  throw 3;\n};\n" });
    compare("a new hit", "src/c.ts");
    at("2026-09-03T10:20:30.456Z");
    verb("objectives", "concede", "no-throw", "--reason", "a deadline", "--by", "me", "src");
    compare("one campaign conceded");
    verb("objectives", "concede", "legacy/declared", "--reason", "a deadline", "--by", "me", "src");
    compare("both conceded");
    write({ "src/a.ts": "// moved\nexport function h() {\n  throw 1;\n}\n" });
    compare("stale, and a renamed declaration");
    at("2026-09-05T00:00:00Z");
    verb("objectives", "clear", "src");
    compare("cleared again");
    at("2026-09-19T00:00:00Z");
    compare("on the last day before a stall");
    at("2026-09-19T00:00:01Z");
    compare("stalled");
    const ledger = ".architecture-campaigns/no-throw/throws.json";
    const before = read(ledger);
    write({ [ledger]: before.replace(/"initial": \d+/, '"initial": 40') });
    compare("arithmetic");
    write({
      [ledger]: before,
      "src/a.ts": null,
      "src/c.ts": null,
      "src/é.ts": "export {};\n",
      "src/legacy/b.ts": null,
    });
    verb("objectives", "clear", "src");
    compare("complete");
  },
);

// ---------------------------------------------------------------- the ladder

const flag = { content: { regex: "flags\\.dualWrite" } };
const flagProbes = { fires: [{ path: "src/a.ts", source: "flags.dualWrite" }] };
const ladder = (change = (one) => one) =>
  manifest({
    "billing-ddd": change(
      campaign(
        {
          "no-io": syntax("readFileSync($$$)", "readFileSync('x')"),
          "no-knex": syntax("knex($$$)", "knex('x')"),
          "has-migration": {
            holdout: "sector",
            sector: { has: { path: { file: "/migrations/" } } },
          },
          "has-flag": {
            holdout: "sector",
            until: "cutover",
            sector: { has: flag },
            probes: flagProbes,
          },
          "no-flag": { holdout: "file", match: flag, probes: flagProbes },
        },
        {
          scope: "src/**",
          legacy: "src/mud/**",
          perimeter: { marker: "**/context.ts" },
          phases: [
            { id: "domain", intent: "a domain", objectives: ["no-io"] },
            { id: "repository", objectives: ["no-knex", "has-migration"] },
            { id: "dual-write", objectives: ["has-flag"] },
            { id: "backfilled", intent: "rows copied", attested: true },
            { id: "cutover", objectives: ["no-flag"] },
            { id: "aggregates", intent: "Model refunds." },
          ],
        },
      ),
    ),
  });

scenario(
  "sectors on a ladder",
  {
    "architecture.yaml": ladder(),
    "src/billing/context.ts": "export const c = 1;\n",
    "src/billing/read.ts": "export const r = () => readFileSync('a');\n",
    "src/orders/context.ts": "export const c = 1;\n",
    "src/orders/repo.ts": "export const r = () => knex('a');\n",
    "src/Zed/context.ts": "export const c = 1;\n",
    "src/Zed/migrations/1.ts": "export const m = 1;\n",
    "src/mud/a.ts": "export const r = () => readFileSync('a');\n",
    "src/loose.ts": "export const r = () => readFileSync('a');\n",
  },
  ({ write, at, verb, read, compare }) => {
    compare(
      "no ledger",
      "src/billing/read.ts",
      "src/orders/repo.ts",
      "src/mud/a.ts",
      "src/loose.ts",
    );
    verb("objectives", "clear", "src");
    compare("cleared", "src/billing/read.ts", "src/Zed/context.ts", "src/mud/a.ts");
    write({ "src/billing/read.ts": "export const r = 1;\n" });
    compare("a sector moved on");
    at("2026-09-02T00:00:00Z");
    verb("objectives", "clear", "src");
    write({ "src/Zed/flag.ts": "export const f = flags.dualWrite;\n" });
    compare("the window's residue met");
    verb("objectives", "clear", "src");
    compare("at the attested phase", "src/Zed/flag.ts");
    verb("campaigns", "attest", "Zed", "backfilled", "--reason", "ran", "--by", "me", "src");
    verb("objectives", "clear", "src");
    compare("attested, and past a closed window", "src/Zed/flag.ts");
    write({ "src/Zed/flag.ts": "export const f = 1;\n" });
    verb("objectives", "clear", "src");
    compare("at the open phase", "src/Zed/flag.ts");
    verb("campaigns", "note", "Zed", "refunds never write invoices", "--by", "me", "src");
    compare("noted");
    write({ "src/Zed/io.ts": "export const r = () => readFileSync('a');\n" });
    compare("a regression", "src/Zed/io.ts");
    verb("objectives", "concede", "billing-ddd/no-io", "--reason", "back", "--by", "me", "src");
    compare("a regression conceded", "src/Zed/io.ts");
    write({
      "src/new/context.ts": "export const c = 1;\n",
      "src/new/a.ts": "readFileSync('b');\n",
    });
    compare("a sector born");
    write({ "src/new": null, "src/orders": null });
    compare("a sector gone");
    const plan = ".architecture-campaigns/billing-ddd/plan.json";
    const kept = read(plan);
    write({
      "architecture.yaml": ladder((one) => ({
        ...one,
        phases: one.phases.map((phase) =>
          phase.id === "repository" ? { ...phase, objectives: ["no-knex"] } : phase,
        ),
        objectives: Object.fromEntries(
          Object.entries(one.objectives).filter(([id]) => id !== "has-migration"),
        ),
      })),
    });
    compare("a defined phase changed with no receipt");
    write({
      "architecture.yaml": ladder((one) => ({
        ...one,
        phases: one.phases.map((phase) =>
          phase.id === "repository"
            ? {
                ...phase,
                objectives: ["no-knex"],
                concessions: [{ reason: "less", at: "2026-09-04", by: "me" }],
              }
            : phase.id === "aggregates"
              ? { ...phase, intent: "Split refunds." }
              : phase,
        ),
        objectives: Object.fromEntries(
          Object.entries(one.objectives).filter(([id]) => id !== "has-migration"),
        ),
      })),
    });
    compare("a defined phase changed with one, and an open one refined");
    write({
      "architecture.yaml": ladder((one) => ({
        ...one,
        phases: [one.phases[1], one.phases[0], ...one.phases.slice(2)],
      })),
    });
    compare("two phases swapped");
    write({ "architecture.yaml": ladder(), [plan]: kept.replace(/"version": 2/, '"version": 1') });
    compare("a version 1 plan");
  },
);

// ---------------------------------------------------------------- shared files

scenario(
  "files every sector shares",
  {
    "architecture.yaml": manifest({
      shared: campaign(
        {
          "shared-clean": { ...THROWS, over: "shared" },
          "own-clean": syntax("debug($$$)", "debug(1)"),
          lines: { measure: { lines: true }, direction: "down", over: "shared", target: 1 },
        },
        {
          shared: ["src/kit/**"],
          perimeter: { glob: ["src/*/"] },
          phases: [
            { id: "first", objectives: ["shared-clean", "lines"] },
            { id: "second", objectives: ["own-clean"] },
          ],
        },
      ),
    }),
    "src/kit/a.ts": "throw 1;\n\nthrow 2;\n",
    "src/one/a.ts": "debug(1);\nthrow 1;\n",
    "src/two/a.ts": "export {};\n",
  },
  ({ write, verb, compare }) => {
    compare("no ledger", "src/kit/a.ts", "src/one/a.ts");
    verb("objectives", "clear", "src");
    compare("cleared", "src/kit/a.ts", "src/one/a.ts");
    write({ "src/kit/b.ts": "throw 3;\n" });
    compare("the shared files grew");
    write({ "src/kit/b.ts": null, "src/kit/a.ts": "export {};\n" });
    verb("objectives", "clear", "src");
    compare("the shared files are met", "src/kit/a.ts", "src/one/a.ts");
  },
);

// ---------------------------------------------------------------- scalars

scenario(
  "scalar objectives",
  {
    "architecture.yaml": manifest({
      shrink: campaign(
        {
          lines: {
            intent: "Fewer lines.",
            measure: { lines: true },
            direction: "down",
            target: 3,
            tolerance: 1,
          },
          density: {
            measure: { ratio: { of: { lines: true }, per: { files: true }, scale: 10 } },
            direction: "up",
          },
          services: {
            holdout: "file",
            match: { path: { file: "service" } },
            probes: { fires: [{ path: "src/a/service.ts" }], ignores: [{ path: "src/a/port.ts" }] },
          },
        },
        {
          perimeter: { marker: "**/context.ts" },
          phases: [
            { id: "small", objectives: ["lines"] },
            { id: "ported", grows: ["lines"], objectives: ["services"] },
          ],
        },
      ),
      wiring: campaign({
        wired: {
          measure: { command: "cat count.txt", pattern: "n=(?<value>\\d+)" },
          direction: "up",
          target: 9,
        },
      }),
    }),
    "count.txt": "n=4\n",
    "src/a/context.ts": "export {};\n",
    "src/a/service.ts": lines(8),
    "src/b/context.ts": "export {};\n",
    "src/b/service.ts": lines(2),
  },
  ({ write, at, verb, compare }) => {
    compare("no ledger", "src/a/service.ts", "src/b/service.ts");
    verb("objectives", "clear", "src");
    compare("cleared", "src/a/service.ts", "src/b/service.ts");
    write({ "src/a/service.ts": lines(9) });
    compare("within the tolerance");
    write({ "src/a/service.ts": lines(12), "src/b/service.ts": lines(6) });
    compare("growth, and growth the phase expects");
    at("2026-09-02T00:00:00Z");
    verb("objectives", "concede", "shrink/lines", "--reason", "needed", "--by", "me", "src");
    compare("conceded");
    write({ "src/a/service.ts": lines(2) });
    compare("improved");
    verb("objectives", "clear", "src");
    compare("cleared, and the second phase entered", "src/a/service.ts");
    write({ "count.txt": "nothing\n" });
    compare("a command that prints no number");
  },
);

// ---------------------------------------------------------------- reports

const REPORTED = {
  fires: [
    {
      path: "src/a.ts",
      source: "export const a = 1;\n",
      report: [{ line: 1, code: "TS1", message: "m" }],
    },
  ],
};
const report = (term) => ({ holdout: "match", match: { report: term }, probes: REPORTED });

scenario(
  "reports",
  {
    "architecture.yaml": manifest({
      typed: campaign({
        tsc: report({ command: ["cat one.txt", "cat two.txt"], format: "tsc" }),
        lint: report({ file: "lint.json", format: "eslint" }),
        count: {
          measure: { report: { file: "lint.json", format: "eslint" } },
          direction: "down",
          probes: REPORTED,
        },
      }),
    }),
    "one.txt": "src/a.ts(2,10): error TS1: Bad thing.\n",
    "two.txt": "src/a.ts(2,10): error TS1: Bad thing.\nsrc/b.ts(1,1): error TS2: Worse.\n",
    "lint.json": JSON.stringify([
      { filePath: "src/a.ts", messages: [{ ruleId: "no-x", message: "x", line: 1, column: 1 }] },
    ]),
    "src/a.ts": "export function f() {\n  return nope;\n}\n",
    "src/b.ts": "export const b = 1;\n",
  },
  ({ write, verb, compare }) => {
    compare("no ledger", "src/a.ts");
    verb("objectives", "clear", "src");
    compare("cleared", "src/a.ts");
    write({ "one.txt": "", "two.txt": "" });
    compare("fixed");
    write({ "lint.json": null });
    compare("a report that cannot be had", "src/a.ts");
  },
);

// ---------------------------------------------------------------- an end state, widened files

scenario(
  "an end state over sectors",
  {
    "architecture.yaml": manifest({
      nest: campaign(
        {
          js: {
            holdout: "file",
            match: { path: { file: "\\.js$" } },
            probes: { fires: [{ path: "src/a/a.js" }], ignores: [{ path: "src/a/a.ts" }] },
          },
        },
        {
          scope: { path: "src/**", extensions: [".js"] },
          perimeter: { glob: ["src/*/"] },
          phases: [
            { id: "typed", objectives: ["js"] },
            {
              id: "layered",
              objectives: [],
              endState: {
                "~/": {
                  message: "closed",
                  children: {
                    "port.ts": {},
                    "domain/": {
                      layout: "open",
                      children: {},
                      imports: { allow: ["~/domain/"], message: "the domain is alone" },
                    },
                  },
                },
              },
            },
          ],
        },
      ),
    }),
    "src/a/port.ts": "export const p = 1;\n",
    "src/a/old.js": "module.exports = 1;\n",
    "src/b/port.ts": "export const p = 1;\n",
    "src/b/domain/x.ts": 'import { p } from "../port.js";\nexport default p;\n',
    "src/b/stray.ts": "export const s = 1;\n",
  },
  ({ write, verb, compare }) => {
    compare("no ledger", "src/a/old.js", "src/b/domain/x.ts");
    verb("objectives", "clear", "src");
    compare("cleared", "src/a/old.js", "src/b/domain/x.ts");
    write({ "src/b/stray.ts": null, "src/a/old.js": null });
    compare("a file gone");
    verb("objectives", "clear", "src");
    compare("cleared again");
  },
);

// ---------------------------------------------------------------- perimeters

scenario(
  "a sector per file, per project, and one nested in another",
  {
    "architecture.yaml": manifest({
      files: campaign({ throws: THROWS }, { perimeter: "file" }),
      projects: campaign({ throws: THROWS }, { perimeter: "nx" }),
      nested: campaign({ throws: THROWS }, { perimeter: { glob: ["src/*/", "src/a/in/"] } }),
      matched: campaign(
        { throws: THROWS },
        {
          perimeter: {
            match: { exports: { kinds: ["default"] } },
            holdout: "declaration",
            probes: { fires: [{ path: "src/a.ts", source: "export default function A() {}" }] },
          },
        },
      ),
    }),
    "src/a/package.json": '{ "name": "@x/a" }\n',
    "src/a/a.ts": "export default function A() {\n  throw 1;\n}\n",
    "src/a/in/b.ts": "throw 1;\n",
    "src/b/project.json": '{ "name": "b" }\n',
    "src/b/b.ts": "throw 2;\n",
  },
  ({ compare }) => compare("no ledger", "src/a/a.ts", "src/a/in/b.ts"),
);

// ---------------------------------------------------------------- beside the other families

scenario(
  "a campaign beside a baseline and a limit",
  {
    "architecture.yaml": manifest(
      { "no-throw": campaign({ throws: THROWS }) },
      {
        baseline: "baseline.json",
        tree: { "src/": { message: "closed", children: { "a.ts": {} } } },
      },
    ),
    "src/a.ts": "throw 1;\n",
    "src/b.ts": "export {};\n",
  },
  ({ write, verb, compare }) => {
    compare("a violation and a hit");
    verb("baseline", "src");
    compare("a baselined violation and a hit");
    verb("objectives", "clear", "src");
    compare("both carried", "src/b.ts");
    write({ "src/b.ts": null, "src/a.ts": "export {};\n" });
    compare("a stale baseline and a stale ledger");
  },
);

// ---------------------------------------------------------------- what a load refuses

scenario(
  "ledgers a load refuses",
  {
    "architecture.yaml": manifest({
      one: campaign({ throws: THROWS }),
      two: campaign({ lines: { measure: { lines: true }, direction: "down" }, throws: THROWS }),
    }),
    "src/a.ts": "throw 1;\n",
  },
  ({ write, verb, read, compare }) => {
    verb("objectives", "clear", "src");
    const dir = ".architecture-campaigns";
    const holdouts = read(`${dir}/one/throws.json`);
    const measure = read(`${dir}/two/lines.json`);
    const record = read(`${dir}/one/sectors/scope.json`);
    const plan = read(`${dir}/one/plan.json`);
    const broken = (what, at, text, back) => {
      write({ [at]: text });
      compare(what);
      write({ [at]: back });
    };
    broken("a scalar's ledger under a holdout", `${dir}/one/throws.json`, measure, holdouts);
    broken("a holdout's ledger under a scalar", `${dir}/two/lines.json`, holdouts, measure);
    broken(
      "another campaign's",
      `${dir}/one/throws.json`,
      holdouts.replace('"one"', '"other"'),
      holdouts,
    );
    broken(
      "an undecodable ledger",
      `${dir}/one/throws.json`,
      holdouts.replace('"holdouts"', '"holds"'),
      holdouts,
    );
    broken(
      "a direction that changed",
      `${dir}/two/lines.json`,
      measure.replace('"down"', '"up"'),
      measure,
    );
    broken(
      "an undecodable scalar",
      `${dir}/two/lines.json`,
      measure.replace('"recorded"', '"said"'),
      measure,
    );
    broken(
      "a misplaced record",
      `${dir}/one/sectors/scope.json`,
      record.replace('"one"', '"other"'),
      record,
    );
    broken("an undecodable record", `${dir}/one/sectors/scope.json`, "{}", record);
    broken("an undecodable plan", `${dir}/one/plan.json`, "{}", plan);
    broken("a misplaced plan", `${dir}/one/plan.json`, plan.replace('"one"', '"other"'), plan);
    // Beside no ledger of the objective's own, a file where the first layout kept one.
    write({ [`${dir}/one/throws.json`]: null, [`${dir}/one.json`]: holdouts });
    compare("a ledger of today's layout where the first one's was");
    write({ [`${dir}/one.json`]: '{ "version": 9 }' });
    compare("one that is not");
  },
  // Broken on purpose: nothing here is read to be saved.
  false,
);

scenario(
  "a ledger in the first layout",
  {
    "architecture.yaml": manifest({ one: campaign({ throws: THROWS }) }),
    "src/a.ts": "throw 1;\n",
    "src/b.ts": "throw 1;\n",
  },
  ({ write, verb, read, compare }) => {
    verb("objectives", "clear", "src");
    const dir = ".architecture-campaigns";
    const [first, second] = JSON.parse(read(`${dir}/one/throws.json`)).sectors.scope.holdouts;
    const old = {
      version: 1,
      id: "one",
      created: "2026-08-01T00:00:00.000Z",
      initial: 4,
      fixed: 3,
      lastProgress: "2026-08-20T00:00:00.000Z",
      regressions: [
        { at: "2026-08-21T00:00:00.000Z", by: "me", delta: 1, reason: "why", entries: [second] },
      ],
      entries: [first, second],
    };
    write({ [dir]: null, [`${dir}/one.json`]: JSON.stringify(old) });
    compare("read as the one objective's", "src/a.ts");
    write({ [`${dir}/one.json`]: JSON.stringify({ ...old, initial: 5 }) });
    compare("whose arithmetic does not hold");
    write({ [`${dir}/one.json`]: JSON.stringify({ ...old, id: undefined }) });
    compare("undecodable");
  },
  false,
);

scenario(
  "a number with every digit a double has",
  {
    "architecture.yaml": manifest({
      wide: campaign({
        wired: { measure: { command: "cat count.txt" }, direction: "down" },
        thirds: {
          measure: { ratio: { of: { lines: true }, per: { files: true }, scale: 1e11 } },
          direction: "down",
        },
      }),
    }),
    "count.txt": "109155366714.74725\n",
    "src/a.ts": lines(2),
    "src/b.ts": lines(1),
    "src/c.ts": lines(1),
  },
  ({ write, verb, compare }) => {
    verb("objectives", "clear", "src");
    compare("cleared");
    write({ "count.txt": "109155366714.84725\n" });
    compare("growth in the first decimal");
  },
);

// Doubles of every magnitude and the ones near where the notation changes, as JSON.stringify
// writes them, each with its bits. The generator is fixed, so the file is the same every time.
const numbers = [];
const view = new DataView(new ArrayBuffer(8));
const number = (value) => {
  if (!Number.isFinite(value) || Object.is(value, -0)) return;
  view.setFloat64(0, value);
  numbers.push(`${view.getBigUint64(0).toString(16).padStart(16, "0")} ${JSON.stringify(value)}`);
};
let seed = 0x9e3779b97f4a7c15n;
const random = () => {
  seed ^= BigInt.asUintN(64, seed << 13n);
  seed ^= seed >> 7n;
  seed ^= BigInt.asUintN(64, seed << 17n);
  return seed;
};
const unit = () => Number(random() >> 11n) / 2 ** 53;
for (const one of [0, 1, -1, 100, 0.1, 1e-6, 1e-7, 1.5e-7, 1e20, 1e21, 123456789012345680000])
  number(one);
for (const one of [2 ** 53, 5e-324, Number.MAX_VALUE, 109155366714.74725]) number(one);
for (let i = 0; i < 2000; i += 1) {
  number(unit() * 1000);
  number(unit() * 10 ** (Math.floor(unit() * 30) - 8));
  view.setBigUint64(0, random());
  number(view.getFloat64(0));
}
writeFileSync(path.join(path.dirname(out), "numbers.txt"), `${numbers.join("\n")}\n`);

writeFileSync(out, `${JSON.stringify(scenarios, null, 2)}\n`);
console.log(
  `${scenarios.length} scenarios, ${scenarios.reduce((n, one) => n + one.states.length, 0)} states`,
);
