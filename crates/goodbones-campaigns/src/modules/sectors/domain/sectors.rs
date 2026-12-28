//! A sector is the thing that moves through a campaign's phases as one (`core/sectors.ts`). It
//! is never listed in the manifest: the code births it, through the campaign's perimeter, and
//! this module is where that reading happens.

use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::js_text::is_js_whitespace;
use goodbones_core::kernel::ordering::compare_utf16;
use goodbones_core::kernel::violation::Violation;
use goodbones_core::modules::manifest::domain::glob::{
    CaptureIndex, GlobOptions, ended, glob_to_regex_source, prefixed,
};
use indexmap::IndexMap;
use thiserror::Error;

use crate::modules::detectors::domain::compile::{CompiledCampaign, CompiledPerimeter};
use crate::modules::detectors::domain::evaluate::EvaluationError;

/// The one sector a campaign with no perimeter has: the whole scope.
pub const IMPLICIT_SECTOR: &str = "scope";
/// What no sector has claimed.
pub const LEGACY_SECTOR: &str = "legacy";
/// What every sector shares: the files a campaign's `shared` names.
pub const SHARED_SECTOR: &str = "shared";
/// A sector's own holdout (`holdout: sector`): the sector itself.
pub const SECTOR_HOLDOUT: &str = "~";

/// Whether the name is the shared files' in this campaign.
pub fn is_shared(rule: &CompiledCampaign, name: &str) -> bool {
    rule.shared.is_some() && name == SHARED_SECTOR
}

/// What the discovery cannot answer, which the oracle throws.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SectorError {
    #[error("{0}")]
    Thrown(String),
    #[error("{0}")]
    Evaluation(#[from] EvaluationError),
}

/// Whether the perimeter would claim a path for a sector: asked of a path the tree no longer
/// has.
#[derive(Debug, Clone)]
pub enum Holds {
    Always,
    File(String),
    Glob {
        patterns: Vec<JsRegex>,
        name: String,
    },
    Marker {
        folder: String,
        owns_empty: bool,
        patterns: Vec<JsRegex>,
        marker: String,
    },
    Under(String),
    Either(Box<Holds>, Box<Holds>),
}

impl Holds {
    pub fn test(&self, file: &str) -> bool {
        match self {
            Holds::Always => true,
            Holds::File(one) => one == file,
            Holds::Glob { patterns, name } => patterns
                .iter()
                .any(|pattern| glob_sector_name(pattern, file).as_deref() == Some(name)),
            Holds::Marker {
                folder,
                owns_empty,
                patterns,
                marker,
            } => {
                (*owns_empty && under(folder, file))
                    || patterns.iter().any(|pattern| pattern.test(file))
                    || file == marker
            }
            Holds::Under(root) => under(root, file),
            Holds::Either(left, right) => left.test(file) || right.test(file),
        }
    }
}

/// The declaration a `match` sector is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclarationOf {
    pub file: String,
    pub anchor: String,
}

/// `Sector`.
#[derive(Debug, Clone)]
pub struct Sector {
    pub name: String,
    /// Repo-relative without a trailing slash; `""` is the repository. The first is primary.
    pub roots: Vec<String>,
    pub files: Vec<String>,
    pub marker: Option<String>,
    pub declaration: Option<DeclarationOf>,
    pub unmatched_owns: Option<Vec<String>>,
    pub holds: Option<Holds>,
}

impl Sector {
    fn plain(name: String, roots: Vec<String>, files: Vec<String>) -> Self {
        Self {
            name,
            roots,
            files,
            marker: None,
            declaration: None,
            unmatched_owns: None,
            holds: None,
        }
    }
}

#[derive(Debug, Clone)]
struct Claim {
    sector: String,
}

/// Files two sectors claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drift {
    pub file: String,
    pub sectors: Vec<String>,
}

/// `SectorIndex`.
#[derive(Debug, Clone)]
pub struct SectorIndex {
    pub sectors: IndexMap<String, Sector>,
    /// Files in the scope no sector claims.
    pub legacy: Vec<String>,
    /// Files in the scope the campaign's `shared` names.
    pub shared: Vec<String>,
    pub drift: Vec<Drift>,
    seen: std::collections::HashSet<String>,
    claims: IndexMap<String, Vec<Claim>>,
    legacy_patterns: Option<Vec<JsRegex>>,
    by_match: bool,
}

impl SectorIndex {
    fn legacy_of(&self, file: &str) -> Option<String> {
        match &self.legacy_patterns {
            None => Some(LEGACY_SECTOR.to_owned()),
            Some(patterns) => patterns
                .iter()
                .any(|pattern| pattern.test(file))
                .then(|| LEGACY_SECTOR.to_owned()),
        }
    }

    /// The sector a file is in, the legacy, the shared files, or `None` outside the campaign.
    pub fn sector_of(&self, file: &str) -> Option<String> {
        if self.shared.iter().any(|one| one == file) {
            return Some(SHARED_SECTOR.to_owned());
        }
        if !self.seen.contains(file) {
            return None;
        }
        if let Some(first) = self.claims.get(file).and_then(|claimed| claimed.first()) {
            return Some(first.sector.clone());
        }
        self.legacy_of(file)
    }

    /// The sector a hit is in: for a `match` perimeter, the one whose anchor it carries, else
    /// the file's only sector, else the legacy.
    pub fn sector_of_hit(&self, file: &str, subject: Option<&str>) -> Option<String> {
        if !self.by_match || self.shared.iter().any(|one| one == file) {
            return self.sector_of(file);
        }
        let claimed: &[Claim] = self.claims.get(file).map_or(&[], Vec::as_slice);
        if let Some(subject) = subject {
            let anchor = subject.split('#').next().unwrap_or(subject);
            let own = claimed.iter().find(|one| {
                self.sectors
                    .get(&one.sector)
                    .and_then(|sector| sector.declaration.as_ref())
                    .is_some_and(|declaration| declaration.anchor == anchor)
            });
            if let Some(own) = own {
                return Some(own.sector.clone());
            }
        }
        if let [only] = claimed {
            return Some(only.sector.clone());
        }
        self.legacy_of(file)
    }
}

/// What a marker file says about its sector.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SectorMarker {
    pub name: Option<String>,
    pub owns: Option<Vec<String>>,
}

/// `'…'` with `\x` escapes, as the marker reader rewrites to a JSON string.
fn single_quoted_at(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut at = start + 1;
    let mut inner = String::new();
    loop {
        let one = *chars.get(at)?;
        match one {
            '\'' => return Some((inner, at + 1)),
            '\\' => {
                let next = *chars.get(at + 1)?;
                // `.` matches no line terminator.
                if matches!(next, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                    return None;
                }
                inner.push(one);
                inner.push(next);
                at += 2;
            }
            other => {
                inner.push(other);
                at += 1;
            }
        }
    }
}

fn is_identifier_start(one: char) -> bool {
    one.is_ascii_alphabetic() || one == '_' || one == '$'
}

fn is_identifier_part(one: char) -> bool {
    one.is_ascii_alphanumeric() || one == '_' || one == '$'
}

/// The three rewrites that make a person's object literal JSON.
fn as_json_literal(literal: &str) -> String {
    let chars: Vec<char> = literal.chars().collect();
    // 1. Single-quoted strings become JSON strings.
    let mut quoted: Vec<char> = Vec::new();
    let mut at = 0;
    while let Some(one) = chars.get(at) {
        if *one == '\''
            && let Some((inner, next)) = single_quoted_at(&chars, at)
        {
            quoted.extend(serde_json::Value::String(inner).to_string().chars());
            at = next;
            continue;
        }
        quoted.push(*one);
        at += 1;
    }
    // 2. Unquoted keys after `{` or `,` are quoted.
    let mut keyed: Vec<char> = Vec::new();
    let mut at = 0;
    while let Some(one) = quoted.get(at) {
        if matches!(one, '{' | ',') {
            let mut cursor = at + 1;
            while quoted
                .get(cursor)
                .is_some_and(|next| is_js_whitespace(*next))
            {
                cursor += 1;
            }
            let key_start = cursor;
            if quoted
                .get(cursor)
                .is_some_and(|next| is_identifier_start(*next))
            {
                cursor += 1;
                while quoted
                    .get(cursor)
                    .is_some_and(|next| is_identifier_part(*next))
                {
                    cursor += 1;
                }
                let key_end = cursor;
                while quoted
                    .get(cursor)
                    .is_some_and(|next| is_js_whitespace(*next))
                {
                    cursor += 1;
                }
                if quoted.get(cursor) == Some(&':') {
                    keyed.extend(quoted.get(at..key_start).into_iter().flatten());
                    keyed.push('"');
                    keyed.extend(quoted.get(key_start..key_end).into_iter().flatten());
                    keyed.push('"');
                    keyed.push(':');
                    at = cursor + 1;
                    continue;
                }
            }
        }
        keyed.push(*one);
        at += 1;
    }
    // 3. Trailing commas go.
    let mut out = String::new();
    let mut at = 0;
    while let Some(one) = keyed.get(at) {
        if *one == ',' {
            let mut cursor = at + 1;
            while keyed
                .get(cursor)
                .is_some_and(|next| is_js_whitespace(*next))
            {
                cursor += 1;
            }
            if let Some(close) = keyed.get(cursor).filter(|next| matches!(next, '}' | ']')) {
                out.push(*close);
                at = cursor + 1;
                continue;
            }
        }
        out.push(*one);
        at += 1;
    }
    out
}

/// `parseSectorMarker`: the exported `sector` object of a marker's text, read without running
/// anything. `Ok(None)` when the file exports none; `Err` is the sentence the oracle throws.
pub fn parse_sector_marker(text: &str) -> Result<Option<SectorMarker>, String> {
    let Ok(export) = JsRegex::new(r"export\s+const\s+sector(?:\s*:[^=]*)?\s*=\s*\{") else {
        return Ok(None);
    };
    let Some(found) = export.group_range(text, 0) else {
        return Ok(None);
    };
    let start = found.end.saturating_sub(1);
    let mut depth = 0_i64;
    let mut end = None;
    for (offset, one) in text.get(start..).unwrap_or("").char_indices() {
        if one == '{' {
            depth += 1;
        } else if one == '}' {
            depth -= 1;
            if depth == 0 {
                end = Some(start + offset);
                break;
            }
        }
    }
    let Some(end) = end else {
        return Err("the `sector` object's braces do not balance".to_owned());
    };
    let literal = as_json_literal(text.get(start..=end).unwrap_or(""));
    let parsed: serde_json::Value = serde_json::from_str(&literal).map_err(|cause| {
        format!("the `sector` object is not a plain literal: SyntaxError: {cause}")
    })?;
    let Some(record) = parsed.as_object() else {
        return Err("the `sector` export is not an object".to_owned());
    };
    let name = match record.get("name") {
        None => None,
        Some(serde_json::Value::String(one)) => Some(one.clone()),
        Some(_) => return Err("the `sector` object's `name` is not a string".to_owned()),
    };
    let owns = match record.get("owns") {
        None => None,
        Some(serde_json::Value::Array(items)) if items.iter().all(serde_json::Value::is_string) => {
            Some(
                items
                    .iter()
                    .filter_map(|one| one.as_str().map(ToOwned::to_owned))
                    .collect(),
            )
        }
        Some(_) => return Err("the `sector` object's `owns` is not a list of globs".to_owned()),
    };
    Ok(Some(SectorMarker { name, owns }))
}

pub fn folder_of(file: &str) -> &str {
    file.rfind('/').and_then(|at| file.get(..at)).unwrap_or("")
}

fn basename_of(file: &str) -> &str {
    file.rfind('/')
        .and_then(|at| file.get(at + 1..))
        .unwrap_or(file)
}

/// The path without its extension — a `file` sector's identity.
pub fn without_extension(file: &str) -> String {
    let base = basename_of(file);
    match base.rfind('.') {
        None | Some(0) => file.to_owned(),
        Some(dot) => file
            .get(..file.len() - (base.len() - dot))
            .unwrap_or(file)
            .to_owned(),
    }
}

/// The fixed prefix of a glob, cut at a folder boundary.
pub fn fixed_prefix_of(glob: &str) -> String {
    let fixed = glob
        .find(['*', '?', '[', '{'])
        .and_then(|at| glob.get(..at))
        .unwrap_or(glob);
    fixed
        .rfind('/')
        .and_then(|cut| fixed.get(..cut))
        .unwrap_or("")
        .to_owned()
}

pub fn under(root: &str, file: &str) -> bool {
    root.is_empty()
        || file == root
        || file
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// A glob perimeter's sector name for a file: the match, its trailing slash dropped.
fn glob_sector_name(pattern: &JsRegex, file: &str) -> Option<String> {
    let found = pattern.exec(file)?;
    let whole = found.first().cloned().flatten().unwrap_or_default();
    Some(whole.strip_suffix('/').unwrap_or(&whole).to_owned())
}

/// `globToRegExp`: a repo-relative glob a marker's `owns` lists, compiled as the manifest's own.
pub fn glob_to_regexp(glob: &str) -> Result<JsRegex, String> {
    let options = GlobOptions::referring(1);
    let compiled =
        glob_to_regex_source(glob, &CaptureIndex::new(), options).map_err(|error| error.0)?;
    JsRegex::new(&ended(&prefixed(&compiled.source)))
        .map_err(|error| format!("SyntaxError: {error}"))
}

/// A project of the workspace, for an `nx` perimeter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub root: String,
}

/// The anchors a `match` perimeter's detector finds in one file.
pub type PerimeterMatches<'d> = dyn Fn(&str) -> Result<Vec<String>, EvaluationError> + 'd;

/// `SectorDiscovery`.
pub struct SectorDiscovery<'d> {
    /// The files in the campaign's scope, repo-relative.
    pub files: &'d [String],
    pub read_text: &'d dyn Fn(&str) -> Option<String>,
    /// For a `match` perimeter: the anchors the perimeter's detector finds in one file.
    pub perimeter_matches: Option<&'d PerimeterMatches<'d>>,
    /// For an `nx` perimeter: the workspace's projects.
    pub projects: &'d [Project],
}

fn sorted(mut files: Vec<String>) -> Vec<String> {
    files.sort_by(|left, right| compare_utf16(left, right));
    files
}

struct Discovery<'r> {
    rule: &'r CompiledCampaign,
    sectors: IndexMap<String, Sector>,
    claims: IndexMap<String, Vec<Claim>>,
}

impl Discovery<'_> {
    fn add(&mut self, sector: Sector) -> Result<(), SectorError> {
        if self.rule.shared.is_some() && sector.name == SHARED_SECTOR {
            return Err(SectorError::Thrown(format!(
                "a sector is named \"{SHARED_SECTOR}\", which the campaign keeps for the files its `shared` names. Give the sector another name."
            )));
        }
        for file in &sector.files {
            self.claims.entry(file.clone()).or_default().push(Claim {
                sector: sector.name.clone(),
            });
        }
        let merged = match self.sectors.get(&sector.name) {
            None => sector,
            Some(known) => {
                let mut roots = known.roots.clone();
                for root in &sector.roots {
                    if !roots.contains(root) {
                        roots.push(root.clone());
                    }
                }
                let mut files = known.files.clone();
                for file in &sector.files {
                    if !files.contains(file) {
                        files.push(file.clone());
                    }
                }
                let mut unmatched = known.unmatched_owns.clone().unwrap_or_default();
                unmatched.extend(sector.unmatched_owns.clone().unwrap_or_default());
                let never = || Holds::Glob {
                    patterns: Vec::new(),
                    name: String::new(),
                };
                Sector {
                    roots,
                    files: sorted(files),
                    unmatched_owns: Some(unmatched),
                    holds: Some(Holds::Either(
                        Box::new(known.holds.clone().unwrap_or_else(never)),
                        Box::new(sector.holds.clone().unwrap_or_else(never)),
                    )),
                    ..known.clone()
                }
            }
        };
        self.sectors.insert(merged.name.clone(), merged);
        Ok(())
    }
}

/// The sector a marker file births: named by the marker or its folder, over the folder and what
/// it `owns`.
fn marker_sector(
    marker: &str,
    files: &[String],
    input: &SectorDiscovery<'_>,
) -> Result<Sector, SectorError> {
    let text = (input.read_text)(marker).unwrap_or_default();
    let read = parse_sector_marker(&text).map_err(|cause| {
        SectorError::Thrown(format!(
            "the sector marker {marker} does not read: Error: {cause}"
        ))
    })?;
    let folder = folder_of(marker).to_owned();
    let name = read
        .as_ref()
        .and_then(|one| one.name.clone())
        .unwrap_or_else(|| {
            if folder.is_empty() {
                ".".to_owned()
            } else {
                basename_of(&folder).to_owned()
            }
        });
    let owns = read.and_then(|one| one.owns).unwrap_or_default();
    let patterns = owns
        .iter()
        .map(|glob| glob_to_regexp(glob))
        .collect::<Result<Vec<_>, _>>()
        .map_err(SectorError::Thrown)?;
    let mut roots = vec![folder.clone()];
    for glob in &owns {
        let root = fixed_prefix_of(glob);
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    let holds = Holds::Marker {
        folder,
        owns_empty: owns.is_empty(),
        patterns: patterns.clone(),
        marker: marker.to_owned(),
    };
    let own: Vec<String> = files
        .iter()
        .filter(|file| holds.test(file))
        .cloned()
        .collect();
    let unmatched: Vec<String> = owns
        .iter()
        .zip(&patterns)
        .filter(|(_, pattern)| !files.iter().any(|file| pattern.test(file)))
        .map(|(glob, _)| glob.clone())
        .collect();
    Ok(Sector {
        marker: Some(marker.to_owned()),
        unmatched_owns: Some(unmatched),
        holds: Some(holds),
        ..Sector::plain(name, roots, own)
    })
}

/// The sectors a `glob` perimeter births: a file belongs to the first pattern that names it.
fn glob_sectors(patterns: &[JsRegex], files: &[String]) -> Vec<Sector> {
    let mut by_name: IndexMap<String, Vec<String>> = IndexMap::new();
    for file in files {
        for pattern in patterns {
            let Some(name) = glob_sector_name(pattern, file) else {
                continue;
            };
            by_name.entry(name).or_default().push(file.clone());
            break;
        }
    }
    by_name
        .into_iter()
        .map(|(name, own)| Sector {
            holds: Some(Holds::Glob {
                patterns: patterns.to_vec(),
                name: name.clone(),
            }),
            ..Sector::plain(name.clone(), vec![name], own)
        })
        .collect()
}

/// The files more than one sector claims: a perimeter nests another.
fn drift_of(claims: &IndexMap<String, Vec<Claim>>) -> Vec<Drift> {
    claims
        .iter()
        .filter_map(|(file, claimed)| {
            let mut named: Vec<String> = Vec::new();
            for one in claimed {
                if !named.contains(&one.sector) {
                    named.push(one.sector.clone());
                }
            }
            (named.len() > 1).then(|| Drift {
                file: file.clone(),
                sectors: sorted(named),
            })
        })
        .collect()
}

/// `discoverSectors`: the sectors of one campaign, read off its files through its perimeter.
pub fn discover_sectors(
    rule: &CompiledCampaign,
    input: &SectorDiscovery<'_>,
) -> Result<SectorIndex, SectorError> {
    let is_shared_file = |file: &str| {
        rule.shared
            .as_ref()
            .is_some_and(|patterns| patterns.iter().any(|pattern| pattern.test(file)))
    };
    let shared_files = sorted(
        input
            .files
            .iter()
            .filter(|file| is_shared_file(file))
            .cloned()
            .collect(),
    );
    let files = sorted(
        input
            .files
            .iter()
            .filter(|file| !is_shared_file(file))
            .cloned()
            .collect(),
    );
    let mut discovery = Discovery {
        rule,
        sectors: IndexMap::new(),
        claims: IndexMap::new(),
    };

    match &rule.perimeter {
        None => discovery.add(Sector {
            holds: Some(Holds::Always),
            ..Sector::plain(
                IMPLICIT_SECTOR.to_owned(),
                vec![String::new()],
                files.clone(),
            )
        })?,
        Some(CompiledPerimeter::File) => {
            for file in &files {
                discovery.add(Sector {
                    holds: Some(Holds::File(file.clone())),
                    ..Sector::plain(
                        without_extension(file),
                        vec![folder_of(file).to_owned()],
                        vec![file.clone()],
                    )
                })?;
            }
        }
        Some(CompiledPerimeter::Glob(patterns)) => {
            for sector in glob_sectors(patterns, &files) {
                discovery.add(sector)?;
            }
        }
        Some(CompiledPerimeter::Marker { marker, .. }) => {
            let markers: Vec<&String> = files
                .iter()
                .filter(|file| marker.iter().any(|one| one.test(file)))
                .collect();
            for marker in markers {
                discovery.add(marker_sector(marker, &files, input)?)?;
            }
        }
        Some(CompiledPerimeter::Match { .. }) => {
            for file in &files {
                let anchors = match input.perimeter_matches {
                    Some(matches) => matches(file)?,
                    None => Vec::new(),
                };
                for anchor in anchors {
                    discovery.add(Sector {
                        declaration: Some(DeclarationOf {
                            file: file.clone(),
                            anchor: anchor.clone(),
                        }),
                        ..Sector::plain(
                            format!("{file}#{anchor}"),
                            vec![folder_of(file).to_owned()],
                            vec![file.clone()],
                        )
                    })?;
                }
            }
        }
        Some(CompiledPerimeter::Nx) => {
            for project in input.projects {
                let own: Vec<String> = files
                    .iter()
                    .filter(|file| under(&project.root, file))
                    .cloned()
                    .collect();
                if own.is_empty() {
                    continue;
                }
                discovery.add(Sector {
                    holds: Some(Holds::Under(project.root.clone())),
                    ..Sector::plain(project.name.clone(), vec![project.root.clone()], own)
                })?;
            }
        }
    }

    let Discovery {
        sectors, claims, ..
    } = discovery;
    let drift = drift_of(&claims);
    let mut index = SectorIndex {
        sectors,
        legacy: Vec::new(),
        shared: shared_files,
        drift,
        seen: files.iter().cloned().collect(),
        claims,
        legacy_patterns: rule.legacy.clone(),
        by_match: matches!(rule.perimeter, Some(CompiledPerimeter::Match { .. })),
    };
    index.legacy = files
        .iter()
        .filter(|file| index.sector_of(file).as_deref() == Some(LEGACY_SECTOR))
        .cloned()
        .collect();
    Ok(index)
}

/// `sectorOfDeleted`: the sector a file the tree no longer has stood in.
pub fn sector_of_deleted(
    rule: &CompiledCampaign,
    index: &SectorIndex,
    file: &str,
) -> Option<String> {
    if !rule.scope.iter().any(|pattern| pattern.test(file)) {
        return None;
    }
    if rule
        .shared
        .as_ref()
        .is_some_and(|patterns| patterns.iter().any(|pattern| pattern.test(file)))
    {
        return Some(SHARED_SECTOR.to_owned());
    }
    if matches!(rule.perimeter, Some(CompiledPerimeter::Match { .. })) {
        return None;
    }
    let mut best: Option<(&str, usize)> = None;
    for sector in index.sectors.values() {
        if sector.holds.as_ref().is_some_and(|holds| !holds.test(file)) {
            continue;
        }
        for root in &sector.roots {
            if !under(root, file) {
                continue;
            }
            let depth = root.encode_utf16().count();
            if best.is_none_or(|(_, deepest)| depth > deepest) {
                best = Some((&sector.name, depth));
            }
        }
    }
    if let Some((name, _)) = best {
        return Some(name.to_owned());
    }
    match &rule.legacy {
        None => Some(LEGACY_SECTOR.to_owned()),
        Some(patterns) => patterns
            .iter()
            .any(|pattern| pattern.test(file))
            .then(|| LEGACY_SECTOR.to_owned()),
    }
}

/// `rootOf`: the first of the sector's roots that prefixes the file.
pub fn root_of<'s>(sector: &'s Sector, file: &str) -> &'s str {
    sector
        .roots
        .iter()
        .find(|root| under(root, file))
        .map_or("", String::as_str)
}

/// A file as a ledger names it: relative to its sector's root.
pub fn relative_to<'f>(file: &'f str, root: &str) -> &'f str {
    if root.is_empty() {
        return file;
    }
    file.get(root.len() + 1..)
        .filter(|stripped| !stripped.is_empty())
        .unwrap_or(file)
}

/// `entryOf`: a hit's ledger entry, relative to the sector's root.
pub fn entry_of(violation: &Violation, root: &str) -> String {
    let relative = relative_to(&violation.file, root);
    match &violation.subject {
        None => relative.to_owned(),
        Some(subject) => format!("{relative}#{subject}"),
    }
}

/// The ledger entry of a finding on what a required file says. That file may stand outside of the
/// sector, and is then written from the repository's root, with a `/` before it: a path of the sector
/// never begins with one.
pub fn entry_of_required(violation: &Violation, root: &str) -> String {
    let file = violation.file.as_str();
    let below = file
        .strip_prefix(root)
        .filter(|_| !root.is_empty())
        .and_then(|rest| rest.strip_prefix('/'));
    let named = match below {
        Some(below) => below.to_owned(),
        None if root.is_empty() => file.to_owned(),
        None => format!("/{file}"),
    };
    let subject = violation.subject.as_deref().unwrap_or_default();
    format!("{named}#{subject}")
}

/// `sectorNamed`: the legacy and the shared files included as synthetic sectors rooted at the
/// repository.
pub fn sector_named(index: &SectorIndex, name: &str) -> Option<Sector> {
    if name == LEGACY_SECTOR {
        return Some(Sector::plain(
            name.to_owned(),
            vec![String::new()],
            index.legacy.clone(),
        ));
    }
    if name == SHARED_SECTOR && !index.sectors.contains_key(name) {
        return Some(Sector::plain(
            name.to_owned(),
            vec![String::new()],
            index.shared.clone(),
        ));
    }
    index.sectors.get(name).cloned()
}

#[cfg(test)]
mod tests {
    use super::{fixed_prefix_of, parse_sector_marker, without_extension};

    #[test]
    fn reads_a_marker_as_a_person_writes_it() {
        let marker = parse_sector_marker(
            "export const sector = { name: 'billing', owns: ['src/billing/**', ], } as const;",
        );
        assert_eq!(
            marker.ok().flatten().map(|one| (one.name, one.owns)),
            Some((
                Some("billing".to_owned()),
                Some(vec!["src/billing/**".to_owned()])
            ))
        );
        assert_eq!(parse_sector_marker("export const other = {}"), Ok(None));
        assert!(parse_sector_marker("export const sector = { name: ").is_err());
        // U+0085 is no white space to JavaScript's `\s`, so the trailing comma before it stays.
        assert!(parse_sector_marker("export const sector = { name: 'x',\u{85}}").is_err());
        assert!(parse_sector_marker("export const sector = { name: 'x',\u{a0}}").is_ok());
    }

    #[test]
    fn names_a_file_sector_and_a_glob_root() {
        assert_eq!(without_extension("src/a.ts"), "src/a");
        assert_eq!(without_extension("src/.env"), "src/.env");
        assert_eq!(fixed_prefix_of("src/billing/**"), "src/billing");
        assert_eq!(fixed_prefix_of("*.ts"), "");
    }

    #[test]
    fn a_marker_that_does_not_read_says_why() {
        let refused = |text: &str| {
            parse_sector_marker(&format!("export const sector = {text}"))
                .expect_err("the marker does not read")
        };
        assert_eq!(
            refused(r#"{ name: "x""#),
            "the `sector` object's braces do not balance"
        );
        assert!(
            refused("{ name: fn() };").starts_with("the `sector` object is not a plain literal: ")
        );
        assert_eq!(
            refused("{ name: 1 };"),
            "the `sector` object's `name` is not a string"
        );
        for owns in [r#""x""#, "[1]"] {
            assert_eq!(
                refused(&format!(r#"{{ name: "a", owns: {owns} }};"#)),
                "the `sector` object's `owns` is not a list of globs"
            );
        }
        // An object that names nothing is a marker all the same, and a typed one is read.
        let read = |text: &str| {
            parse_sector_marker(text).map(|found| found.map(|one| (one.name, one.owns)))
        };
        assert_eq!(read("export const sector = {};"), Ok(Some((None, None))));
        assert_eq!(
            read(r#"export const sector: Sector = { name: "a", other: 1 };"#),
            Ok(Some((Some("a".to_owned()), None)))
        );
    }
}
