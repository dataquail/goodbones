import * as path from "node:path";
import { fileURLToPath } from "node:url";

import { defineConfig, mergeConfig } from "vitest/config";

import { EXCLUDED, PARITY, parityPattern } from "./src/parity.js";
import { ParityReporter } from "./src/parity-reporter.js";
import base from "./vitest.config.js";

// The parity run (`pnpm run e2e:rust`): the suite against the bin
// `GOODBONES_BIN` names, the Rust engine's release build unless it says
// otherwise, running only what `src/parity.ts` lists. Under
// `GOODBONES_PARITY=all` every test outside its exclusions runs instead.
const here = path.dirname(fileURLToPath(import.meta.url));
const all = process.env.GOODBONES_PARITY === "all";

process.env.GOODBONES_BIN ??= path.resolve(here, "../target/release/architecture");

const pattern = parityPattern(PARITY, all);

// oxlint-disable-next-line local/prefer-named-exports -- vitest reads the default export
export default mergeConfig(
  base,
  defineConfig({
    test: {
      // A listed test in an excluded file is collected, so the reporter can
      // name it; with every test selected, the excluded files are left out.
      ...(all ? { exclude: Object.keys(EXCLUDED).map((file) => `src/${file}`) } : {}),
      ...(pattern === null ? {} : { testNamePattern: pattern }),
      // The list starts empty.
      passWithNoTests: true,
      reporters: ["default", new ParityReporter(all ? [] : PARITY, path.join(here, "src"))],
    },
  }),
);
