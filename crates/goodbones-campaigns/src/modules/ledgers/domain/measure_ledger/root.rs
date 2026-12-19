//! A scalar objective's ledger (`measure-ledger.root.ts`): a number per sector, the best value
//! `clear` has recorded for it, and every rise conceded. The same file as a holdout ledger's, a
//! second schema, told apart by `kind`. The arithmetic, per sector, in the direction that is
//! worse: `recorded = initial + Σ rise − improved`.

use goodbones_core::kernel::clock::iso_instant;

use crate::kernel::record::Record;

#[derive(Debug, Clone, PartialEq)]
pub struct MeasureSectorLedger {
    pub entered: String,
    /// The value the day the sector entered the window.
    pub initial: f64,
    /// The value the sector is held to.
    pub recorded: f64,
    /// Every improvement `clear` recorded, summed, as a magnitude.
    pub improved: f64,
    /// The value the sector left the window with, or `None` while inside it.
    pub closed: Option<f64>,
    /// When `recorded` last improved — what the stall clock reads.
    pub last_improved: String,
}

/// A rise conceded with a reason, or a re-baseline a phase concession authorized.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasureConcession {
    pub sector: String,
    pub at: String,
    pub by: String,
    pub from: f64,
    pub to: f64,
    pub reason: String,
}

/// `MeasureLedger`, version 2, `kind: "measure"`.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasureLedger {
    pub campaign: String,
    pub objective: String,
    pub created: String,
    /// `down` or `up`: the way that is better.
    pub direction: String,
    pub sectors: Record<MeasureSectorLedger>,
    pub concessions: Vec<MeasureConcession>,
}

impl MeasureLedger {
    /// `EMPTY_MEASURE_LEDGER`.
    pub fn empty(campaign: &str, objective: &str, direction: &str, now: f64) -> Self {
        Self {
            campaign: campaign.to_owned(),
            objective: objective.to_owned(),
            created: iso_instant(now),
            direction: direction.to_owned(),
            sectors: Record::new(),
            concessions: Vec::new(),
        }
    }
}
