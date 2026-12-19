const resolve = {"scopes":[{"files":"","language":"typescript","options":{"tsconfig":"tsconfig.json"}}],"unresolved":"off"};
const probes = { fires: [{ path: "src/probe.ts", source: "x" }] };

export default {
  tree: {},
  resolve,
  defs: { unused: { fn: () => false } },
  campaigns: {
    inline: {
      why: "Functions written where they are used.",
      scope: ["src/**"],
      objectives: {
        one: { holdout: "match", how: "x", match: { fn: ({ file }) => [{ subject: `one ${file}` }] }, probes },
        two: { measure: { fn: ({ text }) => text.length }, direction: "down", how: "x", probes },
      },
    },
  },
};
