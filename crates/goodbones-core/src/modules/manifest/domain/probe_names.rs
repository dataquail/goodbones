//! The names a rule is proved with: one that its `match` selects, and one its convention refuses.

use indexmap::IndexMap;

use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::filters::{Filters, apply};
use crate::modules::manifest::domain::glob::{
    CaptureIndex, GlobError, anchored, captures_in, fill, no_stray_brace, referring_source,
};
use crate::modules::manifest::domain::manifest::{Globs, NamingRule, SurfaceConvention};
use crate::modules::manifest::domain::pattern::{Captures, substitute};
use crate::modules::manifest::domain::probe::{
    name_filled, path_selected, paths_selected, word_selected,
};

const ADDED: &str = "ZzProbe";

/// What a `*` is tried with, where the likeliest name is left out: each unlike the last.
const FILLERS: [&str; 7] = ["zz", "Qx", "a_b", "KK", "b", "7", ""];

/// Whether a name was built by adding to what the glob says, which a glob with an open end takes. One of
/// several has a number after it.
pub(crate) fn is_built(name: &str) -> bool {
    name.trim_end_matches(|one: char| one.is_ascii_digit())
        .ends_with(ADDED)
}

/// A name after a glob: a character class stands for its first character, and `*`s go.
fn name_built_on(glob: &str) -> String {
    let chars: Vec<char> = glob.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while let Some(&one) = chars.get(at) {
        if one == '[' {
            // `\[\^?([^\]])[^\]]*\]`
            let start = if chars.get(at + 1) == Some(&'^')
                && chars.get(at + 2).is_some_and(|c| *c != ']')
            {
                at + 2
            } else {
                at + 1
            };
            if let Some(&picked) = chars.get(start).filter(|c| **c != ']') {
                let mut end = start + 1;
                while chars.get(end).is_some_and(|c| *c != ']') {
                    end += 1;
                }
                if chars.get(end) == Some(&']') {
                    out.push(picked);
                    at = end + 1;
                    continue;
                }
            }
        }
        out.push(one);
        at += 1;
    }
    format!("{}{ADDED}", out.replace('*', ""))
}

/// A number in letters.
fn lettered(number: usize) -> String {
    let mut rest = number;
    let mut out = String::new();
    loop {
        out.push(if rest.is_multiple_of(2) { 'a' } else { 'b' });
        rest /= 2;
        if rest == 0 {
            return out;
        }
    }
}

/// Names that a glob selects, as what stands for its `*` may be left out. With a number each is one of
/// several, and has it in the first `*` or in the last. A glob without one has no such name.
fn names_after(glob: &str, number: Option<usize>) -> Vec<String> {
    let parts: Vec<&str> = glob.split('*').collect();
    let stars = parts.len().saturating_sub(1);
    let mut out = Vec::new();
    if stars == 0 {
        // A class that does not compile fills nothing, and is refused where its rule is compiled.
        return if number.is_none() {
            paths_selected(glob, None).unwrap_or_default()
        } else {
            out
        };
    }
    for filler in FILLERS {
        let words = match number {
            None => vec![filler.to_owned()],
            Some(one) => vec![
                format!("{filler}{one}"),
                format!("{filler}{}", lettered(one)),
            ],
        };
        for word in words {
            for numbered in [0, stars - 1] {
                let mut name = String::new();
                for (at, part) in parts.iter().enumerate() {
                    name.push_str(part);
                    if at < stars {
                        name.push_str(if at == numbered { &word } else { filler });
                    }
                }
                out.extend(path_selected(&name, 0, None).ok().flatten());
            }
        }
    }
    out
}

/// The names an entry is about: those its `match` selects, but for what these other lists take.
#[derive(Clone, Copy)]
pub struct Wanted<'s> {
    pub globs: Option<&'s Globs>,
    pub left_out: [Option<&'s Globs>; 2],
}

impl<'s> Wanted<'s> {
    pub fn all(globs: Option<&'s Globs>) -> Self {
        Self {
            globs,
            left_out: [None, None],
        }
    }
}

/// What the captures of a node hold in the path of its probe.
pub struct ProbeValues<'f> {
    found: Captures,
    values: IndexMap<String, String>,
    filters: Filters<'f>,
}

impl<'f> ProbeValues<'f> {
    /// Read off `probe` by the pattern that declares the captures. One that does not compile holds
    /// nothing, and is refused where its rule is compiled.
    pub fn read(source: &str, captures: &CaptureIndex, probe: &str, filters: Filters<'f>) -> Self {
        let read = JsRegex::new(source).ok().and_then(|one| one.exec(probe));
        let found = read.unwrap_or_default();
        let values = captures.iter().filter_map(|(name, group)| {
            let value = found.get(*group).cloned().flatten()?;
            Some((name.clone(), value))
        });
        let values = values.collect();
        Self {
            found,
            values,
            filters,
        }
    }

    /// A glob with each capture's value in its place.
    pub fn fill(&self, glob: &str) -> String {
        fill(glob, &|written| {
            let (name, filter) = match written.split_once('|') {
                Some((name, filter)) => (name, Some(filter)),
                None => (written, None),
            };
            let value = self.values.get(name)?;
            let value = match filter {
                Some(filter) => apply(&self.filters.lowered(filter).ok()?, value),
                None => value.clone(),
            };
            // A brace of the value's own is no capture.
            Some(value.replace(['{', '}'], "?"))
        })
    }

    /// A name that an entry is about, by the first of its globs that has one. Where none is found it
    /// is what the first glob makes, and the entry is refused for it.
    pub fn name_for(&self, wanted: Wanted<'_>, otherwise: &str) -> Result<String, GlobError> {
        let globs = wanted.globs.map_or_default(Globs::list);
        let mut first = None;
        for glob in &globs {
            let name = self.name_after(glob)?;
            if self.is_wanted(wanted, &name)? {
                return Ok(name);
            }
            first.get_or_insert(name);
        }
        // What is added to a whole name, another glob may take.
        for glob in &globs {
            let name = name_built_on(&self.fill(glob));
            if self.is_wanted(wanted, &name)? {
                return Ok(name);
            }
        }
        if globs.is_empty() && self.is_wanted(wanted, otherwise)? {
            return Ok(otherwise.to_owned());
        }
        if let Some(name) = self.tried(wanted, None)? {
            return Ok(name);
        }
        Ok(first.unwrap_or_else(|| otherwise.to_owned()))
    }

    /// The first name that an entry is about, of those made for each of its globs.
    fn tried(
        &self,
        wanted: Wanted<'_>,
        number: Option<usize>,
    ) -> Result<Option<String>, GlobError> {
        let globs = wanted.globs.map(Globs::list).filter(|all| !all.is_empty());
        for glob in globs.unwrap_or_else(|| vec!["*".to_owned()]) {
            for name in names_after(&self.fill(&glob), number) {
                if self.is_wanted(wanted, &name)? {
                    return Ok(Some(name));
                }
            }
        }
        Ok(None)
    }

    /// A name that a glob selects: one built on it, or the glob itself where nothing may be added.
    fn name_after(&self, glob: &str) -> Result<String, GlobError> {
        no_stray_brace(glob, self.filters)?;
        let glob = self.fill(glob);
        let built = name_built_on(&glob);
        if self.selects(&glob, &built)? {
            return Ok(built);
        }
        // One that a language may have, where there is one.
        if let Some(word) = word_selected(&glob)
            && self.selects(&glob, &word)?
        {
            return Ok(word);
        }
        // A class that does not compile fills nothing, and is refused where its rule is compiled.
        let filled = path_selected(&glob, 0, None).ok().flatten();
        if let Some(filled) = filled {
            return Ok(filled);
        }
        // A class of nothing but what is beyond ASCII, which is tried with none of it.
        let bare = built.strip_suffix(ADDED).unwrap_or(&built);
        Ok(if self.selects(&glob, bare)? {
            bare.to_owned()
        } else {
            built
        })
    }

    /// A name after a glob, as [`name_filled`] makes one. A class that does not compile fills
    /// nothing, and is refused where its rule is compiled.
    pub(crate) fn name_of(&self, glob: &str, may_be: &dyn Fn(char) -> bool) -> (String, bool) {
        name_filled(&self.fill(glob), may_be).unwrap_or_default()
    }

    /// Whether a glob names a capture that has no value, which is refused where its rule is compiled.
    pub(crate) fn is_open(&self, glob: &str) -> bool {
        !captures_in(&self.fill(glob)).is_empty()
    }

    /// `name` with a number, as one of several that an entry is about: at its end, or where one of its
    /// globs has a `*`. `None` where each glob is about one name.
    pub fn numbered(
        &self,
        wanted: Wanted<'_>,
        name: &str,
        number: usize,
    ) -> Result<Option<String>, GlobError> {
        let at_the_end = format!("{name}{number}");
        if self.is_wanted(wanted, &at_the_end)? {
            return Ok(Some(at_the_end));
        }
        self.tried(wanted, Some(number))
    }

    /// Whether an entry is about a name. An empty list leaves out none.
    pub fn is_wanted(&self, wanted: Wanted<'_>, name: &str) -> Result<bool, GlobError> {
        for globs in wanted.left_out.into_iter().flatten() {
            if !globs.list().is_empty() && self.is_selected(Some(globs), name)? {
                return Ok(false);
            }
        }
        self.is_selected(wanted.globs, name)
    }

    /// The type that a member is probed in: any, or one that the globs select.
    pub fn holder_for(&self, globs: &Globs) -> Result<String, GlobError> {
        const ANY: &str = "ZzProbeRepositoryShape";
        if self.is_selected(Some(globs), ANY)? {
            return Ok(ANY.to_owned());
        }
        self.name_for(Wanted::all(Some(globs)), ANY)
    }

    /// A lowered regex with what its groups hold in the path of the probe.
    pub fn regex(&self, lowered: &str) -> String {
        substitute(lowered, &self.found)
    }

    /// Whether one of the globs, if there are any, selects a name.
    pub fn is_selected(&self, globs: Option<&Globs>, name: &str) -> Result<bool, GlobError> {
        let Some(globs) = globs.map(Globs::list).filter(|list| !list.is_empty()) else {
            return Ok(true);
        };
        for glob in globs {
            no_stray_brace(&glob, self.filters)?;
            if self.selects(&self.fill(&glob), name)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn selects(&self, glob: &str, name: &str) -> Result<bool, GlobError> {
        if !captures_in(glob).is_empty() {
            return Ok(false);
        }
        let source = referring_source(glob, &CaptureIndex::new(), self.filters)?;
        Ok(JsRegex::new(&anchored(&source)).is_ok_and(|one| one.test(name)))
    }
}

/// A naming convention: the shape a name must have, a name that does not have it, and how the
/// message describes the shape.
pub(crate) struct Convention {
    pub(crate) source: &'static str,
    pub(crate) violating: &'static str,
    pub(crate) shape: &'static str,
}

pub(crate) fn convention(name: &str) -> Option<Convention> {
    match name {
        "kebab-case" => Some(Convention {
            source: "^[a-z0-9]+(?:-[a-z0-9]+)*$",
            violating: "zzProbeStray",
            shape: "lowercase words joined by hyphens",
        }),
        "camelCase" => Some(Convention {
            source: "^[a-z][a-zA-Z0-9]*$",
            violating: "zz-probe-stray",
            shape: "a lowercase first word, then capitalised ones, with no separators",
        }),
        "PascalCase" => Some(Convention {
            source: "^[A-Z][a-zA-Z0-9]*$",
            violating: "zz-probe-stray",
            shape: "capitalised words with no separators",
        }),
        "snake_case" => Some(Convention {
            source: "^[a-z0-9]+(?:_[a-z0-9]+)*$",
            violating: "zzProbeStray",
            shape: "lowercase words joined by underscores",
        }),
        _ => None,
    }
}

/// The pattern a named convention stands for (`CONVENTIONS[name].source`).
pub fn convention_source(name: &str) -> Option<&'static str> {
    convention(name).map(|one| one.source)
}

/// The three naming forms, as the `name` of a node and the `convention` of a surface rule share
/// them.
#[derive(Clone, Copy)]
pub(crate) enum Naming<'a> {
    Named(&'a str),
    Regex(&'a str),
    Like,
}

impl<'a> From<&'a NamingRule> for Naming<'a> {
    fn from(spec: &'a NamingRule) -> Self {
        match spec {
            NamingRule::Convention(name) => Naming::Named(name),
            NamingRule::Regex { regex, .. } => Naming::Regex(regex),
            NamingRule::Like { .. } => Naming::Like,
        }
    }
}

impl<'a> From<&'a SurfaceConvention> for Naming<'a> {
    fn from(spec: &'a SurfaceConvention) -> Self {
        match spec {
            SurfaceConvention::Named(name) => Naming::Named(name),
            SurfaceConvention::Regex { regex } => Naming::Regex(regex),
        }
    }
}

pub(crate) const VIOLATING_CANDIDATES: [&str; 4] = [
    "zzProbeStray",
    "zz-probe-stray",
    "ZZ_PROBE_STRAY",
    "zz probe.stray",
];

pub(crate) fn violating_sample_for(spec: Naming<'_>, rule_name: &str) -> Result<String, GlobError> {
    match spec {
        Naming::Named(name) => convention(name)
            .map(|one| one.violating.to_owned())
            .ok_or_else(|| GlobError(format!("unknown naming convention \"{name}\""))),
        Naming::Like => Ok("zzprobestray".to_owned()),
        Naming::Regex(regex) => {
            let matcher = JsRegex::new(regex)?;
            VIOLATING_CANDIDATES
                .iter()
                .find(|candidate| !matcher.test(candidate))
                .map(|found| (*found).to_owned())
                .ok_or_else(|| {
                    GlobError(format!(
                        "naming rule \"{rule_name}\" states /{regex}/, which admits every name this compiler can think of. A convention nothing can violate is a rule that never reports."
                    ))
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name_for(glob: &str) -> String {
        let captures: CaptureIndex = [("m".to_owned(), 1), ("s".to_owned(), 2)].into();
        let values = ProbeValues::read("^(.*)/(.*)$", &captures, "alpha/be_ta", Filters::default());
        values
            .name_for(Wanted::all(Some(&Globs::One(glob.to_owned()))), "")
            .unwrap()
    }

    #[test]
    fn a_name_is_built_on_the_match_or_is_the_match() {
        assert_eq!(name_for("find*"), "findZzProbe");
        assert_eq!(name_for("use[A-Z]*"), "useAZzProbe");
        assert_eq!(name_for("unwrap"), "unwrap");
        assert_eq!(name_for("*_handler"), "zz_handler");
        assert_eq!(name_for("{s}_*"), "be_ta_ZzProbe");
        assert_eq!(name_for("{s|pascal}Root"), "BeTaRoot");
        assert_eq!(name_for("{m}2"), "alpha2");
        assert_eq!(name_for("[é]"), "é");
        assert_eq!(name_for("[éa]x"), "ax");
    }
}
