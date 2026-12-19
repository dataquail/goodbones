//! The ledgers at a commit, out of the repositories in memory: one set, whichever commit is asked.

use crate::modules::ledgers::domain::ports::clients::LedgersAtClient;
use crate::modules::ledgers::domain::ports::repositories::{
    LedgerId, ObjectiveLedger, ObjectiveLedgersRepository, SectorRecordsRepository,
    StoredUnreadable,
};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::ledgers::infrastructure::repositories::fakes::{
    ObjectiveLedgersFake, SectorRecordsFake,
};

#[derive(Default)]
pub struct LedgersAtFake {
    pub ledgers: ObjectiveLedgersFake,
    pub sector_records: SectorRecordsFake,
}

impl LedgersAtClient for LedgersAtFake {
    fn ledger(
        &self,
        _: &str,
        id: LedgerId<'_>,
    ) -> Result<Option<ObjectiveLedger>, StoredUnreadable> {
        self.ledgers.find_one(id)
    }

    fn sector_record(
        &self,
        _: &str,
        campaign: &str,
        sector: &str,
    ) -> Result<Option<SectorRecord>, StoredUnreadable> {
        self.sector_records.find_one(campaign, sector)
    }
}
