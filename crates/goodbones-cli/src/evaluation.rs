//! The pass `check`, `conformance` and `baseline` share (`collectFindings`): the core's families
//! over the walk, the cargo family over the workspace's manifests, and the campaigns over their
//! own walk, wider where a campaign's scope names an extension no pack walks. One cache serves
//! all of it, so each file is read and parsed at most once.

use goodbones_campaigns::load::campaign_policy::{
    CAMPAIGNS_EXTENSION_ID, CampaignPolicy, campaigns_of,
};
use goodbones_campaigns::load::kind_refusals::kind_refusals_over;
use goodbones_campaigns::modules::ledgers::domain::services::campaign_evaluation::{
    Readers, SeenFiles,
};
use goodbones_campaigns::modules::ledgers::use_cases::evaluate_campaigns::evaluate_campaigns_use_case;
use goodbones_campaigns::modules::phases::domain::campaign_state::CampaignEvaluation;
use goodbones_campaigns::modules::sectors::domain::sectors::Project;
use goodbones_cargo::{CargoWorkspaceClient, cargo_of, evaluate_manifests_use_case};
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::walked::Entry;
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_entries::evaluate_entries_use_case;
use goodbones_core::modules::policy::use_cases::evaluate_tree::{
    Evaluated, FactsCache, evaluate_tree_through,
};
use goodbones_core::modules::policy::use_cases::explain_file::Whereabouts;
use goodbones_core::ports::FileSystem;

use crate::domain::CliFailure;
use crate::ports::Workspace;

/// What a verb reads the tree through.
#[derive(Clone, Copy)]
pub(crate) struct Tree<'t, 'h> {
    pub policy: &'t LoadedPolicy<'h>,
    pub file_system: &'t dyn FileSystem,
    pub workspace: &'t dyn Workspace,
    pub cargo: &'t dyn CargoWorkspaceClient,
    /// The order `localeCompare` sorts by in this process's locale.
    pub collation: &'t Collation,
    pub roots: &'t [String],
}

/// The files a pass is over.
pub(crate) struct WalkedFiles {
    /// The source.
    pub source: Vec<String>,
    /// What the strict folders judge, a file of any ending.
    pub entries: Vec<Entry>,
}

pub(crate) struct TreeFindings<'t> {
    pub tree: Evaluated,
    pub campaigns: Vec<CampaignEvaluation<'t>>,
}

fn failed(error: impl std::fmt::Display) -> CliFailure {
    CliFailure::new(error.to_string())
}

/// The campaigns a policy was loaded with.
pub(crate) fn family_of<'t>(policy: &'t LoadedPolicy<'_>) -> Option<&'t CampaignPolicy> {
    policy
        .extensions
        .iter()
        .find(|(id, _)| id == CAMPAIGNS_EXTENSION_ID)
        .and_then(|(_, value)| campaigns_of(value.as_ref()))
}

impl<'t, 'h> Tree<'t, 'h> {
    /// The files of the tree, each read and parsed at most once by all that share it.
    pub(crate) fn facts(&self) -> FactsCache<'t, 'h> {
        FactsCache::new(self.policy, self.file_system)
    }

    /// Every family, and every campaign, over the tree.
    pub(crate) fn findings(
        &self,
        config_path: &str,
        cache: &FactsCache<'_, '_>,
        options: CollectOptions,
    ) -> Result<TreeFindings<'t>, CliFailure> {
        let policy = self.policy;
        let source = self.walked()?;
        let strict = policy.structure.strict_folders();
        let is_refused = |folder: &str| policy.structure.refuses_unentered(folder);
        let entries = self.workspace.entries(self.roots, &strict, &is_refused);
        let entries = entries.map_err(failed)?.found;
        let walked = WalkedFiles { source, entries };
        let mut found = self.findings_over(walked, config_path, cache, options)?;
        let unreached = match policy.walked_for_unread() {
            [] => Vec::new(),
            languages => self
                .workspace
                .unreached_files(languages, self.roots)
                .map_err(failed)?,
        };
        found.tree.findings.unread = policy.unread_among(
            found.tree.files.iter().chain(&unreached),
            &found.tree.findings.unparsed,
        );
        Ok(found)
    }

    /// [`Tree::findings`], over the files a host walked itself, but for what no pack reads: that
    /// takes a walk of its own.
    pub(crate) fn findings_over(
        &self,
        walked: WalkedFiles,
        config_path: &str,
        cache: &FactsCache<'_, '_>,
        options: CollectOptions,
    ) -> Result<TreeFindings<'t>, CliFailure> {
        let policy = self.policy;
        let family = family_of(policy).filter(|one| !one.campaign_rules.is_empty());
        let seen = match family {
            Some(family) => self.files_of(family)?,
            None => Vec::new(),
        };
        let refused = family.map_or_else(Vec::new, |family| {
            kind_refusals_over(&policy.capabilities(), &family.campaign_rules, &seen)
        });
        let mut tree = evaluate_tree_through(
            policy,
            self.file_system,
            cache,
            walked.source,
            config_path,
            refused,
            options,
        )
        .map_err(failed)?;
        let strays = evaluate_entries_use_case(policy, &walked.entries, &tree.files);
        tree.findings.violations.extend(strays);
        if let Some(cargo) = cargo_of(policy) {
            let found =
                evaluate_manifests_use_case(cargo, self.cargo, self.file_system).map_err(failed)?;
            tree.findings.violations.extend(found.violations);
            tree.findings.repeated.extend(found.repeated);
        }
        let files = SeenFiles {
            walked: &tree.files,
            widened: &seen,
        };
        let campaigns = match family {
            Some(family) => self.evaluate(family, files, cache)?,
            None => Vec::new(),
        };
        // Again, now that the campaigns resolved what no rule of the tree asked for.
        tree.findings.unparsed = policy.unparsed_among(&policy.evaluated(&tree.files), |file| {
            cache.is_unparsed(file)
        });
        Ok(TreeFindings { tree, campaigns })
    }

    /// The campaigns alone: what `explain` asks.
    pub(crate) fn campaigns(
        &self,
        family: &'t CampaignPolicy,
    ) -> Result<Vec<CampaignEvaluation<'t>>, CliFailure> {
        let files = SeenFiles {
            walked: &self.walked()?,
            widened: &self.files_of(family)?,
        };
        self.evaluate(family, files, &self.facts())
    }

    /// The files the policy governs.
    /// What a run over `roots` makes of a file.
    pub(crate) fn whereabouts(&self, roots: &[String], file: &str) -> Whereabouts {
        let strict = self.policy.structure.strict_folders();
        let languages = &self.policy.languages;
        Whereabouts {
            standing: self.workspace.standing(roots, &strict, file),
            is_source: self.workspace.walks(languages, roots, file),
        }
    }

    pub(crate) fn walked(&self) -> Result<Vec<String>, CliFailure> {
        self.workspace
            .source_files(&self.policy.languages, self.roots)
            .map_err(failed)
    }

    fn files_of(&self, family: &CampaignPolicy) -> Result<Vec<String>, CliFailure> {
        self.workspace
            .widened_files(
                &self.policy.languages,
                self.roots,
                &family.widened_extensions(),
            )
            .map_err(failed)
    }

    fn evaluate(
        &self,
        family: &'t CampaignPolicy,
        files: SeenFiles<'_>,
        cache: &FactsCache<'_, '_>,
    ) -> Result<Vec<CampaignEvaluation<'t>>, CliFailure> {
        let projects = || {
            let found = self.workspace.projects(self.roots);
            Ok(found
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|one| Project {
                    name: one.name,
                    root: one.root,
                })
                .collect())
        };
        let evaluated = evaluate_campaigns_use_case(
            self.policy,
            family,
            files,
            &Readers {
                text_of: &|file| cache.text_of(file),
                as_is_of: &|file| cache.text_of(file),
                facts_of: &|file| cache.facts_of(file),
                is_unparsed: &|file| cache.is_unparsed(file),
                is_unsure: &|file| cache.is_unsure(file),
                file_system: self.file_system,
                collation: self.collation,
            },
            &projects,
        );
        match cache.failure() {
            Some(failure) => Err(CliFailure::new(failure)),
            None => evaluated.map_err(failed),
        }
    }
}
