import {
  chmodSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { cli } from "../cli.js";
import { exports } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// What a campaign keeps is there and cannot be read: every verb refuses it by
// name, and none writes. Taken for absent, a ledger would be written anew
// with today's count as its `initial`, a record without its notes, and a plan
// that hides a phase changed with no receipt.

const DIR = ".architecture-campaigns/kept";
const LEDGER = `${DIR}/old.json`;
const SCALAR = `${DIR}/size.json`;
const RECORDS = `${DIR}/sectors`;
const RECORD = `${RECORDS}/scope.json`;
const PLAN = `${DIR}/plan.json`;
const STORED = [LEDGER, SCALAR, RECORD, PLAN];

const BY = ["--by", "me@example.com"];

// `check`, and each verb that writes.
const VERBS: ReadonlyArray<ReadonlyArray<string>> = [
  ["check", "src"],
  ["objectives", "clear", "src"],
  ["objectives", "concede", "kept/old", "--reason", "why", ...BY, "src"],
  ["campaigns", "attest", "scope", "one", "--reason", "why", ...BY, "src"],
  ["campaigns", "note", "scope", "second", ...BY, "src"],
];

let repo: Repo;
const texts = new Map<string, string>();

beforeAll(() => {
  repo = createRepo({ files: { "src/old-a.ts": exports("a") } });
  repo.writeManifest({
    resolve: { scopes: [repo.profile.scope], unresolved: "off" },
    tree: { "src/": { layout: "open", children: {} } },
    campaigns: {
      kept: {
        why: "w",
        how: "h",
        scope: ["src/**"],
        phases: [{ id: "one", objectives: ["old"], attested: true }],
        objectives: {
          old: {
            holdout: "file",
            match: { path: { file: "^src/old" } },
            probes: { fires: [{ path: "src/old-a.ts" }], ignores: [{ path: "src/new.ts" }] },
          },
          size: {
            measure: { lines: true },
            direction: "down",
            probes: { fires: [{ path: "src/a.ts", source: "const a = 1;" }] },
          },
        },
      },
    },
  });

  for (const argv of [
    ["objectives", "clear", "src"],
    ["campaigns", "note", "scope", "first", ...BY, "src"],
  ]) {
    const done = cli(repo, argv);

    if (done.code !== 0) throw new Error(done.stderr);
  }

  // Growth, which only `concede` may record.
  repo.write("src/old-b.ts", exports("b"));

  for (const at of STORED) texts.set(at, repo.read(at));
});

afterAll(() => {
  repo.dispose();
});

// Every verb refuses, saying `sentence`, and leaves each file but `except` as
// it was.
const everyVerbRefuses = (sentence: string, except: string): void => {
  for (const argv of VERBS) {
    const run = cli(repo, argv);
    expect(run.code, argv.join(" ")).toBe(1);
    expect(run.stderr, argv.join(" ")).toContain(sentence);
  }

  for (const [at, text] of texts) {
    if (!at.startsWith(except)) expect(repo.read(at), at).toBe(text);
  }
};

describe("a stored file that cannot be read", { concurrent: false }, () => {
  it.each([
    [LEDGER, "ledger"],
    [SCALAR, "ledger"],
    [RECORD, "sector record"],
    [PLAN, "plan record"],
  ])("stops every verb when a folder is in the place of %s", (at, kept) => {
    const text = repo.read(at);
    repo.remove(at);
    mkdirSync(repo.path(at));

    everyVerbRefuses(`the ${kept} ${at} cannot be read: illegal operation on a directory`, at);
    expect(readdirSync(repo.path(at))).toEqual([]);

    repo.remove(at);
    writeFileSync(repo.path(at), text);
  });

  it("stops every verb when a file is in the place of the records' folder", () => {
    const text = repo.read(RECORD);
    repo.remove(RECORDS);
    writeFileSync(repo.path(RECORDS), "x");

    everyVerbRefuses(`the sector record ${RECORDS} cannot be read: not a directory`, RECORDS);

    repo.remove(RECORDS);
    repo.write(RECORD, text);
  });

  it.each([
    [LEDGER, "ledger", 0o200],
    [SCALAR, "ledger", 0o200],
    [RECORD, "sector record", 0o200],
    [RECORDS, "sector record", 0o300],
    [PLAN, "plan record", 0o200],
  ])("stops every verb when %s may be written and not read", (at, kept, mode) => {
    const before = at === RECORDS ? 0o755 : 0o644;
    chmodSync(repo.path(at), mode);

    try {
      // Root is refused nothing, so as root there is nothing to see here.
      if (readable(at)) return;
      everyVerbRefuses(`the ${kept} ${at} cannot be read: permission denied`, at);
    } finally {
      chmodSync(repo.path(at), before);
    }

    for (const [one, text] of texts) expect(repo.read(one), one).toBe(text);
  });

  it("is read as it was once it can be, with nothing lost", () => {
    const conceded = cli(repo, [
      "objectives",
      "concede",
      "kept/old",
      "--reason",
      "why",
      ...BY,
      "src",
    ]);

    expect(conceded.code, conceded.stderr).toBe(0);
    expect(JSON.parse(repo.read(LEDGER))).toMatchObject({
      sectors: { scope: { initial: 1, holdouts: ["src/old-a.ts", "src/old-b.ts"] } },
      concessions: [{ delta: 1 }],
    });
    expect(existsSync(repo.path(RECORD))).toBe(true);
    expect(repo.read(RECORD)).toContain('"first"');
  });
});

const readable = (at: string): boolean => {
  try {
    if (at === RECORDS) readdirSync(repo.path(at));
    else readFileSync(repo.path(at));

    return true;
  } catch {
    return false;
  }
};
