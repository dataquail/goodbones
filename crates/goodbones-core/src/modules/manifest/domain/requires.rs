//! What a file owes, lowered: a node's strings as one rule, and each entry as a rule of its own.
//! Also the templates both are written in, which are filled for a file when it is judged.

use indexmap::IndexMap;

use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::filters::{Filters, apply};
use crate::modules::manifest::domain::glob::{
    CaptureIndex, GlobError, GlobOptions, anchored, captures_in, excepting, expand_aliases,
    glob_to_regex_source, names_a_filter, no_filter_here, referring_source,
};
use crate::modules::manifest::domain::manifest::{
    Globs, ManifestNode, RequiresEntry, RequiresSpec,
};
use crate::modules::manifest::domain::pattern::{Captures, Pattern};
use crate::modules::manifest::domain::probe::{path_selected, probe_path_of};
use crate::modules::manifest::domain::rules::{PathProbe, PatternList, StructureParity, named};

/// The file's name without its last ending, in a template.
pub const BASE: &str = "base";
/// The file's folder, in the `paths` of an entry.
pub const DIR: &str = "dir";

/// A template with each `{name}` that `value` answers filled in, and any other as it is written.
pub fn fill(template: &str, value: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some((before, from)) = rest.split_once('{') {
        out.push_str(before);
        let filled = from
            .split_once('}')
            .and_then(|(name, after)| Some((value(name)?, after)));
        if let Some((text, after)) = filled {
            out.push_str(&text);
            rest = after;
        } else {
            out.push('{');
            rest = from;
        }
    }
    out.push_str(rest);
    out
}

/// A lowered template with each `{name}` that `value` answers filled in, through the filter it has.
pub fn fill_filtered(template: &str, value: &dyn Fn(&str) -> Option<String>) -> String {
    fill(template, &|written| match written.split_once('|') {
        Some((name, filter)) => Some(apply(filter, &value(name)?)),
        None => value(written),
    })
}

/// What a file holds of an entry's captures, by the groups of its first pattern: each pattern may
/// declare them in an order of its own, and an `except` refers to those of the first.
pub fn by_the_first(captures: &[CaptureIndex], at: usize, found: Captures) -> Captures {
    let (Some(first), Some(own)) = (captures.first(), captures.get(at)) else {
        return found;
    };
    if at == 0 {
        return found;
    }
    let size = first.values().max().map_or(0, |last| last + 1);
    let mut out: Captures = vec![None; size];
    for (name, group) in first {
        let value = own.get(name).and_then(|own| found.get(*own).cloned());
        if let (Some(slot), Some(value)) = (out.get_mut(*group), value) {
            *slot = value;
        }
    }
    out
}

/// A node that states `requires`, where the walk of the tree placed it.
pub struct RequiringNode<'n> {
    pub name: &'n str,
    pub is_folder: bool,
    pub glob: &'n str,
    pub source: &'n str,
    pub captures: &'n CaptureIndex,
    pub next_group: usize,
    pub aliases: &'n IndexMap<String, String>,
    pub filters: Filters<'n>,
    /// The endings of the files that are judged.
    pub endings: &'n [&'n str],
    /// A file of the node.
    pub probe: &'n str,
}

#[derive(Default)]
pub struct LoweredRequires {
    pub parity: Vec<StructureParity>,
    pub refusals: Vec<String>,
}

/// The files an entry is about: a pattern for each glob, with the captures of each.
struct Selected {
    globs: Vec<String>,
    sources: Vec<String>,
    captures: Vec<CaptureIndex>,
}

pub fn lower_requires(
    node: &ManifestNode,
    at: &RequiringNode<'_>,
) -> Result<LoweredRequires, GlobError> {
    let mut out = LoweredRequires::default();
    let list = node.requires.as_deref().unwrap_or_default();
    let siblings: Vec<String> = list
        .iter()
        .filter_map(|one| match one {
            RequiresSpec::Sibling(sibling) => Some(sibling.clone()),
            RequiresSpec::Entry(_) => None,
        })
        .collect();
    let exempt = node.requires_not.as_deref().unwrap_or_default();
    if !siblings.is_empty() {
        match at.siblings_refused(&siblings) {
            Some(refusal) => out.refusals.push(refusal),
            None => match at.lower_siblings(node, &siblings, exempt)? {
                Ok(rule) => out.parity.push(rule),
                Err(refusal) => out.refusals.push(format!("\"{}\" {refusal}", at.name)),
            },
        }
    } else if !exempt.is_empty() {
        out.refusals.push(format!(
            "\"{}\" states `requiresNot`, which is about the strings of `requires`, and it has none. Say `except` in the entry.",
            at.name
        ));
    }
    for (index, one) in list.iter().enumerate() {
        let RequiresSpec::Entry(entry) = one else {
            continue;
        };
        let place = format!("{}/requires-{index}", at.name);
        match at.lower_entry(entry, &place)? {
            Ok(rule) => out.parity.push(rule),
            Err(refusal) => out
                .refusals
                .push(format!("requires rule \"{place}\" {refusal}")),
        }
    }
    Ok(out)
}

impl RequiringNode<'_> {
    fn siblings_refused(&self, siblings: &[String]) -> Option<String> {
        if self.is_folder {
            return Some(format!(
                "\"{}\" is a folder, and a string in its `requires` is about no file: it would judge nothing. State it on a file key, or write an entry: {{ message, files, paths }}, whose `files` says which files owe it.",
                self.name
            ));
        }
        siblings.iter().find_map(|sibling| {
            if let Some(own) = filtered_placeholder(sibling) {
                return Some(format!("\"{}\" {own}", self.name));
            }
            let unknown = captures_in(sibling)
                .into_iter()
                .find(|one| one != BASE && !self.captures.contains_key(one))?;
            let hint = if unknown == DIR {
                " A string starts at the file's folder already."
            } else {
                ""
            };
            Some(format!(
                "\"{}\" requires \"{sibling}\", which names {{{unknown}}}, and no part of its path declares that.{hint}",
                self.name
            ))
        })
    }

    /// The strings: one rule, about the files of the key.
    fn lower_siblings(
        &self,
        node: &ManifestNode,
        siblings: &[String],
        exempt: &[String],
    ) -> Result<Result<StructureParity, String>, GlobError> {
        let siblings = match self.lowered_templates(siblings) {
            Ok(siblings) => siblings,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let mut file_not = Vec::new();
        for basename in exempt {
            file_not.push(if captures_in(basename).is_empty() {
                format!("/{}$", self.referring(basename, self.captures)?)
            } else {
                format!("^(?:.*/)?{}$", self.referring(basename, self.captures)?)
            });
        }
        let names_a_capture = siblings
            .iter()
            .flat_map(|one| captures_in(one))
            .any(|one| one != BASE);
        Ok(Ok(StructureParity {
            name: format!("{}/requires", self.name),
            place: None,
            message: node
                .message
                .clone()
                .unwrap_or_else(|| "This file needs its sibling.".to_owned()),
            probe: PathProbe {
                path: self.probe.to_owned(),
            },
            file: PatternList::One(anchored(self.source)),
            file_not: (!file_not.is_empty()).then_some(PatternList::Many(file_not)),
            requires: siblings,
            captures: if names_a_capture {
                vec![self.captures.clone()]
            } else {
                Vec::new()
            },
            from_root: false,
        }))
    }

    fn lower_entry(
        &self,
        entry: &RequiresEntry,
        place: &str,
    ) -> Result<Result<StructureParity, String>, GlobError> {
        let selected = match self.select(entry.files.as_ref())? {
            Ok(selected) => selected,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if let Some(refusal) = paths_refused(&entry.paths, &selected) {
            return Ok(Err(refusal));
        }
        let mut file_not = Vec::new();
        let mut names_a_capture = false;
        for glob in entry.except.as_ref().map_or_default(Globs::list) {
            let glob = expand_aliases(&glob, self.aliases);
            names_a_capture |= !captures_in(&glob).is_empty();
            // Each glob of `files` has to declare what it names, and the first says the groups.
            let sources = selected
                .captures
                .iter()
                .map(|captures| excepting(&glob, captures, self.filters))
                .collect::<Result<Vec<_>, _>>()?;
            file_not.extend(sources.into_iter().next());
        }
        let paths: Vec<String> = entry
            .paths
            .iter()
            .map(|one| expand_aliases(one, self.aliases))
            .collect();
        let paths = match self.lowered_templates(&paths) {
            Ok(paths) => paths,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let probe = self.probe_of(&selected, &file_not)?;
        names_a_capture |= paths
            .iter()
            .flat_map(|one| captures_in(one))
            .any(|one| one != BASE && one != DIR);
        let (name, place) = named(entry.id.as_ref(), place.to_owned());
        Ok(Ok(StructureParity {
            name,
            place,
            message: entry.message.clone(),
            probe: PathProbe { path: probe },
            file: PatternList::Many(selected.sources.iter().map(|one| anchored(one)).collect()),
            file_not: (!file_not.is_empty()).then_some(PatternList::Many(file_not)),
            requires: paths,
            captures: if names_a_capture {
                selected.captures
            } else {
                Vec::new()
            },
            from_root: true,
        }))
    }

    /// The files of the entry, or why it may not say them so.
    fn select(&self, files: Option<&Globs>) -> Result<Result<Selected, String>, GlobError> {
        let Some(files) = files else {
            if !self.is_folder && !may_be_judged(self.glob, self.endings) {
                return Ok(Err(self.unjudged(self.glob)));
            }
            let source = if self.is_folder {
                format!("{}/.*", self.source)
            } else {
                self.source.to_owned()
            };
            return Ok(Ok(Selected {
                globs: Vec::new(),
                sources: vec![source],
                captures: vec![self.captures.clone()],
            }));
        };
        if !self.is_folder {
            return Ok(Err(
                "states `files`, which are below a folder, and its key names files already. Leave `files` out, or move the entry to the folder.".to_owned(),
            ));
        }
        let mut selected = Selected {
            globs: Vec::new(),
            sources: Vec::new(),
            captures: Vec::new(),
        };
        for glob in files.list() {
            if names_a_filter(&glob) {
                return Ok(Err(format!("is refused: {}", no_filter_here(&glob))));
            }
            if let Some(brace) = stray_brace(&glob) {
                return Ok(Err(brace));
            }
            if let Some(kept) = captures_in(&glob)
                .into_iter()
                .find(|one| one == BASE || one == DIR)
            {
                return Ok(Err(format!(
                    "declares {{{kept}}} in `files`, and `paths` has that name for the file's own {}. Give the capture another name.",
                    if kept == BASE { "stem" } else { "folder" }
                )));
            }
            if !may_be_judged(&glob, self.endings) {
                return Ok(Err(self.unjudged(&glob)));
            }
            let compiled = glob_to_regex_source(
                &glob,
                self.captures,
                GlobOptions::selecting(self.next_group),
            )?;
            selected
                .sources
                .push(format!("{}/{}", self.source, compiled.source));
            selected.captures.push(compiled.captures);
            selected.globs.push(format!("{}/{glob}", self.glob));
        }
        if selected.sources.is_empty() {
            return Ok(Err(
                "has an empty `files`, so it is about no file. Leave `files` out for every file beneath the folder.".to_owned(),
            ));
        }
        Ok(Ok(selected))
    }

    fn unjudged(&self, glob: &str) -> String {
        format!(
            "is about \"{glob}\", and no file of that ending is judged, so it would report nothing: only source files are, which end here in {}.",
            self.endings.join(", ")
        )
    }

    /// Templates with their filters as a lowered rule holds them, or what is wrong with one.
    fn lowered_templates(&self, templates: &[String]) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for template in templates {
            let mut why = None;
            for filter in filters_in(template) {
                if let Err(refusal) = self.filters.lowered(&filter) {
                    why = Some(refusal);
                }
            }
            if let Some(why) = why {
                return Err(format!("asks for \"{template}\": {why}."));
            }
            out.push(fill(template, &|written| {
                let (name, filter) = written.split_once('|')?;
                let filter = self.filters.lowered(filter).ok()?;
                Some(format!("{{{name}|{filter}}}"))
            }));
        }
        Ok(out)
    }

    /// A file that the entry is about, and that its `except` leaves in.
    fn probe_of(&self, selected: &Selected, file_not: &[String]) -> Result<String, GlobError> {
        let excepted = file_not
            .iter()
            .map(|one| Pattern::new(one))
            .collect::<Result<Vec<_>, _>>()?;
        let mut first = None;
        for (at, (glob, source)) in selected.globs.iter().zip(&selected.sources).enumerate() {
            let selecting = JsRegex::new(&anchored(source))?;
            let glob = with_each_name_filled_once(glob);
            for nth in 0.. {
                let Some(path) = path_selected(&glob, nth, None)? else {
                    break;
                };
                if let Some(found) = selecting.exec(&path) {
                    let found = by_the_first(&selected.captures, at, found);
                    if !excepted.iter().any(|one| one.matches(&found, &path)) {
                        return Ok(path);
                    }
                }
                first.get_or_insert(path);
            }
        }
        // One that is not selected fails its own probe, which the loader says.
        Ok(first.unwrap_or_else(|| self.probe.to_owned()))
    }

    fn referring(&self, glob: &str, captures: &CaptureIndex) -> Result<String, GlobError> {
        referring_source(glob, captures, self.filters)
    }
}

/// The filters a template names.
fn filters_in(template: &str) -> Vec<String> {
    let mut parts = template.split('{');
    parts.next();
    parts
        .filter_map(|one| one.split_once('}')?.0.split_once('|'))
        .map(|(_, filter)| filter.to_owned())
        .collect()
}

/// A brace that is no `{capture}`: a name that a capture cannot have, or half a pair.
fn stray_brace(glob: &str) -> Option<String> {
    let rest = fill(glob, &|name| {
        let is_name = captures_in(&format!("{{{name}}}")).len() == 1;
        is_name.then(String::new)
    });
    rest.contains(['{', '}']).then(|| {
        format!("writes \"{glob}\", which has a brace that is no {{capture}}. A name is letters and digits, and begins with a letter.")
    })
}

/// A filter over what is no capture: the file's own stem or folder.
fn filtered_placeholder(path: &str) -> Option<String> {
    [BASE, DIR].into_iter().find_map(|name| {
        path.contains(&format!("{{{name}|")).then(|| {
            format!("asks for \"{path}\", and a filter is for a capture, which {{{name}}} is not. Capture the part it is about.")
        })
    })
}

fn paths_refused(paths: &[String], selected: &Selected) -> Option<String> {
    if paths.is_empty() {
        return Some("has no `paths`, so it asks for nothing.".to_owned());
    }
    paths.iter().find_map(|path| {
        if let Some(brace) = stray_brace(path) {
            return Some(brace);
        }
        if let Some(own) = filtered_placeholder(path) {
            return Some(own);
        }
        if path.contains(['*', '?']) {
            return Some(format!(
                "asks for \"{path}\", which is a pattern. Each of `paths` is one path."
            ));
        }
        captures_in(path).into_iter().find_map(|name| {
            let mut declaring = selected.captures.iter().map(|one| one.contains_key(&name));
            if name == BASE || name == DIR {
                return declaring.any(|one| one).then(|| {
                    format!("asks for \"{path}\", where {{{name}}} is the file's own {}, and a key of the tree declares a capture of that name. Give the capture another.", if name == BASE { "stem" } else { "folder" })
                });
            }
            let missing = declaring.position(|one| !one)?;
            Some(match selected.globs.get(missing) {
                Some(glob) if selected.globs.len() > 1 => format!(
                    "asks for \"{path}\", and \"{glob}\" declares no {{{name}}}. Each glob of `files` has to."
                ),
                _ => format!(
                    "asks for \"{path}\", which names {{{name}}}, and neither `files` nor the node's path declares that."
                ),
            })
        })
    })
}

/// Whether a glob can select a file of one of the endings, by the text that follows its last
/// wildcard.
fn may_be_judged(glob: &str, endings: &[&str]) -> bool {
    let last = glob.rsplit('/').next().unwrap_or(glob);
    let fixed = last.rsplit(['*', '?', ']', '}']).next().unwrap_or(last);
    match fixed.rfind('.').and_then(|dot| fixed.get(dot..)) {
        Some(ending) => endings.contains(&ending),
        None if fixed.len() == last.len() => false,
        None => endings.iter().any(|one| one.ends_with(fixed)),
    }
}

/// The glob with each name replaced by one word, the same wherever it is written.
fn with_each_name_filled_once(glob: &str) -> String {
    let mut names = captures_in(glob);
    let mut seen = Vec::new();
    names.retain(|one| {
        let is_new = !seen.contains(one);
        if is_new {
            seen.push(one.clone());
        }
        is_new
    });
    let all: Vec<String> = names.iter().map(|one| format!("{{{one}}}")).collect();
    let words = probe_path_of(&all.join("/"), "");
    let words: IndexMap<&str, &str> = names
        .iter()
        .map(String::as_str)
        .zip(words.split('/'))
        .collect();
    fill(glob, &|name| words.get(name).map(|one| (*one).to_owned()))
}

#[cfg(test)]
mod tests {
    use super::{fill, may_be_judged, stray_brace, with_each_name_filled_once};

    #[test]
    fn fills_what_it_knows_and_leaves_the_rest() {
        let value = |name: &str| (name == "a").then(|| "{b}".to_owned());
        assert_eq!(fill("x/{a}_{b}/{a", &value), "x/{b}_{b}/{a");
        assert_eq!(fill("{{a}}", &value), "{{b}}");
    }

    #[test]
    fn a_name_in_a_probe_is_one_word() {
        assert_eq!(
            with_each_name_filled_once("{m}/{x}/{m}_*.rs"),
            "alpha/beta/alpha_*.rs"
        );
    }

    #[test]
    fn a_brace_is_a_capture_or_refused() {
        assert_eq!(stray_brace("{a}/{b2}.rs"), None);
        assert_eq!(stray_brace("{a|pascal}.rs"), None);
        assert!(stray_brace("{a_b}.rs").is_some());
        assert!(stray_brace("{a.rs").is_some());
        assert!(stray_brace("a}.rs").is_some());
    }

    #[test]
    fn a_glob_is_judged_by_its_ending() {
        let endings = [".ts", ".tsx", ".js"];
        for judged in [
            "*.ts", "**", "a/*", "*.[jt]s", "*.{x}", "{x}", "x.ts", "*x", "*.t?",
        ] {
            assert!(may_be_judged(judged, &endings), "{judged}");
        }
        for not in [
            "*.sql",
            "**/*.md",
            "Makefile",
            "a.ts/*.rs",
            "*.ts.snap",
            "*_x",
        ] {
            assert!(!may_be_judged(not, &endings), "{not}");
        }
    }
}
