import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A rule over the keywords and the attributes of a file, and `files` and
// `except` in one entry. Only Rust's pack has the two subjects.

const LIB = "src/lib.rs";
const HANDLER = "src/a/handler.rs";

const manifestOf = (members: ReadonlyArray<unknown>, scope: unknown = rust.scope) => ({
  resolve: { scopes: [scope], unresolved: "off" },
  tree: { "src/": { layout: "open", members } },
});

const RULES = [
  { id: "no-unsafe", message: "No.", subject: "keywords", match: "unsafe", tests: true },
  {
    id: "sync",
    message: "No.",
    subject: "keywords",
    kinds: ["function"],
    match: "async",
    except: "src/ports/**",
  },
  {
    id: "span-alone",
    message: "Not {name}.",
    subject: "attributes",
    files: "{concept}/handler.rs",
    allow: ["tracing::instrument", "doc", "cfg"],
  },
];

const repoOf = (manifest: Readonly<Record<string, unknown>>): Repo =>
  createRepo({
    profile: rust,
    files: {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
      [LIB]: "",
    },
    manifest,
  });

describe("keywords and attributes under a rust scope", () => {
  const repo = repoOf(manifestOf(RULES));

  afterAll(repo.dispose);

  const cases: ReadonlyArray<readonly [string, string, string, ReadonlyArray<string>]> = [
    ["an unsafe block", LIB, "fn f() { unsafe {} }\n", ["no-unsafe unsafe"]],
    ["one in a macro", LIB, "macro_rules! m { () => { unsafe {} } }\n", ["no-unsafe unsafe"]],
    ["one of no kind", LIB, "unsafe mod m {}\n", ["no-unsafe unsafe"]],
    ["one in a test", LIB, "#[cfg(test)]\nunsafe fn f() {}\n", ["no-unsafe unsafe"]],
    ["a string that says it", LIB, '/// unsafe\nconst S: &str = "unsafe";\n', []],
    ["an async function", LIB, "async fn f() {}\n", ["sync async"]],
    ["one that a cfg_attr applies in a test", LIB, "#[cfg_attr(test, a)]\nfn f() {}\n", []],
    ["an async block", LIB, "fn f() { async {}; }\n", []],
    ["an async test", LIB, "#[cfg(test)]\nasync fn f() {}\n", []],
    ["a port", "src/ports/p.rs", "trait P { async fn f(); }\n", []],
    ["a derive", HANDLER, "#[derive(Debug)]\nstruct S;\n", ["span-alone derive"]],
    [
      "one that another applies",
      HANDLER,
      "/// Doc.\n#[cfg_attr(unix, a::b)]\nstruct S;\n",
      ["span-alone a::b", "span-alone cfg_attr"],
    ],
    ["the span", HANDLER, "#[tracing::instrument]\nfn f() {}\n", []],
    ["a derive elsewhere", LIB, "#[derive(Debug)]\nstruct S;\n", []],
  ];

  it.each(cases)("judges %s", (_, file, source, expected) => {
    repo.write(file, source);
    const json = JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson;
    repo.write(file, "");
    expect(json.violations.map((one) => `${one.ruleName} ${one.subject ?? ""}`).sort()).toEqual(
      expected,
    );
  });

  it("gives an excepted file its say in test", () => {
    const plants = [
      {
        name: "a port",
        plant: [{ write: "src/ports/p.rs", text: "trait P { async fn f(); }\n" }],
        allowed: ["sync"],
      },
    ];

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    expect(code, stdout + stderr).toBe(0);
  });

  it("lists them in facts, and the rules of each file in explain", () => {
    repo.write(LIB, "#![allow(x)]\nunsafe mod m {}\n");
    expect(JSON.parse(cli(repo, ["facts", LIB, "--json"]).stdout)).toMatchObject({
      memberSites: [],
      sites: [
        { kind: "inner", name: "allow", subject: "attributes" },
        { name: "unsafe", subject: "keywords" },
        { kind: "inline", name: "m", subject: "modules" },
      ],
    });
    const said = cli(repo, ["facts", LIB]).stdout;
    expect(said).toContain("unsafe  (no kind)");
    expect(said).not.toContain("in test code");

    const explained = cli(repo, ["explain", "src/ports/p.rs", "src"]).stdout;
    expect(explained).toContain("no-unsafe");
    expect(explained).not.toContain("sync");
    expect(explained).not.toContain("span-alone");
    expect(cli(repo, ["explain", HANDLER, "src"]).stdout).toContain("span-alone");
  });
});

describe("an attribute by its path", () => {
  it("is judged with its kind too", () => {
    const entry = { message: "m", subject: "attributes", kinds: ["outer"], match: "tool::*" };
    const repo = repoOf(manifestOf([entry]));
    repo.write(LIB, "#[tool::a]\nfn f() {}\n");
    const { code, stdout } = cli(repo, ["check", "src", "--json"]);
    repo.dispose();
    expect(stdout).toContain("tool::a");
    expect(code).toBe(1);
  });
});

describe("an entry that could never report", () => {
  const answer = (entry: Readonly<Record<string, unknown>>, scope?: unknown) => {
    const repo = repoOf(manifestOf([{ message: "m", ...entry }], scope));
    const { code, stderr } = cli(repo, ["check", "src"]);
    repo.dispose();

    return { code, stderr };
  };

  const refusal = (entry: Readonly<Record<string, unknown>>, scope?: unknown): string => {
    const { code, stderr } = answer(entry, scope);
    expect(code).not.toBe(0);

    return stderr;
  };

  it.each([
    [{ subject: "keywords", match: "unsafee" }, "is about no keyword there is"],
    [{ subject: "keywords", kinds: ["impl"], match: "async" }, "is about no keyword there is"],
    [{ subject: "keywords", allow: ["unsafe", "async"] }, "is about no keyword there is"],
    [{ subject: "keywords", kinds: ["method"], match: "unsafe" }, "method"],
    [{ subject: "attributes", in: "Zz" }, "states `in`"],
    [{ subject: "calls", files: "*.rs", except: "src/**" }, "could not be shown to report"],
  ])("is refused: %j", (entry, why) => {
    expect(refusal(entry)).toContain(why);
  });

  it.each([
    ["match", "allow(dead_code)", "allow"],
    ["match", "::tracing::instrument", "tracing::instrument"],
    ["match", "#[allow]", "allow"],
    ["matchNot", "#![cfg_attr(test, allow(x))]", "cfg_attr"],
    ["allow", 'doc = "x"', "doc"],
    ["match", "#[allow(dead_code)]", "allow"],
    ["match", "#[unsafe(no_mangle)]", "no_mangle"],
    ["match", "r#type", "type"],
    ["match", "tool::r#type", "tool::type"],
    ["match", "#[r#type]", "type"],
    ["match", "{m}::r#x", "{m}::x"],
    ["match", "tool :: attr", "tool::attr"],
    ["match", "#[tool :: r#type(a::b)]", "tool::type"],
    ["match", "::tool::*", "tool::*"],
  ])("is refused with the form to write, which loads: %s %s", (field, glob, form) => {
    const entry = (written: string) => ({
      files: "{m}.rs",
      subject: "attributes",
      [field]: written,
    });

    const said = refusal(entry(glob));
    expect(said).toContain("which no attribute is");
    expect(said).toContain(`Write \`${form}\`.`);
    expect(answer(entry(form))).toEqual({ code: 0, stderr: "" });
  });

  it("names the class that leaves out, and claims nothing of one that it cannot try", () => {
    const of = (match: string) => answer({ subject: "attributes", match });
    const said = of("[!t]*").stderr;
    expect(said).toContain("write `[^t]*`");
    expect(said).not.toContain("which no attribute is");
    expect(of("[é]*").stderr).toContain("Prove it with a `probe`");
    expect(of("[^t]*").code).toBe(0);
    expect(of("[ -~]*").code).toBe(0);
  });

  it("is refused of a language without the subject", () => {
    expect(refusal({ subject: "attributes", match: "a" }, typescript.scope)).toContain(
      "attributes",
    );
  });
});

describe("an entry whose `files` select nothing", () => {
  it("is counted as vacant, by its place, against the ceiling", () => {
    const none = { message: "m", files: "zz/**" };

    const repo = repoOf({
      ...manifestOf([]),
      tree: {
        "src/": {
          layout: "open",
          members: [
            { ...none, subject: "calls" },
            { ...none, files: "*.rs", except: "src/lib.rs", subject: "attributes" },
            { message: "m", subject: "calls", match: "zz", files: "*.rs" },
          ],
          surface: [none, { message: "m", match: "zz" }],
        },
      },
      limits: { conformance: { vacant: 0 } },
    });

    const said = cli(repo, ["conformance", "src"]).stdout;

    const { vacant } = JSON.parse(cli(repo, ["conformance", "--json", "src"]).stdout) as {
      readonly vacant: unknown;
    };

    const { code } = cli(repo, ["check", "src"]);
    repo.dispose();

    expect(said).toContain("vacant: 2 members entries and 1 surface entry select no file");
    expect(vacant).toEqual([
      { allowances: 0, members: "src/members-0", node: "src" },
      { allowances: 0, members: "src/members-1", node: "src" },
      { allowances: 0, node: "src", surface: "src/surface-0" },
    ]);
    expect(code).toBe(1);
  });
});

describe("the end state of a campaign", () => {
  const over = (scope: unknown, file: string, text: string, entry: Record<string, unknown>) => {
    const repo = createRepo({
      files: {
        "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
        "src/lib.rs": "mod one;\n",
        [file]: text,
      },
      manifest: {
        resolve: { scopes: [scope], unresolved: "off" },
        ledger: ".ledgers",
        tree: { "src/": { layout: "open" } },
        campaigns: {
          move: {
            title: "Move",
            why: "w",
            how: "h",
            owner: "@me",
            scope: "src/**",
            perimeter: { glob: "src/*/" },
            objectives: {},
            phases: [
              {
                id: "end",
                intent: "Moved.",
                endState: { "~/": { layout: "open", members: [{ message: "m", ...entry }] } },
              },
            ],
          },
        },
      },
    });

    const { code, stderr, stdout } = cli(repo, ["check", "src", "--json"]);
    repo.dispose();

    return { code, stderr, stdout };
  };

  it.each([
    ["a keyword over TypeScript", typescript.scope, { subject: "keywords", match: "async" }],
    ["an attribute over TypeScript", typescript.scope, { subject: "attributes" }],
    ["no keyword of Rust's", rust.scope, { subject: "keywords", match: "await" }],
    [
      "a kind the keyword never has",
      rust.scope,
      { subject: "keywords", kinds: ["macro"], match: "async" },
    ],
    ["a predicate over TypeScript", typescript.scope, { subject: "cfg", match: "unix" }],
    ["a module over TypeScript", typescript.scope, { subject: "modules", kinds: ["file"] }],
    [
      "a predicate that no macro is searched for",
      rust.scope,
      { subject: "cfg", kinds: ["macro"], match: "unix" },
    ],
  ])("is refused for %s, as the tree is", (_, scope, entry) => {
    const file = scope === rust.scope ? "src/one/mod.rs" : "src/one/a.ts";
    const { code, stderr } = over(scope, file, "", entry);
    expect(stderr).toContain("cannot produce");
    expect(code).not.toBe(0);
  });

  it("is refused for a pattern that no predicate meets, with the form to write", () => {
    const entry = { subject: "cfg", match: "target-os" };
    const { code, stderr } = over(rust.scope, "src/one/mod.rs", "", entry);
    expect(stderr).toContain("Write `target_os`.");
    expect(code).not.toBe(0);
  });

  it("judges a predicate", () => {
    const entry = { subject: "cfg", match: "unix" };
    const { stdout } = over(rust.scope, "src/one/mod.rs", "#[cfg(unix)]\nfn f() {}\n", entry);
    expect(stdout).toContain('"unix"');
  });

  it("judges a keyword", () => {
    const entry = { subject: "keywords", match: "async" };
    const { stdout } = over(rust.scope, "src/one/mod.rs", "async fn f() {}\n", entry);
    expect(stdout).toContain('"async"');
  });
});
