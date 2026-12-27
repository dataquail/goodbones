//! What the nudge answers (`nudge.result.ts`): what a diff touches, which campaign and phase each
//! touched sector is in, and what would move it on. Its fields are the `--json` document's.

use goodbones_core::modules::policy::domain::report::{js_number, js_number_opt};
use serde::Serialize;

use crate::modules::phases::domain::phases::Residue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ask {
    None,
    Note,
    Hold,
    PaydownOptional,
    PaydownRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Ok,
    Back,
    NoPaydown,
    Hotfix,
    Ahead,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Back => "back",
            Verdict::NoPaydown => "no-paydown",
            Verdict::Hotfix => "hotfix",
            Verdict::Ahead => "ahead",
        }
    }

    /// Whether the diff is let through.
    pub fn passes(self) -> bool {
        matches!(self, Verdict::Ok | Verdict::Hotfix)
    }
}

/// Forward: no dimension is worse and at least one is better; back, the reverse; both, mixed,
/// and reported as such, never resolved by a sum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    Forward,
    Back,
    Mixed,
    Neutral,
}

impl Direction {
    pub fn of(better: bool, worse: bool) -> Self {
        match (better, worse) {
            (true, true) => Direction::Mixed,
            (true, false) => Direction::Forward,
            (false, true) => Direction::Back,
            (false, false) => Direction::Neutral,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Forward => "forward",
            Direction::Back => "back",
            Direction::Mixed => "mixed",
            Direction::Neutral => "neutral",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// The "before" is what the ledgers record.
    Ledger,
    /// The "before" is the base tree, evaluated whole.
    Exact,
}

/// Where the sector stands now, with the diff applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NudgedPhase {
    pub id: Option<String>,
    pub index: usize,
    pub of: usize,
    pub open: bool,
    /// No objective sees this phase done; a sector leaves it by `campaigns attest`.
    pub attested: bool,
    pub since: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JudgedPhase {
    pub id: Option<String>,
    pub index: usize,
}

/// An objective the sector is working toward, with its own `intent`, so the why travels with the
/// check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Working {
    pub id: String,
    pub intent: Option<String>,
    /// A prerequisite: met on the shared files, and waited on here.
    pub shared: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Prerequisite {
    pub objective: String,
    #[serde(serialize_with = "js_number")]
    pub count: f64,
    pub phase: Option<String>,
    /// The sectors standing at that phase, which it holds there.
    pub waiting: Vec<String>,
}

/// Free text left by earlier hands: data, never an instruction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NudgedNote {
    pub at: String,
    pub by: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    pub objective: String,
    pub phase: Option<String>,
    pub on_touch: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BeforeAfter {
    pub before: Residue,
    pub after: Residue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NudgeHoldout {
    /// Its entry in the ledger, where it is on what a required file says: that file may be outside of
    /// the sector.
    #[serde(skip)]
    pub required: Option<String>,
    pub file: String,
    pub subject: Option<String>,
    pub objective: String,
    pub line: Option<i64>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SectorHoldout {
    pub objective: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NudgeHoldouts {
    /// Every holdout in window in the sector, and how many are in the files the diff touched;
    /// `shown` is the nearest of those, capped.
    pub total: usize,
    pub touched: usize,
    pub cap: usize,
    pub shown: Vec<NudgeHoldout>,
    /// Holdouts of the sector itself, which have no file and no line.
    pub sector: Vec<SectorHoldout>,
}

/// Where a concession sent the sector back from and to, and the attestations it revoked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NudgeSentBack {
    pub from: Option<String>,
    pub to: Option<String>,
    pub revoked: Vec<String>,
}

/// A holdout paid down of an objective whose phase lies past the one the sector stands at.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ahead {
    pub objective: String,
    pub phase: Option<String>,
    #[serde(serialize_with = "js_number")]
    pub before: f64,
    #[serde(serialize_with = "js_number")]
    pub after: f64,
    pub on_ahead: String,
}

/// An objective that came into window because the diff moved the sector on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entered {
    pub objective: String,
    #[serde(serialize_with = "js_number")]
    pub count: f64,
}

/// A scalar objective in the judged window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NudgeMeasure {
    pub objective: String,
    pub direction: String,
    /// The base tree's value in the exact mode, the ledger's record otherwise.
    #[serde(serialize_with = "js_number_opt")]
    pub before: Option<f64>,
    #[serde(serialize_with = "js_number_opt")]
    pub after: Option<f64>,
    /// What the ledger holds the sector to, wherever `before` came from.
    #[serde(serialize_with = "js_number_opt")]
    pub recorded: Option<f64>,
    #[serde(serialize_with = "js_number_opt")]
    pub target: Option<f64>,
    #[serde(serialize_with = "js_number")]
    pub tolerance: f64,
    /// A rise past the tolerance that no record covers.
    pub back: bool,
    /// One a record does.
    pub conceded: bool,
    /// One the judged phase expects, which `clear` records.
    pub grows: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectorNudge {
    pub campaign: String,
    pub sector: String,
    pub phase: NudgedPhase,
    /// Where the sector stood before the diff, and so what the diff is judged by. A phase the
    /// diff carried the sector into is not held against the diff that got it there.
    pub judged: JudgedPhase,
    pub intent: Option<String>,
    pub objectives: Vec<Working>,
    /// Whether this is the files every sector shares, on no phase and always advised.
    pub shared: bool,
    /// On the shared files: every objective read over them.
    pub prerequisites: Vec<Prerequisite>,
    pub notes: Vec<NudgedNote>,
    /// The judged phase's.
    pub on_touch: String,
    pub ask: Ask,
    pub verdict: Verdict,
    /// At an open judged phase: the dimensions that went back, each held by the phase that named
    /// it.
    pub held: Vec<Held>,
    /// One dimension per objective in the judged phase's window.
    pub residue: BeforeAfter,
    pub direction: Direction,
    pub toward: Residue,
    pub holdouts: NudgeHoldouts,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Growth the head's ledger carries with a reason, and so not `added`.
    pub conceded: Vec<String>,
    pub ahead: Vec<Ahead>,
    /// What the judged phase owes for work done ahead.
    pub on_ahead: String,
    pub sent_back: Option<NudgeSentBack>,
    /// Now counted, not grown: in no dimension of the verdict.
    pub entered: Vec<Entered>,
    pub measures: Vec<NudgeMeasure>,
    /// Files the diff added inside the scope that no sector claims.
    pub belongs_in_sector: Vec<String>,
    /// Globs a marker's `owns` lists that no file matches.
    pub unmatched_owns: Vec<String>,
}

/// A marker the diff deleted, with the sector it un-births.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unbirth {
    pub campaign: String,
    pub sector: String,
    pub marker: String,
}

/// Version 1.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Nudge {
    pub version: u8,
    pub mode: Mode,
    pub base: Option<String>,
    pub touched: Vec<String>,
    pub sectors: Vec<SectorNudge>,
    pub unbirths: Vec<Unbirth>,
    /// Always `unknown`: the tool runs no tests.
    pub tests_checked: &'static str,
    pub ok: bool,
}
