//! The `structure` family, compiled. Evaluation over a walked tree is #166's; the layout check
//! here is the part of `evaluateStructure` its probe needs.

use crate::kernel::errors::PatternInvalid;
use crate::kernel::js_regex::JsRegex;
use crate::kernel::text_regex::TextRegex;
use crate::modules::manifest::domain::glob::CaptureIndex;
use crate::modules::manifest::domain::lower::ANY_FILE;
use crate::modules::manifest::domain::requires::{
    BASE, DIR, by_the_first, content_regex, fill_filtered, stem_of,
};
use crate::modules::manifest::domain::rules::{
    PatternList, StructureConfig, StructureLines, StructureParity,
};
use crate::modules::policy::domain::patterns::{
    Captures, Pattern, any_matches, compile_filled, compile_patterns, first_from_match, matches_any,
};

#[derive(Debug, Clone)]
pub struct CompiledStructureRoot {
    pub name: String,
    pub message: String,
    pub path: Vec<JsRegex>,
    pub probe: String,
}

#[derive(Debug, Clone)]
pub struct CompiledStructureFolder {
    pub name: String,
    pub message: String,
    pub folder: Vec<JsRegex>,
    pub files: Vec<JsRegex>,
    pub probe: String,
}

#[derive(Debug, Clone)]
pub struct CompiledStructureParity {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    pub message: String,
    pub file: Vec<JsRegex>,
    pub file_not: Vec<Pattern>,
    pub requires: Vec<String>,
    /// The group that holds each capture `requires` names, for each pattern of `file`.
    pub captures: Vec<CaptureIndex>,
    /// `requires` starts at the repository's root, as an entry's `paths` do.
    pub from_root: bool,
    /// What the text of each file it asks for must hold.
    pub content: Option<TextRegex>,
    pub probe: String,
}

/// A ceiling on the lines of a file.
#[derive(Debug, Clone)]
pub struct CompiledStructureLines {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    /// The tree node that states it over its own files.
    pub node: String,
    pub message: String,
    pub file: Vec<JsRegex>,
    pub file_not: Vec<Pattern>,
    pub max: usize,
    pub probe: String,
}

impl CompiledStructureLines {
    /// Whether the rule is about a file.
    pub fn selects(&self, file: &str) -> bool {
        first_from_match(&self.file, &self.file_not, file).is_some()
    }
}

#[derive(Debug, Clone)]
pub struct CompiledStructureNaming {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    pub message: String,
    pub file: Vec<JsRegex>,
    pub file_not: Vec<JsRegex>,
    pub subject: usize,
    pub convention: Option<JsRegex>,
    pub same_as: Option<usize>,
    /// The subject is the file's name up to its last dot, and not to its first.
    pub whole: bool,
    pub probe: String,
}

#[derive(Debug, Clone, Default)]
pub struct CompiledStructure {
    pub roots: Vec<CompiledStructureRoot>,
    pub folders: Vec<CompiledStructureFolder>,
    pub parity: Vec<CompiledStructureParity>,
    pub naming: Vec<CompiledStructureNaming>,
    pub lines: Vec<CompiledStructureLines>,
}

fn compiled_content(rule: &StructureParity) -> Result<Option<TextRegex>, PatternInvalid> {
    let compiled = rule.content.as_ref().map(content_regex).transpose();
    compiled.map_err(|error| PatternInvalid {
        rule_name: rule.name.clone(),
        field: "content".to_owned(),
        pattern: error.source_,
        detail: error.detail,
    })
}

fn compile_lines(rule: &StructureLines) -> Result<CompiledStructureLines, PatternInvalid> {
    Ok(CompiledStructureLines {
        name: rule.name.clone(),
        place: rule.place.clone().unwrap_or_else(|| rule.name.clone()),
        node: rule.node.clone(),
        message: rule.message.clone(),
        file: compile_patterns(&rule.name, "file", Some(&rule.file))?,
        file_not: compile_filled(&rule.name, "fileNot", rule.file_not.as_ref())?,
        max: rule.max,
        probe: rule.probe.path.clone(),
    })
}

pub fn compile_structure(config: &StructureConfig) -> Result<CompiledStructure, PatternInvalid> {
    let roots = config
        .roots
        .iter()
        .map(|rule| {
            Ok(CompiledStructureRoot {
                name: rule.name.clone(),
                message: rule.message.clone(),
                path: compile_patterns(&rule.name, "path", Some(&rule.path))?,
                probe: rule.probe.path.clone(),
            })
        })
        .collect::<Result<_, PatternInvalid>>()?;
    let folders = config
        .folders
        .iter()
        .map(|rule| {
            Ok(CompiledStructureFolder {
                name: rule.name.clone(),
                message: rule.message.clone(),
                folder: compile_patterns(&rule.name, "folder", Some(&rule.folder))?,
                files: compile_patterns(&rule.name, "files", Some(&rule.files))?,
                probe: rule.probe.path.clone(),
            })
        })
        .collect::<Result<_, PatternInvalid>>()?;
    let parity = config
        .parity
        .iter()
        .map(|rule| {
            Ok(CompiledStructureParity {
                name: rule.name.clone(),
                place: rule.place.clone().unwrap_or_else(|| rule.name.clone()),
                message: rule.message.clone(),
                file: compile_patterns(&rule.name, "file", Some(&rule.file))?,
                file_not: compile_filled(&rule.name, "fileNot", rule.file_not.as_ref())?,
                requires: rule.requires.clone(),
                captures: rule.captures.clone(),
                from_root: rule.from_root,
                content: compiled_content(rule)?,
                probe: rule.probe.path.clone(),
            })
        })
        .collect::<Result<_, PatternInvalid>>()?;
    let naming = config
        .naming
        .iter()
        .map(|rule| {
            let convention = rule.convention.clone().map(PatternList::One);
            Ok(CompiledStructureNaming {
                name: rule.name.clone(),
                place: rule.place.clone().unwrap_or_else(|| rule.name.clone()),
                message: rule.message.clone(),
                file: compile_patterns(&rule.name, "file", Some(&rule.file))?,
                file_not: compile_patterns(&rule.name, "fileNot", rule.file_not.as_ref())?,
                subject: rule.subject,
                convention: compile_patterns(&rule.name, "convention", convention.as_ref())?
                    .into_iter()
                    .next(),
                same_as: rule.same_as,
                whole: rule.whole,
                probe: rule.probe.path.clone(),
            })
        })
        .collect::<Result<_, PatternInvalid>>()?;
    let lines = config
        .lines
        .iter()
        .map(compile_lines)
        .collect::<Result<_, PatternInvalid>>()?;
    Ok(CompiledStructure {
        roots,
        folders,
        parity,
        naming,
        lines,
    })
}

pub fn dirname_of(file: &str) -> &str {
    file.rfind('/')
        .and_then(|cut| file.get(..cut))
        .unwrap_or("")
}

pub fn basename_of(file: &str) -> &str {
    file.rfind('/')
        .and_then(|cut| file.get(cut + 1..))
        .unwrap_or(file)
}

fn resolve_sibling(folder: &str, relative: &str) -> String {
    let mut segments: Vec<&str> = if folder.is_empty() {
        Vec::new()
    } else {
        folder.split('/').collect()
    };
    for segment in relative.split('/') {
        if segment == ".." {
            segments.pop();
        } else if segment != "." && !segment.is_empty() {
            segments.push(segment);
        }
    }
    segments.join("/")
}

/// `siblingsOf`: each template, `{base}` filled, resolved against the file's folder.
pub fn siblings_of(templates: &[String], file: &str) -> Vec<String> {
    let base = stem_of(file);
    let folder = dirname_of(file);
    templates
        .iter()
        .map(|template| resolve_sibling(folder, &template.replace("{base}", base)))
        .collect()
}

/// The first pattern of the rule that matches a file, and what it captured.
fn read_off(rule: &CompiledStructureParity, file: &str) -> Option<(usize, Captures)> {
    let mut patterns = rule.file.iter().enumerate();
    patterns.find_map(|(at, pattern)| Some((at, pattern.exec(file)?)))
}

/// Whether a rule is about a file: one of its patterns matches, and no exception does.
pub fn owes(rule: &CompiledStructureParity, file: &str) -> bool {
    read_off(rule, file).is_some_and(|(at, found)| {
        let found = by_the_first(&rule.captures, at, found);
        !matches_any(&rule.file_not, &found, file)
    })
}

/// The paths a rule says a file owes, by the captures of the first pattern that matches it.
pub fn required_siblings_of(rule: &CompiledStructureParity, file: &str) -> Vec<String> {
    let base = stem_of(file);
    let folder = dirname_of(file);
    let read = read_off(rule, file).and_then(|(at, found)| Some((found, rule.captures.get(at)?)));
    let value = |name: &str| match name {
        BASE => Some(base.to_owned()),
        DIR if rule.from_root => Some(folder.to_owned()),
        _ => {
            let (found, captures) = read.as_ref()?;
            found.get(*captures.get(name)?).cloned().flatten()
        }
    };
    let from = if rule.from_root { "" } else { folder };
    rule.requires
        .iter()
        .map(|template| resolve_sibling(from, &fill_filtered(template, &value)))
        .collect()
}

/// What a naming rule read off a file: the subject, and what it must equal.
pub struct NamingMatch {
    pub subject: String,
    pub expected: Option<String>,
    pub comparing: bool,
}

pub fn first_naming_match(rule: &CompiledStructureNaming, file: &str) -> Option<NamingMatch> {
    rule.file.iter().find_map(|pattern| {
        let found = pattern.exec(file)?;
        let subject = found.get(rule.subject).cloned().flatten()?;
        Some(NamingMatch {
            subject,
            expected: rule
                .same_as
                .and_then(|index| found.get(index).cloned().flatten()),
            comparing: rule.same_as.is_some(),
        })
    })
}

pub fn naming_satisfied(rule: &CompiledStructureNaming, named: &NamingMatch) -> bool {
    if named.comparing {
        return named.expected.as_ref() == Some(&named.subject);
    }
    rule.convention
        .as_ref()
        .is_none_or(|convention| convention.test(&named.subject))
}

/// The layout half of `evaluateStructure`: which folder or root rule names this file, if any.
pub fn layout_rule_reporting<'s>(structure: &'s CompiledStructure, file: &str) -> Option<&'s str> {
    let folder = dirname_of(file);
    let basename = basename_of(file);
    let governing: Vec<&CompiledStructureFolder> = structure
        .folders
        .iter()
        .filter(|rule| any_matches(&rule.folder, folder))
        .collect();
    if let Some(first) = governing.first() {
        if governing
            .iter()
            .any(|rule| any_matches(&rule.files, basename))
        {
            return None;
        }
        return Some(&first.name);
    }
    structure
        .roots
        .iter()
        .find(|root| any_matches(&root.path, file))
        .map(|root| root.name.as_str())
}

/// What `evaluateStructure` reports for a file with parity left out (so no file system is
/// consulted): the names of the naming rules it breaks, then the layout rule, if any.
pub fn rules_reporting_without_parity<'s>(
    structure: &'s CompiledStructure,
    file: &str,
) -> Vec<&'s str> {
    let mut out: Vec<&str> = structure
        .naming
        .iter()
        .filter(|rule| {
            !any_matches(&rule.file_not, file)
                && first_naming_match(rule, file)
                    .is_some_and(|named| !naming_satisfied(rule, &named))
        })
        .map(|rule| rule.name.as_str())
        .collect();
    out.extend(layout_rule_reporting(structure, file));
    out
}

/// Every naming, parity, folder and root rule must report its own probe.
pub fn structure_rules_failing_their_probe(structure: &CompiledStructure) -> Vec<String> {
    let mut failing = Vec::new();
    for rule in &structure.naming {
        let named = first_naming_match(rule, &rule.probe);
        if named.is_none_or(|named| naming_satisfied(rule, &named))
            || any_matches(&rule.file_not, &rule.probe)
        {
            failing.push(rule.place.clone());
        }
    }
    for rule in &structure.parity {
        let selects = owes(rule, &rule.probe);
        // A path of an entry may lead back to the file, which is always there, whatever it holds. What
        // proves a `content` is an empty file at the path.
        let content = rule.content.as_ref();
        let demands = content.is_none_or(|one| !one.is_match(""))
            && required_siblings_of(rule, &rule.probe).iter().any(|one| {
                !one.is_empty() && (!rule.from_root || content.is_some() || *one != rule.probe)
            });
        if !selects || !demands {
            failing.push(rule.place.clone());
        }
    }
    // One line more than the ceiling is over it in any file: what is left to prove is that it has one.
    let lines = structure.lines.iter();
    failing.extend(
        lines
            .filter(|rule| !rule.selects(&rule.probe))
            .map(|rule| rule.place.clone()),
    );
    // As the TypeScript check does: a folder rule's probe passes when anything but parity
    // reports it, a naming rule included.
    for rule in &structure.folders {
        if rule
            .files
            .iter()
            .any(|pattern| pattern.source() == ANY_FILE)
        {
            continue;
        }
        let governs = any_matches(&rule.folder, dirname_of(&rule.probe));
        if !governs || rules_reporting_without_parity(structure, &rule.probe).is_empty() {
            failing.push(rule.name.clone());
        }
    }
    for rule in &structure.roots {
        if !rules_reporting_without_parity(structure, &rule.probe).contains(&rule.name.as_str()) {
            failing.push(rule.name.clone());
        }
    }
    failing
}

#[cfg(test)]
mod tests {
    use super::{
        CompiledStructure, CompiledStructureFolder, CompiledStructureNaming,
        structure_rules_failing_their_probe,
    };
    use crate::kernel::js_regex::JsRegex;

    fn regex(source: &str) -> JsRegex {
        JsRegex::new(source).unwrap()
    }

    #[test]
    fn a_folder_probe_a_naming_rule_reports_is_not_vacuous() {
        // Two folder rules govern `src`, and one admits the probe's name, so the layout says
        // nothing; the naming rule reports it, which is enough, as it is in the TypeScript check.
        let folder = |name: &str, files: &str| CompiledStructureFolder {
            name: name.to_owned(),
            message: String::new(),
            folder: vec![regex("^src$")],
            files: vec![regex(files)],
            probe: "src/zzprobe-stray.ts".to_owned(),
        };
        let mut structure = CompiledStructure {
            folders: vec![
                folder("src/layout", "^index\\.ts$"),
                folder("src/other", "^.*\\.ts$"),
            ],
            ..CompiledStructure::default()
        };
        assert_eq!(
            structure_rules_failing_their_probe(&structure),
            ["src/layout", "src/other"]
        );
        structure.naming.push(CompiledStructureNaming {
            name: "src/naming".to_owned(),
            place: "src/naming".to_owned(),
            message: String::new(),
            file: vec![regex("^src/([^/.]+)[^/]*$")],
            file_not: Vec::new(),
            subject: 1,
            convention: Some(regex("^[a-z]+$")),
            same_as: None,
            whole: false,
            probe: "src/zzProbe.ts".to_owned(),
        });
        assert!(structure_rules_failing_their_probe(&structure).is_empty());
    }
}
