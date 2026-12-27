import { describe, expect, it } from "vitest";

import { type CheckJson, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// What a Rust file declares with `mod`: a rule over the modules by name and
// kind. Only Rust's pack has them.

const LIB = "src/lib.rs";
const PACKAGE = '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n';

const repoWith = (
  files: Readonly<Record<string, string>>,
  members: ReadonlyArray<unknown>,
  scope: unknown = rust.scope,
) =>
  createRepo({
    files: { "Cargo.toml": PACKAGE, [LIB]: "", ...files },
    manifest: {
      resolve: { scopes: [scope], unresolved: "off" },
      tree: { "src/": { layout: "open", members } },
    },
  });

describe("a rule over the modules of a file", () => {
  const gate = { id: "gated", message: "Gate it.", subject: "modules", kinds: ["file"] };
  const tests = { ...gate, match: "*_test" };
  const inline = { id: "in-a-file", message: "m", subject: "modules", kinds: ["inline"] };
  const tiers = { ...inline, match: "commands" };

  const found = (lib: string): ReadonlyArray<string> => {
    const repo = repoWith({ [LIB]: lib, "src/x_test.rs": "" }, [tests, tiers]);
    const json = JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson;
    repo.dispose();

    return json.violations.map((one) => `${one.ruleName} ${one.subject ?? ""}`);
  };

  it.each([
    ["a bare test module", "mod x_test;\n", ["gated x_test"]],
    ["a gated one", "#[cfg(test)]\nmod x_test;\n", []],
    ["one for more than tests", "#[cfg(any(test, unix))]\nmod x_test;\n", ["gated x_test"]],
    ["one that is inline", "mod x_test {}\n", []],
    ["an inline tier", "mod a { mod commands {} }\n", ["in-a-file commands"]],
    ["a tier in a file", "mod commands;\n", []],
  ])("judges %s", (_, lib, expected) => {
    expect(found(lib)).toEqual(expected);
  });

  it("lists them in facts", () => {
    const repo = repoWith({ [LIB]: "mod a {}\n#[cfg(test)]\nmod x_test;\n" }, []);
    const { stdout } = cli(repo, ["facts", LIB]);
    repo.dispose();
    expect(stdout).toContain("  modules:\n    a  (inline)\n    x_test  (file, in test code)\n");
  });
});

describe("a rule over modules that could never report", () => {
  const refusal = (match: string, scope?: unknown): string => {
    const repo = repoWith({}, [{ message: "m", subject: "modules", match }], scope);
    const { code, stderr } = cli(repo, ["check", "src"]);
    repo.dispose();
    expect(code).not.toBe(0);

    return stderr;
  };

  it.each([
    ["mod x_test;", "x_test"],
    ["commands.rs", "commands"],
    ["commands/mod.rs", "commands"],
    ["crate::commands", "commands"],
    ["r#type", "type"],
  ])("is refused with the form to write: %s", (match, form) => {
    const said = refusal(match);
    expect(said).toContain("which no module is");
    expect(said).toContain(`Write \`${form}\`.`);
  });

  it("is refused of a language without them", () => {
    expect(refusal("a", typescript.scope)).toContain("its files have no such subject");
  });
});
