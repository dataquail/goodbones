import { execFileSync } from "node:child_process";
import { mkdirSync, symlinkSync } from "node:fs";

import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";

import { cli } from "../cli.js";
import { createRepo, type Repo } from "../repo.js";

// A workspace package linked in node_modules (#244): `@x/lib` is
// `node_modules/@x/lib -> ../../lib`, as npm, pnpm and yarn workspaces leave
// it, and pnpm links it again in each package that depends on it
// (`packages/app/node_modules/@x/lib -> ../../../../lib`). Sector `a` imports
// it through the first, sector `b` through the second. A base tree laid out
// with the checkout's node_modules beside it resolved the import into the
// checkout's `lib/`, so an objective whose `resolves` names `lib/index.ts`
// missed there, and only there: the diff read as one that concedes the import
// and, with phases, as one that moves the sector back from done.

const LIB = 'import { lib } from "@x/lib";';

const IMPORTS = {
  holdout: "file",
  match: { imports: { resolves: "lib/index.ts" } },
  probes: { fires: [{ path: "src/p.ts", source: LIB, edges: { "@x/lib": "lib/index.ts" } }] },
};

const CAMPAIGN = {
  why: "The workspace package is folded in.",
  how: "Import what it holds from where it lives.",
  scope: ["src/**", "packages/**"],
  perimeter: { marker: "**/context.ts" },
  onTouch: "ratchet",
};

const MANIFEST = {
  resolve: {
    scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
    unresolved: "off",
  },
  tree: {
    "src/": { layout: "open", children: {} },
    "packages/": { layout: "open", children: {} },
    "lib/": { layout: "open", children: {} },
  },
  campaigns: {
    phased: {
      ...CAMPAIGN,
      phases: [
        { id: "first", objectives: ["lib"] },
        { id: "second", objectives: ["throws"] },
      ],
      objectives: {
        lib: IMPORTS,
        throws: {
          holdout: "file",
          match: { content: { regex: "throw " } },
          probes: { fires: [{ path: "src/p.ts", source: "throw 1;" }] },
        },
      },
    },
    flat: { ...CAMPAIGN, objectives: { knex: IMPORTS } },
  },
};

type Nudge = {
  readonly ok: boolean;
  readonly sectors: ReadonlyArray<{
    readonly campaign: string;
    readonly sector: string;
    readonly verdict: string;
    readonly judged: { readonly index: number };
    readonly added: ReadonlyArray<string>;
    readonly conceded: ReadonlyArray<string>;
  }>;
};

const SECTORS = { a: "src/a", b: "packages/app/src/b" } as const;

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

const ENV = { ARCHITECTURE_NOW: "2026-10-01T00:00:00Z" };

const BASES: ReadonlyArray<readonly [string, ReadonlyArray<string>]> = [
  ["against HEAD", []],
  ["against --base", ["--base", "start"]],
];

const nudge = (base: ReadonlyArray<string>): { readonly code: number; readonly json: Nudge } => {
  const argv = ["campaigns", "status", "--changed", ...base, "--json", "src", "packages"];
  const run = cli(repo, argv, { env: ENV });
  expect(run.stdout, run.stderr).not.toBe("");

  return { code: run.code, json: JSON.parse(run.stdout) as Nudge };
};

const of = (json: Nudge, campaign: string) =>
  json.sectors
    .filter((one) => one.campaign === campaign)
    .map(({ added, conceded, judged, sector, verdict }) => ({
      sector,
      verdict,
      judged: judged.index,
      added,
      conceded,
    }));

beforeAll(() => {
  const files: Record<string, string> = {
    ".gitignore": "node_modules\n",
    "tsconfig.json": "{}\n",
    "lib/package.json": '{ "name": "@x/lib", "version": "1.0.0" }\n',
    "lib/index.ts": "export const lib = 1;\n",
  };

  for (const folder of Object.values(SECTORS)) {
    files[`${folder}/context.ts`] = "export const sector = 1;\n";
    files[`${folder}/x.ts`] = `${LIB}\nexport const x = lib;\n`;
    files[`${folder}/y.ts`] = "export const y = 1;\n";
  }

  repo = createRepo({ files, manifest: MANIFEST });
  mkdirSync(repo.path("node_modules/@x"), { recursive: true });
  symlinkSync("../../lib", repo.path("node_modules/@x/lib"));
  mkdirSync(repo.path("packages/app/node_modules/@x"), { recursive: true });
  symlinkSync("../../../../lib", repo.path("packages/app/node_modules/@x/lib"));

  const cleared = cli(repo, ["objectives", "clear", "src", "packages"], { env: ENV });
  expect(cleared.code, cleared.stderr).toBe(0);
  git("init", "-q");
  git("add", "-A");
  git("commit", "-q", "-m", "start");
  git("tag", "start");
});

afterAll(() => {
  repo.dispose();
});

describe("a workspace package linked in node_modules", { concurrent: false }, () => {
  beforeEach(() => {
    git("reset", "-q", "--hard", "start");
    git("clean", "-qfd");
  });

  for (const [named, base] of BASES) {
    it(`judges a sector with phases by the phase it stood at, ${named}`, () => {
      for (const folder of Object.values(SECTORS)) {
        repo.write(`${folder}/y.ts`, "export const y = 1;\nthrow y;\n");
      }

      const { code, json } = nudge(base);

      expect(code).toBe(0);
      expect(json.ok).toBe(true);
      expect(of(json, "phased")).toEqual(
        Object.keys(SECTORS).map((sector) => ({
          sector,
          verdict: "ok",
          judged: 0,
          added: [],
          conceded: [],
        })),
      );
    });

    it(`concedes nothing a harmless edit does not touch, without phases, ${named}`, () => {
      for (const folder of Object.values(SECTORS)) {
        repo.write(`${folder}/y.ts`, "export const y = 2;\n");
      }

      const { code, json } = nudge(base);

      expect(code).toBe(0);
      expect(of(json, "flat")).toEqual(
        Object.keys(SECTORS).map((sector) => ({
          sector,
          verdict: "ok",
          judged: 0,
          added: [],
          conceded: [],
        })),
      );
    });
  }
});
