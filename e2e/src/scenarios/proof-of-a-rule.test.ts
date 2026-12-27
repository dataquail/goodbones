import { describe, expect, it } from "vitest";

import { type CheckJson, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// A rule that can report has to load. An entry of an end state is proved over its
// sectors as a whole, so that its `except` may excuse one, and an entry with a list
// of names is proved by any of them.

const reported = (
  manifest: Record<string, unknown>,
  files: Record<string, string>,
): { code: number; found: ReadonlyArray<string>; stderr: string } => {
  const repo = createRepo({ files: { "tsconfig.json": "{}", ...files }, manifest });
  const { code, stderr, stdout } = cli(repo, ["check", "src", "--json"]);
  repo.dispose();

  const found = stdout.startsWith("{")
    ? (JSON.parse(stdout) as CheckJson).violations.map((one) => `${one.file} ${one.subject}`)
    : [];

  return { code, found: found.sort(), stderr };
};

const resolve = { scopes: [typescript.scope], unresolved: "off" };

describe("an end state that excuses a sector", () => {
  const files = {
    "src/a/x.ts": "export default 1;\nlog();\n",
    "src/b/x.ts": "export default 1;\nlog();\n",
    "src/c/x.ts": "export const c = 1;\n",
  };

  const over = (
    rules: Record<string, unknown>,
    some: Record<string, string> = files,
    scopes: ReadonlyArray<Record<string, unknown>> = [typescript.scope],
  ) =>
    reported(
      {
        resolve: { scopes, unresolved: "off" },
        tree: {},
        campaigns: {
          move: {
            title: "Move",
            scope: "src/**",
            perimeter: { glob: "src/*/" },
            objectives: {},
            phases: [
              { id: "end", intent: "Moved.", endState: { "~/": { layout: "open", ...rules } } },
            ],
          },
        },
      },
      some,
    );

  const entries = {
    surface: { kinds: ["default"] },
    members: { subject: "calls", match: "log" },
    requires: { files: "*.ts", paths: ["{dir}/index.ts"] },
    lines: { files: "x.ts", max: 1 },
  };

  it.each(Object.entries(entries))("judges the others: %s", (family, entry) => {
    const { code, found, stderr } = over({
      [family]: [{ message: "m", ...entry, except: ["src/a/**", "src/c/**"] }],
    });

    expect(code, stderr).toBe(1);
    expect(found.map((one) => one.split(" ")[0])).toEqual(["src/b/x.ts"]);
  });

  it.each(Object.entries(entries))("is refused where it excuses each: %s", (family, entry) => {
    for (const except of ["src/**", ["src/a/**", "src/b/", "src/c/x.ts", "src/c/**"]]) {
      const { code, stderr } = over({ [family]: [{ message: "m", ...entry, except }] });

      expect(stderr).toContain("It is so in every sector.");
      expect(code).toBe(1);
    }
  });

  it("is proved by a denial of files too", () => {
    const deny = { message: "m", match: "src/c/**", files: "x.ts", except: "src/a/**" };
    const imports = { message: "m", unrestricted: true, deny: [deny] };
    const source = 'import "../c/x";\n';

    const { found, stderr } = over(
      { imports },
      { ...files, "src/a/x.ts": source, "src/b/x.ts": source },
    );

    expect(found, stderr).toEqual(["src/b/x.ts src/c/x.ts"]);
  });

  it("is proved glob by glob, each in some sector", () => {
    const entry = {
      message: "m",
      max: 1,
      files: ["x.ts", "y/*.ts"],
      except: ["src/a/x.ts", "src/b/y/**"],
    };

    const { found, stderr } = over(
      { lines: [entry] },
      { ...files, "src/a/y/z.ts": "1;\n2;\n", "src/b/y/z.ts": "1;\n2;\n" },
    );

    expect(
      found.map((one) => one.split(" ")[0]),
      stderr,
    ).toEqual(["src/a/y/z.ts", "src/b/x.ts"]);
  });

  it("loads when a sector that it excuses appears", () => {
    const entry = { message: "m", kinds: ["default"], except: "src/a/**" };
    const { "src/a/x.ts": later, ...before } = files;

    for (const some of [before, { ...before, "src/a/x.ts": later }]) {
      const { found, stderr } = over({ surface: [entry] }, some);

      expect(found, stderr).toEqual(["src/b/x.ts default"]);
    }
  });

  it("does not ask the language of a sector it excuses", () => {
    const entry = { message: "m", kinds: ["default"], except: "src/a/**" };

    const { found, stderr } = over(
      { surface: [entry] },
      {
        "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
        "src/lib.rs": "mod a;\n",
        "src/a/mod.rs": "pub fn a() {}\n",
        "src/b/x.ts": files["src/b/x.ts"],
      },
      [{ ...typescript.scope, files: "\\.ts$" }, rust.scope],
    );

    expect(found, stderr).toEqual(["src/b/x.ts default"]);
  });
});

describe("a list of names that begins with a whole one", () => {
  const source = [
    "export const get = 1, find = 1, findOne = 1;",
    "export class One {}",
    "export class Two {}",
    "get(); log();",
    "",
  ].join("\n");

  it.each([
    ["members", { subject: "calls", match: ["get", "*"], matchNot: ["get"] }, ["log"]],
    ["members", { subject: "calls", match: ["get", "l*"], allow: ["get"] }, ["log"]],
    ["members", { subject: "calls", match: ["get", "log"], matchNot: "get" }, ["log"]],
    ["surface", { match: ["get", "find*"], matchNot: ["get"] }, ["find", "findOne"]],
    ["surface", { match: ["find", "find*"], allow: ["find"] }, ["findOne"]],
    ["surface", { match: ["One", "[A-Z]*"], count: { max: 1 } }, ["null"]],
  ])("is proved by another of them: %s %j", (family, entry, subjects) => {
    const node = { layout: "open", [family]: [{ message: "m", ...entry }] };

    const { found, stderr } = reported({ resolve, tree: { "src/": node } }, { "src/a.ts": source });

    expect(found, stderr).toEqual(subjects.map((one) => `src/a.ts ${one}`));
  });

  it.each([
    { kinds: ["default", "named"], matchNot: "*o*", count: { max: 0 } },
    { kinds: ["default", "named"], matchNot: "*o*", count: { max: 1 } },
    { kinds: ["default", "namespace", "named"], matchNot: "[^a-z]*", count: { max: 1 } },
    { kinds: ["default", "named"], match: "z*", count: { max: 0 } },
  ])("is so where the first kind, or the usual name, does not do: %j", (entry) => {
    const { found, stderr } = reported(
      { resolve, tree: { "src/": { layout: "open", surface: [{ message: "m", ...entry }] } } },
      { "src/a.ts": "export default 1;\nexport const zz = 1;\n" },
    );

    expect(found, stderr).toEqual(["src/a.ts null"]);
  });

  it("is so for the names of an `exports` rule", () => {
    const rule = { name: "e", message: "m", module: "src/a.ts", symbols: ["zz", "find*"] };

    const { found, stderr } = reported(
      { resolve, tree: {}, exports: [rule] },
      { "src/a.ts": source, "src/b.ts": 'import { findOne } from "./a";\nfindOne;\n' },
    );

    expect(found, stderr).toEqual(["src/b.ts src/a.ts#findOne"]);
  });

  it.each([
    ["surface", { items: ["function"], match: ["ab", "*"], matchNot: "ab" }, "cd"],
    ["surface", { items: ["function"], match: ["ab", "c*"], allow: "ab" }, "cd"],
    ["surface", { items: ["function"], match: ["ab", "*"], count: { max: 1 } }, "null"],
    ["members", { subject: "calls", kinds: ["function"], match: ["ab", "*"], allow: "ab" }, "cd"],
  ])("is so for what a kind narrows: %s %j", (family, entry, subject) => {
    const node = { layout: "open", [family]: [{ message: "m", ...entry }] };

    const { found, stderr } = reported(
      { resolve: { scopes: [rust.scope], unresolved: "off" }, tree: { "src/": node } },
      {
        "Cargo.toml": '[package]\nname = "a"\nversion = "0.0.0"\nedition = "2024"\n',
        "src/lib.rs": "fn ab() { cd() }\nfn cd() { ab() }\n",
      },
    );

    expect(found, stderr).toEqual([`src/lib.rs ${subject}`]);
  });

  it("is refused where each of them is left out", () => {
    const entry = { message: "m", match: ["get", "find"], matchNot: ["get", "find"] };

    const { code, stderr } = reported(
      { resolve, tree: { "src/": { layout: "open", surface: [entry] } } },
      { "src/a.ts": source },
    );

    expect(stderr).toContain("do not report their own probe");
    expect(code).toBe(1);
  });
});
