import { execFileSync } from "node:child_process";
import * as path from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { check, cli } from "../cli.js";
import { createRepo, type Repo } from "../repo.js";

// JavaScript and declaration files are source (ADR 5): a stray one in a closed
// folder is refused. What a compiler wrote beside its source is not, where git
// ignores it; a TypeScript file is held whatever git says of it. The manifest
// is in `app/`, below the top of the git repository, whose own `.gitignore`
// counts there too.

const detectsThrow = {
  holdout: "file",
  match: { content: { regex: "throw " } },
  probes: { fires: [{ path: "src/domain/a.ts", source: "throw 1;" }] },
};

const campaign = (scope: unknown, objectives: Readonly<Record<string, unknown>>) => ({
  why: "Errors are returned.",
  how: "Return a Result.",
  scope,
  onTouch: "ratchet",
  objectives,
});

const MANIFEST = {
  resolve: {
    scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
    unresolved: "error",
  },
  graph: {
    orphans: [
      {
        name: "no-orphans",
        message: "Nothing imports this.",
        within: "src/**",
        entry: ["src/domain/main.ts", "src/domain/globals.d.ts"],
      },
    ],
  },
  tree: {
    "src/": {
      message: "src/ holds the domain.",
      children: {
        "domain/": {
          message: "domain/ admits TypeScript alone.",
          imports: { message: "domain/ may reach only itself.", allow: ["src/domain/**"] },
          children: { "*.ts": {} },
        },
      },
    },
  },
  campaigns: {
    // It names the extension, so it sees every such file.
    named: campaign({ path: "src/**", extensions: [".js"] }, { "throws-anywhere": detectsThrow }),
    // It sees what the policy governs.
    governed: campaign(["src/**"], { "throws-governed": detectsThrow }),
  },
};

const ENV = { ARCHITECTURE_NOW: "2026-10-01T00:00:00Z" };

let repo: Repo;
let app: Repo;

const git = (...args: ReadonlyArray<string>): void => {
  execFileSync("git", args, {
    cwd: repo.root,
    env: {
      ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_"))),
      GIT_AUTHOR_NAME: "t",
      GIT_AUTHOR_EMAIL: "t@example.com",
      GIT_COMMITTER_NAME: "t",
      GIT_COMMITTER_EMAIL: "t@example.com",
    },
    stdio: "ignore",
  });
};

type Row = { readonly file: string; readonly ruleName: string; readonly kind: string };

const found = (kind: (row: Row) => boolean): ReadonlyArray<string> =>
  check(app, ["src"])
    .json.violations.filter(kind)
    .map((one) => `${one.file} ${one.ruleName}`)
    .sort();

const ofThePolicy = () => found((one) => one.kind !== "campaign");
const ofTheCampaigns = () => found((one) => one.kind === "campaign");

beforeAll(() => {
  repo = createRepo({
    files: {
      ".gitignore":
        "node_modules\n/app/src/**/*.js\n!/app/src/**/stray.js\n/app/src/domain/held.ts\n",
      "app/tsconfig.json": "{}\n",
      "app/architecture.yaml": JSON.stringify(MANIFEST),
      "app/src/domain/main.ts":
        'import "./held.js";\nimport "./shape.js";\nexport const main = 1;\n',
      "app/src/domain/held.ts": "export const held = 1;\n",
      "app/src/domain/shape.d.ts": "export interface Shape {\n  id: string;\n}\n",
      "app/src/domain/globals.d.ts": "declare global {\n  var shape: string;\n}\nexport {};\n",
    },
  });
  app = { ...repo, root: path.join(repo.root, "app") };
  git("init", "-q");
  git("add", "-A");
  // Tracked all the same, and so held.
  git("add", "-f", "app/src/domain/held.ts");
  git("commit", "-q", "-m", "start");
});

afterAll(() => {
  repo.dispose();
});

describe("JavaScript and declaration files", { concurrent: false }, () => {
  it("are governed: an import resolves to a declaration, and an ambient one is an entry", () => {
    const { json } = check(app, ["src"]);

    expect(json.files).toBe(4);
    expect(json.violations).toEqual([]);
    expect(json.unresolved).toEqual([]);
  });

  it("are refused in a closed folder, by every family that has a say", () => {
    repo.write(
      "app/src/domain/stray.js",
      'import "node:fs";\nexport const View = () => <b>{1}</b>;\n',
    );
    expect(ofThePolicy()).toEqual([
      "src/domain/stray.js no-orphans",
      "src/domain/stray.js src/domain/imports",
      "src/domain/stray.js src/domain/layout",
    ]);
    repo.remove("app/src/domain/stray.js");
  });

  it("are left out where git ignores them, and TypeScript is not", () => {
    const reaching = 'import "node:fs";\nexport const held = 1;\n';
    repo.write("app/src/domain/held.js", reaching);
    expect(ofThePolicy()).toEqual([]);

    repo.write("app/src/domain/held.ts", reaching);
    expect(ofThePolicy()).toEqual(["src/domain/held.ts src/domain/imports"]);

    repo.write("app/src/domain/held.ts", "export const held = 1;\n");
    repo.remove("app/src/domain/held.js");
  });

  it("are seen, ignored or not, by the campaign that names their extension alone", () => {
    repo.write("app/src/domain/built.js", "throw 1;\n");
    expect(ofTheCampaigns()).toEqual(["src/domain/built.js campaign/named/throws-anywhere"]);

    repo.write("app/src/domain/stray.js", "throw 1;\n");
    expect(ofTheCampaigns()).toEqual([
      "src/domain/built.js campaign/named/throws-anywhere",
      "src/domain/stray.js campaign/governed/throws-governed",
      "src/domain/stray.js campaign/named/throws-anywhere",
    ]);
    repo.remove("app/src/domain/built.js");
    repo.remove("app/src/domain/stray.js");
  });

  // The tree a base is laid out in holds the commit alone, so it has to be told
  // where the repository ends for the `.gitignore` at its top to count.
  it("are left out of the base side as they are of this one", () => {
    const run = (...argv: ReadonlyArray<string>) => cli(app, argv, { env: ENV });
    repo.write("app/src/domain/built.js", "throw 1;\n");
    git("add", "-f", "app/src/domain/built.js");
    expect(run("objectives", "clear", "src").code).toBe(0);
    git("add", "app");
    git("commit", "-q", "-m", "built");

    repo.write("app/src/domain/main.ts", 'import "./held.js";\nimport "./shape.js";\nthrow 1;\n');
    const status = run("campaigns", "status", "--changed", "--base", "HEAD", "--json", "src");
    expect(status.stdout, status.stderr).not.toBe("");

    const { sectors } = JSON.parse(status.stdout) as {
      readonly sectors: ReadonlyArray<{ readonly campaign: string; readonly verdict: string }>;
    };

    // Counted on the base side alone, built.js would read as a holdout cleared
    // to make up for the new one.
    expect(sectors.find((one) => one.campaign === "governed")).toMatchObject({
      verdict: "back",
      added: ["throws-governed: src/domain/main.ts"],
      removed: [],
    });
  });
});
