import { type Dirent, type FSWatcher, lstatSync, readdirSync, watch } from "node:fs";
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

const IGNORED = ["node_modules", ".git", "build", "dist", ".nx", ".astro", "coverage"];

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

// The tree, one watch per folder, the folders the walk never enters left out.
// A folder made later is watched when its parent reports it, and the files
// already in it are reported, since they may be written before its watch is.
// A symbolic link is never followed: a loop, or a link out of the repository,
// is not watched. Returned as one watcher, which closes them all.
const watchFolders = (root: string, report: (file: string) => void): Pick<FSWatcher, "close"> => {
  const folders = new Map<string, { readonly watcher: FSWatcher; readonly ino: number }>();
  let warned = false;
  let closed = false;

  const relative = (absolute: string): string =>
    path.relative(root, absolute).split(path.sep).join("/");

  const unwatch = (folder: string): void => {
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
      // Its inode, read before the watch, so that a folder replaced since
      // is taken for the new one it is.
      const { ino } = lstatSync(folder);

      const watcher = watch(folder, (_event, filename) => {
        if (filename === null) {
          // A folder that cannot name what changed in it: look again.
          scan(folder, true);
        } else {
          changedIn(folder, String(filename));
        }
      });

      watcher.on("error", () => {
        // The folder is gone, or no longer watchable: its parent says which.
        unwatch(folder);
      });
      folders.set(folder, { watcher, ino });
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
    let stats;

    try {
      stats = lstatSync(child, { throwIfNoEntry: false });
    } catch {
      stats = undefined;
    }

    if (stats === undefined || !stats.isDirectory()) {
      // Gone, or a folder replaced by a file or a link.
      unwatch(child);
    } else if (!isIgnored(name)) {
      // A folder replaced in one step keeps the watch of the one it
      // replaced, which reports nothing again: it is watched afresh.
      if (folders.get(child)?.ino !== stats.ino) unwatch(child);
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
