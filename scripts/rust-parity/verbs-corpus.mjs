// What the verb corpora share (epic #162, #174): a repository in a temp folder, the steps played in
// it through the bin, and what each said and wrote. A step is the files changed by hand, then one
// command: the bin's, with its clock, environment, exit code, output and the files it wrote, or
// git's, dated by the same clock, so every commit has the sha it had when it was recorded.
//
// `--bin <path>` holds another bin to the corpus instead of rewriting it.

import { spawnSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const self = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const binAt = process.argv.indexOf("--bin");
const bin =
  binAt === -1
    ? path.join(self, "packages/cli/build/esm/main.js")
    : path.resolve(process.argv[binAt + 1]);
const { stringify } = await import(
  path.join(self, "packages/core/node_modules/yaml/dist/index.js")
);

const NOW = "2026-09-01T00:00:00Z";

// Nothing of this machine's: no git configuration, no repository a hook points at.
const ENV = {
  PATH: process.env.PATH,
  HOME: "/nonexistent",
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_CONFIG_NOSYSTEM: "1",
  LC_ALL: "C",
};

const IDENTITY = {
  GIT_AUTHOR_NAME: "Dev",
  GIT_AUTHOR_EMAIL: "dev@example.com",
  GIT_COMMITTER_NAME: "Dev",
  GIT_COMMITTER_EMAIL: "dev@example.com",
};

// git's own folder and the cache of evaluated base trees are no part of what a verb writes.
const CACHE = "node_modules/.cache";
const UNSEEN = new Set([".git", "node_modules"]);

// `infer` dates what it writes by the machine's clock.
const undated = (text) => text.replace(/(?<=inferred on )\d{4}-\d\d-\d\d/gu, "<today>");

const treeOf = (root, under = "") =>
  Object.fromEntries(
    readdirSync(path.join(root, under), { withFileTypes: true })
      .filter((entry) => !UNSEEN.has(entry.name))
      .sort((a, b) => (a.name < b.name ? -1 : 1))
      .flatMap((entry) => {
        const at = path.posix.join(under, entry.name);
        return entry.isDirectory()
          ? Object.entries(treeOf(root, at))
          : [[at, undated(readFileSync(path.join(root, at), "utf8"))]];
      }),
  );

const changes = (before, after) => ({
  ...Object.fromEntries(Object.entries(after).filter(([at, text]) => before[at] !== text)),
  ...Object.fromEntries(
    Object.keys(before)
      .filter((at) => !(at in after))
      .map((at) => [at, null]),
  ),
});

const scenarios = [];

export const scenario = (name, files, play, { refused = false } = {}) => {
  const root = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-verbs-")));
  const steps = [];
  let now = NOW;
  let known = {};

  const write = (changed) => {
    for (const [at, text] of Object.entries(changed)) {
      const full = path.join(root, at);
      if (text === null) rmSync(full, { recursive: true, force: true });
      else {
        mkdirSync(path.dirname(full), { recursive: true });
        writeFileSync(full, typeof text === "string" ? text : stringify(text));
      }
    }
  };

  const edits = () => {
    const before = treeOf(root);
    const edited = changes(known, before);
    return { before, files: Object.keys(edited).length === 0 ? {} : { files: edited } };
  };

  // The folder a base tree is laid out in is named at random, and each engine has its own inside.
  const said = (text) =>
    undated(text)
      .replaceAll(root, "<repo>")
      .replace(/[^\s:'"`(]*\/goodbones-base-[A-Za-z0-9]+(?:\/tree\b)?/gu, "<base>");

  const play1 = ({ cwd = "", env = {} }, args) => {
    const { before, files: edited } = edits();
    // The answer is the one a cold cache gives.
    rmSync(path.join(root, cwd, CACHE), { recursive: true, force: true });
    const done = spawnSync(
      bin.endsWith(".js") ? process.execPath : bin,
      [...(bin.endsWith(".js") ? [bin] : []), ...args],
      {
        cwd: path.join(root, cwd),
        encoding: "utf8",
        env: { ...ENV, ...env, ARCHITECTURE_NOW: now },
      },
    );
    // A manifest refused by mistake would compare one sentence at every step.
    if (!refused && /Invalid:|Error: campaign/u.test(done.stderr)) {
      throw new Error(`${name}: ${done.stderr}`);
    }
    const after = treeOf(root);
    known = after;
    steps.push({
      ...edited,
      now,
      ...(cwd === "" ? {} : { cwd }),
      ...(Object.keys(env).length === 0 ? {} : { env }),
      args,
      status: done.status,
      stdout: said(done.stdout),
      stderr: said(done.stderr),
      wrote: changes(before, after),
    });
    return done;
  };

  const git = (...args) => {
    const { before, files: edited } = edits();
    const done = spawnSync("git", args, {
      cwd: root,
      encoding: "utf8",
      env: { ...ENV, ...IDENTITY, GIT_AUTHOR_DATE: now, GIT_COMMITTER_DATE: now },
    });
    if (done.status !== 0) throw new Error(`${name}: git ${args.join(" ")}: ${done.stderr}`);
    const after = treeOf(root);
    known = after;
    steps.push({ ...edited, now, git: args, wrote: changes(before, after) });
  };

  try {
    write({ "tsconfig.json": "{}\n", ...files });
    play({
      write,
      git,
      commit: (subject) => {
        git("add", "-A");
        git("commit", "-q", "--allow-empty", "-m", subject);
      },
      at: (instant) => {
        now = instant;
      },
      read: (at) => readFileSync(path.join(root, at), "utf8"),
      run: (...args) => play1({}, args),
      runIn: (env, ...args) => play1({ env }, args),
      runAt: (cwd, ...args) => play1({ cwd }, args),
    });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }

  scenarios.push({ name, steps });
};

export const manifest = (campaigns, extra = {}) => ({
  resolve: {
    scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
    unresolved: "off",
  },
  campaigns,
  tree: { "src/": { layout: "open", children: {} } },
  ...extra,
});

export const campaign = (objectives, extra = {}) => ({
  title: "A campaign",
  why: "Because of the mud.",
  how: "Dig.",
  scope: ["src/**"],
  staleAfter: "14d",
  objectives,
  ...extra,
});

export const syntax = (pattern, source, extra = {}) => ({
  intent: `No ${pattern}.`,
  holdout: "match",
  match: { syntax: { pattern } },
  probes: { fires: [{ path: "src/a.ts", source }] },
  ...extra,
});

export const lines = (count) =>
  Array.from({ length: count }, (_, i) => `export const a${String(i)} = ${String(i)};`).join("\n") +
  "\n";

export const finish = (fixture) => {
  const out = path.join(self, "crates/goodbones-campaigns/tests/fixtures", fixture);
  if (binAt === -1) {
    writeFileSync(out, `${JSON.stringify(scenarios, null, 2)}\n`);
    console.log(
      `${String(scenarios.length)} scenarios, ${String(scenarios.reduce((n, one) => n + one.steps.length, 0))} steps`,
    );
  } else {
    const expected = JSON.parse(readFileSync(out, "utf8"));
    let differ = 0;
    scenarios.forEach(({ name, steps }, i) => {
      steps.forEach((step, j) => {
        const want = expected[i]?.steps[j];
        if (JSON.stringify(step) === JSON.stringify(want)) return;
        differ += 1;
        console.log(
          `${name} · ${(step.args ?? ["git", ...step.git]).join(" ")}\n${JSON.stringify({ want, step }, null, 2)}`,
        );
      });
    });
    console.log(`${String(differ)} steps differ`);
    process.exitCode = differ === 0 ? 0 : 1;
  }
};
