//! What a file owes, lowered: a node's strings as one rule, and each entry as a rule of its own.
//! Also the templates both are written in, which are filled for a file when it is judged.

use std::cell::RefCell;

use crate::kernel::paths::normalize;
use crate::kernel::text_regex::{TextRegex, TextRegexError};
use crate::modules::manifest::domain::entry_files::{
    Doubt, EntryNode, Selected, compiled, path_among, patterns, stray_brace, unshown,
};
use crate::modules::manifest::domain::filters::{Filters, apply};
use crate::modules::manifest::domain::glob::{
    CaptureIndex, GlobError, anchored, capture_named, captures_in, excepting, expand_aliases, fill,
    referring_source,
};
use crate::modules::manifest::domain::manifest::{
    ContentSpec, Globs, ManifestNode, RequiresEntry, RequiresSpec,
};
use crate::modules::manifest::domain::pattern::Captures;
use crate::modules::manifest::domain::rules::{
    PathProbe, PatternList, StructureParity, Unshown, named,
};

/// The file's name without its last ending, in a template.
pub const BASE: &str = "base";
/// The file's folder, in the `paths` of an entry.
pub const DIR: &str = "dir";

/// The names written in a template. It is a path and no glob, so that `[{x}]` is a folder in brackets.
pub fn names_in(template: &str) -> Vec<String> {
    let names = RefCell::new(Vec::new());
    fill(template, &|written| {
        let name = capture_named(written)?;
        names.borrow_mut().push(name);
        Some(String::new())
    });
    names.into_inner()
}

/// A template with its filters as a lowered rule holds them, or what is wrong with one.
pub fn lowered_template(template: &str, by: Filters<'_>) -> Result<String, String> {
    for filter in filters_in(template) {
        by.lowered(&filter)?;
    }
    Ok(fill(template, &|written| {
        let (name, filter) = written.split_once('|')?;
        let filter = by.lowered(filter).ok()?;
        Some(format!("{{{name}|{filter}}}"))
    }))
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
    pub files: EntryNode<'n>,
}

#[derive(Default)]
pub struct LoweredRequires {
    pub parity: Vec<StructureParity>,
    pub refusals: Vec<String>,
    pub unshown: Vec<Unshown>,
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
            Ok((rule, doubts)) => {
                out.parity.push(rule);
                out.unshown.extend(unshown("requires", &place, doubts));
            }
            Err(refusal) => out
                .refusals
                .push(format!("requires rule \"{place}\" {refusal}")),
        }
    }
    Ok(out)
}

impl RequiringNode<'_> {
    fn siblings_refused(&self, siblings: &[String]) -> Option<String> {
        if self.files.is_folder {
            return Some(format!(
                "\"{}\" is a folder, and a string in its `requires` is about no file: it would judge nothing. State it on a file key, or write an entry: {{ message, files, paths }}, whose `files` says which files owe it.",
                self.name
            ));
        }
        siblings.iter().find_map(|sibling| {
            if let Some(brace) = stray_brace(sibling, self.files.filters) {
                return Some(format!("\"{}\" {brace}", self.name));
            }
            if let Some(own) = filtered_placeholder(sibling) {
                return Some(format!("\"{}\" {own}", self.name));
            }
            let unknown = names_in(sibling)
                .into_iter()
                .find(|one| one != BASE && !self.files.captures.contains_key(one))?;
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
        // Asked as they are written: a lowered table is no name of a filter.
        let names_a_capture = siblings
            .iter()
            .flat_map(|one| names_in(one))
            .any(|one| one != BASE);
        let siblings = match self.lowered_templates(siblings) {
            Ok(siblings) => siblings,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let mut file_not = Vec::new();
        for basename in exempt {
            file_not.push(if captures_in(basename).is_empty() {
                format!("/{}$", self.referring(basename)?)
            } else {
                format!("^(?:.*/)?{}$", self.referring(basename)?)
            });
        }
        let selecting = compiled(&anchored(self.files.source))?;
        let excepted = patterns(&file_not)?;
        let probe = path_among(&self.files.globs, &|path| {
            let found = selecting.exec(path);
            found.is_some_and(|found| !excepted.iter().any(|one| one.matches(&found, path)))
        })?;
        Ok(Ok(StructureParity {
            name: format!("{}/requires", self.name),
            place: None,
            message: node
                .message
                .clone()
                .unwrap_or_else(|| "This file needs its sibling.".to_owned()),
            probe: PathProbe {
                path: probe.unwrap_or_else(|| self.files.probe.to_owned()),
            },
            file: PatternList::One(anchored(self.files.source)),
            file_not: (!file_not.is_empty()).then_some(PatternList::Many(file_not)),
            requires: siblings,
            content: None,
            captures: if names_a_capture {
                vec![self.files.captures.clone()]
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
    ) -> Result<Result<(StructureParity, Vec<Doubt>), String>, GlobError> {
        let globs = entry.files.as_ref().map_or_default(Globs::list);
        if let Some(refusal) = globs.iter().find_map(|one| placeholder_declared(one)) {
            return Ok(Err(refusal));
        }
        let selected = match self.files.select(entry.files.as_ref())? {
            Ok(selected) => selected,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let paths: Vec<String> = entry
            .paths
            .iter()
            .map(|one| expand_aliases(one, self.files.aliases))
            .collect();
        if let Some(refusal) = self.paths_refused(&paths, &selected) {
            return Ok(Err(refusal));
        }
        let mut names_a_capture = paths
            .iter()
            .flat_map(|one| names_in(one))
            .any(|one| one != BASE && one != DIR);
        let paths = match self.lowered_templates(&paths) {
            Ok(paths) => paths,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let mut file_not = Vec::new();
        for glob in entry.except.as_ref().map_or_default(Globs::list) {
            let glob = expand_aliases(&glob, self.files.aliases);
            names_a_capture |= !captures_in(&glob).is_empty();
            // Each glob of `files` has to declare what it names, and the first says the groups.
            let sources = selected
                .captures
                .iter()
                .map(|captures| excepting(&glob, captures, self.files.filters))
                .collect::<Result<Vec<_>, _>>()?;
            file_not.extend(sources.into_iter().next());
        }
        if let Some(refusal) = entry.content.as_ref().and_then(content_refused) {
            return Ok(Err(refusal));
        }
        let asks_what = entry.content.is_some();
        let (probe, doubts) = self.probe_of_entry(&selected, &paths, &file_not, asks_what)?;
        let (name, place) = named(entry.id.as_ref(), place.to_owned());
        let rule = StructureParity {
            name,
            place,
            message: entry.message.clone(),
            probe: PathProbe { path: probe },
            file: PatternList::Many(selected.sources.iter().map(|one| anchored(one)).collect()),
            file_not: (!file_not.is_empty()).then_some(PatternList::Many(file_not)),
            requires: paths,
            content: entry.content.clone(),
            captures: if names_a_capture {
                selected.captures
            } else {
                Vec::new()
            },
            from_root: true,
        };
        Ok(Ok((rule, doubts)))
    }

    /// Templates with their filters as a lowered rule holds them, or what is wrong with one.
    fn lowered_templates(&self, templates: &[String]) -> Result<Vec<String>, String> {
        let lowered = templates.iter().map(|template| {
            lowered_template(template, self.files.filters)
                .map_err(|why| format!("asks for \"{template}\": {why}."))
        });
        lowered.collect()
    }

    /// A file that the entry reports, and what is not shown: that a glob of it selects one, or that any
    /// is reported.
    fn probe_of_entry(
        &self,
        selected: &Selected,
        paths: &[String],
        file_not: &[String],
        asks_what: bool,
    ) -> Result<(String, Vec<Doubt>), GlobError> {
        let selecting = selected
            .sources
            .iter()
            .map(|one| compiled(&anchored(one)))
            .collect::<Result<Vec<_>, _>>()?;
        let excepted = patterns(file_not)?;
        // As a file is judged: by the captures of the first glob that matches it.
        let read = |file: &str| {
            let mut all = selecting.iter().enumerate();
            all.find_map(|(at, one)| Some((at, one.exec(file)?)))
        };
        let is_left_in = |file: &str| {
            read(file).is_some_and(|(at, found)| {
                let found = by_the_first(&selected.captures, at, found);
                !excepted.iter().any(|one| one.matches(&found, file))
            })
        };
        // A file that asks for itself alone is always answered, but by what is in it.
        let owes = |file: &str| {
            let read = read(file);
            let value = |name: &str| match name {
                BASE => Some(stem_of(file).to_owned()),
                DIR => Some(file.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned()),
                _ => {
                    let (at, found) = read.as_ref()?;
                    let captures = selected.captures.get(*at)?;
                    found.get(*captures.get(name)?).cloned().flatten()
                }
            };
            paths
                .iter()
                .any(|one| asks_what || normalize(&fill_filtered(one, &value)) != file)
        };
        let mut probe = None;
        let mut doubts = Vec::new();
        for (at, (glob, own)) in selected.globs.iter().zip(&selecting).enumerate() {
            let is_about = |file: &str| own.test(file) && is_left_in(file);
            if self.files.file_of(glob.as_deref(), &is_about)?.is_none() {
                doubts.push((Some(at), unproved(glob.as_deref(), false)));
            } else if probe.is_none() {
                probe = self
                    .files
                    .file_of(glob.as_deref(), &|file| is_about(file) && owes(file))?;
            }
        }
        let Some(probe) = probe else {
            let why = doubts.first().map(|(_, why)| why.clone());
            doubts.push((None, why.unwrap_or_else(|| unproved(None, true))));
            return Ok((self.files.probe.to_owned(), doubts));
        };
        Ok((probe, doubts))
    }

    fn paths_refused(&self, paths: &[String], selected: &Selected) -> Option<String> {
        if paths.is_empty() {
            return Some("has no `paths`, so it asks for nothing.".to_owned());
        }
        paths.iter().find_map(|path| {
            if let Some(brace) = stray_brace(path, self.files.filters) {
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
            if self.can_only_be_a_folder(path, selected) {
                return Some(format!(
                    "asks for \"{path}\", which is a folder, and each of `paths` is a file. Name the file in it."
                ));
            }
            names_in(path)
                .into_iter()
                .find_map(|name| name_refused(path, &name, selected))
        })
    }

    /// Whether a path ends as a folder does, or is one that holds a file of the entry.
    fn can_only_be_a_folder(&self, path: &str, selected: &Selected) -> bool {
        let last = path.rsplit('/').next().unwrap_or(path);
        let asked = normalize(path);
        let above = format!("{asked}/");
        matches!(last, "" | "." | "..")
            || asked == format!("{{{DIR}}}")
            || selected
                .globs
                .iter()
                .flat_map(|one| self.files.probing(one.as_deref()))
                .any(|one| one.starts_with(&above))
    }

    fn referring(&self, glob: &str) -> Result<String, GlobError> {
        referring_source(glob, self.files.captures, self.files.filters)
    }
}

/// The regex of a `content`, compiled.
pub fn content_regex(content: &ContentSpec) -> Result<TextRegex, TextRegexError> {
    TextRegex::new(&content.regex, content.flags.as_deref().unwrap_or_default())
}

/// Why a `content` may not stand: it does not compile, or there is nothing it could miss.
fn content_refused(content: &ContentSpec) -> Option<String> {
    match content_regex(content) {
        Err(error) => Some(format!("states a `content` that does not compile: {error}.")),
        Ok(regex) => regex.is_match("").then(|| {
            format!("states a `content` that an empty file has already, so it could not be shown to report: {regex}. Ask for some text.")
        }),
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

/// A filter over what is no capture: the file's own stem or folder.
fn filtered_placeholder(path: &str) -> Option<String> {
    [BASE, DIR].into_iter().find_map(|name| {
        path.contains(&format!("{{{name}|")).then(|| {
            format!("asks for \"{path}\", and a filter is for a capture, which {{{name}}} is not. Capture the part it is about.")
        })
    })
}

fn unproved(glob: Option<&str>, live: bool) -> String {
    let files = glob.map_or_else(
        || "its files".to_owned(),
        |one| format!("the files of \"{one}\""),
    );
    let why = if live {
        "that owes a file other than itself, which is always there"
    } else {
        "that `except` leaves in"
    };
    format!(
        "could not be shown to report: among {files}, no name was found {why}. Change `files`, `except` or `paths`."
    )
}

/// A capture of `files` by a name that `paths` has for a part of the file.
fn placeholder_declared(glob: &str) -> Option<String> {
    let mut names = captures_in(glob).into_iter();
    let kept = names.find(|one| one == BASE || one == DIR)?;
    Some(format!(
        "declares {{{kept}}} in `files`, and `paths` has that name for the file's own {}. Give the capture another name.",
        if kept == BASE { "stem" } else { "folder" }
    ))
}

fn name_refused(path: &str, name: &str, selected: &Selected) -> Option<String> {
    let mut declaring = selected.captures.iter().map(|one| one.contains_key(name));
    if name == BASE || name == DIR {
        return declaring.any(|one| one).then(|| {
            format!("asks for \"{path}\", where {{{name}}} is the file's own {}, and a key of the tree declares a capture of that name. Give the capture another.", if name == BASE { "stem" } else { "folder" })
        });
    }
    let missing = declaring.position(|one| !one)?;
    Some(match selected.globs.get(missing) {
        Some(Some(glob)) if selected.globs.len() > 1 => format!(
            "asks for \"{path}\", and \"{glob}\" declares no {{{name}}}. Each glob of `files` has to."
        ),
        _ => format!(
            "asks for \"{path}\", which names {{{name}}}, and neither `files` nor the node's path declares that."
        ),
    })
}

/// The file's name without its last ending.
pub fn stem_of(file: &str) -> &str {
    let name = file.rsplit('/').next().unwrap_or(file);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::names_in;

    #[test]
    fn a_template_has_names_in_brackets_too() {
        assert_eq!(names_in("app/[{x}]/{y|pascal}/{a b}/{z"), ["x", "y"]);
    }
}
