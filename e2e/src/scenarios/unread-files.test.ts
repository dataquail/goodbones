import { afterEach, describe, expect, it } from "vitest";

import { check, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A file that a node states a rule over and no pack reads (#338): the rule
// judges nothing there, so `check` names the file and fails.

let repo: Repo | undefined;

afterEach(() => {
  repo?.dispose();
  repo = undefined;
});

const succeeds = (result: { readonly code: number; readonly stderr: string }): void => {
  expect(result.code, result.stderr).toBe(0);
};

const web = { ...typescript.scope, files: "^web/" };
const imports = { message: "Only scripts.", allow: ["scripts/**"] };
const scripts = { layout: "open", imports, children: {} };

const files = {
  "web/a.ts": "export const a = 1;\n",
  "scripts/t.ts": 'import "node:fs";\n',
};

const manifestOf = (
  scope: unknown,
  node: unknown = scripts,
  rest: Readonly<Record<string, unknown>> = {},
): Readonly<Record<string, unknown>> => ({
  resolve: { scopes: [scope], unresolved: "error" },
  ...rest,
  tree: { "web/": { layout: "open", children: {} }, "scripts/": node },
});

const ROOTS = ["web", "scripts"];

describe("a file no pack reads, under a rule of a node", () => {
  it("is named, with the node and why, where no scope covers it", () => {
    repo = createRepo({ files, manifest: manifestOf(web) });
    const { code, json, stderr } = check(repo, ROOTS);

    expect(code).toBe(1);
    expect(stderr).toContain("no pack reads");
    expect(json).toMatchObject({
      ok: false,
      files: 2,
      violations: [],
      unparsed: [],
      unread: [
        {
          folder: "scripts",
          node: "scripts/",
          rules: ["scripts/imports"],
          files: ["scripts/t.ts"],
        },
      ],
    });
    expect(json.unread[0]).not.toHaveProperty("language");
    expect(cli(repo, ["check", ...ROOTS]).stdout).toContain(
      "scripts/t.ts: under scripts/imports, and no resolve scope covers it",
    );
    expect(cli(repo, ["explain", "scripts/t.ts"]).stdout).toContain("no pack reads it");

    const snapshot = cli(repo, ["conformance", "--json", ...ROOTS]);
    expect(JSON.parse(snapshot.stdout)).toMatchObject({ ok: false, unread: json.unread });
  });

  it("is named where its ending is one the manifest reaches no pack for", () => {
    repo = createRepo({
      files: { "scripts/t.ts": "export const t = 1;\n", "scripts/t.rs": "use std::fs;\n" },
      manifest: manifestOf(typescript.scope),
    });
    const { code, json } = check(repo, ["scripts"]);

    expect(code).toBe(1);
    // It is not of the tree the manifest is about, and is not counted there.
    expect(json.files).toBe(1);
    expect(json.unread).toMatchObject([{ files: ["scripts/t.rs"], language: "typescript" }]);
  });

  it("is named where another language's scope takes it, unless it is unparsed", () => {
    const own = { ...rust.scope, files: "^web/" };
    repo = createRepo({
      files: {
        "Cargo.toml": "[workspace]\nmembers = []\n",
        "scripts/empty.rs": "",
        "scripts/f.rs": "pub fn f() {}\n",
      },
      manifest: {
        resolve: { scopes: [own, typescript.scope], unresolved: "off" },
        tree: { "scripts/": scripts },
      },
    });
    const { json } = check(repo, ["scripts"]);

    expect(json.unparsed).toEqual(["scripts/f.rs"]);
    expect(json.unread).toMatchObject([{ files: ["scripts/empty.rs"], language: "typescript" }]);
  });

  it("is left alone where only the root, a layout or an importer's rule is over it", () => {
    repo = createRepo({
      files,
      manifest: manifestOf(
        web,
        { layout: "open", importedBy: { message: "m", allow: ["web/**"] }, children: {} },
        { deny: [{ message: "m", match: "legacy/**" }] },
      ),
    });
    const { json, ...result } = check(repo, ROOTS);
    succeeds(result);
    expect(json.unread).toEqual([]);
  });

  it("is left alone when it is built, and git leaves it out", () => {
    repo = createRepo({
      profile: rust,
      files: { "scripts/lib.rs": "pub fn f() {}\n", "scripts/built.js": "1;\n" },
      manifest: {
        resolve: { scopes: [rust.scope], unresolved: "off" },
        tree: { "scripts/": scripts },
      },
    });
    expect(check(repo, ["scripts"]).json.unread).toHaveLength(1);
    repo.write(".gitignore", "*.js\n");
    expect(check(repo, ["scripts"]).json.unread).toEqual([]);
  });
});

describe("the ways out", () => {
  const passes = (manifest: Readonly<Record<string, unknown>>): void => {
    repo = createRepo({ files, manifest });
    const { json, ...result } = check(repo, ROOTS);
    succeeds(result);
    expect(json.unread).toEqual([]);
  };

  it("a scope of its language, which has the rule judge it", () => {
    repo = createRepo({ files, manifest: manifestOf(typescript.scope) });
    const { json } = check(repo, ROOTS);
    expect(json.unread).toEqual([]);
    expect(json.violations.map((one) => one.ruleName)).toEqual(["scripts/imports"]);
  });

  it("the rule at the key of the files it is meant for", () => {
    passes(manifestOf(web, { layout: "open", children: { "*.rs": { imports } } }));
  });

  it("a key that is unrestricted", () => {
    passes(
      manifestOf(web, { ...scripts, children: { "t.ts": { imports: { unrestricted: true } } } }),
    );
  });

  it("an `except`", () => {
    passes(
      manifestOf(web, {
        layout: "open",
        surface: [{ message: "m", forbid: true, except: "scripts/t.ts" }],
        children: {},
      }),
    );
  });
});

// What the message says to do is done to the letter, over trees whose violations are of every kind.
// None may go by it, and the file must be read, or be under no rule, afterwards.
type Tree = Readonly<Record<string, unknown>>;

type Advised = {
  readonly name: string;
  // Beside `src/a.ts` and `src/n.rs`, which every one of them has.
  readonly files?: Readonly<Record<string, string>>;
  readonly scopes?: ReadonlyArray<unknown>;
  readonly tree: Tree;
  // The nodes the message names a key beneath. None: it names no key.
  readonly beneath: ReadonlyArray<string>;
  // The entries whose `except` it names. None: it names no `except`.
  readonly excepted?: ReadonlyArray<string>;
  // What the keys leave to a scope: files of a node that no key is named beneath.
  readonly left?: ReadonlyArray<string>;
};

const fs = 'import "node:fs";\n';
const only = { message: "Only src.", allow: ["src/**"], external: [] };
const open = { layout: "open", children: {} };
const ruled = { layout: "open", imports: only };
const fn = "pub fn n() {}\n";
const call = "zz();\n";
const noCalls = { message: "No zz.", subject: "calls", match: "zz" };

const ADVISED: ReadonlyArray<Advised> = [
  {
    name: "an open folder",
    files: { "src/deep/b.ts": fs, "src/deep/n.rs": fn },
    tree: { "src/": { ...ruled, children: {} } },
    beneath: ["src/"],
  },
  {
    name: "keys beside the files",
    files: { "src/pure/b.ts": fs, "src/pure/n.rs": fn },
    tree: { "src/": { ...ruled, children: { "pure/": open, "a.ts": { message: "a" } } } },
    beneath: ["src/"],
  },
  {
    name: "a closed folder, whose layout never judged them",
    files: { "src/stray.ts": fs, "src/deep/b.ts": fs, "src/deep/n.rs": fn },
    tree: { "src/": { imports: only, children: { "a.ts": {} } } },
    beneath: ["src/"],
  },
  {
    name: "nodes within a node, each with its own allowlist",
    files: { "src/deep/b.ts": fs, "src/deep/n.rs": fn },
    tree: { "src/": { ...ruled, children: { "deep/": { ...ruled, children: {} } } } },
    beneath: ["src/", "src/deep/"],
  },
  {
    name: "a captured folder",
    files: { "src/x/b.ts": fs, "src/x/n.rs": fn, "src/y/n.rs": fn },
    tree: { "src/": { ...ruled, children: { "{m}/": { ...ruled, children: {} } } } },
    beneath: ["src/", "src/{m}/"],
  },
  {
    name: "a scope that covers some files of an ending and not others",
    files: { "src/lib/b.ts": fs, "src/c.ts": fs },
    scopes: [{ ...typescript.scope, files: "^src/(lib/|a[.]ts)" }],
    tree: { "src/": { ...ruled, children: {} } },
    beneath: [],
  },
  {
    name: "an ending that a scope reads elsewhere, in a closed folder",
    scopes: [
      { ...rust.scope, files: "^crates/" },
      { ...typescript.scope, files: "[.]ts$" },
    ],
    tree: { "src/": { imports: only, children: { "a.ts": {} } } },
    beneath: [],
  },
  {
    name: "a file key",
    tree: { "src/": { layout: "open", children: { "*": { imports: only } } } },
    beneath: [],
  },
  {
    name: "a file key of two endings",
    tree: { "src/": { layout: "open", children: { "*.ts|*.rs": { imports: only } } } },
    beneath: [],
  },
  {
    name: "a file key beside a folder's rule",
    files: { "src/b.test.ts": fs, "src/n.test.rs": fn },
    tree: { "src/": { ...ruled, children: { "*.test.*": { imports: only } } } },
    beneath: ["src/"],
    left: ["src/n.test.rs"],
  },
  {
    name: "a rule beside the allowlist, which a key does not end",
    files: { "src/b.ts": "export const b = 1;\n" },
    tree: {
      "src/": { ...ruled, surface: [{ message: "m", forbid: true }], children: {} },
    },
    beneath: ["src/"],
    excepted: ["src/surface-0"],
  },
  {
    name: "entries alone, of a folder and of one within it",
    files: { "src/deep/b.ts": call, "src/deep/n.rs": fn },
    tree: {
      "src/": {
        layout: "open",
        members: [noCalls],
        children: { "deep/": { layout: "open", members: [noCalls], children: {} } },
      },
    },
    beneath: [],
    excepted: ["src/deep/members-0", "src/members-0"],
  },
  {
    name: "an entry that has an `except`, at a captured folder",
    files: { "src/x/b.ts": call, "src/x/n.rs": fn, "src/y/n.rs": fn },
    tree: {
      "src/": {
        layout: "open",
        children: {
          "{m}/": {
            layout: "open",
            members: [{ ...noCalls, except: "**/*.test.ts" }],
            children: {},
          },
        },
      },
    },
    beneath: [],
    excepted: ["src/{m}/members-0"],
  },
  {
    name: "an entry of a file key of two endings",
    files: { "src/a.ts": call },
    tree: { "src/": { layout: "open", children: { "*.ts|*.rs": { members: [noCalls] } } } },
    beneath: [],
    excepted: ["src/*.ts/members-0"],
  },
  {
    name: "an entry with several globs of files",
    files: { "src/a.ts": call },
    tree: {
      "src/": { layout: "open", members: [{ ...noCalls, files: ["*.ts", "n.*"] }], children: {} },
    },
    beneath: [],
  },
  {
    name: "an entry whose ending a scope reads elsewhere",
    files: { "src/a.ts": call },
    scopes: [
      { ...rust.scope, files: "^crates/" },
      { ...typescript.scope, files: "[.]ts$" },
    ],
    tree: { "src/": { layout: "open", members: [noCalls], children: {} } },
    beneath: [],
  },
  {
    name: "a denial of the node's own",
    tree: {
      "src/": {
        layout: "open",
        imports: { ...only, deny: [{ message: "m", match: "legacy/**" }] },
        children: {},
      },
    },
    beneath: [],
  },
];

// The tree with `child` beneath the node that the keys of `written` lead to.
const withKey = (tree: Tree, written: string, key: string, child: unknown): Tree => {
  const at = Object.keys(tree).find((one) => written.startsWith(one));

  if (at === undefined) throw new Error(`no node "${written}"`);
  const node = tree[at] as { readonly children: Tree };
  const rest = written.slice(at.length);

  const children =
    rest === "" ? { ...node.children, [key]: child } : withKey(node.children, rest, key, child);

  return { ...tree, [at]: { ...node, children } };
};

// The keys as a rule's place has them: an entry goes by the first name of its key.
const placeOf = (keys: string): string => keys.replaceAll(/\|[^/]*/gu, "").replace(/\/$/u, "");

// The tree with `globs` in the `except` of the entry at `place`.
const withExcept = (tree: Tree, place: string, globs: ReadonlyArray<string>, at = ""): Tree =>
  Object.fromEntries(
    Object.entries(tree).map(([key, value]) => {
      const node = value as Tree & { readonly children?: Tree };
      const name = placeOf(`${at}${key}`);

      const entriesOf = (family: "members" | "surface") => {
        const entries = node[family] as ReadonlyArray<Tree> | undefined;

        return entries === undefined
          ? {}
          : {
              [family]: entries.map((entry, index) =>
                `${name}/${family}-${String(index)}` === place
                  ? { ...entry, except: [entry.except ?? [], globs].flat(2) }
                  : entry,
              ),
            };
      };

      const children =
        node.children === undefined
          ? {}
          : { children: withExcept(node.children, place, globs, `${at}${key}`) };

      return [key, { ...node, ...entriesOf("members"), ...entriesOf("surface"), ...children }];
    }),
  );

describe("what the message says to do", () => {
  const start = (one: Advised): ((scopes: ReadonlyArray<unknown>, tree: Tree) => Repo) => {
    const write = (scopes: ReadonlyArray<unknown>, tree: Tree) => ({
      resolve: { scopes, unresolved: "error" },
      tree,
    });

    const made = createRepo({
      files: {
        "Cargo.toml": '[package]\nname = "a"\n',
        "src/a.ts": fs,
        "src/n.rs": fn,
        ...one.files,
      },
      manifest: write(scopesOf(one), one.tree),
    });

    repo = made;

    return (scopes, tree) => {
      made.writeManifest(write(scopes, tree));

      return made;
    };
  };

  const scopesOf = (one: Advised): ReadonlyArray<unknown> => one.scopes ?? [typescript.scope];

  const found = (
    at: Repo,
  ): { violations: ReadonlyArray<string>; unread: ReadonlyArray<string> } => {
    const { json } = check(at, ["src"]);

    return {
      violations: json.violations.map((one) => one.fingerprint),
      unread: json.unread.flatMap((one) => one.files),
    };
  };

  it.each(ADVISED)("loses no violation by a key or an `except`: $name", (one) => {
    const rewrite = start(one);
    const before = found(repo as Repo);
    expect(before.violations.length).toBeGreaterThan(0);
    expect(before.unread.length).toBeGreaterThan(0);

    const said = cli(repo as Repo, ["check", "src"]).stdout;

    const advice = [
      ...said.matchAll(/put `"([^"]+)": \{[^}]+\} \}` beneath ([^,]+(?:, `[^,]+)*)/gu),
    ];

    const named = advice.flatMap(([, key = "", nodes = ""]) =>
      [...nodes.matchAll(/`([^`]+)`/gu)].map(([, node = ""]) => ({ key, node })),
    );

    expect(named.map(({ node }) => node)).toEqual(one.beneath);

    const excepts = [
      ...said.matchAll(/add `("[^`]+)` to the `except` of ((?:`[^`]+`(?:, )?)+)/gu),
    ].flatMap(([, globs = "", places = ""]) =>
      [...places.matchAll(/`([^`]+)`/gu)].map(([, place = ""]) => ({
        globs: JSON.parse(`[${globs}]`) as ReadonlyArray<string>,
        place,
      })),
    );

    expect(excepts.map(({ place }) => place)).toEqual(one.excepted ?? []);

    if (named.length === 0 && excepts.length === 0) return;
    const child = { imports: { unrestricted: true } };
    const keyed = named.reduce((all, { key, node }) => withKey(all, node, key, child), one.tree);
    const tree = excepts.reduce((all, { globs, place }) => withExcept(all, place, globs), keyed);
    const after = found(rewrite(scopesOf(one), tree));
    expect(after.unread).toEqual(one.left ?? []);
    expect(after.violations).toEqual(expect.arrayContaining([...before.violations]));
  });

  it.each(ADVISED)("loses no violation by a scope: $name", (one) => {
    const rewrite = start(one);
    const before = found(repo as Repo);
    expect(cli(repo as Repo, ["check", "src"]).stdout).toContain("`resolve.scopes` entry");

    const own = [rust, typescript].flatMap((profile) => {
      const files = before.unread.filter((file) => file.endsWith(profile === rust ? ".rs" : ".ts"));

      return files.length === 0
        ? []
        : [{ ...profile.scope, files: `^(${files.join("|").replaceAll(".", "[.]")})$` }];
    });

    const after = found(rewrite([...own, ...scopesOf(one)], one.tree));
    expect(after.unread).toEqual([]);
    expect(after.violations).toEqual(expect.arrayContaining([...before.violations]));
  });

  it("settles a file at the root by the `except`, done to the letter", () => {
    const manifest = (except?: ReadonlyArray<string>) => ({
      resolve: { scopes: [rust.scope], unresolved: "off" },
      tree: {
        "*.rs|*.ts": {
          members: [{ ...noCalls, ...(except === undefined ? {} : { except }) }],
        },
      },
    });

    repo = createRepo({
      profile: rust,
      files: {
        "Cargo.toml": '[package]\nname = "a"\n',
        "main.rs": "fn main() { zz(); }\n",
        "a.ts": call,
      },
      manifest: manifest(),
    });
    const said = cli(repo, ["check", "main.rs", "a.ts"]).stdout;
    const [, globs = ""] = /add `([^`]+)` to the `except`/u.exec(said) ?? [];
    expect(globs).toBe('"*.ts", "**/*.ts"');
    repo.writeManifest(manifest(JSON.parse(`[${globs}]`) as ReadonlyArray<string>));
    const { json } = check(repo, ["main.rs", "a.ts"]);
    expect(json.unread).toEqual([]);
    expect(json.violations.map((one) => one.file)).toEqual(["main.rs"]);
  });

  it("names a file whose scope comes too late, and passes once it comes first", () => {
    const own = { ...rust.scope, files: "^src/.*[.]rs$" };

    const rewrite = start({
      name: "",
      tree: { "src/": { ...ruled, children: {} } },
      files: { "src/a.ts": "export const a = 1;\n" },
      beneath: [],
    });

    const tree = { "src/": { ...ruled, children: {} } };
    const late = rewrite([typescript.scope, own], tree);
    const after = cli(late, ["check", "src"]);
    expect(after.code).toBe(1);
    expect(after.stdout).toContain(
      "src/n.rs: the resolve scope that covers it is for typescript, and another pack reads its ending. Put a scope of its language before that one",
    );
    expect(check(late, ["src"]).json).toMatchObject({ unparsed: ["src/n.rs"], unread: [] });
    succeeds(check(rewrite([own, typescript.scope], tree), ["src"]));
  });
});

describe("a file git ignores", () => {
  it("is not named where the manifest reaches no pack for it", () => {
    repo = createRepo({
      files: {
        "Cargo.toml": '[package]\nname = "a"\n',
        "src/lib.rs": "pub fn f() {}\n",
        "src/bindings/T.ts": "export type T = 1;\n",
      },
      manifest: {
        resolve: { scopes: [rust.scope], unresolved: "off" },
        tree: {
          "src/": { layout: "open", imports: { message: "m", allow: ["src/**"] }, children: {} },
        },
      },
    });
    expect(check(repo, ["src"]).json.unread).toMatchObject([{ files: ["src/bindings/T.ts"] }]);
    repo.write(".gitignore", "src/bindings/\n");
    succeeds(check(repo, ["src"]));
  });
});

describe("a baseline", () => {
  it("keeps the entries of a file that is no longer read", () => {
    const rest = { baseline: ".baseline.json" };
    repo = createRepo({ files, manifest: manifestOf(typescript.scope, scripts, rest) });
    succeeds(cli(repo, ["baseline", ...ROOTS]));
    const written = repo.read(".baseline.json");
    succeeds(check(repo, ROOTS));

    repo.writeManifest(manifestOf(web, scripts, rest));
    expect(check(repo, ROOTS)).toMatchObject({ code: 1, json: { stale: [] } });
    const refused = cli(repo, ["baseline", ...ROOTS]);
    expect(refused.code).toBe(1);
    expect(refused.stderr).toContain("scripts/t.ts");
    expect(repo.read(".baseline.json")).toBe(written);
  });
});

describe("a manifest goodbones writes", () => {
  const passes = (roots: ReadonlyArray<string>): void => {
    const { json, ...result } = check(repo as Repo, roots);
    succeeds(result);
    expect(json.unread).toEqual([]);
  };

  it("passes over a node that imports and holds another language's files, by `infer`", () => {
    repo = createRepo({
      files: {
        "packages/a/package.json": '{ "name": "a", "type": "module" }\n',
        "packages/a/src/x/i.ts": 'import { i } from "../y/i.js";\nexport const x = i;\n',
        "packages/a/src/x/n.rs": "pub fn n() {}\n",
        "packages/a/src/x/deep/n.rs": "pub fn n() {}\n",
        "packages/a/src/y/i.ts": "export const i = 1;\n",
      },
    });
    succeeds(cli(repo, ["infer", "packages", "--write"]));
    passes(["packages"]);
    // What it says of the files that are read stands, and the ceiling is the count still.
    const written = repo.read("architecture.yaml");
    expect(written).toContain("- packages/a/src/y/**");
    expect(written).toContain('"*.rs|**/*.rs":');
    const { json } = check(repo, ["packages"]);
    expect(written).toContain(`unrestricted: ${String(json.adoption.unrestricted.length)}`);
  });

  const partly = (files: Readonly<Record<string, string>>, covered: string): string => {
    repo = createRepo({
      files: {
        "packages/a/package.json": '{ "name": "a", "type": "module" }\n',
        "packages/a/src/x/i.ts": 'import { i } from "../y/i.js";\nexport const x = i;\n',
        "packages/a/src/y/i.ts": "export const i = 1;\n",
        ...files,
      },
      manifest: {
        resolve: { scopes: [{ ...typescript.scope, files: covered }], unresolved: "error" },
        tree: { "packages/": { layout: "open", children: {} } },
      },
    });
    const inferred = cli(repo, ["infer", "packages", "--exhaustive"]);
    succeeds(inferred);
    repo.write("architecture.yaml", inferred.stdout);
    passes(["packages"]);

    return inferred.stderr;
  };

  const breaksAt = (file: string): number => {
    (repo as Repo).write(file, 'import "node:fs";\nexport const x = 1;\n');

    return check(repo as Repo, ["packages"]).json.violations.length;
  };

  it("names the file, and not its ending, where a scope reads that one", () => {
    const said = partly(
      { "packages/a/src/x/other.ts": "export const o = 1;\n" },
      "^packages/a/src/(x|y)/i[.]ts$",
    );

    expect(said).not.toContain("no allowlist, since");
    expect((repo as Repo).read("architecture.yaml")).toContain("other.ts:");
    expect(breaksAt("packages/a/src/x/i.ts")).toBe(1);
  });

  it("leaves out an allowlist it cannot hold, and says so", () => {
    const said = partly(
      { "packages/a/src/x/[id].ts": "export const o = 1;\n" },
      "^packages/a/src/(x|y)/i[.]ts$",
    );

    expect(said).toContain("1 node states no allowlist");
    expect(said).toContain("  packages/a/src/x/");
  });

  it("passes over a `src/` that holds another language's file, by `init`", () => {
    repo = createRepo({
      files: { "src/a.ts": "export const a = 1;\n", "src/deep/n.rs": "pub fn n() {}\n" },
    });
    succeeds(cli(repo, ["init"]));
    passes(["src"]);
    repo.write("src/deep/b.ts", 'import "left-pad";\n');
    expect(check(repo, ["src"]).code).toBe(1);
  });
});
