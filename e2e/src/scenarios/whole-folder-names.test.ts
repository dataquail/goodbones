import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { type FileSpec, type Profile, rust, source, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A pattern over paths is about whole names: a path, what is beneath it, and a
// file of that name with any extension. `foo/**` is not about `foobar/`. Each key that takes one is asked for
// `foo` where `foobar` does the same, and once more with `foo*`, which is about
// both, as `foo/**` was up to 0.4.0.

const RULE = "rule";

type Manifest = Readonly<Record<string, unknown>>;

type Vacancy = { readonly node: string; readonly allowances: number; readonly graph?: string };

type Case = {
  readonly key: string;
  // A manifest that states the one rule, with the glob in the key's place.
  readonly manifest: (glob: string) => Manifest;
  // Where the glob is about `foo`: which of the two folders is reported.
  readonly reported: "foo" | "foobar";
  // The folder that the glob names, and the one the findings are in.
  readonly named: "lib" | "ring" | "src";
  readonly found?: "ring";
  // The graph is not what a planted file is judged by.
  readonly planted?: false;
  // The name of the rule, where it takes none of its own.
  readonly rule?: string;
};

const open = (node: Manifest): Manifest => ({ tree: { "src/": { layout: "open", ...node } } });

const denied = (rule: Manifest): Manifest =>
  open({
    imports: { message: "m", unrestricted: true, deny: [{ id: RULE, message: "m", ...rule }] },
  });

const graph = (kind: string, rule: Manifest): Manifest => ({
  graph: { [kind]: [{ name: RULE, message: "m", ...rule }] },
  tree: {},
});

const CASES: ReadonlyArray<Case> = [
  {
    key: "imports.allow",
    manifest: (allow) => open({ imports: { message: "m", allow } }),
    rule: "src/imports",
    reported: "foobar",
    named: "lib",
  },
  {
    key: "imports.deny.match",
    manifest: (match) => denied({ match }),
    reported: "foo",
    named: "lib",
  },
  {
    key: "imports.deny.matchNot",
    manifest: (matchNot) => denied({ match: "lib/**", matchNot }),
    reported: "foobar",
    named: "lib",
  },
  {
    key: "deny.match",
    manifest: (match) => ({ deny: [{ id: RULE, message: "m", match }], tree: {} }),
    reported: "foo",
    named: "lib",
  },
  {
    key: "deny.matchNot",
    manifest: (matchNot) => ({
      deny: [{ id: RULE, message: "m", match: "lib/**", matchNot }],
      tree: {},
    }),
    reported: "foobar",
    named: "lib",
  },
  {
    key: "importedBy.allow",
    manifest: (allow) => ({
      tree: { "lib/": { layout: "open", importedBy: { message: "m", allow } } },
    }),
    rule: "lib/imported-by",
    reported: "foobar",
    named: "src",
  },
  {
    key: "exports.module",
    manifest: (module) => ({
      exports: [{ name: RULE, message: "m", module, symbols: ["thing"] }],
      tree: {},
    }),
    reported: "foo",
    named: "lib",
  },
  {
    key: "graph.cycles.within",
    manifest: (within) => graph("cycles", { within }),
    reported: "foo",
    named: "ring",
    found: "ring",
    planted: false,
  },
  {
    key: "graph.cycles.withinNot",
    manifest: (withinNot) => graph("cycles", { within: "ring/**", withinNot }),
    reported: "foobar",
    named: "ring",
    found: "ring",
    planted: false,
  },
  {
    key: "graph.orphans.within",
    manifest: (within) => graph("orphans", { within, entry: "none/**" }),
    reported: "foo",
    named: "src",
    planted: false,
  },
  {
    key: "graph.orphans.withinNot",
    manifest: (withinNot) => graph("orphans", { within: "src/**", withinNot, entry: "none/**" }),
    reported: "foobar",
    named: "src",
    planted: false,
  },
  {
    key: "graph.orphans.entry",
    manifest: (entry) => graph("orphans", { within: "src/**", entry }),
    reported: "foobar",
    named: "src",
    planted: false,
  },
  {
    key: "graph.reach.from",
    manifest: (from) => graph("reach", { from, to: "lib/**" }),
    reported: "foo",
    named: "src",
    planted: false,
  },
  {
    key: "graph.reach.fromNot",
    manifest: (fromNot) => graph("reach", { from: "src/**", fromNot, to: "lib/**" }),
    reported: "foobar",
    named: "src",
    planted: false,
  },
  {
    key: "graph.reach.to",
    manifest: (to) => graph("reach", { from: "src/**", to }),
    reported: "foo",
    named: "lib",
    planted: false,
  },
  {
    key: "graph.reach.toNot",
    manifest: (toNot) => graph("reach", { from: "src/**", to: "lib/**", toNot }),
    reported: "foobar",
    named: "lib",
    planted: false,
  },
  {
    key: "graph.reach.via",
    manifest: (via) => graph("reach", { from: "src/**", to: "end/**", via }),
    reported: "foobar",
    named: "lib",
    planted: false,
  },
];

describe.each([typescript, rust])(
  "whole folder names under a $language scope",
  (profile: Profile) => {
    const at = (file: string): string => `${file}${profile.extension}`;

    const naming = (from: string, to: string): FileSpec =>
      source({
        imports: [{ from: profile.specifier(at(from), at(to)), names: ["thing"] }],
        exports: ["thing"],
      });

    const both = (folder: string): Readonly<Record<string, FileSpec>> => ({
      [at(`src/${folder}/x`)]: naming(`src/${folder}/x`, `lib/${folder}/x`),
      [at(`lib/${folder}/x`)]: naming(`lib/${folder}/x`, "end/x"),
      [at(`ring/${folder}/a`)]: naming(`ring/${folder}/a`, `ring/${folder}/b`),
      [at(`ring/${folder}/b`)]: naming(`ring/${folder}/b`, `ring/${folder}/a`),
    });

    const repo = createRepo({
      profile,
      files: { ...both("foo"), ...both("foobar"), [at("end/x")]: source({ exports: ["thing"] }) },
      manifest: {},
    });

    afterAll(repo.dispose);

    const check = (manifest: Manifest): CheckJson => {
      repo.writeManifest({ resolve: { scopes: [profile.scope] }, ...manifest });
      const { stderr, stdout } = cli(repo, ["check", "src", "lib", "ring", "end", "--json"]);

      expect(stderr).not.toContain("Invalid");

      return JSON.parse(stdout) as CheckJson;
    };

    const foldersIn = (json: CheckJson, top: string): ReadonlyArray<string> => [
      ...new Set(
        json.violations
          .filter((one) => one.file.startsWith(`${top}/`))
          .map((one) => one.file.split("/")[1] ?? ""),
      ),
    ];

    it.each(CASES)("$key", ({ found, manifest, named, planted, reported, rule }) => {
      const top = found ?? "src";

      expect(foldersIn(check(manifest(`${named}/foo/**`)), top)).toEqual([reported]);

      if (planted !== false) {
        const plants = ["foo", "foobar"].map((folder) => ({
          name: folder,
          plant: [
            {
              write: at(`src/${folder}/new`),
              text: profile.render(naming(`src/${folder}/new`, `lib/${folder}/x`)),
            },
          ],
          [folder === reported ? "refused" : "allowed"]: [rule ?? RULE],
        }));

        repo.write("architecture.test.yaml", toYaml({ plants }));
        const { code, stderr, stdout } = cli(repo, ["test"]);

        expect(`${stderr}${stdout}`).toContain("2 expectations, 0 failed");
        expect(code).toBe(0);
      }

      // A `/` at the end is the folder alone, and the wildcard before it takes no file.
      for (const glob of [`${named}/foo/`, `${named}/*oo/`]) {
        expect(foldersIn(check(manifest(glob)), top)).toEqual([reported]);
      }

      // What a key selects by `foo*` is both; what it lets through leaves none.
      expect(foldersIn(check(manifest(`${named}/foo*`)), top)).toEqual(
        reported === "foo" ? ["foo", "foobar"] : [],
      );
    });

    it("limits.outside", () => {
      const outside = (glob: string): number =>
        check({ limits: { outside: glob }, tree: {} }).outside;

      expect(outside("ring/foo/**")).toBe(2);
      expect(outside("ring/foo*")).toBe(4);
      expect(outside("ring/*/")).toBe(4);
      expect(outside("ring/f*/")).toBe(4);
      expect(outside("ring/**/")).toBe(4);
      expect(outside("ring/foo/*/")).toBe(0);
    });

    it("a rule of graph that selects no file is vacant", () => {
      const vacant = (manifest: Manifest): ReadonlyArray<Vacancy> => {
        check(manifest);

        return (
          JSON.parse(cli(repo, ["conformance", "src", "lib", "--json"]).stdout) as {
            readonly vacant: ReadonlyArray<Vacancy>;
          }
        ).vacant;
      };

      // Up to 0.4.0 this was about `foo/` and `foobar/`.
      expect(vacant(graph("reach", { from: "src/fo", to: "lib/**" }))).toEqual([
        { node: "graph.reach.from", allowances: 0, graph: RULE },
      ]);
      expect(vacant(graph("reach", { from: "src/foo", to: "li" }))).toEqual([
        { node: "graph.reach.to", allowances: 0, graph: RULE },
      ]);
      expect(vacant(graph("reach", { from: "src/foo", to: "lib/foo" }))).toEqual([]);
      expect(vacant(graph("cycles", { within: "src/*", withinNot: "src/foo*" }))).toEqual([
        { node: "graph.cycles.within", allowances: 0, graph: RULE },
      ]);
      expect(vacant(graph("orphans", { within: "src/fo", entry: "src/foo" }))).toEqual([
        { node: "graph.orphans.within", allowances: 0, graph: RULE },
      ]);
    });
  },
);

describe("whole folder names in a campaign", () => {
  const probes = { fires: [{ path: "src/foo/a.ts", source: "legacy();" }] };

  const repo = createRepo({
    files: Object.fromEntries(
      ["src/foo/a.ts", "src/foobar/a.ts", "src/foobar.ts"].map((file) => [file, "legacy();\n"]),
    ),
    manifest: {},
  });

  afterAll(repo.dispose);

  const sectorsOf = (
    repo: Repo,
    campaign: Manifest,
    aliases: Manifest = {},
  ): Readonly<Record<string, number>> => {
    repo.writeManifest({
      aliases,
      resolve: { scopes: [typescript.scope] },
      tree: {},
      campaigns: {
        move: {
          title: "Move",
          objectives: {
            calls: {
              intent: "No calls.",
              holdout: "file",
              match: { content: { regex: "legacy" } },
              probes,
            },
          },
          ...campaign,
        },
      },
    });
    const { stderr, stdout } = cli(repo, ["check", "src", "--json"]);

    expect(stderr).not.toContain("Invalid");
    const [move] = (JSON.parse(stdout) as CheckJson).campaigns;

    return Object.fromEntries((move?.sectors ?? []).map((one) => [one.name, one.files]));
  };

  const sectors = (campaign: Manifest) => sectorsOf(repo, campaign);

  it("scope", () => {
    expect(sectors({ scope: "src/foo/**" })).toEqual({ scope: 1 });
    expect(sectors({ scope: "src/foo*" })).toEqual({ scope: 3 });
    expect(sectors({ scope: "src/*/" })).toEqual({ scope: 2 });
    expect(sectors({ scope: "src/**/" })).toEqual({ scope: 2 });
    expect(sectors({ scope: "src/g*/ src/f*/".split(" ") })).toEqual({ scope: 2 });
  });

  it("perimeter, whose match is the name of the sector", () => {
    expect(sectors({ scope: "src/**", perimeter: { glob: "src/foo" } })).toEqual({
      "src/foo": 1,
      legacy: 2,
    });
    expect(sectors({ scope: "src/**", perimeter: { glob: "src/*" } })).toEqual({
      "src/foo": 1,
      "src/foobar": 1,
      "src/foobar.ts": 1,
    });
    expect(sectors({ scope: "src/**", perimeter: { glob: "src/*/" } })).toEqual({
      "src/foo": 1,
      "src/foobar": 1,
      legacy: 1,
    });
  });

  it("perimeter, whose match may stop at an extension", () => {
    const pages = createRepo({
      files: Object.fromEntries(
        ["home.page.ts", "home.page.css.ts", "about.page.ts", "about.pages.ts"].map((name) => [
          `src/${name}`,
          "legacy();\n",
        ]),
      ),
    });

    try {
      expect(sectorsOf(pages, { scope: "src/**", perimeter: { glob: "src/*.page" } })).toEqual({
        "src/home.page": 2,
        "src/about.page": 1,
        legacy: 1,
      });
    } finally {
      pages.dispose();
    }
  });

  it("an alias for the root", () => {
    const aliases = { "~": "" };

    expect(sectorsOf(repo, { scope: "~/src/foo" }, aliases)).toEqual({ scope: 1 });
    expect(sectorsOf(repo, { scope: "~/**" }, aliases)).toEqual({ scope: 3 });
  });

  it("shared", () => {
    expect(sectors({ scope: "src/**", shared: "src/foo/**" })).toMatchObject({ scope: 2 });
  });
});

// A module is a file beside its folder, in Rust and in TypeScript, and a pattern
// of the folder's name is about both.
describe.each([
  {
    language: "typescript",
    profile: typescript,
    files: {
      "src/db.ts": 'export { x } from "./db/x.ts";\nexport const thing = 1;\n',
      "src/db/x.ts": "export const x = 1;\n",
      "src/db.old/x.ts": "export const old = 1;\n",
      "src/dbx.ts": "export const other = 1;\n",
      "src/api/a.ts":
        'import { thing } from "../db.ts";\nimport { x } from "../db/x.ts";\nimport { old } from "../db.old/x.ts";\nimport { other } from "../dbx.ts";\nvoid [thing, x, old, other];\n',
    },
    folder: ["src/db/x.ts"],
    module: ["src/db.ts", "src/db/x.ts"],
    all: ["src/db.old/x.ts", "src/db.ts", "src/db/x.ts", "src/dbx.ts"],
  },
  {
    language: "rust",
    profile: rust,
    files: {
      "Cargo.toml": '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2024"\n',
      "src/lib.rs": "pub mod api;\npub mod db;\npub mod dbx;\n",
      "src/db.rs": "pub mod x;\npub struct Thing;\n",
      "src/db/x.rs": "pub struct X;\n",
      "src/dbx.rs": "pub struct Other;\n",
      "src/api/mod.rs": "pub mod a;\n",
      "src/api/a.rs":
        "use crate::db::Thing;\nuse crate::db::x::X;\nuse crate::dbx::Other;\npub type T = (Thing, X, Other);\n",
    },
    folder: ["src/db/x.rs"],
    module: ["src/db.rs", "src/db/x.rs"],
    all: ["src/db.rs", "src/db/x.rs", "src/dbx.rs"],
  },
])("a module beside its folder in $language", ({ all, files, folder, module, profile }) => {
  const repo = createRepo({ profile, files, manifest: {} });

  afterAll(repo.dispose);

  // What `src/api/` is refused.
  const refused = (manifest: Manifest): ReadonlyArray<string> => {
    repo.writeManifest({
      resolve: { scopes: [profile.scope] },
      aliases: { "~": "" },
      ...manifest,
    });
    const { stderr, stdout } = cli(repo, ["check", "src", "--json"]);

    expect(stderr).not.toContain("Invalid");

    return [
      ...new Set(
        (JSON.parse(stdout) as CheckJson).violations
          .filter((one) => one.file.startsWith("src/api/"))
          .map((one) => (one.subject ?? "").replace(/#.*$/u, ""))
          // Its own files are not asked about: `mod.rs` names one.
          .filter((one) => !one.startsWith("src/api/")),
      ),
    ].sort();
  };

  const from = (imports: Manifest): Manifest => ({
    tree: { "src/api/": { layout: "open", imports: { message: "m", ...imports } } },
  });

  const deny = (match: string): Manifest => ({ deny: [{ message: "m", match }], tree: {} });

  const without = (some: ReadonlyArray<string>) => all.filter((one) => !some.includes(one));

  it.each(["src/db", "src/db/**", "~/src/db", "~/src/db/**", "src/d[^x]/**"])(
    "is both by %s",
    (glob) => {
      expect(refused(deny(glob))).toEqual(module);
      expect(refused(from({ allow: glob }))).toEqual(without(module));
      expect(refused(from({ unrestricted: true, deny: [{ message: "m", match: glob }] }))).toEqual(
        module,
      );
      expect(
        refused({ deny: [{ message: "m", match: "src/d**", matchNot: glob }], tree: {} }),
      ).toEqual(without(module));
    },
  );

  it.each(["src/db/", "~/src/db/"])("is the folder alone by %s", (glob) => {
    expect(refused(deny(glob))).toEqual(folder);
    expect(refused(from({ allow: glob }))).toEqual(without(folder));
  });

  it("is left out whole by an except", () => {
    const own = (except: string): number => {
      repo.writeManifest({
        resolve: { scopes: [profile.scope] },
        deny: [{ message: "m", match: "src/**", except }],
        tree: {},
      });
      const json = JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson;

      return json.violations.filter((one) => one.file.startsWith("src/api")).length;
    };

    expect(own("src/api")).toBe(0);
    expect(own("src/api/**")).toBe(0);
    expect(own("src/ap")).toBeGreaterThan(0);
  });

  it("is everything by an alias for the root", () => {
    expect(refused(deny("~/**"))).toEqual(all);
    // In a key of the tree too, which was about no file up to 0.4.0.
    const { tree } = from({ allow: "~/src/db" }) as { tree: Manifest };

    expect(refused({ tree: { "~/src/api/": tree["src/api/"] } })).toEqual(without(module));
  });
});

describe("a builtin's name", () => {
  const repo = createRepo({
    files: {
      "src/a.ts": 'import "node:fs";\nimport "node:fs/promises";\nimport "path";\n',
    },
  });

  afterAll(repo.dispose);

  const refused = (match: string): ReadonlyArray<string | null> => {
    repo.writeManifest({
      resolve: { scopes: [typescript.scope] },
      deny: [{ message: "m", match }],
      tree: {},
    });

    return (JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson).violations
      .map((one) => one.subject)
      .sort();
  };

  it.each(["node:", "node:*", "node:**"])("is every one of the scheme by %s", (glob) => {
    expect(refused(glob)).toHaveLength(3);
  });

  it("is itself and what is beneath it", () => {
    expect(refused("node:fs")).toEqual(["node:fs", "node:fs/promises"]);
    expect(refused("node:f")).toEqual([]);
  });
});

describe("a class that takes all but some names", () => {
  const ring = (folder: string) => ({
    [`lib/${folder}/a.ts`]: 'import { b } from "./b.ts";\nexport const a = b;\n',
    [`lib/${folder}/b.ts`]: 'import { a } from "./a.ts";\nexport const b = a;\n',
  });

  const repo = createRepo({
    files: {
      ...ring("v0"),
      ...ring("v1"),
      "src/a.ts": 'import "../lib/v0/a.ts";\nimport "../lib/v1/a.ts";\n',
    },
  });

  afterAll(repo.dispose);

  const files = (manifest: Manifest): ReadonlyArray<string> => {
    repo.writeManifest({ resolve: { scopes: [typescript.scope] }, tree: {}, ...manifest });
    const { stderr, stdout } = cli(repo, ["check", "src", "lib", "--json"]);

    expect(stderr).not.toContain("Invalid");

    return (JSON.parse(stdout) as CheckJson).violations.map((one) => one.subject ?? one.file);
  };

  it("loads in a denial and in graph.cycles, and reports", () => {
    const denied = files({ deny: [{ message: "m", match: "lib/v[^0]/**" }] });

    expect([...new Set(denied)].sort()).toEqual(["lib/v1/a.ts", "lib/v1/b.ts"]);
    expect(files(graph("cycles", { within: "lib/v[^0]/**" }))).toHaveLength(1);
  });
});
