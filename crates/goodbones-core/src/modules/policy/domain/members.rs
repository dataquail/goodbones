//! The `members` family, compiled. Evaluation over a walked tree is #166's.

use crate::kernel::errors::PatternInvalid;
use crate::kernel::facts::{DeclarationKind, MemberSite, MemberSubject, Site, SiteKind};
use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::rules::{MemberProbe, MemberRule};
use crate::modules::policy::domain::patterns::{
    Captures, Pattern, compile_filled, compile_patterns, first_from_match, matches_any,
};
use crate::ports::FactExtractor;

#[derive(Debug, Clone)]
pub struct CompiledMemberRule {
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
    pub subject: MemberSubject,
    pub kinds: Option<Vec<SiteKind>>,
    /// It judges test code too.
    pub tests: bool,
    pub in_: Vec<Pattern>,
    pub declares: Option<Vec<DeclarationKind>>,
    pub match_: Vec<Pattern>,
    pub match_not: Vec<Pattern>,
    pub allow: Vec<Pattern>,
    pub probe: MemberProbe,
}

pub fn compile_member_rule(rule: &MemberRule) -> Result<CompiledMemberRule, PatternInvalid> {
    Ok(CompiledMemberRule {
        name: rule.name.clone(),
        place: rule.place.clone().unwrap_or_else(|| rule.name.clone()),
        node: rule.node.clone(),
        of_files: rule.of_files,
        message: rule.message.clone(),
        from: compile_patterns(&rule.name, "from", Some(&rule.from))?,
        from_not: compile_filled(&rule.name, "fromNot", rule.from_not.as_ref())?,
        subject: rule.subject,
        kinds: rule.kinds.clone(),
        tests: rule.tests == Some(true),
        in_: compile_filled(&rule.name, "in", rule.in_.as_ref())?,
        declares: rule.declares.clone(),
        match_: compile_filled(&rule.name, "match", rule.match_.as_ref())?,
        match_not: compile_filled(&rule.name, "matchNot", rule.match_not.as_ref())?,
        allow: compile_filled(&rule.name, "allow", rule.allow.as_ref())?,
        probe: rule.probe.clone(),
    })
}

pub fn compile_member_rules(
    rules: &[MemberRule],
) -> Result<Vec<CompiledMemberRule>, PatternInvalid> {
    rules.iter().map(compile_member_rule).collect()
}

/// A declared or called name, from whichever list of the facts holds it.
#[derive(Debug, Clone, Copy)]
pub struct Said<'f> {
    pub subject: MemberSubject,
    pub name: &'f str,
    pub in_: Option<&'f str>,
    pub declares: Option<DeclarationKind>,
    pub kind: Option<SiteKind>,
    pub test: bool,
}

impl<'f> From<&'f MemberSite> for Said<'f> {
    fn from(site: &'f MemberSite) -> Self {
        Self {
            subject: site.subject,
            name: &site.name,
            in_: site.in_.as_deref(),
            declares: site.declares,
            kind: site.kind,
            test: false,
        }
    }
}

impl<'f> From<&'f Site> for Said<'f> {
    fn from(site: &'f Site) -> Self {
        Self {
            subject: site.subject,
            name: &site.name,
            in_: site.in_.as_deref(),
            declares: site.declares,
            kind: site.kind,
            test: site.test,
        }
    }
}

/// Whether the rule speaks of this site, in a file it selects by these captures.
pub fn governs(rule: &CompiledMemberRule, captures: &[Option<String>], site: Said<'_>) -> bool {
    if rule.subject != site.subject || (site.test && !rule.tests) {
        return false;
    }
    if !rule.in_.is_empty()
        && !site
            .in_
            .is_some_and(|inside| matches_any(&rule.in_, captures, inside))
    {
        return false;
    }
    if let Some(declares) = &rule.declares
        && !site.declares.is_some_and(|kind| declares.contains(&kind))
    {
        return false;
    }
    if let Some(kinds) = &rule.kinds
        && !site.kind.is_some_and(|kind| kinds.contains(&kind))
    {
        return false;
    }
    if !rule.match_.is_empty() && !matches_any(&rule.match_, captures, site.name) {
        return false;
    }
    rule.match_not.is_empty() || !matches_any(&rule.match_not, captures, site.name)
}

/// Whether the rule reports this site.
pub fn reports_site(
    rule: &CompiledMemberRule,
    captures: &[Option<String>],
    site: Said<'_>,
) -> bool {
    governs(rule, captures, site) && !matches_any(&rule.allow, captures, site.name)
}

pub fn member_rules_failing_their_probe<'r>(
    rules: &'r [CompiledMemberRule],
    extractor: &dyn FactExtractor,
) -> Vec<&'r CompiledMemberRule> {
    rules
        .iter()
        .filter(|rule| {
            let Some(captures) = first_from_match(&rule.from, &rule.from_not, &rule.probe.from)
            else {
                return true;
            };
            let sites = match &rule.probe.source {
                None => vec![Site {
                    subject: rule.subject,
                    name: rule.probe.name.clone(),
                    in_: rule.probe.in_.clone(),
                    declares: rule.probe.declares.or_else(|| {
                        rule.declares
                            .as_ref()
                            .and_then(|list| list.first().copied())
                    }),
                    kind: rule.probe.kind,
                    test: false,
                }],
                Some(source) => {
                    let facts = extractor.facts_of(&rule.probe.from, source);
                    let read = facts.member_sites.iter().map(Said::from);
                    return !read
                        .chain(facts.sites.iter().map(Said::from))
                        .filter(|site| site.name == rule.probe.name)
                        .any(|site| reports_site(rule, &captures, site));
                }
            };
            !sites
                .iter()
                .any(|site| reports_site(rule, &captures, site.into()))
        })
        .collect()
}

pub fn member_rules_selecting<'r>(
    rules: &'r [CompiledMemberRule],
    file: &str,
) -> Vec<(&'r CompiledMemberRule, Captures)> {
    rules
        .iter()
        .filter_map(|rule| {
            first_from_match(&rule.from, &rule.from_not, file).map(|captures| (rule, captures))
        })
        .collect()
}
