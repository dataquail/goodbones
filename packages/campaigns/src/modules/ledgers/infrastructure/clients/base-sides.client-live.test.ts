import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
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
    expect(existsSync(path.join(root, "node_modules/.cache/goodbones/base-abc.json"))).toBe(true);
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
    writeFileSync(path.join(root, "node_modules/.cache/goodbones/base-abc.json"), "{ not json");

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
    expect(existsSync(path.join(modules, ".cache/goodbones/base-def.json"))).toBe(true);
    expect(makeBaseSidesClientLive(path.join(top, "app")).read("def")).toBeNull();
  });
});
