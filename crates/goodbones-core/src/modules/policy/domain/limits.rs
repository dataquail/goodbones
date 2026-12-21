//! The ratchets a policy states on its own coverage (`packages/cli/src/report.ts`): the files
//! `limits.outside` takes out of the count, the coverage rows with their floors and `unreached`
//! ceilings, and the families that fall under a floor or over a ceiling.

use indexmap::IndexMap;

use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::glob::{GlobOptions, glob_to_regex_source, prefixed};
use crate::modules::manifest::domain::lower::expand_aliases;
use crate::modules::manifest::domain::manifest::{Globs, LimitsSpec, Manifest, PerFamily};
use crate::modules::policy::domain::bound::Bound;
use crate::modules::policy::domain::coverage::{Coverage, fraction_of};
use crate::modules::policy::domain::coverage_family::{COVERAGE_FAMILIES, CoverageFamily};
use crate::modules::policy::domain::report::{CoverageReport, FamilyCoverageReport};

/// A `limits.outside` glob that does not compile: the sentence the TypeScript engine throws.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{detail}")]
pub struct LimitsInvalid {
    pub detail: String,
}

/// `outsideOf`: the patterns `limits.outside` names, alias-expanded, each a subtree.
pub fn outside_of(manifest: &Manifest) -> Result<Vec<JsRegex>, LimitsInvalid> {
    let globs = manifest
        .limits
        .as_ref()
        .and_then(|limits| limits.outside.as_ref())
        .map(Globs::list)
        .unwrap_or_default();
    let aliases = manifest.aliases.clone().unwrap_or_default();
    globs
        .iter()
        .map(|glob| {
            let compiled = glob_to_regex_source(
                &expand_aliases(glob, &aliases),
                &IndexMap::new(),
                GlobOptions::referring(1),
            )
            .map_err(|error| LimitsInvalid { detail: error.0 })?;
            JsRegex::new(&prefixed(&compiled.source)).map_err(|error| LimitsInvalid {
                detail: error.to_string(),
            })
        })
        .collect()
}

fn per_family(values: Option<&PerFamily>, family: CoverageFamily) -> Option<f64> {
    let values = values?;
    match family {
        CoverageFamily::Imports => values.imports,
        CoverageFamily::Structure => values.structure,
        CoverageFamily::Members => values.members,
        CoverageFamily::Surface => values.surface,
        CoverageFamily::Graph => values.graph,
    }
}

/// The coverage rows: per family, the files it reaches of those counted, with the floor
/// `limits.coverage` and the ceiling `limits.unreached` state for it.
pub fn coverage_report_of(limits: Option<&LimitsSpec>, found: &Coverage) -> CoverageReport {
    let floors = limits.and_then(|one| one.coverage.as_ref());
    let unreached = limits.and_then(|one| one.unreached.as_ref());
    let row = |family| FamilyCoverageReport {
        covered: found.covered(family),
        total: found.files,
        floor: per_family(floors, family),
        ceiling: per_family(unreached, family),
    };
    CoverageReport {
        imports: row(CoverageFamily::Imports),
        structure: row(CoverageFamily::Structure),
        members: row(CoverageFamily::Members),
        surface: row(CoverageFamily::Surface),
        graph: row(CoverageFamily::Graph),
    }
}

/// A family under the floor the policy states for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shortfall {
    pub family: CoverageFamily,
    pub actual: f64,
    pub floor: f64,
}

/// A family leaving more files unreached than the ceiling the policy states for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Overrun {
    pub family: CoverageFamily,
    pub unreached: usize,
    pub ceiling: f64,
}

/// `shortfallsOf`: the families under their floor.
pub fn shortfalls_of(coverage: &CoverageReport) -> Vec<Shortfall> {
    COVERAGE_FAMILIES
        .iter()
        .filter_map(|family| {
            let row = coverage.row(*family);
            let floor = row.floor?;
            let actual = fraction_of(row.covered, row.total);
            Bound::floor(floor).breaches(actual).then_some(Shortfall {
                family: *family,
                actual,
                floor,
            })
        })
        .collect()
}

/// `overrunsOf`: the families leaving more files unreached than their ceiling.
pub fn overruns_of(coverage: &CoverageReport) -> Vec<Overrun> {
    COVERAGE_FAMILIES
        .iter()
        .filter_map(|family| {
            let row = coverage.row(*family);
            let ceiling = row.ceiling?;
            let unreached = row.total.saturating_sub(row.covered);
            #[expect(clippy::cast_precision_loss, reason = "the unreached count against its JavaScript-number ceiling; no repository has 2^53 files")]
            let breached = Bound::ceiling(ceiling).breaches(unreached as f64);
            breached.then_some(Overrun {
                family: *family,
                unreached,
                ceiling,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        covered: usize,
        total: usize,
        floor: Option<f64>,
        ceiling: Option<f64>,
    ) -> FamilyCoverageReport {
        FamilyCoverageReport {
            covered,
            total,
            floor,
            ceiling,
        }
    }

    #[test]
    fn a_floor_breaks_under_it_and_a_ceiling_over_it() {
        let report = CoverageReport {
            imports: row(9, 10, Some(0.9), Some(1.0)),
            structure: row(8, 10, Some(0.9), None),
            members: row(0, 0, Some(1.0), Some(0.0)),
            surface: row(5, 10, None, Some(4.0)),
            graph: row(10, 10, None, None),
        };
        let shortfalls = shortfalls_of(&report);
        assert_eq!(shortfalls.len(), 1);
        assert_eq!(shortfalls[0].family, CoverageFamily::Structure);
        let overruns = overruns_of(&report);
        assert_eq!(overruns.len(), 1);
        assert_eq!(overruns[0].family, CoverageFamily::Surface);
        assert_eq!(overruns[0].unreached, 5);
    }

    #[test]
    fn outside_globs_expand_aliases_and_match_a_subtree() {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "resolve": { "scopes": [] },
            "aliases": { "@s": "scripts" },
            "limits": { "outside": ["@s/**", "tools/*.ts"] },
            "tree": {}
        }))
        .unwrap();
        let outside = outside_of(&manifest).unwrap();
        assert!(outside[0].test("scripts/a/b.ts"));
        assert!(outside[0].test("scripts"));
        assert!(outside[1].test("tools/x.ts"));
        assert!(!outside[1].test("tools/a/x.ts"));
    }
}
