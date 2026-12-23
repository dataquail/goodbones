//! The aggregates as files under the ledger directory: JSON with two spaces and a trailing
//! newline. Reads go through the host's `FileSystem` port, as it reads any file; writes go to
//! disk under the repository root.

use std::path::Path;
use std::rc::Rc;

use goodbones_core::kernel::paths::resolve;
use goodbones_core::kernel::value::Value;
use goodbones_core::ports::FileSystem;
use goodbones_core::ports::file_system::ReadError;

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
    /// The file at `at` as JSON; `None` when there is none. Any other failure is a refusal: what
    /// is taken for absent is written anew, over the history it holds.
    fn read(&self, at: &str) -> Result<Option<Value>, StoredUnreadable> {
        let text = match self.file_system.read_text(at) {
            Ok(text) => text,
            Err(ReadError::NotFound) => return Ok(None),
            Err(error) => return Err(refusal(at, Unreadable::Unread(error.to_string()), false)),
        };
        parse(&text)
            .map(Some)
            .map_err(|detail| refusal(at, Unreadable::NotJson(detail), false))
    }

    /// The names in a folder. One that is there and will not be listed is a refusal, where the
    /// port lists nothing; read as a file, a folder says which it is.
    fn list(&self, dir: &str) -> Result<Vec<String>, StoredUnreadable> {
        let names = self.file_system.list(dir);
        if names.is_empty() {
            match self.file_system.read_text(dir) {
                Err(ReadError::NotFound | ReadError::IsADirectory) => {}
                // A file in the folder's place: no records can be kept there, nor were any read.
                Ok(_) => {
                    let detail = "not a directory".to_owned();
                    return Err(refusal(dir, Unreadable::Unread(detail), false));
                }
                Err(error) => {
                    return Err(refusal(dir, Unreadable::Unread(error.to_string()), false));
                }
            }
        }
        Ok(names)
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
        for name in self.0.list(&dir)? {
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

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use goodbones_core::infrastructure::FileSystemLive;

    use super::*;

    const LEDGER: &str = "kept/c/throws.json";
    const RECORDS: &str = "kept/c/sectors";

    /// What each repository answers with one path refused to a reader, and writable.
    fn over(dir: &Path, ask: impl FnOnce(LedgerStore<'_>)) {
        let file_system = FileSystemLive::new(dir);
        ask(LedgerStore {
            file_system: &file_system,
            repo_root: dir.to_string_lossy().into(),
            ledger_dir: "kept".into(),
        });
    }

    fn unread<T: std::fmt::Debug>(found: Result<T, StoredUnreadable>) -> String {
        match found.unwrap_err().reason {
            Unreadable::Unread(detail) => detail,
            other @ (Unreadable::NotJson(_)
            | Unreadable::NotFirstLayout
            | Unreadable::Undecodable(_)
            | Unreadable::Misplaced(_)) => panic!("{other:?}"),
        }
    }

    const ID: LedgerId<'static> = LedgerId {
        campaign: "c",
        objective: Some("throws"),
    };

    #[test]
    fn only_a_file_that_is_not_there_is_none() {
        let dir = tempfile::tempdir().unwrap();
        over(dir.path(), |store| {
            assert_eq!(ObjectiveLedgersLive(store.clone()).find_one(ID), Ok(None));
            assert_eq!(PlansLive(store.clone()).find_one("c"), Ok(None));
            assert_eq!(SectorRecordsLive(store).find_all("c"), Ok(Vec::new()));
        });
        std::fs::create_dir_all(dir.path().join(LEDGER)).unwrap();
        std::fs::create_dir_all(dir.path().join(RECORDS)).unwrap();
        over(dir.path(), |store| {
            let found = ObjectiveLedgersLive(store.clone()).find_one(ID);
            assert_eq!(unread(found), "illegal operation on a directory");
            // A folder of no records is one of none.
            assert_eq!(SectorRecordsLive(store).find_all("c"), Ok(Vec::new()));
        });
    }

    #[test]
    fn a_ledger_that_names_another_objective_is_not_this_ones() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = dir.path().join(LEDGER);
        std::fs::create_dir_all(ledger.parent().unwrap()).unwrap();
        let named = |objective: &str| {
            let text = format!(
                r#"{{"version":2,"campaign":"c","objective":"{objective}","created":"2026-09-01T00:00:00.000Z","sectors":{{}},"concessions":[]}}"#
            );
            std::fs::write(&ledger, text).unwrap();
            let mut found = None;
            over(dir.path(), |store| {
                found = Some(ObjectiveLedgersLive(store).find_one(ID));
            });
            found.unwrap()
        };
        assert!(named("throws").unwrap().is_some());
        let refused = named("other").unwrap_err().reason;
        assert_eq!(refused, Unreadable::Misplaced("c/other".into()));
    }

    #[test]
    fn only_the_json_files_beside_the_records_are_records() {
        let dir = tempfile::tempdir().unwrap();
        let records = dir.path().join(RECORDS);
        std::fs::create_dir_all(&records).unwrap();
        std::fs::write(records.join("notes.txt"), "not a record").unwrap();
        for sector in ["b", "a"] {
            let text = format!(
                r#"{{"version":1,"campaign":"c","sector":"{sector}","reached":null,"since":"2026-09-01T00:00:00.000Z","attested":[],"notes":[]}}"#
            );
            std::fs::write(records.join(format!("{sector}.json")), text).unwrap();
        }
        over(dir.path(), |store| {
            let found = SectorRecordsLive(store).find_all("c").unwrap();
            let sectors: Vec<_> = found.iter().map(|one| one.sector.as_str()).collect();
            assert_eq!(sectors, ["a", "b"]);
        });
    }

    #[test]
    fn a_file_in_the_place_of_the_records_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let records = dir.path().join(RECORDS);
        std::fs::create_dir_all(records.parent().unwrap()).unwrap();
        std::fs::write(&records, "x").unwrap();
        over(dir.path(), |store| {
            let found = SectorRecordsLive(store).find_all("c");
            assert_eq!(unread(found), "not a directory");
        });
    }

    #[test]
    fn a_record_that_may_be_written_and_not_read_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let records = dir.path().join(RECORDS);
        std::fs::create_dir_all(&records).unwrap();
        let set = |at: &Path, mode| {
            std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        for at in [dir.path().join(LEDGER), records.join("scope.json")] {
            std::fs::write(&at, "{}").unwrap();
            set(&at, 0o200);
        }
        // Whoever may read anything is refused nothing, and proves nothing.
        if std::fs::read(dir.path().join(LEDGER)).is_ok() {
            return;
        }
        over(dir.path(), |store| {
            let found = ObjectiveLedgersLive(store.clone()).find_one(ID);
            assert_eq!(unread(found), "permission denied");
            assert_eq!(
                unread(SectorRecordsLive(store).find_all("c")),
                "permission denied"
            );
        });
        set(&records.join("scope.json"), 0o600);
        set(&records, 0o300);
        over(dir.path(), |store| {
            let found = SectorRecordsLive(store).find_all("c");
            set(&records, 0o700);
            assert_eq!(unread(found), "permission denied");
        });
    }
}
