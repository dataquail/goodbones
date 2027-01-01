import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { rust } from "../profile.js";
import { createRepo } from "../repo.js";

// A path in the arguments of a macro that are no expressions is an import, and so is a `$crate` path (#372).

const LIB = "src/lib.rs";
const IN_A_BODY = "m! { x => other::a }\n";

describe("a path in the body of a macro", () => {
  const repo = createRepo({
    profile: rust,
    files: {
      "Cargo.toml":
        '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n[dependencies]\nother = "1"\n',
      [LIB]: "",
    },
    manifest: {
      resolve: { scopes: [rust.scope] },
      tree: {
        "src/": { layout: "open", imports: { message: "The standard library.", allow: ["std"] } },
      },
    },
  });

  afterAll(repo.dispose);

  const cases: ReadonlyArray<readonly [string, string, number]> = [
    ["of a crate", IN_A_BODY, 1],
    ["in a use", "m! { use other::{a, b}; }\n", 1],
    ["in a repeat expression", "fn f() { vec![other::a(); 3]; }\n", 1],
    ["in expressions, as before", "fn f() { vec![other::a()]; }\n", 1],
    ["of $crate", "macro_rules! m { () => { $crate::x::a } }\npub mod x {}\n", 0],
    ["of what is allowed", "m! { x => std::fmt }\n", 0],
    ["of a name that is no crate", "m! { x => a::other }\n", 0],
    ["in a macro_rules!", "macro_rules! m { () => { other::a } }\n", 0],
    ["in a quote!", "fn f() { quote! { use other::a; } }\n", 0],
    ["in a quote! that parses as expressions", "fn f() { quote!(other::a()); }\n", 0],
    ["beside a quote!", "fn f() { vec![quote!(1), other::a()]; }\n", 1],
    ["under cfg(test)", "m! { #[cfg(test)] use other::a; }\n", 0],
    [
      "in a field after one under cfg(test) that compares",
      "m! { @ S { #[cfg(test)] a: x < y, b, c: other::a() > z } }\n",
      1,
    ],
    [
      "in a bound under cfg(test)",
      "m! { #[cfg(test)] get: get<K, V, Q: other::B>(&self) -> V, len: len(&self) -> usize }\n",
      0,
    ],
    [
      "in a type under cfg(test) with a -> after it",
      "m! { @ #[cfg(test)] A<B, other::T> -> f, u8 -> g }\n",
      0,
    ],
  ];

  it.each(cases)("is judged: %s", (_, source, count) => {
    repo.write(LIB, source);
    const { code, stdout } = cli(repo, ["check", "src", "--json"]);
    repo.write(LIB, "");
    const names = (JSON.parse(stdout) as CheckJson).violations.map((one) => one.ruleName);
    expect(names).toEqual(Array.from({ length: count }, () => "src/imports"));
    expect(code).toBe(count);
  });

  it("is held by expectations", () => {
    const plants = cases.map(([name, text, count]) => ({
      name,
      plant: [{ write: LIB, text }],
      [count === 0 ? "allowed" : "refused"]: ["src/imports"],
    }));

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    expect(code, stdout + stderr).toBe(0);
  });

  it("is in facts, and its rule in explain", () => {
    repo.write(LIB, IN_A_BODY);
    expect(JSON.parse(cli(repo, ["facts", LIB, "--json"]).stdout)).toMatchObject({
      edges: [{ specifier: "other" }],
      limits: [{ reason: expect.stringContaining("Of its calls a bare") as string }],
    });
    expect(cli(repo, ["explain", LIB, "src"]).stdout).toContain("src/imports");
    repo.write(LIB, "");
  });
});

// A path through a name that a `use` of the file binds is an import in a macro too (#414).
describe("a path in the body of a macro, through a use", () => {
  const repo = createRepo({
    profile: rust,
    files: { "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\n', [LIB]: "" },
    manifest: {
      resolve: { scopes: [rust.scope] },
      tree: {
        "src/": {
          layout: "open",
          imports: {
            message: "No.",
            unrestricted: true,
            deny: [
              {
                id: "no-std",
                message: "No.",
                builtin: ["std"],
                symbols: ["time::SystemTime", "fs::read"],
              },
            ],
          },
        },
      },
    },
  });

  afterAll(repo.dispose);

  it("is judged by what the use names", () => {
    const plants = (
      [
        [
          "use std::time;\nfn f() { select! { _ = g(time::SystemTime::now()) => {} } }\n",
          "refused",
        ],
        ["use std::time;\nfn f() { select! { _ = g(time::Instant::now()) => {} } }\n", "allowed"],
        ["use std::{fs as fs_alias};\nfn f() { m! { @ fs_alias::read(x) } }\n", "refused"],
        ["use std::{fs as fs_alias};\nfn f() { m! { @ fs_alias::write(x) } }\n", "allowed"],
        ["fn f() { m! { @ { use std::time; time::SystemTime::now() } } }\n", "refused"],
        ["use std::time;\nfn f() { enum time {} m! { @ time::SystemTime } }\n", "allowed"],
        ["use std::time;\nfn f<time>() { m! { @ time::SystemTime } }\n", "allowed"],
        [
          "use std::env;\n#[cfg(test)]\nuse std::time;\nfn f() { m! { @ time::SystemTime } }\n",
          "allowed",
        ],
        ["use std::time;\nmacro_rules! m { () => { time::SystemTime::now() } }\n", "allowed"],
      ] as const
    ).map(([text, verdict]) => ({
      name: text,
      plant: [{ write: LIB, text }],
      [verdict]: ["no-std"],
    }));

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    expect(code, stdout + stderr).toBe(0);
  });
});

// What is quoted is code for where it is expanded, whether or not it parses as expressions (#415).
describe("a call in a quote!", () => {
  const repo = createRepo({
    profile: rust,
    files: { "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\n', [LIB]: "" },
    manifest: {
      resolve: { scopes: [rust.scope] },
      tree: {
        "src/": {
          layout: "open",
          members: [
            { id: "no-unwrap", message: "No.", subject: "calls", match: "unwrap" },
            { id: "no-unsafe", message: "No.", subject: "keywords", match: "unsafe" },
          ],
        },
      },
    },
  });

  afterAll(repo.dispose);

  it("is not judged, and its unsafe is", () => {
    const plants = (
      [
        ["fn f() { quote!(x.unwrap()); }\n", "allowed", "no-unwrap"],
        ["fn f() { stringify!(x.unwrap()); }\n", "allowed", "no-unwrap"],
        ["fn f() { quote!(1); x.unwrap(); }\n", "refused", "no-unwrap"],
        ["fn f() { quote!(unsafe { x.unwrap() }); }\n", "refused", "no-unsafe"],
        ["fn f() { quote!(unsafe { x.unwrap() };); }\n", "refused", "no-unsafe"],
      ] as const
    ).map(([text, verdict, rule]) => ({
      name: text,
      plant: [{ write: LIB, text }],
      [verdict]: [rule],
    }));

    repo.write("architecture.test.yaml", toYaml({ plants }));

    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    expect(code, stdout + stderr).toBe(0);
  });
});

// A call in the arguments of a macro that are no expressions is one too (#407).
describe("a call in the body of a macro", () => {
  const repo = createRepo({
    profile: rust,
    files: {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\n[dependencies]\ntokio = "1"\n',
      [LIB]: "",
    },
    manifest: {
      resolve: { scopes: [rust.scope] },
      tree: {
        "src/": {
          layout: "open",
          members: [
            {
              id: "no-unwrap",
              message: "No.",
              subject: "calls",
              match: ["unwrap", "panic!", "Text"],
            },
          ],
        },
      },
    },
  });

  afterAll(repo.dispose);

  const select = (arm: string) => `async fn f() { tokio::select! { ${arm} } }\n`;

  it("is judged, and a pattern is not", () => {
    const plants = (
      [
        [select("v = rx.recv() => { v.unwrap(); }"), "refused"],
        [select("v = rx.recv() => { v.unwrap_or_default(); }"), "allowed"],
        [select("v = rx.recv() => { Option::unwrap(v); }"), "refused"],
        [select("_ = rx.recv() => panic!(),"), "refused"],
        [select("Some(Message::Text(t)) = ws.next() => {}"), "allowed"],
        [select("t = ws.next() => { send(Message::Text(t)) }"), "refused"],
        [select("#[cfg(test)] v = rx.recv() => { v.unwrap(); }"), "allowed"],
        ["fn f() { m! { @ quote!(v.unwrap()) } }\n", "allowed"],
        ["macro_rules! m { ($v:expr) => { $v.unwrap() } }\n", "allowed"],
      ] as const
    ).map(([text, verdict]) => ({
      name: text,
      plant: [{ write: LIB, text }],
      [verdict]: ["no-unwrap"],
    }));

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    expect(code, stdout + stderr).toBe(0);
  });
});

// A `mod x;` in the arguments of a macro is an import of its file, as in ordinary code (#418).
describe("a mod in the arguments of a macro", () => {
  const X = "src/x.rs";

  const repo = createRepo({
    profile: rust,
    files: {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
      [LIB]: "",
      "src/user.rs": "",
    },
    manifest: {
      resolve: { scopes: [rust.scope] },
      graph: {
        orphans: [
          {
            name: "declared",
            message: "No.",
            within: "src/**",
            withinNot: ["src/user.rs"],
            buildTargets: true,
          },
        ],
      },
      tree: {
        "src/": {
          layout: "open",
          children: {
            "user.rs": {
              imports: {
                message: "No.",
                unrestricted: true,
                deny: [{ id: "no-x", message: "No.", match: X }],
              },
            },
          },
        },
      },
    },
  });

  afterAll(repo.dispose);

  const IN_A_MACRO = "mod user;\ncfg_if! { if #[cfg(unix)] { mod x; } }\n";

  it("declares its file, and a path through it is one of that file", () => {
    const plants = (
      [
        ["declared", "mod user;\nmod x;\n", "", "allowed", "declared"],
        ["declared in a macro", IN_A_MACRO, "", "allowed", "declared"],
        ["declared by nothing", "mod user;\n", "", "refused", "declared"],
        ["declared in a quote!", "mod user;\nquote! { mod x; }\n", "", "refused", "declared"],
        ["a path through it", IN_A_MACRO, "use crate::x::S;\n", "refused", "no-x"],
        ["a path beside it", IN_A_MACRO, "use crate::y::S;\n", "allowed", "no-x"],
      ] as const
    ).map(([name, lib, user, verdict, rule]) => ({
      name,
      plant: [
        { write: LIB, text: lib },
        { write: X, text: "pub struct S;\n" },
        ...(user === "" ? [] : [{ write: "src/user.rs", text: user }]),
      ],
      [verdict]: [rule],
    }));

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    expect(code, stdout + stderr).toBe(0);
  });

  it("is in facts", () => {
    repo.write(LIB, IN_A_MACRO);
    repo.write(X, "");

    const facts = JSON.parse(cli(repo, ["facts", LIB, "--json"]).stdout) as {
      edges: Array<{ specifier: string }>;
    };

    expect(facts.edges.map((one) => one.specifier)).toEqual(["crate::user", "crate::x"]);
  });
});
