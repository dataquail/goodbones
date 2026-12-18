// Wraps the e2e harness's `createRepo` so each `writeManifest` is also recorded, with the test
// that wrote it. See capture-e2e.config.mjs.
import { appendFileSync } from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { expect, vi } from "vitest";

const out = process.env.GOODBONES_CAPTURE ?? path.join(tmpdir(), "e2e-manifests.jsonl");

vi.mock("../../e2e/src/repo.ts", async (importOriginal) => {
  const original = await importOriginal();

  return {
    ...original,
    createRepo: (options = {}) => {
      const record = (content, format = "yaml") => {
        const state = expect.getState();
        appendFileSync(
          out,
          `${JSON.stringify({
            test: state.currentTestName ?? path.basename(state.testPath ?? "setup"),
            file: path.basename(state.testPath ?? ""),
            format,
            content,
          })}\n`,
        );
      };

      if (options.manifest !== undefined) record(options.manifest, options.manifestFormat);
      const repo = original.createRepo(options);

      return {
        ...repo,
        writeManifest: (content, format) => {
          record(content, format);

          return repo.writeManifest(content, format);
        },
      };
    },
  };
});
