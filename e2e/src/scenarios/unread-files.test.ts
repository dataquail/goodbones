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
          node: "scripts",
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

// The message is taken at its word, over a tree whose violations are at every depth.
describe("what the message says to do", () => {
  const fs = 'import "node:fs";\n';
  const imports = { message: "Only src.", allow: ["src/**"], external: [] };
  const deep = { layout: "open", children: {} };

  const at = (node: unknown): Readonly<Record<string, unknown>> => ({
    resolve: { scopes: [typescript.scope], unresolved: "error" },
    tree: { "src/": node },
  });

  const violating = (json: ReturnType<typeof check>["json"]): ReadonlyArray<string> =>
    json.violations.map((one) => one.file).sort();

  const keyAfter = (stdout: string, lead: string): string => {
    const key = stdout.split(lead)[1]?.split('"')[1];

    if (key === undefined) throw new Error(`no key after "${lead}" in:\n${stdout}`);

    return key;
  };

  const all = ["src/a.ts", "src/deep/b.ts", "src/pure/c.ts"];

  const start = (): string => {
    repo = createRepo({
      files: {
        ...Object.fromEntries(all.map((file) => [file, fs])),
        "src/n.rs": "pub fn n() {}\n",
        "src/deep/n.rs": "pub fn n() {}\n",
      },
      manifest: at({ layout: "open", imports, children: { "pure/": deep } }),
    });
    const { json } = check(repo, ["src"]);
    expect(violating(json)).toEqual(all);
    expect(json.unread).toHaveLength(2);

    return cli(repo, ["check", "src"]).stdout;
  };

  it("takes the files out of the allowlist, and nothing else", () => {
    const key = keyAfter(start(), "`imports: { unrestricted: true }`: ");
    expect(key).toBe("*.rs|**/*.rs");
    const children = { "pure/": deep, [key]: { imports: { unrestricted: true } } };
    repo?.writeManifest(at({ layout: "open", imports, children }));
    const { json } = check(repo as Repo, ["src"]);
    expect(json.unread).toEqual([]);
    expect(violating(json)).toEqual(all);
  });

  it("states the rule at the files it is meant for, and at the keys beside them", () => {
    const said = start();
    const key = keyAfter(said, "it is meant for, ");
    expect(key).toBe("*.ts|**/*.ts");
    expect(said).toContain("at each key beside that one too");
    const children = { "pure/": { ...deep, imports }, [key]: { imports } };
    repo?.writeManifest(at({ layout: "open", children }));
    const { json } = check(repo as Repo, ["src"]);
    expect(json.unread).toEqual([]);
    expect(violating(json)).toEqual(all);
  });

  it("puts a scope before the one that covers them", () => {
    repo = createRepo({
      files: { "Cargo.toml": '[package]\nname = "a"\n', "src/n.rs": "pub fn n() {}\n" },
      manifest: at({ layout: "open", imports, children: {} }),
    });
    const own = { ...rust.scope, files: "^src/.*[.]rs$" };
    const lead = "before the scope that covers them now";
    expect(cli(repo, ["check", "src"]).stdout).toContain(lead);

    const scoped = (scopes: ReadonlyArray<unknown>): Readonly<Record<string, unknown>> => ({
      ...at({ layout: "open", imports, children: {} }),
      resolve: { scopes, unresolved: "error" },
    });

    repo.writeManifest(scoped([typescript.scope, own]));
    const after = cli(repo, ["check", "src"]);
    expect(after.code).toBe(1);
    expect(after.stdout).toContain(
      "src/n.rs: the resolve scope that covers it is for typescript, and another pack reads its ending. Put a scope of its language before that one",
    );
    expect(check(repo, ["src"]).json).toMatchObject({ unparsed: ["src/n.rs"], unread: [] });

    repo.writeManifest(scoped([own, typescript.scope]));
    succeeds(check(repo, ["src"]));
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
