//! The files that an entry is about: its `files`, below the node that states it, and a file that
//! proves it, which its `except` leaves in.

use indexmap::IndexMap;

use crate::kernel::js_regex::JsRegex;
use crate::kernel::paths::basename;
use crate::modules::manifest::domain::filters::Filters;
use crate::modules::manifest::domain::glob::{
    CaptureIndex, GlobError, GlobOptions, anchored, brace_refused, capture_named, captures_in,
    excepting, expand_aliases, fill, glob_to_regex_source, names_a_filter, no_filter_here,
};
use crate::modules::manifest::domain::manifest::Globs;
use crate::modules::manifest::domain::pattern::Pattern;
use crate::modules::manifest::domain::probe::path_taken;
use crate::modules::manifest::domain::rules::{PatternList, Unshown};

/// A node that states entries, where the walk of the tree placed it.
pub struct EntryNode<'n> {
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
    /// Whether its entries are shown to report elsewhere, as those of an end state are before a sector is
    /// lowered: one file of each glob is tried then, and no more.
    pub is_shown: bool,
}

/// [`Unshown`], before the entry has a name.
pub type Doubt = (Option<usize>, String);

/// The doubts of a rule, said as a refusal of its `family` is.
pub fn unshown<'d>(
    family: &'d str,
    rule: &'d str,
    doubts: Vec<Doubt>,
) -> impl Iterator<Item = Unshown> + 'd {
    doubts.into_iter().map(move |(glob, why)| Unshown {
        rule: rule.to_owned(),
        glob,
        sentence: format!("{family} rule \"{rule}\" {why}"),
    })
}

/// The files an entry is about.
pub struct Selected {
    /// The globs of `files`, or `None` where it states none.
    pub globs: Vec<Option<String>>,
    /// A pattern for each, with the captures of each.
    pub sources: Vec<String>,
    pub captures: Vec<CaptureIndex>,
}

/// The files of an entry of `members` or `surface`.
pub struct EntryScope {
    pub from: PatternList,
    pub from_not: Option<PatternList>,
    /// The captures of each pattern of `from`.
    pub captures: Vec<CaptureIndex>,
    /// A file the entry is about: the first of [`Self::probes`].
    pub probe: String,
    /// A file of each glob of the entry.
    pub probes: Vec<String>,
    pub doubts: Vec<Doubt>,
}

/// What a glob or a regex of the entry is by the captures of each pattern of its files, where that is
/// one and the same: a rule holds it once, by the number of each capture.
pub fn agreed<T: PartialEq, E>(
    captures: &[CaptureIndex],
    lowered: impl Fn(&CaptureIndex) -> Result<T, E>,
) -> Result<Result<T, String>, E> {
    let none = CaptureIndex::new();
    let first = lowered(captures.first().unwrap_or(&none))?;
    for other in captures.iter().skip(1) {
        if lowered(other)? != first {
            return Ok(Err(
                "names a capture that is another in each glob of `files`: they declare it after other captures. Write an entry for each glob, under one `id`.".to_owned(),
            ));
        }
    }
    Ok(Ok(first))
}

impl EntryNode<'_> {
    /// The files of an entry: `scope`, which is the node's own, where it states no `files`.
    pub fn scoped(
        &self,
        scope: &str,
        files: Option<&Globs>,
        except: Option<&Globs>,
    ) -> Result<Result<EntryScope, String>, GlobError> {
        let selected = if files.is_some() {
            match self.select(files)? {
                Ok(selected) => Selected {
                    sources: selected.sources.iter().map(|one| anchored(one)).collect(),
                    ..selected
                },
                Err(refusal) => return Ok(Err(refusal)),
            }
        } else {
            Selected {
                globs: vec![None],
                sources: vec![scope.to_owned()],
                captures: vec![self.captures.clone()],
            }
        };
        let mut from_not = Vec::new();
        for glob in except.map_or_default(Globs::list) {
            let glob = expand_aliases(&glob, self.aliases);
            let by = |captures: &CaptureIndex| excepting(&glob, captures, self.filters);
            match agreed(&selected.captures, by)? {
                Ok(source) => from_not.push(source),
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        let (probes, doubts) = if files.is_none() && from_not.is_empty() {
            (vec![self.probe.to_owned()], Vec::new())
        } else {
            self.proved(&selected, &from_not)?
        };
        let Some(probe) = probes.first().cloned() else {
            return Ok(Err("is about no file.".to_owned()));
        };
        let from = if files.is_some() {
            PatternList::Many(selected.sources)
        } else {
            PatternList::One(scope.to_owned())
        };
        Ok(Ok(EntryScope {
            from,
            from_not: except.is_some().then_some(PatternList::Many(from_not)),
            captures: selected.captures,
            probe,
            probes,
            doubts,
        }))
    }

    /// A file of each glob of `files`, and the globs that are not shown to select one that `except`
    /// leaves in: of those it is one that is left out.
    fn proved(
        &self,
        selected: &Selected,
        from_not: &[String],
    ) -> Result<(Vec<String>, Vec<Doubt>), GlobError> {
        let selecting = selected
            .sources
            .iter()
            .map(|one| compiled(one))
            .collect::<Result<Vec<_>, _>>()?;
        let excepted = patterns(from_not)?;
        let mut probes = Vec::new();
        let mut doubts = Vec::new();
        for (at, (glob, own)) in selected.globs.iter().zip(&selecting).enumerate() {
            let is_about = |file: &str| {
                let read = selecting.iter().find_map(|one| one.exec(file));
                own.test(file)
                    && read
                        .is_some_and(|found| !excepted.iter().any(|one| one.matches(&found, file)))
            };
            let found = if glob.is_none() && is_about(self.probe) {
                Some(self.probe.to_owned())
            } else {
                self.file_of(glob.as_deref(), &is_about)?
            };
            if let Some(found) = found {
                probes.push(found);
                continue;
            }
            let files = glob.as_ref().map_or_else(
                || "its files".to_owned(),
                |one| format!("the files of \"{one}\""),
            );
            doubts.push((
                Some(at),
                format!(
                    "could not be shown to report: among {files}, no name was found that `except` leaves in. Change `files` or `except`."
                ),
            ));
            let left_out = self.file_of(glob.as_deref(), &|file| own.test(file))?;
            probes.push(left_out.unwrap_or_else(|| self.probe.to_owned()));
        }
        Ok((probes, doubts))
    }

    /// The files of the entry, or why it may not say them so.
    pub fn select(&self, files: Option<&Globs>) -> Result<Result<Selected, String>, GlobError> {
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

    /// A file of a glob of the entry, or of the entry where it states none, that `takes` takes.
    pub fn file_of(
        &self,
        glob: Option<&str>,
        takes: &dyn Fn(&str) -> bool,
    ) -> Result<Option<String>, GlobError> {
        let globs = self.probing(glob);
        if self.is_shown {
            return Ok(path_among(&globs, &|_| true)?.filter(|file| takes(file)));
        }
        path_among(&globs, takes)
    }

    /// The globs that a file of the entry is made of: the node's path by each alternative, and what
    /// is below it. Without `files` that is a file of any ending that is judged, at any depth.
    pub fn probing(&self, glob: Option<&str>) -> Vec<String> {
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
}

pub fn patterns(sources: &[String]) -> Result<Vec<Pattern>, GlobError> {
    let all = sources.iter().map(|one| Pattern::new(one));
    Ok(all.collect::<Result<Vec<_>, _>>()?)
}

pub fn compiled(source: &str) -> Result<JsRegex, GlobError> {
    JsRegex::new(source).map_err(|error| GlobError(error.to_string()))
}

/// A file of one of the globs that `takes` takes.
pub fn path_among(
    globs: &[String],
    takes: &dyn Fn(&str) -> bool,
) -> Result<Option<String>, GlobError> {
    for glob in globs {
        if let Some(path) = path_taken(glob, takes)? {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// A brace that is no `{capture}`: a name that a capture cannot have, or half a pair.
pub fn stray_brace(glob: &str, filters: Filters<'_>) -> Option<String> {
    let rest = fill(glob, &|name| capture_named(name).map(|_| String::new()));
    rest.contains(['{', '}'])
        .then(|| format!("writes \"{glob}\", which {}", brace_refused(glob, filters)))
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

#[cfg(test)]
mod tests {
    use super::{Filters, may_be_judged, stray_brace};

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
