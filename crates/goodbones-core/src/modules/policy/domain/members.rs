//! The `members` family, compiled. Evaluation over a walked tree is #166's.

use crate::kernel::errors::PatternInvalid;
use crate::kernel::facts::{DeclarationKind, MemberSite, MemberSubject};
use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::rules::{MemberProbe, MemberRule};
use crate::modules::policy::domain::patterns::{any_matches, compile_patterns, first_from_match};
use crate::ports::FactExtractor;

#[derive(Debug, Clone)]
pub struct CompiledMemberRule {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    /// The tree node that states it over its own files.
    pub node: Option<String>,
    pub message: String,
    pub from: Vec<JsRegex>,
    pub from_not: Vec<JsRegex>,
    pub subject: MemberSubject,
    pub in_: Vec<JsRegex>,
    pub declares: Option<Vec<DeclarationKind>>,
    pub match_: Vec<JsRegex>,
    pub match_not: Vec<JsRegex>,
    pub allow: Vec<JsRegex>,
    pub probe: MemberProbe,
}

pub fn compile_member_rule(rule: &MemberRule) -> Result<CompiledMemberRule, PatternInvalid> {
    Ok(CompiledMemberRule {
        name: rule.name.clone(),
        place: rule.place.clone().unwrap_or_else(|| rule.name.clone()),
        node: rule.node.clone(),
        message: rule.message.clone(),
        from: compile_patterns(&rule.name, "from", Some(&rule.from))?,
        from_not: compile_patterns(&rule.name, "fromNot", rule.from_not.as_ref())?,
        subject: rule.subject,
        in_: compile_patterns(&rule.name, "in", rule.in_.as_ref())?,
        declares: rule.declares.clone(),
        match_: compile_patterns(&rule.name, "match", rule.match_.as_ref())?,
        match_not: compile_patterns(&rule.name, "matchNot", rule.match_not.as_ref())?,
        allow: compile_patterns(&rule.name, "allow", rule.allow.as_ref())?,
        probe: rule.probe.clone(),
    })
}

pub fn compile_member_rules(
    rules: &[MemberRule],
) -> Result<Vec<CompiledMemberRule>, PatternInvalid> {
    rules.iter().map(compile_member_rule).collect()
}

pub fn governs(rule: &CompiledMemberRule, site: &MemberSite) -> bool {
    if rule.subject != site.subject {
        return false;
    }
    if !rule.in_.is_empty()
        && !site
            .in_
            .as_ref()
            .is_some_and(|inside| any_matches(&rule.in_, inside))
    {
        return false;
    }
    if let Some(declares) = &rule.declares
        && !site.declares.is_some_and(|kind| declares.contains(&kind))
    {
        return false;
    }
    if !rule.match_.is_empty() && !any_matches(&rule.match_, &site.name) {
        return false;
    }
    rule.match_not.is_empty() || !any_matches(&rule.match_not, &site.name)
}

/// Whether the rule reports this site.
pub fn reports_site(rule: &CompiledMemberRule, site: &MemberSite) -> bool {
    governs(rule, site) && !any_matches(&rule.allow, &site.name)
}

pub fn member_rules_failing_their_probe<'r>(
    rules: &'r [CompiledMemberRule],
    extractor: &dyn FactExtractor,
) -> Vec<&'r CompiledMemberRule> {
    rules
        .iter()
        .filter(|rule| {
            if first_from_match(&rule.from, &rule.from_not, &rule.probe.from).is_none() {
                return true;
            }
            let sites = match &rule.probe.source {
                None => vec![MemberSite {
                    file: rule.probe.from.clone(),
                    subject: rule.subject,
                    name: rule.probe.name.clone(),
                    in_: rule.probe.in_.clone(),
                    declares: rule.probe.declares.or_else(|| {
                        rule.declares
                            .as_ref()
                            .and_then(|list| list.first().copied())
                    }),
                }],
                Some(source) => extractor
                    .facts_of(&rule.probe.from, source)
                    .member_sites
                    .into_iter()
                    .filter(|site| site.name == rule.probe.name)
                    .collect(),
            };
            !sites.iter().any(|site| reports_site(rule, site))
        })
        .collect()
}

pub fn member_rules_selecting<'r>(
    rules: &'r [CompiledMemberRule],
    file: &str,
) -> Vec<&'r CompiledMemberRule> {
    rules
        .iter()
        .filter(|rule| first_from_match(&rule.from, &rule.from_not, file).is_some())
        .collect()
}
