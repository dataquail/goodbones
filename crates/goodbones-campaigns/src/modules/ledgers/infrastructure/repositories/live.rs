//! The aggregates as files under the ledger directory: JSON with two spaces and a trailing
//! newline. Reads go through the host's `FileSystem` port, as it reads any file; writes go to
//! disk under the repository root.

use std::path::Path;
use std::rc::Rc;

use goodbones_core::kernel::paths::resolve;
use goodbones_core::kernel::value::Value;
use goodbones_core::ports::FileSystem;

use super::mapper::{
    decode_ledger, decode_measure_ledger, decode_plan_record, decode_sector_record,
    is_first_layout, is_measure_ledger, objective_ledger_value, plan_record_value,
    sector_record_value,
};
use super::paths::{ledger_path_of, plan_path_of, sector_record_path_of, sector_records_dir_of};
use crate::kernel::json::{parse, stored};
use crate::modules::ledgers::domain::plan::root::PlanRecord;
use crate::modules::ledgers::domain::ports::repositories::{
    LedgerId, ObjectiveLedger, ObjectiveLedgersRepository, PlansRepository,
    SectorRecordsRepository, StoreFailed, StoredUnreadable, Unreadable,
};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;

/// Where the ledger directory is, and how it is read.
#[derive(Clone)]
pub struct LedgerStore<'s> {
    pub file_system: &'s dyn FileSystem,
    pub repo_root: Rc<str>,
    /// Repo-relative.
    pub ledger_dir: Rc<str>,
}

impl LedgerStore<'_> {
    /// The file at `at` as JSON; `None` when there is none to read.
    fn read(&self, at: &str) -> Result<Option<Value>, StoredUnreadable> {
        let Ok(text) = self.file_system.read_text(at) else {
            return Ok(None);
        };
        parse(&text)
            .map(Some)
            .map_err(|detail| refusal(at, Unreadable::NotJson(detail), false))
    }

    fn write(&self, at: &str, value: &Value) -> Result<(), StoreFailed> {
        let absolute = resolve(&self.repo_root, at);
        let failed = |error: std::io::Error| StoreFailed {
            at: at.to_owned(),
            detail: error.to_string(),
        };
        if let Some(folder) = Path::new(&absolute).parent() {
            std::fs::create_dir_all(folder).map_err(failed)?;
        }
        std::fs::write(&absolute, stored(value)).map_err(failed)
    }
}

fn refusal(at: &str, reason: Unreadable, measure: bool) -> StoredUnreadable {
    StoredUnreadable {
        at: at.to_owned(),
        reason,
        measure,
    }
}

pub struct ObjectiveLedgersLive<'s>(pub LedgerStore<'s>);

impl ObjectiveLedgersRepository for ObjectiveLedgersLive<'_> {
    fn find_one(&self, id: LedgerId<'_>) -> Result<Option<ObjectiveLedger>, StoredUnreadable> {
        let at = ledger_path_of(&self.0.ledger_dir, id);
        let Some(raw) = self.0.read(&at)? else {
            return Ok(None);
        };
        let measure = is_measure_ledger(&raw);
        if id.objective.is_none() && !is_first_layout(&raw) {
            return Err(refusal(&at, Unreadable::NotFirstLayout, measure));
        }
        let ledger = if measure {
            decode_measure_ledger(&raw).map(ObjectiveLedger::Measure)
        } else {
            decode_ledger(&raw).map(ObjectiveLedger::Holdouts)
        }
        .map_err(|detail| refusal(&at, Unreadable::Undecodable(detail), measure))?;

        // A first-layout ledger is its campaign's, and names the campaign as its objective.
        let (campaign, objective) = ledger.id();
        if campaign != id.campaign || objective != id.objective.unwrap_or(id.campaign) {
            let named = format!("{campaign}/{objective}");
            return Err(refusal(&at, Unreadable::Misplaced(named), measure));
        }
        Ok(Some(ledger))
    }

    fn save(&self, ledger: &ObjectiveLedger) -> Result<(), StoreFailed> {
        let (campaign, objective) = ledger.id();
        let id = LedgerId {
            campaign,
            objective: Some(objective),
        };
        self.0.write(
            &ledger_path_of(&self.0.ledger_dir, id),
            &objective_ledger_value(ledger),
        )
    }

    fn remove(&self, id: LedgerId<'_>) -> Result<(), StoreFailed> {
        let at = ledger_path_of(&self.0.ledger_dir, id);
        match std::fs::remove_file(resolve(&self.0.repo_root, &at)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(StoreFailed {
                at,
                detail: error.to_string(),
            }),
            _ => Ok(()),
        }
    }
}

pub struct SectorRecordsLive<'s>(pub LedgerStore<'s>);

impl SectorRecordsLive<'_> {
    fn read_at(&self, at: &str, campaign: &str) -> Result<Option<SectorRecord>, StoredUnreadable> {
        let Some(raw) = self.0.read(at)? else {
            return Ok(None);
        };
        let record = decode_sector_record(&raw)
            .map_err(|detail| refusal(at, Unreadable::Undecodable(detail), false))?;
        if record.campaign != campaign {
            return Err(refusal(at, Unreadable::Misplaced(record.campaign), false));
        }
        Ok(Some(record))
    }
}

impl SectorRecordsRepository for SectorRecordsLive<'_> {
    fn find_one(
        &self,
        campaign: &str,
        sector: &str,
    ) -> Result<Option<SectorRecord>, StoredUnreadable> {
        let at = sector_record_path_of(&self.0.ledger_dir, campaign, sector);
        self.read_at(&at, campaign)
    }

    fn find_all(&self, campaign: &str) -> Result<Vec<SectorRecord>, StoredUnreadable> {
        let dir = sector_records_dir_of(&self.0.ledger_dir, campaign);
        let mut records = Vec::new();
        for name in self.0.file_system.list(&dir) {
            if name.strip_suffix(".json").is_some() {
                records.extend(self.read_at(&format!("{dir}/{name}"), campaign)?);
            }
        }
        Ok(records)
    }

    fn save(&self, record: &SectorRecord) -> Result<(), StoreFailed> {
        self.0.write(
            &sector_record_path_of(&self.0.ledger_dir, &record.campaign, &record.sector),
            &sector_record_value(record),
        )
    }
}

pub struct PlansLive<'s>(pub LedgerStore<'s>);

impl PlansRepository for PlansLive<'_> {
    fn find_one(&self, campaign: &str) -> Result<Option<PlanRecord>, StoredUnreadable> {
        let at = plan_path_of(&self.0.ledger_dir, campaign);
        self.0
            .read(&at)?
            .map(|raw| decode_plan_record(&raw))
            .transpose()
            .map_err(|detail| refusal(&at, Unreadable::Undecodable(detail), false))
    }

    fn save(&self, plan: &PlanRecord) -> Result<(), StoreFailed> {
        self.0.write(
            &plan_path_of(&self.0.ledger_dir, &plan.campaign),
            &plan_record_value(plan),
        )
    }
}
