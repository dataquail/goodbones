import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { getSystemErrorMap } from "node:util";

import type { FileSystem } from "@goodbones/core";
import * as Result from "effect/Result";

// Where the ledger directory is, and how it is read. Reads go through the
// host's file system port, so a lint run and the browser read the ledgers as
// they read any file; writes go to disk under the repository root.
export type LedgerStore = {
  readonly fileSystem: FileSystem;
  readonly repoRoot: string;
  // Repo-relative.
  readonly ledgerDir: string;
  // `disk` for the working tree's ledgers, which a save writes over. `ref`
  // for the ledgers at a git ref, which nothing saves: what the port does not
  // answer there is absent, and the disk says nothing about it.
  readonly tree: "disk" | "ref";
};

export const writeStoredFile = (repoRoot: string, at: string, text: string): void => {
  const absolute = path.resolve(repoRoot, at);
  mkdirSync(path.dirname(absolute), { recursive: true });
  writeFileSync(absolute, text);
};

// Why a read failed, in the system's words, or `null` when there is nothing
// at the path. Only ENOENT says that; a folder in the file's place, a parent
// that is a file or a permission refused all leave something there.
const whyFailed = (cause: unknown): string | null => {
  const { code, errno } = cause as NodeJS.ErrnoException;

  if (code === "ENOENT") return null;

  return (errno === undefined ? undefined : getSystemErrorMap().get(errno)?.[1]) ?? String(cause);
};

const NO_TEXT = "it is there, and the file system it is read through gives no text for it";
const NO_NAMES = "it holds records, and the file system it is read through lists none";

// The text of a stored file; `null` when there is none; a failure, saying why,
// when it is there and cannot be read. The port answers `null` for the last
// two alike, and a save writes over whatever is on disk, so before a file is
// taken for absent the disk is asked whether it is.
export const readStoredFile = (
  { fileSystem, repoRoot, tree }: LedgerStore,
  at: string,
): Result.Result<string | null, string> => {
  const text = fileSystem.readText(at);

  if (text !== null || tree === "ref") return Result.succeed(text);

  try {
    readFileSync(path.resolve(repoRoot, at));
  } catch (cause) {
    const why = whyFailed(cause);

    if (why !== null) return Result.fail(why);

    return fileSystem.exists(at) ? Result.fail(NO_TEXT) : Result.succeed(null);
  }

  return Result.fail(NO_TEXT);
};

// The JSON files in a stored folder, none when there is no folder; a failure
// when it is there and cannot be listed, which the port answers as empty.
export const listStoredFiles = (
  { fileSystem, repoRoot, tree }: LedgerStore,
  dir: string,
): Result.Result<ReadonlyArray<string>, string> => {
  const isRecord = (name: string): boolean => name.endsWith(".json");
  const names = fileSystem.list(dir);

  if (names.length > 0 || tree === "ref") return Result.succeed(names.filter(isRecord));

  try {
    return readdirSync(path.resolve(repoRoot, dir)).some(isRecord)
      ? Result.fail(NO_NAMES)
      : Result.succeed([]);
  } catch (cause) {
    const why = whyFailed(cause);

    return why === null ? Result.succeed([]) : Result.fail(why);
  }
};
