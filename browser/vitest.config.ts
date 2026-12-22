import { defineConfig } from "vitest/config";

// The React components are tested under jsdom; each such file says so with a
// `@vitest-environment jsdom` directive.
export default defineConfig({
  oxc: { jsx: { runtime: "automatic" } },
  test: {
    include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
    sequence: { concurrent: true },
  },
});
