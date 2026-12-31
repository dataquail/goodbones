import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A function that is passed and not called: `kinds: [value]` over calls (#405).

const LIB = "src/lib.rs";
const PASSED = "pub fn a(x: Option<Option<u8>>) -> Option<u8> { x.map(Option::unwrap) }\n";

const manifestOf = (members: ReadonlyArray<unknown>, scope: unknown = rust.scope) => ({
  resolve: { scopes: [scope], unresolved: "off" },
  tree: { "src/": { layout: "open", members } },
});

const repoOf = (manifest: Readonly<Record<string, unknown>>): Repo =>
  createRepo({
    profile: rust,
    files: {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
      [LIB]: "",
    },
    manifest,
  });

const entry = { message: "No.", subject: "calls", match: ["unwrap"] };

describe("a function passed by its path", () => {
  const repo = repoOf(
    manifestOf([
      { ...entry, id: "with-value", kinds: ["method", "path", "macro", "value"] },
      { ...entry, id: "without", kinds: ["method", "path", "macro"] },
      { ...entry, id: "no-kinds" },
    ]),
  );

  afterAll(repo.dispose);

  const all = ["no-kinds", "with-value", "without"];

  const cases: ReadonlyArray<readonly [string, string, ReadonlyArray<string>]> = [
    ["a method passed", PASSED, ["with-value"]],
    ["a method called", "fn f(x: Option<u8>) { x.unwrap(); }\n", all],
    ["one called by its path", "fn f(x: Option<u8>) { Option::unwrap(x); }\n", all],
    ["another passed", "fn f(x: Option<Option<u8>>) { x.map(Option::is_some); }\n", []],
    ["a bare name", "fn f(unwrap: fn(u8), x: Option<u8>) { x.map(unwrap); }\n", []],
    ["one in a test", `#[cfg(test)]\n${PASSED}`, []],
  ];

  it.each(cases)("is judged: %s", (_, source, expected) => {
    repo.write(LIB, source);
    const json = JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson;
    repo.write(LIB, "");
    expect(json.violations.map((one) => one.ruleName).sort()).toEqual(expected);
  });

  it("is held by expectations", () => {
    const plants = [
      {
        name: "passed",
        plant: [{ write: LIB, text: PASSED }],
        refused: ["with-value"],
        allowed: ["without", "no-kinds"],
      },
      {
        name: "another passed",
        plant: [{ write: LIB, text: PASSED.replace("::unwrap", "::unwrap_or_default") }],
        allowed: ["with-value"],
      },
    ];

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    expect(code, stdout + stderr).toBe(0);
  });

  it("is in facts beside what is called, and its rules in explain", () => {
    repo.write(LIB, PASSED);
    expect(JSON.parse(cli(repo, ["facts", LIB, "--json"]).stdout)).toMatchObject({
      memberSites: [{ kind: "method", name: "map", subject: "calls" }],
      sites: [{ kind: "value", name: "unwrap", subject: "calls" }],
    });
    expect(cli(repo, ["explain", LIB, "src"]).stdout).toContain("with-value");
    repo.write(LIB, "");
  });
});

describe("an entry that could report none", () => {
  it.each([
    [{ kinds: ["value"], match: "a-b" }, rust.scope, "no call has such a name"],
    [{ kinds: ["value"], in: "Option" }, rust.scope, "states `in`"],
    [{ kinds: ["value"] }, typescript.scope, 'kinds "value", typescript'],
  ])("is refused: %j", (more, scope, why) => {
    const repo = repoOf(manifestOf([{ message: "No.", subject: "calls", ...more }], scope));
    const { code, stderr } = cli(repo, ["check", "src"]);
    repo.dispose();
    expect(code).not.toBe(0);
    expect(stderr).toContain(why);
  });
});
