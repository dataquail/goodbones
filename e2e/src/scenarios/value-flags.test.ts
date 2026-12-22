import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import * as path from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { cli } from "../cli.js";
import { exports } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A value flag with no value after it, or with another `--flag` there, is
// refused naming the flag (#233). Read as absent, `--base --start` compared
// with HEAD, where a branch with everything committed has an empty diff, and
// the gate passed.

const DIR = ".architecture-campaigns/kept";
const ENV = { ARCHITECTURE_NOW: "2026-10-01T00:00:00Z" };

let repo: Repo;

const git = (...args: ReadonlyArray<string>): string =>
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
    stdio: ["ignore", "pipe", "ignore"],
  });

const run = (argv: ReadonlyArray<string>) => cli(repo, argv, { env: ENV });

// Every file the campaign keeps, by path, with its text.
const kept = (): Record<string, string> => {
  const out: Record<string, string> = {};

  const walk = (folder: string): void => {
    for (const entry of readdirSync(repo.path(folder), { withFileTypes: true })) {
      const at = path.posix.join(folder, entry.name);

      if (entry.isDirectory()) walk(at);
      else out[at] = readFileSync(repo.path(at), "utf8");
    }
  };

  walk(DIR);

  return out;
};

beforeAll(() => {
  repo = createRepo({ files: { ".gitignore": "node_modules\n", "src/old-a.ts": exports("a") } });
  repo.writeManifest({
    resolve: { scopes: [repo.profile.scope], unresolved: "off" },
    tree: { "src/": { layout: "open", children: {} } },
    campaigns: {
      kept: {
        why: "w",
        how: "h",
        scope: ["src/**"],
        onTouch: "ratchet",
        objectives: {
          old: {
            holdout: "file",
            match: { path: { file: "^src/old" } },
            probes: { fires: [{ path: "src/old-a.ts" }], ignores: [{ path: "src/new.ts" }] },
          },
        },
      },
    },
  });

  const cleared = run(["objectives", "clear", "src"]);

  if (cleared.code !== 0) throw new Error(cleared.stderr);

  git("init", "-q");
  git("add", "-A");
  git("commit", "-q", "-m", "start");
  git("tag", "start");
  // The branch's commit adds a holdout, which `ratchet` refuses.
  repo.write("src/old-b.ts", exports("b"));
  git("add", "-A");
  git("commit", "-q", "-m", "grow");
});

afterAll(() => {
  repo.dispose();
});

describe("a value flag without its value", { concurrent: false }, () => {
  it("fails the gate when --base names the base, as one argument or two", () => {
    const named = run(["campaigns", "status", "--changed", "--base", "start", "--json", "src"]);
    expect(named.code, named.stderr).toBe(1);

    const joined = run(["campaigns", "status", "--changed", "--base=start", "--json", "src"]);
    expect(joined.code, joined.stderr).toBe(1);
    expect(JSON.parse(joined.stdout)).toEqual(JSON.parse(named.stdout));
  });

  it.each([
    [["campaigns", "status", "--changed", "--base", "--start", "src"], "--base"],
    [["campaigns", "status", "--changed", "--base", "--start", "--json", "src"], "--base"],
    [["campaigns", "status", "--changed", "--json", "src", "--base"], "--base"],
    [["campaigns", "status", "--changed", "--hotfix", "--by", "me@example.com", "src"], "--hotfix"],
    [["campaigns", "status", "--sector", "--json"], "--sector"],
    [["campaigns", "status", "--sector", "scope", "--campaign"], "--campaign"],
    [["campaigns", "history", "--since", "--json", "src"], "--since"],
    [["campaigns", "attest", "scope", "one", "--reason", "--by", "x", "src"], "--reason"],
    [["campaigns", "note", "scope", "text", "--by", "--json", "src"], "--by"],
    [["objectives", "clear", "src", "--by"], "--by"],
    [["objectives", "concede", "kept/old", "--reason", "why", "--evidence"], "--evidence"],
    [
      ["objectives", "concede", "kept/old", "--reason", "why", "--holdouts", "--json"],
      "--holdouts",
    ],
    [["objectives", "concede", "kept/old", "--reason", "why", "--entries"], "--entries"],
    [["campaigns", "status", "--changed", "--base=", "src"], "--base"],
    [["campaigns", "status", "--changed", "--base=--start", "src"], "--base"],
    [["objectives", "concede", "kept/old", "--reason=", "src"], "--reason"],
    [["objectives", "concede", "kept/old", "--reason", "", "src"], "--reason"],
  ])("refuses %j, naming %s, and writes nothing", (argv, flag) => {
    const before = kept();
    const refused = run(argv);

    expect(refused.code, refused.stderr).toBe(1);
    expect(refused.stdout).toBe("");
    expect(refused.stderr.trim()).toBe(`${flag} needs a value`);
    expect(kept()).toEqual(before);
  });
});
