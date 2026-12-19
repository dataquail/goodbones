import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { describe, expect, it, onTestFinished } from "vitest";

import { collect, type Collected } from "./collect.js";
import { makeSource, type Source } from "./source.js";

// The server outlives the fault: a ledger that cannot be read fails the
// model, and once it can be read the feed says so and the next model has it.
// A folder in the ledger's place stands for the fault, as it does for anyone
// the tests run as, root included.

const DEFAULT_DIR = ".architecture-campaigns";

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

// Each way a manifest can say where its ledgers are: what it adds to
// `MANIFEST`, the folder as the policy then names it, and as the watcher does.
const LEDGER_FOLDERS: ReadonlyArray<
  readonly [where: string, added: Readonly<Record<string, unknown>>, named: string, dir: string]
> = [
  ["the default folder", {}, DEFAULT_DIR, DEFAULT_DIR],
  ["a folder the manifest names", { ledger: "kept" }, "kept", "kept"],
  ["a folder named with a dot", { ledger: "./kept/" }, "./kept/", "kept"],
  [
    "a folder a fragment names",
    { defs: { where: "kept" }, ledger: { use: "where" } },
    "kept",
    "kept",
  ],
  [
    "a folder named in the fragment the whole manifest uses",
    { defs: { base: { ledger: "kept" } }, use: "base" },
    "kept",
    "kept",
  ],
];

const on = (root: string, at: string): string => path.join(root, at);

// A server over a repository whose ledgers are kept in `dir`, and what its
// feed has reported. `manifest` is the text it starts with, and `model` what is
// made of each model it computes.
const served = (
  dir: string,
  manifest: string,
  model: (collected: Collected) => Collected = (collected) => collected,
) => {
  const root = realpathSync(mkdtempSync(path.join(tmpdir(), "goodbones-unread-")));
  mkdirSync(on(root, "src"));
  mkdirSync(on(root, `${dir}/c`), { recursive: true });
  writeFileSync(on(root, "tsconfig.json"), "{}");
  writeFileSync(on(root, "src/old.ts"), "export const old = 1;\n");
  writeFileSync(on(root, "architecture.json"), manifest);

  const options = { repoRoot: root, roots: ["src"], nudge: false };
  let loads = 0;

  const source = makeSource({
    ...options,
    watch: true,
    debounceMs: 20,
    compute: async () => {
      loads += 1;

      return model(await collect(options));
    },
  });

  const changed: Array<string> = [];
  source.subscribe((change) => {
    for (const file of change.files) changed.push(file);
  });
  onTestFinished(() => {
    source.close();
    rmSync(root, { recursive: true, force: true });
  });

  return {
    root,
    source,
    loads: () => loads,
    // A watcher takes a moment to start, so the change is made again until
    // the feed has reported it. No request is made meanwhile.
    reports: async (file: string, change: () => void): Promise<void> => {
      changed.length = 0;
      await expect
        .poll(
          () => {
            change();

            return changed;
          },
          { timeout: 20_000, interval: 100 },
        )
        .toContain(file);
    },
  };
};

// Why the model is refused, or `null` when it is not.
const refusal = async (source: Source): Promise<string | null> => {
  try {
    await source.current();

    return null;
  } catch (cause) {
    return typeof cause === "object" && cause !== null && "detail" in cause
      ? String(cause.detail)
      : String(cause);
  }
};

const ledgerText = (initial: number): string => {
  const { scope } = STORED.sectors;

  return JSON.stringify({ ...STORED, sectors: { scope: { ...scope, initial } } });
};

describe("a server over a ledger that cannot be read", { concurrent: false }, () => {
  it.each(LEDGER_FOLDERS)(
    "refuses the model by name, and recovers by itself, in %s",
    { timeout: 60_000 },
    async (_where, added, named, dir) => {
      const { reports, root, source } = served(dir, JSON.stringify({ ...MANIFEST, ...added }));
      const ledger = `${dir}/c/old.json`;
      mkdirSync(on(root, ledger));

      expect(await refusal(source)).toBe(
        `the ledger ${named}/c/old.json cannot be read: illegal operation on a directory`,
      );

      // The repair is reported, with no request between. The folder goes in one
      // turn and the file comes in a later one: on Linux Node's recursive
      // watcher knows a path by name, and one replaced within a turn is the
      // same path to it, whose later edits it then never reports.
      await reports(ledger, () => {
        if (statSync(on(root, ledger), { throwIfNoEntry: false })?.isDirectory() === true) {
          rmSync(on(root, ledger), { recursive: true });
        } else {
          writeFileSync(on(root, ledger), ledgerText(1));
        }
      });
      writeFileSync(on(root, ledger), ledgerText(1));
      const { campaigns } = await source.current();
      expect(campaigns.campaigns.map((one) => one.id)).toEqual(["c"]);

      // And so is an edit after it, which the next model is made from.
      await reports(ledger, () => {
        writeFileSync(on(root, ledger), "{");
      });
      expect(await refusal(source)).toContain("is not JSON");
    },
  );

  it(
    "reports a ledger made readable by its permissions alone",
    { timeout: 60_000 },
    async (context) => {
      const { reports, root, source } = served(
        "kept",
        JSON.stringify({ ...MANIFEST, ledger: "kept" }),
      );

      const ledger = "kept/c/old.json";
      writeFileSync(on(root, ledger), ledgerText(1));
      chmodSync(on(root, ledger), 0o200);

      try {
        readFileSync(on(root, ledger));
      } catch {
        expect(await refusal(source)).toBe(
          `the ledger ${ledger} cannot be read: permission denied`,
        );

        await reports(ledger, () => {
          chmodSync(on(root, ledger), 0o200);
          chmodSync(on(root, ledger), 0o644);
        });
        await expect(source.current()).resolves.toBeDefined();

        return;
      }

      context.skip("run as root, which may read anything");
    },
  );

  it(
    "watches the folder a manifest names once the manifest is repaired",
    { timeout: 60_000 },
    async () => {
      const { loads, reports, root, source } = served("kept", "{");
      const ledger = "kept/c/old.json";
      writeFileSync(on(root, ledger), ledgerText(1));
      // The server's own first load is the one that fails, before any request.
      await expect.poll(loads, { timeout: 20_000 }).toBe(1);
      expect(await refusal(source)).not.toBeNull();

      await reports("architecture.json", () => {
        writeFileSync(
          on(root, "architecture.json"),
          JSON.stringify({ ...MANIFEST, ledger: "kept" }),
        );
      });
      await source.current();
      await reports(ledger, () => {
        writeFileSync(on(root, ledger), ledgerText(2));
      });
    },
  );
});

describe("a server over ledgers that load", { concurrent: false }, () => {
  it.each(LEDGER_FOLDERS)(
    "reports an edit to one, and serves it, in %s",
    { timeout: 60_000 },
    async (_where, added, _named, dir) => {
      const { reports, root, source } = served(dir, JSON.stringify({ ...MANIFEST, ...added }));
      const ledger = `${dir}/c/old.json`;
      writeFileSync(on(root, ledger), ledgerText(1));
      expect(await refusal(source)).toBeNull();

      await reports(ledger, () => {
        writeFileSync(on(root, ledger), "{");
      });
      expect(await refusal(source)).toContain("is not JSON");
    },
  );

  // Whatever the reading of the manifest before a load misses.
  it(
    "watches the folder the loaded policy names over the manifest's",
    { timeout: 60_000 },
    async () => {
      const { reports, root, source } = served(
        "kept",
        JSON.stringify(MANIFEST),
        ({ atlas, campaigns }) => ({ atlas, campaigns: { ...campaigns, ledgerDir: "kept" } }),
      );

      expect(await refusal(source)).toBeNull();
      await reports("kept/c/old.json", () => {
        writeFileSync(on(root, "kept/c/old.json"), ledgerText(1));
      });
    },
  );
});
