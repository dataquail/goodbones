#!/usr/bin/env node
// Dev-only (epic #162, #174): what the TypeScript bin says, and concedes, when the nudge and the
// history run over git repositories: both modes, the ladder, work ahead, hotfixes, refs that are
// not there, paths git quotes, and a policy below the top of its repository.
//
//   pnpm run build:packages
//   node scripts/rust-parity/dump-nudge.mjs               # rewrites the corpus
//   node scripts/rust-parity/dump-nudge.mjs --bin <path>  # holds another bin to it
//
// Replayed by `crates/goodbones-cli/tests/campaign_verbs_corpus.rs`.

import { campaign, finish, lines, manifest, scenario, syntax } from "./verbs-corpus.mjs";

const THROWS = syntax("throw $X", "throw 1;");
const BY = ["--by", "me@example.com"];
const IGNORED = { ".gitignore": "node_modules/\n" };

/** The nudge in both modes, as text and as JSON. */
const nudges =
  (run) =>
  (base, ...more) => {
    for (const mode of base === undefined ? [[]] : [[], ["--base", base]]) {
      run("campaigns", "status", "--changed", ...mode, ...more, "src");
      run("campaigns", "status", "--changed", ...mode, ...more, "--json", "src");
    }
  };

const started = ({ git, commit, run }) => {
  git("init", "-q", "-b", "main");
  run("objectives", "clear", "src");
  commit("feat: start");
};

const fn = (name, ...body) =>
  `export function ${name}() {\n${body.map((l) => `  ${l}\n`).join("")}}\n`;

// ---------------------------------------------------------------- one sector, no phases

for (const onTouch of ["advise", "ratchet", "paydown"]) {
  scenario(
    `no phases, under ${onTouch}`,
    {
      ...IGNORED,
      "architecture.yaml": manifest({ "no-throw": campaign({ throws: THROWS }, { onTouch }) }),
      "src/a.ts": fn("f", "const x = 1;", "throw x;") + fn("g", "throw 2;") + fn("h", "throw 3;"),
      "src/b.ts": "throw 1;\n",
      "src/c.ts": "export const c = 1;\n",
    },
    (play) => {
      const { write, git, commit, run } = play;
      const nudge = nudges(run);
      started(play);
      nudge("main");
      // Beside a holdout, and then on one.
      write({ "src/c.ts": "export const c = 2;\n" });
      nudge("main");
      write({
        "src/a.ts": fn("f", "const x = 2;", "throw x;") + fn("g", "throw 2;") + fn("h", "throw 3;"),
      });
      nudge("main");
      write({
        "src/a.ts":
          fn("f", "const x = 2;", "throw x + 1;") + fn("g", "throw 2;") + fn("h", "throw 3;"),
      });
      nudge("main");
      // One paid down, one renamed, one new in a file git does not track.
      write({
        "src/a.ts": fn("renamed", "const x = 1;", "throw x;") + fn("h", "throw 3;"),
        "src/new.ts": "throw 'new';\n",
      });
      nudge("main");
      git("checkout", "-q", "-b", "work");
      commit("feat: work");
      nudge("main");
      run("campaigns", "status", "--changed", "--base", "main", "--hotfix", "src");
      run("campaigns", "status", "--changed", "--base", "main", "--hotfix", "the fire", "src");
      run(
        "campaigns",
        "status",
        "--changed",
        "--base",
        "main",
        "--hotfix",
        "the fire",
        ...BY,
        "src",
      );
      nudge("main");
      commit("chore: concede");
      nudge("main");
      run("campaigns", "history", "src");
      run("campaigns", "history", "--json", "src");
    },
  );
}

scenario(
  "a hotfix that grows, and a growth conceded by hand",
  {
    ...IGNORED,
    "architecture.yaml": manifest({
      "no-throw": campaign({ throws: THROWS }, { onTouch: "ratchet" }),
      size: campaign(
        {
          lines: {
            measure: { lines: true },
            direction: "down",
            tolerance: 1,
            probes: { fires: [{ path: "src/a.ts", source: "a\n", value: 1 }] },
          },
        },
        { onTouch: "ratchet", perimeter: { glob: ["src/*/"] } },
      ),
    }),
    "src/x/a.ts": lines(5),
    "src/y/b.ts": "throw 1;\n",
  },
  (play) => {
    const { write, commit, at, run } = play;
    const nudge = nudges(run);
    started(play);
    at("2026-09-03T08:00:00Z");
    write({ "src/x/a.ts": lines(6) });
    nudge("main");
    write({ "src/x/a.ts": `${lines(9)}throw 2;\n` });
    nudge("main");
    run("objectives", "concede", "no-throw", "--reason", "by hand", ...BY, "src");
    nudge("main");
    run("campaigns", "status", "--changed", "--hotfix", "the fire", ...BY, "src");
    nudge("main");
    write({ "src/x/a.ts": lines(2) });
    nudge("main");
    run("objectives", "clear", "src");
    nudge("main");
    commit("refactor: shrink");
    nudge("main");
    nudge("main~1");
    run("campaigns", "history", "src");
    run("campaigns", "history", "size", "--since", "main~1", "src");
    run("campaigns", "history", "size", "--since", "main~1", "--json", "src");
    run("campaigns", "history", "--since", "main", "src");
    run("campaigns", "history", "nope", "src");
    run("campaigns", "history", "--since", "nope", "src");
  },
);

// ---------------------------------------------------------------- the ladder

const flag = { content: { regex: "flags\\.dualWrite" } };
const flagProbes = { fires: [{ path: "src/a.ts", source: "flags.dualWrite" }] };
const ladder = (edit = {}, phaseEdit = {}) =>
  manifest({
    ladder: campaign(
      {
        "no-io": syntax("readFileSync($$$)", "readFileSync('x')"),
        "no-knex": syntax("knex($$$)", "knex('x')"),
        "has-migration": { holdout: "sector", sector: { has: { path: { file: "/migrations/" } } } },
        "has-flag": {
          holdout: "sector",
          until: "cutover",
          sector: { has: flag },
          probes: flagProbes,
        },
        "no-flag": { holdout: "file", match: flag, probes: flagProbes },
        size: {
          measure: { lines: true },
          direction: "down",
          target: 3,
          probes: { fires: [{ path: "src/a.ts", source: "a\n", value: 1 }] },
        },
        "no-old": {
          over: "shared",
          intent: "The old client is gone.",
          holdout: "match",
          match: { syntax: { pattern: "oldClient($$$)" } },
          probes: { fires: [{ path: "src/a.ts", source: "oldClient()" }] },
        },
      },
      {
        scope: ["src/**"],
        shared: ["src/shared/**"],
        perimeter: { marker: "src/*/context.ts" },
        onTouch: "ratchet",
        onAhead: "ratchet",
        ...edit,
        phases: [
          { id: "domain", intent: "a domain", objectives: ["no-io"] },
          { id: "repository", objectives: ["no-knex", "has-migration"], onTouch: "paydown" },
          { id: "dual-write", objectives: ["has-flag"], onTouch: "advise", grows: ["size"] },
          { id: "backfilled", intent: "rows copied", attested: true },
          { id: "cutover", objectives: ["no-flag", "no-old"] },
          { id: "aggregates", intent: "Model refunds." },
        ].map((one) => ({ ...one, ...phaseEdit[one.id] })),
      },
    ),
  });

const IO = "export const r = () => readFileSync('a');\n";
const KNEX = "export const k = () => knex('a');\n";
const FLAG = "export const f = () => flags.dualWrite;\n";
const MIGRATION = "export const m = 1;\n";
const marker = (name) => `export const sector = { name: "${name}" };\n`;
const tree = {
  ...IGNORED,
  "src/billing/context.ts": marker("Billing"),
  "src/billing/read.ts": IO + KNEX,
  "src/orders/context.ts": marker("orders"),
  "src/orders/repo.ts": KNEX,
  "src/shared/client.ts": "oldClient();\n",
  "src/loose.ts": IO,
};

scenario("a sector moves up the ladder", { "architecture.yaml": ladder(), ...tree }, (play) => {
  const { write, commit, git, at, run } = play;
  const nudge = nudges(run);
  started(play);
  const step = (subject) => {
    run("objectives", "clear", "src");
    commit(subject);
  };
  at("2026-09-02T00:00:00Z");
  // Into a window that counts what was there, ahead of it, and back.
  write({ "src/billing/read.ts": KNEX });
  nudge("main");
  write({ "src/billing/read.ts": IO });
  nudge("main");
  write({ "src/billing/read.ts": KNEX + KNEX.replace("k =", "k2 =") });
  nudge("main");
  write({ "src/billing/read.ts": KNEX });
  git("checkout", "-q", "-b", "work");
  step("refactor: billing has a domain");
  nudge("main");
  write({ "src/billing/migrations/1.ts": MIGRATION });
  nudge("main");
  write({ "src/billing/read.ts": FLAG });
  nudge("main");
  step("refactor: billing dual-writes");
  nudge("main");
  nudge("work~1");
  at("2026-09-05T12:00:00Z");
  write({ "src/billing/read.ts": `${FLAG}${lines(6)}` });
  nudge("work");
  write({ "src/billing/read.ts": "export {};\n" });
  nudge("work");
  write({ "src/billing/read.ts": FLAG });
  run("campaigns", "note", "billing", "wait for the rows", ...BY, "src");
  run("campaigns", "note", "Billing", "wait for the rows", ...BY, "src");
  run("campaigns", "attest", "Billing", "backfilled", "--reason", "counted", ...BY, "src");
  nudge("work");
  step("chore: attest");
  // Below an attested phase, conceded: the attestation goes with it.
  write({ "src/billing/read.ts": FLAG + IO });
  nudge("work");
  run("objectives", "concede", "ladder/no-io", "--reason", "a deadline", ...BY, "src");
  nudge("work");
  nudge("work~1");
  commit("feat: the deadline");
  nudge("work~1");
  // The shared files, the legacy, and markers come and gone.
  write({ "src/shared/client.ts": "oldClient();\noldClient(2);\n", "src/loose2.ts": IO });
  nudge("work");
  write({ "src/shared/client.ts": "export {};\n" });
  nudge("work");
  write({ "src/orders/context.ts": null, "src/users/context.ts": marker("users") });
  nudge("work");
  write({ "src/orders": null });
  nudge("work");
  run("campaigns", "history", "src");
  run("campaigns", "history", "--json", "src");
});

scenario(
  "a hotfix that crosses an attestation",
  { "architecture.yaml": ladder(), ...tree, "src/shared/client.ts": "export {};\n" },
  (play) => {
    const { write, commit, run } = play;
    started(play);
    write({ "src/billing/read.ts": FLAG, "src/billing/migrations/1.ts": MIGRATION });
    run("objectives", "clear", "src");
    run("campaigns", "attest", "Billing", "backfilled", "--reason", "counted", ...BY, "src");
    run("objectives", "clear", "src");
    commit("refactor: billing");
    write({ "src/billing/read.ts": `${FLAG}${IO}${KNEX}${lines(8)}` });
    run("campaigns", "status", "--changed", "--hotfix", "the fire", ...BY, "src");
    nudges(run)("main~1");
    // At the open phase: an earlier phase's word holds what went back.
    write({ "src/billing/read.ts": "export {};\n" });
    run("objectives", "clear", "src");
    run("campaigns", "attest", "Billing", "backfilled", "--reason", "again", ...BY, "src");
    run("objectives", "clear", "src");
    commit("refactor: billing again");
    nudges(run)("main");
    write({ "src/billing/read.ts": FLAG + IO + KNEX });
    nudges(run)("main");
  },
);

for (const [name, edit, phaseEdit] of [
  ["advise", { onAhead: "advise" }, {}],
  ["ignore", { onAhead: "ignore" }, { repository: { onAhead: "ratchet" } }],
]) {
  scenario(
    `work ahead of the plan, under ${name}`,
    { "architecture.yaml": ladder(edit, phaseEdit), ...tree },
    (play) => {
      started(play);
      play.write({ "src/billing/read.ts": IO, "src/orders/repo.ts": IO });
      nudges(play.run)("main");
    },
  );
}

// ---------------------------------------------------------------- what git says

scenario(
  "refs that are not there, and trees that cannot be read",
  { ...IGNORED, "src/a.ts": "throw 1;\n", "src/context.ts": marker("a") },
  ({ write, git, commit, run }) => {
    const policy = manifest({
      one: campaign({ throws: THROWS }, { phases: [{ id: "only", objectives: ["throws"] }] }),
    });
    write({ "architecture.yaml": policy });
    run("campaigns", "status", "--changed", "src");
    run("campaigns", "history", "src");
    write({ "architecture.yaml": null });
    git("init", "-q", "-b", "main");
    commit("feat: before the policy");
    write({ "architecture.yaml": policy });
    run("campaigns", "status", "--changed", "src");
    run("campaigns", "status", "--changed", "--base", "main", "src");
    write({ "architecture.yaml": { ...policy, campaigns: { one: { title: 1 } } } });
    commit("feat: a policy that does not decode");
    write({ "architecture.yaml": policy });
    run("campaigns", "status", "--changed", "--base", "main", "src");
    run("campaigns", "status", "--changed", "--base", "nope", "src");
    run("campaigns", "status", "--changed", "--base");
    run("campaigns", "history", "src");
  },
  { refused: true },
);

scenario(
  "paths git quotes, renames, and files with no text",
  {
    ...IGNORED,
    "architecture.yaml": manifest({
      "no-throw": campaign({ throws: THROWS }, { onTouch: "ratchet" }),
    }),
    "src/é.ts": "throw 1;\n",
    "src/a b.ts": "throw 1;\n",
    "src/moved.ts": `${lines(12)}throw 1;\n`,
  },
  (play) => {
    const { write, git, run, commit } = play;
    started(play);
    write({ "src/é.ts": "throw 1;\nthrow 2;\n" });
    nudges(run)("main");
    write({ "src/a b.ts": "throw 1;\nthrow 2;\n", "src/ü.ts": "throw 3;\n" });
    nudges(run)("main");
    write({ "src/é.ts": null, "src/moved.ts": null, "src/to.ts": `${lines(12)}throw 1;\n` });
    git("add", "-A");
    nudges(run)("main");
    git("checkout", "-q", "-b", "work");
    commit("refactor: move");
    nudges(run)("main");
  },
);

scenario(
  "a policy below the top of its repository",
  {
    ...IGNORED,
    "app/tsconfig.json": "{}\n",
    "app/architecture.yaml": manifest({
      "no-throw": campaign(
        { throws: THROWS },
        { onTouch: "ratchet", phases: [{ id: "only", objectives: ["throws"] }] },
      ),
    }),
    "app/src/a.ts": "throw 1;\n",
  },
  ({ write, git, commit, runAt }) => {
    const run = (...args) => runAt("app", ...args);
    git("init", "-q", "-b", "main");
    run("objectives", "clear", "src");
    commit("feat: start");
    write({ "app/src/a.ts": "throw 1;\nthrow 2;\n" });
    nudges(run)("main");
    run("objectives", "concede", "no-throw", "--reason", "why", ...BY, "src");
    nudges(run)("main");
    run("campaigns", "history", "src");
  },
);

// ---------------------------------------------------------------- git, as its user has set it

scenario(
  "git set to print a diff its own way",
  {
    ...IGNORED,
    "architecture.yaml": manifest({
      "no-throw": campaign({ throws: THROWS }, { onTouch: "ratchet" }),
    }),
    "src/a.ts": "export const a = 1;\n",
    "src/\u00e9.ts": "export const e = 1;\n",
    "src/d b/c.ts": "export const c = 1;\n",
    "logo.png": "\0one",
  },
  (play) => {
    const { write, git, commit, run } = play;
    const nudge = nudges(run);
    started(play);
    for (const at of ["src/a.ts", "src/\u00e9.ts", "src/d b/c.ts", 'src/new "one".ts']) {
      write({ [at]: "throw 1;\n" });
      nudge("main");
      for (const key of ["diff.noprefix", "diff.mnemonicPrefix"]) {
        git("config", key, "true");
        nudge("main");
        git("config", "--unset", key);
      }
      git("add", "-A");
      git("reset", "-q", "--hard");
    }
    // A binary file outside the campaign's scope moves nothing.
    write({ "logo.png": "\0two" });
    nudge("main");
    commit("chore: logo");
  },
);

for (const onTouch of ["ratchet", "paydown"]) {
  scenario(
    `a link replaced by a file, and a hunk each algorithm puts elsewhere, under ${onTouch}`,
    {
      ...IGNORED,
      "architecture.yaml": manifest({ "no-throw": campaign({ throws: THROWS }, { onTouch }) }),
      "src/a.ts": "const d = 4;\nconst d = 4;\n\nconst a = 1;\nthrow 1;\n\n",
      "src/l.ts": "a.ts",
    },
    (play) => {
      const { write, git, run } = play;
      const nudge = nudges(run);
      started(play);
      // The blob that says `a.ts`, as a link: no file system is asked to hold one.
      git(
        "update-index",
        "--cacheinfo",
        "120000,417ce6bd4ee0c0b5363301c19328c6ea3a3005ee,src/l.ts",
      );
      git("commit", "-q", "-m", "chore: link");
      write({ "src/l.ts": "class A {\n  f() {\n    throw 2;\n  }\n}\n" });
      nudge("HEAD");
      git("checkout", "-q", "main~1", "--", "src/l.ts");
      git("commit", "-q", "-m", "chore: no link");
      write({
        "src/a.ts":
          "throw 1;\nconst d = 4;\nconst a = 1;\nconst a = 1;\nconst d = 4;\nconst b = 2;\n",
      });
      nudge("HEAD");
      git("config", "diff.algorithm", "histogram");
      nudge("HEAD");
    },
  );
}

// ---------------------------------------------------------------- what a phase, a prerequisite and a marker say

scenario(
  "a phase that grows a scalar",
  {
    ...IGNORED,
    "architecture.yaml": manifest({
      strangle: campaign(
        {
          "no-raw": syntax("rawWrite($$$)", "rawWrite(1);"),
          "no-legacy": syntax("legacy($$$)", "legacy(1);"),
          lines: {
            measure: { lines: true },
            direction: "down",
            tolerance: 1,
            probes: { fires: [{ path: "src/a.ts", source: "a\n", value: 1 }] },
          },
        },
        {
          onTouch: "ratchet",
          perimeter: { glob: ["src/*/"] },
          phases: [
            { id: "mirrored", objectives: ["no-raw"], grows: ["lines"] },
            { id: "moved", objectives: ["no-legacy"] },
          ],
        },
      ),
    }),
    "src/todo/service.ts": "rawWrite(1);\nrawWrite(2);\nlegacy(1);\n",
  },
  (play) => {
    const { write, commit, run } = play;
    const nudge = nudges(run);
    started(play);
    const step = (text, subject) => {
      write({ "src/todo/service.ts": text });
      nudge("main");
      run("check", "src");
      run("objectives", "clear", "src");
      commit(subject);
    };
    // A rise its phase expects, the change that completes the phase, and a rise after it.
    step(`rawWrite(2);\nlegacy(1);\n${lines(4)}`, "refactor: one write mirrored");
    step(`legacy(1);\n${lines(8)}`, "refactor: mirrored");
    step(`legacy(1);\n${lines(12)}`, "feat: more");
  },
);

scenario(
  "a touch at an open phase",
  {
    ...IGNORED,
    "architecture.yaml": manifest({
      shape: campaign(
        { throws: THROWS },
        {
          perimeter: { glob: ["src/*/"] },
          onTouch: "ratchet",
          phases: [
            { id: "quiet", objectives: ["throws"] },
            { id: "aggregates", intent: "Model refunds, or split them out." },
          ],
        },
      ),
    }),
    "src/orders/a.ts": "export const a = 1;\n",
    "src/users/a.ts": "export const a = 1;\n",
  },
  (play) => {
    const { write, commit, at, run } = play;
    const nudge = nudges(run);
    started(play);
    at("2026-09-02T00:00:00Z");
    run("campaigns", "note", "src/orders", "refunds read invoices", ...BY, "src");
    at("2026-09-03T00:00:00Z");
    run("campaigns", "note", "src/orders", 'and "never" write them', ...BY, "src");
    commit("chore: notes");
    write({ "src/orders/a.ts": "export const a = 2;\n", "src/users/a.ts": "throw 1;\n" });
    nudge("main");
  },
);

scenario(
  "sectors waiting on the shared files",
  {
    ...IGNORED,
    "architecture.yaml": manifest({
      wait: campaign(
        {
          throws: THROWS,
          "no-old": {
            over: "shared",
            holdout: "match",
            match: { syntax: { pattern: "oldClient($$$)" } },
            probes: { fires: [{ path: "src/a.ts", source: "oldClient()" }] },
          },
        },
        {
          shared: ["src/shared/**"],
          perimeter: { marker: "src/*/context.ts" },
          phases: [
            { id: "quiet", objectives: ["throws"] },
            { id: "rebuilt", objectives: ["no-old"] },
          ],
        },
      ),
    }),
    "src/shared/client.ts": "oldClient(1);\noldClient(2);\n",
    "src/orders/context.ts": marker("orders"),
    "src/orders/a.ts": "throw 1;\n",
    "src/users/context.ts": marker("users"),
    "src/admins/context.ts": marker("admins"),
    "src/loose.ts": "export {};\n",
  },
  (play) => {
    const { write, run } = play;
    const nudge = nudges(run);
    started(play);
    write({ "src/shared/client.ts": "oldClient(1);\n" });
    nudge("main");
    write({ "src/users/a.ts": "export {};\n" });
    nudge("main");
    // It pays its own debt, and waits at the phase that names the shared files' objective.
    write({ "src/orders/a.ts": "export {};\n" });
    nudge("main");
    write({ "src/shared/client.ts": "export {};\n" });
    nudge("main");
  },
);

scenario(
  "a marker that owns what no file matches, and files deleted from under it",
  {
    ...IGNORED,
    "architecture.yaml": manifest({
      nest: campaign(
        {
          "has-nest": {
            intent: "Rebuild the module.",
            holdout: "sector",
            sector: { has: { path: { file: "/nest/" } } },
          },
          throws: THROWS,
        },
        { perimeter: { marker: "src/*/context.ts" } },
      ),
      flat: campaign({ throws: THROWS }),
      "per-file": campaign({ throws: THROWS }, { perimeter: "file" }),
    }),
    "src/billing/context.ts":
      'export const sector = { name: "billing", owns: ["src/controllers/billing*", "src/nest/billing/**"] };\n',
    "src/controllers/billingController.ts": "throw 1;\n",
    "src/controllers/billingRoutes.ts": "throw 1;\n",
    "src/controllers/ordersController.ts": "throw 1;\n",
    "src/orders/context.ts": marker("orders"),
    "src/orders/model.ts": "throw 1;\n",
  },
  (play) => {
    const { write, git, run } = play;
    const nudge = nudges(run);
    started(play);
    write({ "src/controllers/billingController.ts": "throw 2;\n" });
    nudge("main");
    // Each deletion alone: the sector it stood in is the one the nudge names.
    for (const gone of ["billingRoutes", "ordersController"]) {
      git("checkout", "-q", "--", "src");
      write({ [`src/controllers/${gone}.ts`]: null });
      nudge("main");
    }
    git("checkout", "-q", "--", "src");
    write({ "src/orders/model.ts": null });
    nudge("main");
  },
);

scenario(
  "shared files held as a whole, and a phase that waits on a hand",
  {
    ...IGNORED,
    "architecture.yaml": manifest({
      strangle: campaign(
        {
          throws: THROWS,
          "has-client": {
            over: "shared",
            holdout: "sector",
            sector: { has: { path: { file: "/client\\.ts$" } } },
          },
        },
        {
          shared: ["src/shared/**"],
          perimeter: { marker: "src/*/context.ts" },
          phases: [
            { id: "quiet", objectives: ["throws"] },
            { id: "rebuilt", objectives: ["has-client"] },
          ],
        },
      ),
      copy: campaign(
        { throws: THROWS },
        {
          perimeter: { marker: "src/*/context.ts" },
          phases: [
            { id: "quiet", objectives: ["throws"] },
            { id: "copied", attested: true },
            { id: "aggregates", intent: "Model refunds." },
          ],
        },
      ),
    }),
    "src/shared/old.ts": "export {};\n",
    "src/orders/context.ts": marker("orders"),
    "src/orders/a.ts": "export {};\n",
    "src/users/context.ts": marker("users"),
    "lib/outside.ts": "export {};\n",
  },
  (play) => {
    const { write, commit, run } = play;
    const nudge = nudges(run);
    started(play);
    // It is asked of the shared files once, and of no sector.
    run("campaigns", "src");
    run("check", "src");
    write({ "src/orders/a.ts": "export const a = 1;\n" });
    nudge("main");
    commit("orders");
    // Outside the scope, so nobody's.
    write({ "lib/outside.ts": null });
    nudge("main");
    write({ "src/shared/client.ts": "export {};\n" });
    nudge("main");
  },
);

finish("nudge.json");
