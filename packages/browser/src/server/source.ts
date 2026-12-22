import * as path from "node:path";

import { collect, type Collected, type CollectOptions } from "./collect.js";
import { hostCampaigns, ledgerDirNamed } from "./compose.js";
import { watchRepository } from "./watch.js";

// What the handler serves: the two models, computed once and kept until the
// repository changes, and a feed of those changes for the page to refetch on.

export type Change = { readonly files: ReadonlyArray<string>; readonly at: string };

export type Source = {
  readonly current: () => Promise<Collected>;
  readonly subscribe: (listener: (change: Change) => void) => () => void;
  readonly invalidate: (files: ReadonlyArray<string>) => void;
  readonly live: boolean;
  readonly close: () => void;
};

export type SourceOptions = CollectOptions & {
  readonly watch?: boolean | undefined;
  readonly debounceMs?: number | undefined;
  // For tests: what to compute instead of walking the repository.
  readonly compute?: (() => Promise<Collected>) | undefined;
};

const DEFAULT_LEDGER_DIR = ".architecture-campaigns";

// `./kept/` as the watcher reports what is under it.
const watchedDir = (dir: string): string => path.posix.normalize(dir).replace(/\/$/, "");

export const makeSource = (options: SourceOptions): Source => {
  const listeners = new Set<(change: Change) => void>();
  let cached: Promise<Collected> | null = null;
  let ledgerDir = DEFAULT_LEDGER_DIR;

  // The watch is pointed at the manifest's ledger directory before the
  // ledgers are read, not once they have been: one that cannot be read fails
  // the load, and its repair is the change to report. A manifest that cannot
  // say leaves the last answer, and its own repair is watched anyway.
  const aim = async (): Promise<void> => {
    const named = await ledgerDirNamed(options.repoRoot, options.configFilename);

    if (named !== null) ledgerDir = watchedDir(named ?? DEFAULT_LEDGER_DIR);
  };

  // The policy is loaded again on every change, so a warning is said on
  // stderr when what is said changes, not at each load.
  let said = "";

  const sayOnce = (warnings: ReadonlyArray<string>): void => {
    const now = warnings.join("\n");

    if (now === said) return;
    said = now;

    for (const warning of warnings) process.stderr.write(`warning: ${warning}\n`);
  };

  const load = options.compute ?? (() => collect({ ...options, onWarnings: sayOnce }));

  const compute = async (): Promise<Collected> => {
    if (options.watch === true) await aim();

    return load();
  };

  const current = (): Promise<Collected> => {
    if (cached === null) {
      const started = compute();
      cached = started;
      started.then(
        // The policy that loaded has the last word on where its ledgers are.
        // One the repository has changed under since does not.
        ({ campaigns }) => {
          if (cached === started) ledgerDir = watchedDir(campaigns.ledgerDir);
        },
        // A failed computation is not kept: the next request tries again,
        // after the author has fixed the manifest.
        () => {
          if (cached === started) cached = null;
        },
      );
    }

    return cached;
  };

  const invalidate = (files: ReadonlyArray<string>): void => {
    cached = null;
    const change: Change = { files, at: new Date().toISOString() };

    for (const listener of listeners) listener(change);
  };

  let stopWatching: (() => void) | null = null;
  let closed = false;

  if (options.watch === true) {
    const watching = (also: ReadonlyArray<string>): void => {
      if (closed) return;
      stopWatching = watchRepository({
        repoRoot: options.repoRoot,
        extensions: [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"],
        ledgerDir: () => ledgerDir,
        also,
        debounceMs: options.debounceMs,
        onChange: invalidate,
      });
    };

    // One watch, started once git's paths are known: starting it before and
    // again after would walk the tree twice, and lose what changed between.
    void (async () => {
      // A commit redraws too, when the campaigns family is there to say what
      // the working tree's nudge against `HEAD` is.
      const git = await hostCampaigns()
        .then(({ host }) => host.gitPaths(options.repoRoot))
        .catch(() => null);

      watching(git === null ? [] : [git.head, git.index]);
      await current();
    })().catch(() => {
      // The failure is the next request's to report, and the watch stands:
      // the repair of what failed is the next change.
    });
  }

  return {
    current,
    subscribe: (listener) => {
      listeners.add(listener);

      return () => listeners.delete(listener);
    },
    invalidate,
    live: options.watch === true,
    close: () => {
      closed = true;
      stopWatching?.();
      listeners.clear();
    },
  };
};
