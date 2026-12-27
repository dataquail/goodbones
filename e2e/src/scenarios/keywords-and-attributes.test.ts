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

describe("an entry that could never report", () => {
  const refusal = (entry: Readonly<Record<string, unknown>>, scope?: unknown): string => {
    const repo = repoOf(manifestOf([{ message: "m", ...entry }], scope));
    const { code, stderr } = cli(repo, ["check", "src"]);
    repo.dispose();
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

  it("is refused of a language without the subject", () => {
    expect(refusal({ subject: "attributes", match: "a" }, typescript.scope)).toContain(
      "attributes",
    );
  });
});
