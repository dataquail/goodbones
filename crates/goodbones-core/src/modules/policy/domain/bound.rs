//! A number held to a limit from one side (`packages/core/src/core/bound.ts`): a coverage floor
//! (`Up`, the value may not fall under it), a conformance or unreached ceiling (`Down`, it may not
//! rise over it), or a campaign's scalar objective. One comparison for all three.

/// Which way is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundDirection {
    /// A ceiling.
    Down,
    /// A floor.
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bound {
    pub direction: BoundDirection,
    pub limit: f64,
    /// How far past the limit, either way, still counts as at it.
    pub tolerance: f64,
}

/// `Breached`: worse than the limit by more than the tolerance. `Surpassed`: better by more than
/// it. `Within`: neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Within,
    Breached,
    Surpassed,
}

impl Bound {
    pub fn floor(limit: f64) -> Self {
        Self {
            direction: BoundDirection::Up,
            limit,
            tolerance: 0.0,
        }
    }

    pub fn ceiling(limit: f64) -> Self {
        Self {
            direction: BoundDirection::Down,
            limit,
            tolerance: 0.0,
        }
    }

    /// How much worse than the limit the value is; negative when better.
    pub fn shortfall_of(&self, value: f64) -> f64 {
        match self.direction {
            BoundDirection::Down => value - self.limit,
            BoundDirection::Up => self.limit - value,
        }
    }

    pub fn standing_of(&self, value: f64) -> Standing {
        let worse = self.shortfall_of(value);
        if worse > self.tolerance {
            Standing::Breached
        } else if -worse > self.tolerance {
            Standing::Surpassed
        } else {
            Standing::Within
        }
    }

    pub fn breaches(&self, value: f64) -> bool {
        self.standing_of(value) == Standing::Breached
    }
}

#[cfg(test)]
mod tests {
    use super::{Bound, BoundDirection, Standing};

    #[test]
    fn a_floor_is_breached_under_it_and_surpassed_over_it() {
        let floor = Bound::floor(0.5);
        assert_eq!(floor.standing_of(0.4), Standing::Breached);
        assert_eq!(floor.standing_of(0.5), Standing::Within);
        assert_eq!(floor.standing_of(0.6), Standing::Surpassed);
    }

    #[test]
    fn a_ceiling_with_a_tolerance_counts_near_values_as_at_it() {
        let ceiling = Bound {
            direction: BoundDirection::Down,
            limit: 10.0,
            tolerance: 2.0,
        };
        assert_eq!(ceiling.standing_of(12.0), Standing::Within);
        assert_eq!(ceiling.standing_of(13.0), Standing::Breached);
        assert_eq!(ceiling.standing_of(7.0), Standing::Surpassed);
        assert!(!Bound::ceiling(3.0).breaches(3.0));
        assert!(Bound::ceiling(3.0).breaches(4.0));
    }
}
