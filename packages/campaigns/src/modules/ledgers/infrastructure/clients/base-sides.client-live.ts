import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import * as path from "node:path";

import type { BaseSide } from "../../domain/base-side/base-side.value-object.js";
import type { BaseSidesClient } from "../../domain/ports/clients/base-sides.client.js";
import { prefixOf } from "./git.client-live.js";

// The exact mode's cache, per commit, under the repository's
// `node_modules/.cache/goodbones/`. A repository with no `node_modules` keeps
// none: the cache is a convenience, never a file the tool leaves behind
// where it would be committed.
//
// A commit has a side for each manifest in the repository, and two of them may
// share one `node_modules` through a link. So below the top of the git
// repository the name carries the folder too, as git has it and not as this
// machine does: a checkout that moves keeps its cache.
export const makeBaseSidesClientLive = (repoRoot: string): BaseSidesClient => {
  const modules = path.join(repoRoot, "node_modules");
  let folder: string | undefined;

  const folderOf = (): string => {
    try {
      const prefix = prefixOf(repoRoot);

      return prefix === ""
        ? ""
        : `${createHash("sha256").update(prefix).digest("hex").slice(0, 16)}-`;
    } catch {
      // no git repository, so no folder below its top
      return "";
    }
  };

  const at = (sha: string): string => {
    folder ??= folderOf();

    return path.join(modules, ".cache", "goodbones", `base-${folder}${sha}.json`);
  };

  return {
    read: (sha) => {
      if (!existsSync(at(sha))) return null;

      try {
        return JSON.parse(readFileSync(at(sha), "utf8")) as BaseSide;
      } catch {
        // an unreadable cache is recomputed
        return null;
      }
    },
    write: (sha, side) => {
      if (!existsSync(modules)) return;
      mkdirSync(path.dirname(at(sha)), { recursive: true });
      writeFileSync(at(sha), JSON.stringify(side));
    },
  };
};
