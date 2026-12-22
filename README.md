# goodbones

Architecture policy as one manifest of your repository — import boundaries over resolved module
paths, restricted export sites, what a file may export, folder taxonomy with sibling parity,
declared-member allowlists, cycles, orphans and transitive reach over the whole import graph, and
campaigns that track a refactor as objectives with ledgers that only shrink, over sectors the code
births, through phases, with a nudge for whoever touches one — enforced
by one binary, `goodbones`, written in Rust.

📖 **[Documentation](https://dataquail.github.io/goodbones)**

It has no release yet ([#282](https://github.com/dataquail/goodbones/issues/282)); build it from source as below. The npm
packages that came before it stay on the registry at the versions they have, and get no new ones.

## Repository layout

```
crates/         the engine, the `goodbones` bin and the language server
browser/        the page `goodbones browse` serves, embedded in the bin
e2e/            the end-to-end suite, over the bin
schema/         the published JSON Schemas
website/        Astro + Starlight documentation site (GitHub Pages)
scripts/        the local oxlint rules, and the schemas' copy into the docs site
```

## Development

It needs the Rust toolchain `rust-toolchain.toml` pins, a C compiler, cargo-deny 0.22.2, Node and pnpm.

```sh
pnpm install

pnpm lint                 # oxlint over the page and the end-to-end suite, type-aware
pnpm run test             # the page's tests
pnpm run check            # typecheck, and build the page and the docs site
pnpm run check:rust       # fmt, clippy, tests, the crates' own policy, cargo-deny
pnpm run precommit        # all of the above

pnpm run e2e              # generated repositories through the release build
pnpm run browse           # the two browsers over this repository

pnpm run dev:website      # docs site at localhost:4321
pnpm run build:website
```

## The repository checks itself

`architecture.yaml` is a real policy over `crates/` and `browser/`, Rust and TypeScript in one
manifest, run by the bin those crates build: `pnpm run lint:architecture`, which `check:rust` runs.

## Contributing

Commits must follow the [conventional-commit](https://www.conventionalcommits.org) format;
commitlint enforces it on every commit and in CI.

## License

MIT
