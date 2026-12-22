import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

import { decodeSnapshot, type Snapshot } from "@goodbones/core";
import * as Cause from "effect/Cause";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Result from "effect/Result";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { loadPolicyFromFile as loadPolicy } from "./config-loader.js";
import { baselineWarningOf } from "./report.js";
import {
  campaigns,
  check as checkWith,
  type CheckReport,
  type CliFailure,
  collectFindings,
  conformance as conformanceWith,
  coverage,
  explain,
  facts,
  objectives,
  run,
  snapshotOf,
  writeBaseline,
} from "./run.js";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "../.tmp-cli-tests");

// Every fixture repository below keeps its manifest under the module name.
const check = (
  policy: Parameters<typeof checkWith>[0],
  roots: ReadonlyArray<string>,
  format: "text" | "json" = "text",
) =>
  checkWith(policy, roots, {
    format,
    manifestPath: path.join(policy.repoRoot, "architecture.config.mjs"),
  });

// A tiny repository with a policy of its own, so the CLI is exercised end to end
// — walker, parser, resolver, all four evaluators — without asserting anything
// about this repository's own code.
const MANIFEST = `export default {
  resolve: { scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }], unresolved: "off" },
  graph: {
    cycles: [{ name: "no-cycles", message: "These files import each other.", within: "lib/**" }],
  },
  exports: [
    {
      name: "no-factories",
      message: "A factory is built at a composition root.",
      module: "lib/**",
      symbols: ["makeBus"],
    },
  ],
  tree: {
    "src/": {
      message: "src/ admits a port and a view.",
      imports: {
        message: "src/ may reach only itself.",
        allow: ["src/**"],
      },
      children: {
        "*.repository.ts": {
          message: "A port needs its adapter.",
          requires: ["{base}-live.ts"],
          members: [
            {
              message: 'Port method "{name}" is not in the vocabulary.',
              subject: "members",
              declares: ["type", "interface"],
              in: "*RepositoryShape",
              allow: ["findOne"],
            },
          ],
        },
        "*.view.tsx": {
          surface: [{ message: "A view exports nothing named.", kinds: ["named"] }],
          members: [
            {
              message: "\`{name}\` puts state in the View.",
              subject: "calls",
              match: "use[A-Z]*",
              allow: ["useAtomValue"],
            },
          ],
        },
        // A tier declared ahead of its first file: no walked file is under it,
        // so its allowlist is vacant rather than slack.
        "ghost/": {
          layout: "open",
          imports: { message: "ghost/ may reach lib/.", allow: ["lib/**"] },
          children: {},
        },
      },
    },
  },
};
`;

const write = (file: string, source: string) => {
  const at = path.join(repoRoot, file);
  mkdirSync(path.dirname(at), { recursive: true });
  writeFileSync(at, source);
};

beforeAll(() => {
  mkdirSync(repoRoot, { recursive: true });
  write("architecture.config.mjs", MANIFEST);
  write("tsconfig.json", JSON.stringify({ compilerOptions: { baseUrl: "." } }));
  // imports: reaches outside `src/`.  exports: names a restricted factory.
  // members: a keyed finder, and a stateful hook.  structure: no `-live.ts`.
  write(
    "src/thing.repository.ts",
    'import { makeBus } from "../lib/bus.ts";\nexport type ThingRepositoryShape = { findOneById: () => void };\nexport const x = makeBus;\n',
  );
  write("src/thing.view.tsx", "export const V = () => useState(0);\n");
  // graph: two files in lib/ that import each other.
  write("lib/a.ts", 'import "./b.ts";\nexport const a = 1;\n');
  write("lib/b.ts", 'import "./a.ts";\nexport const b = 1;\n');
  write("lib/bus.ts", "export const makeBus = 1;\n");
  // residue: a root no family reaches. Walked only by the conformance tests.
  write("etc/stray.ts", "export const stray = 1;\n");
  // A target manifest for `--against`: what the tree does today, allowed.
  write("target.config.mjs", MANIFEST.replace('allow: ["src/**"]', 'allow: ["src/**", "lib/**"]'));
});

afterAll(() => {
  rmSync(repoRoot, { force: true, recursive: true });
});

describe("collectFindings", () => {
  it("reports every family — a gap in one is a family the CLI silently skips", async () => {
    const policy = await loadPolicy(repoRoot);
    const findings = collectFindings(policy, ["src", "lib"]);

    expect([...new Set(findings.violations.map((one) => one.kind))].sort()).toEqual([
      "export",
      "graph",
      "import",
      "member",
      "structure",
      "surface",
    ]);
  });

  it("names the rule behind each one", async () => {
    const policy = await loadPolicy(repoRoot);
    const names = collectFindings(policy, ["src", "lib"]).violations.map((one) => one.ruleName);

    expect(names).toEqual(
      expect.arrayContaining([
        "src/imports",
        "no-factories",
        "src/*.repository.ts/members-0",
        "src/*.view.tsx/members-0",
        "src/*.repository.ts/requires",
        "src/*.view.tsx/surface-0",
        "no-cycles",
      ]),
    );
  });

  it("counts the files it walked", async () => {
    const policy = await loadPolicy(repoRoot);
    expect(collectFindings(policy, ["src", "lib"]).files).toBe(5);
  });
});

// The suite runs tests concurrently (`sequence.concurrent`), and both of these
// are process-wide: one stdout descriptor, and one baseline file per fixture
// repository. The describes below are therefore sequential.
const captureReport = async (effect: Effect.Effect<void, CliFailure>) => {
  const lines: Array<string> = [];
  const original = process.stdout.write.bind(process.stdout);
  process.stdout.write = (chunk: string) => {
    lines.push(String(chunk));

    return true;
  };

  try {
    const exit = await Effect.runPromiseExit(effect);

    return { exit, output: lines.join("") };
  } finally {
    process.stdout.write = original;
  }
};

describe("check", { concurrent: false }, () => {
  it("names each violation and counts the files it walked", async () => {
    const { exit, output } = await captureReport(check(await loadPolicy(repoRoot), ["src", "lib"]));

    expect(Exit.isFailure(exit)).toBe(true);
    expect(output).toContain("src/thing.repository.ts");
    expect(output).toContain("5 files, ");
  });

  it("prints one JSON object with --json, and nothing else on stdout", async () => {
    const { exit, output } = await captureReport(
      check(await loadPolicy(repoRoot), ["src", "lib"], "json"),
    );

    const report = JSON.parse(output) as CheckReport;

    expect(Exit.isFailure(exit)).toBe(true);
    expect(report.version).toBe(1);
    expect(report.ok).toBe(false);
    expect(report.files).toBe(5);
    expect(report.roots).toEqual(["src", "lib"]);
    expect(report.manifest.path).toBe("architecture.config.mjs");
    expect(report.manifest.sha256).toMatch(/^[0-9a-f]{64}$/);
    expect(report.unresolved).toEqual([]);
    expect(report.stale).toEqual([]);
    expect(report.adoption).toEqual({ unrestricted: [], partial: [] });
    // Every finding carries its fingerprint, which is the baseline's key.
    expect(report.violations).toContainEqual(
      expect.objectContaining({
        kind: "import",
        ruleName: "src/imports",
        file: "src/thing.repository.ts",
        subject: "lib/bus.ts",
        fingerprint: "import|src/imports|src/thing.repository.ts|lib/bus.ts",
        baselined: false,
      }),
    );
    expect([...new Set(report.violations.map((one) => one.kind))].sort()).toEqual([
      "export",
      "graph",
      "import",
      "member",
      "structure",
      "surface",
    ]);
    // Coverage is always carried, floors beside the families that state one.
    expect(report.coverage.imports).toEqual({ covered: 2, total: 5 });
    expect(Object.keys(report.coverage)).toEqual([
      "imports",
      "structure",
      "members",
      "surface",
      "graph",
    ]);
  });

  it("carries the floor in the JSON coverage, and is not ok under it", async () => {
    const policy = await loadPolicy(repoRoot);

    const floored = {
      ...policy,
      config: { ...policy.config, limits: { coverage: { imports: 0.5 } } },
    };

    const { output } = await captureReport(check(floored, ["src", "lib"], "json"));
    const report = JSON.parse(output) as CheckReport;

    expect(report.coverage.imports).toEqual({ covered: 2, total: 5, floor: 0.5 });
    expect(report.ok).toBe(false);
  });

  it("carries the conformance counts, and the ceilings beside the measures that state one", async () => {
    const policy = await loadPolicy(repoRoot);
    const { output } = await captureReport(check(policy, ["src", "lib", "etc"], "json"));
    const report = JSON.parse(output) as CheckReport;

    // etc/stray.ts is residue; src/ghost is vacant; src/** is slack.
    expect(report.conformance).toEqual({
      residue: { count: 1 },
      vacant: { count: 1 },
      slack: { count: 1 },
      concentration: { count: 0 },
    });

    const capped = {
      ...policy,
      config: { ...policy.config, limits: { conformance: { residue: 0, slack: 1 } } },
    };

    const held = JSON.parse(
      (await captureReport(check(capped, ["src", "lib", "etc"], "json"))).output,
    ) as CheckReport;

    expect(held.conformance.residue).toEqual({ count: 1, ceiling: 0 });
    expect(held.conformance.slack).toEqual({ count: 1, ceiling: 1 });
    expect(held.conformance.vacant).toEqual({ count: 1 });
    expect(held.ok).toBe(false);
  });

  it("fails check when a measure is over the ceiling the policy states, and not at it", async () => {
    const policy = await loadPolicy(repoRoot);

    const over = {
      ...policy,
      config: { ...policy.config, limits: { conformance: { residue: 0, vacant: 1 } } },
    };

    const { exit, output } = await captureReport(check(over, ["src", "lib", "etc"]));

    expect(Exit.isFailure(exit)).toBe(true);
    expect(JSON.stringify(exit)).toContain("conformance above ceiling");
    expect(output).toContain("conformance is above the ceiling the policy states for itself:");
    expect(output).toContain("  residue: 1 file no family reaches, ceiling 0");
    expect(output).not.toContain("  vacant:");
    expect(output).toContain("architecture conformance");

    const at = {
      ...policy,
      config: { ...policy.config, limits: { conformance: { residue: 1, vacant: 1, slack: 1 } } },
    };

    const held = await captureReport(check(at, ["src", "lib", "etc"]));
    expect(JSON.stringify(held.exit)).not.toContain("conformance above ceiling");
    expect(held.output).not.toContain("conformance is above the ceiling");
  });

  it("refuses to write a baseline when the policy declares nowhere to put one", async () => {
    const { exit } = await captureReport(writeBaseline(await loadPolicy(repoRoot), ["src"]));

    expect(Exit.isFailure(exit)).toBe(true);
  });
});

describe("explain", { concurrent: false }, () => {
  it("prints the allowlist, the prohibitions, the folder rule, and the siblings owed", async () => {
    const { output } = await captureReport(
      explain(await loadPolicy(repoRoot), "src/thing.repository.ts"),
    );

    expect(output).toContain("may import:");
    expect(output).toContain("src/imports");
    expect(output).toContain("lives in:");
    expect(output).toContain("owes:");
    expect(output).toContain("src/thing.repository-live.ts");
  });

  it("names the rules of every other family that speak to the file", async () => {
    const view = (await captureReport(explain(await loadPolicy(repoRoot), "src/thing.view.tsx")))
      .output;

    expect(view).toContain("may not name (exports):");
    expect(view).toContain("no-factories");
    expect(view).toContain("vocabulary (members):");
    expect(view).toContain("src/*.view.tsx/members-0");
    expect(view).toContain("may export (surface):");
    expect(view).toContain("src/*.view.tsx/surface-0");
    expect(view).not.toContain("graph:");

    const bus = (await captureReport(explain(await loadPolicy(repoRoot), "lib/bus.ts"))).output;
    expect(bus).toContain("graph:");
    expect(bus).toContain("no-cycles");
    expect(bus).toContain("(cycles)");
  });

  it("says so when no tier above the file states an allowlist", async () => {
    const { output } = await captureReport(explain(await loadPolicy(repoRoot), "lib/bus.ts"));

    expect(output).toContain("no tier above this file states an allowlist");
  });
});

describe("coverage", { concurrent: false }, () => {
  it("reports each family's reach and the adoption backlog", async () => {
    const { output } = await captureReport(coverage(await loadPolicy(repoRoot), ["src", "lib"]));

    expect(output).toContain("5 files under src, lib");
    // src/ has an allowlist; lib/ does not.
    expect(output).toMatch(/imports\s+2\/5\s+40%/);
    expect(output).toContain("unrestricted tiers: (none)");
  });

  it("fails check when a family is under the floor the policy states", async () => {
    const policy = await loadPolicy(repoRoot);

    const floored = {
      ...policy,
      config: { ...policy.config, limits: { coverage: { imports: 0.5 } } },
    };

    const { exit, output } = await captureReport(check(floored, ["src", "lib"]));

    expect(Exit.isFailure(exit)).toBe(true);
    expect(output).toContain("coverage is below the floor");
    expect(output).toContain("imports: 40% covered, floor 50%");
  });

  // A fraction moves when the tree does: deleting files a rule reached
  // lowers it, though the policy reaches exactly what it did. The count of
  // what is left unreached does not.
  it("holds the files a family leaves unreached to a count, which deleting reached files cannot move", async () => {
    const policy = await loadPolicy(repoRoot);

    const capped = (imports: number) => ({
      ...policy,
      config: { ...policy.config, limits: { unreached: { imports } } },
    });

    const over = await captureReport(check(capped(2), ["src", "lib"]));
    expect(Exit.isFailure(over.exit)).toBe(true);
    expect(over.output).toContain(
      "more files are unreached than the ceiling the policy states for itself:",
    );
    expect(over.output).toContain("  imports: 3 files unreached, ceiling 2");

    const report = JSON.parse(
      (await captureReport(check(capped(2), ["src", "lib"], "json"))).output,
    ) as CheckReport;

    expect(report.coverage.imports).toEqual({ covered: 2, total: 5, ceiling: 2 });
    expect(report.ok).toBe(false);

    const held = await captureReport(check(capped(3), ["src", "lib"]));
    expect(held.output).not.toContain("more files are unreached");
    // `lib` alone is the tree with every reached file deleted: 0% covered,
    // where it was 40%, and still three files unreached.
    const shrunk = await captureReport(check(capped(3), ["lib"]));
    expect(shrunk.output).not.toContain("more files are unreached");

    const floored = {
      ...policy,
      config: { ...policy.config, limits: { coverage: { imports: 0.4 } } },
    };

    expect((await captureReport(check(floored, ["src", "lib"]))).output).not.toContain(
      "coverage is below the floor",
    );
    expect((await captureReport(check(floored, ["lib"]))).output).toContain(
      "coverage is below the floor",
    );

    const text = await captureReport(coverage(capped(4), ["src", "lib"]));
    expect(text.output).toMatch(/imports\s+2\/5\s+40%.*3 unreached ≤ 4 ✓, lower it to 3/);
  });

  it("leaves what `limits.outside` names out of every count the limits hold", async () => {
    const policy = await loadPolicy(repoRoot);

    const outside = {
      ...policy,
      config: {
        ...policy.config,
        limits: {
          outside: ["lib/**", "etc/**"],
          coverage: { imports: 1 },
          unreached: { imports: 0 },
          conformance: { residue: 0 },
        },
      },
    };

    const report = JSON.parse(
      (await captureReport(check(outside, ["src", "lib", "etc"], "json"))).output,
    ) as CheckReport;

    // Six files walked, and judged; two counted.
    expect(report.files).toBe(6);
    expect(report.outside).toBe(4);
    expect(report.coverage.imports).toEqual({ covered: 2, total: 2, floor: 1, ceiling: 0 });
    // etc/stray.ts is still a file no family reaches, and no longer residue
    // the limits hold.
    expect(report.conformance.residue).toEqual({ count: 0, ceiling: 0 });
    const { output } = await captureReport(check(outside, ["src", "lib", "etc"]));
    expect(output).not.toContain("coverage is below the floor");
    expect(output).not.toContain("more files are unreached");
    expect(output).not.toContain("conformance is above the ceiling");

    const text = await captureReport(coverage(outside, ["src", "lib", "etc"]));
    expect(text.output).toContain("6 files under src, lib, etc, 4 files outside the limits");
    expect(text.output).toMatch(/imports\s+2\/2\s+100%/);
  });
});

describe("facts", { concurrent: false }, () => {
  it("prints every edge with its bindings, and every declared and called name", async () => {
    const { output } = await captureReport(
      facts(await loadPolicy(repoRoot), "src/thing.repository.ts"),
    );

    expect(output).toContain("edges:");
    expect(output).toContain("../lib/bus.ts");
    expect(output).toContain("named     makeBus");
    expect(output).toContain("members:");
    expect(output).toContain("ThingRepositoryShape.findOneById");
    expect(output).toContain("calls: (none)");
    expect(output).toContain("exports:");
    expect(output).toContain("named     x  (variable)");
  });

  it("emits the same facts as JSON", async () => {
    const { output } = await captureReport(
      facts(await loadPolicy(repoRoot), "src/thing.view.tsx", "json"),
    );

    const parsed = JSON.parse(output) as {
      file: string;
      edges: Array<unknown>;
      memberSites: Array<{ subject: string; name: string }>;
    };

    expect(parsed.file).toBe("src/thing.view.tsx");
    expect(parsed.edges).toEqual([]);
    expect(parsed.memberSites).toEqual([
      { file: "src/thing.view.tsx", subject: "calls", name: "useState" },
    ]);
  });

  it("fails on a file it cannot read", async () => {
    const { exit } = await captureReport(facts(await loadPolicy(repoRoot), "src/missing.ts"));

    expect(Exit.isFailure(exit)).toBe(true);
  });
});

// `run` is the dispatcher: its job is picking the command and the roots, which
// is what these assert. The reporting each command does is covered above —
// Vitest re-patches `process.stdout.write` across an await, so output written
// after `run`'s own async config load lands in its capture rather than ours.
describe("run", { concurrent: false }, () => {
  it("defaults to check", async () => {
    const { exit } = await captureReport(run(repoRoot, ["check", "src", "lib"]));

    expect(Exit.isFailure(exit)).toBe(true);
  });

  it("routes explain", async () => {
    const { exit } = await captureReport(run(repoRoot, ["explain", "src/thing.repository.ts"]));

    expect(Exit.isSuccess(exit)).toBe(true);
  });

  it("refuses explain without a file", async () => {
    const { exit } = await captureReport(run(repoRoot, ["explain"]));

    expect(Exit.isFailure(exit)).toBe(true);
  });

  it("routes check with --json anywhere in the arguments", async () => {
    const { exit, output } = await captureReport(run(repoRoot, ["check", "src", "--json", "lib"]));
    const report = JSON.parse(output) as CheckReport;

    expect(Exit.isFailure(exit)).toBe(true);
    expect(report.roots).toEqual(["src", "lib"]);
    expect(report.manifest.path).toBe("architecture.config.mjs");
  });

  it("routes coverage", async () => {
    const { exit } = await captureReport(run(repoRoot, ["coverage", "src", "lib"]));

    expect(Exit.isSuccess(exit)).toBe(true);
  });

  it("routes facts, with --json anywhere in the arguments", async () => {
    const { exit } = await captureReport(run(repoRoot, ["facts", "--json", "src/thing.view.tsx"]));

    expect(Exit.isSuccess(exit)).toBe(true);
  });

  it("refuses facts without a file", async () => {
    const { exit } = await captureReport(run(repoRoot, ["facts", "--json"]));

    expect(Exit.isFailure(exit)).toBe(true);
  });

  it("refuses a command it does not have", async () => {
    const { exit } = await captureReport(run(repoRoot, ["lint"]));

    expect(Exit.isFailure(exit)).toBe(true);
  });

  it("routes conformance, with --against naming another manifest", async () => {
    const { exit, output } = await captureReport(
      run(repoRoot, ["conformance", "src", "--json", "--against", "target.config.mjs", "lib"]),
    );

    const snapshot = JSON.parse(output) as Snapshot;

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(snapshot.roots).toEqual(["src", "lib"]);
    expect(snapshot.manifest.path).toBe("target.config.mjs");
    // The target allows the edge the repository's own manifest refuses.
    expect(snapshot.violations.map((one) => one.kind)).not.toContain("import");
  });

  it("refuses --against without a path, and on any command but conformance", async () => {
    const bare = await captureReport(run(repoRoot, ["conformance", "--against"]));
    expect(Exit.isFailure(bare.exit)).toBe(true);

    const onCheck = await captureReport(
      run(repoRoot, ["check", "--against", "target.config.mjs", "src"]),
    );

    expect(Exit.isFailure(onCheck.exit)).toBe(true);
    expect(JSON.stringify(onCheck.exit)).toContain("conformance");
  });
});

const ROOTS = ["src", "lib", "etc"];

const conformance = (
  policy: Parameters<typeof conformanceWith>[0],
  format: "text" | "json" = "text",
) =>
  conformanceWith(policy, ROOTS, {
    format,
    manifestPath: path.join(policy.repoRoot, "architecture.config.mjs"),
  });

describe("conformance", { concurrent: false }, () => {
  it("emits the snapshot with --json, and the core's codec accepts it", async () => {
    const { exit, output } = await captureReport(conformance(await loadPolicy(repoRoot), "json"));
    const decoded = decodeSnapshot(JSON.parse(output));

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(Result.isSuccess(decoded), JSON.stringify(decoded)).toBe(true);
  });

  it("never fails: the document says what check would have done", async () => {
    const { exit, output } = await captureReport(conformance(await loadPolicy(repoRoot), "json"));

    expect(Exit.isSuccess(exit)).toBe(true);
    expect((JSON.parse(output) as Snapshot).ok).toBe(false);
  });

  it("grows the check report: same files, roots, manifest, coverage and adoption", async () => {
    const policy = await loadPolicy(repoRoot);
    const snapshot = snapshotOf(policy, ROOTS, path.join(repoRoot, "architecture.config.mjs"));

    expect(snapshot.version).toBe(2);
    expect(snapshot.files).toBe(6);
    expect(snapshot.roots).toEqual(ROOTS);
    expect(snapshot.manifest.path).toBe("architecture.config.mjs");
    expect(snapshot.manifest.sha256).toMatch(/^[0-9a-f]{64}$/);
    expect(snapshot.coverage.imports).toEqual({ covered: 2, total: 6 });
    expect(snapshot.adoption).toEqual({ unrestricted: [], partial: [] });
    expect(snapshot.unresolved).toEqual([]);
    expect(snapshot.stale).toEqual([]);
    expect(snapshot.baseline).toEqual({ size: 0 });
  });

  it("names the residue: the file and the folder no family reaches", async () => {
    const snapshot = snapshotOf(
      await loadPolicy(repoRoot),
      ROOTS,
      path.join(repoRoot, "architecture.config.mjs"),
    );

    expect(snapshot.residue).toEqual({ files: ["etc/stray.ts"], folders: ["etc"] });
  });

  it("names the vacant node: an allowlist that selects no file, and leaves it out of the slack", async () => {
    const snapshot = snapshotOf(
      await loadPolicy(repoRoot),
      ROOTS,
      path.join(repoRoot, "architecture.config.mjs"),
    );

    expect(snapshot.vacant).toEqual([{ node: "src/ghost", allowances: 1 }]);
    expect(snapshot.slack).not.toContainEqual(expect.objectContaining({ node: "src/ghost" }));
  });

  it("reports an allowance nothing imports through as slack", async () => {
    const snapshot = snapshotOf(
      await loadPolicy(repoRoot),
      ROOTS,
      path.join(repoRoot, "architecture.config.mjs"),
    );

    // src/ allows `src/**`, and no file in src/ imports another.
    expect(snapshot.slack).toEqual([{ node: "src", kind: "allow", entry: "src/**" }]);
    expect(snapshot.concentration).toEqual([]);
  });

  it("drops the slack once an import uses the allowance", async () => {
    const policy = await loadPolicy(repoRoot);
    const target = snapshotOf(policy, ROOTS, path.join(repoRoot, "target.config.mjs"));
    expect(target.slack).toEqual([{ node: "src", kind: "allow", entry: "src/**" }]);

    const against = await loadPolicy(repoRoot, "target.config.mjs");
    const used = snapshotOf(against, ROOTS, path.join(repoRoot, "target.config.mjs"));
    // `lib/**` was added to the target and src/thing.repository.ts reaches lib/bus.ts.
    expect(used.slack).toEqual([{ node: "src", kind: "allow", entry: "src/**" }]);
    expect(used.violations.map((one) => one.kind)).not.toContain("import");
  });

  it("counts every cycle in the graph, in a rule's scope or not", async () => {
    const snapshot = snapshotOf(
      await loadPolicy(repoRoot),
      ROOTS,
      path.join(repoRoot, "architecture.config.mjs"),
    );

    expect(snapshot.cycles).toBe(1);
  });

  it("orders violations by the height of their target, leaves first", async () => {
    const snapshot = snapshotOf(
      await loadPolicy(repoRoot),
      ROOTS,
      path.join(repoRoot, "architecture.config.mjs"),
    );

    const fingerprints = snapshot.violations.map((one) => one.fingerprint);

    const at = (prefix: string): number => {
      const index = fingerprints.findIndex((one) => one.startsWith(prefix));

      if (index === -1) throw new Error(`no violation ${prefix} in ${fingerprints.join("\n")}`);

      return index;
    };

    // The edge to lib/bus.ts, which imports nothing, is nearest the ground;
    // the missing sibling is about thing.repository.ts itself, which stands
    // one above bus.ts — so the edge is listed first.
    expect(at("import|src/imports|src/thing.repository.ts|lib/bus.ts")).toBeLessThan(
      at("structure|src/*.repository.ts/requires|src/thing.repository.ts"),
    );

    // Same height, fingerprint order — so the list is the same on every run.
    const again = snapshotOf(
      await loadPolicy(repoRoot),
      ROOTS,
      path.join(repoRoot, "architecture.config.mjs"),
    );

    expect(again.violations.map((one) => one.fingerprint)).toEqual(fingerprints);
  });

  it("renders every section as text", async () => {
    const { exit, output } = await captureReport(conformance(await loadPolicy(repoRoot)));

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(output).toContain("6 files under src, lib, etc, against architecture.config.mjs");
    expect(output).toContain("coverage");
    expect(output).toContain("residue: 1 file no family reaches, 1 folder wholly");
    expect(output).toContain("  etc/");
    expect(output).toContain("vacant: 1 node selects no file");
    expect(output).toContain("  src/ghost  1 allowance");
    expect(output).toContain("violations: ");
    expect(output).toContain("nearest the ground first");
    expect(output).toContain("slack: 1 allowance nothing imports through");
    expect(output).toContain('  src: allow "src/**"');
    expect(output).toContain("cycles: 1");
    expect(output).toContain("baseline: 0 entries");
  });

  it("marks each measure against its ceiling, and says when the ceiling can come down", async () => {
    const policy = await loadPolicy(repoRoot);

    const capped = {
      ...policy,
      config: {
        ...policy.config,
        limits: { conformance: { residue: 0, vacant: 1, slack: 3, concentration: 0 } },
      },
    };

    const { exit, output } = await captureReport(conformance(capped));

    // A measurement, never a gate: over the ceiling is a mark, not a failure.
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(output).toContain("residue: 1 file no family reaches, 1 folder wholly  > 0 ✗");
    expect(output).toContain("vacant: 1 node selects no file  ≤ 1 ✓");
    expect(output).not.toContain("vacant: 1 node selects no file  ≤ 1 ✓, lower");
    expect(output).toContain("slack: 1 allowance nothing imports through  ≤ 3 ✓, lower it to 1");
    // A ceiling on concentration shows the section even when nothing is concentrated.
    expect(output).toContain(
      "concentrated: 0 allowances used at fewer than half the nodes granted  ≤ 0 ✓",
    );

    const snapshot = JSON.parse(
      (await captureReport(conformance(capped, "json"))).output,
    ) as Snapshot;

    expect(snapshot.conformance.slack).toEqual({ count: 1, ceiling: 3 });
    expect(Result.isSuccess(decodeSnapshot(snapshot))).toBe(true);
  });
});

// The baseline is one mutable file, so its tests get a repository of their own
// rather than racing the ones above for the same path.
const baselineRoot = path.resolve(here, "../../../.tmp-cli-baseline-tests");
const baselineAt = path.join(baselineRoot, ".architecture-baseline.json");

const writeIn = (root: string, file: string, source: string) => {
  const at = path.join(root, file);
  mkdirSync(path.dirname(at), { recursive: true });
  writeFileSync(at, source);
};

beforeAll(() => {
  mkdirSync(baselineRoot, { recursive: true });
  writeIn(
    baselineRoot,
    "architecture.config.mjs",
    MANIFEST.replace("tree: {", 'baseline: ".architecture-baseline.json",\n  tree: {'),
  );
  writeIn(baselineRoot, "tsconfig.json", JSON.stringify({ compilerOptions: { baseUrl: "." } }));
  writeIn(baselineRoot, "src/thing.repository.ts", 'import { makeBus } from "../lib/bus.ts";\n');
  writeIn(baselineRoot, "lib/bus.ts", "export const makeBus = 1;\n");
});

afterAll(() => {
  rmSync(baselineRoot, { force: true, recursive: true });
});

describe("baseline", { concurrent: false }, () => {
  it("records every violation as a fingerprint", async () => {
    const { exit } = await captureReport(
      writeBaseline(await loadPolicy(baselineRoot), ["src", "lib"]),
    );

    const written = JSON.parse(readFileSync(baselineAt, "utf8")) as { entries: Array<string> };

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(written.entries).toEqual(
      expect.arrayContaining([
        expect.stringContaining("import|src/imports|src/thing.repository.ts"),
      ]),
    );
  });

  it("carries what it recorded, and says how many", async () => {
    const { exit, output } = await captureReport(
      check(await loadPolicy(baselineRoot), ["src", "lib"]),
    );

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(output).toContain("carried by the baseline");
  });

  it("is ok in JSON with every finding marked baselined", async () => {
    const { exit, output } = await captureReport(
      check(await loadPolicy(baselineRoot), ["src", "lib"], "json"),
    );

    const report = JSON.parse(output) as CheckReport;

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(report.ok).toBe(true);
    expect(report.violations.length).toBeGreaterThan(0);
    expect(report.violations.every((one) => one.baselined)).toBe(true);
    expect(report.stale).toEqual([]);
  });

  // The ratchet's teeth. A baseline that keeps entries the code no longer
  // produces stops being a record of debt and becomes a place to hide.
  it("fails on an entry that no longer fires, and says how to prune it", async () => {
    writeFileSync(
      baselineAt,
      JSON.stringify({ version: 1, entries: ["import|src/imports|src/gone.ts|lib/bus.ts"] }),
    );

    const { exit, output } = await captureReport(
      check(await loadPolicy(baselineRoot), ["src", "lib"]),
    );

    expect(Exit.isFailure(exit)).toBe(true);
    expect(output).toContain("no longer fire");
    expect(output).toContain("architecture baseline");
  });

  it("lists the stale entry under `stale` in JSON, and is not ok", async () => {
    const { exit, output } = await captureReport(
      check(await loadPolicy(baselineRoot), ["src", "lib"], "json"),
    );

    const report = JSON.parse(output) as CheckReport;

    expect(Exit.isFailure(exit)).toBe(true);
    expect(report.ok).toBe(false);
    expect(report.stale).toEqual(["import|src/imports|src/gone.ts|lib/bus.ts"]);
  });
});

describe("resolution and a damaged baseline", { concurrent: false }, () => {
  it("reports an unresolvable specifier when the policy asks it to", async () => {
    const root = path.resolve(here, "../../../.tmp-cli-unresolved");
    writeIn(
      root,
      "architecture.config.mjs",
      MANIFEST.replace('unresolved: "off"', 'unresolved: "error"'),
    );
    writeIn(root, "tsconfig.json", JSON.stringify({ compilerOptions: { baseUrl: "." } }));
    writeIn(root, "src/thing.repository.ts", 'import { x } from "nowhere-at-all";\n');

    const { exit, output } = await captureReport(check(await loadPolicy(root), ["src"]));
    rmSync(root, { force: true, recursive: true });

    expect(Exit.isFailure(exit)).toBe(true);
    expect(output).toContain("unresolved:");
  });

  // A baseline nobody can parse carries nothing, which is the safe direction:
  // every violation reports.
  it("carries nothing when the baseline file is not readable as JSON", async () => {
    writeFileSync(baselineAt, "{ not json");

    const { exit, output } = await captureReport(
      check(await loadPolicy(baselineRoot), ["src", "lib"]),
    );

    rmSync(baselineAt, { force: true });

    expect(Exit.isFailure(exit)).toBe(true);
    expect(output).not.toContain("carried by the baseline");
  });

  // Taken for empty all the same, but said, and why: an absent baseline is
  // the one that says nothing.
  it("says why a baseline that is there was taken for empty", async () => {
    const said = async (command: string) =>
      baselineWarningOf(await loadPolicy(baselineRoot), command);

    rmSync(baselineAt, { force: true });
    expect(await said("check")).toBeNull();

    writeFileSync(baselineAt, "{ not json");
    expect(await said("check")).toBe(
      "the baseline .architecture-baseline.json cannot be read, so it carries nothing and every violation reports: it is not JSON",
    );
    expect(await said("baseline")).toBe(
      "the baseline .architecture-baseline.json cannot be read, so it is written anew from the tree: it is not JSON",
    );

    writeFileSync(baselineAt, "[]");
    expect(await said("conformance")).toMatch(/: it is not a baseline: it has no `entries` list$/);

    rmSync(baselineAt, { force: true });
    mkdirSync(baselineAt);
    expect(await said("check")).toMatch(/: illegal operation on a directory$/);
    // Nothing promises the write will go where the read did not.
    expect(await said("baseline")).toMatch(
      /so it carries nothing and every violation reports: illegal operation on a directory$/,
    );
    rmSync(baselineAt, { force: true, recursive: true });

    // Root reads a file whatever its mode says.
    if (process.getuid?.() !== 0) {
      writeFileSync(baselineAt, JSON.stringify({ version: 1, entries: [] }), { mode: 0o200 });
      expect(await said("check")).toMatch(/: permission denied$/);
    }

    rmSync(baselineAt, { force: true });
  });

  it("routes the baseline command", async () => {
    const { exit } = await captureReport(run(baselineRoot, ["baseline", "src", "lib"]));
    rmSync(baselineAt, { force: true });

    expect(Exit.isSuccess(exit)).toBe(true);
  });
});

// A repository running two campaigns of the minimal shape — one objective
// each, no perimeter, no phases: a `file` one over a path shape, and a
// `match` one through the real ast-grep matcher. Driven through the
// ledger's whole life: no ledger, clear, a fix, the stale failure, clear
// again, a regression, the unrecorded-growth failure, concede, and what
// conformance says.
const campaignRoot = path.resolve(here, "../../../.tmp-cli-campaign-tests");

const ledgerAt = (campaign: string, objective: string) =>
  path.join(campaignRoot, ".architecture-campaigns", campaign, `${objective}.json`);

type LedgerFile = {
  sectors: Record<
    string,
    {
      entered: string;
      initial: number;
      cleared: number;
      closed: number;
      lastCleared: string;
      holdouts: Array<string>;
    }
  >;
  concessions: Array<Record<string, unknown>>;
  created: string;
};

const readLedger = (campaign: string, objective: string): LedgerFile =>
  JSON.parse(readFileSync(ledgerAt(campaign, objective), "utf8")) as LedgerFile;

const CAMPAIGN_MANIFEST = `export default {
  resolve: { scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }], unresolved: "off" },
  campaigns: {
    "legacy-to-modern": {
      why: "Nothing new is written under legacy/, and what is there moves out.",
      how: "Move the module under src/modern/ and update its importers.",
      owner: "@team/platform",
      scope: ["src/**"],
      staleAfter: "14d",
      onComplete: "remove",
      objectives: {
        "out-of-legacy": {
          holdout: "file",
          match: { path: { file: "^src/legacy/" } },
          probes: { fires: [{ path: "src/legacy/util.ts" }], ignores: [{ path: "src/util.ts" }] },
        },
      },
    },
    "no-throw": {
      why: "Errors are returned, not thrown.",
      how: "Return a Result instead of throwing.",
      scope: ["src/**"],
      staleAfter: "30d",
      objectives: {
        throws: {
          intent: "Errors are returned, not thrown.",
          holdout: "match",
          match: { syntax: { pattern: "throw new Error($$$)" } },
          probes: {
            fires: [{ path: "src/a.ts", source: "function f() { throw new Error('x'); }" }],
            ignores: [{ path: "src/b.ts", source: "function f() { return 1; }" }],
          },
        },
      },
    },
  },
  tree: { "src/": { layout: "open", children: {} } },
};
`;

const campaignPolicy = (now?: string) => {
  if (now !== undefined) process.env.ARCHITECTURE_NOW = now;
  else delete process.env.ARCHITECTURE_NOW;

  return loadPolicy(campaignRoot);
};

const checkCampaigns = async (format: "text" | "json" = "text") =>
  captureReport(check(await campaignPolicy(), ["src"], format));

beforeAll(() => {
  mkdirSync(campaignRoot, { recursive: true });
  writeIn(campaignRoot, "architecture.config.mjs", CAMPAIGN_MANIFEST);
  writeIn(campaignRoot, "tsconfig.json", JSON.stringify({ compilerOptions: { baseUrl: "." } }));
  writeIn(campaignRoot, "src/legacy/one.ts", "export const one = 1;\n");
  writeIn(campaignRoot, "src/legacy/two.ts", "export const two = 2;\n");
  writeIn(campaignRoot, "src/fine.ts", "export const fine = 1;\n");
  writeIn(
    campaignRoot,
    "src/thrower.ts",
    'export function parse(x: string) { if (x === "") throw new Error("empty"); return x; }\n',
  );
});

afterAll(() => {
  delete process.env.ARCHITECTURE_NOW;
  rmSync(campaignRoot, { force: true, recursive: true });
});

describe("campaigns", { concurrent: false }, () => {
  it("fails check on a campaign with hits and no ledger, and says how to clear it", async () => {
    const { exit, output } = await checkCampaigns();
    expect(Exit.isFailure(exit)).toBe(true);
    expect(output).toContain(
      "campaign legacy-to-modern: 1 sector in an objective's window that no ledger has seen",
    );
    expect(output).toContain("architecture objectives clear legacy-to-modern");
    const { output: json } = await checkCampaigns("json");
    const report = JSON.parse(json) as CheckReport;
    expect(report.ok).toBe(false);
    expect(report.campaigns.map((one) => [one.id, one.count, one.missingLedger])).toEqual([
      ["legacy-to-modern", 2, true],
      ["no-throw", 1, true],
    ]);
    expect(
      report.violations.filter((one) => one.kind === "campaign").map((one) => one.fingerprint),
    ).toEqual([
      "campaign|campaign/legacy-to-modern/out-of-legacy|src/legacy/one.ts|",
      "campaign|campaign/legacy-to-modern/out-of-legacy|src/legacy/two.ts|",
      expect.stringMatching(
        /^campaign\|campaign\/no-throw\/throws\|src\/thrower\.ts\|parse#[0-9a-f]{8}$/,
      ),
    ]);
    expect(report.violations.find((one) => one.kind === "campaign")).toMatchObject({
      objective: "out-of-legacy",
      sector: "scope",
      entry: "src/legacy/one.ts",
    });
  });

  it("clear writes a first ledger from what fires today, under the implicit sector", async () => {
    const policy = await campaignPolicy("2026-09-01T00:00:00Z");
    const first = await captureReport(objectives(policy, ["src"], ["clear", "legacy-to-modern"]));
    expect(Exit.isSuccess(first.exit)).toBe(true);
    expect(first.output).toContain(
      "legacy-to-modern/out-of-legacy: 1 sector entered (scope); 2 holdouts left.",
    );
    const ledger = readLedger("legacy-to-modern", "out-of-legacy");
    expect(ledger.sectors.scope).toMatchObject({
      initial: 2,
      cleared: 0,
      closed: 0,
      entered: "2026-09-01T00:00:00.000Z",
      holdouts: ["src/legacy/one.ts", "src/legacy/two.ts"],
    });
    expect(ledger.created).toBe("2026-09-01T00:00:00.000Z");
    // The sector's record and the plan are written beside it.
    expect(
      JSON.parse(
        readFileSync(
          path.join(campaignRoot, ".architecture-campaigns/legacy-to-modern/sectors/scope.json"),
          "utf8",
        ),
      ) as { reached: string | null },
    ).toMatchObject({ reached: null });
    await captureReport(
      objectives(await campaignPolicy("2026-09-01T00:00:00Z"), ["src"], ["clear", "no-throw"]),
    );
  });

  it("is ok once every hit is ledgered, with each marked ledgered in JSON", async () => {
    const { exit, output } = await checkCampaigns("json");
    const report = JSON.parse(output) as CheckReport;
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(report.ok).toBe(true);
    expect(
      report.violations.filter((one) => one.kind === "campaign").every((one) => one.ledgered),
    ).toBe(true);
  });

  it("fails on a fixed holdout until it is cleared, and clear stamps progress", async () => {
    rmSync(path.join(campaignRoot, "src/legacy/two.ts"));
    const { exit, output } = await checkCampaigns();
    expect(Exit.isFailure(exit)).toBe(true);
    expect(output).toContain("campaign legacy-to-modern: 1 ledger entry no longer fire");
    expect(output).toContain("architecture objectives clear legacy-to-modern");

    const cleared = await captureReport(
      objectives(await campaignPolicy("2026-09-10T00:00:00Z"), ["src"], ["clear"]),
    );

    expect(Exit.isSuccess(cleared.exit)).toBe(true);
    expect(cleared.output).toContain(
      "legacy-to-modern/out-of-legacy: 1 holdout cleared; 1 holdout left.",
    );
    expect(cleared.output).toContain("no-throw/throws: nothing to clear; 1 holdout left.");
    const ledger = readLedger("legacy-to-modern", "out-of-legacy");
    expect(ledger.sectors.scope).toMatchObject({
      cleared: 1,
      lastCleared: "2026-09-10T00:00:00.000Z",
      holdouts: ["src/legacy/one.ts"],
    });
    expect(Exit.isSuccess((await checkCampaigns()).exit)).toBe(true);
  });

  it("treats an edit inside the anchored declaration as the same match entry", async () => {
    writeIn(
      campaignRoot,
      "src/thrower.ts",
      'export function parse(x: string) {\n  if (x === "") throw new Error("nothing given");\n  return x;\n}\n',
    );
    const { exit, output } = await checkCampaigns("json");
    const report = JSON.parse(output) as CheckReport;
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(report.campaigns.find((one) => one.id === "no-throw")?.drifted).toBe(1);

    const cleared = await captureReport(
      objectives(await campaignPolicy(), ["src"], ["clear", "no-throw"]),
    );

    expect(cleared.output).toContain("no-throw/throws: 1 holdout rewritten; 1 holdout left.");
  });

  it("fails on unrecorded growth, and concede records it with a reason and an author", async () => {
    writeIn(campaignRoot, "src/legacy/three.ts", "export const three = 3;\n");
    const { exit, output } = await checkCampaigns();
    expect(Exit.isFailure(exit)).toBe(true);
    expect(output).toContain("campaign legacy-to-modern: 1 new hit the ledger does not carry");
    expect(output).toContain("Move the module under src/modern/ and update its importers.");
    expect(output).toContain('architecture objectives concede legacy-to-modern --reason "<why>"');

    const refused = await captureReport(
      objectives(await campaignPolicy(), ["src"], ["concede", "legacy-to-modern"]),
    );

    expect(Exit.isFailure(refused.exit)).toBe(true);

    const conceded = await captureReport(
      objectives(
        await campaignPolicy("2026-09-12T00:00:00Z"),
        ["src"],
        [
          "concede",
          "legacy-to-modern",
          "--reason",
          "vendored until v4",
          "--by",
          "someone@example.com",
        ],
      ),
    );

    expect(Exit.isSuccess(conceded.exit)).toBe(true);
    expect(conceded.output).toContain(
      "legacy-to-modern/out-of-legacy: 1 holdout conceded, recorded by someone@example.com",
    );
    const ledger = readLedger("legacy-to-modern", "out-of-legacy");
    expect(ledger.concessions).toEqual([
      {
        sector: "scope",
        at: "2026-09-12T00:00:00.000Z",
        by: "someone@example.com",
        delta: 1,
        reason: "vendored until v4",
        holdouts: ["src/legacy/three.ts"],
      },
    ]);
    expect(ledger.sectors.scope?.holdouts).toEqual(["src/legacy/one.ts", "src/legacy/three.ts"]);
    expect(Exit.isSuccess((await checkCampaigns()).exit)).toBe(true);
  });

  it("fails when the ledger does not add up", async () => {
    const at = ledgerAt("legacy-to-modern", "out-of-legacy");
    const ledger = readLedger("legacy-to-modern", "out-of-legacy");
    writeIn(campaignRoot, "src/legacy/four.ts", "export const four = 4;\n");
    const scope = ledger.sectors.scope;

    if (scope === undefined) throw new Error("no scope sector");
    writeFileSync(
      at,
      JSON.stringify({
        ...ledger,
        sectors: { scope: { ...scope, holdouts: [...scope.holdouts, "src/legacy/four.ts"] } },
      }),
    );
    const { exit, output } = await checkCampaigns();
    expect(Exit.isFailure(exit)).toBe(true);
    expect(output).toContain("a ledger does not add up");
    rmSync(path.join(campaignRoot, "src/legacy/four.ts"));
    writeFileSync(at, `${JSON.stringify(ledger, null, 2)}\n`);
  });

  it("reports progress and a stall in conformance, ordered stalled first", async () => {
    const stalled = await captureReport(
      conformanceWith(await campaignPolicy("2026-10-15T00:00:00Z"), ["src"], {
        format: "json",
        manifestPath: path.join(campaignRoot, "architecture.config.mjs"),
      }),
    );

    const snapshot = JSON.parse(stalled.output) as Snapshot;
    expect(Result.isSuccess(decodeSnapshot(snapshot))).toBe(true);
    expect(
      snapshot.campaigns.map((one) => [
        one.id,
        one.count,
        one.objectives[0]?.cleared,
        one.objectives[0]?.allowed,
        one.stalled,
      ]),
    ).toEqual([
      ["legacy-to-modern", 2, 1, 1, true],
      ["no-throw", 1, 0, 0, true],
    ]);
    // 2 left of 3 ever ledgered: a campaign with no phases has no ladder to
    // stand on, and its progress is still that ratio.
    expect(snapshot.campaigns[0]?.progress).toBeCloseTo(1 / 3);
    expect(snapshot.campaigns[0]?.steps).toBe(0);
    expect(snapshot.campaigns[0]?.owner).toBe("@team/platform");
    expect(snapshot.campaigns[0]?.sectors).toEqual([
      {
        name: "scope",
        phase: null,
        reached: null,
        files: 4,
        position: 0,
        residue: { "out-of-legacy": 2 },
        stalled: true,
      },
    ]);
    expect(snapshot.campaigns[0]?.plan).toEqual({ refined: [], changed: [], unreceipted: [] });

    const text = await captureReport(
      conformanceWith(await campaignPolicy("2026-10-15T00:00:00Z"), ["src"], {
        format: "text",
        manifestPath: path.join(campaignRoot, "architecture.config.mjs"),
      }),
    );

    expect(text.output).toContain("campaigns: 2 campaigns, 2 stalled");
    expect(text.output).toMatch(/legacy-to-modern\s+33%\s+2 left\s+@team\/platform\s+stalled/);
    expect(text.output).toMatch(/out-of-legacy\s+33%\s+2 left\s+1 cleared\s+1 conceded/);
  });

  it("notices a stall in check without failing, and fails a complete campaign declared remove", async () => {
    const { exit, output } = await captureReport(
      check(await campaignPolicy("2026-10-15T00:00:00Z"), ["src"], "text"),
    );

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(output).toContain("notice: campaign legacy-to-modern has stalled");

    rmSync(path.join(campaignRoot, "src/legacy/one.ts"));
    rmSync(path.join(campaignRoot, "src/legacy/three.ts"));
    await captureReport(objectives(await campaignPolicy(), ["src"], ["clear", "legacy-to-modern"]));
    const done = await checkCampaigns();
    expect(Exit.isFailure(done.exit)).toBe(true);
    expect(done.output).toContain(
      "campaign legacy-to-modern is complete and declares onComplete: remove",
    );
  });

  it("prints the status table, and explains a file's campaigns with a truth table", async () => {
    const status = await captureReport(campaigns(await campaignPolicy(), ["src"], []));
    expect(status.output).toContain("2 campaigns under src");
    expect(status.output).toMatch(/legacy-to-modern\s+100%\s+0 left.*complete/);

    const explained = await captureReport(
      explain(await campaignPolicy(), "src/thrower.ts", ["src"]),
    );

    expect(explained.output).toContain("campaigns:");
    expect(explained.output).toContain("campaign/no-throw: sector scope");
    expect(explained.output).toContain("in window: throws ✗");
    expect(explained.output).toContain(
      "campaign/no-throw/throws — Errors are returned, not thrown. (match; fires here)",
    );
    expect(explained.output).toMatch(/✓ syntax \{"pattern":"throw new Error\(\$\$\$\)"\} \(1\)/);
  });

  it("refuses the family's first verbs by name, and routes the commands through run", async () => {
    const retired = await captureReport(
      run(campaignRoot, ["campaigns", "init", "no-throw", "src"], "architecture.config.mjs"),
    );

    expect(Exit.isFailure(retired.exit)).toBe(true);
    const failure = Exit.isFailure(retired.exit) ? Cause.squash(retired.exit.cause) : null;
    expect((failure as { message?: string } | null)?.message).toContain("`campaigns init` is gone");

    const { exit, output } = await captureReport(
      run(campaignRoot, ["campaigns", "src"], "architecture.config.mjs"),
    );

    expect(Exit.isSuccess(exit)).toBe(true);
    expect(output).toContain("2 campaigns under src");

    const cleared = await captureReport(
      run(campaignRoot, ["objectives", "clear", "src"], "architecture.config.mjs"),
    );

    expect(Exit.isSuccess(cleared.exit)).toBe(true);
  });

  it("reads a ledger in the family's first layout, and clear moves it", async () => {
    const dir = path.join(campaignRoot, ".architecture-campaigns");
    const holdouts = readLedger("no-throw", "throws").sectors.scope?.holdouts ?? [];
    rmSync(path.join(dir, "no-throw"), { recursive: true, force: true });
    const legacyAt = path.join(dir, "no-throw.json");
    writeFileSync(
      legacyAt,
      JSON.stringify({
        version: 1,
        id: "no-throw",
        created: "2026-09-01T00:00:00.000Z",
        initial: 1,
        fixed: 0,
        lastProgress: "2026-09-01T00:00:00.000Z",
        regressions: [],
        entries: holdouts,
      }),
    );
    // `check` still fails on the complete campaign declared remove; the
    // old ledger carries the other's one hit.
    const { output } = await checkCampaigns("json");
    const report = JSON.parse(output) as CheckReport;
    expect(report.campaigns.find((one) => one.id === "no-throw")).toMatchObject({
      new: [],
      stale: [],
      missingLedger: false,
    });
    await captureReport(objectives(await campaignPolicy(), ["src"], ["clear", "no-throw"]));
    expect(readLedger("no-throw", "throws").sectors.scope).toMatchObject({ initial: 1, holdouts });
    expect(existsSync(legacyAt)).toBe(false);
  });
});

// A `report` term through the live source: one campaign runs a command that
// prints tsc-style lines, another reads an oxlint JSON report a build wrote.
// Each diagnostic is anchored on the declaration at its position.
const reportRoot = path.resolve(here, "../../../.tmp-cli-report-tests");

const REPORT_MANIFEST = `export default {
  resolve: { scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }], unresolved: "off" },
  campaigns: {
    "type-errors": {
      why: "The strict tsconfig cannot land while these remain.",
      how: "Fix the type error; do not add a cast.",
      scope: ["src/**"],
      staleAfter: "30d",
      objectives: {
        tsc: {
          holdout: "match",
          match: { report: { command: "node report.mjs", format: "tsc", codesNot: ["TS6133"] } },
          probes: {
            fires: [{ path: "src/a.ts", report: [{ line: 1, code: "TS2551", message: "m" }] }],
            ignores: [{ path: "src/b.ts", report: [{ line: 1, code: "TS6133", message: "unused" }] }],
          },
        },
      },
    },
    "lint-debt": {
      why: "Every finding the linter carries is a finding nobody reads.",
      how: "Fix the finding, or disable the rule with a reason.",
      scope: ["src/**"],
      staleAfter: "30d",
      objectives: {
        oxlint: {
          holdout: "match",
          match: { report: { file: "oxlint.json", format: "oxlint" } },
          probes: { fires: [{ path: "src/a.ts", report: [{ line: 1, code: "eslint(no-debugger)" }] }] },
        },
      },
    },
  },
  tree: { "src/": { layout: "open", children: {} } },
};
`;

beforeAll(() => {
  mkdirSync(reportRoot, { recursive: true });
  writeIn(reportRoot, "architecture.config.mjs", REPORT_MANIFEST);
  writeIn(reportRoot, "tsconfig.json", JSON.stringify({ compilerOptions: { baseUrl: "." } }));
  writeIn(
    reportRoot,
    "src/a.ts",
    "export function parse(x: string) {\n  return x.nope;\n}\nexport const top = 1;\n",
  );
  writeIn(
    reportRoot,
    "report.mjs",
    [
      "process.stdout.write(\"src/a.ts(2,12): error TS2551: Property 'nope' does not exist on type 'string'.\\n\");",
      "process.stdout.write(\"src/a.ts(2,10): error TS2551: Property 'nope' does not exist on type 'string'.\\n\");",
      // Printed twice at one position: one diagnostic.
      "process.stdout.write(\"src/a.ts(2,10): error TS2551: Property 'nope' does not exist on type 'string'.\\n\");",
      "process.stdout.write(\"src/a.ts(4,14): error TS6133: 'top' is declared but never used.\\n\");",
      "process.stdout.write(\"src/a.ts(9,1): error TS1005: ';' expected.\\n\");",
      "process.exitCode = 2;",
      "",
    ].join("\n"),
  );
  writeIn(
    reportRoot,
    "oxlint.json",
    JSON.stringify({
      diagnostics: [
        {
          message: "`debugger` statement is not allowed",
          code: "eslint(no-debugger)",
          severity: "error",
          filename: path.join(reportRoot, "src/a.ts"),
          labels: [{ span: { offset: 0, length: 1, line: 2, column: 3 } }],
        },
      ],
    }),
  );
});

afterAll(() => {
  rmSync(reportRoot, { force: true, recursive: true });
});

describe("a report term", { concurrent: false }, () => {
  it("runs the command once, reads the file, and anchors each diagnostic on its declaration", async () => {
    const { exit, output } = await captureReport(
      check(await loadPolicy(reportRoot), ["src"], "json"),
    );

    const report = JSON.parse(output) as CheckReport;
    expect(Exit.isFailure(exit)).toBe(true);

    const subjects = report.violations
      .filter((one) => one.kind === "campaign")
      .map((one) => `${one.ruleName}|${one.subject ?? ""}`);

    expect(subjects).toEqual([
      // Two identical diagnostics at two positions in `parse` are two
      // entries, and the one printed twice at one position is one; TS6133 is
      // excluded by `codesNot`; the one past the end of the file has no anchor.
      expect.stringMatching(/^campaign\/type-errors\/tsc\|#TS1005#[0-9a-f]{8}$/),
      expect.stringMatching(/^campaign\/type-errors\/tsc\|parse#TS2551#[0-9a-f]{8}$/),
      expect.stringMatching(/^campaign\/type-errors\/tsc\|parse#TS2551#[0-9a-f]{8}~2$/),
      expect.stringMatching(
        /^campaign\/lint-debt\/oxlint\|parse#eslint\(no-debugger\)#[0-9a-f]{8}$/,
      ),
    ]);
    expect(report.campaigns.map((one) => [one.id, one.count])).toEqual([
      ["type-errors", 3],
      ["lint-debt", 1],
    ]);
  });

  it("explains the term and its answer", async () => {
    const { output } = await captureReport(
      explain(await loadPolicy(reportRoot), "src/a.ts", ["src"]),
    );

    expect(output).toContain("✓ report tsc `node report.mjs` (3)");
    expect(output).toContain("✓ report oxlint file oxlint.json (1)");
  });

  it("is ledgered like any other campaign, and a reworded message is a drifted entry", async () => {
    const policy = await loadPolicy(reportRoot);
    await captureReport(objectives(policy, ["src"], ["clear"]));
    const ok = await captureReport(check(await loadPolicy(reportRoot), ["src"], "json"));
    expect(Exit.isSuccess(ok.exit), ok.output).toBe(true);

    writeIn(
      reportRoot,
      "report.mjs",
      [
        "process.stdout.write(\"src/a.ts(2,12): error TS2551: Property 'nope' does not exist on type 'string'. Did you mean 'normalize'?\\n\");",
        "process.stdout.write(\"src/a.ts(9,1): error TS1005: ';' expected.\\n\");",
        "",
      ].join("\n"),
    );

    const { exit, output } = await captureReport(
      check(await loadPolicy(reportRoot), ["src"], "json"),
    );

    const report = JSON.parse(output) as CheckReport;
    const typeErrors = report.campaigns.find((one) => one.id === "type-errors");
    // One TS2551 reworded (drifted, still carried), the other gone (stale).
    expect(typeErrors?.drifted).toBe(1);
    expect(typeErrors?.stale).toHaveLength(1);
    expect(typeErrors?.new).toEqual([]);
    expect(Exit.isFailure(exit)).toBe(true);
  });

  it("fails to load when the report file is missing, naming it", async () => {
    rmSync(path.join(reportRoot, "oxlint.json"));
    const { exit } = await captureReport(check(await loadPolicy(reportRoot), ["src"], "json"));
    expect(Exit.isFailure(exit)).toBe(true);
    const cause = Exit.isFailure(exit) ? String(Cause.squash(exit.cause)) : "";
    expect(cause).toContain("the report file oxlint.json cannot be read");
  });
});
