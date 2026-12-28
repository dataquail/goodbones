//! The `surface` family, compiled. Evaluation over a walked tree is #166's.

use std::borrow::Cow;

use crate::kernel::errors::PatternInvalid;
use crate::kernel::facts::{
    BindingKind, DeclarationKind, ExportSite, ItemKind, ItemSite, ItemVisibility, SourceFacts,
};
use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::rules::{PatternList, SurfaceProbe, SurfaceRule};
use crate::modules::policy::domain::patterns::{
    Captures, Pattern, compile_filled, compile_patterns, first_from_match, matches_any,
};
use crate::ports::FactExtractor;

/// The one demand a rule makes of the sites it governs.
#[derive(Debug, Clone)]
pub enum Demand {
    Forbid,
    Allow(Vec<Pattern>),
    Convention(Pattern),
    Count { min: f64, max: f64 },
}

/// What a rule speaks of, before its names narrow that.
#[derive(Debug, Clone)]
pub enum About {
    Exports {
        kinds: Option<Vec<BindingKind>>,
        declares: Option<Vec<DeclarationKind>>,
        reexport: Option<bool>,
    },
    /// Every top-level item, exported or not.
    Items {
        items: Option<Vec<ItemKind>>,
        items_not: Vec<ItemKind>,
        visibility: Option<Vec<ItemVisibility>>,
        tests: bool,
    },
}

impl About {
    fn of(rule: &SurfaceRule) -> Self {
        if rule.items.is_none() && rule.items_not.is_none() && rule.visibility.is_none() {
            return Self::Exports {
                kinds: rule.kinds.clone(),
                declares: rule.declares.clone(),
                reexport: rule.reexport,
            };
        }
        Self::Items {
            items: rule.items.clone(),
            items_not: rule.items_not.clone().unwrap_or_default(),
            visibility: rule.visibility.clone(),
            tests: rule.tests == Some(true),
        }
    }

    fn is_export(&self, site: &ExportSite) -> bool {
        match self {
            Self::Exports {
                kinds,
                declares,
                reexport,
            } => {
                kinds.as_ref().is_none_or(|one| one.contains(&site.kind))
                    && declares
                        .as_ref()
                        .is_none_or(|one| one.contains(&site.declares))
                    && reexport.is_none_or(|one| one == site.reexport)
            }
            Self::Items { .. } => false,
        }
    }

    fn is_item(&self, site: &ItemSite) -> bool {
        match self {
            Self::Exports { .. } => false,
            Self::Items {
                items,
                items_not,
                visibility,
                tests,
            } => {
                (*tests || !site.test)
                    && items.as_ref().is_none_or(|one| one.contains(&site.item))
                    && !items_not.contains(&site.item)
                    && visibility
                        .as_ref()
                        .is_none_or(|one| site.visibility.is_some_and(|own| one.contains(&own)))
            }
        }
    }
}

/// What one file declares at its top level: the names it offers, and every item.
#[derive(Debug, Clone, Copy, Default)]
pub struct TopLevel<'f> {
    pub exports: &'f [ExportSite],
    pub items: &'f [ItemSite],
}

/// What a rule reports over one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reported<'f> {
    /// Each by what a finding says of it.
    Names(Vec<Cow<'f, str>>),
    /// The file itself, by a rule that counts.
    File,
}

#[derive(Debug, Clone)]
pub struct CompiledSurfaceRule {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    /// The tree node that states it over its own files.
    pub node: Option<String>,
    /// Its entry states `files`.
    pub of_files: bool,
    pub message: String,
    pub from: Vec<JsRegex>,
    pub from_not: Vec<Pattern>,
    pub about: About,
    pub match_: Vec<Pattern>,
    pub match_not: Vec<Pattern>,
    pub demand: Demand,
    pub probe: SurfaceProbe,
}

fn demand_of(rule: &SurfaceRule) -> Result<Demand, PatternInvalid> {
    if let Some(allow) = &rule.allow {
        return Ok(Demand::Allow(compile_filled(
            &rule.name,
            "allow",
            Some(allow),
        )?));
    }
    if let Some(convention) = &rule.convention {
        let compiled = compile_filled(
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
    let from_not = compile_filled(&rule.name, "fromNot", rule.from_not.as_ref())?;
    let match_ = compile_filled(&rule.name, "match", rule.match_.as_ref())?;
    let match_not = compile_filled(&rule.name, "matchNot", rule.match_not.as_ref())?;
    Ok(CompiledSurfaceRule {
        name: rule.name.clone(),
        place: rule.place.clone().unwrap_or_else(|| rule.name.clone()),
        node: rule.node.clone(),
        of_files: rule.of_files,
        message: rule.message.clone(),
        from,
        from_not,
        about: About::of(rule),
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

/// The names the rule speaks of, each with what a finding says of it, in a file it selects by these captures.
fn spoken<'f>(
    rule: &CompiledSurfaceRule,
    captures: &[Option<String>],
    file: TopLevel<'f>,
) -> Vec<(&'f str, Cow<'f, str>)> {
    let exports = file.exports.iter().filter(|one| rule.about.is_export(one));
    let items = file.items.iter().filter(|one| rule.about.is_item(one));
    exports
        .map(|one| (one.name.as_str(), Cow::Borrowed(one.name.as_str())))
        .chain(items.map(|one| (one.name.as_str(), one.subject())))
        .filter(|(name, _)| rule.match_.is_empty() || matches_any(&rule.match_, captures, name))
        .filter(|(name, _)| {
            rule.match_not.is_empty() || !matches_any(&rule.match_not, captures, name)
        })
        .collect()
}

/// What the rule reports over one file, which may be no names.
pub fn reported<'f>(
    rule: &CompiledSurfaceRule,
    captures: &[Option<String>],
    file: TopLevel<'f>,
) -> Reported<'f> {
    let mut names = spoken(rule, captures, file);
    match &rule.demand {
        Demand::Forbid => {}
        Demand::Allow(allow) => names.retain(|(name, _)| !matches_any(allow, captures, name)),
        Demand::Convention(convention) => {
            names.retain(|(name, _)| !convention.matches(captures, name));
        }
        Demand::Count { min, max } => {
            // A count of sites is exact in an f64 far past any file's surface.
            let count = names.len() as f64;
            if count < *min || count > *max {
                return Reported::File;
            }
            names.clear();
        }
    }
    Reported::Names(names.into_iter().map(|(_, subject)| subject).collect())
}

/// Whether the rule reports anything over one file.
pub fn reports(
    rule: &CompiledSurfaceRule,
    captures: &[Option<String>],
    file: TopLevel<'_>,
) -> bool {
    match reported(rule, captures, file) {
        Reported::File => true,
        Reported::Names(names) => !names.is_empty(),
    }
}

fn exports_of(probe: &SurfaceProbe) -> Vec<ExportSite> {
    probe
        .sites
        .iter()
        .flatten()
        .map(|site| ExportSite {
            file: probe.from.clone(),
            name: site.name.clone(),
            kind: site.kind,
            declares: site.declares.unwrap_or(DeclarationKind::Other),
            reexport: site.reexport.unwrap_or(false),
        })
        .collect()
}

/// What a file's facts say of its top level.
pub fn top_level(facts: &SourceFacts) -> TopLevel<'_> {
    TopLevel {
        exports: &facts.export_sites,
        items: &facts.items,
    }
}

pub fn surface_rules_failing_their_probe<'r>(
    rules: &'r [CompiledSurfaceRule],
    extractor: &dyn FactExtractor,
) -> Vec<&'r CompiledSurfaceRule> {
    rules
        .iter()
        .filter(|rule| {
            let Some(captures) = first_from_match(&rule.from, &rule.from_not, &rule.probe.from)
            else {
                return true;
            };
            let probe = &rule.probe;
            let facts = match &probe.source {
                None => SourceFacts {
                    export_sites: exports_of(probe),
                    items: probe.items.clone().unwrap_or_default(),
                    ..SourceFacts::default()
                },
                Some(source) => extractor.facts_of(&probe.from, source),
            };
            !reports(rule, &captures, top_level(&facts))
        })
        .collect()
}

pub fn surface_rules_selecting<'r>(
    rules: &'r [CompiledSurfaceRule],
    file: &str,
) -> Vec<(&'r CompiledSurfaceRule, Captures)> {
    rules
        .iter()
        .filter_map(|rule| {
            first_from_match(&rule.from, &rule.from_not, file).map(|captures| (rule, captures))
        })
        .collect()
}
