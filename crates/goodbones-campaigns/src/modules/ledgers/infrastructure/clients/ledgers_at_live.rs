//! The ledgers at a commit: the live repositories, over the tree git holds there.

use crate::modules::ledgers::domain::ports::clients::{GitClient, LedgersAtClient};
use crate::modules::ledgers::domain::ports::repositories::{
    LedgerId, ObjectiveLedger, ObjectiveLedgersRepository, SectorRecordsRepository,
    StoredUnreadable,
};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::ledgers::infrastructure::repositories::live::{
    LedgerStore, ObjectiveLedgersLive, SectorRecordsLive,
};

pub struct LedgersAtLive<'g> {
    pub git: &'g dyn GitClient,
    /// Repo-relative.
    pub ledger_dir: &'g str,
}

impl LedgersAtLive<'_> {
    fn over<T>(&self, commit: &str, ask: impl FnOnce(LedgerStore<'_>) -> T) -> T {
        ask(LedgerStore {
            file_system: self.git.tree_at(commit).as_ref(),
            // Where a write would go. Nothing here writes.
            repo_root: "".into(),
            ledger_dir: self.ledger_dir.into(),
        })
    }
}

impl LedgersAtClient for LedgersAtLive<'_> {
    fn ledger(
        &self,
        commit: &str,
        id: LedgerId<'_>,
    ) -> Result<Option<ObjectiveLedger>, StoredUnreadable> {
        self.over(commit, |store| ObjectiveLedgersLive(store).find_one(id))
    }

    fn sector_record(
        &self,
        commit: &str,
        campaign: &str,
        sector: &str,
    ) -> Result<Option<SectorRecord>, StoredUnreadable> {
        self.over(commit, |store| {
            SectorRecordsLive(store).find_one(campaign, sector)
        })
    }
}
