import { afterAll, describe, expect, it } from "vitest";
import { stringify as toYaml } from "yaml";

import { type CheckJson, cli } from "../cli.js";
import { type Profile, rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// `imports.deny` about packages, builtins and the names that are imported.
// What a rule cannot see into it refuses: no form of an import passes unsaid.

type Entry = Readonly<Record<string, unknown>>;

const manifestOf = (
  profile: Profile,
  deny: ReadonlyArray<Entry>,
  rest: Readonly<Record<string, unknown>> = {},
) => ({
  resolve: { scopes: [profile.scope], unresolved: "off" },
  tree: { "src/": { layout: "open", imports: { unrestricted: true, deny } } },
  ...rest,
});

const FILE = { rust: "src/a/a.rs", typescript: "src/a/a.ts" } as const;

const found = (repo: Repo): ReadonlyArray<string> =>
  (JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson).violations
    .map((one) => `${one.ruleName} ${one.subject ?? ""}`)
    .sort();

type Case = readonly [source: string, expected: ReadonlyArray<string>];

describe("names denied under a typescript scope", () => {
  const RULES = [
    { id: "io", message: "No.", builtin: ["node:fs"], symbols: ["read*", "default"] },
    { id: "pick", message: "No.", external: ["lodash", "@org/kit"], symbolsNot: ["get"] },
    { id: "whole", message: "No.", external: ["moment"] },
    { id: "own", message: "No.", match: "src/lib/**", symbols: ["Secret"] },
  ];

  const cases: ReadonlyArray<Case> = [
    ['import { readFile } from "node:fs";', ["io node:fs#readFile"]],
    ['import { readFile as r } from "fs";', ["io node:fs#readFile"]],
    ['import type { readFile } from "node:fs";', ["io node:fs#readFile"]],
    ['import { writeFile } from "node:fs";', []],
    ['import { readFile } from "node:fs/promises";', []],
    ['import fs from "node:fs";', ["io node:fs#default"]],
    ['export { readFile } from "node:fs";', ["io node:fs#readFile"]],
    ['import * as fs from "node:fs";', ["io node:fs#*"]],
    ['export * from "node:fs";', ["io node:fs#*"]],
    ['export * as fs from "node:fs";', ["io node:fs#*"]],
    ['import "node:fs";', ["io node:fs#"]],
    ['import {} from "node:fs";', ["io node:fs#"]],
    ['const x = require("node:fs");', ["io node:fs#*"]],
    ['const x = await import("node:fs");', ["io node:fs#*"]],
    ['import { get } from "lodash";', []],
    ['import { get, set } from "lodash";', ["pick lodash#set"]],
    ['import { set } from "lodash/fp";', ["pick lodash#set"]],
    ['import { set } from "lodash.get";', []],
    ['import _ from "lodash";', ["pick lodash#default"]],
    ['import * as _ from "lodash";', ["pick lodash#*"]],
    ['import "lodash";', ["pick lodash#"]],
    ['import { b } from "@org/kit";', ["pick @org/kit#b"]],
    ['import { b } from "@org/kitten";', []],
    ['import moment from "moment";', ["whole moment"]],
    ['import { Secret as S } from "../lib/index.js";', ["own src/lib/index.ts#Secret"]],
    ['import { Open } from "../lib/index.js";', []],
  ];

  const packages = {
    lodash: ["fp"],
    "lodash.get": [],
    "@org/kit": [],
    "@org/kitten": [],
    moment: [],
  };

  const installed = createRepo({ packages, manifest: manifestOf(typescript, RULES) });
  const absent = createRepo({ manifest: manifestOf(typescript, RULES) });

  afterAll(() => {
    installed.dispose();
    absent.dispose();
  });

  for (const repo of [installed, absent]) {
    repo.write("src/lib/index.ts", "export const Secret = 1;\nexport const Open = 1;\n");
  }

  it.each(cases)("judges %s", (source, expected) => {
    installed.write(FILE.typescript, `${source}\nexport {};\n`);
    expect(found(installed)).toEqual(expected);
  });

  // Nothing installed is an import that does not resolve, and not a manifest that does not load.
  it("loads with none of the packages installed", () => {
    absent.write(FILE.typescript, 'import { readFile } from "node:fs";\n');
    expect(found(absent)).toEqual(["io node:fs#readFile"]);
  });

  it("says why it refuses what it cannot see into", () => {
    installed.write(FILE.typescript, 'import * as fs from "node:fs";\n');
    expect(cli(installed, ["check", "src"]).stdout).toContain("takes the whole module");
    installed.write(FILE.typescript, 'import "node:fs";\n');
    expect(cli(installed, ["check", "src"]).stdout).toContain("names nothing it takes");
  });
});

describe("names denied under a rust scope", () => {
  const RULES = [
    {
      id: "io",
      message: "No.",
      files: "{tier}/**",
      except: "src/a/**/*_test.rs",
      builtin: ["std"],
      symbols: ["fs::**", "time::SystemTime::now"],
    },
    { id: "bus", message: "No.", external: ["omni-bus"], symbols: ["**::make_*"] },
    { id: "glob", message: "No.", external: ["omni-kit"], symbols: ["**::\\*"] },
    {
      id: "own",
      message: "No.",
      files: "{tier}/**",
      match: "src/lib_{tier}.rs",
      symbolsNot: ["Open"],
    },
  ];

  const cases: ReadonlyArray<Case> = [
    ["use std::fs;", ["io std#fs"]],
    ["use std::fs::{self, File};", ["io std#fs", "io std#fs::File"]],
    ["use std::fs::*;", ["io std#fs::\\*"]],
    ['fn f() { std::fs::read("x"); }', ["io std#fs::read"]],
    ['use std::fs as f;\nfn g() { f::read("x"); }', ["io std#fs", "io std#fs::read"]],
    ["use std::time;\nfn f() { time::SystemTime::now(); }", ["io std#time::SystemTime::now"]],
    ["use std::time::SystemTime;\nfn f(t: SystemTime) {}", []],
    ["use std::time::SystemTime as T;\nfn f() { T::now(); }", ["io std#time::SystemTime::now"]],
    ["use std::time::*;", ["io std#time::\\*"]],
    ["use std::collections::*;", []],
    ["use std::collections::HashMap;", []],
    ["use core::fmt;", []],
    ["use omni_bus::make_bus;", ["bus omni-bus#make_bus"]],
    ["use omni_bus::a as b;\nfn f() { b::c::make_bus(); }", ["bus omni-bus#a::c::make_bus"]],
    ["use omni_bus::Command;", []],
    ["use omni_bus::a::*;", ["bus omni-bus#a::\\*"]],
    ["use omni_kit::a::*;", ["glob omni-kit#a::\\*"]],
    ["use omni_kit::a;", []],
  ];

  const repo = createRepo({
    profile: rust,
    packages: { "omni-bus": [], "omni-kit": [] },
    files: {
      [FILE.rust]: "",
      "src/lib_a.rs": "pub struct Open;\npub struct Secret;\n",
    },
    manifest: manifestOf(rust, RULES),
  });

  afterAll(repo.dispose);

  it.each(cases)("judges %s", (source, expected) => {
    repo.write(FILE.rust, `${source}\n`);
    expect(found(repo)).toEqual(expected);
  });

  it("fills a capture of its files in the target", () => {
    repo.write(FILE.rust, "use crate::src::lib_a::{Open, Secret};\n");
    expect(found(repo)).toEqual(["own src/lib_a.rs#Secret"]);
  });

  it("says which pattern a glob import may have a name of", () => {
    repo.write(FILE.rust, "use std::time::*;\n");
    expect(cli(repo, ["check", "src"]).stdout).toContain(
      "may bring in what `time::SystemTime::now` refuses: import what you use by name",
    );
  });

  it("counts a name once, however often a file writes it", () => {
    repo.write(FILE.rust, 'fn f() { std::fs::read("a"); std::fs::read("b"); }\n');
    expect(found(repo)).toEqual(["io std#fs::read"]);
  });

  it("answers test as it answers check", () => {
    const from = FILE.rust;
    repo.write(FILE.rust, "");
    repo.write(
      "architecture.test.yaml",
      toYaml({
        imports: [
          {
            name: "a file",
            from,
            to: { builtin: "std" },
            symbol: "fs::read",
            expect: "refused",
            by: "io",
          },
          {
            name: "a glob import",
            from,
            to: { builtin: "std" },
            symbol: "time::\\*",
            expect: "refused",
            by: "io",
          },
          {
            name: "a duration",
            from,
            to: { builtin: "std" },
            symbol: "time::Duration",
            expect: "allowed",
          },
        ],
      }),
    );
    const { code, stderr, stdout } = cli(repo, ["test", "--json"]);
    repo.remove("architecture.test.yaml");
    expect(code, stdout + stderr).toBe(0);
  });
});

describe("an entry that could never report", () => {
  const refusal = (profile: Profile, manifest: Readonly<Record<string, unknown>>): string => {
    const repo = createRepo({
      profile,
      files: { [FILE[profile.language as keyof typeof FILE]]: "" },
      manifest,
    });

    const { code, stderr } = cli(repo, ["check", "src"]);
    repo.dispose();
    expect(code).not.toBe(0);

    return stderr;
  };

  it.each([
    [rust, { external: ["omni_*"] }, "is not a package's name"],
    [rust, { external: ["fixture"] }, "is a crate of this repository"],
    [rust, { builtin: ["std::fs"] }, "std::fs"],
    [rust, { builtin: ["std"], symbols: ["fs::"] }, "a segment with no name in it"],
    [rust, { builtin: ["std"], symbols: ["fs**"] }, "`**` is a segment of its own"],
    [typescript, { external: ["lodash/fp"] }, "is not a package's name"],
    [typescript, { external: ["@org/*"] }, "is not a package's name"],
    [typescript, { external: ["fs"] }, 'builtin: "node:fs"'],
    [typescript, { builtin: ["fs"] }, 'Write "node:fs"'],
    [typescript, { builtin: ["node:fs"], symbols: ["fs::read"] }, "typescript"],
    [typescript, { builtin: ["node:fs"], match: "src/**" }, "no two of them"],
    [typescript, {}, "`match`, `external` and `builtin`"],
    [typescript, { external: ["a"], matchNot: "b" }, "`matchNot`"],
    [typescript, { external: ["a"], symbols: ["b"], symbolsNot: ["c"] }, "not both"],
    [typescript, { external: [] }, "external"],
  ] as const)("is refused of %j", (profile, entry, why) => {
    expect(refusal(profile, manifestOf(profile, [{ message: "m", ...entry }]))).toContain(why);
  });

  it("takes a package that nothing depends on yet", () => {
    for (const [profile, external] of [
      [rust, "omni-bus"],
      [typescript, "@org/none"],
    ] as const) {
      const manifest = manifestOf(profile, [{ message: "m", external: [external] }]);
      const repo = createRepo({ profile, files: { "src/a.txt": "" }, manifest });
      const { code, stderr } = cli(repo, ["check", "src"]);
      repo.dispose();
      expect(code, stderr).toBe(0);
    }
  });

  it("is refused at the root, which says where to write it", () => {
    const deny = [{ message: "m", external: ["lodash"] }];
    const said = refusal(typescript, manifestOf(typescript, [], { deny }));
    expect(said).toContain("the `imports.deny` of a node of `tree`");
  });
});

describe("a glob in exports.symbols", () => {
  const manifest = (symbols: ReadonlyArray<string>) =>
    manifestOf(typescript, [], {
      exports: [{ name: "lives", message: "No.", module: "src/lib/**", symbols }],
    });

  const repo = createRepo({
    files: {
      [FILE.typescript]: 'import { ALive, aLiver, Live } from "../lib/index.js";\n',
      "src/lib/index.ts":
        "export const ALive = 1;\nexport const aLiver = 1;\nexport const Live = 1;\n",
    },
    manifest: manifest(["*Live"]),
  });

  afterAll(repo.dispose);

  it("reports every name it matches", () => {
    expect(found(repo)).toEqual(["lives src/lib/index.ts#ALive", "lives src/lib/index.ts#Live"]);
  });

  it.each(["a::b", "\\*", "{a"])("is refused where no name is one: %s", (symbol) => {
    repo.writeManifest(manifest([symbol]));
    const { code, stderr } = cli(repo, ["check", "src"]);
    expect(code).not.toBe(0);
    expect(stderr).toContain('exports rule "lives"');
  });
});

describe("an end state that denies names", () => {
  const campaign = (deny: Entry) => ({
    ...manifestOf(typescript, []),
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
            endState: {
              "~/": {
                layout: "open",
                imports: { unrestricted: true, deny: [{ message: "No.", ...deny }] },
              },
            },
          },
        ],
      },
    },
  });

  const checked = (deny: Entry) => {
    const repo = createRepo({
      files: { [FILE.typescript]: 'import { readFile } from "node:fs";\n' },
      manifest: campaign(deny),
    });

    const said = cli(repo, ["check", "src"]);
    repo.dispose();

    return said;
  };

  it("holds the files of a sector to it", () => {
    const { stdout } = checked({ builtin: ["node:fs"], symbols: ["read*"] });
    expect(stdout).toContain("end-state-imports · src/a  (1 hit)");
  });

  it.each([
    [{ builtin: ["fs"] }, 'Write "node:fs"'],
    [{ builtin: ["node:fs"], symbols: ["fs::"] }, "a segment with no name in it"],
  ])("is refused where it could never report: %j", (deny, why) => {
    const { code, stderr } = checked(deny);
    expect(stderr).toContain(why);
    expect(code).not.toBe(0);
  });
});
