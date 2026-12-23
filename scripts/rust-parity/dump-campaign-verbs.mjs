#!/usr/bin/env node
// Dev-only (epic #162, #174): what the TypeScript bin says and writes when the campaign verbs run,
// as a corpus the Rust tests replay. Each scenario is a repository and a list of steps; a step is
// the files changed by hand, the clock and the environment, one command, its exit code, stdout and
// stderr, and every file it wrote or removed.
//
//   pnpm run build:packages
//   node scripts/rust-parity/dump-campaign-verbs.mjs               # rewrites the corpus
//   node scripts/rust-parity/dump-campaign-verbs.mjs --bin <path>  # holds another bin to it
//
// Replayed by `crates/goodbones-cli/tests/campaign_verbs_corpus.rs`.

import { campaign, finish, lines, manifest, scenario, syntax } from "./verbs-corpus.mjs";

const THROWS = syntax("throw $X", "throw 1;");
const BY = ["--by", "me@example.com"];
const DIR = ".architecture-campaigns";

// ---------------------------------------------------------------- one sector, one campaign

scenario(
  "a ledger cleared and conceded",
  {
    "architecture.yaml": manifest({ "no-throw": campaign({ throws: THROWS }) }),
    "src/a.ts": "export function f() {\n  throw 1;\n}\nexport function g() {\n  throw 2;\n}\n",
    "src/b.ts": "throw 1;\n",
  },
  ({ write, at, read, run, runIn }) => {
    run("campaigns", "src");
    run("campaigns", "status", "--json", "src");
    run("campaigns", "status", "--sector", "scope", "src");
    run("objectives", "concede", "no-throw", "--reason", "early", ...BY, "src");
    run("objectives", "clear", "no-throw/nothing", "src");
    run("objectives", "clear", "no-throw/", "src");
    run("objectives", "clear", "no-throw/throws", "src");
    run("objectives", "clear", "src");
    run("objectives", "clear", "src");
    run("objectives", "concede", "no-throw", "--reason", "nothing new", ...BY, "src");
    at("2026-09-02T10:20:30.456Z");
    write({
      "src/a.ts":
        "export function renamed() {\n  throw 1;\n}\nexport function g() {\n  throw 22;\n}\n",
    });
    run("objectives", "clear", "src");
    write({
      "src/b.ts": "export {};\n",
      "src/c.ts": "export const c = () => {\n  throw 3;\n};\nthrow 4;\nthrow 4;\n",
      "src/é.ts": "throw 'ü';\n",
    });
    run("objectives", "clear", "src");
    run("campaigns", "status", "--sector", "scope", "--json", "src");
    runIn({ LC_ALL: "en_US.UTF-8" }, "campaigns", "status", "--sector", "scope", "src");
    run("objectives", "concede", "no-throw", "src");
    run("objectives", "concede", "no-throw", "--reason", "--by", "me", "src");
    run("objectives", "concede", "no-throw", "--reason", "why", "src");
    run("objectives", "concede", "no-throw", "--reason", "why", "--by", "", "src");
    run("objectives", "concede", "no-throw/other", "--reason", "why", ...BY, "src");
    run("objectives", "concede", "nope", "--reason", "why", ...BY, "src");
    run("objectives", "concede", "no-throw", "--reason", "why", ...BY, "--holdouts", "x, y", "src");
    run("objectives", "concede", "no-throw", "--reason", "why", ...BY, "--holdouts", "", "src");
    run("objectives", "concede", "no-throw", "--reason", "why", ...BY, "--sector", "other", "src");
    runIn(
      { GIT_AUTHOR_EMAIL: "env@example.com" },
      "campaigns",
      "concede",
      "no-throw/throws",
      "--reason",
      'a "deadline"',
      "src",
    );
    run("check", "--json", "src");
    // A ledger formatted by hand is written again in the family's own form.
    write({
      [`${DIR}/no-throw/throws.json`]: JSON.stringify(
        JSON.parse(read(`${DIR}/no-throw/throws.json`)),
      ),
    });
    run("objectives", "clear", "no-throw/throws", "src");
    write({ "src/a.ts": null, "src/c.ts": null, "src/é.ts": null });
    run("objectives", "clear", "src");
    run("campaigns", "src");
  },
);

scenario(
  "some holdouts conceded, and the rest left",
  {
    "architecture.yaml": manifest({
      files: campaign(
        {
          out: {
            holdout: "file",
            match: { path: { file: "/old/" } },
            probes: { fires: [{ path: "src/x/old/a.ts" }], ignores: [{ path: "src/a.ts" }] },
          },
        },
        { perimeter: { glob: ["src/*/"] } },
      ),
    }),
    "src/x/a.ts": "export {};\n",
    "src/y/a.ts": "export {};\n",
  },
  ({ write, run }) => {
    run("objectives", "clear", "src");
    write({
      "src/x/old/a.ts": "export {};\n",
      "src/x/old/b.ts": "export {};\n",
      "src/y/old/a.ts": "export {};\n",
      "src/y/old/b.ts": "export {};\n",
    });
    const concede = (...more) =>
      run("objectives", "concede", "files", "--reason", "r", ...BY, ...more, "src");
    concede("--holdouts", "x:old/a.ts");
    concede("--holdouts", "src/x:old/a.ts, old/nope.ts");
    concede("--holdouts", "src/x:old/a.ts");
    concede("--entries", "old/b.ts");
    concede("--sector", "src/y");
    write({ "src/y/old": null, "src/x/old/b.ts": null });
    run("objectives", "clear", "src");
    write({ "src/y": null });
    run("objectives", "clear", "src");
    run("campaigns", "status", "--sector", "src/x", "src");
  },
);

// ---------------------------------------------------------------- the ladder

const flag = { content: { regex: "flags\\.dualWrite" } };
const flagProbes = { fires: [{ path: "src/a.ts", source: "flags.dualWrite" }] };
const phases = (edit = {}) =>
  [
    { id: "domain", intent: "a domain", objectives: ["no-io"] },
    { id: "repository", objectives: ["no-knex", "has-migration"] },
    { id: "dual-write", objectives: ["has-flag"] },
    { id: "backfilled", intent: "rows copied", attested: true },
    { id: "cutover", objectives: ["no-flag"] },
    { id: "aggregates", intent: "Model refunds." },
  ].map((one) => ({ ...one, ...edit[one.id] }));
const ladder = (edit, match = "readFileSync($$$)") =>
  manifest({
    "billing-ddd": campaign(
      {
        "no-io": syntax(match, "readFileSync('x')"),
        "no-knex": syntax("knex($$$)", "knex('x')"),
        "has-migration": { holdout: "sector", sector: { has: { path: { file: "/migrations/" } } } },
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
        phases: phases(edit),
      },
    ),
  });

const IO = "export const r = () => readFileSync('a');\n";
const sectorFiles = {
  "src/billing/context.ts": "export const c = 1;\n",
  "src/billing/read.ts": IO,
  "src/orders/context.ts": "export const c = 1;\n",
  "src/orders/repo.ts": "export const r = () => knex('a');\n",
  "src/Zed/context.ts": "export const c = 1;\n",
  "src/Zed/migrations/1.ts": "export const m = 1;\n",
  "src/mud/a.ts": IO,
  "src/loose.ts": IO,
};

scenario(
  "a sector up the ladder, attested, and sent back",
  { "architecture.yaml": ladder(), ...sectorFiles },
  ({ write, at, run }) => {
    const attest = (...more) => run("campaigns", "attest", ...more, "src");
    const status = (sector) => {
      run("campaigns", "status", "--sector", sector, "src");
      run("campaigns", "status", "--sector", sector, "--json", "src");
    };
    status("billing");
    attest("Zed", "backfilled", "--reason", "ran", ...BY);
    run("objectives", "clear", "src");
    for (const sector of ["billing", "orders", "Zed", "legacy", "nobody"]) status(sector);
    run("campaigns", "src");
    run("campaigns", "--json", "src");
    at("2026-09-02T00:00:00Z");
    write({ "src/Zed/flag.ts": "export const f = flags.dualWrite;\n" });
    run("objectives", "clear", "src");
    attest("Zed", "backfilled");
    attest("Zed", "--reason", "ran", ...BY);
    attest("Zed", "backfilled", "--reason", "ran");
    attest("Zed", "nothing", "--reason", "ran", ...BY);
    attest("Zed", "cutover", "--reason", "ran", ...BY);
    attest("nobody", "backfilled", "--reason", "ran", ...BY);
    attest("billing", "backfilled", "--reason", "ran", ...BY);
    attest("Zed", "backfilled", "--reason", "ran", "--campaign", "other", ...BY);
    attest("Zed", "backfilled", "--reason", "ran", ...BY, "--evidence", "https://x.y/1");
    at("2026-09-03T00:00:00Z");
    status("Zed");
    run("objectives", "clear", "src");
    write({ "src/Zed/flag.ts": "export const f = 1;\n" });
    run("objectives", "clear", "src");
    status("Zed");
    run("campaigns", "note", "Zed", "--reason", "x", ...BY, "src");
    run("campaigns", "note", "Zed", "refunds\nnever write “invoices”", ...BY, "src");
    run("campaigns", "note", "billing", "a second sector", ...BY, "src");
    at("2026-09-04T00:00:00Z");
    run("campaigns", "note", "Zed", "😀".repeat(251), ...BY, "src");
    run("campaigns", "note", "Zed", "😀".repeat(250), ...BY, "src");
    run("campaigns", "note", "Zed", "no author", "src");
    run("campaigns", "note", "nobody", "text", ...BY, "src");
    run("campaigns", "note", "legacy", "in the mud", ...BY, "src");
    status("Zed");
    // Back below the attested phase: the holdout is not recorded by a clear, and is by a
    // concession, which revokes the attestation.
    write({ "src/Zed/io.ts": IO });
    run("objectives", "clear", "src");
    at("2026-09-05T00:00:00Z");
    run("objectives", "concede", "billing-ddd", "--reason", "back", ...BY, "src");
    run("objectives", "concede", "billing-ddd/no-io", "--reason", "back", ...BY, "src");
    status("Zed");
    run("check", "--json", "src");
    run("objectives", "clear", "src");
    write({ "src/Zed/io.ts": null });
    run("objectives", "clear", "src");
    attest("Zed", "backfilled", "--reason", "again", ...BY);
    run("objectives", "clear", "src");
    status("Zed");
    // One sector through several phases at once, one gone, one new.
    write({
      "src/billing/read.ts": null,
      "src/billing/migrations/1.ts": "export {};\n",
      "src/billing/flag.ts": "export const f = flags.dualWrite;\n",
      "src/orders": null,
      "src/new/context.ts": "export {};\n",
      "src/new/a.ts": IO,
    });
    run("objectives", "clear", "src");
    run("campaigns", "src");
  },
);

scenario(
  "a defined phase changed with a receipt",
  { "architecture.yaml": ladder(), ...sectorFiles },
  ({ write, at, run }) => {
    run("objectives", "clear", "src");
    at("2026-09-02T00:00:00Z");
    write({
      "src/billing/io.ts": "export const w = () => writeFileSync('a');\n",
      "src/billing/other.ts": IO,
    });
    // No receipt: the growth is left where it is.
    const widened = { objectives: ["no-io", "no-knex"] };
    const narrowed = { objectives: ["has-migration"] };
    write({ "architecture.yaml": ladder({ domain: widened, repository: narrowed }) });
    run("objectives", "clear", "billing-ddd/no-io", "src");
    const concessions = [
      { reason: "first", at: "2026-09-01", by: "me" },
      { reason: "the knex calls count from the start", at: "2026-09-02", by: "me" },
    ];
    write({
      "architecture.yaml": ladder({
        domain: { ...widened, concessions },
        repository: { ...narrowed, concessions },
      }),
    });
    run("objectives", "clear", "src");
    run("objectives", "clear", "src");
    run("check", "--json", "src");
  },
);

scenario(
  "a note past the cap",
  {
    "architecture.yaml": manifest({ "no-throw": campaign({ throws: THROWS }) }),
    "src/a.ts": "throw 1;\n",
  },
  ({ run }) => {
    for (let i = 0; i < 21; i += 1)
      run("campaigns", "note", "scope", `note ${String(i)}`, ...BY, "src");
    run("campaigns", "status", "--sector", "scope", "src");
  },
);

// ---------------------------------------------------------------- scalars

const shrink = (edit = {}) =>
  manifest({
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
          target: 30,
        },
        services: {
          holdout: "file",
          match: { path: { file: "service" } },
          probes: { fires: [{ path: "src/a/service.ts" }], ignores: [{ path: "src/a/port.ts" }] },
        },
        briefly: { measure: { files: true }, direction: "down", target: 2, until: "ported" },
      },
      {
        perimeter: { marker: "**/context.ts" },
        phases: [
          { id: "small", objectives: ["lines", "briefly"], ...edit.small },
          { id: "ported", grows: ["lines"], objectives: ["services"], ...edit.ported },
        ],
      },
    ),
    wiring: campaign({
      wired: {
        measure: { command: "cat count.txt", pattern: "n=(?<value>[\\d.]+)" },
        direction: "up",
        target: 9,
      },
    }),
  });

scenario(
  "scalar objectives",
  {
    "architecture.yaml": shrink(),
    "count.txt": "n=4\n",
    "src/a/context.ts": "export {};\n",
    "src/a/service.ts": lines(8),
    "src/b/context.ts": "export {};\n",
    "src/b/service.ts": lines(2),
  },
  ({ write, at, run }) => {
    const concede = (...more) =>
      run("objectives", "concede", ...more, "--reason", "needed", ...BY, "src");
    concede("shrink/lines");
    run("objectives", "clear", ...BY, "src");
    run("campaigns", "status", "--sector", "a", "src");
    run("campaigns", "status", "--sector", "b", "--json", "--campaign", "shrink", "src");
    at("2026-09-02T00:00:00Z");
    write({ "src/a/service.ts": lines(9) });
    run("objectives", "clear", ...BY, "src");
    concede("shrink/lines");
    write({ "src/a/service.ts": lines(12), "src/b/service.ts": lines(6), "count.txt": "n=3.25" });
    run("objectives", "clear", ...BY, "src");
    concede("shrink");
    concede("shrink/lines", "--holdouts", "a");
    concede("shrink/lines", "--sector", "b");
    concede("shrink/density", "--sector", "b");
    concede("shrink/lines");
    concede("wiring");
    run("objectives", "concede", "wiring", "--reason", "needed", ...BY, "src");
    write({ "count.txt": "nothing\n", "src/a/service.ts": lines(2) });
    run("campaigns", "status", "--sector", "scope", "src");
    run("objectives", "clear", "src");
    // Back in the first phase's window, its closed record is entered again.
    write({ "src/a/service.ts": lines(20) });
    run("objectives", "clear", "shrink", ...BY, "src");
    run("objectives", "clear", "shrink", "src");
    write({
      "architecture.yaml": shrink({
        small: {
          intent: "smaller",
          objectives: ["lines", "briefly", "density"],
          concessions: [{ reason: "density too", at: "2026-09-02", by: "me" }],
        },
      }),
      "src/a/service.ts": lines(25),
    });
    run("objectives", "clear", "shrink", ...BY, "src");
    write({ "src/b": null });
    run("objectives", "clear", "shrink", ...BY, "src");
    // Born again, at another size.
    write({ "src/b/context.ts": "export {};\n", "src/b/service.ts": lines(9) });
    run("objectives", "clear", "shrink", ...BY, "src");
    run("campaigns", "src");
  },
);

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
  ({ write, run }) => {
    run("objectives", "clear", ...BY, "src");
    run("campaigns", "status", "--sector", "src/one", "src");
    run("campaigns", "status", "--sector", "shared", "src");
    write({ "src/kit/b.ts": "throw 3;\n" });
    run("objectives", "clear", ...BY, "src");
    run("objectives", "concede", "shared/shared-clean", "--reason", "r", ...BY, "src");
    write({ "src/kit/b.ts": null, "src/kit/a.ts": "export {};\n" });
    run("objectives", "clear", ...BY, "src");
    run("campaigns", "status", "--sector", "src/two", "src");
  },
);

// ---------------------------------------------------------------- what a verb is asked

scenario(
  "arguments",
  {
    "architecture.yaml": manifest({
      one: campaign({ throws: THROWS, again: THROWS }),
      two: campaign({ throws: THROWS }),
    }),
    "src/a.ts": "throw 1;\n",
    "src/status/a.ts": "throw 1;\n",
    "lib/a.ts": "throw 1;\n",
    "packages/a.ts": "export {};\n",
  },
  ({ run }) => {
    for (const retired of ["init", "prune", "allow"]) run("campaigns", retired, "nowhere");
    run("campaigns", "nowhere");
    run("campaigns", "scope");
    run("campaigns", "status", "src", "nowhere");
    run("campaigns", "status", "--sector", "--json", "src");
    run("campaigns", "status", "--sector", "scope", "--campaign", "three", "src");
    run("campaigns", "status", "--sector", "scope", "--campaign", "two", "src");
    run("campaigns", "status", "--sector", "scope", "--campaign", "src");
    run("campaigns", "status", "--sector", "scope", "--json", "src");
    run("campaigns", "note", "scope", "which", ...BY, "src");
    run("campaigns", "attest", "scope", "x", "--reason", "r", ...BY, "src");
    run("objectives");
    run("objectives", "src");
    run("objectives", "status", "one");
    run("objectives", "concede", "--reason", "r", ...BY);
    run("objectives", "concede", "one", "--reason", "r", ...BY, "src");
    run("objectives", "concede", "one/throws/x", "--reason", "r", ...BY, "src");
    run("campaigns", "clear", "nowhere");
    run("campaigns", "clear", "two/throws", "src");
    run("objectives", "clear", "two", "src", "lib");
    run("objectives", "clear", "nowhere");
    run("campaigns", "--against", "x.yaml");
  },
);

scenario(
  "a policy with no campaigns",
  { "architecture.yaml": { ...manifest({}), campaigns: undefined }, "src/a.ts": "export {};\n" },
  ({ run }) => {
    run("campaigns");
    run("campaigns", "init");
    run("objectives");
    run("objectives", "clear", "nowhere");
  },
);

scenario(
  "a ledger in the first layout",
  {
    "architecture.yaml": manifest({ one: campaign({ throws: THROWS }) }),
    "src/a.ts": "throw 1;\n",
    "src/b.ts": "throw 1;\n",
  },
  ({ write, read, run }) => {
    run("objectives", "clear", "src");
    const [first, second] = JSON.parse(read(`${DIR}/one/throws.json`)).sectors.scope.holdouts;
    const old = {
      [DIR]: null,
      [`${DIR}/one.json`]: JSON.stringify({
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
      }),
    };
    write(old);
    run("campaigns", "status", "src");
    run("objectives", "clear", "src");
    // Cleared by its objective first, the old file is never read again, and never removed.
    write(old);
    run("objectives", "clear", "one/throws", "src");
    run("objectives", "clear", "src");
  },
);

scenario(
  "sectors named as numbers and paths",
  {
    "architecture.yaml": manifest({
      files: campaign({ throws: THROWS }, { perimeter: { marker: "**/context.ts" } }),
    }),
    "src/b c/context.ts": "throw 1;\n",
    "src/10/context.ts": "throw 1;\n",
    "src/9/context.ts": "throw 1;\n",
    "src/é/context.ts": "throw 1;\n",
  },
  ({ run }) => {
    run("objectives", "clear", "src");
    run("campaigns", "note", "b c", "x", ...BY, "src");
    run("campaigns", "note", "é", "x", ...BY, "src");
  },
);

scenario(
  "a ledger folder named through one that is not there",
  {
    "architecture.yaml": manifest(
      { "no-throw": campaign({ throws: THROWS }) },
      { ledger: "a/../kept", baseline: "a/../baseline.json" },
    ),
    "src/a.ts": "throw 1;\n",
  },
  ({ write, at, run }) => {
    run("objectives", "clear", "src");
    run("campaigns", "note", "scope", "first", ...BY, "src");
    at("2026-09-02T00:00:00Z");
    write({ "src/a.ts": "throw 1;\nthrow 2;\n" });
    // Growth is not cleared in, and a second note is left beside the first.
    run("objectives", "clear", "src");
    run("campaigns", "note", "scope", "second", ...BY, "src");
    run("check", "--json", "src");
    run("baseline", "src");
    run("check", "--json", "src");
  },
);

scenario(
  "a file two declarations' sectors share, and a ratio over nothing",
  {
    "architecture.yaml": manifest({
      classes: campaign(
        {
          "no-todo": {
            holdout: "file",
            match: { content: { regex: "TODO" } },
            probes: { fires: [{ path: "src/a.ts", source: "// TODO" }] },
          },
          "no-call": syntax("legacyCall()", "legacyCall();"),
        },
        {
          perimeter: {
            match: { exports: { declares: ["class"] } },
            holdout: "declaration",
            probes: { fires: [{ path: "src/a.ts", source: "export class A {}" }] },
          },
        },
      ),
      density: campaign(
        {
          any: {
            measure: {
              ratio: {
                of: { report: { file: ["any.txt"], format: "tsc" } },
                per: { lines: true },
                scale: 1000,
              },
            },
            direction: "down",
            probes: {
              fires: [
                {
                  path: "src/a.ts",
                  source: "a\n",
                  report: [{ line: 1, column: 1, code: "TS7006", message: "any" }],
                },
              ],
            },
          },
        },
        { perimeter: { glob: ["src/*/"] } },
      ),
    }),
    "any.txt": "src/full/b.ts(1,1): error TS7006: any\nsrc/full/b.ts(1,5): error TS7006: any\n",
    // Two sectors in one file, so what is of the whole file is neither's, and what is in a class is
    // its own; one, and it is that one's.
    "src/pair.ts":
      "// TODO\nexport class A {}\nexport class B {\n  static {\n    legacyCall();\n  }\n}\n",
    "src/single.ts": "// TODO\nexport class C {}\n",
    "src/full/a.ts": lines(4),
    "src/full/b.ts": lines(1),
    "src/void/a.ts": "",
  },
  ({ run }) => {
    run("objectives", "clear", "src");
    run("campaigns", "src");
    run("campaigns", "--json", "src");
    run("check", "src");
  },
);

finish("campaign-verbs.json");
