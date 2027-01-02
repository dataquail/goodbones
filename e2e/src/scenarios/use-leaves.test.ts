import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { rust } from "../profile.js";
import { createRepo } from "../repo.js";

// The function `alloc` that a `use` binds is not in the way of the crate of that name (#417).

const FILE = "src/x.rs";
const BOTH = "use alloc::alloc::{alloc, dealloc};\n";

describe("a path beside a use of the function alloc", () => {
  const repo = createRepo({
    profile: rust,
    files: {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
      "src/lib.rs": "extern crate alloc;\nmod x;\n",
      [FILE]: "",
    },
    manifest: {
      resolve: { scopes: [rust.scope] },
      tree: {
        "src/": {
          layout: "open",
          imports: {
            unrestricted: true,
            deny: [
              {
                id: "no-dealloc",
                message: "No.",
                builtin: ["std", "alloc"],
                symbols: ["alloc::dealloc"],
              },
            ],
          },
        },
      },
    },
  });

  afterAll(repo.dispose);

  const ALLOC = "use alloc::alloc::alloc;\n";

  const cases: ReadonlyArray<readonly [string, string, number]> = [
    ["a leaf of the same use", BOTH, 1],
    ["a use of its own", `${ALLOC}use alloc::alloc::dealloc;\n`, 1],
    ["a path in the code", `${ALLOC}fn f() { alloc::alloc::dealloc() }\n`, 1],
    ["a leaf beside the module, as before", "use alloc::{alloc, dealloc};\n", 1],
    ["another leaf", "use alloc::alloc::{alloc, Layout};\n", 0],
    ["another module", `${ALLOC}use alloc::vec::Vec;\n`, 0],
  ];

  it.each(cases)("is judged: %s", (_, source, count) => {
    repo.write(FILE, source);
    const { code, stdout } = cli(repo, ["check", "src", "--json"]);
    repo.write(FILE, "");
    const names = (JSON.parse(stdout) as CheckJson).violations.map((one) => one.ruleName);
    expect(names).toEqual(Array.from({ length: count }, () => "no-dealloc"));
    expect(code).toBe(count);
  });

  it("is held by expectations", () => {
    const plants = cases.map(([name, text, count]) => ({
      name,
      plant: [{ write: FILE, text }],
      [count === 0 ? "allowed" : "refused"]: ["no-dealloc"],
    }));

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    expect(code, stdout + stderr).toBe(0);
  });

  it("is in facts by its own path", () => {
    repo.write(FILE, BOTH);

    const facts = JSON.parse(cli(repo, ["facts", FILE, "--json"]).stdout) as {
      edges: ReadonlyArray<{ bindings: ReadonlyArray<{ path: string }> }>;
    };

    expect(facts.edges.flatMap((one) => one.bindings.map((two) => two.path))).toEqual([
      "alloc::alloc",
      "alloc::dealloc",
    ]);
    repo.write(FILE, "");
  });
});
