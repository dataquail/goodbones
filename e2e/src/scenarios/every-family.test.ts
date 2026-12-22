import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { check, fingerprintsOf } from "../cli.js";
import {
  EVERY_FAMILY_ROOTS,
  everyFamilyFiles,
  everyFamilyFingerprints,
  everyFamilyManifest,
} from "../fixtures/every-family.js";
import { exports, source } from "../profile.js";
import { createRepo, type Repo } from "../repo.js";

// One planted violation per family, each with its expected fingerprint: the
// one place all seven are proven through the bin.

let repo: Repo;

beforeAll(() => {
  repo = createRepo({ files: everyFamilyFiles });
  repo.writeManifest(everyFamilyManifest(repo.profile));
});

afterAll(() => {
  repo.dispose();
});

describe("every family fires", () => {
  it("reports exactly the planted violations, by fingerprint", () => {
    const result = check(repo, EVERY_FAMILY_ROOTS);

    expect(result.code).toBe(1);
    expect(result.json.ok).toBe(false);
    expect(result.json.files).toBe(11);
    expect(result.json.unresolved).toEqual([]);
    expect(fingerprintsOf(result.json)).toEqual([...Object.values(everyFamilyFingerprints)].sort());
  });

  it("names each family once at least, and the graph three ways", () => {
    const { json } = check(repo, EVERY_FAMILY_ROOTS);
    const byKind = new Map<string, number>();

    for (const one of json.violations) byKind.set(one.kind, (byKind.get(one.kind) ?? 0) + 1);

    expect(Object.fromEntries(byKind)).toEqual({
      import: 1,
      export: 1,
      member: 2,
      surface: 1,
      structure: 2,
      graph: 3,
      campaign: 1,
    });
    // The campaign has no ledger yet, so its hit is not carried, and the
    // report says which campaign to clear.
    expect(json.campaigns).toEqual([
      expect.objectContaining({ id: "legacy-to-modern", count: 1, missingLedger: true }),
    ]);
    // The route a reach violation took is in the message, not the subject,
    // so the fingerprint survives the route changing.
    const reach = json.violations.find((one) => one.ruleName === "pure-reaches-no-adapter");
    expect(reach?.message).toContain("route: src/pure/calc.ts → src/adapters/db.ts");
  });

  it("answers for every other family when no campaign is declared", () => {
    const { campaigns: _campaigns, ...rest } = everyFamilyManifest(repo.profile);
    const without = createRepo({ files: everyFamilyFiles });
    without.writeManifest(rest);

    try {
      const { code, json } = check(without, EVERY_FAMILY_ROOTS);
      const { campaign: _campaign, ...others } = everyFamilyFingerprints;
      expect(code).toBe(1);
      expect(fingerprintsOf(json)).toEqual([...Object.values(others)].sort());
      expect(json.campaigns).toEqual([]);
    } finally {
      without.dispose();
    }
  });

  it("keeps only the graph's findings once every file is mended", () => {
    const fixed = createRepo({
      files: {
        ...everyFamilyFiles,
        "src/ports/thing.repository.ts": exports("port"),
        "src/ports/thing.repository-live.ts": exports("live"),
        "src/thing.view.ts": source({ declares: [{ calls: "useAtomValue" }] }),
      },
    });

    fixed.remove("src/ports/stray.ts");
    fixed.remove("src/legacy/old.ts");
    fixed.writeManifest(everyFamilyManifest(fixed.profile));

    try {
      const { code, json } = check(fixed, EVERY_FAMILY_ROOTS);
      expect(code).toBe(1);
      // The cycle, the orphan and the reach remain, so check still fails.
      expect(json.ok).toBe(false);
      expect(json.violations.filter((one) => one.kind !== "graph")).toEqual([]);
    } finally {
      fixed.dispose();
    }
  });
});
