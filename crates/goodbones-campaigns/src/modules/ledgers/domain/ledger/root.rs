//! An objective's ledger (`ledger.root.ts`): every place the pattern still occurs, per sector,
//! and the record of every time a count was allowed to go up.
//!
//! The arithmetic is checked, per sector:
//! `holdouts.length === initial + Σ delta − cleared − closed`. A hand-added holdout with no
//! concession fails the build, with no git history in the loop. The counts are numbers rather
//! than integers because the file is: one edited by hand is read as it is written, and refused
//! by its arithmetic.

use goodbones_core::kernel::clock::iso_instant;

use crate::kernel::record::Record;

#[derive(Debug, Clone, PartialEq)]
pub struct SectorLedger {
    /// When the sector entered the objective's window.
    pub entered: String,
    /// The count the day it did.
    pub initial: f64,
    /// Holdouts removed by `clear` since, because they stopped firing.
    pub cleared: f64,
    /// Holdouts still firing when the sector left the window.
    pub closed: f64,
    /// When a holdout last left the ledger — what the stall clock reads.
    pub last_cleared: String,
    /// `file` or `file#subject`, relative to the sector's root; `~` for the sector itself.
    pub holdouts: Vec<String>,
}

impl SectorLedger {
    /// A sector entering with nothing yet recorded.
    pub fn entering(at: &str) -> Self {
        Self {
            entered: at.to_owned(),
            initial: 0.0,
            cleared: 0.0,
            closed: 0.0,
            last_cleared: at.to_owned(),
            holdouts: Vec::new(),
        }
    }
}

/// Growth conceded with a reason, or a re-baseline a phase concession authorized.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Growth { delta: f64, holdouts: Vec<String> },
    Rebaseline { from: f64, to: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Concession {
    pub sector: String,
    pub at: String,
    pub by: String,
    pub reason: String,
    pub change: Change,
}

/// `Ledger`, version 2.
#[derive(Debug, Clone, PartialEq)]
pub struct Ledger {
    pub campaign: String,
    pub objective: String,
    pub created: String,
    pub sectors: Record<SectorLedger>,
    pub concessions: Vec<Concession>,
}

impl Ledger {
    /// `EMPTY_LEDGER`.
    pub fn empty(campaign: &str, objective: &str, now: f64) -> Self {
        Self {
            campaign: campaign.to_owned(),
            objective: objective.to_owned(),
            created: iso_instant(now),
            sectors: Record::new(),
            concessions: Vec::new(),
        }
    }
}
