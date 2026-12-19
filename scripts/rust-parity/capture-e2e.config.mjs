// Dev-only (epic #162): runs the e2e suite once with every manifest it writes recorded, so the
// Rust core's corpus holds exactly what the scenarios load. Nothing under e2e/ changes.
//
//   pnpm run build:packages
//   cd e2e && pnpm exec vitest run --config ../scripts/rust-parity/capture-e2e.config.mjs
//   node ../scripts/rust-parity/import-e2e-manifests.mjs   # turns the records into corpus cases
//
// The records go to `$GOODBONES_CAPTURE` (default: e2e-manifests.jsonl in the OS temp folder).
import * as path from "node:path";
import { fileURLToPath } from "node:url";

import { defineConfig } from "vitest/config";

const here = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  test: {
    root: path.resolve(here, "../../e2e"),
    include: ["src/**/*.test.ts"],
    testTimeout: 60_000,
    hookTimeout: 120_000,
    setupFiles: [path.join(here, "capture-e2e.setup.mjs")],
  },
});
