//! The `members` family, compiled. Evaluation over a walked tree is #166's.

use std::borrow::Cow;

use crate::kernel::errors::PatternInvalid;
use crate::kernel::facts::{
    DeclarationKind, MemberSite, MemberSubject, Site, SiteKind, SourceFacts,
};
use crate::kernel::js_regex::JsRegex;
use crate::kernel::paths::normalize;
use crate::modules::manifest::domain::glob::CaptureIndex;
use crate::modules::manifest::domain::requires::fill_filtered;
use crate::modules::manifest::domain::rules::{Listing, MemberProbe, MemberRule, PatternList};
use crate::modules::policy::domain::extract::{CompiledExtract, compile_extract};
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
    /// The file that has to list each name, where the rule asks that of one.
    pub listed_in: Option<CompiledListing>,
    /// The names are found in the text of a site.
    pub extract: Option<CompiledExtract>,
    pub probe: MemberProbe,
}

/// What a type without a name goes by.
const NAMELESS: &str = "_";

/// Which file lists the names of a rule, and which of its names are the list.
#[derive(Debug, Clone)]
pub struct CompiledListing {
    file: String,
    captures: CaptureIndex,
    pub subject: MemberSubject,
    in_: Vec<Pattern>,
}

impl CompiledListing {
    /// The file that lists the names of one that the rule selects by these captures.
    pub fn file(&self, held: &[Option<String>]) -> String {
        let value = |name: &str| held.get(*self.captures.get(name)?).cloned().flatten();
        normalize(&fill_filtered(&self.file, &value))
    }

    /// Whether which file it is depends on the one that is judged.
    pub fn is_by_a_capture(&self) -> bool {
        !self.captures.is_empty()
    }

    /// Whether the ending of the file does, or a part of it. A value may hold a dot, so the ending is
    /// known only where one is written after the last capture, or that is a folder's.
    pub fn ends_by_a_capture(&self) -> bool {
        let after = self.file.rsplit_once('}').map(|(_, after)| after);
        after.is_some_and(|after| !after.contains(['.', '/']))
    }

    /// Whether a site of that file is of the list. A type without a name is none, nor is a `value`,
    /// since a listing states no `kinds`.
    pub fn takes(&self, held: &[Option<String>], site: Said<'_>) -> bool {
        self.subject == site.subject
            && !site.is_nameless()
            && !site.is_value()
            && (self.in_.is_empty()
                || site
                    .in_
                    .is_some_and(|inside| matches_any(&self.in_, held, inside)))
    }

    /// The patterns that `in` is, filled with the captures: with the file they tell one list from another.
    pub fn holders(&self, held: &[Option<String>]) -> Vec<String> {
        self.in_.iter().map(|one| one.filled(held)).collect()
    }
}

fn compile_listing(rule: &MemberRule, one: &Listing) -> Result<CompiledListing, PatternInvalid> {
    Ok(CompiledListing {
        file: one.file.clone(),
        captures: one.captures.clone(),
        subject: one.subject,
        in_: compile_filled(&rule.name, "listedIn.in", one.in_.as_ref())?,
    })
}

pub fn compile_member_rule(rule: &MemberRule) -> Result<CompiledMemberRule, PatternInvalid> {
    // Those of an entry with an `extract` are asked of names that may be long.
    let over_names = |field: &str, patterns: Option<&PatternList>| {
        let compiled = compile_filled(&rule.name, field, patterns)?;
        for one in compiled.iter().filter(|_| rule.extract.is_some()) {
            one.may_be_over_texts().map_err(|error| PatternInvalid {
                rule_name: rule.name.clone(),
                field: field.to_owned(),
                pattern: one.source().to_owned(),
                detail: error.to_string(),
            })?;
        }
        Ok(compiled)
    };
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
        match_: over_names("match", rule.match_.as_ref())?,
        match_not: over_names("matchNot", rule.match_not.as_ref())?,
        allow: over_names("allow", rule.allow.as_ref())?,
        listed_in: rule
            .listed_in
            .as_ref()
            .map(|one| compile_listing(rule, one))
            .transpose()?,
        extract: rule
            .extract
            .as_ref()
            .map(|one| compile_extract(&rule.name, one))
            .transpose()?,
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

impl Said<'_> {
    /// Whether it is a type that has no name, as a tuple. The `_` it goes by tells it from no other,
    /// so no list has it.
    pub fn is_nameless(&self) -> bool {
        self.subject == MemberSubject::Implementations && self.name == NAMELESS
    }

    /// Whether it is a function that is passed and not called, which is no call to a rule that does not
    /// list the kind.
    fn is_value(&self) -> bool {
        self.kind == Some(SiteKind::Value)
    }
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

/// The files that have to list the names of a file, each once.
pub fn lists_of(rules: &[CompiledMemberRule], file: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for rule in rules {
        let Some(listing) = &rule.listed_in else {
            continue;
        };
        if let Some(captures) = first_from_match(&rule.from, &rule.from_not, file) {
            let list = listing.file(&captures);
            if !out.contains(&list) {
                out.push(list);
            }
        }
    }
    out
}

/// Every name of a file, from both lists of its facts.
pub fn said_in(facts: &SourceFacts) -> impl Iterator<Item = Said<'_>> {
    let sites = facts.sites.iter().map(Said::from);
    facts.member_sites.iter().map(Said::from).chain(sites)
}

/// Whether the rule speaks of this site, in a file it selects by these captures, whatever its name.
fn is_about(rule: &CompiledMemberRule, captures: &[Option<String>], site: Said<'_>) -> bool {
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
    match &rule.kinds {
        Some(kinds) => site.kind.is_some_and(|kind| kinds.contains(&kind)),
        None => !site.is_value(),
    }
}

fn reports_name(rule: &CompiledMemberRule, captures: &[Option<String>], name: &str) -> bool {
    let is_of_text = rule.extract.is_some();
    let any = |patterns: &[Pattern]| {
        patterns.iter().any(|one| {
            if is_of_text {
                one.matches_text(captures, name)
            } else {
                one.matches(captures, name)
            }
        })
    };
    (rule.match_.is_empty() || any(&rule.match_)) && !any(&rule.match_not) && !any(&rule.allow)
}

/// The names of this site that the rule reports: its own, or those found in its text.
pub fn reported_names<'s>(
    rule: &CompiledMemberRule,
    captures: &[Option<String>],
    site: Said<'s>,
) -> Vec<Cow<'s, str>> {
    if !is_about(rule, captures, site) {
        return Vec::new();
    }
    let names = match &rule.extract {
        None => vec![Cow::Borrowed(site.name)],
        Some(extract) => {
            let names = extract.names_in(site.name).into_iter();
            names.map(Cow::Owned).collect()
        }
    };
    let mut names = names;
    names.retain(|name| reports_name(rule, captures, name));
    names
}

/// Whether the rule reports this site, of one that has a list if that does not name it.
pub fn reports_site(
    rule: &CompiledMemberRule,
    captures: &[Option<String>],
    site: Said<'_>,
) -> bool {
    !reported_names(rule, captures, site).is_empty()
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
            // Its list is empty, unless it is the file of the probe.
            let listing = rule.listed_in.as_ref();
            let listing = listing.filter(|one| one.file(&captures) == rule.probe.from);
            let is_listed = |site: Said<'_>, name: &str, all: &[Said<'_>]| {
                listing.is_some_and(|list| {
                    let mut all = all.iter();
                    !site.is_nameless()
                        && all.any(|one| list.takes(&captures, *one) && one.name == name)
                })
            };
            match &rule.probe.source {
                None => {
                    let site = Site {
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
                    };
                    let site = Said::from(&site);
                    !reports_site(rule, &captures, site) || is_listed(site, site.name, &[site])
                }
                Some(source) => {
                    let facts = extractor.facts_of(&rule.probe.from, source);
                    let all: Vec<Said<'_>> = said_in(&facts).collect();
                    !all.iter().any(|site| {
                        let names = reported_names(rule, &captures, *site);
                        names.iter().any(|name| *name == rule.probe.name)
                            && !is_listed(*site, &rule.probe.name, &all)
                    })
                }
            }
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
