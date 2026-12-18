//! What may happen to a scalar objective's ledger, and what it says (`measure-ledger.root-ops.ts`):
//! held to its record by `check`, improved by `clear`, risen only by `concede`.

use goodbones_core::kernel::clock::iso_instant;
use goodbones_core::modules::policy::domain::bound::{Bound, BoundDirection, Standing};

use super::root::{MeasureConcession, MeasureLedger, MeasureSectorLedger};
use crate::kernel::stamps::latest;
use crate::modules::detectors::domain::evaluate::round_measure;

/// Who conceded, when and why: the holdout ledger's record, restated because one aggregate does
/// not reach into another.
#[derive(Debug, Clone, PartialEq)]
pub struct ConcessionRecord<'r> {
    pub at: f64,
    pub by: &'r str,
    pub reason: &'r str,
}

/// How much worse `to` is than `from`, in the ledger's direction.
fn worse_by(direction: &str, from: f64, to: f64) -> f64 {
    if direction == "down" {
        to - from
    } else {
        from - to
    }
}

/// Sums of rounded numbers carry float error; the arithmetic is exact to well under the six
/// decimals a value is measured to.
const EPSILON: f64 = 1e-6;

impl MeasureLedger {
    pub fn sector_arithmetic_holds(&self, sector: &str) -> bool {
        let risen = self
            .concessions
            .iter()
            .filter(|one| one.sector == sector)
            .fold(0.0, |sum, one| {
                sum + worse_by(&self.direction, one.from, one.to)
            });
        match self.sectors.get(sector) {
            None => f64::abs(risen) < EPSILON,
            Some(own) => {
                let expected = worse_by(&self.direction, own.initial, own.recorded);
                (expected - (risen - own.improved)).abs() < EPSILON
            }
        }
    }

    pub fn arithmetic_holds(&self) -> bool {
        self.sectors
            .keys()
            .chain(self.concessions.iter().map(|one| one.sector.as_str()))
            .all(|sector| self.sector_arithmetic_holds(sector))
    }

    fn bound(&self, limit: f64, tolerance: f64) -> Bound {
        Bound {
            direction: if self.direction == "down" {
                BoundDirection::Down
            } else {
                BoundDirection::Up
            },
            limit,
            tolerance,
        }
    }

    /// Where a sector's value stands against what its ledger holds it to; `None` when no record
    /// is open for it.
    pub fn standing_of(&self, sector: &str, value: f64, tolerance: f64) -> Option<Standing> {
        let own = self
            .sectors
            .get(sector)
            .filter(|own| own.closed.is_none())?;
        Some(self.bound(own.recorded, tolerance).standing_of(value))
    }

    fn with_sector(&self, sector: &str, own: MeasureSectorLedger) -> MeasureLedger {
        let mut out = self.clone();
        out.sectors.insert(sector, own);
        out
    }

    /// `clear` for a sector in the window: entering it (recorded at its value), or inside it (an
    /// improvement past the tolerance becomes the record). A sector born again after it was
    /// closed enters again at its value, and the move from its old record is a concession `by`
    /// whoever cleared.
    // The record moved or it did not: JavaScript's `===`.
    #[allow(clippy::float_cmp)]
    pub fn cleared_inside(
        &self,
        sector: &str,
        value: f64,
        tolerance: f64,
        now: f64,
        by: &str,
    ) -> MeasureLedger {
        if value.is_nan() {
            return self.clone();
        }
        let at = iso_instant(now);
        let Some(own) = self.sectors.get(sector) else {
            return self.with_sector(
                sector,
                MeasureSectorLedger {
                    entered: at.clone(),
                    initial: value,
                    recorded: value,
                    improved: 0.0,
                    closed: None,
                    last_improved: at,
                },
            );
        };
        if own.closed.is_some() {
            let mut out = self.with_sector(
                sector,
                MeasureSectorLedger {
                    recorded: value,
                    closed: None,
                    ..own.clone()
                },
            );
            if own.recorded != value {
                out.concessions.push(MeasureConcession {
                    sector: sector.to_owned(),
                    at,
                    by: by.to_owned(),
                    from: own.recorded,
                    to: value,
                    reason: "entered the window again".to_owned(),
                });
            }
            return out;
        }
        if self.bound(own.recorded, tolerance).standing_of(value) != Standing::Surpassed {
            return self.clone();
        }
        self.with_sector(
            sector,
            MeasureSectorLedger {
                recorded: value,
                improved: round_measure(
                    own.improved - worse_by(&self.direction, own.recorded, value),
                ),
                last_improved: at,
                ..own.clone()
            },
        )
    }

    /// `clear` for a sector past the window: closed at the value it left with.
    pub fn cleared_outside(&self, sector: &str, value: f64) -> MeasureLedger {
        match self.sectors.get(sector) {
            Some(own) if own.closed.is_none() => self.with_sector(
                sector,
                MeasureSectorLedger {
                    closed: Some(if value.is_nan() { own.recorded } else { value }),
                    ..own.clone()
                },
            ),
            _ => self.clone(),
        }
    }

    /// `concede`, or a re-baseline: the sector is held to its value from now, and a concession
    /// records the move with its reason. A sector not recorded is `clear`'s to enter.
    #[allow(clippy::float_cmp)]
    pub fn conceded(
        &self,
        sector: &str,
        value: f64,
        record: &ConcessionRecord<'_>,
    ) -> MeasureLedger {
        let Some(own) = self.sectors.get(sector).filter(|own| own.closed.is_none()) else {
            return self.clone();
        };
        if value.is_nan() || own.recorded == value {
            return self.clone();
        }
        let mut out = self.with_sector(
            sector,
            MeasureSectorLedger {
                recorded: value,
                ..own.clone()
            },
        );
        out.concessions.push(MeasureConcession {
            sector: sector.to_owned(),
            at: iso_instant(record.at),
            by: record.by.to_owned(),
            from: own.recorded,
            to: value,
            reason: record.reason.to_owned(),
        });
        out
    }

    fn open(&self) -> impl Iterator<Item = &MeasureSectorLedger> {
        self.sectors.values().filter(|one| one.closed.is_none())
    }

    /// What the ledger holds the open sectors to, summed.
    pub fn recorded(&self) -> f64 {
        round_measure(self.open().fold(0.0, |sum, one| sum + one.recorded))
    }

    pub fn last_improved(&self) -> Option<&str> {
        latest(self.sectors.values().map(|one| one.last_improved.as_str()))
    }

    /// How far the open sectors have come from where they entered toward the target: `1` at it,
    /// `0` where they started. A standing measure reads as its improvement over its initial.
    #[allow(clippy::cast_precision_loss)]
    pub fn progress(&self, target: Option<f64>) -> f64 {
        let open = self.open().count();
        if open == 0 {
            return 1.0;
        }
        let initial = self.open().fold(0.0, |sum, one| sum + one.initial);
        let recorded = self.open().fold(0.0, |sum, one| sum + one.recorded);
        let goal = target.map_or(0.0, |target| target * open as f64);
        self.share(goal, initial, recorded)
    }

    fn share(&self, goal: f64, initial: f64, recorded: f64) -> f64 {
        let span = worse_by(&self.direction, goal, initial);
        if span <= 0.0 {
            return 1.0;
        }
        (1.0 - worse_by(&self.direction, goal, recorded) / span).clamp(0.0, 1.0)
    }
}

/// One sector's share of the way from where it entered to the target. `0` for a sector the
/// ledger has not recorded, or a standing measure.
pub fn measure_sector_progress_of(
    ledger: Option<&MeasureLedger>,
    sector: &str,
    target: Option<f64>,
) -> f64 {
    let (Some(ledger), Some(target)) = (ledger, target) else {
        return 0.0;
    };
    ledger
        .sectors
        .get(sector)
        .map_or(0.0, |own| ledger.share(target, own.initial, own.recorded))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: f64 = 86_400_000.0;
    const T0: f64 = 1_789_430_400_000.0;

    fn entered(value: f64, direction: &str) -> MeasureLedger {
        MeasureLedger::empty("c", "o", direction, T0).cleared_inside("s", value, 0.0, T0, "me")
    }

    fn conceding(at: f64) -> ConcessionRecord<'static> {
        ConcessionRecord {
            at,
            by: "me",
            reason: "why",
        }
    }

    #[track_caller]
    fn close(left: f64, right: f64) {
        assert!((left - right).abs() < 1e-9, "{left} is not {right}");
    }

    #[test]
    fn a_sector_is_held_to_its_value_with_the_tolerance_either_way() {
        let ledger = entered(10.0, "down");
        assert_eq!(ledger.standing_of("s", 10.0, 0.0), Some(Standing::Within));
        assert_eq!(ledger.standing_of("s", 11.5, 2.0), Some(Standing::Within));
        assert_eq!(ledger.standing_of("s", 12.5, 2.0), Some(Standing::Breached));
        assert_eq!(ledger.standing_of("s", 9.0, 0.0), Some(Standing::Surpassed));
        assert_eq!(ledger.standing_of("other", 1.0, 0.0), None);
        // An improvement inside the tolerance is not recorded, nor is a value that is no number.
        assert_eq!(ledger.cleared_inside("s", 8.5, 2.0, T0 + DAY, "me"), ledger);
        assert_eq!(
            ledger.cleared_inside("s", f64::NAN, 0.0, T0 + DAY, "me"),
            ledger
        );
    }

    #[test]
    fn an_improvement_is_clears_and_a_rise_is_concedes() {
        let better = entered(14.2, "down").cleared_inside("s", 9.8, 0.0, T0 + DAY, "me");
        let own = better.sectors.get("s").unwrap();
        close(own.recorded, 9.8);
        close(own.improved, 4.4);
        assert_eq!(own.last_improved, iso_instant(T0 + DAY));
        assert!(better.arithmetic_holds());
        assert_eq!(
            better.cleared_inside("s", 11.0, 0.0, T0 + DAY, "me"),
            better
        );

        let risen = better.conceded("s", 11.0, &conceding(T0));
        close(risen.recorded(), 11.0);
        close(risen.concessions[0].from, 9.8);
        assert!(risen.arithmetic_holds());

        let mut edited = better;
        let mut own = edited.sectors.get("s").unwrap().clone();
        own.recorded = 12.0;
        edited.sectors.insert("s", own);
        assert!(!edited.arithmetic_holds());
    }

    #[test]
    fn a_number_that_should_rise_runs_the_other_way() {
        let better = entered(40.0, "up").cleared_inside("s", 55.0, 0.0, T0 + DAY, "me");
        close(better.sectors.get("s").unwrap().improved, 15.0);
        assert_eq!(better.standing_of("s", 50.0, 0.0), Some(Standing::Breached));
        assert!(
            better
                .conceded("s", 50.0, &conceding(T0))
                .arithmetic_holds()
        );
    }

    #[test]
    fn a_closed_sector_is_held_to_nothing_and_enters_again_with_a_concession() {
        let closed = entered(8.0, "down").cleared_outside("s", 7.0);
        assert_eq!(closed.sectors.get("s").unwrap().closed, Some(7.0));
        assert_eq!(closed.standing_of("s", 100.0, 0.0), None);
        close(closed.recorded(), 0.0);
        close(closed.progress(None), 1.0);

        let again = closed.cleared_inside("s", 12.0, 0.0, T0 + DAY, "me");
        let moved = again.concessions.last().unwrap();
        close(moved.from, 8.0);
        close(moved.to, 12.0);
        assert!(again.arithmetic_holds());
    }

    #[test]
    fn progress_is_read_toward_the_target() {
        let ledger = entered(100.0, "down").cleared_inside("s", 40.0, 0.0, T0 + DAY, "me");
        close(ledger.progress(Some(0.0)), 0.6);
        close(ledger.progress(Some(40.0)), 1.0);
        close(
            measure_sector_progress_of(Some(&ledger), "s", Some(0.0)),
            0.6,
        );
        close(
            measure_sector_progress_of(Some(&ledger), "t", Some(0.0)),
            0.0,
        );
        close(measure_sector_progress_of(Some(&ledger), "s", None), 0.0);
    }
}
