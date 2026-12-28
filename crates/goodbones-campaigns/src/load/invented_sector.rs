//! Whether the entries of an end state can judge some sector, said by the manifest alone: a sector is
//! invented after the campaign's perimeter, as a probe is after a glob. What stands in the repository, or
//! under the roots of a run, has no say.

use std::cell::RefCell;
use std::collections::HashSet;

use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::value::Value;
use goodbones_core::modules::manifest::domain::filters::Filters;
use goodbones_core::modules::manifest::domain::glob::{
    CaptureIndex, excepting, expand_aliases_as_text,
};
use goodbones_core::modules::manifest::domain::probe::{path_taken, paths_made, probe_path_of};
use goodbones_core::modules::manifest::domain::rules::Unshown;
use indexmap::IndexMap;

use crate::kernel::value::{field, globs_of, has};
use crate::modules::manifest::domain::lower::{LowerContext, lower_end_state};

/// What a sector is left out by: the `except`s of the entries, but for those written from the sector itself.
struct Excepts {
    globs: Vec<String>,
    /// Each as a pattern, with a path for each way that it may go on beneath a root.
    patterns: Vec<(JsRegex, Vec<String>)>,
}

impl Excepts {
    fn of(tree: &Value, aliases: &IndexMap<String, String>) -> Self {
        let mut globs = Vec::new();
        gather(tree, "", &mut globs);
        globs.retain(|one| one != "~" && !one.starts_with("~/"));
        let globs: Vec<String> = globs
            .iter()
            .map(|one| expand_aliases_as_text(one, aliases))
            .collect();
        let patterns = globs.iter().filter_map(|glob| {
            // A capture is filled in the sector, and takes any name here.
            let mut open = String::new();
            let mut is_in_capture = false;
            for one in glob.chars() {
                match one {
                    '{' => {
                        is_in_capture = true;
                        open.push('*');
                    }
                    '}' => is_in_capture = false,
                    _ if is_in_capture => {}
                    _ => open.push(one),
                }
            }
            let source = excepting(&open, &CaptureIndex::new(), Filters::default()).ok()?;
            let parts: Vec<&str> = open.split('/').collect();
            let ends = (1..parts.len()).filter_map(|at| Some(parts.get(at..)?.join("/")));
            let mut ends: Vec<String> = ends.map(|one| probe_path_of(&one, "")).collect();
            ends.push("zz".to_owned());
            Some((JsRegex::new(&source).ok()?, ends))
        });
        let patterns = patterns.collect();
        Self { globs, patterns }
    }

    /// Which of them take what of a sector: two that are taken alike are proved alike.
    fn taking(&self, root: &str) -> Vec<bool> {
        let all = self.patterns.iter().flat_map(|(pattern, ends)| {
            let beneath = ends
                .iter()
                .map(move |end| pattern.test(&format!("{root}/{end}")));
            std::iter::once(pattern.test(root)).chain(beneath)
        });
        all.collect()
    }
}

/// Each glob under an `except`.
fn gather(value: &Value, key: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            for (key, one) in object.iter() {
                gather(one, key, out);
            }
        }
        Value::Array(items) => {
            for one in items {
                gather(one, key, out);
            }
        }
        Value::String(text) if key == "except" => out.push(text.clone()),
        Value::String(_) | Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// The likeliest paths of a glob.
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
fn roots_of(
    campaign: &Value,
    aliases: &IndexMap<String, String>,
    paths_of: &dyn Fn(&str) -> Vec<String>,
) -> Vec<String> {
    let globs_in = |value: Option<&Value>| -> Vec<String> {
        let globs = globs_of(value).into_iter();
        let globs = globs.map(|one| expand_aliases_as_text(&one, aliases));
        globs
            .map(|one| one.trim_end_matches('/').to_owned())
            .collect()
    };
    // Without a perimeter there is one sector, the whole scope, which no end state judges.
    let Some(perimeter) = field(campaign, "perimeter") else {
        return Vec::new();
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
    let mut seen = HashSet::new();
    roots.retain(|one| seen.insert(one.clone()));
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
    let excepts = Excepts::of(tree, context.aliases);
    let hints = excepts.globs.concat();
    let made = |glob: &str| {
        let mut taken = HashSet::new();
        let mut out = Vec::new();
        let _: Result<_, _> = paths_made(glob, &hints, &mut |path| {
            if taken.insert(excepts.taking(path)) {
                out.push(path.to_owned());
            }
            false
        });
        out
    };
    let mut left: Option<Vec<Unshown>> = None;
    let mut taken = HashSet::new();
    let likeliest = roots_of(campaign, context.aliases, &paths_of).into_iter();
    // Made only where none of those shows each entry.
    let more = std::iter::once_with(|| roots_of(campaign, context.aliases, &made)).flatten();
    for root in likeliest.chain(more) {
        let by = excepts.taking(&root);
        if taken.contains(&by) {
            continue;
        }
        let Ok(lowered) = lower_end_state(tree, &root, &[], context, context.aliases) else {
            continue;
        };
        taken.insert(by);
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
    use super::{Value, paths_of, roots_of};

    fn roots(campaign: &serde_json::Value) -> Vec<String> {
        let aliases = [("~".to_owned(), "src".to_owned())].into();
        roots_of(&Value::from_serde(campaign), &aliases, &paths_of)
    }

    #[test]
    fn a_glob_names_the_sectors() {
        let listed = serde_json::json!({ "perimeter": { "glob": ["~/a/", "src/b"] } });
        assert_eq!(roots(&listed), ["src/a", "src/b"]);
        let any = roots(&serde_json::json!({ "perimeter": { "glob": "~/*/" } }));
        assert_eq!(
            any.get(..4).unwrap(),
            ["src/zz", "src/yy", "src/Qz", "src/5"]
        );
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
        assert!(roots(&serde_json::json!({ "scope": "src/**" })).is_empty());
    }
}
