//! `imports.deny`, lowered: a rule for each target that an entry names, by a path, as a package or as
//! a builtin, and what it says of the names an import pulls from there.

use indexmap::IndexMap;

use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::entry_files::{Doubt, EntryNode, agreed, unshown};
use crate::modules::manifest::domain::filters::Filters;
use crate::modules::manifest::domain::glob::{
    CaptureIndex, GlobError, excepting, expand_aliases, referring_source, whole,
};
use crate::modules::manifest::domain::manifest::{Denial, Globs};
use crate::modules::manifest::domain::probe::probe_path_of;
use crate::modules::manifest::domain::probe_names::ProbeValues;
use crate::modules::manifest::domain::rules::{
    BringingGlobs, ImportProbe, ImportProbeTarget, ImportRule, PatternList, Unshown, named,
};
use crate::modules::manifest::domain::symbols::{
    Naming, glob_bringing_source, symbol_selected, symbol_source,
};

/// Where denials are stated: a node of the tree, or the root.
pub struct DenyingPlace<'n> {
    /// What the names of its rules begin with.
    pub name: &'n str,
    /// The node, for the rules that say whose they are.
    pub node: Option<&'n str>,
    /// The files it is about, and one of them.
    pub scope: &'n PatternList,
    pub probe: &'n str,
    pub captures: &'n CaptureIndex,
    pub aliases: &'n IndexMap<String, String>,
    pub filters: Filters<'n>,
    /// The files below the node, for an entry's `files`. The root has none.
    pub files: Option<&'n EntryNode<'n>>,
}

#[derive(Default)]
pub struct LoweredDenials {
    pub rules: Vec<ImportRule>,
    pub refusals: Vec<String>,
    pub unshown: Vec<Unshown>,
}

/// The rules of one entry, and what is not shown of its files.
type Proved = (Vec<ImportRule>, Vec<Doubt>);

/// The importers of one entry.
struct Importers {
    from: PatternList,
    from_not: Option<PatternList>,
    captures: Vec<CaptureIndex>,
    probe: String,
    /// A file of each glob of its `files`.
    probes: Vec<String>,
    doubts: Vec<Doubt>,
}

/// A target an entry names.
struct Denied {
    to: Option<PatternList>,
    external: Option<String>,
    builtin: Option<String>,
    probe: ImportProbeTarget,
}

/// The names an entry speaks of, lowered.
struct Names {
    symbols: Option<PatternList>,
    globs: Vec<BringingGlobs>,
    symbols_not: Option<PatternList>,
    written: Vec<String>,
    probe: Option<String>,
}

fn non_empty(list: Vec<String>) -> Option<PatternList> {
    (!list.is_empty()).then_some(PatternList::Many(list))
}

impl DenyingPlace<'_> {
    fn importers(&self, entry: &Denial) -> Result<Result<Importers, String>, GlobError> {
        if entry.files.is_some()
            && let Some(files) = self.files
        {
            let scoped = files.scoped("", entry.files.as_ref(), entry.except.as_ref())?;
            return Ok(scoped.map(|about| Importers {
                from: about.from,
                from_not: about.from_not,
                captures: about.captures,
                probe: about.probe,
                probes: about.probes,
                doubts: about.doubts,
            }));
        }
        let except = entry.except.as_ref().map_or_default(Globs::list);
        let from_not = except
            .iter()
            .map(|one| {
                excepting(
                    &expand_aliases(one, self.aliases),
                    self.captures,
                    self.filters,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Ok(Importers {
            from: self.scope.clone(),
            from_not: non_empty(from_not),
            captures: vec![self.captures.clone()],
            probe: self.probe.to_owned(),
            probes: vec![self.probe.to_owned()],
            doubts: Vec::new(),
        }))
    }

    fn target(
        &self,
        glob: &str,
        captures: &[CaptureIndex],
    ) -> Result<Result<String, String>, GlobError> {
        let glob = expand_aliases(glob, self.aliases);
        agreed(captures, |one| {
            Ok(whole(&referring_source(&glob, one, self.filters)?))
        })
    }

    fn denied(
        &self,
        entry: &Denial,
        importers: &Importers,
        at_probe: &ProbeValues<'_>,
    ) -> Result<Result<Vec<Denied>, String>, GlobError> {
        let mut out = Vec::new();
        for glob in entry.match_.as_ref().map_or_default(Globs::list) {
            let to = match self.target(&glob, &importers.captures)? {
                Ok(to) => to,
                Err(refusal) => return Ok(Err(refusal)),
            };
            let filled = at_probe.fill(&expand_aliases(&glob, self.aliases));
            out.push(Denied {
                to: Some(PatternList::One(to)),
                external: None,
                builtin: None,
                probe: ImportProbeTarget::Local(probe_path_of(&filled, "")),
            });
        }
        for name in entry.external.iter().flatten() {
            out.push(Denied {
                to: None,
                external: Some(name.clone()),
                builtin: None,
                probe: ImportProbeTarget::External {
                    external: name.clone(),
                },
            });
        }
        for name in entry.builtin.iter().flatten() {
            out.push(Denied {
                to: None,
                external: None,
                builtin: Some(name.clone()),
                probe: ImportProbeTarget::Builtin {
                    builtin: name.clone(),
                },
            });
        }
        Ok(Ok(out))
    }

    fn sources(
        &self,
        written: &[String],
        naming: Naming,
        captures: &[CaptureIndex],
    ) -> Result<Result<PatternList, String>, GlobError> {
        let mut out = Vec::new();
        for one in written {
            let source = agreed(captures, |captures| {
                symbol_source(one, naming, captures, self.filters)
            })?;
            match source {
                Ok(Ok(source)) => out.push(source),
                Ok(Err(refusal)) | Err(refusal) => return Ok(Err(refusal)),
            }
        }
        Ok(Ok(PatternList::Many(out)))
    }

    fn globs(
        &self,
        written: &[String],
        captures: &[CaptureIndex],
    ) -> Result<Result<Vec<BringingGlobs>, String>, GlobError> {
        let mut out = Vec::new();
        for symbol in written {
            let globs = agreed(captures, |captures| {
                glob_bringing_source(symbol, captures, self.filters)
            })?;
            match globs {
                Ok(None) => {}
                Ok(Some(globs)) => out.push(BringingGlobs {
                    symbol: symbol.clone(),
                    globs,
                }),
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        Ok(Ok(out))
    }

    fn names(
        &self,
        entry: &Denial,
        captures: &[CaptureIndex],
        at_probe: &ProbeValues<'_>,
    ) -> Result<Result<Names, String>, GlobError> {
        let mut out = Names {
            symbols: None,
            globs: Vec::new(),
            symbols_not: None,
            written: Vec::new(),
            probe: None,
        };
        if let Some(symbols) = &entry.symbols {
            match self.sources(symbols, Naming::Refused, captures)? {
                Ok(sources) => out.symbols = Some(sources),
                Err(refusal) => return Ok(Err(refusal)),
            }
            match self.globs(symbols, captures)? {
                Ok(globs) => out.globs = globs,
                Err(refusal) => return Ok(Err(refusal)),
            }
            let first = symbols.first().map_or("", String::as_str);
            out.probe = Some(symbol_selected(first, at_probe)?);
            out.written.clone_from(symbols);
        }
        if let Some(let_go) = &entry.symbols_not {
            match self.sources(let_go, Naming::LetGo, captures)? {
                Ok(sources) => out.symbols_not = Some(sources),
                Err(refusal) => return Ok(Err(refusal)),
            }
            // A module whole is what no pattern lets go.
            let is_let_go = out.symbols_not.iter().any(|sources| {
                sources.sources().iter().any(|one| {
                    JsRegex::new(&at_probe.regex(one)).is_ok_and(|one| one.test("zzprobe"))
                })
            });
            out.probe = Some(if is_let_go { "*" } else { "zzprobe" }.to_owned());
            out.written.clone_from(let_go);
        }
        Ok(Ok(out))
    }

    /// The rules of one entry, the first of them the `at`th of the place.
    fn entry(&self, entry: &Denial, at: usize) -> Result<Result<Proved, String>, GlobError> {
        let importers = match self.importers(entry)? {
            Ok(importers) => importers,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let none = CaptureIndex::new();
        let from = importers.from.sources();
        let at_probe = ProbeValues::read(
            from.first().map_or("", String::as_str),
            importers.captures.first().unwrap_or(&none),
            &importers.probe,
            self.filters,
        );
        let mut to_not = Vec::new();
        for glob in entry.match_not.as_ref().map_or_default(Globs::list) {
            match self.target(&glob, &importers.captures)? {
                Ok(source) => to_not.push(source),
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        let denied = match self.denied(entry, &importers, &at_probe)? {
            Ok(denied) => denied,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let names = match self.names(entry, &importers.captures, &at_probe)? {
            Ok(names) => names,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let rule = |(offset, one): (usize, Denied)| {
            let place = format!("{}/deny-{}", self.name, at + offset);
            let (name, place) = named(entry.id.as_ref(), place);
            ImportRule {
                name,
                place,
                node: self.node.map(ToOwned::to_owned),
                message: entry.message.clone(),
                probe: ImportProbe {
                    from: importers.probe.clone(),
                    to: one.probe,
                    symbol: names.probe.clone(),
                },
                from: importers.from.clone(),
                from_not: importers.from_not.clone(),
                to: one.to,
                to_not: non_empty(to_not.clone()),
                external: one.external,
                builtin: one.builtin,
                symbols: names.symbols.clone(),
                symbol_globs: names.globs.clone(),
                symbols_not: names.symbols_not.clone(),
                symbols_written: names.written.clone(),
                importers: importers.probes.clone(),
                externals: None,
                allowances: None,
                dependency_kind: None,
            }
        };
        let rules = denied.into_iter().enumerate().map(rule).collect();
        Ok(Ok((rules, importers.doubts.clone())))
    }
}

pub fn lower_denials(
    list: &[Denial],
    place: &DenyingPlace<'_>,
) -> Result<LoweredDenials, GlobError> {
    let mut out = LoweredDenials::default();
    let mut at = 0;
    for entry in list {
        let targets = entry.match_.as_ref().map_or_default(Globs::list).len()
            + entry.external.as_ref().map_or(0, Vec::len)
            + entry.builtin.as_ref().map_or(0, Vec::len);
        let name = format!("{}/deny-{at}", place.name);
        match place.entry(entry, at)? {
            Ok((rules, doubts)) => {
                out.rules.extend(rules);
                out.unshown.extend(unshown("imports", &name, doubts));
            }
            Err(refusal) => out
                .refusals
                .push(format!("imports rule \"{name}\" {refusal}")),
        }
        at += targets;
    }
    Ok(out)
}
