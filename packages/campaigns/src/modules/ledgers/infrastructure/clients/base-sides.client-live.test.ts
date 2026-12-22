import { execFileSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { describe, expect, it, onTestFinished } from "vitest";

import { makeBaseSidesClientLive } from "./base-sides.client-live.js";
import { gitEnv } from "./git.client-live.js";

const scratch = (): string => {
  const root = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-base-sides-")));
  onTestFinished(() => {
    rmSync(root, { recursive: true, force: true });
  });

  return root;
};

const side = [{ id: "tidy", sectors: { a: { x: 1 } }, hits: [] }];

describe("makeBaseSidesClientLive", () => {
  it("keeps a side by commit under node_modules/.cache/goodbones/", () => {
    const root = scratch();
    mkdirSync(path.join(root, "node_modules"));
    const client = makeBaseSidesClientLive(root);

    expect(client.read("abc")).toBeNull();
    client.write("abc", side);

    expect(client.read("abc")).toEqual(side);
    expect(existsSync(path.join(root, "node_modules/.cache/goodbones/base-2-abc.json"))).toBe(true);
  });

  it("reads no side a release before #244 kept", () => {
    const root = scratch();
    mkdirSync(path.join(root, "node_modules/.cache/goodbones"), { recursive: true });
    writeFileSync(
      path.join(root, "node_modules/.cache/goodbones/base-abc.json"),
      JSON.stringify(side),
    );

    expect(makeBaseSidesClientLive(root).read("abc")).toBeNull();

    // And it is removed once a side of this generation is written beside it.
    writeFileSync(
      path.join(root, "node_modules/.cache/goodbones/base-0123456789abcdef-abc.json"),
      "",
    );
    writeFileSync(path.join(root, "node_modules/.cache/goodbones/other.json"), "");
    makeBaseSidesClientLive(root).write("def", side);
    expect(readdirSync(path.join(root, "node_modules/.cache/goodbones")).sort()).toEqual([
      "base-2-def.json",
      "other.json",
    ]);
  });

  it("keeps nothing in a repository with no node_modules", () => {
    const root = scratch();
    const client = makeBaseSidesClientLive(root);
    client.write("abc", side);

    expect(client.read("abc")).toBeNull();
  });

  it("reads an unreadable cache as none", () => {
    const root = scratch();
    mkdirSync(path.join(root, "node_modules/.cache/goodbones"), { recursive: true });
    writeFileSync(path.join(root, "node_modules/.cache/goodbones/base-2-abc.json"), "{ not json");

    expect(makeBaseSidesClientLive(root).read("abc")).toBeNull();
  });

  it("keeps a side for each folder of a repository, wherever it is checked out", () => {
    const [top, moved] = [scratch(), scratch()];
    const modules = path.join(top, "node_modules");
    mkdirSync(modules);

    for (const root of [top, moved]) {
      execFileSync("git", ["init", "-q"], { cwd: root, env: gitEnv(), stdio: "ignore" });

      for (const name of ["app", "web"]) {
        mkdirSync(path.join(root, name));
        symlinkSync(modules, path.join(root, name, "node_modules"), "dir");
      }
    }

    makeBaseSidesClientLive(path.join(top, "app")).write("abc", side);

    expect(makeBaseSidesClientLive(path.join(top, "app")).read("abc")).toEqual(side);
    expect(makeBaseSidesClientLive(path.join(moved, "app")).read("abc")).toEqual(side);
    expect(makeBaseSidesClientLive(path.join(top, "web")).read("abc")).toBeNull();
    expect(makeBaseSidesClientLive(top).read("abc")).toBeNull();
    // Nor is a side kept before the name held the folder read below the top.
    makeBaseSidesClientLive(top).write("def", side);
    expect(existsSync(path.join(modules, ".cache/goodbones/base-2-def.json"))).toBe(true);
    expect(makeBaseSidesClientLive(path.join(top, "app")).read("def")).toBeNull();
  });

  it("keeps a side in the nearest node_modules above, and in none outside the repository", () => {
    const outside = scratch();
    const top = path.join(outside, "repo");
    const app = path.join(top, "group/app");
    const cache = ".cache/goodbones";
    mkdirSync(app, { recursive: true });
    mkdirSync(path.join(outside, "node_modules"));
    execFileSync("git", ["init", "-q"], { cwd: top, env: gitEnv(), stdio: "ignore" });

    makeBaseSidesClientLive(app).write("abc", side);
    expect(readdirSync(path.join(outside, "node_modules"))).toEqual([]);

    // A link above may lead out of the repository.
    symlinkSync(path.join(outside, "node_modules"), path.join(top, "group/node_modules"), "dir");
    mkdirSync(path.join(top, "node_modules"));
    makeBaseSidesClientLive(app).write("abc", side);
    expect(readdirSync(path.join(outside, "node_modules"))).toEqual([]);
    expect(readdirSync(path.join(top, "node_modules", cache))).toHaveLength(1);
    expect(makeBaseSidesClientLive(app).read("abc")).toEqual(side);
    expect(makeBaseSidesClientLive(top).read("abc")).toBeNull();

    mkdirSync(path.join(app, "node_modules"));
    makeBaseSidesClientLive(app).write("def", side);
    expect(readdirSync(path.join(app, "node_modules", cache))).toHaveLength(1);
  });

  it("keeps nothing where it cannot write, and leaves no draft behind", () => {
    const root = scratch();
    const modules = path.join(root, "node_modules");
    mkdirSync(modules);
    chmodSync(modules, 0o555);
    const client = makeBaseSidesClientLive(root);
    client.write("abc", side);
    chmodSync(modules, 0o755);

    // A folder is in the side's place, so it fails once the draft is written.
    const cache = path.join(modules, ".cache/goodbones");
    mkdirSync(path.join(cache, "base-2-def.json"), { recursive: true });
    client.write("def", side);

    expect(client.read("def")).toBeNull();
    expect(readdirSync(cache).filter((name) => name !== "base-2-abc.json")).toEqual([
      "base-2-def.json",
    ]);
  });
});
