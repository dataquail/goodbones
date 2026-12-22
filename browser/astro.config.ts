import react from "@astrojs/react";
import { defineConfig } from "astro/config";

// The page: one Astro route with two React islands, built to `build/site`
// as flat files (`index.html`), which the bin embeds and a static host serves
// alike. It names no engine, so `astro build` needs none built.
//
// `astro dev` is for working on the page itself, with hot reload: what it
// fetches comes from a running `browse`, over whichever repository that was
// started in. `GOODBONES_BROWSE` names one that is not at the default port.

const browse = process.env.GOODBONES_BROWSE ?? "http://127.0.0.1:4321";

export default defineConfig({
  srcDir: "./src",
  publicDir: "./src/public",
  outDir: "./build/site",
  output: "static",
  build: { format: "file" },
  integrations: [react()],
  // Beside `browse`, whose default port is Astro's too.
  server: { port: 4322 },
  vite: {
    build: { license: { fileName: "license.md" } },
    server: {
      // `browse` answers only to its own name, so the request says that one.
      proxy: { "/__goodbones": { target: browse, changeOrigin: true } },
    },
  },
});
