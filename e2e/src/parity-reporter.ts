import * as path from "node:path";

import type { Reporter, TestModule } from "vitest/node";

import { entryMatches, EXCLUDED, type ParityEntry } from "./parity.js";

// The parity run's guard. A `PARITY` entry that names no test, names a test in
// an excluded file, or names a test that did not run (`it.skip`, or a setup
// that failed) fails the run: otherwise a renamed test would leave the list
// and be skipped with nobody told.
export class ParityReporter implements Reporter {
  readonly #entries: ReadonlyArray<ParityEntry>;
  readonly #source: string;

  constructor(entries: ReadonlyArray<ParityEntry>, source: string) {
    this.#entries = entries;
    this.#source = source;
  }

  public onTestRunEnd(testModules: ReadonlyArray<TestModule>): void {
    const problems: Array<string> = [];

    const collected: Array<{
      readonly file: string;
      readonly name: string;
      readonly ran: boolean;
    }> = [];

    for (const module of testModules) {
      const file = path.relative(this.#source, module.moduleId).split(path.sep).join("/");

      for (const test of module.children.allTests()) {
        collected.push({ file, name: test.fullName, ran: test.result().state !== "skipped" });
      }
    }

    for (const entry of this.#entries) {
      const label = entry.join(" > ");
      const named = collected.filter((one) => entryMatches(entry, one.name));

      if (named.length === 0) {
        problems.push(`"${label}" names no test; was it renamed?`);
        continue;
      }

      for (const one of named) {
        if (one.file in EXCLUDED) {
          problems.push(`"${label}" names a test in ${one.file}, which is excluded from parity`);
        } else if (!one.ran) {
          problems.push(`"${one.name}" is listed and did not run`);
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
