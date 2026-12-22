import { execFileSync } from "node:child_process";
import * as path from "node:path";

import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";

import { cli, type CliResult } from "../cli.js";
import { createRepo, type Repo } from "../repo.js";

// The change that adopts goodbones (#232): the base holds no manifest, so it
// has no campaigns, and the nudge judges each as added since it — by the
// ledgers the branch committed. The same holds for HEAD's tree, which plain
// `--changed` reads for a campaign with phases, before the manifest is
// committed. A manifest at the base that does not load, and a ref git does not
// know, still fail. Once with the manifest at the top of the repository, once
// in a folder below it.

const MANIFEST = {
  resolve: {
    scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
    unresolved: "off",
  },
  tree: { "src/": { layout: "open", children: {} } },
  campaigns: {
    tidy: {
      why: "Errors are returned, not thrown.",
      how: "Return a Result.",
      scope: ["src/**"],
      perimeter: { marker: "src/*/context.ts" },
      onTouch: "ratchet",
      phases: [
        { id: "returns", objectives: ["throws"] },
        { id: "quiet", objectives: ["logs"] },
      ],
      objectives: {
        throws: {
          holdout: "file",
          match: { content: { regex: "throw " } },
          probes: { fires: [{ path: "src/a.ts", source: "throw 1;" }] },
        },
        logs: {
          holdout: "file",
          match: { content: { regex: "console\\." } },
          probes: { fires: [{ path: "src/a.ts", source: "console.log(1);" }] },
        },
      },
    },
  },
};

type Nudge = {
  readonly ok: boolean;
  readonly touched: ReadonlyArray<string>;
  readonly sectors: ReadonlyArray<{ readonly sector: string; readonly verdict: string }>;
};

const ENV = { ARCHITECTURE_NOW: "2026-10-01T00:00:00Z" };

const FOLDERS: ReadonlyArray<readonly [string, string]> = [
  ["at the top", ""],
  ["in a subfolder", "app"],
];

for (const [named, folder] of FOLDERS) {
  describe(`a base with no manifest, ${named}`, { concurrent: false }, () => {
    let repo: Repo;

    const at = (file: string): string => (folder === "" ? file : `${folder}/${file}`);

    const inside = (argv: ReadonlyArray<string>): CliResult =>
      cli({ ...repo, root: path.resolve(repo.root, folder) }, argv, { env: ENV });

    const git = (...args: ReadonlyArray<string>): string =>
      execFileSync("git", args, {
        cwd: repo.root,
        encoding: "utf8",
        env: {
          ...Object.fromEntries(
            Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_")),
          ),
          GIT_AUTHOR_NAME: "t",
          GIT_AUTHOR_EMAIL: "t@example.com",
          GIT_COMMITTER_NAME: "t",
          GIT_COMMITTER_EMAIL: "t@example.com",
        },
        stdio: ["ignore", "pipe", "ignore"],
      });

    const nudge = (base: ReadonlyArray<string>): { code: number; json: Nudge } => {
      const run = inside(["campaigns", "status", "--changed", ...base, "--json", "src"]);
      expect(run.stdout, run.stderr).not.toBe("");

      return { code: run.code, json: JSON.parse(run.stdout) as Nudge };
    };

    // The manifest and the ledgers `objectives clear` writes for it: what the
    // adopting change adds.
    const adopt = (): void => {
      repo.write(at("architecture.yaml"), JSON.stringify(MANIFEST));
      const cleared = inside(["objectives", "clear", "src"]);
      expect(cleared.code, cleared.stderr).toBe(0);
    };

    beforeAll(() => {
      repo = createRepo({
        files: {
          ".gitignore": "node_modules\n",
          ...(folder === "" ? {} : { [at("tsconfig.json")]: "{}\n" }),
          [at("src/billing/context.ts")]: 'export const sector = { name: "billing" };\n',
          [at("src/billing/held.ts")]: "throw 1;\n",
          [at("src/billing/clean.ts")]: "export const clean = 1;\n",
        },
      });
      git("init", "-q");
      git("add", "-A");
      git("commit", "-q", "-m", "start");
      git("tag", "start");
    });

    afterAll(() => {
      repo.dispose();
    });

    beforeEach(() => {
      git("checkout", "-q", "--detach", "start");
      git("reset", "-q", "--hard", "start");
      git("clean", "-qfdx", "-e", "node_modules");
    });

    it("reads HEAD's tree as one with no campaigns, before the manifest is committed", () => {
      adopt();
      const { code, json } = nudge([]);

      expect(json.ok).toBe(true);
      expect(code).toBe(0);
    });

    it("reads the base as one with no campaigns, once the manifest is committed", () => {
      adopt();
      git("add", "-A");
      git("commit", "-q", "-m", "adopt");
      const { code, json } = nudge(["--base", "start"]);

      expect(json.ok).toBe(true);
      expect(code).toBe(0);
    });

    it("still holds a new holdout to the ledgers, against that base", () => {
      adopt();
      git("add", "-A");
      git("commit", "-q", "-m", "adopt");
      repo.write(at("src/billing/clean.ts"), "throw 2;\n");
      const { code, json } = nudge(["--base", "start"]);

      expect(json.sectors.map((one) => [one.sector, one.verdict])).toEqual([["billing", "back"]]);
      expect(code).toBe(1);
    });

    it("still fails on a manifest at the base that does not load", () => {
      repo.write(at("architecture.yaml"), "bogus: 1\n");
      git("add", "-A");
      git("commit", "-q", "-m", "broken");
      git("tag", "-f", "broken");
      adopt();
      git("add", "-A");
      git("commit", "-q", "-m", "adopt");
      const run = inside(["campaigns", "status", "--changed", "--base", "broken", "--json", "src"]);

      // A refusal, not a nudge: no document, and a failing exit.
      expect(run.stdout).toBe("");
      expect(run.code).toBe(1);
    });

    it("still fails on a ref git does not know", () => {
      adopt();

      const run = inside([
        "campaigns",
        "status",
        "--changed",
        "--base",
        "no-such-ref",
        "--json",
        "src",
      ]);

      expect(run.stdout).toBe("");
      expect(run.code).toBe(1);
    });
  });
}
