import { describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// An entry over calls that can never report is refused, and the nearest legal one reports (#409).

const languages = {
  rust: { profile: rust, file: "src/a.rs", text: "fn f() { a_b(); x.unwrap(); m!(crate(x)); }\n" },
  typescript: { profile: typescript, file: "src/a.ts", text: "a_b(); x.unwrap(); $x();\n" },
};

type Entry = Readonly<Record<string, unknown>>;

const repoOf = (language: keyof typeof languages, entry: Entry) => {
  const { file, profile } = languages[language];

  return createRepo({
    profile,
    files: {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
      [file]: "",
    },
    manifest: {
      resolve: { scopes: [profile.scope], unresolved: "off" },
      tree: {
        "src/": {
          layout: "open",
          members: [{ id: "one", message: "No.", subject: "calls", ...entry }],
        },
      },
    },
  });
};

describe("an entry over calls", () => {
  const cases: ReadonlyArray<readonly [keyof typeof languages, Entry, string, Entry]> = [
    ["rust", { match: "a-*" }, "no call has such a name", { match: "a_*" }],
    ["rust", { match: "un wrap*" }, "no call has such a name", { match: "unwrap*" }],
    ["rust", { match: "Option::unw*" }, "Write `unw*`", { match: "unw*" }],
    ["rust", { match: "$*" }, "no call has such a name", { match: ["$*", "unwrap"] }],
    ["rust", { match: "a/*" }, "no call has such a name", { match: "crate" }],
    [
      "rust",
      { kinds: ["method"], match: "un-wrap" },
      "no call has such a name",
      { kinds: ["method"], match: "unwrap" },
    ],
    ["rust", { match: "unwrap", in: "Option" }, "states `in`", { match: "unwrap" }],
    ["typescript", { match: "a-*" }, "no call has such a name", { match: "$*" }],
    ["typescript", { match: "unwrap!*" }, "no call has such a name", { match: "unwrap*" }],
    ["typescript", { declares: ["class"] }, "states `declares`", {}],
  ];

  it.each(cases)("in %s, %j is refused: %s. %j is not", (language, dead, why, live) => {
    const refused = repoOf(language, dead);
    const { code, stderr } = cli(refused, ["check", "src"]);
    refused.dispose();
    expect(code).not.toBe(0);
    expect(stderr).toContain(why);

    const { file, text } = languages[language];
    const repo = repoOf(language, live);

    const plants = [
      { name: "called", plant: [{ write: file, text }], refused: ["one"] },
      { name: "nothing called", plant: [{ write: file, text: "// No call.\n" }], allowed: ["one"] },
    ];

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const checked = cli(repo, ["check", "src"]);
    const tested = cli(repo, ["test"]);
    repo.dispose();
    expect(checked.code, checked.stderr).toBe(0);
    expect(tested.code, tested.stdout + tested.stderr).toBe(0);
  });
});
