//! What may happen to an objective's ledger, and what it says (`ledger.root-ops.ts`): reconciled
//! against the code by `clear`, grown only by `concede` or a receipted re-baseline, and read for
//! its arithmetic, its progress and its clock.

use std::collections::{HashMap, HashSet, VecDeque};

use goodbones_core::kernel::clock::iso_instant;

use super::root::{Change, Concession, Ledger, SectorLedger};
use crate::kernel::stamps::{latest, older_than, sorted_unique};
use crate::modules::detectors::domain::compile::Unit;

impl Concession {
    /// `deltaOf`.
    pub fn delta(&self) -> f64 {
        match &self.change {
            Change::Growth { delta, .. } => *delta,
            Change::Rebaseline { from, to } => to - from,
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn size(holdouts: &[String]) -> f64 {
    holdouts.len() as f64
}

/// A `match` entry is `file#anchor#hash`; an edit inside the anchored declaration changes the
/// hash and nothing else. `entry.slice(0, entry.lastIndexOf("#"))`, which without a `#` drops the
/// last character.
fn anchor_of(entry: &str) -> Option<String> {
    let anchor = entry.rsplit_once('#').map_or_else(
        || {
            let mut chars = entry.chars();
            chars.next_back();
            chars.as_str()
        },
        |(anchor, _)| anchor,
    );
    Some(anchor.to_owned())
}

/// The same entry under another anchor: a rename of the declaration around a match leaves the
/// file and the text — so the hash, and the ordinal a duplicate carries — where they were.
fn content_of(entry: &str) -> Option<String> {
    let (file, rest) = entry.split_once('#')?;
    let (_, hash) = rest.rsplit_once('#')?;
    Some(format!("{file}#{hash}"))
}

/// A holdout that moved, and what it reads now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drifted {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reconciliation {
    /// Entries the ledger already carries, exactly, by anchor or by content.
    pub ledgered: Vec<String>,
    /// Entries the ledger does not carry: unrecorded growth.
    pub unrecorded: Vec<String>,
    /// Holdouts no entry produces: cleared, and waiting for `clear`.
    pub stale: Vec<String>,
    /// Holdouts `clear` rewrites; they count as neither cleared nor new.
    pub drifted: Vec<Drifted>,
}

/// Pairs each stale holdout with an unmatched entry under the same key, in order, so a
/// declaration with two edited matches keeps two entries. Answers what is left unmatched.
fn pass(
    key_of: impl Fn(&str) -> Option<String>,
    candidates: Vec<String>,
    found: &mut Reconciliation,
) -> Vec<String> {
    let mut by_key: HashMap<String, VecDeque<String>> = HashMap::new();
    for entry in &found.stale {
        if let Some(key) = key_of(entry) {
            by_key.entry(key).or_default().push_back(entry.clone());
        }
    }
    let mut paired: HashSet<String> = HashSet::new();
    let mut left = Vec::new();
    for entry in candidates {
        let from = key_of(&entry)
            .and_then(|key| by_key.get_mut(&key))
            .and_then(VecDeque::pop_front);
        let Some(from) = from else {
            left.push(entry);
            continue;
        };
        paired.insert(from.clone());
        found.ledgered.push(entry.clone());
        found.drifted.push(Drifted { from, to: entry });
    }
    found.stale.retain(|entry| !paired.contains(entry));
    left
}

/// Holdouts known before against the entries produced now — a ledger's, or a base tree's.
pub fn reconcile_entries(holdouts: &[String], entries: &[String], unit: Unit) -> Reconciliation {
    let known: HashSet<&String> = holdouts.iter().collect();
    let current: HashSet<&String> = entries.iter().collect();
    let (ledgered, unmatched): (Vec<String>, Vec<String>) =
        entries.iter().cloned().partition(|one| known.contains(one));
    let mut found = Reconciliation {
        ledgered,
        stale: holdouts
            .iter()
            .filter(|entry| !current.contains(entry))
            .cloned()
            .collect(),
        ..Reconciliation::default()
    };
    // By the anchor first; then what is left by its content, across anchors, so a renamed
    // declaration keeps its holdouts.
    let unrecorded = if unit == Unit::Match {
        let left = pass(anchor_of, unmatched, &mut found);
        pass(content_of, left, &mut found)
    } else {
        unmatched
    };
    found.unrecorded = sorted_unique(unrecorded);
    found
}

/// Who conceded, when and why.
#[derive(Debug, Clone, PartialEq)]
pub struct ConcessionRecord<'r> {
    pub at: f64,
    pub by: &'r str,
    pub reason: &'r str,
}

impl ConcessionRecord<'_> {
    fn of(&self, sector: &str, change: Change) -> Concession {
        Concession {
            sector: sector.to_owned(),
            at: iso_instant(self.at),
            by: self.by.to_owned(),
            reason: self.reason.to_owned(),
            change,
        }
    }
}

impl Ledger {
    fn conceded_total(&self, sector: &str) -> f64 {
        self.concessions
            .iter()
            .filter(|one| one.sector == sector)
            .fold(0.0, |sum, one| sum + one.delta())
    }

    // The sums are of counts, so the comparison is of whole numbers; a file that states others is
    // compared as JavaScript compares them.
    #[allow(clippy::float_cmp)]
    pub fn sector_arithmetic_holds(&self, sector: &str) -> bool {
        let conceded = self.conceded_total(sector);
        match self.sectors.get(sector) {
            None => conceded == 0.0,
            Some(own) => size(&own.holdouts) == own.initial + conceded - own.cleared - own.closed,
        }
    }

    pub fn arithmetic_holds(&self) -> bool {
        self.sectors
            .keys()
            .chain(self.concessions.iter().map(|one| one.sector.as_str()))
            .all(|sector| self.sector_arithmetic_holds(sector))
    }

    /// One sector's holdouts against the entries the code produces for it now. An absent sector
    /// carries nothing, so every entry is unrecorded.
    pub fn reconcile(&self, sector: &str, entries: &[String], unit: Unit) -> Reconciliation {
        let holdouts = self
            .sectors
            .get(sector)
            .map_or(&[][..], |own| own.holdouts.as_slice());
        reconcile_entries(holdouts, entries, unit)
    }

    fn with_sector(&self, sector: &str, own: SectorLedger) -> Ledger {
        let mut out = self.clone();
        out.sectors.insert(sector, own);
        out
    }

    /// `clear` for a sector in the objective's window: entering it (recorded with its initial),
    /// or inside it (stale holdouts leave, drifted ones are rewritten, and `lastCleared` moves
    /// only when something left).
    pub fn cleared_inside(&self, sector: &str, entries: &[String], unit: Unit, now: f64) -> Ledger {
        let at = iso_instant(now);
        let Some(own) = self.sectors.get(sector) else {
            let holdouts = sorted_unique(entries.iter().cloned());
            return self.with_sector(
                sector,
                SectorLedger {
                    initial: size(&holdouts),
                    holdouts,
                    ..SectorLedger::entering(&at)
                },
            );
        };
        let Reconciliation { drifted, stale, .. } = self.reconcile(sector, entries, unit);
        let rewritten: HashMap<&String, &String> =
            drifted.iter().map(|one| (&one.from, &one.to)).collect();
        let gone: HashSet<&String> = stale.iter().collect();
        let holdouts = own
            .holdouts
            .iter()
            .filter(|entry| !gone.contains(entry))
            .map(|entry| rewritten.get(entry).map_or(entry, |to| *to).clone());
        self.with_sector(
            sector,
            SectorLedger {
                cleared: own.cleared + size(&stale),
                last_cleared: if stale.is_empty() {
                    own.last_cleared.clone()
                } else {
                    at
                },
                holdouts: sorted_unique(holdouts),
                ..own.clone()
            },
        )
    }

    /// `clear` for a sector past the window: what still fires is `closed`, and the clock does not
    /// move.
    pub fn cleared_outside(&self, sector: &str) -> Ledger {
        match self.sectors.get(sector) {
            Some(own) if !own.holdouts.is_empty() => self.with_sector(
                sector,
                SectorLedger {
                    closed: own.closed + size(&own.holdouts),
                    holdouts: Vec::new(),
                    ..own.clone()
                },
            ),
            _ => self.clone(),
        }
    }

    /// `concede`: the entries join the sector's holdouts, and a concession records that they did.
    /// The delta is what was actually added.
    pub fn conceded(
        &self,
        sector: &str,
        entries: &[String],
        record: &ConcessionRecord<'_>,
    ) -> Ledger {
        let base = self
            .sectors
            .get(sector)
            .cloned()
            .unwrap_or_else(|| SectorLedger::entering(&iso_instant(record.at)));
        let added = sorted_unique(
            entries
                .iter()
                .filter(|entry| !base.holdouts.contains(entry))
                .cloned(),
        );
        if added.is_empty() {
            return self.clone();
        }
        let mut out = self.with_sector(
            sector,
            SectorLedger {
                holdouts: sorted_unique(base.holdouts.iter().chain(&added).cloned()),
                ..base
            },
        );
        out.concessions.push(record.of(
            sector,
            Change::Growth {
                delta: size(&added),
                holdouts: added,
            },
        ));
        out
    }

    /// A re-baseline, authorized by a phase concession: the sector's holdouts become what the
    /// code produces now, and the concession records the count before and after.
    pub fn rebaselined(
        &self,
        sector: &str,
        entries: &[String],
        record: &ConcessionRecord<'_>,
    ) -> Ledger {
        let base = self
            .sectors
            .get(sector)
            .cloned()
            .unwrap_or_else(|| SectorLedger::entering(&iso_instant(record.at)));
        let holdouts = sorted_unique(entries.iter().cloned());
        if base.holdouts == holdouts {
            return self.clone();
        }
        let change = Change::Rebaseline {
            from: size(&base.holdouts),
            to: size(&holdouts),
        };
        let mut out = self.with_sector(sector, SectorLedger { holdouts, ..base });
        out.concessions.push(record.of(sector, change));
        out
    }

    fn sum(&self, of: impl Fn(&SectorLedger) -> f64) -> f64 {
        self.sectors.values().fold(0.0, |sum, one| sum + of(one))
    }

    pub fn holdouts(&self) -> usize {
        self.sectors.values().map(|one| one.holdouts.len()).sum()
    }

    pub fn initial(&self) -> f64 {
        self.sum(|one| one.initial)
    }

    pub fn cleared(&self) -> f64 {
        self.sum(|one| one.cleared)
    }

    pub fn closed(&self) -> f64 {
        self.sum(|one| one.closed)
    }

    /// Growth conceded: every positive delta, the re-baselines included.
    pub fn allowed(&self) -> f64 {
        self.concessions
            .iter()
            .fold(0.0, |sum, one| sum + one.delta().max(0.0))
    }

    /// `cleared / (initial + Σ delta − closed)`: how much of everything the objective was asked
    /// to pay down, and was not closed by a window shutting, has been paid.
    #[allow(clippy::cast_precision_loss)]
    pub fn progress(&self) -> f64 {
        let conceded = self
            .concessions
            .iter()
            .fold(0.0, |sum, one| sum + one.delta());
        let total = self.initial() + conceded - self.closed();
        if total <= 0.0 {
            1.0
        } else {
            1.0 - self.holdouts() as f64 / total
        }
    }

    pub fn is_complete(&self) -> bool {
        self.holdouts() == 0
    }

    pub fn last_cleared(&self) -> Option<&str> {
        latest(self.sectors.values().map(|one| one.last_cleared.as_str()))
    }

    /// Stalled: holdouts remain, and nothing has left the ledger — nor been said about a sector —
    /// within the campaign's `staleAfter`.
    pub fn is_stalled(
        &self,
        stale_after: Option<f64>,
        now: f64,
        sector_clock: Option<&str>,
    ) -> bool {
        let Some(stale_after) = stale_after else {
            return false;
        };
        if self.is_complete() {
            return false;
        }
        let stamps = [
            Some(self.created.as_str()),
            self.last_cleared(),
            sector_clock,
        ];
        latest(stamps.into_iter().flatten()).is_some_and(|last| older_than(last, stale_after, now))
    }
}

/// One sector's share of an objective paid: what `clear` removed over everything the sector was
/// ever asked to pay there. `0` for a sector the ledger has not recorded, `1` for one that
/// entered with nothing to pay.
pub fn sector_progress_of(ledger: Option<&Ledger>, sector: &str) -> f64 {
    let Some(own) = ledger.and_then(|one| one.sectors.get(sector)) else {
        return 0.0;
    };
    let total = own.cleared + size(&own.holdouts);
    if total <= 0.0 {
        1.0
    } else {
        own.cleared / total
    }
}
