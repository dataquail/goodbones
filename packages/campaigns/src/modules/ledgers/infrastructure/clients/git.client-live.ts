import { execFileSync } from "node:child_process";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readlinkSync,
  realpathSync,
  rmSync,
  statSync,
  symlinkSync,
} from "node:fs";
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
// quoted unless it is ASCII, so that no path holds a line break.
//
// `repoRoot` is the manifest's folder, which may lie below the top of the git
// repository, and every path here is relative to it. Git is not of one mind
// about that: a diff and a log answer from the top unless given `--relative`,
// `<commit>:<path>` is read from there unless the path starts with `./`, and
// `ls-tree` drops what is outside the folder's own name unless given
// `--full-tree`. `ls-files` and a pathspec are relative to the folder already.
const PATHS = ["-c", "core.quotePath=true", "-c", "diff.relative=false"];

// How it prints a diff, likewise: `parseDiff` reads this form and no other,
// and where the hunks fall is part of what the nudge answers. The values are
// git's own defaults. The algorithm is a flag because a file's attributes win
// over the configuration; the heuristic is not, since older gits refuse it.
const DIFF = [
  "-c",
  "diff.indentHeuristic=true",
  "diff",
  "--relative",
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

// Where `repoRoot` lies in its git repository: `""` at the top, else the
// folders down to it, each ending in `/`. Only the line's own end is dropped,
// since a folder's name may end in a space.
export const prefixOf = (repoRoot: string): string =>
  git(repoRoot, ["rev-parse", "--show-prefix"]).replace(/\r?\n$/, "");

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

// What `commit` holds, or what it holds under `paths`, laid out in `into`. git
// writes the archive to a file and tar reads it, rather than one piped to the
// other: no shell sees a name, and either program's failure is seen.
const layOut = (
  top: string,
  commit: string,
  into: string,
  config: ReadonlyArray<string>,
  paths: ReadonlyArray<string>,
): void => {
  const archive = `${into}.tar`;
  run("git", [...config, "archive", "--format=tar", `--output=${archive}`, commit, ...paths], top);
  // Named relative to the folder: some tars read `C:` as a host.
  run("tar", ["-x", "-f", `../${path.basename(archive)}`], into);
  rmSync(archive);
};

// The configuration that turns off every filter a `.gitattributes` may name
// (git-lfs is one), for the files of a commit that are laid out to be resolved
// through and not read. Empty where none is set up.
const withoutFilters = (repoRoot: string): ReadonlyArray<string> => {
  let keys = "";

  try {
    keys = git(repoRoot, ["config", "--null", "--name-only", "--get-regexp", "^filter\\."]);
  } catch {
    // how git says that there is none
  }

  const drivers = new Set(
    keys.split("\0").flatMap((key) => /^(filter\..+)\.[^.]+$/s.exec(key)?.[1] ?? []),
  );

  return [...drivers].flatMap((driver) =>
    ["smudge=", "process=", "required=false"].flatMap((set) => ["-c", `${driver}.${set}`]),
  );
};

// Where the laid-out tree has what a link of the checkout leads to. A link
// that leads into the repository, and not into a `node_modules` of it, leads to
// a workspace package: the base tree's copy of it, not the checkout's, is what
// an import of it resolved to there. `undefined` where the link leads elsewhere,
// and `null` where the package is newer than the commit, so it is left out: the
// import resolved to nothing there either.
const inTree = (link: string, top: string, tree: string): string | null | undefined => {
  let real: string;

  try {
    real = realpathSync(link);
  } catch {
    return undefined;
  }

  const relative = path.relative(top, real);
  const parts = relative.split(path.sep);

  if (relative === "" || parts[0] === ".." || path.isAbsolute(relative)) return undefined;

  if (parts.includes("node_modules")) return undefined;
  const there = path.join(tree, relative);

  return lstatSync(there, { throwIfNoEntry: false }) === undefined ? null : there;
};

const link = (target: string, at: string): void => {
  const folder = statSync(target, { throwIfNoEntry: false })?.isDirectory() ?? false;
  symlinkSync(target, at, folder ? "dir" : "file");
};

// The entries of a `node_modules` of the checkout, each linked into `copy` one
// by one, so that a workspace package's link leads into the laid-out tree
// (`inTree`). An `@scope` folder is opened, as a package manager lays a scoped
// package out. Nothing deeper is: pnpm's `.pnpm` holds links of the same kind,
// but only a file under `.pnpm` looks up through them, and no file of the tree
// is under it.
const linkEntries = (
  modules: string,
  copy: string,
  top: string,
  tree: string,
  scoped: boolean,
): void => {
  mkdirSync(copy);

  for (const name of readdirSync(modules)) {
    const from = path.join(modules, name);
    const held = lstatSync(from, { throwIfNoEntry: false });

    if (held === undefined) continue;

    if (!scoped && name.startsWith("@") && held.isDirectory()) {
      linkEntries(from, path.join(copy, name), top, tree, true);
      continue;
    }

    const there = held.isSymbolicLink() ? inTree(from, top, tree) : undefined;

    if (there === null) continue;
    link(there ?? from, path.join(copy, name));
  }
};

// The `node_modules` of a folder of the checkout, beside that folder's copy.
// One the commit holds is the commit's. If that is a link with nothing behind
// it, because it led out of the repository or to what git does not track, it
// is made to lead where it does from the checkout. Either way it is laid out
// entry by entry (`linkEntries`).
const linkModules = (checkout: string, copy: string, top: string, tree: string): void => {
  const entry = path.join(copy, "node_modules");
  const held = lstatSync(entry, { throwIfNoEntry: false });

  if (held !== undefined && (!held.isSymbolicLink() || existsSync(entry))) return;
  const modules = path.resolve(checkout, held === undefined ? "node_modules" : readlinkSync(entry));

  if (statSync(modules, { throwIfNoEntry: false })?.isDirectory() !== true) return;
  rmSync(entry, { force: true });
  linkEntries(modules, entry, top, tree, false);
};

// Every folder of the laid-out tree, from the top: where the checkout has a
// `node_modules` beside one, so does the copy. A workspace keeps one in each of
// its packages, and git tracks none of them. Neither a `node_modules` the
// commit holds nor a link is gone into.
const linkEveryModules = (checkout: string, copy: string, top: string, tree: string): void => {
  linkModules(checkout, copy, top, tree);

  for (const one of readdirSync(copy, { withFileTypes: true })) {
    if (!one.isDirectory() || one.name === "node_modules") continue;
    const name = one.name;
    linkEveryModules(path.join(checkout, name), path.join(copy, name), top, tree);
  }
};

// The tree at `ref`, materialized in a temporary directory with each of the
// checkout's `node_modules` linked beside the folder that has it, entry by
// entry, so the packs resolve as they would in the checkout, but a workspace
// package to the commit's copy of it. The exact mode of the nudge evaluates it
// whole; the caller disposes of it. Below the top of the repository the whole
// commit is laid out and `root` is the folder inside it, with every
// `node_modules` on the way down: a tsconfig extends one above it, and a
// package may be installed there. What is outside the folder is laid out
// without its filters, so that one that fails there fails nothing here.
export const materializeTree = (
  repoRoot: string,
  ref: string,
): { readonly root: string; readonly dispose: () => void } => {
  const commit = commitOf(repoRoot, ref);
  const folder = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-base-")));
  const tree = path.join(folder, "tree");

  const dispose = (): void => {
    rmSync(folder, { recursive: true, force: true });
  };

  try {
    const prefix = prefixOf(repoRoot);

    const top =
      prefix === ""
        ? repoRoot
        : git(repoRoot, ["rev-parse", "--show-toplevel"]).replace(/\r?\n$/, "");

    mkdirSync(tree);
    const bare = prefix === "" ? [] : withoutFilters(repoRoot);
    layOut(top, commit, tree, bare, []);

    // The folder's own files again, as its filters have them. Asked for from
    // the top, since git run in the folder would match the attributes against
    // paths without its name; and only if the commit has it, since git fails on
    // a path that matches nothing.
    if (bare.length > 0 && fileSystemAt(repoRoot, commit).exists("")) {
      layOut(top, commit, tree, [], [`:(top,literal)${prefix.slice(0, -1)}`]);
    }

    let at = "";

    for (const name of ["", ...prefix.split("/").slice(0, -1)]) {
      at = path.join(at, name);
      const here = path.join(tree, at);

      // A link would lead out of the tree, and into what is not the commit's.
      if (lstatSync(here, { throwIfNoEntry: false })?.isSymbolicLink() === true) {
        throw new Error(`${at} is a symbolic link at ${commit}`);
      }

      // The folder may be newer than the commit.
      mkdirSync(here, { recursive: true });
    }

    linkEveryModules(realpathSync(top), tree, realpathSync(top), tree);

    return { root: path.join(tree, at), dispose };
  } catch (cause) {
    dispose();
    throw cause;
  }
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
    "--relative",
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

      return commit === null ? null : git(repoRoot, [...command, `${commit}:./${file}`]);
    } catch {
      return null;
    }
  };

  return {
    exists: (file) => ask(["cat-file", "-e"], file) !== null,
    readText: (file) => ask(["show"], file),
    list: (dir) =>
      (ask(["ls-tree", "--full-tree", "--name-only"], dir) ?? "")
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
