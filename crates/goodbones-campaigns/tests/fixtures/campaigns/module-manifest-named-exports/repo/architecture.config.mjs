export const resolve = { scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }], unresolved: "off" };
export const tree = { "src/": { layout: "open", children: {} } };
export const campaigns = { left: { scope: ["src/**"], objectives: { "port-it": { holdout: "file", match: { path: { file: "\\.js$" } }, probes: { fires: [{ path: "src/a.js" }] } } } } };
