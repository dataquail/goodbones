//! What a rule names that a language it reaches cannot say (ADR 3, ADR 7). Such a rule would pass
//! whatever the file holds, so it is refused.

use crate::kernel::facts::{
    BindingKind, DeclarationKind, ItemKind, ItemVisibility, MemberSubject, SiteKind,
};
use crate::modules::manifest::domain::probe::may_take;
use crate::modules::manifest::domain::probe_names::is_built;
use crate::modules::manifest::domain::rules::{MemberRule, SurfaceRule};
use crate::modules::policy::domain::members::{CompiledMemberRule, Said, reports_site};
use crate::modules::policy::domain::patterns::first_from_match;
use crate::ports::{Language, NameOf};

/// A kind a rule names that a language it is routed to cannot produce (ADR 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindRefusal {
    pub rule: String,
    /// The field that names the kind, as the manifest writes it (`kinds`, `probe.sites[0].declares`).
    pub field: String,
    pub kind: String,
    pub language: String,
    /// What the language says otherwise, where the kind alone does not tell.
    pub because: Option<String>,
}

/// The one sentence every kind refusal, the core's and every extension's, is merged into.
pub fn kind_refusal_sentence(refusals: &[KindRefusal]) -> String {
    let listed: Vec<String> = refusals
        .iter()
        .map(|one| {
            let because = one
                .because
                .as_ref()
                .map_or_else(String::new, |why| format!(": {why}"));
            format!(
                "{} ({} \"{}\", {}{because})",
                one.rule, one.field, one.kind, one.language
            )
        })
        .collect();
    format!(
        "these rules name a kind a language they reach cannot produce: {}. Drop the kind, or narrow the rule to files of a language that produces it.",
        listed.join(", ")
    )
}

/// The subject of a `members` rule, where this language does not have it, or else the `kinds` that the
/// subject does not have in it.
pub(crate) fn member_words_refused(language: &dyn Language, rule: &MemberRule) -> Vec<KindRefusal> {
    let vocabulary = language.vocabulary();
    let mut subjects = vocabulary.subjects.iter();
    let Some((_, told)) = subjects.find(|(subject, _)| *subject == rule.subject) else {
        return vec![KindRefusal {
            rule: rule.place.as_ref().unwrap_or(&rule.name).clone(),
            field: "subject".to_owned(),
            kind: rule.subject.as_str().to_owned(),
            language: language.id().to_owned(),
            because: Some("its files have no such subject".to_owned()),
        }];
    };
    let named = rule.kinds.iter().flatten();
    let unknown: Vec<KindRefusal> = named
        .filter(|kind| !told.contains(kind))
        .map(|kind| KindRefusal {
            rule: rule.place.as_ref().unwrap_or(&rule.name).clone(),
            field: "kinds".to_owned(),
            kind: kind.as_str().to_owned(),
            language: language.id().to_owned(),
            because: (!told.is_empty()).then(|| {
                let told: Vec<&str> = told.iter().map(|one| one.as_str()).collect();
                format!(
                    "`{}` has the kinds {}",
                    rule.subject.as_str(),
                    told.join(", ")
                )
            }),
        })
        .collect();
    if unknown.is_empty() {
        return pair_refused(language, rule).into_iter().collect();
    }
    unknown
}

/// A rule whose `kinds` nothing that it `declares` can hold, as a field of a trait.
fn pair_refused(language: &dyn Language, rule: &MemberRule) -> Option<KindRefusal> {
    let holders = language.vocabulary().holders;
    let (kinds, declares) = (rule.kinds.as_ref()?, rule.declares.as_ref()?);
    let held = |one: &DeclarationKind| -> &[SiteKind] {
        let mut all = holders.iter();
        all.find(|(holder, _)| holder == one)
            .map_or(&[], |(_, held)| held)
    };
    let is_possible = holders.is_empty()
        || declares
            .iter()
            .any(|one| held(one).iter().any(|kind| kinds.contains(kind)));
    if is_possible {
        return None;
    }
    let holds: Vec<String> = declares
        .iter()
        .map(|one| {
            let held: Vec<&str> = held(one).iter().map(|kind| kind.as_str()).collect();
            let held = if held.is_empty() {
                "nothing".to_owned()
            } else {
                held.join(", ")
            };
            format!("`{}` holds {held}", one.as_str())
        })
        .collect();
    let kinds: Vec<&str> = kinds.iter().map(|one| one.as_str()).collect();
    Some(KindRefusal {
        rule: rule.place.as_ref().unwrap_or(&rule.name).clone(),
        field: "kinds".to_owned(),
        kind: kinds.join(", "),
        language: language.id().to_owned(),
        because: Some(holds.join(", ")),
    })
}

/// A rule about `keywords`, or about what macros are handed, that reports nothing whatever is written there.
pub(crate) fn words_refused(
    language: &dyn Language,
    rule: &CompiledMemberRule,
    file: &str,
) -> Option<KindRefusal> {
    if rule.subject == MemberSubject::Cfg {
        return handed_refused(language, rule, file);
    }
    let keywords = language.vocabulary().keywords;
    if rule.subject != MemberSubject::Keywords || keywords.is_empty() {
        return None;
    }
    let captures = first_from_match(&rule.from, &rule.from_not, file)?;
    let reports = |name: &str, kind: SiteKind| {
        let site = Said {
            subject: rule.subject,
            name,
            in_: None,
            declares: None,
            kind: Some(kind),
            test: false,
        };
        reports_site(rule, &captures, site)
    };
    let is_live = keywords
        .iter()
        .any(|(name, kinds)| kinds.iter().any(|kind| reports(name, *kind)));
    (!is_live).then(|| {
        let has: Vec<String> = keywords
            .iter()
            .map(|(name, kinds)| {
                let kinds: Vec<&str> = kinds.iter().map(|one| one.as_str()).collect();
                format!("`{name}` ({})", kinds.join(", "))
            })
            .collect();
        KindRefusal {
            rule: rule.place.clone(),
            field: "subject".to_owned(),
            kind: rule.subject.as_str().to_owned(),
            language: language.id().to_owned(),
            because: Some(format!(
                "with its `match`, `allow` and `kinds` the rule is about no keyword there is, which are {}",
                has.join(" and ")
            )),
        }
    })
}

/// A rule about nothing but the names that a macro is handed, and about none that the pack looks for.
fn handed_refused(
    language: &dyn Language,
    rule: &CompiledMemberRule,
    file: &str,
) -> Option<KindRefusal> {
    let names = language.vocabulary().handed_to_macros;
    let is_of_macros = rule
        .kinds
        .as_ref()
        .is_some_and(|kinds| kinds.iter().all(|one| *one == SiteKind::Macro));
    if !is_of_macros || names.is_empty() {
        return None;
    }
    let captures = first_from_match(&rule.from, &rule.from_not, file)?;
    let is_live = names.iter().any(|name| {
        let site = Said {
            subject: rule.subject,
            name,
            in_: None,
            declares: None,
            kind: Some(SiteKind::Macro),
            test: false,
        };
        reports_site(rule, &captures, site)
    });
    (!is_live).then(|| KindRefusal {
        rule: rule.place.clone(),
        field: "kinds".to_owned(),
        kind: SiteKind::Macro.as_str().to_owned(),
        language: language.id().to_owned(),
        because: Some(format!(
            "with its `match` and `allow` the rule is about no name that is looked for in the arguments of a macro, which are {}. Leave `kinds` out for a `cfg` anywhere",
            names.join(", ")
        )),
    })
}

/// What a rule is proved with that the manifest's author did not write, by its field.
type Proving<'r> = Vec<(&'static str, NameOf, &'r str)>;

/// The names that the globs of a `members` rule were found to take. One with `kinds` is held to the
/// names of those where it is lowered. Of calls [`calls_refused`] asks more.
pub(crate) fn names_of_member(rule: &MemberRule) -> Proving<'_> {
    if rule.probe.source.is_some() || rule.subject != MemberSubject::Members {
        return Vec::new();
    }
    let is_held = rule.match_.is_some() && rule.kinds.is_none();
    let name = is_held.then_some(("match", NameOf::Member, rule.probe.name.as_str()));
    let holder = rule.probe.in_.as_deref();
    let holder = holder.map(|one| ("in", NameOf::Holder, one));
    name.into_iter().chain(holder).collect()
}

/// A rule over calls whose `match` takes no name that a call has in any language of the manifest. A file
/// of another language may come, or be outside the roots of this run, so those that the rule `reached`
/// refuse it alone only for what they always did: a pattern without a `*` at its end, and without `kinds`
/// (ADR 7).
pub(crate) fn calls_refused(
    routed: &[&dyn Language],
    reached: &[&dyn Language],
    place: &str,
    rule: &MemberRule,
) -> Option<KindRefusal> {
    let is_proved = rule.probe.source.is_some();
    if rule.subject != MemberSubject::Calls || is_proved || rule.match_written.is_empty() {
        return None;
    }
    // Where none has the `kinds`, that is what is wrong, and it is refused for it.
    let mut routed = routed.to_vec();
    routed.retain(|one| has_kinds(*one, rule));
    if routed.is_empty() {
        return None;
    }
    let is_dead = |languages: &[&dyn Language]| {
        let mut globs = rule.match_written.iter();
        !globs.any(|glob| may_call(languages, rule, glob))
    };
    let name = rule.probe.name.as_str();
    let is_closed = rule.kinds.is_none() && !is_built(name);
    let has_it = |one: &&dyn Language| one.may_name(NameOf::Call, name);
    let languages = if is_dead(&routed) {
        routed.as_slice()
    } else if is_closed && !reached.iter().any(has_it) && is_dead(reached) {
        reached
    } else {
        return None;
    };
    let meant = rule.match_written.iter().map(|glob| call_meant(glob));
    let mut meant =
        meant.filter(|one| !one.chars().all(|one| one == '*') && may_call(languages, rule, one));
    let write = meant
        .next()
        .map_or_else(String::new, |one| format!(". Write `{one}`"));
    let ids: Vec<&str> = languages.iter().map(|one| one.id()).collect();
    Some(KindRefusal {
        rule: place.to_owned(),
        field: "match".to_owned(),
        kind: rule.match_written.join("\", \""),
        language: ids.join(" and "),
        because: Some(format!(
            "no call has such a name, so the rule could never report: one goes by its last name alone{write}"
        )),
    })
}

/// Whether the calls of a language have one of the kinds that a rule states, if it states any.
fn has_kinds(language: &dyn Language, rule: &MemberRule) -> bool {
    let Some(kinds) = &rule.kinds else {
        return true;
    };
    kinds.iter().any(|kind| has_kind(language, *kind))
}

fn has_kind(language: &dyn Language, kind: SiteKind) -> bool {
    let mut told = language.vocabulary().subjects.iter();
    told.any(|(subject, kinds)| *subject == MemberSubject::Calls && kinds.contains(&kind))
}

/// Whether a glob takes a name that a call of the rule's `kinds` has in one of the languages.
fn may_call(languages: &[&dyn Language], rule: &MemberRule, glob: &str) -> bool {
    languages.iter().any(|language| {
        let is_of_a_kind = |name: &str| {
            let is_macro = name.ends_with('!');
            let is_one = |kind: &SiteKind| {
                (*kind == SiteKind::Macro) == is_macro && has_kind(*language, *kind)
            };
            let kinds = rule.kinds.as_ref();
            kinds.is_none_or(|all| all.iter().any(is_one))
        };
        may_take(
            glob,
            &|name| language.may_name(NameOf::Call, name),
            &is_of_a_kind,
        )
    })
}

/// The name in what was written as a call is: `unwrap` of `Option::unwrap()` and of `**/unwrap`.
fn call_meant(glob: &str) -> &str {
    let called = glob.split('(').next().unwrap_or(glob).trim();
    let last = called.rsplit(['/', ':', '.']).next().unwrap_or(called);
    let last = last.strip_prefix("r#").unwrap_or(last);
    last.strip_prefix('#').unwrap_or(last)
}

/// The same of a `surface` rule over the exports.
pub(crate) fn names_of_export(rule: &SurfaceRule) -> Proving<'_> {
    if rule.match_.is_none() || rule.convention.is_some() || rule.about.is_some() {
        return Vec::new();
    }
    let site = rule.probe.sites.iter().flatten().next();
    let site = site.filter(|one| one.kind == BindingKind::Named);
    site.map(|one| ("match", NameOf::Export, one.name.as_str()))
        .into_iter()
        .collect()
}

/// A name that none of the languages may have, so that the rule could never report.
pub(crate) fn names_refused(
    languages: &[&dyn Language],
    place: &str,
    names: &Proving<'_>,
) -> Vec<KindRefusal> {
    let may = |of: NameOf, name: &str| languages.iter().any(|one| one.may_name(of, name));
    let is_dead = |of: NameOf, name: &str| !is_built(name) && !may(of, name);
    let dead = names.iter().filter(|(_, of, name)| is_dead(*of, name));
    dead.map(|(field, of, name)| {
        let what = match of {
            NameOf::Member => "member",
            NameOf::Call => "call",
            NameOf::Export => "export",
            NameOf::Holder => "declaration",
        };
        let last = name.rsplit('/').next().filter(|one| may(*of, one));
        let write = last.map_or_else(String::new, |one| format!(". Write `{one}`"));
        let ids: Vec<&str> = languages.iter().map(|one| one.id()).collect();
        KindRefusal {
            rule: place.to_owned(),
            field: (*field).to_owned(),
            kind: (*name).to_owned(),
            language: ids.join(" and "),
            because: Some(format!("no {what} has such a name{write}")),
        }
    })
    .collect()
}

/// The `items`, `itemsNot` and `visibility` of a `surface` rule that this language does not have, or
/// that no item it speaks of can have.
pub(crate) fn surface_words_refused(
    language: &dyn Language,
    rule: &SurfaceRule,
) -> Vec<KindRefusal> {
    let has = language.vocabulary().items;
    let refusal = |field: &str, kind: &str, because: Option<String>| KindRefusal {
        rule: rule.place.as_ref().unwrap_or(&rule.name).clone(),
        field: field.to_owned(),
        kind: kind.to_owned(),
        language: language.id().to_owned(),
        because,
    };
    let mut out = Vec::new();
    for (field, listed) in [("items", &rule.items), ("itemsNot", &rule.items_not)] {
        for kind in listed.iter().flatten() {
            if !has.iter().any(|(one, _)| one == kind) {
                out.push(refusal(field, kind.as_str(), None));
            }
        }
    }
    let Some(wanted) = &rule.visibility else {
        return out;
    };
    if !out.is_empty() {
        return out;
    }
    let about = rule.about.as_deref().unwrap_or_default();
    let spoken: Vec<&(ItemKind, &[ItemVisibility])> = has
        .iter()
        .filter(|(kind, _)| about.contains(kind))
        .collect();
    if spoken
        .iter()
        .any(|(_, may)| may.iter().any(|one| wanted.contains(one)))
    {
        return out;
    }
    let because = (!spoken.is_empty()).then(|| {
        let named: Vec<String> = spoken
            .iter()
            .map(|(kind, _)| format!("`{}`", kind.as_str()))
            .collect();
        if spoken.iter().all(|(_, may)| may.is_empty()) {
            format!("{} has no visibility", named.join(", "))
        } else {
            format!("{} is never so", named.join(", "))
        }
    });
    out.extend(
        wanted
            .iter()
            .map(|one| refusal("visibility", one.as_str(), because.clone())),
    );
    out
}
