import { mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { cli, ROOT } from "../cli.js";

// What the bin says of itself needs no repository: each run here is in an
// empty folder, where every verb but `init` and `infer` has nothing to read.

const VERBS = [
  "check",
  "test",
  "conformance",
  "baseline",
  "campaigns",
  "objectives",
  "coverage",
  "explain",
  "facts",
  "init",
  "infer",
  "migrate",
  "browse",
];

const VERSION = /^\[workspace\.package\]\nversion = "([^"]+)"$/m.exec(
  readFileSync(path.join(ROOT, "Cargo.toml"), "utf8"),
)?.[1];

let empty: { readonly root: string };

beforeAll(() => {
  empty = { root: realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-e2e-"))) };
});

afterAll(() => {
  rmSync(empty.root, { recursive: true, force: true });
});

describe("version and help", () => {
  it("prints the workspace's version", () => {
    expect(VERSION).toMatch(/^\d+\.\d+\.\d+/);
    expect(cli(empty, ["--version"])).toEqual({
      code: 0,
      stdout: `goodbones ${String(VERSION)}\n`,
      stderr: "",
    });
  });

  it("lists every verb, one line each", () => {
    const help = cli(empty, ["--help"]);

    expect(help.code).toBe(0);
    expect(help.stderr).toBe("");

    const listed = help.stdout
      .split("\n")
      .map((line) => /^ {2}([a-z]+) {2,}\S/.exec(line)?.[1])
      .filter((verb) => verb !== undefined);

    expect(listed).toEqual(VERBS);
  });

  it.each(VERBS)("%s --help prints its usage and runs nothing", (verb) => {
    const help = cli(empty, [verb, "--help"]);

    expect(help.code).toBe(0);
    expect(help.stderr).toBe("");
    expect(help.stdout).toContain(`\n  goodbones ${verb}`);
    expect(readdirSync(empty.root)).toEqual([]);
  });

  it.each(["", "--help"])("names the verbs it knows for one it does not (%s)", (flag) => {
    const refused = cli(empty, ["frobnicate", ...(flag === "" ? [] : [flag])]);

    expect(refused.code).toBe(1);
    expect(refused.stdout).toBe("");
    expect(refused.stderr).toContain('unknown command "frobnicate"');

    for (const verb of VERBS) expect(refused.stderr).toContain(verb);
  });
});
