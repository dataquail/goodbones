//! The verbs that write, over the repositories in memory: what is saved, and what is not. What
//! they say and write of whole repositories is the corpus's
//! (`goodbones-cli/tests/campaign_verbs_corpus.rs`).

use std::rc::Rc;

use goodbones_core::infrastructure::FileSystemLive;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::modules::policy::load::PolicyExtension;
use goodbones_core::modules::policy::use_cases::load_policy_file::{
    LoadPolicyFileInput, load_policy_file_use_case,
};
use goodbones_core::ports::{FactExtractor, FileSystem, Language};
use goodbones_typescript::typescript_language;

use super::VerbFailed;
use super::attest_sector::{AttestedStep, attest_sector_use_case};
use super::clear_objectives::clear_objectives_use_case;
use super::concede_objective::{Concession, concede_objective_use_case};
use super::evaluate_campaigns::evaluate_campaigns_use_case;
use super::note_sector::note_sector_use_case;
use super::nudge::{Nudge, Verdict};
use super::nudge_changes::{Hotfix, NudgeInput, nudge_changes_use_case};
use super::preview_sector_moves::preview_sector_moves_use_case;
use super::read_base_side::read_base_side_use_case;
use super::replay_history::replay_history_use_case;
use super::view_sector::view_sector_use_case;
use crate::load::extension::{CampaignPolicy, CampaignsExtension, campaigns_of};
use crate::load::read_ledgers::read_ledgers;
use crate::modules::ledgers::domain::base_side::{BaseSide, EvaluatedBase};
use crate::modules::ledgers::domain::git::{Commit, Diff, Hunk};
use crate::modules::ledgers::domain::ports::clients::{BaseSideKey, GitFailed};
use crate::modules::ledgers::domain::ports::repositories::{
    LedgerId, LedgerRepositories, ObjectiveLedger, ObjectiveLedgersRepository, StoreFailed,
    StoredUnreadable,
};
use crate::modules::ledgers::domain::services::campaign_evaluation::Readers;
use crate::modules::ledgers::domain::services::concession::ConcessionReceipt;
use crate::modules::ledgers::infrastructure::clients::base_sides_fake::BaseSidesFake;
use crate::modules::ledgers::infrastructure::clients::git_fake::GitFake;
use crate::modules::ledgers::infrastructure::clients::ledgers_at_fake::LedgersAtFake;
use crate::modules::ledgers::infrastructure::repositories::fakes::{
    ObjectiveLedgersFake, PlansFake, SectorRecordsFake,
};
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

const NOW: f64 = 1_789_430_400_000.0;

const MANIFEST: &str = r#"
resolve: { scopes: [{ files: "", language: typescript, options: { tsconfig: tsconfig.json } }] }
tree: {}
campaigns:
  move:
    why: w
    how: h
    scope: ["src/**"]
    perimeter: { glob: ["src/*/"] }
    phases:
      - { id: out, objectives: [old] }
      - { id: copied, attested: true }
      - { id: gone, objectives: [odd] }
    objectives:
      old:
        holdout: file
        match: { path: { file: /old/ } }
        probes: { fires: [{ path: src/a/old/x.ts }], ignores: [{ path: src/a/x.ts }] }
      odd:
        holdout: file
        match: { path: { file: /odd/ } }
        probes: { fires: [{ path: src/a/odd/x.ts }], ignores: [{ path: src/a/x.ts }] }
"#;

#[derive(Default)]
struct Kept {
    ledgers: ObjectiveLedgersFake,
    sector_records: SectorRecordsFake,
    plans: PlansFake,
}

impl Kept {
    fn repositories(&self) -> LedgerRepositories<'_> {
        LedgerRepositories {
            ledgers: &self.ledgers,
            sector_records: &self.sector_records,
            plans: &self.plans,
        }
    }
}

/// The campaign over `files`, its ledgers read off `kept`.
fn over<T>(
    kept: &Kept,
    files: &[&str],
    ask: impl FnOnce(&CampaignPolicy, &CampaignEvaluation<'_>) -> T,
) -> T {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    std::fs::write(dir.path().join("architecture.yaml"), MANIFEST).unwrap();
    std::fs::write(dir.path().join("tsconfig.json"), "{}").unwrap();
    let file_system = FileSystemLive::new(&root);
    let typescript = typescript_language();
    let languages: [&dyn Language; 1] = [&typescript];
    let extension = CampaignsExtension::new();
    let extensions: [&dyn PolicyExtension; 1] = [&extension];
    let (mut policy, _) = load_policy_file_use_case(&LoadPolicyFileInput {
        repo_root: &root,
        config: None,
        languages: &languages,
        file_system: &file_system,
        modules: None,
        extensions: &extensions,
        uninstalled: &[],
        screen: None,
        pinned_now: None,
        clock: NOW,
    })
    .unwrap();
    let (_, state) = policy.extensions.remove(0);
    let loaded = campaigns_of(state.as_ref()).unwrap();
    let family = CampaignPolicy {
        lowered: loaded.lowered.clone(),
        campaign_rules: loaded.campaign_rules.clone(),
        ledger_dir: loaded.ledger_dir.clone(),
        ledgers: read_ledgers(
            kept.repositories(),
            &loaded.ledger_dir,
            &loaded.campaign_rules,
        )
        .unwrap(),
        reports: None,
        commands: None,
        functions: Rc::clone(&loaded.functions),
        matchers: Vec::new(),
    };
    let files: Vec<String> = files.iter().map(|one| (*one).to_owned()).collect();
    let evaluations = evaluate_campaigns_use_case(
        &policy,
        &family,
        &files,
        &Readers {
            text_of: &|_| Rc::from(""),
            facts_of: &|file| Rc::new(policy.extractor().facts_of(file, "")),
            file_system: &file_system as &dyn FileSystem,
            collation: &Collation::root(),
        },
        &|| Ok(Vec::new()),
    )
    .unwrap();
    ask(&family, &evaluations[0])
}

fn clear(kept: &Kept, files: &[&str]) {
    over(kept, files, |family, evaluation| {
        clear_objectives_use_case(family, kept.repositories(), NOW, evaluation, None, "me").unwrap()
    });
}

fn attest(kept: &Kept, files: &[&str], sector: &str, phase: &str) -> Result<String, VerbFailed> {
    let step = AttestedStep {
        phase,
        reason: "ran",
        evidence: None,
        by: "me",
    };
    over(kept, files, |family, evaluation| {
        attest_sector_use_case(family, kept.repositories(), NOW, evaluation, sector, &step)
    })
}

fn concede(kept: &Kept, files: &[&str], objective: &str, chosen: Option<&[String]>) -> Vec<String> {
    let receipt = ConcessionReceipt {
        at: NOW,
        by: "me",
        reason: "why",
    };
    let concession = Concession {
        objective,
        chosen,
        sector: None,
    };
    over(
        kept,
        files,
        |family, evaluation| match concede_objective_use_case(
            family,
            kept.repositories(),
            evaluation,
            concession,
            &receipt,
        ) {
            Ok(done) => done
                .sent_back
                .into_iter()
                .flat_map(|one| one.revoked)
                .collect(),
            Err(refused) => vec![refused.to_string()],
        },
    )
}

const CLEAN: [&str; 1] = ["src/a/x.ts"];
const OLD: [&str; 2] = ["src/a/old/x.ts", "src/a/x.ts"];

#[test]
fn a_clear_places_each_sector_and_records_the_plan() {
    let kept = Kept::default();
    clear(&kept, &OLD);
    assert_eq!(kept.ledgers.held.borrow().len(), 2);
    assert_eq!(kept.plans.held.borrow()["move"].phases.len(), 3);
    let reached = |kept: &Kept| kept.sector_records.held.borrow()[0].reached.clone();
    assert_eq!(reached(&kept).as_deref(), Some("out"));

    // The move is read off the ledgers as they were loaded.
    let moves = over(&kept, &CLEAN, preview_sector_moves_use_case);
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0].to.as_deref(), Some("copied"));
    assert!(!moves[0].back && moves[0].passed.is_empty());
    clear(&kept, &CLEAN);
    assert_eq!(reached(&kept).as_deref(), Some("copied"));
    assert!(over(&kept, &CLEAN, preview_sector_moves_use_case).is_empty());
}

#[test]
fn an_attestation_is_taken_at_its_phase_and_revoked_by_a_concession_across_it() {
    let kept = Kept::default();
    clear(&kept, &OLD);
    let refused = attest(&kept, &OLD, "src/a", "copied").unwrap_err();
    assert!(
        refused.to_string().contains("stands at out, not copied"),
        "{refused}"
    );
    assert!(kept.sector_records.held.borrow()[0].attested.is_empty());

    clear(&kept, &CLEAN);
    let odd = ["src/a/odd/x.ts"];
    assert_eq!(
        attest(&kept, &odd, "src/a", "copied").unwrap(),
        ".architecture-campaigns/move/sectors/src%2Fa.json"
    );
    clear(&kept, &odd);
    let both = ["src/a/odd/x.ts", "src/a/old/x.ts"];
    assert_eq!(concede(&kept, &both, "old", None), ["copied"]);
    let records = kept.sector_records.held.borrow();
    let revoked = records[0].attested[0].revoked.as_ref().unwrap();
    assert_eq!(revoked.reason, "conceded old: why");
}

#[test]
fn a_concession_refused_saves_nothing() {
    let kept = Kept::default();
    clear(&kept, &CLEAN);
    let before = kept.ledgers.held.borrow().clone();
    let chosen = ["old/x.ts".to_owned(), "old/y.ts".to_owned()];
    assert_eq!(
        concede(&kept, &OLD, "old", Some(&chosen)),
        ["these are not unrecorded hits of move/old: old/y.ts"]
    );
    assert_eq!(*kept.ledgers.held.borrow(), before);
}

#[test]
fn a_note_is_kept_under_the_phase_and_shown_with_the_sector() {
    let kept = Kept::default();
    over(&kept, &OLD, |family, evaluation| {
        let repositories = kept.repositories();
        note_sector_use_case(family, repositories, NOW, evaluation, "src/a", "mind", "me").unwrap();
    });
    let view = over(&kept, &OLD, |family, evaluation| {
        let root = Collation::root();
        assert_eq!(view_sector_use_case(family, evaluation, "b", &root), None);
        view_sector_use_case(family, evaluation, "src/a", &root).unwrap()
    });
    assert_eq!(view.notes[0].phase.as_deref(), Some("out"));
    assert_eq!(view.reached, None);
    assert_eq!(view.objectives[0].count, 1);
}

/// A store nothing can be written to.
struct Full;

impl ObjectiveLedgersRepository for Full {
    fn find_one(&self, _: LedgerId<'_>) -> Result<Option<ObjectiveLedger>, StoredUnreadable> {
        Ok(None)
    }

    fn save(&self, ledger: &ObjectiveLedger) -> Result<(), StoreFailed> {
        Err(StoreFailed {
            at: ledger.id().1.to_owned(),
            detail: "no space".to_owned(),
        })
    }

    fn remove(&self, _: LedgerId<'_>) -> Result<(), StoreFailed> {
        Ok(())
    }
}

#[test]
fn a_ledger_that_cannot_be_saved_fails_the_clear() {
    let kept = Kept::default();
    let failed = over(&kept, &OLD, |family, evaluation| {
        let repositories = LedgerRepositories {
            ledgers: &Full,
            ..kept.repositories()
        };
        clear_objectives_use_case(family, repositories, NOW, evaluation, None, "me").unwrap_err()
    });
    assert_eq!(failed.to_string(), "old cannot be written: no space");
    // The plan is recorded last, so it does not say a clear happened.
    assert!(kept.plans.held.borrow().is_empty());
}

/// The nudge for a diff that touched `files`, judged against `base` or else the ledgers.
fn nudge(kept: &Kept, files: &[&str], base: Option<&BaseSide>, hotfix: Option<&str>) -> Nudge {
    let diff = Diff {
        against: "head".to_owned(),
        touched: files
            .iter()
            .map(|file| ((*file).to_owned(), vec![Hunk::WHOLE]))
            .collect(),
        ..Diff::default()
    };
    over(kept, files, |family, evaluation| {
        nudge_changes_use_case(NudgeInput {
            family,
            repositories: kept.repositories(),
            git: &GitFake::default(),
            ledgers_at: &LedgersAtFake::default(),
            evaluations: std::slice::from_ref(evaluation),
            diff: &diff,
            base,
            head_tree: None,
            hotfix: hotfix.map(|reason| Hotfix { reason, by: "me" }),
            now: NOW,
            collation: &Collation::root(),
        })
        .unwrap()
    })
}

fn side(kept: &Kept, files: &[&str]) -> BaseSide {
    over(kept, files, |_, evaluation| {
        BaseSide::of(std::slice::from_ref(evaluation))
    })
}

#[test]
fn growth_is_held_against_the_phase_the_sector_was_found_at_until_a_hotfix_concedes_it() {
    let kept = Kept::default();
    clear(&kept, &CLEAN);
    let found = nudge(&kept, &OLD, Some(&side(&kept, &CLEAN)), None);
    let sector = &found.sectors[0];
    assert_eq!(
        (sector.judged.index, sector.phase.index, sector.verdict),
        (1, 0, Verdict::Back)
    );
    assert!(!found.ok);

    let before = kept.ledgers.held.borrow().clone();
    let mended = nudge(&kept, &OLD, None, Some("a fire"));
    assert!(mended.ok);
    assert_eq!(mended.sectors[0].verdict, Verdict::Hotfix);
    assert_ne!(*kept.ledgers.held.borrow(), before);
    // The ledger carries it now, so the next nudge has nothing to say against it.
    assert!(nudge(&kept, &OLD, None, None).ok);
}

#[test]
fn a_nudge_without_a_hotfix_writes_nothing() {
    let kept = Kept::default();
    clear(&kept, &CLEAN);
    let before = kept.ledgers.held.borrow().clone();
    nudge(&kept, &OLD, None, None);
    assert_eq!(*kept.ledgers.held.borrow(), before);
}

#[test]
fn a_base_tree_is_evaluated_once_and_only_a_settled_answer_is_kept() {
    let (git, sides) = (GitFake::default(), BaseSidesFake::default());
    let key = BaseSideKey {
        commit: "head".to_owned(),
        roots: vec!["src".to_owned()],
        manifest: None,
        locale: None,
    };
    let answer = side(&Kept::default(), &OLD);
    let ask = |evaluate: &dyn Fn() -> Result<EvaluatedBase, GitFailed>| {
        read_base_side_use_case(&git, &sides, &key, |_| evaluate())
    };
    assert!(ask(&|| Err(GitFailed::NoCommit("x".to_owned()))).is_err());
    assert!(sides.held.borrow().is_empty());
    let found = |side: &BaseSide, settled| EvaluatedBase {
        side: side.clone(),
        settled,
    };
    assert_eq!(ask(&|| Ok(found(&answer, false))).unwrap(), answer);
    let mut numberless = answer.clone();
    let sector = numberless.0[0].sectors.get_mut("src/a").unwrap();
    sector.values.insert("size".to_owned(), None);
    assert_eq!(ask(&|| Ok(found(&numberless, true))).unwrap(), numberless);
    assert!(sides.held.borrow().is_empty());
    assert_eq!(ask(&|| Ok(found(&answer, true))).unwrap(), answer);
    let again = ask(&|| panic!("the tree was evaluated again"));
    assert_eq!(again.unwrap(), answer);
}

#[test]
fn a_history_row_is_a_commit_with_the_counts_it_left() {
    let kept = Kept::default();
    clear(&kept, &OLD);
    let at = LedgersAtFake {
        ledgers: kept.ledgers,
        ..LedgersAtFake::default()
    };
    let git = GitFake {
        commits: vec![Commit {
            sha: "0123456789abcdef".to_owned(),
            at: "2026-09-01T00:00:00Z".to_owned(),
            subject: "feat: start".to_owned(),
            files: vec!["architecture.yaml".to_owned()],
        }],
        ..GitFake::default()
    };
    let manifests = ["architecture.yaml".to_owned()];
    let rows = over(&Kept::default(), &OLD, |family, evaluation| {
        let dir = &family.ledger_dir;
        replay_history_use_case(&git, &at, dir, evaluation.rule, None, &manifests).unwrap()
    });
    assert_eq!(rows[0].sha, "0123456789");
    assert_eq!(rows[0].counts.get("old"), Some(&1.0));
    assert!(rows[0].plan_changed);
}
