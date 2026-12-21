import { chmodSync, mkdirSync, readFileSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { check, cli } from "../cli.js";
import { exports, imports } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// A baseline that is there and cannot be read, or is not a baseline, is taken
// for empty: the safe direction, every violation it carried reports. That
// much was always so; what is pinned here is that it is said, on stderr, with
// the reason, while `--json` stays the report it would be with no baseline at
// all. An absent baseline says nothing.

const AT = ".architecture-baseline.json";
const CROSS_TIER = "import|src/imports|src/server.ts|lib/legacy.ts";
const TAKEN = `warning: the baseline ${AT} cannot be read, so it carries nothing and every violation reports:`;
const ANEW = `warning: the baseline ${AT} cannot be read, so it is written anew from the tree:`;

let repo: Repo;
let carried: string;

beforeAll(() => {
  repo = createRepo({
    files: {
      "src/server.ts": imports("../lib/legacy.ts"),
      "lib/legacy.ts": exports("legacy"),
    },
  });
  writeManifest(AT);

  const wrote = cli(repo, ["baseline", "src"]);

  if (wrote.code !== 0) throw new Error(wrote.stderr);
  carried = repo.read(AT);
});

const writeManifest = (baseline: string): void => {
  repo.writeManifest({
    resolve: { scopes: [repo.profile.scope], unresolved: "off" },
    baseline,
    tree: {
      "src/": {
        layout: "open",
        imports: { message: "src/ reaches itself.", allow: ["src/**"] },
        children: {},
      },
      "lib/": { layout: "open", children: {} },
    },
  });
};

afterAll(() => {
  repo.dispose();
});

// Root reads a file whatever its mode says.
const readable = (): boolean => {
  try {
    readFileSync(repo.path(AT));

    return true;
  } catch {
    return false;
  }
};

describe("a baseline that cannot be read", { concurrent: false }, () => {
  it("carries the violation in silence when it can be read", () => {
    const run = check(repo, ["src"]);
    expect(run.code, run.stderr).toBe(0);
    expect(run.json.violations).toEqual([
      expect.objectContaining({ fingerprint: CROSS_TIER, baselined: true }),
    ]);
    expect(run.stderr).toBe("");
  });

  it("is silent when there is none, and reports the violation", () => {
    repo.remove(AT);
    const run = check(repo, ["src"]);
    expect(run.code).toBe(1);
    expect(run.json.violations).toEqual([
      expect.objectContaining({ fingerprint: CROSS_TIER, baselined: false }),
    ]);
    expect(run.stderr).not.toContain("baseline");
    repo.write(AT, carried);
  });

  it.each([
    ["{", "it is not JSON"],
    ["[]", "it is not a baseline: it has no `entries` list"],
  ])("takes %s for empty, and says why", (text, reason) => {
    repo.write(AT, text);

    const run = check(repo, ["src"]);
    expect(run.code).toBe(1);
    expect(run.json.ok).toBe(false);
    expect(run.json.stale).toEqual([]);
    expect(run.json.violations).toEqual([
      expect.objectContaining({ fingerprint: CROSS_TIER, baselined: false }),
    ]);
    expect(run.stderr).toContain(`${TAKEN} ${reason}\n`);

    const conformance = cli(repo, ["conformance", "--json", "src"]);
    expect(conformance.code, conformance.stderr).toBe(0);
    expect(JSON.parse(conformance.stdout)).toMatchObject({ baseline: { size: 0 } });
    expect(conformance.stderr).toContain(`${TAKEN} ${reason}\n`);

    const wrote = cli(repo, ["baseline", "src"]);
    expect(wrote.code, wrote.stderr).toBe(0);
    expect(wrote.stderr).toContain(`${ANEW} ${reason}\n`);
    expect(repo.read(AT)).toBe(carried);
  });

  it("takes a folder in its place for empty, and says why", () => {
    repo.remove(AT);
    mkdirSync(repo.path(AT));

    const run = check(repo, ["src"]);
    expect(run.code).toBe(1);
    expect(run.json.violations).toEqual([
      expect.objectContaining({ fingerprint: CROSS_TIER, baselined: false }),
    ]);
    expect(run.stderr).toContain(`${TAKEN} illegal operation on a directory\n`);

    // The write fails where the read did, so nothing is said to be written.
    const wrote = cli(repo, ["baseline", "src"]);
    expect(wrote.code).toBe(1);
    expect(wrote.stderr).toContain(`${TAKEN} illegal operation on a directory\n`);
    expect(wrote.stderr).not.toContain("written anew");

    repo.remove(AT);
    repo.write(AT, carried);
  });

  // Node's words for the failure, in both engines: a file where a folder of
  // the path should be.
  it("takes one under a file for empty, and says why", () => {
    writeManifest("lib/legacy.ts/baseline.json");

    const run = check(repo, ["src"]);
    expect(run.code).toBe(1);
    expect(run.json.violations).toEqual([
      expect.objectContaining({ fingerprint: CROSS_TIER, baselined: false }),
    ]);
    expect(run.stderr).toContain(
      "warning: the baseline lib/legacy.ts/baseline.json cannot be read, so it carries nothing and every violation reports: not a directory\n",
    );

    writeManifest(AT);
  });

  it("takes one that may be written and not read for empty, says why, and writes it anew", () => {
    chmodSync(repo.path(AT), 0o200);

    try {
      if (readable()) return;

      const run = check(repo, ["src"]);
      expect(run.code).toBe(1);
      expect(run.json.violations).toEqual([
        expect.objectContaining({ fingerprint: CROSS_TIER, baselined: false }),
      ]);
      expect(run.stderr).toContain(`${TAKEN} permission denied\n`);

      const wrote = cli(repo, ["baseline", "src"]);
      expect(wrote.code, wrote.stderr).toBe(0);
      // A read that failed is no promise the write will not: said as `check` says it.
      expect(wrote.stderr).toContain(`${TAKEN} permission denied\n`);
    } finally {
      chmodSync(repo.path(AT), 0o644);
    }

    expect(repo.read(AT)).toBe(carried);
    const run = check(repo, ["src"]);
    expect(run.code, run.stderr).toBe(0);
    expect(run.stderr).toBe("");
  });
});
