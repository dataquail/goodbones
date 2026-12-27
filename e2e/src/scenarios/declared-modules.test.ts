import { describe, expect, it } from "vitest";

import { type CheckJson, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// What a Rust file declares with `mod`: a rule over the modules by name and
// kind, and an orphans rule over the files that none declares. Only Rust's pack has them.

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

describe("an orphans rule with buildTargets", () => {
  const orphans = { name: "declared", message: "Declare it.", within: "src/**" };

  const checked = (rule: unknown, scope: unknown = rust.scope) => {
    const repo = createRepo({
      files: {
        "Cargo.toml": `${PACKAGE}[[bin]]\nname = "tool"\npath = "src/tool.rs"\n`,
        [LIB]: "mod a;\n#[cfg(test)]\nmod a_test;\n",
        "src/a.rs": "mod b;\n",
        "src/a/b.rs": "",
        "src/a_test.rs": "",
        "src/tool.rs": "fn main() {}\n",
        "src/stray.rs": "mod below;\n",
        "src/stray/below.rs": "",
      },
      manifest: {
        resolve: { scopes: [scope], unresolved: "off" },
        graph: { orphans: [rule] },
        tree: { "src/": { layout: "open" } },
      },
    });

    const said = cli(repo, ["check", "src", "--json"]);
    repo.dispose();

    return said;
  };

  it("reports the files that no mod declares, and no target", () => {
    const { code, stdout } = checked({ ...orphans, buildTargets: true });
    expect(code).toBe(1);

    const { violations } = JSON.parse(stdout) as CheckJson;
    expect(violations.map((one) => one.file)).toEqual(["src/stray.rs", "src/stray/below.rs"]);
  });

  it.each([
    ["without an entry of any kind", orphans, rust.scope, "names no file"],
    [
      "over a language without targets",
      { ...orphans, buildTargets: true },
      typescript.scope,
      "no language of `resolve.scopes` knows the files a build starts at",
    ],
  ])("is refused %s", (_, rule, scope, said) => {
    const { code, stderr } = checked(rule, scope);
    expect(code).not.toBe(0);
    expect(stderr).toContain(said);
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
    ["live/**", "live"],
    ["live/", "live"],
    ["**/x_test", "x_test"],
    ["**/live/**", "live"],
  ])("is refused with the form to write: %s", (match, form) => {
    const said = refusal(match);
    expect(said).toContain("which no module is");
    expect(said).toContain(`Write \`${form}\`.`);
  });

  it.each(["_", "self", "Self", "super", "crate", "mod.rs", "**/mod.rs", "**/"])(
    "is refused of %s, which says no name",
    (match) => {
      const said = refusal(match);
      expect(said).toContain("which no module is");
      expect(said).not.toContain("Write `");
    },
  );

  it("is refused of a language without them", () => {
    expect(refusal("a", typescript.scope)).toContain("its files have no such subject");
  });
});
