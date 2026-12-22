import { loadPolicyFromFile } from "./config-loader.js";
import { makeExportsRule } from "./exports-rule.js";
import { makeImportsRule } from "./imports-rule.js";
import { makeMembersRule } from "./members-rule.js";
import type { OxlintRule } from "./oxlint-api.js";
import { makeStructureRule } from "./structure-rule.js";
import { makeSurfaceRule } from "./surface-rule.js";

// oxlint imports this module once per lint run and reads `rules` synchronously,
// so the policy is loaded here rather than inside a rule. A load failure throws
// out of the import and fails the run — which is the point: a plugin that came
// up with no policy would report nothing and be indistinguishable from a clean
// codebase.
const policy = await loadPolicyFromFile(
  process.env.ARCHITECTURE_ROOT ?? process.cwd(),
  process.env.ARCHITECTURE_CONFIG,
);

// A manifest written in a shape on its way out still loads; it says so once,
// here, rather than on every file.
for (const notice of policy.notices) {
  process.stderr.write(`[architecture] deprecated: ${notice}\n`);
}

// A baseline taken for empty — there and unreadable, or not a baseline — is
// said on stderr only, since the language server speaks its protocol on
// stdout. It may import the plugin again on every reload, so the warnings are
// said when they differ from those of the last load in this process, not at
// each: a repair and the same break again is said again.
const last = globalThis as { __goodbonesBaselineWarnings?: string };
const warnings = policy.warnings.join("\n");

if (warnings !== (last.__goodbonesBaselineWarnings ?? "")) {
  for (const warning of policy.warnings) {
    process.stderr.write(`[architecture] warning: ${warning}\n`);
  }
}

last.__goodbonesBaselineWarnings = warnings;

export const rules: {
  readonly imports: OxlintRule;
  readonly exports: OxlintRule;
  readonly members: OxlintRule;
  readonly structure: OxlintRule;
  readonly surface: OxlintRule;
  readonly campaigns: OxlintRule;
} = {
  imports: makeImportsRule(policy),
  exports: makeExportsRule(policy),
  members: makeMembersRule(policy),
  structure: makeStructureRule(policy),
  surface: makeSurfaceRule(policy),
  // From the campaigns family the plugin was composed with: the rule over
  // the ledgers when `@goodbones/campaigns` is installed, and one that says
  // to install it when it is not.
  campaigns: policy.campaigns.rule(policy),
};

const plugin: { readonly meta: { readonly name: string }; readonly rules: typeof rules } = {
  meta: { name: "architecture" },
  rules,
};

export default plugin;
