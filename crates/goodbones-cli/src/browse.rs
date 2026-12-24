//! What `browse` shows, from one evaluation of the tree (`collect` in
//! `packages/browser/src/server/collect.ts`): the pass `check` makes, over one cache, then the two
//! models. It writes nothing, so a server can ask again when the tree changes.

use goodbones_browse::kernel::position::WrittenManifest;
use goodbones_browse::modules::atlas::domain::document::ManifestText;
use goodbones_browse::modules::atlas::use_cases::build_atlas::{AtlasInput, build_atlas_use_case};
use goodbones_browse::modules::campaign_view::use_cases::view_campaigns::{
    CampaignViewInput, view_campaigns_use_case,
};
use goodbones_browse::modules::site::use_cases::render_documents::Collected;
use goodbones_campaigns::load::campaign_policy::CampaignPolicy;
use goodbones_campaigns::modules::ledgers::infrastructure::clients::ledgers_at_live::LedgersAtLive;
use goodbones_campaigns::modules::ledgers::use_cases::nudge_changes::{
    NudgeInput, nudge_changes_use_case,
};
use goodbones_campaigns::modules::ledgers::use_cases::nudge_result::Nudge;
use goodbones_campaigns::modules::phases::domain::campaign_state::CampaignEvaluation;
use goodbones_core::kernel::paths;
use goodbones_core::modules::baseline::domain::ports::BaselineRepository;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::load_policy_file::PolicyFile;

use crate::campaigns::read_reports;
use crate::composition::ledgers;
use crate::domain::CliFailure;
use crate::evaluation::{Tree, family_of};
use crate::host::Host;

/// The manifest's files as they are on disk, named from the repository.
fn texts_of(host: &Host<'_>, files: &[String]) -> Result<Vec<ManifestText>, CliFailure> {
    files
        .iter()
        .map(|file| {
            let text = host
                .file_system
                .read_text(file)
                .map_err(|error| CliFailure::new(error.node_message(file)))?;
            Ok(ManifestText {
                path: paths::relative(&host.repo_root, file),
                text,
            })
        })
        .collect()
}

/// What the working tree owes against `HEAD`, or nothing where git does not answer: a repository
/// with no commit, or none at all. A campaign that is held has no verdict, and its card says why.
/// The others are judged without it.
fn nudge_of(
    host: &Host<'_>,
    family: &CampaignPolicy,
    evaluations: &[CampaignEvaluation<'_>],
    now: f64,
) -> Option<Nudge> {
    if family.campaign_rules.is_empty() {
        return None;
    }
    let diff = host.git.diff(None).ok()?;
    let ledgers = ledgers(host, &family.ledger_dir);
    let judged: Vec<CampaignEvaluation<'_>> = evaluations
        .iter()
        .filter(|one| one.unparsed.is_empty())
        .cloned()
        .collect();
    nudge_changes_use_case(NudgeInput {
        family,
        repositories: ledgers.repositories(),
        git: host.git,
        ledgers_at: &LedgersAtLive {
            git: host.git,
            ledger_dir: &family.ledger_dir,
        },
        evaluations: &judged,
        diff: &diff,
        base: None,
        head_tree: None,
        hotfix: None,
        now,
        collation: host.collation,
    })
    .ok()
}

pub(crate) fn collect(
    host: &Host<'_>,
    read: &PolicyFile<'_>,
    baselines: &dyn BaselineRepository,
    roots: &[String],
    with_nudge: bool,
) -> Result<Collected, CliFailure> {
    let policy = &read.policy;
    let failed = |error: &dyn std::fmt::Display| CliFailure::new(error.to_string());
    let Some(family) = family_of(policy) else {
        return Err(CliFailure::new("the policy loaded without the campaigns"));
    };
    read_reports(policy)?;
    let tree = Tree {
        policy,
        file_system: host.file_system,
        workspace: host.workspace,
        cargo: host.cargo,
        collation: host.collation,
        roots,
    };
    let cache = tree.facts();
    let found = tree.findings(&read.config_path, &cache, CollectOptions { graph: true })?;
    let findings = &found.tree.findings;
    let Some(graph) = &findings.graph else {
        return Err(CliFailure::new("the pass over the tree built no graph"));
    };

    let name = paths::basename(&host.repo_root);
    let path = paths::relative(&host.repo_root, &read.config_path);
    let manifest = WrittenManifest {
        path: &path,
        locate: read.read.locate.as_ref(),
    };
    let baseline = policy
        .config
        .baseline
        .as_deref()
        .and_then(|at| baselines.find_one(at).ok())
        .unwrap_or_default();
    let atlas = build_atlas_use_case(AtlasInput {
        policy,
        file_system: host.file_system,
        findings,
        graph,
        facts_of: &|file| cache.facts_of(file),
        baseline: &baseline,
        collation: host.collation,
        name: &name,
        roots,
        manifest,
        texts: texts_of(host, &read.read.files)?,
    })
    .map_err(|error| failed(&error))?;
    // A file the pass above did not need may be one that cannot be read.
    if let Some(failure) = cache.failure() {
        return Err(CliFailure::new(failure));
    }
    let campaigns = view_campaigns_use_case(CampaignViewInput {
        family,
        evaluations: &found.campaigns,
        now: policy.now,
        collation: host.collation,
        name: &name,
        manifest,
        written: &read.read.manifest,
        nudge: with_nudge
            .then(|| nudge_of(host, family, &found.campaigns, policy.now))
            .flatten(),
    });
    Ok(Collected { atlas, campaigns })
}
