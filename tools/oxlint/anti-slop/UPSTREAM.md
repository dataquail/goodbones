# anti-slop provenance

- Source: https://github.com/dmmulroy/anti-slop
- Commit: `13909c9e07590f5a85d93c62712259fe14a883f7` (`skills/install-anti-slop/assets/anti-slop/`, copied as its `install.mjs` lays it out)
- Installed at: `tools/oxlint/anti-slop/` — `index.ts` (generic rules, `anti-slop/*`)
- Loaded by: `.oxlintrc.json` `jsPlugins`; `@oxlint/plugins` is pinned to the same exact version as `oxlint`

## Local deviations

- `rules/require-readable-spacing.ts`: consecutive re-exports (`export … from`, `export * from`, single- or multi-line) may stay grouped, like imports. Without it the rule's fix and `simple-import-sort/exports`' fix undo each other.

- `effect/` (`anti-slop-effect/*`) is not here: nothing in the repository uses Effect.

## Not from the installer

- `LICENSE`: the upstream repository's root licence, copied beside the vendored code so it travels with it.
