import type { FileSystem } from "@goodbones/core";

import type { Commit } from "../../git/commit.value-object.js";
import type { Diff } from "../../git/diff.value-object.js";

// What the verbs read from git about the repository a policy was loaded
// from: the working tree's diff, a file or a whole tree as it was at a ref,
// and the commits that touched some paths. Every path, given or answered, is
// relative to the manifest's folder, which may lie below the top of the git
// repository; what changes outside it is not seen. Every member throws where git
// does not answer — no repository, an unknown ref — except `textAt`, for
// which a file absent at the ref, or a ref git does not know, is `null`.
export type GitClient = {
  // The working tree against `base` (or HEAD), untracked files included as
  // added whole.
  readonly diff: (base: string | null) => Diff;
  readonly textAt: (ref: string, file: string) => string | null;
  readonly commitOf: (ref: string) => string;
  // The tree at `ref`, materialized in a temporary directory with each of the
  // checkout's `node_modules` linked beside the folder that has it, a workspace
  // package's link leading into the tree; the caller disposes of it.
  // `root` is the manifest's folder there, and what is above it is there too.
  // `fromCommit` is false where an entry point of a workspace package it leads
  // to is not the commit's, so the tree resolves through what the checkout
  // holds (a build's output), which the commit does not name.
  readonly materializeTree: (ref: string) => {
    readonly root: string;
    readonly fromCommit: boolean;
    readonly dispose: () => void;
  };
  // Oldest first; since `since` when it is given.
  readonly commitsTouching: (
    paths: ReadonlyArray<string>,
    since: string | null,
  ) => ReadonlyArray<Commit>;
  // The tree at `ref`, read as the core reads any file: what the ledgers'
  // repositories are built over to read HEAD's ledgers.
  readonly fileSystemAt: (ref: string) => FileSystem;
};
