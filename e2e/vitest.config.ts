import { defineConfig } from "vitest/config";

// The bin is a subprocess per call and a property runs many, so the budget per
// test is generous; fixtures live in temp directories, so files may run in
// parallel.
export default defineConfig({
  test: {
    include: ["src/**/*.test.ts"],
    testTimeout: 60_000,
    hookTimeout: 120_000,
    passWithNoTests: false,
  },
});
