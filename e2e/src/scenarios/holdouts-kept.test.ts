import { chmodSync, mkdirSync, symlinkSync } from "node:fs";

import { afterEach, describe, expect, it } from "vitest";

import { check, cli, type CliResult } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A holdout that a broken file hides is still there. Each input here once let
// `objectives clear`, or `baseline`, drop one, in silence. The rule: while
// anything a campaign's answer can depend on is not read whole, no byte of its
// ledger moves, and it is named what is in the way.

type Term = Readonly<Record<string, unknown>>;

type LedgerJson = {
  readonly sectors: { readonly scope: { holdouts: ReadonlyArray<string>; cleared: number } };
};

const repos: Array<Repo> = [];

afterEach(() => {
  for (const repo of repos.splice(0)) repo.dispose();
});

const succeeds = (result: CliResult): void => {
  expect(result.code, result.stderr + result.stdout).toBe(0);
};

const LEDGER = ".architecture-campaigns/c/o.json";

const repoOf = (
  profile: typeof typescript,
  files: Readonly<Record<string, string>>,
  campaign: Term,
): Repo => {
  const repo = createRepo({
    profile,
    files,
    manifest: {
      resolve: { scopes: [profile.scope], unresolved: "off" },
      tree: { "src/": { layout: "open", children: {} } },
      campaigns: { c: { why: "w", how: "h", scope: ["src/pure/**"], ...campaign } },
    },
  });

  repos.push(repo);

  return repo;
};

const objective = (match: Term, probe: Term, holdout = "file"): Term => ({
  objectives: { o: { holdout, match, probes: { fires: [probe] } } },
});

// Breaks a file of a settled repository, and expects every ledger to stay.
const expectKept = (
  repo: Repo,
  file: string,
  broken: string,
  // What is said of it: the file, but where only a script of it was refused.
  named: string = file,
): void => {
  const whole = repo.read(file);
  succeeds(cli(repo, ["objectives", "clear", "src"]));
  succeeds(check(repo, ["src"]));
  const ledger = repo.read(LEDGER);
  expect(ledger).toMatch(/"sectors": \{\s+"/);

  repo.write(file, broken);
  const { code, json } = check(repo, ["src"]);
  expect(code).toBe(1);
  expect(json.campaigns[0]).toMatchObject({ stale: [], unparsed: [file] });

  // What only a campaign resolved through is in the list of `check` as well. A
  // file of an ending that only a campaign takes in is not.
  if (named === file && !file.endsWith(".es6")) expect(json.unparsed).toEqual([file]);

  const cleared = cli(repo, ["objectives", "clear", "c", "src"]);
  expect(cleared.code, cleared.stdout).toBe(1);
  expect(cleared.stderr).toContain(named);
  expect(repo.read(LEDGER)).toBe(ledger);

  repo.write(file, whole);
  succeeds(cli(repo, ["objectives", "clear", "src"]));
  expect(repo.read(LEDGER)).toBe(ledger);
};

const CRATE = {
  "Cargo.toml": '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2024"\n',
  "src/lib.rs": "pub mod legacy;\npub mod pure;\n",
  "src/legacy/mod.rs": "pub mod db;\n",
  "src/legacy/db.rs": "pub struct Db;\n",
  "src/pure/mod.rs": "pub mod a;\n",
  "src/pure/a.rs": "use crate::legacy::db::Db;\npub fn a(_: Db) {}\n",
};

const NAMES_DB = objective(
  { imports: { resolves: "src/**/db.rs" } },
  {
    path: "src/pure/x.rs",
    source: "use crate::legacy::db::Db;",
    // The second is what it names while the module does not parse: a probe is
    // read over the tree too.
    edges: { "crate::legacy::db": "src/legacy/db.rs", "crate::legacy": "src/legacy/db.rs" },
  },
);

describe("a file outside the scope that decides where an import leads", () => {
  it("is a Rust module that declares others", () => {
    expectKept(repoOf(rust, CRATE, NAMES_DB), "src/legacy/mod.rs", "pub mod db\n");
  });

  it("is named where it is why a rule's probe no longer fires", () => {
    const only = objective(
      { imports: { resolves: "src/**/db.rs" } },
      {
        path: "src/pure/x.rs",
        source: "use crate::legacy::db::Db;",
        edges: { "crate::legacy::db": "src/legacy/db.rs" },
      },
    );

    const repo = repoOf(rust, { ...CRATE, "src/legacy/mod.rs": "pub mod db\n" }, only);
    const { code, stderr } = cli(repo, ["check", "src"]);
    expect(code).toBe(1);
    expect(stderr).toContain("could not parse src/legacy/mod.rs");
  });

  it("holds an end state as well", () => {
    const repo = repoOf(rust, CRATE, {
      perimeter: { glob: "src/pure/" },
      objectives: {},
      endState: {
        "~/": { layout: "open", children: {}, imports: { allow: ["~/**", "src/legacy/mod.rs"] } },
      },
    });

    succeeds(cli(repo, ["objectives", "clear", "src"]));
    const ledger = ".architecture-campaigns/c/end-state-imports.json";
    const before = repo.read(ledger);
    expect(before).toContain("a.rs");

    repo.write("src/legacy/mod.rs", "pub mod db\n");
    expect(cli(repo, ["objectives", "clear", "src"]).code).toBe(1);
    expect(repo.read(ledger)).toBe(before);
  });

  it("is a manifest of a Cargo workspace's member", () => {
    const repo = repoOf(
      rust,
      {
        ...CRATE,
        "Cargo.toml": `${CRATE["Cargo.toml"]}[workspace]\nmembers = ["db"]\n[dependencies]\ndb = { path = "db" }\n`,
        "db/Cargo.toml": '[package]\nname = "db"\nversion = "0.0.0"\nedition = "2024"\n',
        "db/src/lib.rs": "pub struct Db;\n",
        "src/pure/a.rs": "use db::Db;\npub fn a(_: Db) {}\n",
      },
      objective(
        { imports: { resolves: "db/**" } },
        { path: "src/pure/x.rs", source: "use db::Db;", edges: { db: "db/src/lib.rs" } },
      ),
    );

    expectKept(repo, "db/Cargo.toml", '[package\nname = "db"\n');
  });

  const FAR = objective(
    { imports: { resolves: "libs/**" } },
    { path: "src/pure/x.ts", source: 'import "#db";', edges: { "#db": "libs/db/src/i.ts" } },
  );

  it("is a package.json", () => {
    const repo = repoOf(
      typescript,
      {
        "libs/db/package.json": '{ "name": "db", "main": "./src/i.ts" }\n',
        "libs/db/src/i.ts": "export const db = 1;\n",
        "src/pure/a.ts": 'import "../../libs/db";\n',
      },
      FAR,
    );

    expectKept(repo, "libs/db/package.json", '{ "name": "db", "main": "./src/i.ts"\n');
  });

  it.each([
    ["a lone surrogate", '"\\ud83d x"'],
    ["deep nesting", `${"[".repeat(200)}${"]".repeat(200)}`],
  ])("is no package.json that the resolver takes, as with %s", (_, value) => {
    const repo = repoOf(
      typescript,
      {
        "libs/db/package.json": `{ "name": "db", "main": "./src/i.ts", "x": ${value} }\n`,
        "libs/db/src/i.ts": "export const db = 1;\n",
        "src/pure/a.ts": 'import "../../libs/db";\n',
      },
      FAR,
    );

    succeeds(cli(repo, ["objectives", "clear", "src"]));
    expect(repo.read(LEDGER)).toContain("src/pure/a.ts");
    expect(check(repo, ["src"])).toMatchObject({ code: 0, json: { unparsed: [] } });
  });

  // The resolver takes no empty one, so what is imported through it is unresolved.
  it("is an empty package.json", () => {
    const repo = repoOf(
      typescript,
      {
        "libs/db/package.json": '{ "name": "db", "main": "./src/i.ts" }\n',
        "libs/db/src/i.ts": "export const db = 1;\n",
        "src/pure/a.ts": 'import "../../libs/db";\n',
      },
      FAR,
    );

    expectKept(repo, "libs/db/package.json", "");
  });

  it("is a tsconfig.json", () => {
    const repo = repoOf(
      typescript,
      {
        "tsconfig.json": '{ "compilerOptions": { "paths": { "#db": ["./libs/db/src/i.ts"] } } }\n',
        "libs/db/src/i.ts": "export const db = 1;\n",
        "src/pure/a.ts": 'import "#db";\n',
      },
      FAR,
    );

    expectKept(repo, "tsconfig.json", '{ "compilerOptions": { "paths": { "#db": [ } } }\n');
  });

  it("holds the baseline too, where no root given holds the file", () => {
    const repo = createRepo({
      profile: rust,
      files: CRATE,
      manifest: {
        resolve: { scopes: [rust.scope], unresolved: "off" },
        baseline: ".architecture-baseline.json",
        tree: {
          "src/": {
            layout: "open",
            children: {
              "pure/": {
                layout: "open",
                imports: { message: "m", allow: ["src/pure/**", "src/legacy/mod.rs"] },
                children: {},
              },
            },
          },
        },
      },
    });

    repos.push(repo);
    succeeds(cli(repo, ["baseline", "src/pure"]));
    succeeds(check(repo, ["src/pure"]));
    const before = repo.read(".architecture-baseline.json");
    expect(before).toContain("src/pure/a.rs");

    repo.write("src/legacy/mod.rs", "pub mod db\n");
    const { code, json } = check(repo, ["src/pure"]);
    expect(code).toBe(1);
    expect(json).toMatchObject({ unparsed: ["src/legacy/mod.rs"], stale: [] });
    expect(cli(repo, ["baseline", "src/pure"]).code).toBe(1);
    expect(repo.read(".architecture-baseline.json")).toBe(before);
  });

  it.each([
    ["what a tsconfig.json extends", "base.json", "@db", "libs/db.ts"],
    ["a linked package's package.json", "sib/package.json", "sib", "../sib/**"],
  ])("is above the policy's root: %s", (_, file, specifier, resolves) => {
    const whole = repoOf(
      typescript,
      {
        "app/tsconfig.json": '{ "extends": "../base.json" }\n',
        "base.json": '{ "compilerOptions": { "paths": { "@db": ["./app/libs/db.ts"] } } }\n',
        "app/libs/db.ts": "export const db = 1;\n",
        "sib/package.json": '{ "name": "sib", "main": "./i.ts" }\n',
        "sib/i.ts": "export const sib = 1;\n",
        "app/src/pure/a.ts": `import "${specifier}";\n`,
      },
      objective(
        { imports: { resolves } },
        {
          path: "src/pure/x.ts",
          source: `import "${specifier}";`,
          edges: { [specifier]: resolves.replace("**", "i.ts") },
        },
      ),
    );

    whole.write("app/architecture.yaml", whole.read("architecture.yaml"));
    mkdirSync(whole.path("app/node_modules"));
    symlinkSync("../../sib", whole.path("app/node_modules/sib"), "junction");
    const app = { ...whole, root: whole.path("app") };
    const at = `app/${LEDGER}`;
    succeeds(cli(app, ["objectives", "clear", "src"]));
    succeeds(check(app, ["src"]));
    const ledger = whole.read(at);
    expect(ledger).toContain("src/pure/a.ts");

    whole.write(file, "{");
    const { code, json } = check(app, ["src"]);
    expect(code).toBe(1);
    expect(json.unparsed).toEqual([`../${file}`]);
    expect(cli(app, ["objectives", "clear", "src"]).code).toBe(1);
    expect(whole.read(at)).toBe(ledger);
  });

  it("is let go when the scopes leave it out", () => {
    const repo = repoOf(rust, { ...CRATE, "src/legacy/mod.rs": "pub mod db\n" }, NAMES_DB);
    expect(check(repo, ["src"]).json.unparsed).toEqual(["src/legacy/mod.rs"]);

    repo.writeManifest({
      resolve: {
        scopes: [{ ...rust.scope, files: "^(?!src/legacy/)" }],
        unresolved: "off",
      },
      tree: { "src/": { layout: "open", children: {} } },
    });
    expect(check(repo, ["src"])).toMatchObject({ code: 0, json: { unparsed: [] } });
  });
});

const EXPORTS = { exports: { name: "legacy*" } };

const LEGACY = objective(
  EXPORTS,
  { path: "src/pure/x.ts", source: "export const legacyX = 1;" },
  "declaration",
);

const HEAD = "<script module>\n  export const legacyA = 1;\n</script>\n\n<p>a</p>\n";
const FILE = "src/pure/a.svelte";

describe("a component whose script goodbones cannot read", () => {
  it.each([
    ["a tag with no end", HEAD.replace("module>", "module")],
    ["an attribute with no value", HEAD.replace("module>", "module lang=>").replace("1;", ";")],
  ])("is unparsed for %s", (_, broken) => {
    const repo = repoOf(typescript, { [FILE]: HEAD }, LEGACY);
    expectKept(repo, FILE, broken);
    repo.write(FILE, broken);
    expect(check(repo, ["src"]).json.unparsed).toEqual([FILE]);
  });

  it("is unparsed for a script behind <svelte:options>", () => {
    const whole = `<svelte:options runes />\n${HEAD}`;
    const repo = repoOf(typescript, { [FILE]: whole }, LEGACY);
    expectKept(repo, FILE, whole.replace("1;", ";"));
  });

  it.each([
    ["a mistyped tag", HEAD, HEAD.replace("<script", "<scrpt")],
    ["a space before the name", HEAD, HEAD.replace("<script", "< script")],
    ["a script behind markup", `<p>a</p>\n${HEAD}`, `<p>a</p>\n${HEAD}`.replace("1;", ";")],
    ["a script behind text", `stray\n${HEAD}`, `stray\n${HEAD}`.replace("1;", ";")],
  ])("keeps its entries for %s, which check does not call unparsed", (_, whole, broken) => {
    const repo = repoOf(typescript, { [FILE]: whole }, LEGACY);
    expectKept(repo, FILE, broken, "legacyA");

    repo.write(FILE, broken);
    const { json } = check(repo, ["src"]);
    expect(json.unparsed).toEqual([]);
    expect(json.campaigns[0]).toMatchObject({
      missed: [{ objective: "o", file: FILE, entry: expect.stringContaining("legacyA") as string }],
    });
    expect(cli(repo, ["check", "src"]).stdout).toContain("by hand");
  });

  // Valid, and a script in it that is no JavaScript.
  const VALID = `${HEAD}<svelte:head>\n  <script>{ not code }</script>\n</svelte:head>\n`;

  it("holds nothing when valid, until an entry is gone, and is let go by hand", () => {
    const repo = repoOf(typescript, { [FILE]: VALID }, LEGACY);
    succeeds(cli(repo, ["objectives", "clear", "src"]));
    succeeds(check(repo, ["src"]));

    repo.write(FILE, VALID.replace("legacyA", "renewed"));
    expect(cli(repo, ["objectives", "clear", "src"]).code).toBe(1);

    const ledger = JSON.parse(repo.read(LEDGER)) as LedgerJson;
    ledger.sectors.scope.holdouts = [];
    ledger.sectors.scope.cleared += 1;
    repo.write(LEDGER, `${JSON.stringify(ledger, null, 2)}\n`);
    succeeds(cli(repo, ["objectives", "clear", "src"]));
    succeeds(check(repo, ["src"]));
  });

  it.each([
    ["holds data", '<script type="application/ld+json">{"a": 1}</script>'],
    ["is loaded", '<script async src="https://example.com/a.js"></script>'],
  ])("clears as ever where a script of the document's head %s", (_, script) => {
    const data = `${HEAD}<svelte:head>${script}</svelte:head>\n`;
    const repo = repoOf(typescript, { [FILE]: data }, LEGACY);
    succeeds(cli(repo, ["objectives", "clear", "src"]));
    repo.write(FILE, data.replace("legacyA", "renewed"));
    succeeds(cli(repo, ["objectives", "clear", "src"]));
    succeeds(check(repo, ["src"]));
  });

  it("keeps its entries in the baseline", () => {
    const whole = `<p>a</p>\n${HEAD}`;

    const repo = createRepo({
      files: { [FILE]: whole },
      manifest: {
        resolve: { scopes: [typescript.scope], unresolved: "off" },
        baseline: ".architecture-baseline.json",
        tree: {
          "src/": {
            layout: "open",
            surface: [{ message: "m", declares: ["variable"] }],
            children: {},
          },
        },
      },
    });

    repos.push(repo);
    succeeds(cli(repo, ["baseline", "src"]));
    succeeds(check(repo, ["src"]));
    const before = repo.read(".architecture-baseline.json");
    expect(before).toContain("legacyA");
    repo.write(FILE, whole.replace("1;", ";"));

    const written = cli(repo, ["baseline", "src"]);
    expect(written.code).toBe(1);
    expect(written.stderr).toContain("legacyA");
    expect(repo.read(".architecture-baseline.json")).toBe(before);
  });
});

describe("a file of an ending no pack names", () => {
  it("holds the campaign that used its facts", () => {
    const repo = repoOf(
      typescript,
      { "src/pure/b.ts": "", "src/pure/a.es6": "export const legacyA = 1;\n" },
      { ...LEGACY, scope: { path: "src/pure/**", extensions: [".es6"] } },
    );

    expectKept(repo, "src/pure/a.es6", "export const legacyA = ;\n");
  });
});

describe("a file no scope covers", () => {
  // Root reads what nobody else may.
  it.skipIf(process.getuid?.() === 0)("is never opened", () => {
    const repo = createRepo({
      files: { "src/a.ts": "export const a = 1;\n", "src/zz.ts": "export const z = 1;\n" },
      manifest: {
        resolve: { scopes: [{ ...typescript.scope, files: "/[ax].ts$" }], unresolved: "off" },
        tree: { "src/": { layout: "open", children: {} } },
        campaigns: {
          c: { why: "w", how: "h", scope: ["src/pure/**"], ...LEGACY },
        },
      },
    });

    repos.push(repo);
    chmodSync(repo.path("src/zz.ts"), 0);
    expect(check(repo, ["src"])).toMatchObject({ code: 0, json: { files: 2, unparsed: [] } });
  });
});

describe("a campaign's ledger, by what its objective asks", () => {
  const REPORT = { report: { file: "lint.txt", format: "tsc" } };
  const SOURCE = 'import "node:fs";\nexport class legacyX {\n  old() {\n    this.old();\n  }\n}\n';

  const PROBE = {
    path: "src/pure/legacy.ts",
    source: SOURCE,
    files: ["src/pure/legacy.test.ts"],
    edges: { "node:fs": { builtin: "node:fs" } },
    report: [{ line: 3, code: "TS1", message: "m" }],
  };

  const byPath = { path: { file: "legacy" } };
  const FILE_ = "src/pure/legacy.ts";

  const one = (objectiveOf: Term): Term => ({
    objectives: { o: { ...objectiveOf, probes: { fires: [PROBE] } } },
  });

  const CASES: ReadonlyArray<readonly [string, Term]> = [
    ["imports", one({ holdout: "file", match: { imports: { resolves: { builtin: "node:fs" } } } })],
    ["exports", one({ holdout: "declaration", match: EXPORTS })],
    ["members", one({ holdout: "file", match: { members: { subject: "calls", name: "old" } } })],
    ["syntax", one({ holdout: "match", match: { syntax: { kind: "class_declaration" } } })],
    ["fn", one({ holdout: "file", match: { fn: "./detect.mjs#named" } })],
    ["path", one({ holdout: "file", match: byPath })],
    ["content", one({ holdout: "file", match: { content: { regex: "legacy" } } })],
    ["requires", one({ holdout: "file", match: { requires: ["legacy.test.ts"] } })],
    ["report by file", one({ holdout: "file", match: REPORT })],
    ["report by declaration", one({ holdout: "declaration", match: REPORT })],
    ["all", one({ holdout: "file", match: { all: [byPath, EXPORTS] } })],
    ["any", one({ holdout: "file", match: { any: [EXPORTS, { path: { file: "other" } }] } })],
    [
      "not",
      one({ holdout: "file", match: { all: [byPath, { not: { exports: { name: "other" } } }] } }),
    ],
    [
      "has",
      {
        objectives: {
          o: {
            holdout: "sector",
            sector: { has: { not: EXPORTS } },
            probes: { fires: [{ path: "src/pure/x.ts", source: "export const x = 1;" }] },
          },
        },
      },
    ],
    ["a measure of a fn", one({ measure: { fn: "./detect.mjs#counted" }, direction: "down" })],
    ["a measure of a report", one({ measure: REPORT, direction: "down" })],
    ["a measure of lines", { objectives: { o: { measure: { lines: true }, direction: "down" } } }],
    [
      "an end state",
      {
        perimeter: { glob: "src/*/" },
        objectives: {},
        endState: { "~/": { layout: "open", children: {}, imports: { allow: ["~/**"] } } },
      },
    ],
    [
      "a match that births the sectors",
      {
        perimeter: {
          match: EXPORTS,
          holdout: "declaration",
          probes: { fires: [{ path: "src/pure/x.ts", source: "export const legacyX = 1;" }] },
        },
        ...one({ holdout: "file", match: { content: { regex: "node:fs" } } }),
      },
    ],
  ];

  it.each(CASES)("is the same to the byte while a file does not parse: %s", (_, campaign) => {
    const repo = repoOf(
      typescript,
      {
        [FILE_]: SOURCE,
        "src/pure/legacy.test.ts": "export const legacyT = 1;\n",
        "lint.txt": `${FILE_}(3,3): error TS1: m\n`,
        "detect.mjs":
          "export const named = ({ facts }) => facts.exportSites.length > 0;\nexport const counted = ({ facts }) => facts.exportSites.length;\n",
      },
      campaign,
    );

    succeeds(cli(repo, ["objectives", "clear", "src"]));
    succeeds(check(repo, ["src"]));

    const held = (): Readonly<Record<string, string>> =>
      Object.fromEntries(
        repo.list(".architecture-campaigns").map((file) => [file, repo.read(file)]),
      );

    const before = held();
    expect(Object.values(before).join("\n")).toMatch(/"holdouts": \[\s+"|"recorded": [1-9]/);

    // As many lines, and no parse.
    repo.write(FILE_, SOURCE.replace("old() {", "old( {"));
    cli(repo, ["objectives", "clear", "src"]);
    cli(repo, ["objectives", "clear", "c", "src"]);
    expect(held()).toEqual(before);

    repo.write(FILE_, SOURCE);
    succeeds(cli(repo, ["objectives", "clear", "src"]));
    expect(held()).toEqual(before);
  });
});
