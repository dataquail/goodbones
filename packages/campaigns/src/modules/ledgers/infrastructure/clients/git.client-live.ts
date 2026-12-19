import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import type { FileSystem } from "@goodbones/core";

import type { Commit } from "../../domain/git/commit.value-object.js";
import { type Diff, parseDiff, WHOLE } from "../../domain/git/diff.value-object.js";
import { pathOf, pathsOf } from "../../domain/git/quoted-path.value-object.js";
import type { GitClient } from "../../domain/ports/clients/git.client.js";

// The git client over the `git` binary, run in the repository it is told
// to read. Each member is also exported on its own, as the family's barrel
// has always offered them, for a host that reads git without a policy.

// git exports GIT_DIR, GIT_WORK_TREE, GIT_INDEX_FILE and friends into the
// environment of every hook it runs, and those WIN OVER `cwd`. Everything here
// is told which repository to read — `repoRoot` — so inheriting them would make
// the nudge silently read whichever repository invoked the hook rather than the
// one it was pointed at. That is not theoretical: `campaigns status --changed`
// is designed to run from a pre-commit hook.
//
// Stripped, so `cwd` governs. In the ordinary case — a hook on the same
// repository the tool was pointed at — this changes nothing.
//
// `GIT_DIFF_OPTS` is the one that is not about which repository: it wins over
// `-U0`, and no flag wins over it.
const AMBIENT_GIT = [
  "GIT_DIR",
  "GIT_WORK_TREE",
  "GIT_INDEX_FILE",
  "GIT_COMMON_DIR",
  "GIT_OBJECT_DIRECTORY",
  "GIT_ALTERNATE_OBJECT_DIRECTORIES",
  "GIT_NAMESPACE",
  "GIT_PREFIX",
  "GIT_CEILING_DIRECTORIES",
  "GIT_QUARANTINE_PATH",
  "GIT_DIFF_OPTS",
];

// Every git run here reads. `GIT_OPTIONAL_LOCKS=0` keeps a read from
// refreshing the index as a side effect — which a host watching the index
// for commits would see as a change of its own making.
export const gitEnv = (): NodeJS.ProcessEnv => ({
  ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !AMBIENT_GIT.includes(key))),
  GIT_OPTIONAL_LOCKS: "0",
});

// How git prints a path, whatever the configuration of whoever runs this:
// from the top of the repository, and quoted unless it is ASCII, so that no
// path holds a line break.
const PATHS = ["-c", "core.quotePath=true", "-c", "diff.relative=false"];

// How it prints a diff, likewise: `parseDiff` reads this form and no other,
// and where the hunks fall is part of what the nudge answers. The values are
// git's own defaults. The algorithm is a flag because a file's attributes win
// over the configuration; the heuristic is not, since older gits refuse it.
const DIFF = [
  "-c",
  "diff.indentHeuristic=true",
  "diff",
  "-U0",
  "--diff-algorithm=myers",
  "--inter-hunk-context=0",
  "--no-color",
  "--no-ext-diff",
  "--no-textconv",
  "--src-prefix=a/",
  "--dst-prefix=b/",
  "--submodule=short",
  "--ignore-submodules=untracked",
  "-M",
  "-l1000",
];

const git = (repoRoot: string, args: ReadonlyArray<string>): string =>
  execFileSync("git", [...PATHS, ...args], {
    cwd: repoRoot,
    encoding: "utf8",
    env: gitEnv(),
    stdio: ["ignore", "pipe", "ignore"],
    maxBuffer: 256 * 1024 * 1024,
  });

// Where git keeps `HEAD` and the index for this working tree, absolute. A
// commit, a checkout and a `git add` change nothing a walk of the tree sees,
// and each changes what a diff against `HEAD` says, so a host that redraws
// on change watches these two. A linked worktree keeps them outside its own
// folder, which is why git is asked rather than `.git/` assumed. `null`
// where git does not answer.
export const gitPathsOf = (
  repoRoot: string,
): { readonly head: string; readonly index: string } | null => {
  try {
    const at = (name: string): string =>
      path.resolve(repoRoot, git(repoRoot, ["rev-parse", "--git-path", name]).trim());

    return { head: at("HEAD"), index: at("index") };
  } catch {
    return null;
  }
};

// The commit a ref names, found first so that git is given the sha alone: a
// name that starts with `-` is read as an option, and a branch may hold any
// character a shell acts on. Only a short sha, which a blob or a tree may
// share, is asked for again as a commit: the hint's brace would close
// `HEAD@{2`, and `:/text^{commit}` is a search for that very text.
export const commitOf = (repoRoot: string, ref: string): string => {
  const objectOf = (name: string): string | null => {
    try {
      const found = git(repoRoot, ["rev-parse", "--verify", "--quiet", name]).trim();

      return /^[0-9a-f]+$/.test(found) ? found : null;
    } catch {
      return null;
    }
  };

  const short = /^[0-9a-f]{4,}$/i.test(ref) ? ref : null;
  const named = /^(-|$)/.test(ref) ? null : (objectOf(ref) ?? short);
  const commit = named === null ? null : objectOf(`${named}^{commit}`);

  if (commit === null) throw new Error(`"${ref}" names no commit here`);

  return commit;
};

// The diff of the working tree against `base` (or HEAD), untracked files
// included as added whole.
export const readDiff = (repoRoot: string, base: string | null): Diff => {
  const against = commitOf(repoRoot, base ?? "HEAD");

  const parsed = parseDiff(git(repoRoot, [...DIFF, against, "--"]));

  const untracked = pathsOf(
    git(repoRoot, ["ls-files", "--others", "--exclude-standard"]).split("\n"),
  );

  for (const file of untracked) {
    if (parsed.touched.has(file)) continue;
    parsed.touched.set(file, [WHOLE]);
    parsed.added.push(file);
  }

  return {
    base,
    touched: parsed.touched,
    deleted: parsed.deleted,
    added: [...new Set(parsed.added)].sort(),
  };
};

// A program run for what it writes. Its own words are in what is thrown when
// it fails. GNU tar would add what `TAR_OPTIONS` holds to its arguments.
const run = (program: string, args: ReadonlyArray<string>, cwd: string): void => {
  execFileSync(program, args, {
    cwd,
    env: { ...gitEnv(), TAR_OPTIONS: undefined },
    stdio: ["ignore", "ignore", "pipe"],
    maxBuffer: 256 * 1024 * 1024,
  });
};

// The tree at `ref`, materialized in a temporary directory with the
// repository's `node_modules` linked beside it, so the packs resolve as
// they would in the checkout. The exact mode of the nudge evaluates it
// whole; the caller disposes of it. git writes the archive to a file and tar
// reads it, rather than one piped to the other: no shell sees the ref, and
// either program's failure is seen.
export const materializeTree = (
  repoRoot: string,
  ref: string,
): { readonly root: string; readonly dispose: () => void } => {
  const commit = commitOf(repoRoot, ref);
  const folder = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-base-")));
  const root = path.join(folder, "tree");
  const archive = path.join(folder, "tree.tar");

  const dispose = (): void => {
    rmSync(folder, { recursive: true, force: true });
  };

  try {
    mkdirSync(root);
    run("git", ["archive", "--format=tar", `--output=${archive}`, commit], repoRoot);
    // Named relative to the tree: some tars read `C:` as a host.
    run("tar", ["-x", "-f", "../tree.tar"], root);
    rmSync(archive);
    const modules = path.join(repoRoot, "node_modules");

    if (existsSync(modules) && !existsSync(path.join(root, "node_modules"))) {
      symlinkSync(modules, path.join(root, "node_modules"), "dir");
    }
  } catch (cause) {
    dispose();
    throw cause;
  }

  return { root, dispose };
};

// The commits that touched any of these paths, oldest first.
export const commitsTouching = (
  repoRoot: string,
  paths: ReadonlyArray<string>,
  since: string | null,
): ReadonlyArray<Commit> => {
  const range = since === null ? [] : [`${commitOf(repoRoot, since)}..HEAD`];

  const log = git(repoRoot, [
    "log",
    "--reverse",
    "--format=%x00%H%x09%aI%x09%s",
    "--name-only",
    ...range,
    "--",
    ...paths,
  ]);

  const commits: Array<Commit> = [];

  for (const block of log.split("\u0000")) {
    if (block.trim() === "") continue;
    const [head = "", ...rest] = block.split("\n");
    const [sha = "", at = "", ...subject] = head.split("\t");
    commits.push({
      sha,
      at,
      subject: subject.join("\t"),
      files: pathsOf(rest),
    });
  }

  return commits;
};

// The tree at `ref`, read as the core reads any file. A path absent there
// does not exist, reads as `null` and lists nothing, and so does every path
// where the ref names no commit. The ref is resolved once, at the first read.
export const fileSystemAt = (repoRoot: string, ref: string): FileSystem => {
  let commit: string | null | undefined;

  const ask = (command: ReadonlyArray<string>, file: string): string | null => {
    try {
      if (commit === undefined) {
        commit = null;
        commit = commitOf(repoRoot, ref);
      }

      return commit === null ? null : git(repoRoot, [...command, `${commit}:${file}`]);
    } catch {
      return null;
    }
  };

  return {
    exists: (file) => ask(["cat-file", "-e"], file) !== null,
    readText: (file) => ask(["show"], file),
    list: (dir) =>
      (ask(["ls-tree", "--name-only"], dir) ?? "")
        .split("\n")
        .flatMap((one) => pathOf(one) ?? [])
        .sort(),
  };
};

// A file's text as it was at `ref`, or `null` when it did not exist there.
// Several files of one ref are read through one `fileSystemAt`.
export const textAt = (repoRoot: string, ref: string, file: string): string | null =>
  fileSystemAt(repoRoot, ref).readText(file);

// The author of a concession: `--by`, else git's user.email, else the
// GIT_AUTHOR_EMAIL the environment carries. Without one the record is
// refused rather than written blank, since the record is the point.
export const authorOf = (given: string | undefined): string | null => {
  if (given !== undefined && given !== "") return given;

  try {
    const email = execFileSync("git", ["config", "user.email"], {
      env: gitEnv(),
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();

    if (email !== "") return email;
  } catch {
    // git absent, or no email configured
  }

  const fromEnvironment = process.env.GIT_AUTHOR_EMAIL;

  return fromEnvironment === undefined || fromEnvironment === "" ? null : fromEnvironment;
};

export const makeGitClientLive = (repoRoot: string): GitClient => ({
  diff: (base) => readDiff(repoRoot, base),
  textAt: (ref, file) => textAt(repoRoot, ref, file),
  commitOf: (ref) => commitOf(repoRoot, ref),
  materializeTree: (ref) => materializeTree(repoRoot, ref),
  commitsTouching: (paths, since) => commitsTouching(repoRoot, paths, since),
  fileSystemAt: (ref) => fileSystemAt(repoRoot, ref),
});
