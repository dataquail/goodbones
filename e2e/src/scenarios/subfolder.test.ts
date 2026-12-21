import { execFileSync } from "node:child_process";
import { realpathSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";

import { cli, type CliResult } from "../cli.js";
import { createRepo, type Repo } from "../repo.js";

// A monorepo whose manifest is in `app/`, below the top of the git repository
// (#213). What git answers from there is relative to the top for some commands
// and to the folder for others; the nudge and the history must read all of it
// from the manifest's folder, and count nothing outside it. `knex` is installed
// at the top alone, as a package manager that hoists leaves it, so a base tree
// that holds only `app/` cannot resolve it.

const MANIFEST = {
  resolve: {
    scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
    unresolved: "off",
  },
  tree: { "src/": { layout: "open", children: {} } },
  campaigns: {
    tidy: {
      why: "Errors are returned, and the database is behind a port.",
      how: "Return a Result; move the query behind the port.",
      scope: ["src/**"],
      perimeter: { marker: "src/*/context.ts" },
      onTouch: "ratchet",
      objectives: {
        throws: {
          holdout: "file",
          match: { content: { regex: "throw " } },
          probes: { fires: [{ path: "src/a.ts", source: "throw 1;" }] },
        },
        knex: {
          holdout: "file",
          match: { imports: { resolves: { external: "knex" } } },
          probes: {
            fires: [
              {
                path: "src/a.ts",
                source: 'import { index } from "knex";',
                edges: { knex: { external: "knex" } },
              },
            ],
          },
        },
      },
    },
  },
};

type Nudge = {
  readonly ok: boolean;
  readonly touched: ReadonlyArray<string>;
  readonly unbirths: ReadonlyArray<{ readonly sector: string; readonly marker: string }>;
  readonly sectors: ReadonlyArray<{ readonly sector: string; readonly verdict: string }>;
};

let mono: Repo;

const ENV = { ARCHITECTURE_NOW: "2026-10-01T00:00:00Z" };

// The bin as it is run in a folder of the fixture.
const inside = (folder: string, argv: ReadonlyArray<string>): CliResult =>
  cli({ ...mono, root: path.resolve(mono.root, folder) }, argv, { env: ENV });

const git = (...args: ReadonlyArray<string>): string =>
  execFileSync("git", args, {
    cwd: mono.root,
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

const BASES: ReadonlyArray<readonly [string, ReadonlyArray<string>]> = [
  ["against HEAD", []],
  ["against --base", ["--base", "start"]],
];

const nudge = (
  base: ReadonlyArray<string>,
  folder = "app",
): { readonly code: number; readonly json: Nudge } => {
  const run = inside(folder, ["campaigns", "status", "--changed", ...base, "--json", "src"]);
  expect(run.stdout, run.stderr).not.toBe("");

  return { code: run.code, json: JSON.parse(run.stdout) as Nudge };
};

const verdicts = (json: Nudge): ReadonlyArray<readonly [string, string]> =>
  json.sectors.map((one) => [one.sector, one.verdict]);

beforeAll(() => {
  mono = createRepo({
    packages: { knex: [] },
    files: {
      ".gitignore": "node_modules\n",
      "app/tsconfig.json": "{}\n",
      "app/architecture.yaml": JSON.stringify(MANIFEST),
      "app/src/billing/context.ts": 'export const sector = { name: "billing" };\n',
      "app/src/billing/held.ts": 'import { index } from "knex";\nthrow index;\n',
      "app/src/billing/clean.ts": "export const clean = 1;\n",
      "app/src/orders/context.ts": 'export const sector = { name: "refunds" };\n',
      "app/src/orders/place.ts": "export const place = 1;\n",
      "lib/throws.ts": 'throw "lib";\n',
    },
  });
  const cleared = inside("app", ["objectives", "clear", "src"]);
  expect(cleared.code, cleared.stderr).toBe(0);
  git("init", "-q");
  git("add", "-A");
  git("commit", "-q", "-m", "start");
  git("tag", "start");
});

afterAll(() => {
  mono.dispose();
});

describe("a manifest in a subfolder", { concurrent: false }, () => {
  beforeEach(() => {
    git("reset", "-q", "--hard", "start");
    git("clean", "-qfd");
  });

  for (const [named, base] of BASES) {
    it(`counts a new holdout in a tracked file, ${named}`, () => {
      mono.write("app/src/billing/clean.ts", "throw 2;\n");
      const { code, json } = nudge(base);

      expect(json.touched).toEqual(["src/billing/clean.ts"]);
      expect(verdicts(json)).toEqual([["billing", "back"]]);
      expect(code).toBe(1);
    });

    it(`counts an untracked holdout, ${named}`, () => {
      mono.write("app/src/billing/new.ts", "throw 2;\n");
      const { code, json } = nudge(base);

      expect(json.touched).toEqual(["src/billing/new.ts"]);
      expect(verdicts(json)).toEqual([["billing", "back"]]);
      expect(code).toBe(1);
    });

    it(`counts nothing outside the folder, ${named}`, () => {
      mono.write("lib/throws.ts", 'throw "more";\n');
      mono.write("lib/untracked.ts", "throw 1;\n");
      // The same path from the top as a file of the campaign has from `app/`.
      mono.write("src/billing/clean.ts", "throw 1;\n");
      git("add", "src");
      const { code, json } = nudge(base);

      expect(json).toMatchObject({ ok: true, touched: [], sectors: [] });
      expect(code).toBe(0);
    });

    it(`counts a file moved into the folder as added, ${named}`, () => {
      git("mv", "lib/throws.ts", "app/src/orders/throws.ts");
      const { code, json } = nudge(base);

      expect(json.touched).toEqual(["src/orders/throws.ts"]);
      expect(verdicts(json)).toEqual([["refunds", "back"]]);
      expect(code).toBe(1);
    });

    it(`counts a file moved out of the folder as deleted, ${named}`, () => {
      git("mv", "app/src/billing/held.ts", "lib/held.ts");
      const { code, json } = nudge(base);

      expect(json.touched).toEqual([]);
      expect(verdicts(json)).toEqual([["billing", "ok"]]);
      expect(code).toBe(0);
    });

    it(`reads a deleted marker's sector as it was, ${named}`, () => {
      git("rm", "-q", "app/src/orders/context.ts");

      expect(nudge(base).json.unbirths).toEqual([
        expect.objectContaining({ sector: "refunds", marker: "src/orders/context.ts" }),
      ]);
    });
  }

  it("resolves in the base tree what is installed above the folder", () => {
    mono.write("app/src/billing/clean.ts", "export const clean = 2;\n");
    const run = inside("app", ["campaigns", "status", "--changed", "--base", "start", "src"]);

    expect(run.code, run.stderr).toBe(0);
    // `held.ts` imports knex on both sides, so nothing was conceded.
    expect(run.stdout).toContain("billing");
    expect(run.stdout).not.toContain("conceded");
  });

  it("runs no filter of a file outside the folder", () => {
    mono.write(".gitattributes", "*.bin filter=big\n");
    mono.write("media/a.bin", "pointer\n");
    git("add", "-A");
    git("commit", "-q", "-m", "large files");
    mono.write("app/src/billing/clean.ts", "throw 2;\n");
    // As git-lfs is without its server.
    git("config", "filter.big.clean", "cat");
    git("config", "filter.big.smudge", "false");
    git("config", "filter.big.required", "true");

    try {
      const { code, json } = nudge(["--base", "HEAD"]);
      expect(verdicts(json)).toEqual([["billing", "back"]]);
      expect(code).toBe(1);
    } finally {
      git("config", "--remove-section", "filter.big");
    }
  });

  it("answers alike in a linked worktree and through a symbolic link", () => {
    const beside = path.join(realpathSync(tmpdir()), `${path.basename(mono.root)}-linked`);
    git("worktree", "add", "-q", "--detach", beside, "start");

    try {
      symlinkSync(path.join(beside, "app"), path.join(beside, "link"));
      execFileSync("git", ["-C", beside, "mv", "lib/throws.ts", "app/src/orders/throws.ts"]);

      for (const folder of ["app", "link"]) {
        const { code, json } = nudge([], path.join(beside, folder));
        expect(json.touched, folder).toEqual(["src/orders/throws.ts"]);
        expect(code, folder).toBe(1);
      }
    } finally {
      git("worktree", "remove", "--force", beside);
    }
  });

  it("replays the ledgers' history, and marks where the manifest changed", () => {
    mono.write("app/src/billing/clean.ts", "throw 2;\n");
    const concede = ["objectives", "concede", "tidy/throws", "--reason", "why", "--by", "me"];
    expect(inside("app", [...concede, "src"]).code).toBe(0);
    git("add", "-A");
    git("commit", "-q", "-m", "concede");
    mono.write("lib/throws.ts", "throw 3;\n");
    git("commit", "-q", "-a", "-m", "outside");

    const run = inside("app", ["campaigns", "history", "--json"]);
    const { rows } = JSON.parse(run.stdout) as { rows: ReadonlyArray<Record<string, unknown>> };

    expect(rows.map((one) => [one.subject, one.counts, one.planChanged])).toEqual([
      ["start", { throws: 1, knex: 1 }, true],
      ["concede", { throws: 2, knex: 1 }, false],
    ]);

    // The same history whatever the person running it has set git's log to: the
    // root commit lists its files, and so changes the plan.
    for (const [key, value] of [
      ["log.showRoot", "false"],
      ["log.showSignature", "true"],
      ["i18n.logOutputEncoding", "ISO-8859-1"],
      ["diff.renames", "false"],
    ] as const) {
      git("config", key, value);

      try {
        const again = inside("app", ["campaigns", "history", "--json"]);
        expect(JSON.parse(again.stdout), `${key}=${value}`).toEqual(JSON.parse(run.stdout));
      } finally {
        git("config", "--unset", key);
      }
    }
  });
});
