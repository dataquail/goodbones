//! `campaigns history` (`replay-history.use-case.ts`): the series replayed from the git history of
//! the ledgers and the manifest — a step per `clear`, `concede`, `attest`, `note` and plan edit.

use serde::Serialize;

use crate::kernel::record::Record;
use crate::modules::detectors::domain::compile::CompiledCampaign;
use crate::modules::ledgers::domain::ports::clients::{GitClient, GitFailed, LedgersAtClient};
use crate::modules::ledgers::domain::ports::repositories::{LedgerId, ObjectiveLedger};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRow {
    pub sha: String,
    pub at: String,
    pub subject: String,
    /// Holdouts per objective, as the ledgers stood after the commit; for a scalar, the value its
    /// open sectors were held to.
    pub counts: Record<f64>,
    pub plan_changed: bool,
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a holdout count read beside a measure's number, as the TypeScript history reads both; far below 2^53"
)]
fn count_of(ledger: &ObjectiveLedger) -> f64 {
    match ledger {
        ObjectiveLedger::Holdouts(one) => one.holdouts() as f64,
        ObjectiveLedger::Measure(one) => one.recorded(),
    }
}

/// `manifests` are repo-relative.
pub fn replay_history_use_case(
    git: &dyn GitClient,
    ledgers: &dyn LedgersAtClient,
    ledger_dir: &str,
    rule: &CompiledCampaign,
    since: Option<&str>,
    manifests: &[String],
) -> Result<Vec<HistoryRow>, GitFailed> {
    let mut paths = vec![
        format!("{ledger_dir}/{}", rule.id),
        format!("{ledger_dir}/{}.json", rule.id),
    ];
    paths.extend(manifests.iter().cloned());
    let commits = git.commits_touching(&paths, since)?;

    let counts_at = |commit: &str| {
        let find = |objective: Option<&str>| {
            let campaign = &rule.id;
            ledgers.ledger(
                commit,
                LedgerId {
                    campaign,
                    objective,
                },
            )
        };
        let mut counts = Record::new();
        for objective in &rule.objectives {
            let found = match find(Some(&objective.id)) {
                // A campaign of one objective may still be in the first layout there.
                Ok(None) if rule.objectives.len() == 1 => find(None),
                own => own,
            };
            // An unreadable ledger at that commit contributes nothing.
            if let Ok(Some(ledger)) = found {
                counts.insert(objective.id.as_str(), count_of(&ledger));
            }
        }
        counts
    };
    Ok(commits
        .into_iter()
        .map(|commit| HistoryRow {
            counts: counts_at(&commit.sha),
            plan_changed: commit.files.iter().any(|file| manifests.contains(file)),
            sha: commit.sha.chars().take(10).collect(),
            at: commit.at,
            subject: commit.subject,
        })
        .collect())
}
