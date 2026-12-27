import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { type FileSpec, type Profile, rust, source, typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// A pattern over paths is about a whole path, or a folder and what is beneath
// it: `foo/**` is not about `foobar/`. Each key that takes one is asked for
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

  const sectors = (campaign: Manifest): Readonly<Record<string, number>> => {
    repo.writeManifest({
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

  it("shared", () => {
    expect(sectors({ scope: "src/**", shared: "src/foo/**" })).toMatchObject({ scope: 2 });
  });
});
