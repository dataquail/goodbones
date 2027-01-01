import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { rust } from "../profile.js";
import { createRepo } from "../repo.js";

// The path of an attribute on a `use`, an `extern crate` or a `macro_rules!` is an import (#377),
// and so is one that begins with a name that its own item or a generic parameter has (#411).

const LIB = "src/lib.rs";
const ON_A_USE = "#[other::a]\nuse std::fmt;\n";

describe("the path of an attribute", () => {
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
    ["on a use", ON_A_USE, 1],
    ["on an extern crate", "#[other::a]\nextern crate std;\n", 1],
    ["on a macro_rules!", "#[other::a]\nmacro_rules! m { () => {} }\n", 1],
    ["on a fn, as before", "#[other::a]\nfn f() {}\n", 1],
    ["applied by a cfg_attr", "#[cfg_attr(unix, other::a)]\nuse std::fmt;\n", 1],
    ["applied in a test alone", "#[cfg_attr(test, other::a)]\nuse std::fmt;\n", 0],
    ["of a tool", "#[rustfmt::skip]\nuse std::fmt;\n", 0],
    ["of the compiler", "#[allow(unused_imports)]\nuse std::fmt;\n", 0],
    ["on a mod of that name", "#[other::a]\nmod other {}\n", 1],
    ["on a use that binds the name", "#[other::a]\nuse std as other;\n", 1],
    ["on a fn with a parameter of the name", "#[other::a]\nfn f<other>(_: other) {}\n", 1],
    ["below such a parameter", "fn f<other>() {\n  #[other::a]\n  use std::fmt;\n}\n", 1],
    ["in a derive", "#[derive(other::A)]\nstruct S<other>(other);\n", 1],
    ["beside another use of the name", "use std as other;\n#[other::a]\nstruct S;\n", 0],
    ["of one segment", "#[a]\nmod other {}\n", 0],
    ["no attribute, below the parameter", "fn f<other>() {\n  other::a();\n}\n", 0],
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
    repo.write(LIB, ON_A_USE);
    expect(JSON.parse(cli(repo, ["facts", LIB, "--json"]).stdout)).toMatchObject({
      edges: [{ specifier: "other" }, { specifier: "std" }],
    });
    expect(cli(repo, ["explain", LIB, "src"]).stdout).toContain("src/imports");
    repo.write(LIB, "");
  });
});
