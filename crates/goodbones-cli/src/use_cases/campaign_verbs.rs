//! The campaign commands (`packages/cli/src/campaigns/verbs.ts`). `campaigns` alone is the status
//! table, `status --sector` one sector's; `attest` and `note` write a sector's record. The
//! ledgers are written by `objectives clear`, reconciled with the code wherever that is not a
//! regression, and by `objectives concede`, the one way a holdout is added by hand.

use goodbones_campaigns::load::extension::CampaignPolicy;
use goodbones_campaigns::modules::detectors::domain::compile::CompiledCampaign;
use goodbones_campaigns::modules::ledgers::domain::ports::clients::{AuthorClient, author_of};
use goodbones_campaigns::modules::ledgers::domain::ports::repositories::LedgerRepositories;
use goodbones_campaigns::modules::ledgers::domain::services::concession::ConcessionReceipt;
use goodbones_campaigns::modules::ledgers::use_cases::attest_sector::{
    AttestedStep, attest_sector_use_case,
};
use goodbones_campaigns::modules::ledgers::use_cases::clear_objectives::{
    ClearOutcome, clear_objectives_use_case,
};
use goodbones_campaigns::modules::ledgers::use_cases::concede_objective::{
    ConcedeOutcome, Concession, concede_objective_use_case,
};
use goodbones_campaigns::modules::ledgers::use_cases::note_sector::note_sector_use_case;
use goodbones_campaigns::modules::ledgers::use_cases::preview_sector_moves::{
    SectorMove, preview_sector_moves_use_case,
};
use goodbones_campaigns::modules::ledgers::use_cases::snapshot_campaigns::snapshot_campaigns_use_case;
use goodbones_campaigns::modules::ledgers::use_cases::view_sector::{
    SectorView, view_sector_use_case,
};
use goodbones_campaigns::modules::phases::domain::campaign_state::CampaignEvaluation;
use goodbones_core::modules::policy::domain::report::SnapshotCampaign;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;

use crate::domain::CliFailure;
use crate::domain::campaign_args::{
    Argv, CampaignArgs, ObjectiveArgs, Target, campaign_args_of, objective_args_of, retired,
};
use crate::evaluation::{Tree, family_of};

/// What the campaign commands are answered with.
#[derive(Clone, Copy)]
pub struct CampaignVerbs<'v, 'h> {
    /// Over the default roots.
    pub tree: Tree<'v, 'h>,
    pub config_path: &'v str,
    pub repositories: LedgerRepositories<'v>,
    pub author: &'v dyn AuthorClient,
    pub argv: Argv<'v>,
}

/// One campaign's clear.
pub struct Cleared {
    pub outcomes: Vec<ClearOutcome>,
    pub moves: Vec<SectorMove>,
}

/// What a campaign command answers.
pub enum CampaignAnswer {
    /// The policy declares none.
    NoCampaigns,
    Overview {
        roots: Vec<String>,
        campaigns: Vec<SnapshotCampaign>,
    },
    Sector(Vec<SectorView>),
    Attested {
        campaign: String,
        sector: String,
        phase: String,
        by: String,
        saved: String,
    },
    Noted {
        campaign: String,
        sector: String,
        saved: String,
    },
    Cleared(Vec<Cleared>),
    Conceded {
        campaign: String,
        scalar: bool,
        by: String,
        outcome: ConcedeOutcome,
    },
}

fn refused<T>(sentence: impl Into<String>) -> Result<T, CliFailure> {
    Err(CliFailure::new(sentence))
}

fn failed(error: impl std::fmt::Display) -> CliFailure {
    CliFailure::new(error.to_string())
}

/// Verbs this engine has yet to take.
fn not_yet(verb: &str) -> CliFailure {
    CliFailure::new(format!(
        "`campaigns {verb}` is not in this engine yet: it arrives with #174 of epic #162. Until then, run the TypeScript bin (@goodbones/cli) for it."
    ))
}

impl<'v> CampaignVerbs<'v, '_> {
    fn family(&self) -> Option<&'v CampaignPolicy> {
        family_of(self.tree.policy).filter(|one| !one.campaign_rules.is_empty())
    }

    /// The whole-tree pass, every family included, as every other verb makes it: what fails there
    /// fails here, before anything is written.
    fn evaluate<'e>(
        &'e self,
        roots: &'e [String],
    ) -> Result<Vec<CampaignEvaluation<'e>>, CliFailure> {
        let tree = Tree {
            roots: if roots.is_empty() {
                self.tree.roots
            } else {
                roots
            },
            ..self.tree
        };
        Ok(tree
            .findings(self.config_path, CollectOptions::default())?
            .campaigns)
    }

    fn evaluate_one<'e>(
        &'e self,
        roots: &'e [String],
        rule: &CompiledCampaign,
    ) -> Result<CampaignEvaluation<'e>, CliFailure> {
        self.evaluate(roots)?
            .into_iter()
            .find(|one| one.rule.id == rule.id)
            .ok_or_else(|| failed(format!("campaign {} was not evaluated", rule.id)))
    }

    fn author(&self, verb: &str) -> Result<String, CliFailure> {
        author_of(self.argv.flag("--by"), self.author).ok_or_else(|| {
            failed(format!(
                "{verb} needs an author: pass --by <email>, or set git's user.email."
            ))
        })
    }

    /// The campaign `--campaign` names, else the one there is.
    fn campaign_for(&self, family: &'v CampaignPolicy) -> Result<&'v CompiledCampaign, CliFailure> {
        let rules = &family.campaign_rules;
        if let Some(named) = self.argv.flag("--campaign") {
            return rules
                .iter()
                .find(|rule| rule.id == named)
                .ok_or_else(|| failed(format!("no campaign is named \"{named}\"")));
        }
        match rules.as_slice() {
            [only] => Ok(only),
            _ => refused(format!(
                "this policy declares {} campaigns; say which with --campaign <id>.",
                rules.len()
            )),
        }
    }

    /// A positional that is no path is refused, not walked: most often it is a sector's name, and
    /// `--sector` is what asks about one.
    fn refuse_what_is_no_path(&self, roots: &[String]) -> Result<(), CliFailure> {
        for root in roots {
            if self.tree.workspace.exists(root) {
                continue;
            }
            let named = self
                .evaluate(&[])?
                .iter()
                .any(|one| one.sectors.contains_key(root));
            return refused(format!(
                "campaigns: {root} is not a path in the repository, so there is nothing to walk there.{}",
                if named {
                    format!(" It names a sector: `campaigns status --sector {root}`.")
                } else {
                    String::new()
                }
            ));
        }
        Ok(())
    }

    fn sector(
        &self,
        family: &'v CampaignPolicy,
        roots: &[String],
        sector: &str,
    ) -> Result<CampaignAnswer, CliFailure> {
        let only = if self.argv.has("--campaign") {
            Some(self.campaign_for(family)?)
        } else {
            None
        };
        let views: Vec<SectorView> = self
            .evaluate(roots)?
            .iter()
            .filter(|one| only.is_none_or(|rule| rule.id == one.rule.id))
            .filter_map(|one| view_sector_use_case(family, one, sector, self.tree.collation))
            .collect();
        if views.is_empty() {
            return refused(format!(
                "campaigns: no campaign under {} has a sector named {sector}.",
                self.roots_or_default(roots).join(", ")
            ));
        }
        Ok(CampaignAnswer::Sector(views))
    }

    fn roots_or_default<'r>(&'r self, roots: &'r [String]) -> &'r [String] {
        if roots.is_empty() {
            self.tree.roots
        } else {
            roots
        }
    }

    fn attest(
        &self,
        family: &'v CampaignPolicy,
        parsed: &CampaignArgs,
    ) -> Result<CampaignAnswer, CliFailure> {
        let [sector, phase] = parsed.args.as_slice() else {
            return refused(
                "campaigns attest needs a sector and a phase: `campaigns attest <sector> <phase> --reason \"<why>\"`",
            );
        };
        let Some(reason) = self.argv.flag("--reason") else {
            return refused("campaigns attest needs --reason <text>.");
        };
        let by = self.author("campaigns attest")?;
        let rule = self.campaign_for(family)?;
        let evaluation = self.evaluate_one(&parsed.roots, rule)?;
        let step = AttestedStep {
            phase,
            reason,
            evidence: self.argv.flag("--evidence"),
            by: &by,
        };
        let now = self.tree.policy.now;
        let saved =
            attest_sector_use_case(family, self.repositories, now, &evaluation, sector, &step)
                .map_err(failed)?;
        Ok(CampaignAnswer::Attested {
            campaign: rule.id.clone(),
            sector: sector.clone(),
            phase: phase.clone(),
            by,
            saved,
        })
    }

    fn note(
        &self,
        family: &'v CampaignPolicy,
        parsed: &CampaignArgs,
    ) -> Result<CampaignAnswer, CliFailure> {
        let [sector, text] = parsed.args.as_slice() else {
            return refused(
                "campaigns note needs a sector and a text: `campaigns note <sector> \"<text>\"`",
            );
        };
        let by = self.author("campaigns note")?;
        let rule = self.campaign_for(family)?;
        let evaluation = self.evaluate_one(&parsed.roots, rule)?;
        let now = self.tree.policy.now;
        let saved = note_sector_use_case(
            family,
            self.repositories,
            now,
            &evaluation,
            sector,
            text,
            &by,
        )
        .map_err(failed)?;
        Ok(CampaignAnswer::Noted {
            campaign: rule.id.clone(),
            sector: sector.clone(),
            saved,
        })
    }

    pub fn campaigns(&self) -> Result<CampaignAnswer, CliFailure> {
        let Some(family) = self.family() else {
            return Ok(CampaignAnswer::NoCampaigns);
        };
        let parsed = campaign_args_of(self.argv, &ids_of(family));
        let subcommand = parsed.subcommand.as_deref();
        if let Some(sentence) = subcommand.and_then(retired) {
            return refused(sentence);
        }
        self.refuse_what_is_no_path(&parsed.roots)?;

        match subcommand {
            Some("status") if let Some(sector) = self.argv.flag("--sector") => {
                self.sector(family, &parsed.roots, sector)
            }
            Some("status") if self.argv.has("--changed") => Err(not_yet("status --changed")),
            Some("history") => Err(not_yet("history")),
            Some("attest") => self.attest(family, &parsed),
            Some("note") => self.note(family, &parsed),
            // The ledger verbs answer under `objectives`; accepted here too.
            Some("clear" | "concede") => self.objectives(),
            _ => Ok(CampaignAnswer::Overview {
                roots: self.roots_or_default(&parsed.roots).to_vec(),
                campaigns: snapshot_campaigns_use_case(
                    family,
                    self.tree.policy.now,
                    &self.evaluate(&parsed.roots)?,
                ),
            }),
        }
    }

    pub fn objectives(&self) -> Result<CampaignAnswer, CliFailure> {
        let Some(family) = self.family() else {
            return Ok(CampaignAnswer::NoCampaigns);
        };
        let parsed = objective_args_of(self.argv, &ids_of(family));
        match parsed.subcommand.as_deref() {
            Some("clear") => self.clear(family, &parsed),
            Some("concede") => self.concede(family, &parsed),
            other => refused(format!(
                "unknown objectives subcommand \"{}\". Try: objectives clear [<campaign>[/<objective>]] | objectives concede <campaign>[/<objective>] --reason <text> [--by <email>] [--sector <name>] [--holdouts a,b]",
                other.unwrap_or_default()
            )),
        }
    }

    fn clear(
        &self,
        family: &'v CampaignPolicy,
        parsed: &ObjectiveArgs,
    ) -> Result<CampaignAnswer, CliFailure> {
        let target = parsed.target.as_ref();
        let only = target.and_then(|one| one.objective.as_deref());
        let by =
            author_of(self.argv.flag("--by"), self.author).unwrap_or_else(|| "unknown".to_owned());
        let mut cleared = Vec::new();
        for evaluation in self.evaluate(&parsed.roots)? {
            let rule = evaluation.rule;
            if target.is_some_and(|one| one.campaign != rule.id) {
                continue;
            }
            if let Some(only) = only.filter(|only| !has_objective(rule, only)) {
                return refused(format!("no objective of {} is named \"{only}\"", rule.id));
            }
            let now = self.tree.policy.now;
            let outcomes =
                clear_objectives_use_case(family, self.repositories, now, &evaluation, only, &by)
                    .map_err(|error| failed(format!("Error: {error}")))?;
            // Where each sector went, read off the ledgers as they stood: a clear of one
            // objective places no sector, so it says nothing.
            let moves = if only.is_none() {
                preview_sector_moves_use_case(family, &evaluation)
            } else {
                Vec::new()
            };
            cleared.push(Cleared { outcomes, moves });
        }
        Ok(CampaignAnswer::Cleared(cleared))
    }

    fn concede(
        &self,
        family: &'v CampaignPolicy,
        parsed: &ObjectiveArgs,
    ) -> Result<CampaignAnswer, CliFailure> {
        let Some(target) = &parsed.target else {
            return refused(
                "objectives concede needs a campaign: `objectives concede <campaign>[/<objective>] --reason <text>`",
            );
        };
        let rule = family
            .campaign_rules
            .iter()
            .find(|rule| rule.id == target.campaign)
            .ok_or_else(|| failed(format!("no campaign is named \"{}\"", target.campaign)))?;
        let objective = objective_for(rule, target)?;
        let Some(reason) = self.argv.flag("--reason") else {
            return refused(
                "objectives concede needs --reason <text>: growth is recorded with why, or not at all.",
            );
        };
        let by = self.author("objectives concede")?;
        let evaluation = self.evaluate_one(&parsed.roots, rule)?;
        // `--holdouts` concedes a subset and refuses the rest: a pull request that legitimately
        // adds one hit while another is an accident.
        let chosen = self.argv.holdouts();
        let outcome = concede_objective_use_case(
            family,
            self.repositories,
            &evaluation,
            Concession {
                objective,
                chosen: chosen.as_deref(),
                sector: self.argv.flag("--sector"),
            },
            &ConcessionReceipt {
                at: self.tree.policy.now,
                by: &by,
                reason,
            },
        )
        .map_err(failed)?;
        Ok(CampaignAnswer::Conceded {
            campaign: rule.id.clone(),
            scalar: rule
                .objectives
                .iter()
                .any(|one| one.id == objective && one.measure.is_some()),
            by,
            outcome,
        })
    }
}

fn ids_of(family: &CampaignPolicy) -> Vec<&str> {
    let rules = family.campaign_rules.iter();
    rules.map(|rule| rule.id.as_str()).collect()
}

fn has_objective(rule: &CompiledCampaign, id: &str) -> bool {
    rule.objectives.iter().any(|one| one.id == id)
}

/// The objective named, else the campaign's only one.
fn objective_for<'a>(
    rule: &'a CompiledCampaign,
    target: &'a Target,
) -> Result<&'a str, CliFailure> {
    match (&target.objective, rule.objectives.as_slice()) {
        (Some(named), _) if has_objective(rule, named) => Ok(named),
        (Some(named), _) => refused(format!("no objective of {} is named \"{named}\"", rule.id)),
        (None, [only]) => Ok(&only.id),
        (None, all) => refused(format!(
            "campaign {} declares {} objectives; say which as {}/<objective>.",
            rule.id,
            all.len(),
            rule.id
        )),
    }
}
