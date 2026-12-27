//! Whether the entries of an end state can judge some sector, said by the manifest alone: a sector is
//! invented after the campaign's perimeter, as a probe is after a glob. What stands in the repository, or
//! under the roots of a run, has no say.

use std::cell::RefCell;

use goodbones_core::kernel::value::Value;
use goodbones_core::modules::manifest::domain::glob::expand_aliases_as_text;
use goodbones_core::modules::manifest::domain::probe::path_taken;
use goodbones_core::modules::manifest::domain::rules::Unshown;
use indexmap::IndexMap;

use crate::kernel::value::{field, globs_of, has};
use crate::modules::manifest::domain::lower::{LowerContext, lower_end_state};

/// The paths a glob is tried with.
fn paths_of(glob: &str) -> Vec<String> {
    let tried = RefCell::new(Vec::new());
    // A class that does not compile fills nothing, and is refused where the perimeter is compiled.
    let _: Result<_, _> = path_taken(glob, &|path| {
        tried.borrow_mut().push(path.to_owned());
        false
    });
    tried.into_inner()
}

fn folder_of(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(folder, _)| folder)
}

/// Roots that a sector of the campaign could have. A `glob` names them; of the other perimeters it is
/// known that a sector's files are in the scope, and of a project that it may be a folder above them.
fn roots_of(campaign: &Value, aliases: &IndexMap<String, String>) -> Vec<String> {
    let globs_in = |value: Option<&Value>| -> Vec<String> {
        let globs = globs_of(value).into_iter();
        let globs = globs.map(|one| expand_aliases_as_text(&one, aliases));
        globs
            .map(|one| one.trim_end_matches('/').to_owned())
            .collect()
    };
    let Some(perimeter) = field(campaign, "perimeter") else {
        return vec![String::new()];
    };
    let mut roots = Vec::new();
    if has(perimeter, "glob") {
        roots.extend(
            globs_in(field(perimeter, "glob"))
                .iter()
                .flat_map(|one| paths_of(one)),
        );
    } else {
        let scope = field(campaign, "scope");
        let scope = scope.map(|one| field(one, "path").unwrap_or(one));
        let globs = scope.map_or_else(|| vec!["**".to_owned()], |one| globs_in(Some(one)));
        let is_project = matches!(perimeter, Value::String(kind) if kind != "file");
        for glob in globs {
            let fixed = glob.split(['*', '?', '[']).next().unwrap_or_default();
            let fixed = folder_of(fixed).unwrap_or_default();
            for path in paths_of(&glob) {
                if glob.ends_with("**") {
                    roots.push(path.clone());
                }
                let mut above = folder_of(&path).unwrap_or_default();
                roots.push(above.to_owned());
                while is_project && above.len() > fixed.len() {
                    above = folder_of(above).unwrap_or_default();
                    roots.push(above.to_owned());
                }
            }
        }
    }
    let mut seen = Vec::new();
    roots.retain(|one| {
        let is_new = !seen.contains(one);
        if is_new {
            seen.push(one.clone());
        }
        is_new
    });
    roots
}

/// An unshown part of an entry, by a name that it has in every sector: a rule's begins with the root's.
fn part_of(one: &Unshown) -> (&str, Option<usize>) {
    let place = one.rule.split_once('/').map_or(&*one.rule, |(_, at)| at);
    (place, one.glob)
}

/// The entries of an end state whose `except` leaves nothing of any sector the campaign could have, as
/// sentences. A sector whose tree does not lower says nothing of the others.
pub(crate) fn excused_everywhere(
    campaign: &Value,
    tree: &Value,
    context: &LowerContext<'_>,
) -> Vec<String> {
    let mut left: Option<Vec<Unshown>> = None;
    for root in roots_of(campaign, context.aliases) {
        let Ok(lowered) = lower_end_state(tree, &root, &[], context, context.aliases) else {
            continue;
        };
        let mut unshown = left.unwrap_or_else(|| lowered.unshown.clone());
        unshown.retain(|one| {
            let mut here = lowered.unshown.iter();
            here.any(|other| part_of(other) == part_of(one))
        });
        if unshown.is_empty() {
            return Vec::new();
        }
        left = Some(unshown);
    }
    let mut sentences: Vec<String> = Vec::new();
    for one in left.unwrap_or_default() {
        let place = format!("/{}", part_of(&one).0);
        let sentence = one.sentence.replace(&one.rule, &place);
        if !sentences.contains(&sentence) {
            sentences.push(sentence);
        }
    }
    sentences
}

#[cfg(test)]
mod tests {
    use super::{Value, roots_of};

    fn roots(campaign: &serde_json::Value) -> Vec<String> {
        let aliases = [("~".to_owned(), "src".to_owned())].into();
        roots_of(&Value::from_serde(campaign), &aliases)
    }

    #[test]
    fn a_glob_names_the_sectors() {
        let listed = serde_json::json!({ "perimeter": { "glob": ["~/a/", "src/b"] } });
        assert_eq!(roots(&listed), ["src/a", "src/b"]);
        let any = roots(&serde_json::json!({ "perimeter": { "glob": "~/*/" } }));
        assert_eq!(any, ["src/zz", "src/yy", "src/Qz", "src/5"]);
    }

    #[test]
    fn the_scope_says_where_the_others_are() {
        let of = |perimeter: &str| {
            let scope = serde_json::json!({ "path": "libs/*/src/**" });
            roots(&serde_json::json!({ "perimeter": perimeter, "scope": scope }))
        };
        assert!(of("file").contains(&"libs/zz/src".to_owned()));
        assert!(!of("file").contains(&"libs/zz".to_owned()));
        assert!(of("nx").contains(&"libs/zz".to_owned()));
        assert_eq!(roots(&serde_json::json!({ "scope": "src/**" })), [""]);
    }
}
