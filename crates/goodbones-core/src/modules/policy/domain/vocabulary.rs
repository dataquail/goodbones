//! What a rule names that a language it reaches cannot say (ADR 3, ADR 7). Such a rule would pass
//! whatever the file holds, so it is refused.

use crate::kernel::facts::{DeclarationKind, ItemKind, ItemVisibility, MemberSubject, SiteKind};
use crate::modules::manifest::domain::rules::{ImportRule, MemberRule, SurfaceRule};
use crate::modules::manifest::domain::symbols::is_about_paths;
use crate::modules::policy::domain::members::{CompiledMemberRule, Said, reports_site};
use crate::modules::policy::domain::patterns::first_from_match;
use crate::ports::Language;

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

/// The patterns of an `imports.deny` that are about a path below a name, where this language's imports
/// name none.
pub fn symbol_paths_refused(language: &dyn Language, rule: &ImportRule) -> Vec<KindRefusal> {
    if language.vocabulary().paths {
        return Vec::new();
    }
    let field = if rule.symbols.is_some() {
        "symbols"
    } else {
        "symbolsNot"
    };
    let written = rule.symbols_written.iter();
    written
        .filter(|one| is_about_paths(one))
        .map(|one| KindRefusal {
            rule: rule.place.as_ref().unwrap_or(&rule.name).clone(),
            field: field.to_owned(),
            kind: one.clone(),
            language: language.id().to_owned(),
            because: Some(
                "its imports name one name of a module, and no path below it and no glob"
                    .to_owned(),
            ),
        })
        .collect()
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
