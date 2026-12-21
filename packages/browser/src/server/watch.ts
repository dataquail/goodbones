import {
  type Dirent,
  type FSWatcher,
  lstatSync,
  readdirSync,
  watch,
  type WatchListener,
} from "node:fs";
import * as path from "node:path";

// The repository, watched: a change to a source file, a manifest or a ledger
// is what redraws the browsers — and a commit, which changes none of those
// and still changes what the working tree is compared to. No dependency: Node's
// own watcher, recursive where the system watches recursively (macOS, Windows),
// and one watch per folder elsewhere. On Linux, Node's recursive watcher (in
// every 22.x; 24.22 and 26 replaced it) is JavaScript that watches each file
// by its path, and a file replaced in one step keeps the watch of the one it
// replaced, which reports nothing again (#241). A folder's watch reports its
// entries by name, whatever their inode. Events are debounced, since an
// editor's save is several of them.

// The folders the walk never enters (the core's walker skips the same, and
// `.nx` and `.astro`, caches, are left out too). A watch is set on none.
const IGNORED = [
  "node_modules",
  ".git",
  "build",
  "dist",
  ".next",
  "storybook-static",
  "coverage",
  ".nx",
  ".astro",
];

export type WatchOptions = {
  readonly repoRoot: string;
  // File extensions that count as source, with their dots.
  readonly extensions: ReadonlyArray<string>;
  // Repo-relative directory of the ledgers, or what answers it: the manifest
  // may name another one while the watch goes on.
  readonly ledgerDir: string | (() => string);
  // Files outside what the walk sees whose change still redraws, absolute:
  // git's `HEAD` and index, which a commit moves and nothing else does.
  readonly also?: ReadonlyArray<string> | undefined;
  readonly debounceMs?: number | undefined;
  // How the tree is watched: `native` is Node's recursive watcher, `folders`
  // one watch per folder. The default is `native` where the system watches
  // recursively itself, and `folders` elsewhere.
  readonly mode?: WatchMode | undefined;
  readonly onChange: (files: ReadonlyArray<string>) => void;
};

export type WatchMode = "native" | "folders";

const NATIVE_RECURSIVE = process.platform === "darwin" || process.platform === "win32";

const MANIFEST = /(^|\/)architecture(\.config)?\.(ya?ml|json|mjs)$/;

const isIgnored = (segment: string): boolean => IGNORED.includes(segment);

// The system's limit on watches, met: the rest of the tree is still watched.
const LIMITS = ["EMFILE", "ENFILE", "ENOSPC"];

export const isRelevant = (
  file: string,
  extensions: ReadonlyArray<string>,
  ledgerDir: string,
): boolean => {
  const segments = file.split("/");

  if (segments.some(isIgnored)) return false;

  if (MANIFEST.test(file)) return true;

  if (ledgerDir !== "" && (file === ledgerDir || file.startsWith(`${ledgerDir}/`))) return true;

  return extensions.includes(path.extname(file));
};

// A folder's identity: its inode alone is not, since a file system may give a
// folder made in one step after another was removed the freed inode.
type Identity = {
  readonly dev: number;
  readonly ino: number;
  readonly birthtimeMs: number;
  readonly directory: boolean;
};

const identityOf = (folder: string): Identity | undefined => {
  try {
    const stats = lstatSync(folder, { throwIfNoEntry: false });

    return stats === undefined
      ? undefined
      : {
          dev: stats.dev,
          ino: stats.ino,
          birthtimeMs: stats.birthtimeMs,
          directory: stats.isDirectory(),
        };
  } catch {
    return undefined;
  }
};

const same = (one: Identity | undefined, other: Identity | undefined): boolean =>
  one !== undefined &&
  other !== undefined &&
  one.dev === other.dev &&
  one.ino === other.ino &&
  one.birthtimeMs === other.birthtimeMs;

// The tree, one watch per folder, the folders the walk never enters left out.
// A folder made later is watched when its parent reports it, and the files
// already in it are reported, since they may be written before its watch is.
// A symbolic link is never followed: a loop, or a link out of the repository,
// is not watched. Returned as one watcher, which closes them all. `start` is
// Node's `watch`, or what a test counts the watches through.
export const watchFolders = (
  root: string,
  report: (file: string) => void,
  start: (folder: string, listener: WatchListener<string>) => FSWatcher = (folder, listener) =>
    watch(folder, listener),
): Pick<FSWatcher, "close"> => {
  const folders = new Map<string, { readonly watcher: FSWatcher; readonly identity: Identity }>();
  let warned = false;
  let closed = false;

  const relative = (absolute: string): string =>
    path.relative(root, absolute).split(path.sep).join("/");

  const unwatch = (folder: string): void => {
    // A folder is watched only below one that is: if this one is not,
    // nothing under it is, and the walk over every watch is not made.
    if (!folders.has(folder)) return;

    for (const [watched, { watcher }] of folders) {
      if (watched === folder || watched.startsWith(`${folder}${path.sep}`)) {
        watcher.close();
        folders.delete(watched);
      }
    }
  };

  const tooMany = (error: unknown): void => {
    if (warned) return;
    warned = true;
    const code = (error as NodeJS.ErrnoException).code ?? "";
    process.emitWarning(
      `goodbones-browser: the system's limit on watched files was met (${code}); ` +
        "folders past it are not watched, and a change in one does not redraw the page until another change does.",
      { code: "GOODBONES_WATCH_LIMIT" },
    );
  };

  const entered = (folder: string, announce: boolean): void => {
    if (closed || folders.has(folder)) return;

    try {
      // Read before the watch, so that a folder replaced since is taken for
      // the new one it is.
      const identity = identityOf(folder);

      if (identity === undefined) return;

      const watcher = start(folder, (_event, filename) => {
        // A watch left on a folder that was removed or moved names the folder
        // itself, or files at their old place: its parent's watch reports
        // the change, and closes this one.
        if (folders.get(folder)?.watcher !== watcher || !same(identityOf(folder), identity)) {
          return;
        }

        if (filename === null) {
          // A folder that cannot name what changed in it: look again.
          scan(folder, true);
        } else {
          changedIn(folder, filename);
        }
      });

      watcher.on("error", () => {
        // The folder is gone, or no longer watchable: its parent says which.
        // A late error from the watch on a folder since replaced leaves the
        // new folder's watch alone.
        if (folders.get(folder)?.watcher === watcher) unwatch(folder);
      });
      folders.set(folder, { watcher, identity });
    } catch (error) {
      if (LIMITS.includes((error as NodeJS.ErrnoException).code ?? "")) tooMany(error);

      // Gone before it was watched, or not watchable: nothing below it is.
      return;
    }

    scan(folder, announce);
  };

  const scan = (folder: string, announce: boolean): void => {
    let entries: Array<Dirent>;

    try {
      entries = readdirSync(folder, { withFileTypes: true });
    } catch {
      return;
    }

    for (const entry of entries) {
      const child = path.join(folder, entry.name);

      if (entry.isDirectory()) {
        if (!isIgnored(entry.name)) entered(child, announce);
      } else if (announce && !entry.isSymbolicLink()) {
        report(relative(child));
      }
    }
  };

  const changedIn = (folder: string, name: string): void => {
    if (closed) return;
    const child = path.join(folder, name);
    report(relative(child));
    const identity = identityOf(child);

    if (identity?.directory !== true) {
      // Gone, or a folder replaced by a file or a link.
      unwatch(child);
    } else if (!isIgnored(name)) {
      // A folder replaced in one step keeps the watch of the one it
      // replaced, which reports nothing again: it is watched afresh.
      if (!same(folders.get(child)?.identity, identity)) unwatch(child);
      entered(child, true);
    }
  };

  entered(root, false);

  return {
    close: () => {
      closed = true;

      for (const { watcher } of folders.values()) watcher.close();
      folders.clear();
    },
  };
};

export const watchRepository = (options: WatchOptions): (() => void) => {
  const delay = options.debounceMs ?? 150;
  const { ledgerDir } = options;
  const ledgersIn = typeof ledgerDir === "string" ? () => ledgerDir : ledgerDir;
  let pending = new Set<string>();
  let timer: NodeJS.Timeout | null = null;

  const flush = (): void => {
    timer = null;
    const files = [...pending].sort();
    pending = new Set();

    if (files.length > 0) options.onChange(files);
  };

  const changed = (file: string): void => {
    pending.add(file);

    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(flush, delay);
  };

  const watchers: Array<Pick<FSWatcher, "close">> = [];

  const quietly = (start: () => FSWatcher): void => {
    try {
      const watcher = start();
      watcher.on("error", () => {
        // A watcher that dies leaves the page static; the next request still
        // recomputes, so nothing is wrong, only not live.
      });
      watchers.push(watcher);
    } catch {
      // Not watchable here: the same.
    }
  };

  const report = (file: string): void => {
    if (isRelevant(file, options.extensions, ledgersIn())) changed(file);
  };

  const mode = options.mode ?? (NATIVE_RECURSIVE ? "native" : "folders");

  if (mode === "native") {
    quietly(() =>
      watch(options.repoRoot, { recursive: true }, (_event, filename) => {
        if (filename !== null) report(String(filename).split(path.sep).join("/"));
      }),
    );
  } else {
    watchers.push(watchFolders(options.repoRoot, report));
  }

  // Each extra file by its folder, since git replaces `HEAD` and the index
  // by renaming a lock file over them, and a watch on the file itself would
  // be left holding the one that was replaced.
  const folders = new Map<string, Set<string>>();

  for (const file of options.also ?? []) {
    const folder = path.dirname(file);
    folders.set(folder, new Set([...(folders.get(folder) ?? []), path.basename(file)]));
  }

  for (const [folder, names] of folders) {
    quietly(() =>
      watch(folder, (_event, filename) => {
        if (filename !== null && names.has(String(filename))) {
          changed(path.join(folder, String(filename)));
        }
      }),
    );
  }

  return () => {
    if (timer !== null) clearTimeout(timer);

    for (const watcher of watchers) watcher.close();
  };
};
