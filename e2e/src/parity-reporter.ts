import { readdirSync } from "node:fs";
import * as path from "node:path";

import type { Reporter, TestModule } from "vitest/node";

import { entryMatches, EXCLUDED, EXCLUDED_TESTS, type ParityEntry } from "./parity.js";

type Collected = {
  readonly file: string;
  readonly name: string;
  // The test's top-level `describe`, the scenario it shares a fixture with.
  readonly scenario: string;
  readonly ran: boolean;
};

const relative = (source: string, file: string): string =>
  path.relative(source, file).split(path.sep).join("/");

// The parity run's guard. It fails the run on an entry that:
//
// - names no test (a renamed test would otherwise leave the list and be
//   skipped with nobody told) — judged only when every test file was
//   collected, so a run narrowed by a file filter does not report every
//   other entry as renamed;
// - names a test in an excluded file;
// - names a test that did not run (`it.skip`, or a setup that failed);
// - names a test that ran without a test declared before it in the same
//   scenario. A scenario's tests share one fixture and run in order, a later
//   one leaning on what an earlier one wrote, so a test runs in the parity
//   run only with the ones before it: list the scenario, or them too.
//
// It fails it too on a test no entry names and no exclusion covers, so a new
// test cannot be skipped with nobody told, and on an exclusion that names no
// test or a listed one.
export class ParityReporter implements Reporter {
  readonly #entries: ReadonlyArray<ParityEntry>;
  readonly #source: string;

  constructor(entries: ReadonlyArray<ParityEntry>, source: string) {
    this.#entries = entries;
    this.#source = source;
  }

  public onTestRunEnd(testModules: ReadonlyArray<TestModule>): void {
    if (this.#entries.length === 0) return;

    const problems: Array<string> = [];
    const collected: Array<Collected> = [];
    const files = new Set<string>();
    const unloaded: Array<string> = [];

    for (const module of testModules) {
      const file = relative(this.#source, module.moduleId);
      const tests = [...module.children.allTests()];

      files.add(file);

      if (tests.length === 0 && module.state() === "failed") unloaded.push(file);

      for (const test of tests) {
        collected.push({
          file,
          name: test.fullName,
          scenario: test.fullName.split(" > ")[0] ?? test.fullName,
          ran: test.result().state !== "skipped",
        });
      }
    }

    const missing = readdirSync(this.#source, { recursive: true, encoding: "utf8" })
      .map((file) => file.split(path.sep).join("/"))
      .filter((file) => file.endsWith(".test.ts") && !files.has(file) && !(file in EXCLUDED));

    for (const entry of this.#entries) {
      const label = entry.join(" > ");
      const named = collected.filter((one) => entryMatches(entry, one.name));

      if (named.length === 0) {
        if (unloaded.length > 0) {
          problems.push(`"${label}" could not be checked: ${unloaded.join(", ")} failed to load`);
        } else if (missing.length === 0) {
          problems.push(`"${label}" names no test; was it renamed?`);
        }

        continue;
      }

      for (const one of named) {
        if (one.file in EXCLUDED) {
          problems.push(`"${label}" names a test in ${one.file}, which is excluded from parity`);
          continue;
        }

        if (!one.ran) {
          problems.push(`"${one.name}" is listed and did not run`);
          continue;
        }

        const siblings = collected.filter(
          (other) => other.file === one.file && other.scenario === one.scenario,
        );

        const before = siblings.slice(0, siblings.indexOf(one));
        const skipped = before.find((other) => !other.ran);

        if (skipped !== undefined) {
          problems.push(
            `"${one.name}" ran without "${skipped.name}" before it; ` +
              `list the scenario ["${one.scenario}"], or every test before it`,
          );
        }
      }
    }

    const excluded = Object.keys(EXCLUDED_TESTS);

    for (const one of collected) {
      if (one.file in EXCLUDED) continue;

      const listed = this.#entries.some((entry) => entryMatches(entry, one.name));
      const exclusion = excluded.find((name) => entryMatches([name], one.name));

      if (listed && exclusion !== undefined) {
        problems.push(`"${one.name}" is both listed and excluded`);
      }

      if (!listed && exclusion === undefined) {
        problems.push(
          `"${one.name}" (${one.file}) is neither listed nor excluded; ` +
            "list its scenario in PARITY, or say in EXCLUDED_TESTS why the Rust engine is not held to it",
        );
      }
    }

    if (missing.length === 0 && unloaded.length === 0) {
      for (const name of excluded) {
        if (!collected.some((one) => entryMatches([name], one.name))) {
          problems.push(`the exclusion "${name}" names no test; was it renamed?`);
        }
      }
    }

    if (problems.length === 0) return;

    process.stderr.write(
      `\nThe parity list (e2e/src/parity.ts) is wrong:\n${problems.map((one) => `  - ${one}`).join("\n")}\n`,
    );
    process.exitCode = 1;
  }
}
