import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A rule over every top-level item of a file and not its exports alone, and over
// the names in test code. Only Rust's pack tells these apart, so a policy that
// asks another language for them has to be refused, never passed.

const FILE = "src/lib.rs";

const manifestOf = (
  rules: Record<string, unknown>,
  scope: Record<string, unknown> = rust.scope,
) => ({
  resolve: { scopes: [scope], unresolved: "off" },
  tree: { "src/": { layout: "open", ...rules } },
});

const repoOf = (manifest: Record<string, unknown>, source: string): Repo =>
  createRepo({
    files: {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
      [FILE]: source,
    },
    manifest,
  });

describe("top-level items under a rust scope", () => {
  const repo = repoOf(
    manifestOf({
      surface: [
        { id: "uses", message: "Only uses.", itemsNot: ["use", "module", "trait"] },
        {
          id: "root",
          message: "One root.",
          items: ["struct"],
          visibility: ["public"],
          count: { max: 1 },
        },
        { id: "no-test-mod", message: "No tests here.", items: ["module"], tests: true },
        { id: "old", message: "As before.", declares: ["function"] },
      ],
      members: [
        {
          id: "verbs",
          message: "Not a verb.",
          subject: "members",
          declares: ["interface"],
          kinds: ["function"],
          tests: true,
          allow: ["find_one"],
        },
      ],
    }),
    "",
  );

  afterAll(repo.dispose);

  const found = (source: string): ReadonlyArray<string> => {
    repo.write(FILE, source);
    const json = JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson;

    return json.violations.map((one) => `${one.ruleName} ${one.subject ?? ""}`.trim()).sort();
  };

  const cases: ReadonlyArray<readonly [string, string, ReadonlyArray<string>]> = [
    ["a re-export", "pub use std::fmt;\n", []],
    ["a private function", "fn zz() {}\n", ["uses zz"]],
    ["a public one, which is an export too", "pub fn zz() {}\n", ["old zz", "uses zz"]],
    ["an impl and a macro", "impl Zz {}\nzz! {}\n", ["uses impl Zz", "uses macro zz!"]],
    ["an item the parser keeps as written, in test code", "#[cfg(test)]\npub macro m() {}\n", []],
    ["what is in test code", "#[cfg(test)]\nfn zz() {}\n", []],
    ["a test module", "#[cfg(test)]\nmod tests {}\n", ["no-test-mod tests"]],
    ["two public roots", "pub struct A;\npub struct B;\n", ["root", "uses A", "uses B"]],
    [
      "one public root beside a restricted",
      "pub struct A;\npub(crate) struct B;\n",
      ["uses A", "uses B"],
    ],
    ["a trait's type", "trait T { type E; const N: u8; fn find_one(); }\n", []],
    ["a trait in test code", "#[cfg(test)]\ntrait T { fn zz(); }\n", ["verbs zz"]],
  ];

  it.each(cases)("judges %s", (_, source, expected) => {
    expect(found(source)).toEqual(expected);
  });

  it("answers test as it answers check", () => {
    const rules = ["uses", "root", "no-test-mod", "old", "verbs"];

    const plants = cases.map(([name, text, expected]) => {
      const refused = [...new Set(expected.map((one) => one.split(" ")[0] ?? ""))];
      const allowed = rules.filter((one) => !refused.includes(one));

      return {
        name,
        plant: [{ write: FILE, text }],
        allowed,
        ...(refused.length > 0 ? { refused } : {}),
      };
    });

    repo.write(FILE, "");
    repo.write("architecture.test.yaml", toYaml({ plants }));
    const { code, stdout } = cli(repo, ["test", "--json"]);
    const read = JSON.parse(stdout) as { expectations: ReadonlyArray<{ holds: boolean }> };

    expect(read.expectations.filter((one) => !one.holds)).toEqual([]);
    expect(code).toBe(0);
  });

  it("names the rules in explain and the items in facts", () => {
    repo.write(FILE, "impl Zz {}\n#[cfg(test)]\nfn f() { g(); }\n");

    expect(cli(repo, ["explain", FILE, "src"]).stdout).toContain("no-test-mod");
    expect(JSON.parse(cli(repo, ["facts", FILE, "--json"]).stdout)).toMatchObject({
      items: [
        { item: "impl", name: "Zz" },
        { item: "function", name: "f", test: true, visibility: "private" },
      ],
      memberSites: [],
      sites: [
        { kind: "outer", name: "cfg", subject: "attributes", test: true },
        { kind: "predicate", name: "test", subject: "cfg", test: true },
        { kind: "function", name: "g", subject: "calls", test: true },
      ],
    });
  });
});

describe("a rule that could never report", () => {
  const refusal = (rules: Record<string, unknown>, scope?: Record<string, unknown>): string => {
    const repo = repoOf(manifestOf(rules, scope), "");
    const { code, stderr } = cli(repo, ["check", "src"]);
    repo.dispose();
    expect(code).not.toBe(0);

    return stderr;
  };

  it.each([
    [{ items: ["impl"], visibility: ["public"] }, "`impl` has no visibility"],
    [{ items: ["impl", "macro"], visibility: ["private"] }, "has no visibility"],
    [{ items: ["macroDefinition"], visibility: ["restricted"] }, "is never so"],
  ])("is refused: %j", (rule, why) => {
    expect(refusal({ surface: [{ message: "m", ...rule }] })).toContain(why);
  });

  it.each([
    [
      { subject: "members", declares: ["interface"], kinds: ["field"] },
      "`interface` holds function",
    ],
    [{ subject: "calls", kinds: ["macro"], match: "panic" }, "Write `panic!`"],
  ])("is refused in members: %j", (rule, why) => {
    expect(refusal({ members: [{ message: "m", ...rule }] })).toContain(why);
  });

  it.each([
    [{ items: ["macro"], match: "thread_local" }, "Write `thread_local!`"],
    [{ items: ["other"], match: "foo" }, "that of `other` is `_`"],
    [
      { items: ["macro", "struct"], match: "zz!", visibility: ["public"] },
      "`macro` has no visibility",
    ],
  ])("is refused for its match: %j", (rule, why) => {
    expect(refusal({ surface: [{ message: "m", ...rule }] })).toContain(why);
  });

  it.each([
    [{ items: ["impl"], match: "Todo" }, "impl Todo {}\n"],
    [{ items: ["macro"], match: "thread_local!" }, "thread_local! {}\n"],
    [{ items: ["constant"], match: "_" }, "const _: () = ();\n"],
  ])("loads where a name may come twice, and counts it: %j", (rule, item) => {
    const surface = [{ message: "m", ...rule, count: { max: 1 } }];
    const repo = repoOf(manifestOf({ surface }), item);
    const once = cli(repo, ["check", "src"]);
    repo.write(FILE, item + item);
    const twice = cli(repo, ["check", "src"]);
    repo.dispose();

    expect(once.code, once.stderr).toBe(0);
    expect(twice.code).toBe(1);
  });

  it.each([
    [{ surface: [{ message: "m", items: ["function"], match: "[!a-z]*" }] }, "ab"],
    [{ surface: [{ message: "m", items: ["function"], match: "[!-~]*" }] }, "ab"],
    [{ surface: [{ message: "m", items: ["function"], match: "[#a]b" }] }, "ab"],
    [{ surface: [{ message: "m", items: ["function"], match: "[^!]*" }] }, "ab"],
    [{ surface: [{ message: "m", items: ["macro"], match: "[!a]b[!]" }] }, "ab!"],
    [
      { members: [{ message: "m", subject: "calls", kinds: ["function"], match: "[!a-z]*" }] },
      "ab",
    ],
  ])("tries what a class takes until it has a name: %j", (rules, name) => {
    const repo = repoOf(manifestOf(rules), "fn ab() { ab() }\nab! {}\n");
    const { code, stderr, stdout } = cli(repo, ["check", "src", "--json"]);
    repo.dispose();

    expect(code, stderr).toBe(1);
    expect(stdout).toContain(name);
  });

  it("loads where one kind of the list has a visibility", () => {
    const rule = { message: "m", items: ["impl", "struct"], visibility: ["public"] };
    const repo = repoOf(manifestOf({ surface: [rule] }), "impl Zz {}\nstruct A;\n");
    const { code } = cli(repo, ["check", "src"]);
    repo.dispose();

    expect(code).toBe(0);
  });

  it("is refused where its subject has no such kind", () => {
    const rule = { message: "m", subject: "calls", kinds: ["field"] };

    expect(refusal({ members: [rule] })).toContain("`calls` has the kinds");
  });

  it("is refused under a language that does not tell items apart", () => {
    const rules = { surface: [{ message: "m", itemsNot: ["use"] }] };

    expect(refusal(rules, typescript.scope)).toContain("cannot produce");
  });
});

describe("a baseline over items without a name of their own", () => {
  it("does not carry an item of another kind", () => {
    const surface = [{ id: "bl", message: "m", itemsNot: ["use", "struct"] }];

    const repo = repoOf(
      { ...manifestOf({ surface }), baseline: ".architecture-baseline.json" },
      "const _: () = ();\nimpl Todo {}\n",
    );

    cli(repo, ["baseline", "src"]);
    const carried = cli(repo, ["check", "src", "--json"]);
    repo.write(
      FILE,
      "const _: () = ();\nimpl Todo {}\nimpl dyn Send {}\nuse a as _;\nfn Todo() {}\n",
    );
    const grown = cli(repo, ["check", "src", "--json"]);
    repo.dispose();

    const news = (out: string): ReadonlyArray<string> =>
      (
        JSON.parse(out) as {
          violations: ReadonlyArray<{ baselined?: boolean; fingerprint: string }>;
        }
      ).violations
        .filter((one) => one.baselined !== true)
        .map((one) => one.fingerprint)
        .sort();

    expect(news(carried.stdout)).toEqual([]);
    expect(news(grown.stdout)).toEqual([
      "surface|bl|src/lib.rs|Todo",
      "surface|bl|src/lib.rs|impl _",
    ]);
  });
});

describe("an end state over top-level items", () => {
  const campaign = (
    scope: Record<string, unknown>,
    endState: Record<string, unknown> = {
      "~/": { layout: "open", surface: [{ message: "Only uses.", itemsNot: ["use"] }] },
    },
  ) => ({
    ...manifestOf({}, scope),
    campaigns: {
      move: {
        title: "Move",
        objectives: {},
        scope: "src/**",
        perimeter: { glob: "src/*/" },
        phases: [
          {
            id: "end",
            intent: "Moved.",
            endState,
          },
        ],
      },
    },
  });

  it("is refused over a language that does not tell them apart, and not read as reached", () => {
    const repo = createRepo({
      files: { "src/one/a.ts": "export const a = 1;\n" },
      manifest: campaign(typescript.scope),
    });

    const { code, stderr } = cli(repo, ["check", "src"]);
    repo.dispose();

    expect(stderr).toContain("cannot produce");
    expect(code).not.toBe(0);
  });

  it("judges a private item under Rust", () => {
    const repo = createRepo({
      files: {
        "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
        "src/lib.rs": "mod one;\n",
        "src/one/mod.rs": "fn zz() {}\n",
      },
      manifest: campaign(rust.scope),
    });

    const { stdout } = cli(repo, ["check", "src", "--json"]);
    repo.dispose();

    expect(stdout).toContain("zz");
  });

  it.each([
    [{ surface: [{ message: "m", items: ["impl"], visibility: ["public"] }] }, "has no visibility"],
    [{ members: [{ message: "m", subject: "calls", kinds: ["field"] }] }, "`calls` has the kinds"],
    [{ surface: [{ message: "m", kinds: ["default"] }] }, 'kinds "default"'],
  ])("is refused as tree is, also where no such file is there: %j", (rules, why) => {
    const files = {
      "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
      "src/lib.rs": "mod one;\n",
      "src/one/mod.rs": "",
    };

    const inTree = createRepo({
      files,
      manifest: {
        resolve: { scopes: [rust.scope], unresolved: "off" },
        tree: { "src/": { layout: "open", children: { "root.rs": rules } } },
      },
    });

    const inEndState = createRepo({
      files,
      manifest: campaign(rust.scope, { "~/": { layout: "open", children: { "root.rs": rules } } }),
    });

    const answers = [inTree, inEndState].map((repo) => cli(repo, ["check", "src"]));
    inTree.dispose();
    inEndState.dispose();

    for (const { code, stderr } of answers) {
      expect(stderr).toContain(why);
      expect(code).not.toBe(0);
    }
  });

  it("goes by the files of the sector where it selects any, and not by the scope of its folder", () => {
    const scopes = [
      { files: "\\.ts$", language: "typescript", options: { tsconfig: "tsconfig.json" } },
      { files: "", language: "rust" },
    ];

    const answerFor = (rule: Record<string, unknown>, source: string, file: string) => {
      const tree = { "~/": { layout: "open", surface: [{ message: "m", ...rule }] } };

      const repo = createRepo({
        files: {
          "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
          "src/lib.rs": "",
          "tsconfig.json": "{}",
          [`src/one/${file}`]: source,
        },
        manifest: { ...campaign(rust.scope, tree), resolve: { scopes, unresolved: "off" } },
      });

      const answer = cli(repo, ["check", "src"]);
      repo.dispose();

      return answer.stdout + answer.stderr;
    };

    for (const rule of [{ kinds: ["default"] }, { declares: ["expression"] }]) {
      const overTypeScript = answerFor(rule, "export default 1 + 1;\n", "a.ts");

      expect(overTypeScript).not.toContain("cannot produce");
      expect(overTypeScript).toContain("ledger");
      expect(answerFor(rule, "pub fn a() {}\n", "a.rs")).toContain("cannot produce");
    }
  });
});

describe("a pattern that no name of the language meets", () => {
  const languages = { rust, typescript };

  const cases: ReadonlyArray<
    readonly [keyof typeof languages, string, Record<string, unknown>, string | null]
  > = [
    ["rust", "members", { subject: "calls", match: "**/unix" }, "Write `unix`"],
    ["typescript", "members", { subject: "calls", match: "**/unix" }, "Write `unix`"],
    ["rust", "members", { subject: "calls", match: "vec!" }, null],
    ["typescript", "members", { subject: "calls", match: "vec!" }, "no call has such a name"],
    ["rust", "members", { subject: "members", match: "a/b" }, "Write `b`"],
    // `"/users": User`
    ["typescript", "members", { subject: "members", match: "**/users" }, null],
    ["typescript", "members", { subject: "members", match: "*", in: "a/B" }, "Write `B`"],
    ["rust", "surface", { match: "a-b", allow: [] }, "no export has such a name"],
    // `export { a as "a-b" }`
    ["typescript", "surface", { match: "a-b", allow: [] }, null],
    ["rust", "members", { subject: "calls", match: "[^a-zA-Z_]x" }, null],
    // One that ends openly has always loaded.
    ["rust", "surface", { match: "a/*", count: { max: 0 } }, null],
  ];

  it.each(cases)("in %s, %s: %j", (language, family, entry, why) => {
    const profile = languages[language];

    const repo = createRepo({
      profile,
      files: { "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n' },
      manifest: manifestOf({ [family]: [{ message: "m", ...entry }] }, profile.scope),
    });

    const { code, stderr } = cli(repo, ["check", "."]);
    repo.dispose();
    expect(stderr).toContain(why ?? "");
    expect(code !== 0, stderr).toBe(why !== null);
  });

  it.each([
    [["src/a.ts", "src/b.rs"], true],
    [["src/b.rs"], false],
  ])("goes by every language that the files it is about are in: %j", (files, isLive) => {
    const scopes = [
      { files: "\\.ts$", language: "typescript", options: { tsconfig: "tsconfig.json" } },
      { files: "", language: "rust" },
    ];

    const members = [{ message: "m", subject: "members", match: "a/b" }];

    const repo = createRepo({
      files: {
        "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
        "tsconfig.json": "{}",
        ...Object.fromEntries(files.map((file) => [file, ""])),
      },
      manifest: { ...manifestOf({ members }), resolve: { scopes, unresolved: "off" } },
    });

    const { code, stderr } = cli(repo, ["check", "src"]);
    repo.dispose();
    expect(code === 0, stderr).toBe(isLive);
  });
});
