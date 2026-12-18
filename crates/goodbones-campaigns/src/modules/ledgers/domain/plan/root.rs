//! The plan record (`plan.root.ts`): what `clear` last saw of the campaign's phases, so that
//! `check` can tell a change to a defined phase (which needs a concession) from a refinement of
//! an open one (which is free). Version 1 recorded a hash that covered the phase's index; such a
//! record is compared exactly until the next `clear` rewrites it as version 2.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanVersion {
    One,
    Two,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanPhase {
    pub id: String,
    pub hash: String,
    pub defined: bool,
    pub concessions: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanRecord {
    pub version: PlanVersion,
    pub campaign: String,
    pub phases: Vec<PlanPhase>,
}
