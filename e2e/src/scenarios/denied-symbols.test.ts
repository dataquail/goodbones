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
    { id: "path", message: "No.", builtin: ["node:path"], symbols: ["join"] },
    { id: "react", message: "No.", external: ["react"], symbolsNot: ["default", "use*"] },
    { id: "names", message: "No.", external: ["chalk"], symbolsNot: ["*"] },
    { id: "lower", message: "No.", external: ["zod"], symbolsNot: ["[a-z]*"] },
    // By `match`, as by its name.
    { id: "os", message: "No.", match: "node:os", symbols: ["cpus"] },
    { id: "dep", message: "No.", match: "node_modules/ms/**", symbols: ["parse"] },
    { id: "let", message: "No.", match: "node:url", symbolsNot: ["default"] },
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
    // A default import may carry every name of a package or a builtin, and none of a file.
    ['import path from "node:path";', ["path node:path#default"]],
    ['import { default as path } from "node:path";', ["path node:path#default"]],
    ['import { sep } from "node:path";', []],
    ['import own from "../lib/index.js";', []],
    ['import React, { useState } from "react";', []],
    ['import { lazy } from "react";', ["react react#lazy"]],
    ['import { red } from "chalk";', []],
    ['import * as chalk from "chalk";', ["names chalk#*"]],
    ['import { z } from "zod";', []],
    ['import { ZodError } from "zod";', ["lower zod#ZodError"]],
    ['import os from "node:os";', ["os node:os#default"]],
    ['import { arch } from "node:os";', []],
    ['import ms from "ms";', ["dep node_modules/ms/index.js#default"]],
    ['import url from "node:url";', []],
  ];

  const packages = {
    lodash: ["fp"],
    "lodash.get": [],
    "@org/kit": [],
    "@org/kitten": [],
    moment: [],
    react: [],
    chalk: [],
    zod: [],
    ms: [],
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
    installed.write(FILE.typescript, 'import path from "node:path";\n');
    expect(cli(installed, ["check", "src"]).stdout).toContain("import them by name");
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
    { id: "class", message: "No.", external: ["omni-class"], symbols: ["[^a-zA-W]a", "[YZ]a"] },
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
    ["use omni_class::Xa;", ["class omni-class#Xa"]],
    ["use omni_class::xa;", []],
    ["use omni_class::Qa;", []],
    // Through a `use` of the file itself, wherever the path to it starts.
    ...[
      "mod zz { use super::*; pub fn a() { Zi::now(); } }",
      "mod zz { use super::Zi; pub fn a() { Zi::now(); } }",
      "mod zz { use super::Zi as Q; pub fn a() { Q::now(); } }",
      "mod zz { pub fn a() { super::Zi::now(); } }",
      "mod zz { use super::*; mod yy { use super::*; pub fn a() { Zi::now(); } } }",
      "pub fn a() { self::Zi::now(); }",
      "pub fn a() { crate::src::a::a::Zi::now(); }",
      "pub fn a() { mod zz { use super::*; pub fn b() { Zi::now(); } } }",
      "pub fn a() { <Zi>::now(); }",
      "mod zz { use super::zt; pub fn a() { zt::SystemTime::now(); } }",
      "mod zz { use super::*; pub fn a() { zt::SystemTime::now(); } }",
      "pub fn a() { self::zt::SystemTime::now(); }",
      "pub mod zz { pub use std::time as q; }\npub fn a() { zz::q::SystemTime::now(); }",
      "pub mod zz { pub use std::time as q; }\nuse zz::*;\npub fn a() { q::SystemTime::now(); }",
    ].map((source): Case => [
      `use std::time as zt;\nuse std::time::SystemTime as Zi;\n${source}`,
      ["io std#time::SystemTime::now"],
    ]),
    ["pub fn a() { <std::time::SystemTime>::now(); }", ["io std#time::SystemTime::now"]],
    ["mod zz { pub struct Zi; }\npub fn a() { zz::Zi::now(); }", []],
    // A limit that the docs list.
    ["type T = std::time::SystemTime;\npub fn a() { T::now(); }", []],
    ["use crate::src::lib_a::zz::Open;", ["own src/lib_a.rs#zz::Open"]],
    ["use crate::src::lib_a::zz;", ["own src/lib_a.rs#zz"]],
    ["use crate::src::lib_a::zz::*;", ["own src/lib_a.rs#zz::\\*"]],
  ];

  const repo = createRepo({
    profile: rust,
    packages: { "omni-bus": [], "omni-kit": [], "omni-class": [] },
    files: {
      [FILE.rust]: "",
      "src/lib_a.rs":
        "pub struct Open;\npub struct Secret;\npub mod zz { pub struct Open; pub struct Inner; }\n",
    },
    manifest: manifestOf(rust, RULES, {
      exports: [{ name: "inner", message: "No.", module: "src/lib_a.rs", symbols: ["Inner"] }],
    }),
  });

  afterAll(repo.dispose);

  it.each(cases)("judges %s", (source, expected) => {
    repo.write(FILE.rust, `${source}\n`);
    expect(found(repo)).toEqual(expected);
  });

  it("judges an inline module as part of the name, where a flat rule judges the name alone", () => {
    repo.write(FILE.rust, "use crate::src::lib_a::zz::Inner;\n");
    expect(found(repo)).toEqual(["inner src/lib_a.rs#Inner", "own src/lib_a.rs#zz::Inner"]);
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

  // It can name nothing of the module, so there would be no way to write it that passes.
  it("does not take the declaration of a module for an import of names", () => {
    const deny = [
      { id: "not", message: "No.", match: "src/a/a/zq.rs", symbolsNot: ["Open"] },
      { id: "some", message: "No.", match: "src/a/a/zq.rs", symbols: ["Secret"] },
    ];

    const declaring = createRepo({
      profile: rust,
      files: {
        [FILE.rust]: "mod zq;\n",
        "src/a/a/zq.rs": "pub struct Open;\npub struct Secret;\n",
      },
      manifest: manifestOf(rust, deny),
    });

    // Declared where it is, and not at the root.
    const root = "pub mod src { pub mod a { pub mod a; } }\n";
    declaring.write("lib.rs", root);
    expect(found(declaring)).toEqual([]);
    declaring.write(FILE.rust, "mod zq;\nfn f() { zq::Secret::new(); }\nuse zq as q;\n");
    declaring.write("lib.rs", root);
    const said = found(declaring);
    declaring.dispose();
    expect(said).toEqual([
      "not src/a/a/zq.rs#*",
      "not src/a/a/zq.rs#Secret::new",
      "some src/a/a/zq.rs#Secret::new",
    ]);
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
          {
            name: "a name in an inline module",
            from,
            to: "src/lib_a.rs",
            symbol: "zz::Open",
            expect: "refused",
            by: "own",
          },
          {
            name: "a name that a flat rule is about, in an inline module",
            from,
            to: "src/lib_a.rs",
            symbol: "zz::Inner",
            expect: "refused",
            by: "inner",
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
    [rust, { builtin: ["std"], symbols: ["std::fs::**"] }, 'Write "fs::**"'],
    [rust, { builtin: ["std"], symbolsNot: ["std::fs"] }, 'Write "fs"'],
    [rust, { builtin: ["std"], symbols: ["crate::fs"] }, 'Write "fs"'],
    [rust, { match: "src/x.rs", symbols: ["self"] }, "leave `symbols` out"],
    [rust, { builtin: ["std"], symbols: ["fs::read()"] }, 'Write "fs::read"'],
    [rust, { builtin: ["std"], symbols: ["fs.read"] }, 'Write "fs::read"'],
    [rust, { builtin: ["std"], symbols: ["fs::[!r]*"] }, 'write "fs::[^r]*"'],
    [rust, { builtin: ["std"], symbolsNot: ["[#&]*"] }, "no name has a character"],
    [rust, { builtin: ["std"], symbols: ["r#fs::**"] }, 'Write "fs::**"'],
    [rust, { external: ["omni-bus@1"] }, 'Write "omni-bus"'],
    [typescript, { external: ["lodash@4"] }, 'Write "lodash"'],
    [typescript, { external: ["@org/kit@4"] }, 'Write "@org/kit"'],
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

describe("a name in a repository of two languages", () => {
  const scopes = [typescript.scope, rust.scope].map((scope, at) => ({
    ...scope,
    files: at === 0 ? "\\.ts$" : "\\.rs$",
  }));

  const said = (entry: Entry, only?: number): string => {
    const manifest = manifestOf(typescript, [{ message: "m", ...entry }], {
      resolve: { scopes: only === undefined ? scopes : [scopes[only]], unresolved: "off" },
    });

    const repo = createRepo({
      files: { [FILE.typescript]: "", "Cargo.toml": '[package]\nname = "a"\n', "src/lib.rs": "" },
      manifest,
    });

    const { stderr } = cli(repo, ["check", "src"]);
    repo.dispose();

    return stderr;
  };

  it.each([
    [{ builtin: ["fs"], symbols: ["readFile"] }, 'Write "node:fs"', 0],
    [{ external: ["node:fs"] }, 'builtin: "node:fs"', 0],
    [{ external: ["lodash/fp"] }, "is not a package's name", 0],
    [{ external: ["lodash/fp"] }, "is not a package's name", undefined],
    [{ builtin: ["fs"], files: "**/*.ts" }, 'Write "node:fs"', undefined],
    [{ builtin: ["std"], files: "**/*.ts" }, "Node has no builtin module `std`", undefined],
    [{ builtin: ["nope"] }, "nope", undefined],
    // TypeScript has the module, and Rust the path.
    [{ builtin: ["node:fs"], symbols: ["a::b"] }, "a typescript import names one name", undefined],
    [{ builtin: ["std"], symbols: ["std::fs"] }, 'Write "fs"', undefined],
    [
      { builtin: ["node:fs"], symbols: ["a::b"], files: "**/*.ts" },
      "a typescript import names one name",
      undefined,
    ],
  ])("is refused where no language has it: %j", (entry, why, only) => {
    expect(said(entry, only)).toContain(why);
  });

  it.each([
    { builtin: ["std"], symbols: ["fs"] },
    { builtin: ["std"], symbols: ["fs::**", "time::SystemTime::now"] },
    { builtin: ["node:fs"], symbols: ["readFile"] },
    { external: ["fs"] },
    { match: "src/a/**", symbols: ["self"] },
    // In whatever order the files are named.
    ...[
      ["a/b.ts", "a/mod.rs"] as const,
      ["**/b.ts", "**/mod.rs"] as const,
      ["**/*.test.ts", "**/*_test.rs"] as const,
    ].flatMap(([one, other]) =>
      [
        [one, other],
        [other, one],
      ].flatMap((files) => [
        { files, builtin: ["std"], symbols: ["fs::**"] },
        { files, builtin: ["node:fs"], symbols: ["readFile"] },
        { files, external: ["omni-bus"], symbols: ["a::b"] },
        { files, match: "src/a/**", symbols: ["a::b"] },
      ]),
    ),
  ])("is legal where one of them has it: %j", (entry) => {
    expect(said(entry)).toBe("");
  });
});

describe("a name under a scope that takes some of a node's files", () => {
  it.each(["^src/", "^src/a/.*\\.ts$", "^(lib|src)/", "\\.tsx?$", "^src/[^/]+/[^/]+\\.ts$"])(
    "is refused where no import has it: %s",
    (files) => {
      const repo = createRepo({
        files: { [FILE.typescript]: "" },
        manifest: manifestOf(typescript, [{ message: "m", builtin: ["fs"] }], {
          resolve: { scopes: [{ ...typescript.scope, files }], unresolved: "off" },
        }),
      });

      const { stderr } = cli(repo, ["check", "src"]);
      repo.dispose();
      expect(stderr).toContain('Write "node:fs"');
    },
  );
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

  it.each([
    [
      ["*", "Secret"],
      ["named", "namespace"],
    ],
    [["*", "Secret"], undefined],
    [
      ["Secret", "*"],
      ["namespace", "default"],
    ],
    [["*"], ["named", "namespace"]],
    [["[A-Z]*"], undefined],
    [["Secret"], ["default", "named"]],
  ])("loads where one of its names can be one: %j as %j", (symbols, kinds) => {
    const rule = { name: "lives", message: "No.", module: "src/lib/**", symbols, kinds };
    repo.writeManifest(manifestOf(typescript, [], { exports: [rule] }));
    expect(cli(repo, ["check", "src", "--json"]).stderr).not.toContain("ConfigInvalid");
    expect(found(repo)).toBeInstanceOf(Array);
  });

  it.each(["a::b", "\\*", "{a", "*", "[!A-Z]*", "a[#&]"])(
    "is refused where no name is one: %s",
    (symbol) => {
      repo.writeManifest(manifest([symbol]));
      const { code, stderr } = cli(repo, ["check", "src"]);
      expect(code).not.toBe(0);
      expect(stderr).toContain('exports rule "lives"');
    },
  );
});

describe("an exports rule about a namespace or a default import", () => {
  it.each([
    ["*e*", ["namespace"]],
    ["*e_*", ["default"]],
    ["*e_*", ["namespace", "default"]],
  ])("is refused where %s takes neither: %j", (symbol, kinds) => {
    const rule = { name: "dead", message: "No.", module: "src/lib/**", symbols: [symbol], kinds };

    const repo = createRepo({
      files: { [FILE.typescript]: "" },
      manifest: manifestOf(typescript, [], { exports: [rule] }),
    });

    const { stderr } = cli(repo, ["check", "src"]);
    repo.dispose();
    expect(stderr).toContain("Leave `symbols` out, or add `named` to `kinds`");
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

  const checked = (deny: Entry, files = typescript.scope.files) => {
    const repo = createRepo({
      files: { [FILE.typescript]: 'import { readFile } from "node:fs";\n' },
      manifest: {
        ...campaign(deny),
        resolve: { scopes: [{ ...typescript.scope, files }], unresolved: "off" },
      },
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
    [{ builtin: ["node:fs"], symbols: ["fs::read"] }, "a typescript import names one name"],
  ])("is refused where it could never report: %j", (deny, why) => {
    for (const files of [typescript.scope.files, "\\.ts$"]) {
      const { code, stderr } = checked(deny, files);
      expect(stderr).toContain(why);
      expect(code).not.toBe(0);
    }
  });
});
