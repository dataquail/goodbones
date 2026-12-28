import { execFileSync } from "node:child_process";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { type CheckJson, cli } from "../cli.js";
import { typescript } from "../profile.js";
import { createRepo } from "../repo.js";

// A folder closed to every file, in a repository git made: what `git status`
// would not show is not judged, and all else is.

describe("a strict layout", () => {
  const repo = createRepo({
    files: {
      ".gitignore": "*.log\n/src/out/\n",
      "src/a.ts": "",
      "src/README.md": "",
      "src/open/anything.bin": "",
      "src/x.log": "",
      "src/out/clone/kept.md": "",
    },
    manifest: {
      resolve: { scopes: [typescript.scope] },
      baseline: "baseline.json",
      tree: {
        "src/": {
          layout: "strict",
          message: "Not in src.",
          children: { "a.ts": {}, "README.md": {}, "open/": { layout: "open" } },
        },
      },
    },
  });

  // Without what git itself would say of another repository.
  const git = (at: string, ...args: ReadonlyArray<string>): void => {
    const env = Object.fromEntries(
      Object.entries(process.env).filter(([name]) => !name.startsWith("GIT_")),
    );

    execFileSync("git", ["-C", `${repo.root}/${at}`, ...args], { env, stdio: "ignore" });
  };

  beforeAll(() => {
    git(".", "init");
    git("src/out/clone", "init");
  });

  afterAll(repo.dispose);

  const check = (): CheckJson =>
    JSON.parse(cli(repo, ["check", "src", "--json"]).stdout) as CheckJson;

  const found = (): ReadonlyArray<string> =>
    check()
      .violations.filter((one) => !one.baselined)
      .map((one) => `${one.ruleName} ${one.file}`)
      .sort();

  it("passes what its keys name and what git leaves out", () => {
    expect(found()).toEqual([]);
    expect(check().files).toBe(1);
  });

  it.each(["src/notes.md", "src/.hidden", "src/readme", "src/stray/deep/x.json"])(
    "refuses %s",
    (file) => {
      repo.write(file, "");
      expect(found()).toEqual([`src/layout ${file}`]);
      expect(check().files).toBe(1);
      expect(cli(repo, ["check", "src"]).code).toBe(1);
      repo.remove(file);
      expect(found()).toEqual([]);
    },
  );

  it("holds what is in the baseline, and is out of what git is told to ignore", () => {
    repo.write("src/old.md", "");
    expect(cli(repo, ["baseline", "src"]).code).toBe(0);
    expect(found()).toEqual([]);
    repo.write("src/new.md", "");
    expect(found()).toEqual(["src/layout src/new.md"]);
    repo.write(".gitignore", "*.log\n/src/out/\nnew.md\n");
    expect(found()).toEqual([]);
  });
});
