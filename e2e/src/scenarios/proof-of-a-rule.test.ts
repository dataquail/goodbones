import { execFileSync } from "node:child_process";

import { describe, expect, it } from "vitest";

import { type CheckJson, cli } from "../cli.js";
import { rust, typescript } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A rule that can report has to load. An entry of an end state is proved over a
// sector that its perimeter could have, whatever sectors there are, so that its
// `except` may excuse some, and an entry with a list of names is proved by any.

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

const git = (repo: Repo, ...args: ReadonlyArray<string>): string =>
  execFileSync("git", args, {
    cwd: repo.root,
    encoding: "utf8",
    env: {
      ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_"))),
      GIT_AUTHOR_NAME: "t",
      GIT_AUTHOR_EMAIL: "t@example.com",
      GIT_COMMITTER_NAME: "t",
      GIT_COMMITTER_EMAIL: "t@example.com",
    },
  });

const resolve = { scopes: [typescript.scope], unresolved: "off" };

describe("an end state that excuses a sector", () => {
  const files = {
    "src/a/x.ts": "export default 1;\nlog();\n",
    "src/b/x.ts": "export default 1;\nlog();\n",
    "src/c/x.ts": "export const c = 1;\n",
  };

  const manifestOf = (
    rules: Record<string, unknown>,
    scopes: ReadonlyArray<Record<string, unknown>> = [typescript.scope],
    perimeter: unknown = { glob: "src/*/" },
  ) => ({
    resolve: { scopes, unresolved: "off" },
    tree: {},
    campaigns: {
      move: {
        title: "Move",
        scope: "src/**",
        perimeter,
        objectives: {},
        phases: [{ id: "end", intent: "Moved.", endState: { "~/": { layout: "open", ...rules } } }],
      },
    },
  });

  const over = (
    rules: Record<string, unknown>,
    some: Record<string, string> = files,
    scopes?: ReadonlyArray<Record<string, unknown>>,
    perimeter?: unknown,
  ) => reported(manifestOf(rules, scopes, perimeter), some);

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

  it.each(Object.entries(entries))(
    "is refused where it leaves nothing of any sector: %s",
    (family, entry) => {
      for (const except of ["src/**", "src/*/**", ["src/[a-m]*/**", "src/[^a-m]*/**"]]) {
        const { code, stderr } = over({ [family]: [{ message: "m", ...entry, except }] });

        expect(stderr).toContain("It is so in every sector that the perimeter could have.");
        expect(code).toBe(1);
      }
    },
  );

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

  // The sector that each leaves is one of a name that few folders have.
  it.each([
    ["src/?/", "src/z/**", "src/a"],
    ["src/feat-?/", "src/feat-z/**", "src/feat-a"],
    ["src/feat-?/", "src/feat-[a-zA-Z0-9]/**", "src/feat-é"],
    ["src/*/", "src/[a-zA-Z0-9]*/**", "src/(grp)"],
    ["src/*/", "src/[a-z0-9A-Z]*/**", "src/@x"],
    ["src/*/", "src/[^_]*/**", "src/_p"],
    ["src/*/", "src/[^n]*/**", "src/new-x"],
    ["src/*/", ["src/[^n]*/**", "src/n[^e]*/**"], "src/new-x"],
    ["src/*/", ["src/[a-z]*/**", "src/[A-Z0-9]*/**"], "src/_b"],
    ["src/*/", "src/[!-~]*/**", "src/été"],
    ["src/*/", ["src/?/**", "src/*[a-z]/**"], "src/ab1"],
    ["src/*/", "src/??*/**", "src/q"],
    ["src/[abc]/", ["src/a/**", "src/b/**"], "src/c"],
    ["src/*/*/", "src/*/[^(]*/**", "src/a/(x)"],
    ["src/*/*/", ["src/[^a]*/**", "src/*/[^(]*/**"], "src/a/(x)"],
    ["src/*/", "src/*/[^(]*/**", "src/a/(x)"],
    ["file", "src/[^_]*/**", "src/_p"],
    ["src/*/", "src/*/??*/**", "src/a/y"],
    ["src/n*/", "src/??*/**", "src/n"],
  ])("loads over %j without %j, and judges %s", (perimeter, except, sector) => {
    const { found, stderr } = over(
      { surface: [{ message: "m", kinds: ["default"], except }] },
      { [`${sector}/x.ts`]: "export default 1;\n" },
      undefined,
      perimeter === "file" ? perimeter : { glob: perimeter },
    );

    expect(found, stderr).toEqual([`${sector}/x.ts default`]);
  });

  it.each([
    ["src/?/", "src/?/**"],
    ["src/*/", ["src/[a-z]*/**", "src/[^a-z]*/**"]],
    ["src/*/", ["src/?/**", "src/??*/**"]],
    ["src/[abc]/", ["src/a/**", "src/[bc]/**"]],
    ["src/*/*/", ["src/a/**", "src/[^a]*/**", "src/a?*/**"]],
  ])("is refused over %j without %j, which is each name", (glob, except) => {
    const { stderr } = over({ surface: [{ message: "m", except }] }, files, undefined, { glob });

    expect(stderr).toContain("It is so in every sector that the perimeter could have.");
  });

  it("does not prove the names again in a sector, where a capture has another value", () => {
    const entry = {
      message: "m",
      match: "{m}*",
      matchNot: "al*",
      count: { max: 1 },
    };

    for (const except of [["~/alpha/**"], ["src/a/**", "~/alpha/**"]]) {
      const { found, stderr } = over(
        { children: { "{m}/": { layout: "open", surface: [{ ...entry, except }] } } },
        {
          "src/a/one/x.ts": "export const onex = 1, oney = 1;\n",
          "src/b/one/x.ts": "export const onex = 1, oney = 1;\n",
        },
      );

      expect(stderr).not.toContain("does not lower");
      expect(found).toContain("src/b/one/x.ts null");
    }
  });

  it("is not asked for where no perimeter is stated, since nothing is judged there", () => {
    const manifest = manifestOf({ surface: [{ message: "m", except: "src/a/**" }] });
    const { perimeter: _, ...move } = manifest.campaigns.move;

    const { code, stderr } = reported({ ...manifest, campaigns: { move } }, files);

    expect(code, stderr).toBe(0);
  });

  it("is refused where it excuses each sector that the perimeter lists", () => {
    const at = (except: ReadonlyArray<string>) =>
      over({ surface: [{ message: "m", kinds: ["default"], except }] }, files, undefined, {
        glob: ["src/a/", "src/b/"],
      });

    expect(at(["src/a/**"]).found).toEqual(["src/b/x.ts default"]);
    expect(at(["src/a/**", "src/b/**"]).stderr).toContain("could not be shown to report");
  });

  it("is proved over the scope where the perimeter has no glob", () => {
    const at = (except: string) =>
      over({ surface: [{ message: "m", kinds: ["default"], except }] }, files, undefined, "file");

    expect(at("src/a/**").found).toEqual(["src/b/x.ts default"]);
    expect(at("src/**").stderr).toContain("could not be shown to report");
  });

  const excusing = (except: unknown) =>
    manifestOf({ surface: [{ message: "m", kinds: ["default"], except }] });

  it("does not turn on the sectors that there are", () => {
    const each = ["src/a/**", "src/b/", "src/c/**"];

    expect(reported(excusing(each), files)).toMatchObject({ code: 0, found: [] });

    const next = reported(excusing(each), { ...files, "src/d/x.ts": "export default 1;\n" });

    expect(next.found, next.stderr).toEqual(["src/d/x.ts default"]);
  });

  it("does not turn on the roots of the run", () => {
    const repo = createRepo({
      files: { "tsconfig.json": "{}", ...files },
      manifest: excusing("src/a/**"),
    });

    const excused = cli(repo, ["check", "src/a", "--json"]);
    const other = cli(repo, ["check", "src/b", "--json"]);
    const cleared = cli(repo, ["objectives", "clear", "src/a"]);
    repo.dispose();

    expect(excused.code, excused.stderr).toBe(0);
    expect((JSON.parse(other.stdout) as CheckJson).violations).toHaveLength(1);
    expect(cleared.code, cleared.stderr).toBe(0);
  });

  it("does not turn on the sectors of the base commit", () => {
    const { "src/b/x.ts": _, "src/c/x.ts": added, ...base } = files;

    const repo = createRepo({
      files: { "tsconfig.json": "{}", ...base },
      manifest: excusing("src/a/**"),
    });

    git(repo, "init", "-q", "-b", "main");
    git(repo, "add", "-A");
    git(repo, "commit", "-qm", "base");
    repo.write("src/c/x.ts", added);

    const status = cli(repo, ["campaigns", "status", "--changed", "--base", "main", "src"]);
    repo.dispose();

    expect(status.code, status.stderr).toBe(0);
  });

  it("does not stop when the last sector that it judges goes", () => {
    const repo = createRepo({
      files: { "tsconfig.json": "{}", ...files },
      manifest: excusing("src/a/**"),
    });

    const kept = cli(repo, ["objectives", "clear", "src"]);

    repo.remove("src/b/x.ts");
    repo.remove("src/c/x.ts");
    const stale = cli(repo, ["check", "src", "--json"]);
    const cleared = cli(repo, ["objectives", "clear", "src"]);
    const after = cli(repo, ["check", "src", "--json"]);
    repo.dispose();

    expect(kept.code, kept.stderr).toBe(0);
    expect(JSON.parse(stale.stdout)).toMatchObject({ ok: false });
    expect(stale.stderr).not.toContain("does not lower");
    expect(cleared.code, cleared.stderr).toBe(0);
    expect(after.code, after.stderr).toBe(0);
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

  it.each([
    { match: "*", matchNot: [], count: { max: 1 } },
    { matchNot: [], count: { max: 1 } },
    { match: "*", allow: ["get", "f*"], matchNot: [] },
    { match: ["get", "*"], matchNot: ["get"], count: { max: 1 } },
    { match: ["get", "*o*"], matchNot: "z*", count: { max: 1 } },
    { match: "*", matchNot: ["default", "zz*", "[^a-z]*"], count: { max: 1 } },
    { match: "*", matchNot: "*[0-9]*", count: { max: 1 } },
  ])("is so with an empty list, and where the likeliest names are left out: %j", (entry) => {
    const { found, stderr } = reported(
      { resolve, tree: { "src/": { layout: "open", surface: [{ message: "m", ...entry }] } } },
      { "src/a.ts": "export const get = 1, foo = 1, goo = 1;\n" },
    );

    expect(stderr).toContain("architecture violations");
    expect(found).not.toEqual([]);
  });

  it("is so for a namespace that has a name", () => {
    const entry = {
      message: "m",
      kinds: ["default", "namespace"],
      match: "get*",
      count: { max: 0 },
    };

    const { found, stderr } = reported(
      { resolve, tree: { "src/": { layout: "open", surface: [entry] } } },
      { "src/a.ts": 'export * as get1 from "./b";\n', "src/b.ts": source },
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
