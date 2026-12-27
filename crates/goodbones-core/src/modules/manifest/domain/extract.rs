//! `extract`: how a text becomes the names that an entry judges (ADR 7). What is wrong with one is
//! said here, for the tree and for an end state alike.

use crate::kernel::facts::{MemberSubject, SiteKind};
use crate::kernel::text_regex::TextRegex;
use crate::modules::manifest::domain::filters::Filters;
use crate::modules::manifest::domain::glob::{Token, capture_named, tokens};
use crate::modules::manifest::domain::manifest::{
    ContentSpec, ExtractSpec, FindSpec, Globs, MembersSpec,
};
use crate::modules::manifest::domain::requires::content_regex;

/// A part of an `as`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Fixed(String),
    Group(String, Option<String>),
}

/// The `extract` of an entry with its filters lowered, or why the entry may not stand.
pub(crate) fn lower_extract(
    spec: &MembersSpec,
    filters: Filters<'_>,
) -> Result<Option<ExtractSpec>, String> {
    let is_of_literals = spec.subject == MemberSubject::Literals;
    let Some(extract) = &spec.extract else {
        if is_of_literals {
            return Err("is about `literals` and states no `extract`. A string is a text and no name: say with `extract` what names are in it.".to_owned());
        }
        return Ok(None);
    };
    if !is_of_literals {
        return Err("states `extract`, which finds names in a text, and its subject has names already. Leave `extract` out, or write `subject: literals`.".to_owned());
    }
    if spec.probe.is_none() {
        return Err("states `extract` and no `probe`. No text can be made from a regex, so show one that the rule reports: a `source`, and the `name` found in it.".to_owned());
    }
    let is_of_code = |kinds: &Vec<SiteKind>| kinds.iter().all(|one| *one == SiteKind::Code);
    if spec.in_.is_some() && spec.kinds.as_ref().is_some_and(is_of_code) {
        return Err("states `in`, which names the attribute that holds a string, and its `kinds` is `code` alone: none of those is in one, so it would report nothing. Leave `in` out.".to_owned());
    }
    if let Some(when) = &extract.when {
        compiled(when, "when", &[], false)?;
    }
    for one in extract.drop.iter().flatten() {
        compiled(one, "drop", &[], true)?;
    }
    let (find, name) = found(&extract.find, "find", filters)?;
    let known = match &extract.known {
        Some(known) => Some(found(known, "known", filters)?.0),
        None => None,
    };
    if let Some(refusal) = no_such_name(spec, &extract.find.as_, &name) {
        return Err(refusal);
    }
    Ok(Some(ExtractSpec {
        when: extract.when.clone(),
        drop: extract.drop.clone(),
        find,
        known,
    }))
}

/// One regex of an `extract`, whose groups are all in `used`.
fn compiled(
    regex: &ContentSpec,
    field: &str,
    used: &[&str],
    must_take_text: bool,
) -> Result<TextRegex, String> {
    let compiled = content_regex(regex)
        .map_err(|error| format!("states a `{field}` that does not compile: {error}."))?;
    if must_take_text && compiled.is_match("") {
        return Err(format!(
            "states a `{field}` that takes no text at all, so it matches everywhere: {compiled}. Ask for some text."
        ));
    }
    if let Some(idle) = compiled.groups().find(|one| !used.contains(one)) {
        let instead = match field {
            "when" | "drop" => "nothing reads a group there",
            "find" => "neither `as` nor `unless` names it",
            _ => "`as` does not name it",
        };
        return Err(format!(
            "states a `{field}` with a group `{idle}`, and {instead}. Write `(?:…)` for a group that has no use."
        ));
    }
    Ok(compiled)
}

/// A `find` or a `known` with the filters of its `as` lowered, and the parts of that.
fn found(
    spec: &FindSpec,
    field: &str,
    filters: Filters<'_>,
) -> Result<(FindSpec, Vec<Part>), String> {
    let parts = parts_of(&spec.as_)
        .map_err(|refusal| format!("states `{}` as the name in `{field}`, {refusal}", spec.as_))?;
    let mut used: Vec<&str> = parts
        .iter()
        .filter_map(|one| match one {
            Part::Group(name, _) => Some(name.as_str()),
            Part::Fixed(_) => None,
        })
        .collect();
    used.extend(spec.unless.iter().flatten().map(String::as_str));
    let regex = compiled(&spec.regex, field, &used, true)?;
    if let Some(missing) = used
        .iter()
        .find(|one| !regex.groups().any(|has| has == **one))
    {
        return Err(format!(
            "names the group `{missing}` in `{field}`, whose regex has none: write it there as `(?<{missing}>…)`."
        ));
    }
    let mut lowered = String::new();
    for part in &parts {
        match part {
            Part::Fixed(text) => lowered.push_str(text),
            Part::Group(name, None) => lowered.extend(["{", name, "}"]),
            Part::Group(name, Some(filter)) => {
                let filter = filters.lowered(filter).map_err(|why| {
                    format!("states `{}` as the name in `{field}`: {why}.", spec.as_)
                })?;
                lowered.extend(["{", name, "|", &filter, "}"]);
            }
        }
    }
    let spec = FindSpec {
        as_: lowered,
        ..spec.clone()
    };
    Ok((spec, parts))
}

fn parts_of(template: &str) -> Result<Vec<Part>, String> {
    let stray = || {
        "where a brace is no `{group}`: a group is letters and digits, and begins with a letter."
            .to_owned()
    };
    if template.is_empty() {
        return Err("which is empty. Name what a match gives, as `{group}`.".to_owned());
    }
    let mut out = Vec::new();
    let mut rest = template;
    while let Some((before, from)) = rest.split_once('{') {
        let (inside, after) = from.split_once('}').ok_or_else(stray)?;
        let name = capture_named(inside).ok_or_else(stray)?;
        let filter = inside.split_once('|').map(|(_, filter)| filter.to_owned());
        if before.contains('}') {
            return Err(stray());
        }
        out.push(Part::Fixed(before.to_owned()));
        out.push(Part::Group(name, filter));
        rest = after;
    }
    if rest.contains('}') {
        return Err(stray());
    }
    out.push(Part::Fixed(rest.to_owned()));
    Ok(out)
}

/// Whether a match could give this name, by the text of `as` that stands around its groups.
fn may_be(name: &[Part], text: &str) -> bool {
    let mut fixed = name.iter().filter_map(|one| match one {
        Part::Fixed(text) => Some(text.as_str()),
        Part::Group(..) => None,
    });
    let first = fixed.next().unwrap_or_default();
    let Some(last) = fixed.next_back() else {
        return text == first;
    };
    let Some(mut rest) = text
        .strip_prefix(first)
        .and_then(|rest| rest.strip_suffix(last))
    else {
        return false;
    };
    for part in fixed {
        let Some((_, after)) = rest.split_once(part) else {
            return false;
        };
        rest = after;
    }
    true
}

/// A pattern that is one name, and none that a match gives.
fn no_such_name(spec: &MembersSpec, template: &str, name: &[Part]) -> Option<String> {
    let stated = [
        ("match", &spec.match_),
        ("matchNot", &spec.match_not),
        ("allow", &spec.allow),
    ];
    stated.into_iter().find_map(|(field, globs)| {
        let mut globs = globs.iter().flat_map(Globs::list);
        let glob = globs.find(|glob| {
            let is_a_name = tokens(glob).iter().all(|one| match one {
                Token::Literal(_) => true,
                Token::Class(_)
                | Token::Capture(..)
                | Token::DoubleStar
                | Token::Star
                | Token::Question => false,
            });
            is_a_name && !may_be(name, glob)
        })?;
        Some(format!(
            "states \"{glob}\" in `{field}`, and `extract` gives no such name: each is written as `{template}`."
        ))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn lowered(patch: &Value) -> Result<Option<ExtractSpec>, String> {
        let mut spec = json!({
            "message": "m",
            "subject": "literals",
            "extract": { "find": { "regex": "@(?<who>[a-z]+)", "as": "@{who|upper}" } },
            "probe": { "source": "s", "name": "@A" },
        });
        for (key, value) in patch.as_object().unwrap() {
            if value.is_null() {
                spec.as_object_mut().unwrap().remove(key);
            } else {
                spec[key] = value.clone();
            }
        }
        let tables = serde_json::from_value(json!({ "team": { "a": "b" } })).unwrap();
        lower_extract(
            &serde_json::from_value(spec).unwrap(),
            Filters::of(Some(&tables)),
        )
    }

    fn refusal(patch: &Value) -> String {
        lowered(patch).unwrap_err()
    }

    fn of_find(find: &Value) -> Value {
        json!({ "extract": { "find": find } })
    }

    #[test]
    fn a_filter_is_held_whole() {
        let find = json!({ "regex": "(?<who>a)", "as": "{who|team}!" });
        let extract = lowered(&of_find(&find)).unwrap().unwrap();
        assert_eq!(extract.find.as_, "{who|a=b}!");
    }

    #[test]
    fn what_may_not_stand() {
        let good = json!({ "regex": "@(?<who>[a-z]+)", "as": "{who}" });
        for (patch, says) in [
            (json!({ "extract": null }), "states no `extract`"),
            (json!({ "subject": "calls" }), "has names already"),
            (json!({ "probe": null }), "no `probe`"),
            (json!({ "in": "x", "kinds": ["code"] }), "`code` alone"),
            (
                of_find(&json!({ "regex": "(", "as": "x" })),
                "does not compile",
            ),
            (
                of_find(&json!({ "regex": "a(?=b)", "as": "x" })),
                "does not compile",
            ),
            (
                of_find(&json!({ "regex": "a*", "as": "x" })),
                "matches everywhere",
            ),
            (of_find(&json!({ "regex": "a", "as": "" })), "is empty"),
            (
                of_find(&json!({ "regex": "a", "as": "{a" })),
                "is no `{group}`",
            ),
            (
                of_find(&json!({ "regex": "a", "as": "a}" })),
                "is no `{group}`",
            ),
            (of_find(&json!({ "regex": "a", "as": "{b}" })), "`(?<b>…)`"),
            (
                of_find(&json!({ "regex": "a", "as": "a", "unless": ["b"] })),
                "`(?<b>…)`",
            ),
            (
                of_find(&json!({ "regex": "(?<a>a)", "as": "{a|teem}" })),
                "`teem` is no filter",
            ),
            (
                of_find(&json!({ "regex": "(?<a>a)(?<b>b)", "as": "{a}" })),
                "neither `as` nor `unless`",
            ),
            (
                json!({ "extract": { "find": good, "when": { "regex": "(?<a>a)" } } }),
                "nothing reads a group there",
            ),
            (
                json!({ "extract": { "find": good, "drop": [{ "regex": "b?" }] } }),
                "matches everywhere",
            ),
            (
                json!({ "extract": { "find": good, "known": { "regex": "(?<a>b)", "as": "b" } } }),
                "`as` does not name it",
            ),
            (json!({ "allow": ["@A", "B"] }), "\"B\" in `allow`"),
            (json!({ "match": "a@" }), "\"a@\" in `match`"),
        ] {
            let said = refusal(&patch);
            assert!(said.contains(says), "{patch}: {said}");
        }
    }

    #[test]
    fn a_name_is_held_to_the_text_around_the_groups() {
        let parts = parts_of("{a}.{b}!").unwrap();
        for (text, expected) in [("x.y!", true), (".!", true), ("x!", false), ("x.y", false)] {
            assert_eq!(may_be(&parts, text), expected, "{text}");
        }
        assert!(may_be(&parts_of("x").unwrap(), "x"));
        assert!(!may_be(&parts_of("x").unwrap(), "xx"));
        // The two ends may not share a character.
        assert!(!may_be(&parts_of(".{a}.").unwrap(), "."));
        assert!(lowered(&json!({ "allow": ["*", "{x}", "@[AB]"] })).is_ok());
    }
}
