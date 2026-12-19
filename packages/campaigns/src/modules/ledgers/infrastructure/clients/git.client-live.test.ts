import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { describe, expect, it, onTestFinished, vi } from "vitest";

import { gitEnv, makeGitClientLive } from "./git.client-live.js";

// A repository of one commit: `a.txt` and a ledger under a folder. Built
// with git's ambient variables stripped, as the client runs it: under a
// pre-commit hook GIT_DIR and GIT_INDEX_FILE point at the repository being
// committed, and would win over `cwd`.
const folder = (prefix: string): string => {
  const at = realpathSync(mkdtempSync(path.join(tmpdir(), prefix)));
  onTestFinished(() => {
    rmSync(at, { recursive: true, force: true });
  });

  return at;
};

const gitIn =
  (root: string) =>
  (...args: ReadonlyArray<string>): string =>
    execFileSync("git", args, {
      cwd: root,
      encoding: "utf8",
      env: gitEnv(),
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();

const repository = (): string => {
  const root = folder("goodbones-git-");
  const git = gitIn(root);

  git("init", "-q");
  git("config", "user.email", "a@example.com");
  git("config", "user.name", "A");
  git("config", "commit.gpgsign", "false");
  writeFileSync(path.join(root, "a.txt"), "one\ntwo\n");
  mkdirSync(path.join(root, "ledgers"));
  writeFileSync(path.join(root, "ledgers/x.json"), "{}\n");
  git("add", ".");
  git("commit", "-q", "-m", "first");

  return root;
};

describe("makeGitClientLive", () => {
  it("reads the working tree's diff against HEAD, untracked files added whole", () => {
    const root = repository();
    writeFileSync(path.join(root, "a.txt"), "one\nTWO\n");
    writeFileSync(path.join(root, "b.txt"), "new\n");
    const diff = makeGitClientLive(root).diff(null);

    expect(diff.base).toBeNull();
    expect(diff.touched.get("a.txt")).toEqual([{ start: 2, end: 2 }]);
    expect(diff.added).toEqual(["b.txt"]);
  });

  it("reads a file, a commit and the log as they were", () => {
    const root = repository();
    const git = makeGitClientLive(root);

    expect(git.textAt("HEAD", "a.txt")).toBe("one\ntwo\n");
    expect(git.textAt("HEAD", "absent.txt")).toBeNull();
    expect(git.commitOf("HEAD")).toMatch(/^[0-9a-f]{40}$/);
    expect(git.commitsTouching(["ledgers"], null).map((one) => [one.subject, one.files])).toEqual([
      ["first", ["ledgers/x.json"]],
    ]);
    expect(() => git.commitOf("no-such-ref")).toThrow();
    // Where the fake must answer alike: an unknown ref reads no file, and a
    // log since one is refused.
    expect(git.textAt("no-such-ref", "a.txt")).toBeNull();
    expect(() => git.commitsTouching(["ledgers"], "no-such-ref")).toThrow();
  });

  it("reads the tree at a ref as a file system", () => {
    const root = repository();
    const tree = makeGitClientLive(root).fileSystemAt("HEAD");

    expect(tree.list("ledgers")).toEqual(["x.json"]);
    expect(tree.list("absent")).toEqual([]);
    expect(tree.exists("ledgers/x.json")).toBe(true);
    expect(tree.exists("ledgers/y.json")).toBe(false);
    expect(tree.readText("ledgers/x.json")).toBe("{}\n");
  });

  it("materializes the tree at a ref, and disposes of it", () => {
    const root = repository();
    const tree = makeGitClientLive(root).materializeTree("HEAD");

    expect(execFileSync("cat", [path.join(tree.root, "a.txt")], { encoding: "utf8" })).toBe(
      "one\ntwo\n",
    );
    tree.dispose();
    expect(() => execFileSync("ls", [tree.root], { stdio: "ignore" })).toThrow();
  });

  it("runs nothing a branch's name holds", () => {
    const root = repository();

    for (const branch of ["x$(touch${IFS}PROBE)", "y`touch${IFS}PROBE`", "z;touch${IFS}PROBE"]) {
      gitIn(root)("branch", branch);
      const git = makeGitClientLive(root);
      const tree = git.materializeTree(branch);

      expect(readFileSync(path.join(tree.root, "a.txt"), "utf8")).toBe("one\ntwo\n");
      tree.dispose();
      expect(git.diff(branch)).toMatchObject({ base: branch, added: [], deleted: [] });
      expect(git.commitsTouching(["ledgers"], branch)).toEqual([]);
      expect(existsSync(path.join(root, "PROBE")), branch).toBe(false);
    }
  });

  it("refuses what names no commit, an option included, wherever it takes a ref", () => {
    const root = repository();
    const git = makeGitClientLive(root);

    for (const ref of [
      "",
      "-R",
      "--output=PROBE",
      "no-such-ref",
      "a.txt",
      "HEAD:a.txt",
      "HEAD^{tree}",
      "HEAD...HEAD",
      "^HEAD",
    ]) {
      const refused = `"${ref}" names no commit here`;

      expect(() => git.commitOf(ref)).toThrow(refused);
      expect(() => git.diff(ref)).toThrow(refused);
      expect(() => git.materializeTree(ref)).toThrow(refused);
      expect(() => git.commitsTouching(["ledgers"], ref)).toThrow(refused);
    }

    expect(readdirSync(root).sort()).toEqual([".git", "a.txt", "ledgers"]);
  });

  it("answers for the commit of a tag, and of a branch named as a file is", () => {
    const root = repository();
    const git = makeGitClientLive(root);
    const head = git.commitOf("HEAD");
    gitIn(root)("tag", "-a", "v1", "-m", "v1");
    gitIn(root)("branch", "a.txt");

    expect(git.commitOf("v1")).toBe(head);
    expect(git.commitOf("a.txt")).toBe(head);
    expect(git.diff("a.txt").touched.size).toBe(0);
  });

  it("says which program failed to materialize a tree, and leaves nothing behind", () => {
    const root = repository();
    const temporary = folder("goodbones-tmp-");
    const bin = folder("goodbones-bin-");
    onTestFinished(() => {
      vi.unstubAllEnvs();
    });
    vi.stubEnv("TMPDIR", temporary);
    const git = makeGitClientLive(root);

    // tar fails once git has written its archive.
    writeFileSync(path.join(bin, "tar"), "#!/bin/sh\necho planted >&2\nexit 2\n", { mode: 0o755 });
    vi.stubEnv("PATH", `${bin}${path.delimiter}${process.env.PATH ?? ""}`);
    expect(() => git.materializeTree("HEAD")).toThrow(/^Command failed: tar [^]*planted/);
    expect(readdirSync(temporary)).toEqual([]);

    // git fails partway: the commit stands, and a file of its tree is gone.
    const blob = gitIn(root)("rev-parse", "HEAD:ledgers/x.json");
    rmSync(path.join(root, ".git/objects", blob.slice(0, 2), blob.slice(2)), { force: true });
    expect(() => git.materializeTree("HEAD")).toThrow(/^Command failed: git archive /);
    expect(readdirSync(temporary)).toEqual([]);

    // Nowhere to write: the folder itself cannot be made.
    vi.stubEnv("TMPDIR", path.join(temporary, "absent"));
    expect(() => git.materializeTree("HEAD")).toThrow(/ENOENT/);
    expect(readdirSync(temporary)).toEqual([]);
  });
});
