//! The repositories in memory.

use std::cell::RefCell;

use indexmap::IndexMap;

use crate::modules::ledgers::domain::plan::root::PlanRecord;
use crate::modules::ledgers::domain::ports::repositories::{
    LedgerId, ObjectiveLedger, ObjectiveLedgersRepository, PlansRepository,
    SectorRecordsRepository, StoreFailed, StoredUnreadable,
};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;

type Key = (String, Option<String>);

fn key_of(id: LedgerId<'_>) -> Key {
    (id.campaign.to_owned(), id.objective.map(ToOwned::to_owned))
}

#[derive(Default)]
pub struct ObjectiveLedgersFake {
    pub held: RefCell<IndexMap<Key, ObjectiveLedger>>,
}

impl ObjectiveLedgersRepository for ObjectiveLedgersFake {
    fn find_one(&self, id: LedgerId<'_>) -> Result<Option<ObjectiveLedger>, StoredUnreadable> {
        Ok(self.held.borrow().get(&key_of(id)).cloned())
    }

    fn save(&self, ledger: &ObjectiveLedger) -> Result<(), StoreFailed> {
        let (campaign, objective) = ledger.id();
        let key = (campaign.to_owned(), Some(objective.to_owned()));
        self.held.borrow_mut().insert(key, ledger.clone());
        Ok(())
    }

    fn remove(&self, id: LedgerId<'_>) -> Result<(), StoreFailed> {
        self.held.borrow_mut().shift_remove(&key_of(id));
        Ok(())
    }
}

#[derive(Default)]
pub struct SectorRecordsFake {
    pub held: RefCell<Vec<SectorRecord>>,
}

impl SectorRecordsRepository for SectorRecordsFake {
    fn find_one(
        &self,
        campaign: &str,
        sector: &str,
    ) -> Result<Option<SectorRecord>, StoredUnreadable> {
        let held = self.held.borrow();
        Ok(held
            .iter()
            .find(|one| one.campaign == campaign && one.sector == sector)
            .cloned())
    }

    fn find_all(&self, campaign: &str) -> Result<Vec<SectorRecord>, StoredUnreadable> {
        let held = self.held.borrow();
        Ok(held
            .iter()
            .filter(|one| one.campaign == campaign)
            .cloned()
            .collect())
    }

    fn save(&self, record: &SectorRecord) -> Result<(), StoreFailed> {
        let mut held = self.held.borrow_mut();
        held.retain(|one| one.campaign != record.campaign || one.sector != record.sector);
        held.push(record.clone());
        held.sort_by(|left, right| left.sector.cmp(&right.sector));
        Ok(())
    }
}

#[derive(Default)]
pub struct PlansFake {
    pub held: RefCell<IndexMap<String, PlanRecord>>,
}

impl PlansRepository for PlansFake {
    fn find_one(&self, campaign: &str) -> Result<Option<PlanRecord>, StoredUnreadable> {
        Ok(self.held.borrow().get(campaign).cloned())
    }

    fn save(&self, plan: &PlanRecord) -> Result<(), StoreFailed> {
        self.held
            .borrow_mut()
            .insert(plan.campaign.clone(), plan.clone());
        Ok(())
    }
}
