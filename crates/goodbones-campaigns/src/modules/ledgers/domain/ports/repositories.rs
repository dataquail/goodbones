//! The aggregates' repositories: `find_one`, `find_all`, `save` and `remove`, nothing else. What
//! is absent is `None` — an objective `clear` has not been run for — and what is there and cannot
//! be read is refused, never read as empty: an empty ledger would report every hit as unrecorded
//! growth and demand a concession for debt that was already counted.

use thiserror::Error;

use crate::modules::ledgers::domain::ledger::root::Ledger;
use crate::modules::ledgers::domain::measure_ledger::root::MeasureLedger;
use crate::modules::ledgers::domain::plan::root::PlanRecord;
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;

/// Which ledger: an objective's, or — `objective: None` — a campaign's in the family's first
/// layout, one file per campaign, which `clear` rewrites where it now belongs and removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerId<'i> {
    pub campaign: &'i str,
    pub objective: Option<&'i str>,
}

/// An objective's ledger, of either kind: they share a path and are told apart by what the file
/// says.
#[derive(Debug, Clone, PartialEq)]
pub enum ObjectiveLedger {
    Holdouts(Ledger),
    Measure(MeasureLedger),
}

impl ObjectiveLedger {
    pub fn is_measure(&self) -> bool {
        matches!(self, ObjectiveLedger::Measure(_))
    }

    /// The `<campaign>` and `<objective>` it says it belongs to.
    pub fn id(&self) -> (&str, &str) {
        match self {
            ObjectiveLedger::Holdouts(one) => (&one.campaign, &one.objective),
            ObjectiveLedger::Measure(one) => (&one.campaign, &one.objective),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
    /// It is there, or may be, and the system would not hand it over, in these words.
    Unread(String),
    /// The text does not parse.
    NotJson(String),
    /// The file at a campaign's first-layout path is in another layout.
    NotFirstLayout,
    /// It parses and is not what is kept there.
    Undecodable(String),
    /// It is one, of another owner, which this names.
    Misplaced(String),
}

/// A stored file that is there and cannot be read as what it should hold.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{at} cannot be read")]
pub struct StoredUnreadable {
    pub at: String,
    pub reason: Unreadable,
    /// Whether the file says it is a scalar objective's ledger: one of the wrong kind is refused
    /// as that, before anything else it gets wrong.
    pub measure: bool,
}

/// A file that could not be written or removed, in the system's words.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{at} cannot be written: {detail}")]
pub struct StoreFailed {
    pub at: String,
    pub detail: String,
}

/// Every objective's ledger. One is saved where its campaign and objective say it lives.
pub trait ObjectiveLedgersRepository {
    fn find_one(&self, id: LedgerId<'_>) -> Result<Option<ObjectiveLedger>, StoredUnreadable>;
    fn save(&self, ledger: &ObjectiveLedger) -> Result<(), StoreFailed>;
    fn remove(&self, id: LedgerId<'_>) -> Result<(), StoreFailed>;
}

/// A campaign's per-sector records: every one there is, in the order their files sort, or one
/// sector's.
pub trait SectorRecordsRepository {
    fn find_one(
        &self,
        campaign: &str,
        sector: &str,
    ) -> Result<Option<SectorRecord>, StoredUnreadable>;
    fn find_all(&self, campaign: &str) -> Result<Vec<SectorRecord>, StoredUnreadable>;
    fn save(&self, record: &SectorRecord) -> Result<(), StoreFailed>;
}

/// What `clear` last saw of each campaign's phases, by campaign.
pub trait PlansRepository {
    fn find_one(&self, campaign: &str) -> Result<Option<PlanRecord>, StoredUnreadable>;
    fn save(&self, plan: &PlanRecord) -> Result<(), StoreFailed>;
}

/// Where the family's state is kept: what a load reads, and what every verb saves through.
#[derive(Clone, Copy)]
pub struct LedgerRepositories<'r> {
    pub ledgers: &'r dyn ObjectiveLedgersRepository,
    pub sector_records: &'r dyn SectorRecordsRepository,
    pub plans: &'r dyn PlansRepository,
}
