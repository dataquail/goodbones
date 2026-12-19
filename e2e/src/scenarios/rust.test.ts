import { afterAll, describe, expect, it } from "vitest";

import { CARRIES_RUST, check, cli, fingerprintsOf } from "../cli.js";
import { rust } from "../profile.js";
import { createRepo } from "../repo.js";

// A Cargo workspace, spelled as Rust spells one: what the language-neutral
// scenarios cannot say about the pack. Two member crates, one naming the other
// in each of the ways a path can be written, under one manifest that uses every
// per-file family and the graph.

const DOMAIN = "crates/todos-domain";
const APP = "crates/app";
const HANDLER = `${APP}/src/queries/handler.rs`;

const manifestOf = (name: string, dependencies: ReadonlyArray<string>): string =>
  [
    "[package]",
    `name = "${name}"`,
    'version = "0.0.0"',
    'edition = "2024"',
    "",
    "[dependencies]",
    ...dependencies,
    "",
  ].join("\n");

const manifest = {
  resolve: { scopes: [rust.scope], unresolved: "error" },
  graph: {
    cycles: [{ name: "no-cycles", message: "These import each other.", within: "crates/**" }],
  },
  exports: [
    {
      name: "no-glob",
      message: "Name what you take.",
      module: `${DOMAIN}/**`,
      kinds: ["namespace"],
      // `mod x;` takes the module whole, as its parent must.
      except: [`${DOMAIN}/**`],
    },
  ],
  tree: {
    "crates/app/src/": {
      message: "An app is lib.rs and queries/.",
      children: {
        "lib.rs": {},
        "queries/": {
          message: "queries/ is mod.rs and its handlers.",
          imports: {
            message: "A query reads ids.",
            external: ["serde"],
            allow: ["crates/app/src/queries/**", `${DOMAIN}/src/todo/id.rs`],
          },
          members: [
            {
              message: "`{name}` panics.",
              subject: "calls",
              match: ["unwrap", "panic!"],
              probe: { source: "fn f(x: Option<u8>) { x.unwrap(); }", name: "unwrap" },
            },
          ],
          surface: [{ message: "One handler.", declares: ["function"], count: { max: 1 } }],
          children: { "mod.rs": {}, "handler.rs": {}, "view.rs": {} },
        },
      },
    },
  },
};

describe.skipIf(!CARRIES_RUST)("a Cargo workspace", () => {
  const repo = createRepo({
    files: {
      "Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n',
      [`${DOMAIN}/Cargo.toml`]: manifestOf("todos-domain", []),
      [`${DOMAIN}/src/lib.rs`]: "pub mod todo;\n",
      [`${DOMAIN}/src/todo/mod.rs`]: "pub mod id;\npub mod root;\n",
      [`${DOMAIN}/src/todo/id.rs`]: "pub struct TodoId;\n",
      [`${DOMAIN}/src/todo/root.rs`]: "pub struct Root;\npub fn create() {}\n",
      [`${APP}/Cargo.toml`]: manifestOf("app", [
        'todos-domain = { path = "../todos-domain" }',
        'serde = "1"',
      ]),
      [`${APP}/src/lib.rs`]: "pub mod queries;\n",
      [`${APP}/src/queries/mod.rs`]: "pub mod handler;\npub mod view;\n",
      [`${APP}/src/queries/view.rs`]: "pub struct View;\n",
      [HANDLER]:
        "use super::view::View;\nuse serde::Serialize;\nuse todos_domain::todo::id::TodoId;\n\npub fn handle(_: TodoId) -> View { View }\n",
    },
    manifest,
  });

  afterAll(repo.dispose);

  const importsOf = (source: string): ReadonlyArray<string> => {
    repo.write(HANDLER, source);

    const { json, stderr } = check(repo, ["crates"]);
    expect(json.unresolved, stderr).toEqual([]);

    return fingerprintsOf(json).filter((one) => one.startsWith("import|"));
  };

  const refused = (target: string): string =>
    `import|crates-app-src/queries/imports|${HANDLER}|${DOMAIN}/src/${target}`;

  it("passes when a query names its own view, an id and an allowed crate", () => {
    const { code, json, stderr } = check(repo, ["crates"]);

    expect(json.violations, stderr).toEqual([]);
    expect(json.unresolved).toEqual([]);
    expect(json.files).toBe(8);
    expect(code).toBe(0);
  });

  it("refuses one target however the path to it is written", () => {
    const root = [refused("todo/root.rs")];

    expect(importsOf("use todos_domain::todo::root;\n")).toEqual(root);
    expect(importsOf("fn f() { todos_domain::todo::root::create(); }\n")).toEqual(root);
    // The alias names the crate itself too.
    expect(importsOf("use todos_domain as d;\nfn f() { d::todo::root::create(); }\n")).toEqual([
      refused("lib.rs"),
      ...root,
    ]);
    expect(importsOf("fn f() { let _ = vec![todos_domain::todo::root::Root]; }\n")).toEqual(root);
    expect(importsOf("mod inner { use todos_domain::todo::root::Root; }\n")).toEqual(root);
    expect(importsOf("use todos_domain::todo::*;\n")).toEqual([refused("todo/mod.rs")]);
  });

  it("follows super:: through an inline module to the file it names", () => {
    expect(importsOf("mod inner { use super::super::view::View; }\n")).toEqual([]);
    expect(importsOf("use super::super::queries;\n")).toEqual([]);
  });

  it("reports every family over one file", () => {
    repo.write(
      HANDLER,
      [
        "use todos_domain::todo::*;",
        "use crate::queries::view::View;",
        "pub fn one(x: Option<u8>) { x.unwrap(); }",
        'pub fn two() { panic!("no"); }',
        "",
      ].join("\n"),
    );
    repo.write(`${APP}/src/queries/view.rs`, "use super::handler::one;\npub struct View;\n");
    repo.write(`${APP}/src/queries/helpers.rs`, "");

    const { code, json } = check(repo, ["crates"]);

    expect(code).toBe(1);
    expect([...new Set(json.violations.map((one) => one.kind))].sort()).toEqual([
      "export",
      "graph",
      "import",
      "member",
      "structure",
      "surface",
    ]);
    expect(
      json.violations.filter((one) => one.kind === "member").map((one) => one.subject),
    ).toEqual(["unwrap", "panic!"]);
  });

  it("prints what the parser read, and what it could not", () => {
    repo.write(
      HANDLER,
      "use todos_domain::todo::id::TodoId;\n\n#[cfg(test)]\nmod tests {\n    use todos_domain::todo::root::Root;\n}\n",
    );

    const { code, stderr, stdout } = cli(repo, ["facts", HANDLER, "--json"]);
    expect(code, stderr).toBe(0);

    const facts = JSON.parse(stdout) as {
      readonly limits: ReadonlyArray<{ readonly line: number; readonly column: number }>;
    };

    expect(facts.limits.map(({ column, line }) => [line, column])).toEqual([[3, 1]]);
    expect(stdout).toContain("todos_domain::todo::id");
    expect(stdout).not.toContain("todos_domain::todo::root");
  });

  it("fails on a module it cannot place, rather than guessing", () => {
    repo.write(HANDLER, '#[path = "elsewhere.rs"]\nmod moved;\n');

    const { code, json } = check(repo, ["crates"]);

    expect(code).toBe(1);
    expect(json.unresolved.map((one) => [one.file, one.specifier])).toEqual([
      [HANDLER, "crate::queries::handler::moved"],
    ]);
  });
});
