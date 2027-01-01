import { type ChildProcessWithoutNullStreams, spawn, spawnSync } from "node:child_process";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

import type { Repo } from "./repo.js";

// The bin a user installs, run as a subprocess from the fixture's root: the
// point is what it prints, writes and exits with.

const here = path.dirname(fileURLToPath(import.meta.url));

export const ROOT = path.resolve(here, "../..");

// The bin under test: `GOODBONES_BIN`, relative to the repository root when it
// is not absolute, else the release build `pnpm run e2e` makes first.
export const BIN = path.resolve(ROOT, process.env.GOODBONES_BIN ?? "target/release/goodbones");

// This process's environment without `NODE_PATH`, which pnpm's bin shims set
// to the workspace's store. The resolver reads it, so a package this workspace
// installs would resolve from inside a fixture that never stubbed it.
const { NODE_PATH: _nodePath, ...ENV } = process.env;

export type CliResult = {
  readonly code: number;
  readonly stdout: string;
  readonly stderr: string;
};

export type CliOptions = {
  readonly env?: Readonly<Record<string, string>>;
  // The bin to run; defaults to `BIN`.
  readonly bin?: string;
  // The most stdout a run may print; `--json` over a large tree exceeds Node's
  // default of one megabyte.
  readonly maxBuffer?: number;
};

export const cli = (
  // Only its folder: a run needs no manifest, nor anything else, in it.
  repo: Pick<Repo, "root">,
  argv: ReadonlyArray<string>,
  options: CliOptions = {},
): CliResult => {
  const run = spawnSync(options.bin ?? BIN, [...argv], {
    cwd: repo.root,
    env: { ...ENV, ...options.env },
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    ...(options.maxBuffer === undefined ? {} : { maxBuffer: options.maxBuffer }),
  });

  if (run.error !== undefined) throw run.error;

  return { code: run.status ?? -1, stdout: run.stdout, stderr: run.stderr };
};

// A line that goodbones printed, run as a user does who pastes it: by `sh`,
// with the bin under test as `goodbones`.
export const paste = (
  repo: Pick<Repo, "root">,
  line: string,
  options: Pick<CliOptions, "env"> = {},
): CliResult => {
  const run = spawnSync("sh", ["-c", `goodbones() { "$BIN_UNDER_TEST" "$@"; }\n${line}`], {
    cwd: repo.root,
    env: { ...ENV, ...options.env, BIN_UNDER_TEST: BIN },
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });

  if (run.error !== undefined) throw run.error;

  return { code: run.status ?? -1, stdout: run.stdout, stderr: run.stderr };
};

// A verb that runs until it is stopped, which is the caller's to do.
export const start = (
  repo: Pick<Repo, "root">,
  argv: ReadonlyArray<string>,
  options: Pick<CliOptions, "env"> = {},
): ChildProcessWithoutNullStreams =>
  spawn(BIN, [...argv], { cwd: repo.root, env: { ...ENV, ...options.env } });

// The shape `check --json` prints. Declared here rather than imported, since
// this is the contract under test.
export type ViolationKind =
  "import" | "export" | "structure" | "member" | "surface" | "graph" | "campaign" | "cargo";

export type CheckJson = {
  readonly version: 1;
  readonly files: number;
  readonly outside: number;
  readonly roots: ReadonlyArray<string>;
  readonly ok: boolean;
  readonly manifest: { readonly path: string; readonly sha256: string };
  readonly violations: ReadonlyArray<{
    readonly fingerprint: string;
    readonly kind: ViolationKind;
    readonly ruleName: string;
    readonly file: string;
    readonly subject: string | null;
    readonly message: string;
    readonly baselined: boolean;
    readonly ledgered: boolean;
    readonly objective?: string;
    readonly sector?: string;
    readonly entry?: string;
  }>;
  readonly unresolved: ReadonlyArray<{
    readonly file: string;
    readonly specifier: string;
    readonly detail: string;
  }>;
  // The files no pack could parse.
  readonly unparsed: ReadonlyArray<string>;
  // The files a node states a rule over and no pack reads, by folder and node.
  readonly unread: ReadonlyArray<{
    readonly folder: string;
    readonly node: string;
    readonly rules: ReadonlyArray<string>;
    readonly language?: string;
    readonly files: ReadonlyArray<string>;
  }>;
  readonly stale: ReadonlyArray<string>;
  readonly coverage: Readonly<
    Record<
      "imports" | "structure" | "members" | "surface" | "graph",
      { readonly covered: number; readonly total: number; readonly floor?: number }
    >
  >;
  readonly conformance: Readonly<
    Record<
      "residue" | "vacant" | "slack" | "concentration",
      { readonly count: number; readonly ceiling?: number }
    >
  >;
  readonly adoption: {
    readonly unrestricted: ReadonlyArray<string>;
    readonly partial: ReadonlyArray<string>;
  };
  readonly campaigns: ReadonlyArray<{
    readonly id: string;
    readonly count: number;
    readonly new: ReadonlyArray<{
      readonly objective: string;
      readonly sector: string;
      readonly entry: string;
    }>;
    readonly stale: ReadonlyArray<{
      readonly objective: string;
      readonly sector: string;
      readonly entry: string;
    }>;
    readonly drifted: number;
    readonly missingLedger: boolean;
    readonly unmeasured: ReadonlyArray<{ readonly objective: string; readonly sector: string }>;
    readonly arithmetic: boolean;
    readonly complete: boolean;
    readonly stalled: boolean;
    readonly onComplete: "keep" | "remove";
    readonly objectives: ReadonlyArray<{
      readonly id: string;
      readonly count: number;
      readonly ledgered: boolean;
      // A scalar objective's number across its sectors in window.
      readonly measure?: {
        readonly direction: "down" | "up";
        readonly value: number | null;
        readonly recorded: number | null;
        readonly target: number | null;
        readonly tolerance: number;
      };
    }>;
    readonly sectors: ReadonlyArray<{
      readonly name: string;
      readonly phase: string | null;
      readonly reached: string | null;
      readonly files: number;
      readonly residue: Readonly<Record<string, number>>;
    }>;
    readonly plan: {
      readonly refined: ReadonlyArray<string>;
      readonly changed: ReadonlyArray<string>;
      readonly unreceipted: ReadonlyArray<string>;
    };
    // The files that hold it; absent when none do.
    readonly unparsed?: ReadonlyArray<string>;
  }>;
};

export type CheckResult = CliResult & { readonly json: CheckJson };

// `check --json` over these roots. stdout must be exactly one JSON object;
// anything else there is a failure of the contract, not of the scenario.
export const check = (
  repo: Repo,
  roots: ReadonlyArray<string>,
  options: CliOptions = {},
): CheckResult => {
  const result = cli(repo, ["check", "--json", ...roots], options);
  let json: CheckJson;

  try {
    json = JSON.parse(result.stdout) as CheckJson;
  } catch (cause) {
    throw new Error(
      `check --json did not print one JSON object (exit ${String(result.code)}).\n` +
        `stdout:\n${result.stdout}\nstderr:\n${result.stderr}\n${String(cause)}`,
    );
  }

  return { ...result, json };
};

export const fingerprintsOf = (json: CheckJson): ReadonlyArray<string> =>
  json.violations.map((one) => one.fingerprint).sort();

export const reportableOf = (json: CheckJson): ReadonlyArray<string> =>
  json.violations
    .filter((one) => !one.baselined && !one.ledgered)
    .map((one) => one.fingerprint)
    .sort();
