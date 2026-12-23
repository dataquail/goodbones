# Releasing goodbones

A release is a tag, `v<version>`, on a commit of `main`. The tag starts
[`release.yml`](.github/workflows/release.yml), which builds, tests and publishes `goodbones` and
`goodbones-lsp` as a [GitHub release](https://github.com/dataquail/goodbones/releases). The whole
workspace has one version, `[workspace.package] version` in `Cargo.toml`, always `x.y.z`:
prereleases are not supported.

## Before the first tag

Two settings of the repository, which only a maintainer can change:

- **Immutable releases** (Settings, General, Releases), so that the files of a public release cannot
  be replaced.
- **A ruleset for `v*` tags** (Settings, Rules, Rulesets) that restricts who creates one, and blocks
  updating and deleting them.

They are what holds "a version never changes". The workflow's checks of a tag stop mistakes, and not
somebody who can push: a pushed tag runs the workflow files of its own commit, so a commit that edits
those files also edits the checks. Nor does an install notice: `SHA256SUMS` can be replaced together
with the archive it describes.

## To release

1. In a pull request, set the new version in `Cargo.toml` and run `cargo check --workspace`, so that
   `Cargo.lock` follows. The `Release dry run` workflow builds and tests all that the release would
   hold; its `release` artifact has the files.
2. Merge it, and wait for `main` to be green.
3. Tag the merged commit and push the tag:

   ```sh
   git fetch origin
   git tag v0.2.0 origin/main
   git push origin v0.2.0
   ```

## What the workflow does

1. **Checks the tag** before it builds anything: it must be `v` and the version in `Cargo.toml`, on a
   commit that is on `main`.
2. **Builds** the page once, then both bins for each target, on a machine of its own kind:

   | Target                       | Runner             | C compiler  |
   | ---------------------------- | ------------------ | ----------- |
   | `aarch64-apple-darwin`       | `macos-15`         | Apple clang |
   | `x86_64-apple-darwin`        | `macos-15-intel`   | Apple clang |
   | `aarch64-unknown-linux-musl` | `ubuntu-24.04-arm` | `musl-gcc`  |
   | `x86_64-unknown-linux-musl`  | `ubuntu-24.04`     | `musl-gcc`  |

   The Linux bins are static, so one runs on any distribution.

3. **Tests** `install.sh`, and each archive by installing and running it; on Linux, in `alpine` and
   `debian:stable-slim` with no network.
4. **Attests** where the files came from, and drafts a release with all six: the four archives,
   `install.sh` and `SHA256SUMS`.
5. **Publishes** the draft once every file is in it. Nothing is public before that.

## When a run fails

- **A flaky failure** (a download, or "The job was not acquired by Runner" when GitHub has no macOS
  machine free): _Re-run failed jobs_ on the run. That is safe, because nothing is public before the
  last step. The rerun takes up what the other jobs built, which is kept for 7 days, and replaces the
  draft that a failed run may have left. A draft can also be deleted by hand.
- **A real one,** whether or not anything was published: fix it on `main`, bump to the next patch and
  tag that. The version that failed is skipped.

**Never delete, move or reuse a tag,** and never change the files of a public release. Repositories
pin exact versions, and the workflow refuses a version that is already public. It also refuses one
below the highest released, so an old line gets no patch of its own.

## Installing

A repository that uses goodbones commits a copy of [`install.sh`](install.sh) and runs it from
`prepare`, or from whatever sets a checkout up:

```sh
sh scripts/install-goodbones.sh --version 0.2.0 --to node_modules/.bin
```

It does nothing, with no network, when that version is already there. For a single install:

```sh
curl -fsSL https://github.com/dataquail/goodbones/releases/latest/download/install.sh | sh
```

### What every release keeps to

A committed copy is not updated with each release: the one of 0.2.0 must install 0.3.0. So the names
of the tag, the archives and `SHA256SUMS`, the format of `SHA256SUMS`, the folder inside an archive
and what `--version` prints are a contract. The header of `install.sh` states it. Breaking any of it
breaks every copy already committed.

### Checking who built a file

`SHA256SUMS` comes from the same place as the archives, so it proves that a download is whole, and not
who made it. The attestation proves that this repository's release workflow did, for that tag:

```sh
gh attestation verify goodbones-0.2.0-x86_64-unknown-linux-musl.tar.gz \
  --repo dataquail/goodbones \
  --signer-workflow dataquail/goodbones/.github/workflows/release.yml \
  --source-ref refs/tags/v0.2.0
```
