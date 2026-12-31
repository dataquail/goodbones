import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { rust } from "../profile.js";
import { createRepo } from "../repo.js";

// What a `cfg` asks, held in the sources by `members` and in the target tables
// of a Cargo.toml by `cargo.cfg`, as one rule. Only Rust's pack has either.

const MANIFEST = "crates/app/Cargo.toml";
const LIB = "crates/app/src/lib.rs";
const HOST = "crates/host/src/lib.rs";
const HOST_MANIFEST = "crates/host/Cargo.toml";

const packageOf = (name: string): string =>
  `[package]\nname = "${name}"\nversion = "0.0.0"\nedition = "2024"\n`;

const rule = { id: "one-host", message: "Ask the host crate." };
const names = ["target_os", "windows"];

const members = [{ ...rule, subject: "cfg", match: names, tests: true, except: "crates/host/**" }];

const repoOf = (
  tree: Readonly<Record<string, unknown>>,
  top: Readonly<Record<string, unknown>> = {},
) =>
  createRepo({
    profile: rust,
    files: {
      "Cargo.toml": '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n',
      [MANIFEST]: packageOf("app"),
      [LIB]: "",
      [HOST_MANIFEST]: packageOf("host"),
      [HOST]: "",
    },
    manifest: { resolve: { scopes: [rust.scope], unresolved: "off" }, tree, ...top },
  });

describe("what a cfg asks", () => {
  const repo = repoOf({
    "crates/": {
      layout: "open",
      members,
      cargo: { cfg: [{ ...rule, forbid: names, except: "crates/host" }] },
    },
  });

  afterAll(repo.dispose);

  const found = (): ReadonlyArray<string> => {
    const json = JSON.parse(cli(repo, ["check", "crates", "--json"]).stdout) as CheckJson;

    return json.violations.map((one) => `${one.file} ${one.subject ?? ""}`).sort();
  };

  const cases: ReadonlyArray<readonly [string, string, string, ReadonlyArray<string>]> = [
    ["an attribute", LIB, '#[cfg(not(target_os = "x"))]\nfn f() {}\n', [`${LIB} target_os`]],
    ["a test", LIB, "#[cfg(test)]\nmod t { fn f() { cfg!(windows); } }\n", [`${LIB} windows`]],
    ["what a macro is handed", LIB, 'only!(target_os = "x");\n', [`${LIB} target_os`]],
    ["another predicate", LIB, "#[cfg(unix)]\nfn f() {}\n", []],
    ["a string and a comment", LIB, '// target_os\nconst S: &str = "target_os";\n', []],
    ["the host", HOST, "#[cfg(windows)]\nfn f() {}\n", []],
    [
      "a table",
      MANIFEST,
      "[target.'cfg(any(unix, windows))'.dependencies]\n",
      [`${MANIFEST} cfg(windows)`],
    ],
    ["a table of the host", HOST_MANIFEST, "[target.'cfg(windows)'.dependencies]\n", []],
    ["a triple", MANIFEST, "[target.x86_64-pc-windows-msvc.dependencies]\n", []],
  ];

  it.each(cases)("judges %s", (_, file, text, expected) => {
    const before = file.endsWith(".toml") ? packageOf(file.split("/")[1] ?? "") : "";
    repo.write(file, before + text);
    const judged = found();
    repo.write(file, before);
    expect(judged).toEqual(expected);
  });

  it("gives an excepted crate its say in test", () => {
    const plants = [
      {
        name: "a table of the host",
        plant: [{ append: HOST_MANIFEST, text: "[target.'cfg(windows)'.dependencies]\n" }],
        allowed: ["one-host"],
      },
      {
        name: "a table of the app",
        plant: [{ append: MANIFEST, text: "[target.'cfg(windows)'.dependencies]\n" }],
        refused: ["one-host"],
      },
    ];

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    expect(code, stdout + stderr).toBe(0);
  });

  it("explains the rule of a manifest, and lists the predicates of a source", () => {
    expect(cli(repo, ["explain", MANIFEST, "crates"]).stdout).toContain(
      "no `[target.'cfg(…)']` table that asks for target_os, windows",
    );
    repo.write(LIB, "#[cfg(unix)]\nfn f() {}\n");
    expect(JSON.parse(cli(repo, ["facts", LIB, "--json"]).stdout)).toMatchObject({
      memberSites: [],
      sites: [
        { kind: "outer", name: "cfg", subject: "attributes" },
        { kind: "predicate", name: "unix", subject: "cfg" },
      ],
    });
    repo.write(LIB, "");
  });
});

describe("a target table for a triple", () => {
  const TRIPLE = "wasm32-unknown-unknown";

  const under = (entry: Readonly<Record<string, unknown>>) =>
    repoOf({
      "crates/": { layout: "open", cargo: { cfg: [{ ...rule, ...entry, except: "crates/host" }] } },
    });

  const entries: ReadonlyArray<readonly [string, Readonly<Record<string, unknown>>, boolean]> = [
    ["forbid alone", { forbid: ["target_*"] }, false],
    ["triples: false", { forbid: ["target_*"], triples: false }, false],
    ["triples alone", { triples: true }, true],
    ["both", { forbid: ["target_*"], triples: true }, true],
  ];

  it.each(entries)("is judged under %s", (_, entry, refuses) => {
    const repo = under(entry);

    for (const file of [MANIFEST, HOST_MANIFEST]) {
      const before = packageOf(file.split("/")[1] ?? "");
      repo.write(
        file,
        `${before}[target.${TRIPLE}.dependencies]\n[target."${TRIPLE}".dev-dependencies]\n`,
      );
    }

    const { code, stdout } = cli(repo, ["check", "crates", "--json"]);
    repo.dispose();
    const found = (JSON.parse(stdout) as CheckJson).violations;
    expect(found.map((one) => [one.ruleName, one.file, one.subject])).toEqual(
      refuses ? [[rule.id, MANIFEST, `target.${TRIPLE}`]] : [],
    );
    expect(code === 0).toBe(!refuses);
  });

  it("is judged in test, and explained", () => {
    const repo = under({ triples: true });
    const table = `[target.${TRIPLE}.dependencies]\n`;

    const plant = (file: string, text: string) => ({
      name: file + text,
      plant: [{ append: file, text }],
    });

    const plants = [
      { ...plant(MANIFEST, table), refused: [rule.id] },
      { ...plant(HOST_MANIFEST, table), allowed: [rule.id] },
      { ...plant(MANIFEST, "[target.'cfg(windows)'.dependencies]\n"), allowed: [rule.id] },
      { ...plant(MANIFEST, "[target.'cfg(all())'.dependencies]\n"), allowed: [rule.id] },
    ];

    repo.write("architecture.test.yaml", toYaml({ plants }));
    const judged = cli(repo, ["test", "--json"]);
    const explained = cli(repo, ["explain", MANIFEST, "crates"]);
    repo.dispose();
    expect(judged.code, judged.stdout + judged.stderr).toBe(0);
    expect(explained.stdout).toContain("no `[target.<triple>]` table");
  });

  it("is kept in a baseline by its triple", () => {
    const repo = repoOf(
      { "crates/": { layout: "open", cargo: { cfg: [{ ...rule, triples: true }] } } },
      { baseline: "baseline.json" },
    );

    repo.write(MANIFEST, `${packageOf("app")}[target.${TRIPLE}.dependencies]\n`);
    expect(cli(repo, ["baseline", "crates"]).code).toBe(0);
    expect(cli(repo, ["check", "crates"]).code).toBe(0);
    repo.write(MANIFEST, `${packageOf("app")}[target.other.dependencies]\n`);
    const { code } = cli(repo, ["check", "crates"]);
    repo.dispose();
    expect(code).not.toBe(0);
  });

  it.each([{}, { triples: false }])(
    "is refused at load where nothing is forbidden: %j",
    (entry) => {
      const repo = under(entry);
      const { code, stderr } = cli(repo, ["check", "crates"]);
      repo.dispose();
      expect(code).not.toBe(0);
      expect(stderr).toContain("this forbids nothing");
    },
  );
});

describe("a target table that Cargo refuses", () => {
  const broken = `${packageOf("app")}[target.'cfg(unix windows)'.dependencies]\n`;

  it("fails check as a file that does not parse, with a rule over it or without", () => {
    const repo = repoOf({ "crates/": { layout: "open", members } });
    repo.write(MANIFEST, broken);
    const { code, stdout } = cli(repo, ["check", "crates", "--json"]);
    repo.dispose();
    expect(code).not.toBe(0);
    expect(JSON.parse(stdout)).toMatchObject({ ok: false, unparsed: [MANIFEST] });
  });

  it("stops the cargo rules, and says which file and why", () => {
    const repo = repoOf({
      "crates/": { layout: "open", cargo: { cfg: [{ ...rule, forbid: names }] } },
    });

    repo.write(MANIFEST, broken);
    const { code, stderr } = cli(repo, ["check", "crates"]);
    repo.dispose();
    expect(code).not.toBe(0);
    expect(stderr).toContain("`[target.'cfg(unix windows)']` is no `cfg` that Cargo reads");
  });
});

describe("a cfg entry that could never report", () => {
  it.each([
    [{ kinds: ["macro"], match: "unix" }, "is about no name that is looked for"],
    [{ kinds: ["function"], match: "unix" }, "`cfg` has the kinds predicate, macro"],
    [{ in: "S", match: "unix" }, "states `in`"],
    [{ match: "target-os" }, "Write `target_os`."],
    [{ match: "**/unix" }, "Write `unix`."],
    [{ match: "[!0-9]x" }, "write `[^0-9]x`."],
    [{ match: ["*"], allow: ["r#unix"] }, "Write `unix`."],
  ])("is refused: %j", (entry, why) => {
    const repo = repoOf({
      "crates/": { layout: "open", members: [{ message: "m", subject: "cfg", ...entry }] },
    });

    const { code, stderr } = cli(repo, ["check", "crates"]);
    repo.dispose();
    expect(code).not.toBe(0);
    expect(stderr).toContain(why);
  });
});

describe("a pattern with a class", () => {
  it.each(["[^0-9]x", "[é]", "é*", "target[-_]os"])("loads in members: %s", (match) => {
    const repo = repoOf({
      "crates/": { layout: "open", members: [{ message: "m", subject: "cfg", match }] },
    });

    const { code, stderr } = cli(repo, ["check", "crates"]);
    repo.dispose();
    expect(code, stderr).toBe(0);
  });
});
