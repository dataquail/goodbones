//! The base sides kept in memory.

use std::cell::RefCell;

use crate::modules::ledgers::domain::base_side::BaseSide;
use crate::modules::ledgers::domain::ports::clients::{BaseSideKey, BaseSidesClient};

#[derive(Default)]
pub struct BaseSidesFake {
    pub held: RefCell<Vec<(BaseSideKey, BaseSide)>>,
}

impl BaseSidesClient for BaseSidesFake {
    fn read(&self, key: &BaseSideKey) -> Option<BaseSide> {
        let held = self.held.borrow();
        held.iter()
            .find(|(one, _)| one == key)
            .map(|(_, side)| side.clone())
    }

    fn write(&self, key: &BaseSideKey, side: &BaseSide) {
        self.held.borrow_mut().push((key.clone(), side.clone()));
    }
}
