//! The patterns that name symbols: a glob over the `::` segments of a path below an import's target.
//! `**` is no segment or more, `*` is within one, and `\*` is a glob import, as `use a::b::*` is.

use crate::kernel::facts::GLOB_IMPORT;
use crate::modules::manifest::domain::filters::Filters;
use crate::modules::manifest::domain::glob::{
    CaptureIndex, GlobError, Token, anchored, name_source, tokens,
};
use crate::modules::manifest::domain::manifest::Globs;
use crate::modules::manifest::domain::probe::class_takes;
use crate::modules::manifest::domain::probe_names::{ProbeValues, Wanted};

/// A character of a segment, and one of a segment that is no glob import.
const ANY: &str = "(?:(?!::).)";
const ANY_NAMED: &str = r"(?:(?!::)[^\\])";

/// A glob import, as a regex.
const A_GLOB: &str = r"\\\*";

/// What a list of patterns does with the paths it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Naming {
    /// `symbols`: refuses a path that one matches, or a leading part of it.
    Refused,
    /// `symbolsNot`: lets go only a path that one matches whole.
    LetGo,
}

enum Part<'p> {
    /// `**`
    Any,
    /// `\*`
    Glob,
    Name(&'p str),
}

/// The pattern as a path, where it is written as code is: a call, or with dots. What a `[…]` holds is
/// a class.
fn as_a_path(pattern: &str) -> Option<String> {
    let mut depth = 0_usize;
    let mut out = String::new();
    for one in pattern.chars() {
        match one {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        match one {
            '.' if depth == 0 => out.push_str("::"),
            '(' | ')' if depth == 0 => {}
            _ => out.push(one),
        }
    }
    (out != pattern).then_some(out)
}

/// Why no name meets a class of the pattern, where that is so: `!` leaves nothing out, and a name has
/// letters, digits, `_` and `$`. A class that does not compile is refused as that.
pub fn class_refused(pattern: &str) -> Option<String> {
    let is_of_a_name = |one: char| one.is_ascii_alphanumeric() || matches!(one, '_' | '$');
    tokens(pattern).iter().find_map(|token| {
        let class = match token {
            Token::Class(class) => class,
            Token::Literal(_)
            | Token::Capture(..)
            | Token::DoubleStar
            | Token::Star
            | Token::Question => return None,
        };
        if class.starts_with("[!") {
            let write = pattern.replace("[!", "[^");
            return Some(format!(
                "and `{class}` takes a `!`, which no name has, and leaves nothing out. A class of all but what it lists begins with a `^`: write \"{write}\"."
            ));
        }
        // Of what is beyond ASCII a class is not tried with any.
        let may_be_beyond = class.starts_with("[^") || !class.is_ascii();
        let is_met = may_be_beyond || class_takes(class, &is_of_a_name).unwrap_or(true);
        (!is_met).then(|| format!("and no name has a character that `{class}` takes."))
    })
}

/// The segments of a pattern, or why it can be about no path.
fn parts(pattern: &str) -> Result<Vec<Part<'_>>, String> {
    let refused = |why: &str| Err(format!("writes \"{pattern}\", {why}"));
    if let Some(path) = as_a_path(pattern) {
        return refused(&format!(
            "and no name has a `.` or a `(` in it. Write \"{path}\", or the last name alone where an import names no path."
        ));
    }
    if let Some(why) = class_refused(pattern) {
        return refused(&why);
    }
    let written: Vec<&str> = pattern.split("::").collect();
    let last = written.len() - 1;
    let mut out = Vec::new();
    for (at, one) in written.into_iter().enumerate() {
        let part = match one {
            "" => return refused("which has a segment with no name in it."),
            "**" => Part::Any,
            GLOB_IMPORT if at == last => Part::Glob,
            GLOB_IMPORT => {
                return refused("and a glob import, `\\*`, is the end of a path. Write it last.");
            }
            one if one.contains("**") => {
                return refused(
                    "and `**` is a segment of its own, for none or more. Write `*` for a part of a name.",
                );
            }
            one if one.contains('\\') => {
                return refused(
                    "and a `\\` stands only in `\\*`, a segment of its own, for a glob import.",
                );
            }
            one if one.contains(':') => return refused("and segments are parted by `::`."),
            one => Part::Name(one),
        };
        // `**::**` is `**`.
        if !matches!((&part, out.last()), (Part::Any, Some(Part::Any))) {
            out.push(part);
        }
    }
    Ok(out)
}

/// Whether a pattern is about more than one name: a path below it, or a glob import. A language
/// whose imports name nothing deeper has no such thing.
pub fn is_about_paths(pattern: &str) -> bool {
    pattern.contains("::") || pattern == GLOB_IMPORT
}

/// The regex of some segments, each but the last with its `::`, as text that goes on with another.
fn leading(sources: &[Option<String>]) -> String {
    sources
        .iter()
        .map(|one| match one {
            Some(name) => format!("{name}::"),
            None => format!("(?:{ANY}+::)*"),
        })
        .collect()
}

/// The regex of each segment, none for a `**`.
fn sources_of(
    parts: &[Part<'_>],
    any: &'static str,
    captures: &CaptureIndex,
    filters: Filters<'_>,
) -> Result<Vec<Option<String>>, GlobError> {
    let source = |part: &Part<'_>| match part {
        Part::Any => Ok(None),
        Part::Glob => Ok(Some(A_GLOB.to_owned())),
        Part::Name(name) => name_source(name, any, captures, filters).map(Some),
    };
    parts.iter().map(source).collect()
}

/// A pattern lowered to a regex over a whole path, or why it can be about none.
pub fn symbol_source(
    pattern: &str,
    naming: Naming,
    captures: &CaptureIndex,
    filters: Filters<'_>,
) -> Result<Result<String, String>, GlobError> {
    let parts = match parts(pattern) {
        Ok(parts) => parts,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let any = match naming {
        Naming::Refused => ANY,
        Naming::LetGo => ANY_NAMED,
    };
    let sources = sources_of(&parts, any, captures, filters)?;
    let (last, before) = match sources.split_last() {
        Some((last, before)) => (last.clone(), before),
        None => (None, &[][..]),
    };
    let whole = match (last, before.split_last()) {
        (Some(last), _) => format!("{}{last}", leading(before)),
        (None, None) => ".*".to_owned(),
        (None, Some((name, rest))) => format!(
            "{}{}(?:::.*)?",
            leading(rest),
            name.clone().unwrap_or_default()
        ),
    };
    Ok(Ok(anchored(&match naming {
        Naming::Refused => format!("{whole}(?:::.*)?"),
        Naming::LetGo => whole,
    })))
}

/// The glob imports that may bring in a name the pattern refuses, as a regex over a whole path. None
/// for a pattern about glob imports alone, and for one that can be about no path.
pub fn glob_bringing_source(
    pattern: &str,
    captures: &CaptureIndex,
    filters: Filters<'_>,
) -> Result<Option<String>, GlobError> {
    let parts = parts(pattern).unwrap_or_default();
    let sources = sources_of(&parts, ANY, captures, filters)?;
    let mut all = Vec::new();
    for at in 0..parts.len() {
        let below = parts.get(at..).unwrap_or_default();
        if below.iter().any(|one| matches!(one, Part::Name(_))) {
            let above = leading(sources.get(..at).unwrap_or_default());
            all.push(format!("{above}{A_GLOB}"));
        }
    }
    Ok((!all.is_empty()).then(|| anchored(&format!("(?:{})", all.join("|")))))
}

/// A path that a pattern of `symbols` is about: `zzprobe` for a `**`.
pub fn symbol_selected(pattern: &str, at_probe: &ProbeValues<'_>) -> Result<String, GlobError> {
    let mut out = Vec::new();
    for part in parts(pattern).unwrap_or_default() {
        out.push(match part {
            Part::Any => "zzprobe".to_owned(),
            Part::Glob => GLOB_IMPORT.to_owned(),
            Part::Name(name) => {
                let name = Globs::One(name.to_owned());
                at_probe.name_for(Wanted::all(Some(&name)), "zzprobe")?
            }
        });
    }
    Ok(out.join("::"))
}

#[cfg(test)]
mod tests {
    use super::{Naming, glob_bringing_source, symbol_source};
    use crate::kernel::js_regex::JsRegex;
    use crate::modules::manifest::domain::filters::Filters;
    use crate::modules::manifest::domain::glob::CaptureIndex;

    fn matched(pattern: &str, naming: Naming, paths: &[&str]) -> Vec<String> {
        let source = symbol_source(pattern, naming, &CaptureIndex::new(), Filters::default());
        let regex = JsRegex::new(&source.unwrap().unwrap()).unwrap();
        let held = paths.iter().filter(|one| regex.test(one));
        held.map(|one| (*one).to_owned()).collect()
    }

    #[test]
    fn symbols_refuse_a_path_by_a_leading_part_of_it() {
        let of = |pattern: &str, paths: &[&str]| matched(pattern, Naming::Refused, paths);
        let paths = [
            "fs",
            "fs::read",
            "fs::File::open",
            "fsx",
            "a::fs",
            r"fs::\*",
        ];
        assert_eq!(
            of("fs::**", &paths),
            ["fs", "fs::read", "fs::File::open", r"fs::\*"]
        );
        let paths = [
            "io::stdin",
            "io::stdin::lock",
            "io::stdinx",
            "io",
            "io::Read",
        ];
        assert_eq!(of("io::stdin", &paths), ["io::stdin", "io::stdin::lock"]);
        let paths = ["make", "a::make", "a::b::make::new", "a::makes", "remake"];
        assert_eq!(
            of("**::make", &paths),
            ["make", "a::make", "a::b::make::new"]
        );
        let paths = ["ALive", "a::ALive", "a::ALive::new", "a::Lively", "Live"];
        assert_eq!(
            of("**::*Live", &paths),
            ["ALive", "a::ALive", "a::ALive::new", "Live"]
        );
        assert_eq!(of("*", &["a", "a::b", r"\*"]), ["a", "a::b", r"\*"]);
        assert_eq!(of("**", &["a", "a::b", r"a::\*"]), ["a", "a::b", r"a::\*"]);
    }

    #[test]
    fn symbols_refuse_a_glob_import_that_may_bring_in_the_name() {
        let of = |pattern: &str, paths: &[&str]| {
            let source = glob_bringing_source(pattern, &CaptureIndex::new(), Filters::default());
            let regex = JsRegex::new(&source.unwrap().unwrap()).unwrap();
            let held = paths.iter().filter(|one| regex.test(one));
            held.map(|one| (*one).to_owned()).collect::<Vec<_>>()
        };
        let globs = [r"\*", r"time::\*", r"time::SystemTime::\*", r"fs::\*"];
        assert_eq!(
            of("time::SystemTime::now", &globs),
            [r"\*", r"time::\*", r"time::SystemTime::\*"]
        );
        assert_eq!(of("**::make", &globs), globs);
        assert_eq!(of("fs::**", &globs), [r"\*"]);
    }

    #[test]
    fn a_pattern_over_glob_imports_is_about_them_and_no_name() {
        let of = |pattern: &str, paths: &[&str]| matched(pattern, Naming::Refused, paths);
        assert_eq!(of(r"\*", &[r"\*", r"a::\*", "a"]), [r"\*"]);
        assert_eq!(of(r"**::\*", &[r"\*", r"a::\*", "a::b"]), [r"\*", r"a::\*"]);
        for pattern in [r"\*", r"**::\*"] {
            let source = glob_bringing_source(pattern, &CaptureIndex::new(), Filters::default());
            assert_eq!(source.unwrap(), None, "{pattern}");
        }
    }

    #[test]
    fn symbols_not_let_go_a_whole_path_alone() {
        let of = |pattern: &str, paths: &[&str]| matched(pattern, Naming::LetGo, paths);
        let paths = ["Client", "Client::new", "zz::Client", "Clients", r"\*"];
        assert_eq!(of("Client", &paths), ["Client"]);
        assert_eq!(of("Client::**", &paths), ["Client", "Client::new"]);
        assert_eq!(of("*", &paths), ["Client", "Clients"]);
        assert_eq!(of(r"\*", &paths), [r"\*"]);
        assert_eq!(of("a::*", &["a::b", r"a::\*"]), ["a::b"]);
        assert_eq!(of("a::**", &["a::b", r"a::\*"]), ["a::b", r"a::\*"]);
    }

    #[test]
    fn a_pattern_that_can_be_about_no_path_is_refused() {
        for pattern in ["", "a::", "::a", "a**", r"\*::a", r"a\b", "a:b", r"a\*"] {
            let read = symbol_source(
                pattern,
                Naming::Refused,
                &CaptureIndex::new(),
                Filters::default(),
            );
            let refused = read.unwrap().unwrap_err();
            assert!(refused.starts_with("writes "), "{pattern}: {refused}");
        }
    }
}
