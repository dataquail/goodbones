import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { describe, expect, it, onTestFinished } from "vitest";

import { makeSource } from "./source.js";

// The server outlives the fault: a ledger that cannot be read fails the
// model, and once it can be read the feed says so and the next model has it.
// A folder in the ledger's place stands for the fault, as it does for anyone
// the tests run as, root included.

const LEDGER = ".architecture-campaigns/c/old.json";

const MANIFEST = {
  resolve: {
    scopes: [{ files: "^src/", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
    unresolved: "off",
  },
  tree: { "src/": { layout: "open", children: {} } },
  campaigns: {
    c: {
      why: "w",
      how: "h",
      scope: ["src/**"],
      objectives: {
        old: {
          holdout: "file",
          match: { path: { file: "^src/old" } },
          probes: { fires: [{ path: "src/old.ts" }], ignores: [{ path: "src/new.ts" }] },
        },
      },
    },
  },
};

const STORED = {
  version: 2,
  campaign: "c",
  objective: "old",
  created: "2026-12-01T00:00:00.000Z",
  sectors: {
    scope: {
      entered: "2026-12-01T00:00:00.000Z",
      initial: 1,
      cleared: 0,
      closed: 0,
      lastCleared: "2026-12-01T00:00:00.000Z",
      holdouts: ["src/old.ts"],
    },
  },
  concessions: [],
};

describe("a server over a ledger that cannot be read", { concurrent: false }, () => {
  it(
    "refuses the model by the ledger's name, and recovers by itself",
    { timeout: 40_000 },
    async () => {
      const root = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-unread-")));
      const on = (at: string): string => path.join(root, at);
      mkdirSync(on("src"));
      mkdirSync(on(LEDGER), { recursive: true });
      writeFileSync(on("tsconfig.json"), "{}");
      writeFileSync(on("src/old.ts"), "export const old = 1;\n");
      writeFileSync(on("architecture.json"), JSON.stringify(MANIFEST));

      const source = makeSource({
        repoRoot: root,
        roots: ["src"],
        watch: true,
        nudge: false,
        debounceMs: 20,
      });

      onTestFinished(() => {
        source.close();
        rmSync(root, { recursive: true, force: true });
      });
      const changed: Array<string> = [];
      source.subscribe((change) => {
        for (const file of change.files) changed.push(file);
      });

      await expect(source.current()).rejects.toMatchObject({
        detail: `the ledger ${LEDGER} cannot be read: illegal operation on a directory`,
      });

      // A watcher takes a moment to start, so the ledger is put back until the
      // feed has said so.
      await expect
        .poll(
          () => {
            rmSync(on(LEDGER), { recursive: true, force: true });
            writeFileSync(on(LEDGER), JSON.stringify(STORED));

            return changed;
          },
          { timeout: 20_000, interval: 100 },
        )
        .toContain(LEDGER);

      const { campaigns } = await source.current();
      expect(campaigns.campaigns.map((one) => one.id)).toEqual(["c"]);
      expect(JSON.stringify(campaigns)).toContain("2026-12-01T00:00:00.000Z");
    },
  );
});
