import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  renameSync,
  rmSync,
  symlinkSync,
  watch,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { describe, expect, type ExpectStatic, it } from "vitest";

import { isRelevant, watchFolders, type WatchMode,watchRepository } from "./watch.js";

// Which changes redraw: source of the policy's languages, any manifest, the
// ledgers — and nothing under a directory the walk never enters.

describe("isRelevant", () => {
  const extensions = [".ts", ".tsx"];
  const ledgerDir = ".architecture-campaigns";

  it("takes source files by extension", () => {
    expect(isRelevant("packages/core/src/index.ts", extensions, ledgerDir)).toBe(true);
    expect(isRelevant("packages/app/x.tsx", extensions, ledgerDir)).toBe(true);
    expect(isRelevant("README.md", extensions, ledgerDir)).toBe(false);
    expect(isRelevant("packages/core/src/index.go", extensions, ledgerDir)).toBe(false);
  });

  it("takes every manifest file, root or included, in any form", () => {
    expect(isRelevant("architecture.yaml", extensions, ledgerDir)).toBe(true);
    expect(isRelevant("packages/core/architecture.yaml", extensions, ledgerDir)).toBe(true);
    expect(isRelevant("architecture.json", extensions, ledgerDir)).toBe(true);
    expect(isRelevant("architecture.config.mjs", extensions, ledgerDir)).toBe(true);
    expect(isRelevant("other.yaml", extensions, ledgerDir)).toBe(false);
  });

  it("takes the ledgers", () => {
    expect(isRelevant(".architecture-campaigns/x/y.json", extensions, ledgerDir)).toBe(true);
    expect(isRelevant(".architecture-campaigns", extensions, ledgerDir)).toBe(true);
    expect(isRelevant(".architecture-baseline.json", extensions, ledgerDir)).toBe(false);
  });

  it("ignores what the walk never enters", () => {
    expect(isRelevant("node_modules/x/index.ts", extensions, ledgerDir)).toBe(false);
    expect(isRelevant("packages/core/build/esm/index.ts", extensions, ledgerDir)).toBe(false);
    expect(isRelevant(".git/index.ts", extensions, ledgerDir)).toBe(false);
  });
});

// A commit changes no file the walk sees. Git moves `HEAD` and the index by
// renaming a lock file over them, which is what this does.
describe("watchRepository", () => {
  it(
    "reports a file it was asked to watch as well, replaced the way git replaces one",
    {
      timeout: 30_000,
    },
    async () => {
      const scratch = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-watch-")));
      const index = path.join(scratch, "index");
      writeFileSync(index, "one");
      writeFileSync(path.join(scratch, "ORIG_HEAD"), "x");
      const seen: Array<ReadonlyArray<string>> = [];

      const stop = watchRepository({
        repoRoot: scratch,
        extensions: [".ts"],
        ledgerDir: ".architecture-campaigns",
        also: [index],
        debounceMs: 20,
        onChange: (files) => {
          seen.push(files);
        },
      });

      try {
        // A watcher takes a moment to start, and a change made before it has
        // is not reported. So the replacement is made again until one is
        // seen, as a second commit would be.
        await expect
          .poll(
            () => {
              // A neighbour it was not asked about says nothing.
              writeFileSync(path.join(scratch, "ORIG_HEAD"), "y");
              writeFileSync(path.join(scratch, "index.lock"), "two");
              renameSync(path.join(scratch, "index.lock"), index);

              return seen.flat();
            },
            { timeout: 20_000, interval: 100 },
          )
          .toEqual(expect.arrayContaining([index]));
        expect(seen.flat().every((file) => file === index)).toBe(true);
      } finally {
        stop();
        rmSync(scratch, { force: true, recursive: true });
      }
    },
  );
});

// A file replaced in one step — removed and made again, or a new one renamed
// over it, as an editor saves — and then edited in place is still reported.
// Node's recursive watcher on Linux keeps the replaced file's watch, which
// reports nothing again (#241); the default mode there is a watch per folder.
// Each case runs in the platform's default and in the folder mode, so the
// folder mode is run on macOS too.
describe("watchRepository, a file replaced in one step", () => {
  // The default is the platform's: the native watcher on macOS and Windows,
  // the folders elsewhere. `native` is not named, since on Linux it is the
  // watcher this exists to replace.
  const modes: ReadonlyArray<WatchMode | undefined> = [undefined, "folders"];
  const ledger = ".architecture-campaigns/c/kept.json";
  // An edit is taken as reported once three reports after it name the file:
  // the events of what came before it are one report at most, debounced.
  const REPORTS = 3;

  type Watching = {
    readonly scratch: string;
    // Does `make` until `file` is named by `times` reports since the case began.
    readonly until: (make: () => void, file: string, times?: number) => Promise<void>;
    readonly seen: () => ReadonlyArray<string>;
  };

  const watching = async (
    poll: ExpectStatic,
    mode: WatchMode | undefined,
    body: (watching: Watching) => Promise<void>,
  ): Promise<void> => {
    const scratch = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-watch-")));
    mkdirSync(path.join(scratch, ".architecture-campaigns/c"), { recursive: true });
    writeFileSync(path.join(scratch, ledger), "{}");
    const reports: Array<ReadonlyArray<string>> = [];
    let from = 0;

    const stop = watchRepository({
      repoRoot: scratch,
      extensions: [".ts"],
      ledgerDir: ".architecture-campaigns",
      debounceMs: 20,
      mode,
      onChange: (files) => {
        reports.push(files);
      },
    });

    const mark = (): void => {
      from = reports.length;
    };

    const until = async (make: () => void, file: string, times = 1): Promise<void> => {
      await poll
        .poll(
          () => {
            make();

            return reports.slice(from).filter((files) => files.includes(file)).length;
          },
          { timeout: 20_000, interval: 100 },
        )
        .toBeGreaterThanOrEqual(times);
    };

    try {
      // A change made before the watcher has started is not reported (on
      // macOS a folder made then is never watched): the ledger is written
      // until it is seen, and the case starts after.
      await until(() => {
        writeFileSync(path.join(scratch, ledger), "{}");
      }, ledger);
      mark();
      await body({ scratch, seen: () => reports.slice(from).flat(), until });
    } finally {
      stop();
      rmSync(scratch, { force: true, recursive: true });
    }
  };

  const replacements: ReadonlyArray<[string, (file: string) => void]> = [
    [
      "removed and written in one tick",
      (file) => {
        rmSync(file, { force: true });
        writeFileSync(file, '{"replaced":true}');
      },
    ],
    [
      "renamed over",
      (file) => {
        writeFileSync(`${file}.tmp`, '{"replaced":true}');
        renameSync(`${file}.tmp`, file);
      },
    ],
  ];

  for (const mode of modes) {
    for (const [how, replace] of replacements) {
      it(
        `reports an edit in place after the file was ${how} (${mode ?? "default"})`,
        { timeout: 60_000 },
        (context) =>
          watching(context.expect, mode, async ({ scratch, until }) => {
            const file = path.join(scratch, ledger);
            // What the replacement itself reports is at most one report.
            replace(file);
            let edits = 0;
            await until(
              () => {
                edits += 1;
                writeFileSync(file, `{"edit":${edits}}`);
              },
              ledger,
              REPORTS,
            );
          }),
      );
    }

    it(
      `reports a file in a folder made after the watch began (${mode ?? "default"})`,
      { timeout: 60_000 },
      (context) =>
        watching(context.expect, mode, async ({ scratch, seen, until }) => {
          // On macOS a folder made while the watch on its parent is being
          // set up can go unreported, and then unwatched: a fresh folder is
          // made until one is seen (on Linux the first is).
          let made = 0;
          await context.expect
            .poll(
              () => {
                made += 1;
                const file = path.join(scratch, `src${made}/deep/x.ts`);
                mkdirSync(path.dirname(file), { recursive: true });
                writeFileSync(file, "export {};");

                return seen().find((one) => one.endsWith("/deep/x.ts"));
              },
              { timeout: 20_000, interval: 100 },
            )
            .toBeDefined();
          const found = seen().find((one) => one.endsWith("/deep/x.ts")) ?? "";
          let edits = 0;
          // Then the file in it is edited in place.
          await until(
            () => {
              edits += 1;
              writeFileSync(path.join(scratch, found), `export const x = ${edits};`);
            },
            found,
            REPORTS + 1,
          );
        }),
    );
  }

  it(
    "reports a folder's files again after it was removed and made again",
    { timeout: 60_000 },
    (context) =>
      watching(context.expect, "folders", async ({ scratch, seen, until }) => {
        const folder = path.join(scratch, ".architecture-campaigns/c");
        // In one tick, as the file in the cases above.
        rmSync(folder, { force: true, recursive: true });
        mkdirSync(folder);
        let edits = 0;
        await until(
          () => {
            edits += 1;
            writeFileSync(path.join(folder, "kept.json"), `{"edit":${edits}}`);
          },
          ledger,
          REPORTS,
        );
        // The removed folder's own watch, which names the folder itself, is
        // not taken for a file in it.
        context.expect(seen()).not.toContain(".architecture-campaigns/c/c");
      }),
  );

  it("watches no folder the walk never enters, and follows no link", () => {
    const scratch = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-watch-")));
    mkdirSync(path.join(scratch, "node_modules/x"), { recursive: true });
    mkdirSync(path.join(scratch, "build"));
    mkdirSync(path.join(scratch, "src/deep"), { recursive: true });
    // A link back to the root: following it would never end.
    symlinkSync(scratch, path.join(scratch, "src/loop"));
    const started: Array<string> = [];

    const watcher = watchFolders(
      scratch,
      () => undefined,
      (folder, listener) => {
        started.push(path.relative(scratch, folder).split(path.sep).join("/"));

        return watch(folder, listener);
      },
    );

    try {
      expect(started.sort()).toEqual(["", "src", "src/deep"]);
    } finally {
      watcher.close();
      rmSync(scratch, { force: true, recursive: true });
    }
  });
});
