import type { LoadedPolicy } from "@goodbones/core";

import { campaignsOf, readersOf, widenedExtensions } from "../../../load/campaign-policy.js";
import { type BaseSide, baseSideOf } from "../domain/base-side/base-side.value-object.js";
import { evaluateCampaignsOver } from "../domain/services/campaign-evaluation.service.js";

// The exact mode's "before": the campaigns over the tree at `ref`, through the
// policy that tree holds, kept per commit (a `report` is a full tool run). A
// tree with no manifest, for which `load` answers `null`, has no campaigns:
// each is new since it, as one added on the branch is.
export const readBaseSideUseCase = async (
  policy: LoadedPolicy,
  ref: string,
  roots: ReadonlyArray<string>,
  load: (repoRoot: string) => Promise<LoadedPolicy | null>,
): Promise<BaseSide> => {
  const { baseSides, git, workspace } = campaignsOf(policy).clients;
  let sha: string | null = null;

  try {
    sha = git.commitOf(ref);
  } catch {
    sha = null;
  }

  const cached = sha === null ? null : baseSides.read(sha);

  if (cached !== null) return cached;
  const tree = git.materializeTree(ref);

  try {
    const base = await load(tree.root);

    if (base === null) return [];
    const campaigns = campaignsOf(base);
    const files = workspace.sourceFiles(tree.root, roots, base.languages, widenedExtensions(base));

    const side = baseSideOf(
      evaluateCampaignsOver(base, campaigns, files, readersOf(base), {
        projects: () => workspace.projects(base.repoRoot, roots),
        outputOf: campaigns.clients.commands.outputOf,
      }),
    );

    // A side is kept by commit, so not one of a tree that resolves through
    // what the checkout holds: a build since would not be seen (#244).
    if (sha !== null && tree.fromCommit) baseSides.write(sha, side);

    return side;
  } finally {
    tree.dispose();
  }
};
