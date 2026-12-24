import { execFileSync } from "node:child_process";

import { afterEach, describe, expect, it } from "vitest";

import { check, cli, type CliResult } from "../cli.js";
import { type Profile, rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A file goodbones cannot parse says nothing, which is not the same as a file
// that holds nothing. `check` names it and fails, and no verb takes what is
// missing from it for a holdout cleared or a violation fixed: while it is
// broken, not one byte of a ledger, a sector's record or the baseline moves,
// and once it is repaired everything is as it was before.

type Language = {
  readonly name: string;
  readonly profile: Profile;
  // The file with a holdout, a violation in the baseline, and both.
  readonly file: string;
  readonly whole: string;
  readonly broken: string;
  // The whole file with one more holdout.
  readonly grown: string;
  // Beside it: a holdout and a violation of its own, always readable.
  readonly beside: Readonly<Record<string, string>>;
};

const LANGUAGES: ReadonlyArray<Language> = [
  {
    name: "typescript",
    profile: typescript,
    file: "src/pure/a.ts",
    whole: 'import "../far.js";\nexport const legacyA = 1;\n',
    broken: 'import "../far.js";\nexport const legacyA = ;\n',
    grown: 'import "../far.js";\nexport const legacyA = 1;\nexport const legacyNew = 1;\n',
    beside: {
      "src/pure/b.ts": 'import "../far.js";\nexport const legacyB = 1;\n',
      "src/far.ts": "export const far = 1;\n",
    },
  },
  {
    name: "svelte",
    profile: typescript,
    file: "src/pure/a.svelte",
    whole:
      '<script module>\n  import "../far.js";\n  export const legacyA = 1;\n</script>\n\n<p>a</p>\n',
    broken:
      '<script module>\n  import "../far.js";\n  export const legacyA = ;\n</script>\n\n<p>a</p>\n',
    grown:
      '<script module>\n  import "../far.js";\n  export const legacyA = 1;\n  export const legacyNew = 1;\n</script>\n\n<p>a</p>\n',
    beside: {
      "src/pure/b.ts": 'import "../far.js";\nexport const legacyB = 1;\n',
      "src/far.ts": "export const far = 1;\n",
    },
  },
  {
    name: "rust",
    profile: rust,
    file: "src/pure/a.rs",
    whole: "use crate::far::Far;\npub fn legacy_a(_: Far) {}\n",
    broken: "use crate::far::Far;\npub fn legacy_a(_: Far {}\n",
    grown: "use crate::far::Far;\npub fn legacy_a(_: Far) {}\npub fn legacy_new() {}\n",
    beside: {
      "Cargo.toml": '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2024"\n',
      "src/lib.rs": "pub mod far;\npub mod pure;\n",
      "src/far.rs": "pub struct Far;\n",
      "src/pure/mod.rs": "pub mod a;\npub mod b;\n",
      "src/pure/b.rs": "use crate::far::Far;\npub fn legacy_b(_: Far) {}\n",
    },
  },
];

const manifestOf = (language: Language): Readonly<Record<string, unknown>> => ({
  resolve: { scopes: [language.profile.scope], unresolved: "off" },
  baseline: ".architecture-baseline.json",
  tree: {
    "src/": {
      layout: "open",
      children: {
        "pure/": {
          layout: "open",
          imports: { message: "pure/ reaches only itself.", allow: ["src/pure/**"] },
          children: {},
        },
      },
    },
  },
  campaigns: {
    move: {
      why: "w",
      how: "h",
      scope: ["src/**"],
      onTouch: "ratchet",
      phases: [
        { id: "out", objectives: ["legacy"] },
        { id: "ran", attested: true },
      ],
      objectives: {
        legacy: {
          holdout: "declaration",
          match: { exports: { name: "legacy*" } },
          probes: {
            fires: [
              {
                path: `src/x${language.profile.extension}`,
                source:
                  language.profile === rust ? "pub fn legacy_x() {}" : "export const legacyX = 1;",
              },
            ],
          },
        },
      },
    },
  },
});

const repos: Array<Repo> = [];

afterEach(() => {
  for (const repo of repos.splice(0)) repo.dispose();
});

// Under a hook, git's own variables name the repository the hook runs in.
const gitIn =
  (repo: Repo) =>
  (...args: ReadonlyArray<string>): string =>
    execFileSync("git", [...args], {
      cwd: repo.root,
      encoding: "utf8",
      env: {
        ...Object.fromEntries(
          Object.entries(process.env).filter(([name]) => !name.startsWith("GIT_")),
        ),
        GIT_CONFIG_GLOBAL: "/dev/null",
        GIT_CONFIG_NOSYSTEM: "1",
        GIT_AUTHOR_NAME: "Dev",
        GIT_AUTHOR_EMAIL: "dev@example.com",
        GIT_COMMITTER_NAME: "Dev",
        GIT_COMMITTER_EMAIL: "dev@example.com",
      },
    });

const succeeds = (result: CliResult): void => {
  expect(result.code, result.stderr + result.stdout).toBe(0);
};

// A repository whose every holdout is in a ledger and whose violations are in
// the baseline, committed.
const settled = (language: Language): Repo => {
  const repo = createRepo({
    profile: language.profile,
    files: { ...language.beside, [language.file]: language.whole, ".gitignore": "node_modules\n" },
    manifest: manifestOf(language),
  });

  repos.push(repo);
  succeeds(cli(repo, ["objectives", "clear", "move", "src"]));
  succeeds(cli(repo, ["campaigns", "note", "scope", "started", "src", "--by", "me"]));
  succeeds(cli(repo, ["baseline", "src"]));
  succeeds(check(repo, ["src"]));

  const git = gitIn(repo);
  git("init", "-q");
  git("add", "-A");
  git("commit", "-q", "-m", "start");

  return repo;
};

// Every file a verb writes, by what it holds.
const written = (repo: Repo): Readonly<Record<string, string>> => {
  const kept = repo.list(".architecture-campaigns");

  return Object.fromEntries(
    [...kept, ".architecture-baseline.json"].map((file) => [file, repo.read(file)]),
  );
};

const WRITES: ReadonlyArray<ReadonlyArray<string>> = [
  ["objectives", "clear", "src"],
  ["objectives", "clear", "move/legacy", "src"],
  ["objectives", "concede", "move", "src", "--reason", "r", "--by", "me"],
  ["campaigns", "attest", "scope", "ran", "src", "--reason", "r", "--by", "me"],
  ["campaigns", "note", "scope", "text", "src", "--by", "me"],
  ["campaigns", "status", "--changed", "src", "--hotfix", "r", "--by", "me"],
  ["baseline", "src"],
];

describe.each(LANGUAGES)("a $name file that does not parse", (language) => {
  const { broken, file, grown, whole } = language;

  it("fails check by name, and calls nothing in it fixed", () => {
    const repo = settled(language);
    const before = check(repo, ["src"]).json;
    expect(before.unparsed).toEqual([]);
    repo.write(file, broken);

    const { code, json, stderr } = check(repo, ["src"]);
    expect(code).toBe(1);
    expect(stderr).toContain("files could not be parsed");
    expect(json.ok).toBe(false);
    expect(json.unparsed).toEqual([file]);
    expect(json.stale).toEqual([]);
    expect(json.campaigns[0]).toMatchObject({
      unparsed: [file],
      new: [],
      stale: [],
      drifted: 0,
      missingLedger: false,
      complete: false,
    });
    expect(cli(repo, ["check", "src"]).stdout).toContain(file);

    const conformance = cli(repo, ["conformance", "--json", "src"]);
    succeeds(conformance);
    expect(JSON.parse(conformance.stdout)).toMatchObject({
      ok: false,
      unparsed: [file],
      campaigns: [{ unparsed: [file], complete: false }],
    });

    const facts = cli(repo, ["facts", "--json", file]);
    succeeds(facts);
    expect(JSON.parse(facts.stdout)).toMatchObject({ file, unparsed: true });

    repo.write(file, whole);
    const after = check(repo, ["src"]);
    succeeds(after);
    expect(after.json).toEqual(before);
    expect(JSON.parse(cli(repo, ["facts", "--json", file]).stdout)).not.toHaveProperty("unparsed");
  });

  it("leaves every ledger, record and baseline as it was, whatever is run", () => {
    const repo = settled(language);
    const before = written(repo);
    repo.write(file, broken);

    for (const argv of WRITES) {
      const result = cli(repo, argv);
      expect(result.code, argv.join(" ")).toBe(1);
      expect(result.stderr, argv.join(" ")).toContain(`could not parse ${file}`);
      expect(written(repo), argv.join(" ")).toEqual(before);
    }

    succeeds(cli(repo, ["campaigns", "status", "src"]));
    expect(written(repo)).toEqual(before);

    // As it was before: nothing to clear, and nothing left to say.
    repo.write(file, whole);
    succeeds(cli(repo, ["objectives", "clear", "src"]));
    succeeds(cli(repo, ["baseline", "src"]));
    expect(written(repo)).toEqual(before);
    succeeds(check(repo, ["src"]));
  });

  it("lets the change that repairs it through, and still catches what that change adds", () => {
    const repo = settled(language);
    const git = gitIn(repo);
    repo.write(file, broken);
    git("commit", "-qam", "broken");

    const nudge = (): CliResult =>
      cli(repo, ["campaigns", "status", "--changed", "--base", "HEAD", "src", "--json"]);

    repo.write(file, whole);
    const repaired = nudge();
    succeeds(repaired);
    expect(repaired.stderr).toContain(`could not parse ${file} in the tree at HEAD`);
    expect(JSON.parse(repaired.stdout)).toMatchObject({ ok: true, sectors: [{ added: [] }] });

    repo.write(file, grown);
    const added = nudge();
    expect(added.code).toBe(1);
    expect(JSON.parse(added.stdout)).toMatchObject({
      ok: false,
      sectors: [{ verdict: "back", added: [expect.stringMatching(/legacy_?new$/i)], conceded: [] }],
    });

    // Conceded in the same change, it is let through, and said.
    succeeds(cli(repo, ["objectives", "concede", "move", "src", "--reason", "r", "--by", "me"]));
    const conceded = nudge();
    succeeds(conceded);
    expect(JSON.parse(conceded.stdout)).toMatchObject({
      sectors: [{ added: [], conceded: [expect.stringMatching(/legacy_?new$/i)] }],
    });

    // Written into the ledger by hand, with no concession, it is said as well.
    const ledger = ".architecture-campaigns/move/legacy.json";

    const byHand = JSON.parse(repo.read(ledger)) as {
      concessions: ReadonlyArray<string>;
      readonly sectors: { readonly scope: { initial: number } };
    };

    byHand.concessions = [];
    byHand.sectors.scope.initial += 1;
    repo.write(ledger, `${JSON.stringify(byHand, null, 2)}\n`);
    succeeds(check(repo, ["src"]));
    const unsaid = nudge();
    succeeds(unsaid);
    expect(JSON.parse(unsaid.stdout)).toMatchObject({
      sectors: [{ added: [], conceded: [expect.stringMatching(/legacy_?new$/i)] }],
    });
  });
});

describe("what holds a campaign", () => {
  type Term = Readonly<Record<string, unknown>>;

  // One campaign for each thing a campaign may ask, over one broken file. It is
  // held where a file that does not parse can change the answer.
  const EXPORTS = { exports: { name: "legacy*" } };
  const REPORT = { report: { file: "lint.txt", format: "tsc" } };

  const PROBE = {
    path: "src/legacy.ts",
    source: 'import "node:fs";\nexport class legacyX {\n  old() {\n    this.old();\n  }\n}\n',
    files: ["src/legacy.test.ts"],
    edges: { "node:fs": { builtin: "fs" } },
    report: [{ line: 3, code: "TS1", message: "m" }],
  };

  const fires = { probes: { fires: [PROBE] } };

  const detects = (match: Term, holdout = "file"): Term => ({
    objectives: { one: { holdout, match, ...fires } },
  });

  const byPath = { path: { file: "legacy" } };

  const HELD: Readonly<Record<string, Term>> = {
    imports: detects({ imports: { resolves: { builtin: "fs" } } }),
    exports: detects(EXPORTS),
    members: detects({ members: { subject: "calls", name: "old" } }),
    syntax: detects({ syntax: { kind: "class_declaration" } }),
    fn: detects({ fn: "./detect.mjs#named" }),
    "report-declaration": detects(REPORT, "declaration"),
    "report-match": detects(REPORT, "match"),
    "in-all": detects({ all: [byPath, EXPORTS] }),
    "in-any": detects({ any: [byPath, EXPORTS] }),
    "in-not": detects({ all: [byPath, { not: { exports: { name: "other" } } }] }),
    has: { objectives: { one: { holdout: "sector", sector: { has: EXPORTS }, ...fires } } },
    "measure-fn": {
      objectives: { one: { measure: { fn: "./detect.mjs#counted" }, direction: "down", ...fires } },
    },
    "end-state": {
      perimeter: { glob: "src/*/" },
      objectives: {},
      endState: { "~/": { layout: "open", children: {}, imports: { allow: ["~/**"] } } },
    },
  };

  const NOT_HELD: Readonly<Record<string, Term>> = {
    path: detects(byPath),
    content: detects({ content: { regex: "legacy" } }),
    requires: detects({ requires: ["legacy.test.ts"] }),
    "report-file": detects(REPORT),
    "measure-lines": {
      objectives: { one: { measure: { lines: true }, direction: "down" } },
    },
    "measure-report": {
      objectives: { one: { measure: REPORT, direction: "down", ...fires } },
    },
    "end-state-structure": {
      perimeter: { glob: "src/*/" },
      objectives: {},
      endState: { "~/": { layout: "open", children: {} } },
    },
  };

  it("is a term whose answer the parse can change, and no other", () => {
    const repo = createRepo({
      files: {
        "src/a/legacy.ts": "export const legacyA = ;\n",
        "lint.txt": "",
        "detect.mjs":
          "export const named = ({ facts }) => facts.exportSites.length > 0;\nexport const counted = ({ facts }) => facts.exportSites.length;\n",
      },
      manifest: {
        resolve: { scopes: [typescript.scope], unresolved: "off" },
        tree: { "src/": { layout: "open", children: {} } },
        campaigns: Object.fromEntries(
          Object.entries({ ...HELD, ...NOT_HELD }).map(([id, campaign]) => [
            id,
            { why: "w", how: "h", scope: ["src/**"], ...campaign },
          ]),
        ),
      },
    });

    repos.push(repo);
    const { json } = check(repo, ["src"]);
    const held = json.campaigns.filter((one) => one.unparsed !== undefined).map((one) => one.id);
    expect(held.sort()).toEqual(Object.keys(HELD).sort());
    expect(json.campaigns).toHaveLength(Object.keys(HELD).length + Object.keys(NOT_HELD).length);
  });
});

describe("a file handed to the wrong language", () => {
  it("is named until a scope of its own language takes it", () => {
    const own = { ...typescript.scope, files: "\\.js$" };

    const files = {
      "Cargo.toml": '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2024"\n',
      "src/lib.rs": "pub fn f() {}\n",
      "src/page.js": "export const a = 1;\n",
    };

    const manifest = (scopes: ReadonlyArray<unknown>): Readonly<Record<string, unknown>> => ({
      resolve: { scopes, unresolved: "off" },
      tree: { "src/": { layout: "open", children: {} } },
    });

    const repo = createRepo({ profile: rust, files, manifest: manifest([rust.scope, own]) });
    repos.push(repo);
    expect(check(repo, ["src"])).toMatchObject({ code: 1, json: { unparsed: ["src/page.js"] } });

    repo.writeManifest(manifest([own, rust.scope]));
    expect(check(repo, ["src"])).toMatchObject({ code: 0, json: { unparsed: [] } });
  });
});

describe("a file only a campaign sees", () => {
  // The walk leaves out a `.js` file that git ignores, and the campaign's
  // `scope.extensions` brings it back in: `check` does not list it, and the
  // campaign reads its facts all the same.
  const FILE = "src/out/built.js";

  const repoOf = (match: Readonly<Record<string, unknown>>, source: string): Repo => {
    const repo = createRepo({
      files: { "src/a.ts": "export const a = 1;\n", [FILE]: source, ".gitignore": "src/out/\n" },
      manifest: {
        resolve: { scopes: [typescript.scope], unresolved: "off" },
        tree: { "src/": { layout: "open", children: {} } },
        campaigns: {
          built: {
            why: "w",
            how: "h",
            scope: { path: "src/**", extensions: [".js"] },
            objectives: { legacy: { holdout: "file", match, probes: { fires: [PROBE] } } },
          },
        },
      },
    });

    repos.push(repo);

    return repo;
  };

  const PROBE = { path: "src/out/x.js", source: "export const legacyX = 1;" };

  it("holds that campaign, though check has no file to list", () => {
    const repo = repoOf({ exports: { name: "legacy*" } }, "export const legacyA = 1;\n");
    succeeds(cli(repo, ["objectives", "clear", "built", "src"]));
    succeeds(check(repo, ["src"]));
    const ledger = repo.read(".architecture-campaigns/built/legacy.json");

    repo.write(FILE, "export const legacyA = ;\n");
    const { code, json } = check(repo, ["src"]);
    expect(code).toBe(1);
    expect(json).toMatchObject({ ok: false, files: 1, unparsed: [] });
    expect(json.campaigns[0]).toMatchObject({ unparsed: [FILE], stale: [] });
    expect(cli(repo, ["objectives", "clear", "src"]).code).toBe(1);
    expect(repo.read(".architecture-campaigns/built/legacy.json")).toBe(ledger);
  });

  it("does not hold a campaign that asks only for its path or its text", () => {
    const repo = repoOf({ content: { regex: "legacy" } }, "export const legacyA = 1;\n");
    succeeds(cli(repo, ["objectives", "clear", "built", "src"]));
    repo.write(FILE, "export const legacyA = ;\n");

    const { json, ...result } = check(repo, ["src"]);
    succeeds(result);
    expect(json.campaigns[0]).not.toHaveProperty("unparsed");
  });
});
