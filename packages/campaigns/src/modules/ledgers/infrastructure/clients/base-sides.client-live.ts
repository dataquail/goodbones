import { createHash } from "node:crypto";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import * as path from "node:path";

import type { BaseSide } from "../../domain/base-side/base-side.value-object.js";
import type { BaseSidesClient } from "../../domain/ports/clients/base-sides.client.js";
import { prefixOf } from "./git.client-live.js";

const discard = (file: string): void => {
  try {
    rmSync(file, { force: true });
  } catch {
    // nor can it be removed where nothing could be written
  }
};

// The `2` is the generation of what a side says: a side kept by a release that
// laid the base tree out otherwise is not read. The first resolved a workspace
// package into the checkout, not the base tree (#244). A side of an earlier
// generation is removed when one of this one is written beside it.
const GENERATION = "base-2-";

const isEarlier = (name: string): boolean =>
  name.startsWith("base-") && name.endsWith(".json") && !name.startsWith(GENERATION);

// The exact mode's cache, per commit, under `node_modules/.cache/goodbones/`:
// in the manifest's folder, else in the nearest folder above it in the same git
// repository, where a package manager that hoists leaves the only one. A
// repository with no `node_modules` keeps none: the cache is a convenience,
// never a file the tool leaves behind where it would be committed. For the same
// reason a side that cannot be written, as in a `node_modules` that is
// read-only, is only not kept.
//
// A commit has a side for each manifest in the repository, and two of them may
// share one `node_modules`. So below the top of the git repository the name
// carries the folder too, as git has it and not as this machine does: a
// checkout that moves keeps its cache.
export const makeBaseSidesClientLive = (repoRoot: string): BaseSidesClient => {
  let start: string | null | undefined;

  // Where a side's path starts, or `null` where none is kept.
  const startOf = (): string | null => {
    let prefix = "";

    try {
      prefix = prefixOf(repoRoot);
    } catch {
      // no git repository, so no folder below its top
    }

    const own = path.join(repoRoot, "node_modules");

    // A link above could lead out of the repository, so it is passed over.
    const above = prefix
      .split("/")
      .slice(1)
      .map((_, i) => path.join(realpathSync(repoRoot), "../".repeat(i + 1), "node_modules"))
      .find((one) => lstatSync(one, { throwIfNoEntry: false })?.isDirectory() === true);

    const modules = existsSync(own) ? own : above;

    const folder =
      prefix === "" ? "" : `${createHash("sha256").update(prefix).digest("hex").slice(0, 16)}-`;

    return modules === undefined
      ? null
      : path.join(modules, ".cache/goodbones", `${GENERATION}${folder}`);
  };

  const at = (sha: string): string | null => {
    if (start === undefined) start = startOf();

    return start === null ? null : `${start}${sha}.json`;
  };

  return {
    read: (sha) => {
      const file = at(sha);

      if (file === null || !existsSync(file)) return null;

      try {
        return JSON.parse(readFileSync(file, "utf8")) as BaseSide;
      } catch {
        // an unreadable cache is recomputed
        return null;
      }
    },
    write: (sha, side) => {
      const file = at(sha);

      if (file === null) return;
      const draft = `${file}.${process.pid}.tmp`;

      // Renamed into place, so that no run reads half a side.
      try {
        mkdirSync(path.dirname(file), { recursive: true });
        writeFileSync(draft, JSON.stringify(side));
        renameSync(draft, file);
      } catch {
        discard(draft);

        return;
      }

      try {
        const folder = path.dirname(file);

        for (const name of readdirSync(folder).filter(isEarlier)) discard(path.join(folder, name));
      } catch {
        // kept, as a side that cannot be written is not
      }
    },
  };
};
