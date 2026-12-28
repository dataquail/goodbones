//! What a file owes, lowered: a node's strings as one rule, and each entry as a rule of its own.
//! Also the templates both are written in, which are filled for a file when it is judged.

use std::cell::RefCell;

use indexmap::IndexMap;

use crate::kernel::js_regex::JsRegex;
use crate::kernel::paths::{basename, normalize};
use crate::modules::manifest::domain::filters::{Filters, apply};
use crate::modules::manifest::domain::glob::{
    CaptureIndex, GlobError, GlobOptions, anchored, brace_refused, capture_named, captures_in,
    excepting, expand_aliases, glob_to_regex_source, names_a_filter, no_filter_here,
    referring_source,
};
use crate::modules::manifest::domain::manifest::{
    Globs, ManifestNode, RequiresEntry, RequiresSpec,
};
use crate::modules::manifest::domain::pattern::{Captures, Pattern};
use crate::modules::manifest::domain::probe::path_taken;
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

/// The names written in a template. It is a path and no glob, so that `[{x}]` is a folder in brackets.
fn names_in(template: &str) -> Vec<String> {
    let names = RefCell::new(Vec::new());
    fill(template, &|written| {
        let name = capture_named(written)?;
        names.borrow_mut().push(name);
        Some(String::new())
    });
    names.into_inner()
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
    /// Its path by each alternative of its key.
    pub globs: Vec<String>,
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

/// The files an entry is about.
struct Selected {
    /// The globs of `files`, or `None` where it states none.
    globs: Vec<Option<String>>,
    /// A pattern for each, with the captures of each.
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
            if let Some(brace) = stray_brace(sibling, self.filters) {
                return Some(format!("\"{}\" {brace}", self.name));
            }
            if let Some(own) = filtered_placeholder(sibling) {
                return Some(format!("\"{}\" {own}", self.name));
            }
            let unknown = names_in(sibling)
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
        let selecting = compiled(&anchored(self.source))?;
        let excepted = patterns(&file_not)?;
        let probe = path_among(&self.globs, &|path| {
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
                path: probe.unwrap_or_else(|| self.probe.to_owned()),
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
        let paths: Vec<String> = entry
            .paths
            .iter()
            .map(|one| expand_aliases(one, self.aliases))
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
        let probe = match self.probe_of_entry(&selected, &paths, &file_not)? {
            Ok(probe) => probe,
            Err(refusal) => return Ok(Err(refusal)),
        };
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
        let globs: Vec<Option<String>> = match files {
            None if !self.is_folder
                && !self
                    .globs
                    .iter()
                    .any(|one| may_be_judged(one, self.endings)) =>
            {
                return Ok(Err(self.unjudged(&self.globs.join(" | "))));
            }
            None => vec![None],
            Some(_) if !self.is_folder => {
                return Ok(Err(
                    "states `files`, which are below a folder, and its key names files already. Leave `files` out, or move the entry to the folder.".to_owned(),
                ));
            }
            Some(files) => files.list().into_iter().map(Some).collect(),
        };
        if globs.is_empty() {
            return Ok(Err(
                "has an empty `files`, so it is about no file. Leave `files` out for every file beneath the folder.".to_owned(),
            ));
        }
        if let Some(refusal) = globs
            .iter()
            .flatten()
            .find_map(|one| self.glob_refused(one))
        {
            return Ok(Err(refusal));
        }
        let mut selected = Selected {
            globs: Vec::new(),
            sources: Vec::new(),
            captures: Vec::new(),
        };
        for glob in globs {
            let (source, captures) = self.selecting(glob.as_deref())?;
            selected.sources.push(source);
            selected.captures.push(captures);
            selected.globs.push(glob);
        }
        Ok(Ok(selected))
    }

    fn glob_refused(&self, glob: &str) -> Option<String> {
        if names_a_filter(glob) {
            return Some(format!("is refused: {}", no_filter_here(glob)));
        }
        if let Some(brace) = stray_brace(glob, self.filters) {
            return Some(brace);
        }
        let kept = captures_in(glob)
            .into_iter()
            .find(|one| one == BASE || one == DIR);
        if let Some(kept) = kept {
            return Some(format!(
                "declares {{{kept}}} in `files`, and `paths` has that name for the file's own {}. Give the capture another name.",
                if kept == BASE { "stem" } else { "folder" }
            ));
        }
        let full = expand_aliases(glob, self.aliases);
        let repeats = |one: &String| {
            let rest = full.strip_prefix(one.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        if let Some(own) = self.globs.iter().find(|one| repeats(one)) {
            // A key that repeats a capture of the keys above it selects nothing (#368).
            let way = if captures_in(own).is_empty() {
                " For a folder of that name inside it, state the entry on a node for that folder."
            } else {
                ""
            };
            return Some(format!(
                "is about \"{glob}\", which begins with the path of its own node. `files` is below the node: leave that part out.{way}"
            ));
        }
        if glob.split('/').any(|one| matches!(one, "" | "." | "..")) {
            return Some(format!(
                "is about \"{glob}\", which no path below the node is written as. `files` is below the node, with no `/` before it and no `.` or `..` in it."
            ));
        }
        (!may_be_judged(glob, self.endings)).then(|| self.unjudged(glob))
    }

    fn unjudged(&self, glob: &str) -> String {
        format!(
            "is about \"{glob}\", and no file of that ending is judged, so it would report nothing: only source files are, which end here in {}.",
            self.endings.join(", ")
        )
    }

    /// The pattern of one glob of `files`, and its captures.
    fn selecting(&self, glob: Option<&str>) -> Result<(String, CaptureIndex), GlobError> {
        let Some(glob) = glob else {
            let beneath = if self.is_folder { "/.*" } else { "" };
            return Ok((format!("{}{beneath}", self.source), self.captures.clone()));
        };
        let options = GlobOptions::selecting(self.next_group);
        let compiled = glob_to_regex_source(glob, self.captures, options)?;
        Ok((
            format!("{}/{}", self.source, compiled.source),
            compiled.captures,
        ))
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

    /// A file that the entry reports, once every glob of it is shown to select one, or why none is.
    fn probe_of_entry(
        &self,
        selected: &Selected,
        paths: &[String],
        file_not: &[String],
    ) -> Result<Result<String, String>, GlobError> {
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
        // A file that asks for itself alone is always answered.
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
                .any(|one| normalize(&fill_filtered(one, &value)) != file)
        };
        let mut probe = None;
        for (glob, own) in selected.globs.iter().zip(&selecting) {
            let globs = self.probing(glob.as_deref());
            let is_about = |file: &str| own.test(file) && is_left_in(file);
            if path_among(&globs, &is_about)?.is_none() {
                return Ok(Err(unproved(glob.as_deref(), false)));
            }
            if probe.is_none() {
                probe = path_among(&globs, &|file| is_about(file) && owes(file))?;
            }
        }
        Ok(probe.ok_or_else(|| unproved(None, true)))
    }

    /// The globs that a file of the entry is made of: the node's path by each alternative, and what
    /// is below it. Without `files` that is a file of any ending that is judged, at any depth.
    fn probing(&self, glob: Option<&str>) -> Vec<String> {
        let below = match glob {
            Some(glob) => vec![format!("/{glob}")],
            None if self.is_folder => {
                let deep = self.endings.iter().map(|one| format!("/**/*{one}"));
                std::iter::once(format!("/{}", basename(self.probe)))
                    .chain(deep)
                    .collect()
            }
            None => vec![String::new()],
        };
        let below = &below;
        self.globs
            .iter()
            .flat_map(|one| below.iter().map(move |rest| format!("{one}{rest}")))
            .collect()
    }

    fn paths_refused(&self, paths: &[String], selected: &Selected) -> Option<String> {
        if paths.is_empty() {
            return Some("has no `paths`, so it asks for nothing.".to_owned());
        }
        paths.iter().find_map(|path| {
            if let Some(brace) = stray_brace(path, self.filters) {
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
                .flat_map(|one| self.probing(one.as_deref()))
                .any(|one| one.starts_with(&above))
    }

    fn referring(&self, glob: &str) -> Result<String, GlobError> {
        referring_source(glob, self.captures, self.filters)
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

fn patterns(sources: &[String]) -> Result<Vec<Pattern>, GlobError> {
    let all = sources.iter().map(|one| Pattern::new(one));
    Ok(all.collect::<Result<Vec<_>, _>>()?)
}

fn compiled(source: &str) -> Result<JsRegex, GlobError> {
    JsRegex::new(source).map_err(|error| GlobError(error.to_string()))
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

/// A file of one of the globs that `takes` takes.
fn path_among(globs: &[String], takes: &dyn Fn(&str) -> bool) -> Result<Option<String>, GlobError> {
    for glob in globs {
        if let Some(path) = path_taken(glob, takes)? {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// A brace that is no `{capture}`: a name that a capture cannot have, or half a pair.
fn stray_brace(glob: &str, filters: Filters<'_>) -> Option<String> {
    let rest = fill(glob, &|name| capture_named(name).map(|_| String::new()));
    rest.contains(['{', '}'])
        .then(|| format!("writes \"{glob}\", which {}", brace_refused(glob, filters)))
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
    use super::{Filters, fill, may_be_judged, names_in, stray_brace};

    #[test]
    fn fills_what_it_knows_and_leaves_the_rest() {
        let value = |name: &str| (name == "a").then(|| "{b}".to_owned());
        assert_eq!(fill("x/{a}_{b}/{a", &value), "x/{b}_{b}/{a");
        assert_eq!(fill("{{a}}", &value), "{{b}}");
    }

    #[test]
    fn a_template_has_names_in_brackets_too() {
        assert_eq!(names_in("app/[{x}]/{y|pascal}/{a b}/{z"), ["x", "y"]);
    }

    #[test]
    fn a_brace_is_a_capture_or_refused() {
        assert_eq!(stray_brace("{a}/{b2}.rs", Filters::default()), None);
        assert_eq!(stray_brace("{a|pascal}.rs", Filters::default()), None);
        assert!(stray_brace("{a_b}.rs", Filters::default()).is_some());
        assert!(stray_brace("{a.rs", Filters::default()).is_some());
        assert!(stray_brace("a}.rs", Filters::default()).is_some());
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
