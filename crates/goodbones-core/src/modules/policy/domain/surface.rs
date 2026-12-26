//! The `surface` family, compiled. Evaluation over a walked tree is #166's.

use crate::kernel::errors::PatternInvalid;
use crate::kernel::facts::{BindingKind, DeclarationKind, ExportSite};
use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::rules::{PatternList, SurfaceProbe, SurfaceRule};
use crate::modules::policy::domain::patterns::{any_matches, compile_patterns, first_from_match};
use crate::ports::FactExtractor;

/// The one demand a rule makes of the sites it governs.
#[derive(Debug, Clone)]
pub enum Demand {
    Forbid,
    Allow(Vec<JsRegex>),
    Convention(JsRegex),
    Count { min: f64, max: f64 },
}

#[derive(Debug, Clone)]
pub struct CompiledSurfaceRule {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    /// The tree node that states it over its own files.
    pub node: Option<String>,
    pub message: String,
    pub from: Vec<JsRegex>,
    pub from_not: Vec<JsRegex>,
    pub kinds: Option<Vec<BindingKind>>,
    pub declares: Option<Vec<DeclarationKind>>,
    pub reexport: Option<bool>,
    pub match_: Vec<JsRegex>,
    pub match_not: Vec<JsRegex>,
    pub demand: Demand,
    pub probe: SurfaceProbe,
}

fn demand_of(rule: &SurfaceRule) -> Result<Demand, PatternInvalid> {
    if let Some(allow) = &rule.allow {
        return Ok(Demand::Allow(compile_patterns(
            &rule.name,
            "allow",
            Some(allow),
        )?));
    }
    if let Some(convention) = &rule.convention {
        let compiled = compile_patterns(
            &rule.name,
            "convention",
            Some(&PatternList::One(convention.clone())),
        )?;
        return Ok(compiled
            .into_iter()
            .next()
            .map_or(Demand::Forbid, Demand::Convention));
    }
    if let Some(count) = &rule.count {
        return Ok(Demand::Count {
            min: count.min.unwrap_or(0.0),
            max: count.max.unwrap_or(f64::INFINITY),
        });
    }
    Ok(Demand::Forbid)
}

pub fn compile_surface_rule(rule: &SurfaceRule) -> Result<CompiledSurfaceRule, PatternInvalid> {
    let from = compile_patterns(&rule.name, "from", Some(&rule.from))?;
    let from_not = compile_patterns(&rule.name, "fromNot", rule.from_not.as_ref())?;
    let match_ = compile_patterns(&rule.name, "match", rule.match_.as_ref())?;
    let match_not = compile_patterns(&rule.name, "matchNot", rule.match_not.as_ref())?;
    Ok(CompiledSurfaceRule {
        name: rule.name.clone(),
        place: rule.place.clone().unwrap_or_else(|| rule.name.clone()),
        node: rule.node.clone(),
        message: rule.message.clone(),
        from,
        from_not,
        kinds: rule.kinds.clone(),
        declares: rule.declares.clone(),
        reexport: rule.reexport,
        match_,
        match_not,
        demand: demand_of(rule)?,
        probe: rule.probe.clone(),
    })
}

pub fn compile_surface_rules(
    rules: &[SurfaceRule],
) -> Result<Vec<CompiledSurfaceRule>, PatternInvalid> {
    rules.iter().map(compile_surface_rule).collect()
}

pub fn governs(rule: &CompiledSurfaceRule, site: &ExportSite) -> bool {
    if rule
        .kinds
        .as_ref()
        .is_some_and(|kinds| !kinds.contains(&site.kind))
    {
        return false;
    }
    if rule
        .declares
        .as_ref()
        .is_some_and(|declares| !declares.contains(&site.declares))
    {
        return false;
    }
    if rule
        .reexport
        .is_some_and(|reexport| reexport != site.reexport)
    {
        return false;
    }
    if !rule.match_.is_empty() && !any_matches(&rule.match_, &site.name) {
        return false;
    }
    rule.match_not.is_empty() || !any_matches(&rule.match_not, &site.name)
}

/// Whether the rule reports anything over one file's sites.
pub fn reports_sites(rule: &CompiledSurfaceRule, sites: &[ExportSite]) -> bool {
    let spoken: Vec<&ExportSite> = sites.iter().filter(|site| governs(rule, site)).collect();
    match &rule.demand {
        Demand::Forbid => !spoken.is_empty(),
        Demand::Allow(allow) => spoken.iter().any(|site| !any_matches(allow, &site.name)),
        Demand::Convention(convention) => spoken.iter().any(|site| !convention.test(&site.name)),
        Demand::Count { min, max } => {
            let count = spoken.len() as f64;
            count < *min || count > *max
        }
    }
}

pub fn surface_rules_failing_their_probe<'r>(
    rules: &'r [CompiledSurfaceRule],
    extractor: &dyn FactExtractor,
) -> Vec<&'r CompiledSurfaceRule> {
    rules
        .iter()
        .filter(|rule| {
            if first_from_match(&rule.from, &rule.from_not, &rule.probe.from).is_none() {
                return true;
            }
            let sites: Vec<ExportSite> = match &rule.probe.source {
                None => rule
                    .probe
                    .sites
                    .iter()
                    .flatten()
                    .map(|site| ExportSite {
                        file: rule.probe.from.clone(),
                        name: site.name.clone(),
                        kind: site.kind,
                        declares: site.declares.unwrap_or(DeclarationKind::Other),
                        reexport: site.reexport.unwrap_or(false),
                    })
                    .collect(),
                Some(source) => extractor.facts_of(&rule.probe.from, source).export_sites,
            };
            !reports_sites(rule, &sites)
        })
        .collect()
}

pub fn surface_rules_selecting<'r>(
    rules: &'r [CompiledSurfaceRule],
    file: &str,
) -> Vec<&'r CompiledSurfaceRule> {
    rules
        .iter()
        .filter(|rule| first_from_match(&rule.from, &rule.from_not, file).is_some())
        .collect()
}
