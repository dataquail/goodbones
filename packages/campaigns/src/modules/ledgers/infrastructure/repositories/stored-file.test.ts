import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { type FileSystem, makeFileSystemLive } from "@goodbones/core";
import { makeFileSystemFake } from "@goodbones/core/testing";
import * as Result from "effect/Result";
import { describe, expect, it, onTestFinished } from "vitest";

import type { Ledger } from "../../domain/ledger/ledger.root.js";
import type { MeasureLedger } from "../../domain/measure-ledger/measure-ledger.root.js";
import type { PlanRecord } from "../../domain/plan/plan.root.js";
import type { SectorRecord } from "../../domain/sector-record/sector-record.root.js";
import { makeObjectiveLedgersRepositoryLive } from "./objective-ledgers.repository-live.js";
import { makePlansRepositoryLive } from "./plans.repository-live.js";
import { makeSectorRecordsRepositoryLive } from "./sector-records.repository-live.js";
import { type LedgerStore, listStoredFiles, readStoredFile } from "./stored-file.js";

// What is there and cannot be read is never taken for absent: a save would
// write over it. Each of the three repositories is held to it, for every
// path it reads.

const LEDGER = "kept/c/o.json";
const FIRST_LAYOUT = "kept/c.json";
const RECORDS = "kept/c/sectors";
const RECORD = `${RECORDS}/scope.json`;
const PLAN = "kept/c/plan.json";
const NO_TEXT = "it is there, and the file system it is read through gives no text for it";

// Each test is given a repository root of its own.
const scratch = () => {
  const root = realpathSync(mkdtempSync(path.join(tmpdir(), "stored-")));
  const locked: Array<string> = [];
  onTestFinished(() => {
    for (const one of locked) chmodSync(one, 0o700);
    rmSync(root, { recursive: true, force: true });
  });
  const on = (at: string): string => path.join(root, at);

  const place = (at: string, text = "{}"): void => {
    mkdirSync(path.dirname(on(at)), { recursive: true });
    writeFileSync(on(at), text);
  };

  return {
    place,
    folder: (at: string): void => {
      mkdirSync(on(at), { recursive: true });
    },
    link: (at: string, to: string): void => {
      mkdirSync(path.dirname(on(at)), { recursive: true });
      symlinkSync(to, on(at));
    },
    // Writable, and not readable — by anyone but root, who is refused
    // nothing: `false` then, and the test is skipped rather than passed.
    lock: (at: string, mode: number): boolean => {
      chmodSync(on(at), mode);
      locked.push(on(at));

      try {
        if (at === RECORDS) readdirSync(on(at));
        else readFileSync(on(at));

        return false;
      } catch {
        return true;
      }
    },
    store: (over: Partial<LedgerStore> = {}): LedgerStore => ({
      fileSystem: makeFileSystemLive(root),
      repoRoot: root,
      ledgerDir: "kept",
      tree: "disk",
      ...over,
    }),
  };
};

// What each repository answers for the path it reads: `null` for none, the
// failure's path, reason and detail for a refusal.
const READS = {
  [LEDGER]: (store: LedgerStore) =>
    makeObjectiveLedgersRepositoryLive(store).findOne({ campaign: "c", objective: "o" }),
  [FIRST_LAYOUT]: (store: LedgerStore) =>
    makeObjectiveLedgersRepositoryLive(store).findOne({ campaign: "c", objective: null }),
  [RECORD]: (store: LedgerStore) =>
    makeSectorRecordsRepositoryLive(store).findOne({ campaign: "c", sector: "scope" }),
  [PLAN]: (store: LedgerStore) => makePlansRepositoryLive(store).findOne("c"),
} as const;

const PATHS = [LEDGER, FIRST_LAYOUT, RECORD, PLAN] as const;

type Refusal = { readonly at: string; readonly reason: string; readonly detail: string };

type Stored = Ledger | MeasureLedger | SectorRecord | PlanRecord;

type Answer<A> = A | readonly [at: string, reason: string, detail: string];

const told = <A>(found: Result.Result<A, Refusal>): Answer<A> =>
  Result.isSuccess(found)
    ? found.success
    : [found.failure.at, found.failure.reason, found.failure.detail];

const answered = (at: keyof typeof READS, store: LedgerStore): Answer<Stored | null> =>
  told<Stored | null>(READS[at](store));

const recordsOf = (store: LedgerStore): Answer<ReadonlyArray<SectorRecord>> =>
  told(makeSectorRecordsRepositoryLive(store).findAll("c"));

describe.each(PATHS)("a stored file at %s", { concurrent: false }, (at) => {
  it("is none when nothing is there, or a link leads nowhere", () => {
    expect(answered(at, scratch().store())).toBeNull();

    const dangling = scratch();
    dangling.link(at, "nowhere.json");
    expect(answered(at, dangling.store())).toBeNull();
  });

  it("is refused when a folder is in its place", () => {
    const { folder, store } = scratch();
    folder(at);
    expect(answered(at, store())).toEqual([at, "unread", "illegal operation on a directory"]);
  });

  it("is refused when the folder it is kept in is a file", () => {
    const { place, store } = scratch();
    place(path.dirname(at), "x");
    expect(answered(at, store())).toEqual([at, "unread", "not a directory"]);
  });

  it("is refused when it is a link to itself", () => {
    const { link, store } = scratch();
    link(at, path.basename(at));
    expect(answered(at, store())).toEqual([at, "unread", "too many symbolic links encountered"]);
  });

  it("is refused when it may be written and not read", (context) => {
    const { lock, place, store } = scratch();
    place(at);

    if (!lock(at, 0o200)) context.skip("run as root, which may read anything");
    expect(answered(at, store())).toEqual([at, "unread", "permission denied"]);
  });

  it("is refused when the host's file system gives no text for what is there", () => {
    // On disk, and the read through the port failed: it passed, or the host's
    // file system is not the disk.
    const onDisk = scratch();
    onDisk.place(at);
    expect(answered(at, onDisk.store({ fileSystem: makeFileSystemFake([]) }))).toEqual([
      at,
      "unread",
      NO_TEXT,
    ]);

    // In the host's file system alone, staged by name.
    expect(answered(at, scratch().store({ fileSystem: makeFileSystemFake([at]) }))).toEqual([
      at,
      "unread",
      NO_TEXT,
    ]);
  });

  it("is none at a ref where the tree holds none, whatever is on disk", () => {
    const { place, store } = scratch();
    place(at);
    expect(answered(at, store({ fileSystem: makeFileSystemFake([]), tree: "ref" }))).toBeNull();
  });
});

describe("the folder of sector records", { concurrent: false }, () => {
  it("holds none when it is absent, is empty, or holds no record", () => {
    const { folder, place, store } = scratch();
    expect(recordsOf(store())).toEqual([]);
    folder(RECORDS);
    expect(recordsOf(store())).toEqual([]);
    place(`${RECORDS}/notes.txt`, "not a record");
    expect(recordsOf(store())).toEqual([]);
    expect(recordsOf(store({ fileSystem: makeFileSystemFake([]) }))).toEqual([]);
  });

  it("is refused when it is a file", () => {
    const { place, store } = scratch();
    place(RECORDS, "x");
    expect(recordsOf(store())).toEqual([RECORDS, "unread", "not a directory"]);
  });

  it("is refused when it cannot be listed", (context) => {
    const { lock, place, store } = scratch();
    place(RECORD);

    if (!lock(RECORDS, 0o300)) context.skip("run as root, which may list anything");
    expect(recordsOf(store())).toEqual([RECORDS, "unread", "permission denied"]);
  });

  it("is refused when the host's file system lists none of the records on disk", () => {
    const { place, store } = scratch();
    place(RECORD);
    expect(recordsOf(store({ fileSystem: makeFileSystemFake([]) }))).toEqual([
      RECORDS,
      "unread",
      "it holds records, and the file system it is read through lists none",
    ]);
  });

  it("is refused by the name of the one record in it that cannot be read", () => {
    const { folder, store } = scratch();
    folder(RECORD);
    expect(recordsOf(store())).toEqual([RECORD, "unread", "illegal operation on a directory"]);

    // Listed by a host's file system that then gives no text for it.
    expect(recordsOf(scratch().store({ fileSystem: makeFileSystemFake([RECORD]) }))).toEqual([
      RECORD,
      "unread",
      NO_TEXT,
    ]);
  });
});

describe("a host's own file system", () => {
  // A host may hand in one that is not the disk, over a root that is not a
  // folder at all: what it holds is read, and what neither holds is none.
  it("is read as it answers, with nothing under the root", () => {
    const fileSystem: FileSystem = makeFileSystemFake([], { [LEDGER]: "text" });

    const store: LedgerStore = {
      fileSystem,
      repoRoot: "/nowhere",
      ledgerDir: "kept",
      tree: "disk",
    };

    expect(readStoredFile(store, LEDGER)).toEqual(Result.succeed("text"));
    expect(readStoredFile(store, PLAN)).toEqual(Result.succeed(null));
    expect(listStoredFiles(store, RECORDS)).toEqual(Result.succeed([]));
  });
});
