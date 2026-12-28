//! The family's lowering (`manifest/lower.ts`): what a reader wrote under `campaigns`, with its
//! globs resolved the way every other family's are, its phases checked for the shapes the design
//! refuses, and an `endState` expanded into one synthetic objective per family. A refusal is a
//! sentence the TypeScript engine throws, `Err(Thrown)` here.

use goodbones_core::kernel::facts::{BindingKind, DeclarationKind};
use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::ordering::compare_utf16;
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::filters::FilterTables;
use goodbones_core::modules::manifest::domain::glob::{
    CaptureIndex, GlobOptions, anchored, expand_aliases_as_text, glob_to_regex_source,
    literal_glob, prefixed,
};
use goodbones_core::modules::manifest::domain::lower::{
    ProbeLanguage, Thrown, convention_source, lower_manifest,
};
use goodbones_core::modules::manifest::domain::manifest::{
    Manifest, ResolveConfig, decode_manifest_tree,
};
use goodbones_core::modules::manifest::domain::rules::{ImportProbeTarget, LoweredRules};
use goodbones_core::ports::ResolveScope;
use indexmap::IndexMap;

use crate::kernel::digest::digest;
use crate::kernel::value::{
    bool_of, field, globs_of, has, number_of, object, string, string_list, strings, text_of,
};
use crate::modules::manifest::domain::rules::{
    BindingNarrowing, CampaignRule, Detector, EndStateOf, Measure, MeasureSource, Narrowing,
    ObjectiveRule, PerimeterRule, PhaseConcession, PhaseRule, Probes, ReportTerm, SectorTerm,
};
use crate::modules::manifest::domain::spec::{CampaignsSpec, SYNTAX_RULE_KEYS, duration_ms};

/// The leaf terms a path alone cannot exercise.
const TERMS_NEEDING_SOURCE: [&str; 5] = ["content", "syntax", "exports", "members", "fn"];

/// The families an `endState` tree can expand into.
pub const END_STATE_FAMILIES: [&str; 5] = ["imports", "exports", "members", "surface", "structure"];

/// The abstract root an `endState` is compiled and probed at, before any sector exists.
pub const END_STATE_ROOT: &str = "~";

/// `end-state-<family>`: the id of a family's synthetic objective, and its ledger's name.
pub fn end_state_objective_id(family: &str) -> String {
    format!("end-state-{family}")
}

/// What the lowering is handed of the rest of the manifest and the host.
pub struct LowerContext<'c> {
    pub aliases: &'c IndexMap<String, String>,
    pub filters: Option<&'c FilterTables>,
    pub resolve: &'c ResolveConfig,
    pub scopes: &'c [ResolveScope],
    pub languages: &'c [ProbeLanguage],
    /// Whether an end state is known to report, as it is before it is lowered for a sector.
    pub is_shown: bool,
}

fn spec_leaf_terms(detector: &Value) -> Vec<String> {
    for key in ["all", "any"] {
        if let Some(Value::Array(items)) = field(detector, key) {
            return items.iter().flat_map(spec_leaf_terms).collect();
        }
    }
    if let Some(inner) = field(detector, "not") {
        return spec_leaf_terms(inner);
    }
    detector
        .as_object()
        .map_or_default(|one| one.keys().cloned().collect())
}

/// A sector-relative tree lowered for one sector: every `~/` becomes the sector's root, which is a
/// path and no glob, so that the `[slug]` in it is that folder and not a class. An
/// allow entry `{ sector, via }` becomes that sector's `via` path for each sector it selects.
pub fn lower_end_state(
    tree: &Value,
    root: &str,
    sectors: &[(String, String)],
    context: &LowerContext<'_>,
    aliases: &IndexMap<String, String>,
) -> Result<LoweredRules, Thrown> {
    let sectors: Vec<(String, String)> = sectors
        .iter()
        .map(|(name, root)| (name.clone(), literal_glob(root)))
        .collect();
    if root.contains(['{', '}'])
        && let Some((key, path)) = asked_in_the_sector(tree, "")
    {
        return Err(Thrown(format!(
            "an entry of the end state names the file \"{path}\", and the folder \"{root}\" has a brace in its path, which `{key}` would read as a capture. Rename the folder, or leave it out of the perimeter."
        )));
    }
    let rebased = rebase_end_state(tree, root, &sectors);
    let decoded = decode_manifest_tree(&rebased).map_err(|failure| {
        Thrown(format!(
            "the endState does not decode as a tree:\n{failure}"
        ))
    })?;
    let manifest = Manifest {
        resolve: context.resolve.clone(),
        baseline: None,
        deny: None,
        exports: None,
        graph: None,
        limits: None,
        aliases: Some(aliases.clone()),
        filters: context.filters.cloned(),
        tree: decoded,
    };
    let mut lowered = lower_manifest(
        &manifest,
        context.scopes,
        context.languages,
        &[],
        context.is_shown,
    )?;
    let mut folders = lowered.structure.folders.iter();
    if let Some(strict) = folders.find(|one| one.strict.is_some()) {
        let folder = strict.name.strip_suffix("layout").unwrap_or(&strict.name);
        let refusal = format!(
            "\"~{folder}\" is `layout: strict`, and a campaign sees only the files of its own walk, so one that is no source would pass unseen. Say `layout: closed`, or see https://github.com/dataquail/goodbones/issues/385."
        );
        lowered.refusals.push(refusal);
    }
    Ok(lowered)
}

fn rebase_glob(glob: &str, root: &str) -> String {
    if glob == "~" || glob == "~/" {
        format!("{root}/")
    } else if let Some(rest) = glob.strip_prefix("~/") {
        format!("{root}/{rest}")
    } else {
        glob.to_owned()
    }
}

/// Whether what a key holds is a path and no glob: what an entry of `requires` asks for, and the file of
/// a `listedIn`.
fn holds_a_path(key: &str) -> bool {
    matches!(key, "paths" | "file")
}

/// The first path in the sector that an entry names, and the key it is under.
fn asked_in_the_sector<'t>(value: &'t Value, key: &'t str) -> Option<(&'t str, &'t str)> {
    match value {
        Value::Array(items) => items.iter().find_map(|one| asked_in_the_sector(one, key)),
        Value::Object(object) => object
            .iter()
            .find_map(|(key, one)| asked_in_the_sector(one, key)),
        Value::String(text) => {
            let is_in_it = text == "~" || text.starts_with("~/");
            (holds_a_path(key) && is_in_it).then_some((key, text))
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => None,
    }
}

fn rebase_end_state(tree: &Value, path: &str, sectors: &[(String, String)]) -> Value {
    fn walk(
        value: &Value,
        key: &str,
        (path, root): (&str, &str),
        sectors: &[(String, String)],
    ) -> Value {
        match value {
            Value::Array(items) => {
                let mut out = Vec::new();
                for item in items {
                    if key == "allow"
                        && let Some(via) = text_of(item, "via")
                    {
                        let named = field(item, "sector");
                        let stripped = via.strip_prefix("~/").unwrap_or(via);
                        let via = match stripped.strip_suffix('/') {
                            Some(stem) => format!("{stem}/**"),
                            None => stripped.to_owned(),
                        };
                        for (name, one_root) in sectors {
                            let selected = match named {
                                None => true,
                                Some(Value::String(text)) => text == "*" || text == name,
                                Some(_) => false,
                            };
                            if selected && one_root != root {
                                out.push(Value::String(format!("{one_root}/{via}")));
                            }
                        }
                        continue;
                    }
                    out.push(walk(item, key, (path, root), sectors));
                }
                Value::Array(out)
            }
            Value::Object(object) => {
                let mut out = Object::new();
                for (child_key, child) in object.iter() {
                    let renamed = if (key == "children" || key.is_empty()) && child_key == "~/" {
                        format!("{root}/")
                    } else {
                        child_key.clone()
                    };
                    out.insert(renamed, walk(child, child_key, (path, root), sectors));
                }
                Value::Object(out)
            }
            // A regular expression, and its flags, are about a text or a name, and no path.
            Value::String(text) if key == "regex" || key == "flags" => Value::String(text.clone()),
            Value::String(text) if holds_a_path(key) => Value::String(rebase_glob(text, path)),
            Value::String(text) => Value::String(rebase_glob(text, root)),
            other @ (Value::Null | Value::Bool(_) | Value::Number(_)) => other.clone(),
        }
    }
    walk(tree, "", (path, &literal_glob(path)), sectors)
}

fn end_state_families_of(
    tree: &Value,
    context: &LowerContext<'_>,
) -> Result<Vec<&'static str>, Thrown> {
    // At the abstract root the oracle lowers with no aliases.
    let lowered = lower_end_state(tree, END_STATE_ROOT, &[], context, &IndexMap::new())?;
    let structure = lowered.structure.roots.len()
        + lowered.structure.folders.len()
        + lowered.structure.parity.len()
        + lowered.structure.naming.len()
        + lowered.structure.lines.len();
    Ok(END_STATE_FAMILIES
        .iter()
        .copied()
        .filter(|family| match *family {
            "imports" => !lowered.imports.is_empty(),
            "exports" => !lowered.exports.is_empty(),
            "members" => !lowered.members.is_empty(),
            "surface" => !lowered.surface.is_empty(),
            _ => structure > 0,
        })
        .collect())
}

/// A probe or a manifest target as written: a path, `{ external }` or `{ builtin }`.
pub fn parse_target_value(value: &Value) -> ImportProbeTarget {
    match value {
        Value::String(path) => ImportProbeTarget::Local(path.clone()),
        other @ (Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::Array(_)
        | Value::Object(_)) => match (text_of(other, "external"), text_of(other, "builtin")) {
            (Some(external), _) => ImportProbeTarget::External {
                external: external.to_owned(),
            },
            (None, Some(builtin)) => ImportProbeTarget::Builtin {
                builtin: builtin.to_owned(),
            },
            (None, None) => ImportProbeTarget::Local(String::new()),
        },
    }
}

fn binding_kinds(value: &Value, key: &str) -> Option<Vec<BindingKind>> {
    string_list(value, key).map(|kinds| {
        kinds
            .iter()
            .filter_map(|one| serde_json::from_value(serde_json::Value::String(one.clone())).ok())
            .collect()
    })
}

fn declaration_kinds(value: &Value, key: &str) -> Option<Vec<DeclarationKind>> {
    string_list(value, key).map(|kinds| {
        kinds
            .iter()
            .filter_map(|one| serde_json::from_value(serde_json::Value::String(one.clone())).ok())
            .collect()
    })
}

fn report_term(term: &Value) -> ReportTerm {
    ReportTerm {
        command: field(term, "command").map(|one| globs_of(Some(one))),
        file: field(term, "file").map(|one| globs_of(Some(one))),
        format: text_of(term, "format").unwrap_or("").to_owned(),
        pattern: text_of(term, "pattern").map(ToOwned::to_owned),
        codes: string_list(term, "codes"),
        codes_not: string_list(term, "codesNot"),
    }
}

/// One campaign's lowering, with the globs resolved against the manifest's aliases.
struct Lowering<'l, 'c> {
    id: &'l str,
    context: &'l LowerContext<'c>,
}

impl Lowering<'_, '_> {
    fn refuse<T>(&self, detail: &str) -> Result<T, Thrown> {
        Err(Thrown(format!("campaign \"{}\" {detail}", self.id)))
    }

    fn source(&self, glob: &str, aliased: bool) -> Result<String, Thrown> {
        let expanded = if aliased {
            expand_aliases_as_text(glob, self.context.aliases)
        } else {
            glob.to_owned()
        };
        let options = GlobOptions::referring(1);
        Ok(glob_to_regex_source(&expanded, &CaptureIndex::new(), options)?.source)
    }

    fn as_path(&self, glob: &str) -> Result<String, Thrown> {
        Ok(prefixed(&self.source(glob, true)?))
    }

    fn as_name(&self, globs: &[String]) -> Result<Vec<String>, Thrown> {
        globs
            .iter()
            .map(|one| Ok(anchored(&self.source(one, false)?)))
            .collect()
    }

    fn as_whole(&self, globs: &[String]) -> Result<Vec<String>, Thrown> {
        globs
            .iter()
            .map(|one| Ok(anchored(&self.source(one, true)?)))
            .collect()
    }

    fn target(&self, value: &Value) -> Result<ImportProbeTarget, Thrown> {
        Ok(match value {
            Value::String(glob) => ImportProbeTarget::Local(self.as_path(glob)?),
            other @ (Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::Array(_)
            | Value::Object(_)) => parse_target_value(other),
        })
    }

    /// A `path` term: the file globs, and a convention over one capture of them.
    fn lower_path(&self, term: &Value, objective: &str) -> Result<Detector, Thrown> {
        let convention = field(term, "convention");
        let source = match convention {
            None => None,
            Some(Value::String(name)) => convention_source(name).map(ToOwned::to_owned),
            Some(other) => text_of(other, "regex").map(ToOwned::to_owned),
        };
        if let Some(convention) = convention
            && source.is_none()
        {
            let named = match convention {
                Value::String(name) => name.clone(),
                other @ (Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::Array(_)
                | Value::Object(_)) => other.to_json_string(),
            };
            return self.refuse(&format!(
                "({objective}) names an unknown convention \"{named}\"."
            ));
        }
        let subject = number_of(term, "subject");
        if source.is_some() && subject.is_none() {
            return self.refuse(&format!(
                "({objective}) states a path convention with no `subject`: say which capture group of `file` holds the name the convention is about."
            ));
        }
        Ok(Detector::Path {
            file: globs_of(field(term, "file")),
            file_not: field(term, "fileNot").map(|one| globs_of(Some(one))),
            subject,
            convention: source,
        })
    }

    /// A `syntax` term: the ast-grep rule, and what narrows its captures.
    fn lower_syntax(&self, term: &Value) -> Result<Detector, Thrown> {
        let mut rule = Object::new();
        for key in SYNTAX_RULE_KEYS {
            if let Some(one) = field(term, key) {
                rule.insert(key, one.clone());
            }
        }
        let narrowings = match field(term, "where").and_then(Value::as_object) {
            None => None,
            Some(all) => {
                let mut out = Vec::new();
                for (capture, narrowing) in all.iter() {
                    let binding = match field(narrowing, "binding") {
                        None => None,
                        Some(binding) => Some(BindingNarrowing {
                            resolves: match field(binding, "resolves") {
                                Some(one) => self.target(one)?,
                                None => ImportProbeTarget::Local(String::new()),
                            },
                            member: string_list(binding, "member"),
                        }),
                    };
                    out.push((
                        capture.clone(),
                        Narrowing {
                            regex: text_of(narrowing, "regex").map(ToOwned::to_owned),
                            binding,
                        },
                    ));
                }
                Some(out)
            }
        };
        Ok(Detector::Syntax {
            rule: Value::Object(rule),
            narrowings,
        })
    }

    fn lower(&self, detector: &Value, objective: &str) -> Result<Detector, Thrown> {
        for key in ["all", "any"] {
            if let Some(Value::Array(items)) = field(detector, key) {
                let terms = items
                    .iter()
                    .map(|one| self.lower(one, objective))
                    .collect::<Result<Vec<_>, _>>()?;
                return Ok(if key == "all" {
                    Detector::All(terms)
                } else {
                    Detector::Any(terms)
                });
            }
        }
        if let Some(inner) = field(detector, "not") {
            return Ok(Detector::Not(Box::new(self.lower(inner, objective)?)));
        }
        if let Some(term) = field(detector, "path") {
            return self.lower_path(term, objective);
        }
        if let Some(term) = field(detector, "imports") {
            let resolves = match field(term, "resolves") {
                Some(one) => self.target(one)?,
                None => ImportProbeTarget::Local(String::new()),
            };
            return Ok(Detector::Imports {
                resolves,
                symbols: string_list(term, "symbols"),
            });
        }
        if let Some(term) = field(detector, "exports") {
            return Ok(Detector::Exports {
                name: match field(term, "name") {
                    Some(one) => Some(self.as_name(&globs_of(Some(one)))?),
                    None => None,
                },
                kinds: binding_kinds(term, "kinds"),
                declares: declaration_kinds(term, "declares"),
                reexport: bool_of(term, "reexport"),
            });
        }
        if let Some(term) = field(detector, "members") {
            return Ok(Detector::Members {
                subject: text_of(term, "subject").unwrap_or("members").to_owned(),
                name: match field(term, "name") {
                    Some(one) => Some(self.as_name(&globs_of(Some(one)))?),
                    None => None,
                },
                inside: match field(term, "in") {
                    Some(one) => Some(self.as_name(&globs_of(Some(one)))?),
                    None => None,
                },
                declares: declaration_kinds(term, "declares"),
            });
        }
        if let Some(requires) = field(detector, "requires") {
            return Ok(Detector::Requires(globs_of(Some(requires))));
        }
        if let Some(term) = field(detector, "content") {
            return Ok(Detector::Content(
                text_of(term, "regex").unwrap_or("").to_owned(),
            ));
        }
        if let Some(term) = field(detector, "report") {
            return Ok(Detector::Report(report_term(term)));
        }
        if let Some(term) = field(detector, "syntax") {
            return self.lower_syntax(term);
        }
        Ok(Detector::Fn(
            text_of(detector, "fn").unwrap_or("").to_owned(),
        ))
    }

    /// A probe without a source proves only the path; a detector that reads the file needs the
    /// file.
    fn check_probes(
        &self,
        what: &str,
        detector: &Value,
        probes: Option<&Value>,
    ) -> Result<Probes, Thrown> {
        let leaves = spec_leaf_terms(detector);
        let needs: Vec<&str> = TERMS_NEEDING_SOURCE
            .iter()
            .copied()
            .filter(|term| leaves.iter().any(|leaf| leaf == term))
            .collect();
        let lowered = probes_of(probes);
        let sourceless = lowered
            .fires
            .iter()
            .chain(&lowered.ignores)
            .find(|probe| !has(probe, "source"));
        if let Some(sourceless) = sourceless
            && !needs.is_empty()
        {
            let terms: Vec<String> = needs.iter().map(|term| format!("`{term}`")).collect();
            return self.refuse(&format!(
                "({what}) has a probe ({}) with no `source`, and its detector holds a {} term, which a path alone cannot exercise. Give every probe a source.",
                text_of(sourceless, "path").unwrap_or(""),
                terms.join(", ")
            ));
        }
        Ok(lowered)
    }
}

/// A probe's `edges`, in the order written.
pub fn probe_edges(probe: &Value) -> Vec<(String, Value)> {
    field(probe, "edges")
        .and_then(Value::as_object)
        .map_or_default(|edges| {
            edges
                .iter()
                .map(|(specifier, target)| (specifier.clone(), target.clone()))
                .collect()
        })
}

fn probes_of(probes: Option<&Value>) -> Probes {
    let list = |key: &str| -> Vec<Value> {
        probes
            .and_then(|one| field(one, key))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    Probes {
        fires: list("fires"),
        ignores: list("ignores"),
    }
}

fn opt_text(value: &Value, key: &str) -> Option<String> {
    text_of(value, key).map(ToOwned::to_owned)
}

/// `new RegExp(`${pattern}|`).exec("")?.groups` has a `value`: whether the pattern names it.
fn names_value_group(pattern: &str) -> Result<bool, String> {
    let regex = JsRegex::new(&format!("{pattern}|")).map_err(|error| error.to_string())?;
    Ok(regex
        .exec_named("")
        .is_some_and(|groups| groups.iter().any(|(name, _)| name == "value")))
}

fn lower_objective(
    lowering: &Lowering<'_, '_>,
    campaign: &Value,
    objective_id: &str,
    spec: &Value,
) -> Result<ObjectiveRule, Thrown> {
    let id = lowering.id;
    let message = text_of(spec, "how")
        .or_else(|| text_of(campaign, "how"))
        .map_or_else(|| format!("{objective_id} ({id})"), ToOwned::to_owned);
    let mut rule = ObjectiveRule {
        name: format!("campaign/{id}/{objective_id}"),
        id: objective_id.to_owned(),
        campaign: id.to_owned(),
        message,
        intent: opt_text(spec, "intent"),
        holdout: opt_text(spec, "holdout"),
        detect: None,
        sector: None,
        measure: None,
        direction: None,
        tolerance: None,
        target: None,
        end_state: None,
        until: opt_text(spec, "until"),
        over: opt_text(spec, "over"),
        on_ahead: opt_text(spec, "onAhead"),
        probes: Probes::default(),
    };
    if rule.over.is_some() && !has(campaign, "shared") {
        return lowering.refuse(&format!(
            "({objective_id}) is `over: shared`, and the campaign declares no `shared`. Name the files every sector shares, or drop `over`."
        ));
    }
    if let (Some(_), Some(until)) = (&rule.over, &rule.until) {
        return lowering.refuse(&format!(
            "({objective_id}) is `over: shared` and runs `until: {until}`. The shared files stand on no phase, so they never pass one: a window there has no end to reach."
        ));
    }
    if let Some(measure) = field(spec, "measure") {
        if has(measure, "command") && has(campaign, "perimeter") {
            return lowering.refuse(&format!(
                "({objective_id}) measures a `command`, and the campaign has a perimeter. A command's number is about the repository, not a sector; it belongs to a campaign with no perimeter, whose scope is its one sector."
            ));
        }
        let source = |one: &Value| -> Result<MeasureSource, Thrown> {
            Ok(if let Some(term) = field(one, "report") {
                MeasureSource::Report(report_term(term))
            } else if let Some(name) = text_of(one, "fn") {
                MeasureSource::Fn(name.to_owned())
            } else if has(one, "lines") {
                MeasureSource::Lines
            } else {
                MeasureSource::Files
            })
        };
        let lowered = if let Some(ratio) = field(measure, "ratio") {
            Measure::Ratio {
                of: source(field(ratio, "of").unwrap_or(&Value::Null))?,
                per: source(field(ratio, "per").unwrap_or(&Value::Null))?,
                scale: number_of(ratio, "scale").unwrap_or(1.0),
            }
        } else if let Some(command) = text_of(measure, "command") {
            Measure::Command {
                command: command.to_owned(),
                pattern: opt_text(measure, "pattern"),
            }
        } else {
            Measure::Sum(source(measure)?)
        };
        if let Some(pattern) = text_of(measure, "pattern")
            && has(measure, "command")
        {
            match names_value_group(pattern) {
                Err(cause) => {
                    return lowering.refuse(&format!(
                        "({objective_id}) has a `pattern` that is not a regular expression: SyntaxError: {cause}"
                    ));
                }
                Ok(false) => {
                    return lowering.refuse(&format!(
                        "({objective_id}) has a `pattern` with no named group `value` to read the number from."
                    ));
                }
                Ok(true) => {}
            }
        }
        rule.measure = Some(lowered);
        rule.direction = Some(text_of(spec, "direction").unwrap_or("down").to_owned());
        rule.tolerance = Some(number_of(spec, "tolerance").unwrap_or(0.0));
        rule.target = number_of(spec, "target");
        rule.probes = probes_of(field(spec, "probes"));
        return Ok(rule);
    }
    if let Some(detector) = field(spec, "match") {
        rule.detect = Some(lowering.lower(detector, objective_id)?);
        rule.probes = lowering.check_probes(objective_id, detector, field(spec, "probes"))?;
        return Ok(rule);
    }
    let Some(term) = field(spec, "sector") else {
        return lowering.refuse(&format!(
            "({objective_id}) has neither `match` nor `sector`."
        ));
    };
    if let Some(inner) = field(term, "has") {
        rule.sector = Some(SectorTerm::Has(lowering.lower(inner, objective_id)?));
        rule.probes = lowering.check_probes(objective_id, inner, field(spec, "probes"))?;
    } else if has(term, "oneRoot") {
        rule.sector = Some(SectorTerm::OneRoot);
        rule.probes = probes_of(field(spec, "probes"));
    } else {
        let hosts = globs_of(field(term, "oneHost"))
            .iter()
            .map(|one| lowering.as_path(one))
            .collect::<Result<Vec<_>, _>>()?;
        rule.sector = Some(SectorTerm::OneHost(hosts));
        rule.probes = probes_of(field(spec, "probes"));
    }
    Ok(rule)
}

fn lower_perimeter(lowering: &Lowering<'_, '_>, spec: &Value) -> Result<PerimeterRule, Thrown> {
    match spec {
        Value::String(kind) if kind == "file" => Ok(PerimeterRule::File),
        Value::String(_) => Ok(PerimeterRule::Nx),
        other @ Value::Object(_) if has(other, "glob") => Ok(PerimeterRule::Glob(
            globs_of(field(other, "glob"))
                .iter()
                .map(|one| lowering.as_path(one))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        other @ Value::Object(_) if has(other, "marker") => Ok(PerimeterRule::Marker {
            marker: lowering.as_whole(&globs_of(field(other, "marker")))?,
            probes: field(other, "probes").map(|probes| {
                (
                    globs_of(field(probes, "fires")),
                    globs_of(field(probes, "ignores")),
                )
            }),
        }),
        other @ (Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::Array(_)
        | Value::Object(_)) => {
            let detector = field(other, "match").unwrap_or(&Value::Null);
            Ok(PerimeterRule::Match {
                detect: lowering.lower(detector, "perimeter")?,
                unit: text_of(other, "holdout")
                    .unwrap_or("declaration")
                    .to_owned(),
                probes: lowering.check_probes("perimeter", detector, field(other, "probes"))?,
            })
        }
    }
}

/// The tables of the manifest's `filters` that an end state names: they say what it asks, and are
/// written outside of it.
fn tables_named_in(end_state: &Value, tables: &FilterTables) -> Option<Value> {
    fn is_named(value: &Value, name: &str) -> bool {
        let in_text = |text: &str| {
            text.split('{').skip(1).any(|one| {
                let inside = one.split_once('}').map(|(inside, _)| inside);
                let filter = inside.and_then(|one| one.split_once('|'));
                filter.is_some_and(|(_, filter)| filter == name)
            })
        };
        match value {
            Value::String(_) => value.as_str().is_some_and(in_text),
            Value::Array(items) => items.iter().any(|one| is_named(one, name)),
            Value::Object(fields) => fields.iter().any(|(_, one)| is_named(one, name)),
            Value::Null | Value::Bool(_) | Value::Number(_) => false,
        }
    }
    let named: Vec<(&str, Option<Value>)> = tables
        .iter()
        .filter(|(name, _)| is_named(end_state, name))
        .map(|(name, table)| {
            let entries = table.iter();
            let entries = entries.map(|(from, to)| (from.as_str(), Some(string(to))));
            (name.as_str(), Some(object(entries.collect())))
        })
        .collect();
    (!named.is_empty()).then(|| object(named))
}

fn phase_definition(
    phase: &PhaseRule,
    objectives: &[ObjectiveRule],
    tables: Option<&FilterTables>,
) -> Value {
    let mut grows = phase.grows.clone();
    if let Some(grows) = grows.as_mut() {
        grows.sort_by(|left, right| compare_utf16(left, right));
    }
    let listed: Vec<Value> = phase
        .objectives
        .iter()
        .map(|objective_id| {
            let found = objectives.iter().find(|one| &one.id == objective_id);
            let measured = found.and_then(|one| one.measure.as_ref());
            let or_null = |value: Option<Value>| Some(value.unwrap_or(Value::Null));
            object(vec![
                ("id", Some(string(objective_id))),
                (
                    "holdout",
                    found.and_then(|one| one.holdout.as_deref()).map(string),
                ),
                (
                    "match",
                    or_null(
                        found
                            .and_then(|one| one.detect.as_ref())
                            .map(Detector::to_value),
                    ),
                ),
                (
                    "sector",
                    or_null(
                        found
                            .and_then(|one| one.sector.as_ref())
                            .map(SectorTerm::to_value),
                    ),
                ),
                (
                    "until",
                    or_null(found.and_then(|one| one.until.as_deref()).map(string)),
                ),
                (
                    "over",
                    found.and_then(|one| one.over.as_deref()).map(string),
                ),
                (
                    "onAhead",
                    found.and_then(|one| one.on_ahead.as_deref()).map(string),
                ),
                ("measure", measured.map(Measure::to_value)),
                (
                    "direction",
                    measured.map(|_| {
                        found
                            .and_then(|one| one.direction.as_deref())
                            .map_or(Value::Null, string)
                    }),
                ),
                (
                    "tolerance",
                    measured.map(|_| {
                        found
                            .and_then(|one| one.tolerance)
                            .map_or(Value::Null, Value::Number)
                    }),
                ),
                (
                    "target",
                    measured.map(|_| {
                        found
                            .and_then(|one| one.target)
                            .map_or(Value::Null, Value::Number)
                    }),
                ),
            ])
        })
        .collect();
    object(vec![
        ("id", Some(string(&phase.id))),
        ("attested", Some(Value::Bool(phase.attested))),
        (
            "endState",
            Some(phase.end_state.clone().unwrap_or(Value::Null)),
        ),
        (
            "filters",
            phase
                .end_state
                .as_ref()
                .and_then(|one| tables_named_in(one, tables?)),
        ),
        ("grows", grows.as_deref().map(strings)),
        ("objectives", Some(Value::Array(listed))),
    ])
}

fn phase_index(phases: &[PhaseRule], id: Option<&str>) -> Option<usize> {
    let id = id?;
    phases.iter().position(|one| one.id == id)
}

/// The campaign's phases, in order, with the objective each endState adds; and which phase
/// names each objective.
fn lower_phases(
    lowering: &Lowering<'_, '_>,
    campaign: &Value,
    phase_specs: &[Value],
    objectives: &mut Vec<ObjectiveRule>,
) -> Result<(Vec<PhaseRule>, IndexMap<String, String>), Thrown> {
    let mut objective_ids: Vec<String> = objectives.iter().map(|one| one.id.clone()).collect();
    let mut named_by: IndexMap<String, String> = IndexMap::new();
    let mut phases: Vec<PhaseRule> = Vec::new();
    let last_index = phase_specs.len().saturating_sub(1);
    for (index, phase) in phase_specs.iter().enumerate() {
        let phase_id = text_of(phase, "id").unwrap_or("").to_owned();
        if phases.iter().any(|one| one.id == phase_id) {
            return lowering.refuse(&format!("names the phase \"{phase_id}\" twice."));
        }
        let listed = string_list(phase, "objectives").unwrap_or_default();
        for objective_id in &listed {
            if !objective_ids.contains(objective_id) {
                return lowering.refuse(&format!(
                    "phase \"{phase_id}\" names an objective \"{objective_id}\" the campaign does not declare."
                ));
            }
            let named = objectives.iter().find(|one| &one.id == objective_id);
            if named.is_some_and(|one| one.measure.is_some() && one.target.is_none()) {
                return lowering.refuse(&format!(
                    "phase \"{phase_id}\" names the scalar objective \"{objective_id}\", which states no `target`. A phase's objectives are what a sector must meet to leave it, and a number with no target is never met: give it one, or leave it out of every phase as a standing measure."
                ));
            }
            if let Some(already) = named_by.get(objective_id) {
                return lowering.refuse(&format!(
                    "names the objective \"{objective_id}\" in two phases (\"{already}\" and \"{phase_id}\"); an objective belongs to at most one."
                ));
            }
            named_by.insert(objective_id.clone(), phase_id.clone());
        }

        let mut expanded = listed;
        if let Some(end_state) = field(phase, "endState") {
            let families = end_state_families_of(end_state, lowering.context)?;
            if families.is_empty() {
                return lowering.refuse(&format!(
                    "phase \"{phase_id}\" carries an `endState` that lowers to no rule at all."
                ));
            }
            for family in families {
                let objective_id = end_state_objective_id(family);
                if objective_ids.contains(&objective_id) {
                    return lowering.refuse(&format!(
                        "declares an objective \"{objective_id}\", which its endState needs for itself."
                    ));
                }
                objective_ids.push(objective_id.clone());
                named_by.insert(objective_id.clone(), phase_id.clone());
                expanded.push(objective_id.clone());
                objectives.push(ObjectiveRule {
                    name: format!("campaign/{}/{objective_id}", lowering.id),
                    id: objective_id,
                    campaign: lowering.id.to_owned(),
                    message: text_of(campaign, "how").map_or_else(
                        || format!("The sector's end state, as phase \"{phase_id}\" writes it: a {family} violation against the sector-relative tree."),
                        ToOwned::to_owned,
                    ),
                    intent: None,
                    holdout: Some("declaration".to_owned()),
                    detect: None,
                    sector: None,
                    measure: None,
                    direction: None,
                    tolerance: None,
                    target: None,
                    end_state: Some(EndStateOf {
                        phase: phase_id.clone(),
                        family: family.to_owned(),
                    }),
                    until: None,
                    over: None,
                    on_ahead: None,
                    probes: Probes::default(),
                });
            }
        }

        let attested = bool_of(phase, "attested") == Some(true);
        let defined = !expanded.is_empty() || attested;
        if !defined && !has(phase, "intent") {
            return lowering.refuse(&format!(
                "phase \"{phase_id}\" names no objective and states no `intent`. An open phase is a stated intent; a defined one names at least one objective (or is attested)."
            ));
        }
        if !defined && index != last_index {
            return lowering.refuse(&format!(
                "phase \"{phase_id}\" is open (it names no objective) and is not last. A plan that has not been written cannot sit in the middle of one that has."
            ));
        }
        let grows = string_list(phase, "grows").filter(|one| !one.is_empty());
        let concessions = field(phase, "concessions")
            .and_then(Value::as_array)
            .map_or_default(|all| {
                all.iter()
                    .map(|one| PhaseConcession {
                        reason: text_of(one, "reason").unwrap_or("").to_owned(),
                        at: text_of(one, "at").unwrap_or("").to_owned(),
                        by: opt_text(one, "by"),
                    })
                    .collect()
            });
        phases.push(PhaseRule {
            id: phase_id,
            intent: opt_text(phase, "intent"),
            objectives: expanded,
            attested,
            on_touch: opt_text(phase, "onTouch"),
            on_ahead: opt_text(phase, "onAhead"),
            grows,
            end_state: field(phase, "endState").cloned(),
            concessions,
            definition: Value::Null,
            hash: String::new(),
        });
    }
    Ok((phases, named_by))
}

/// Each objective's window, `onAhead` and `grows` against the phases: one that would never
/// apply is refused.
fn check_phase_windows(
    lowering: &Lowering<'_, '_>,
    objectives: &[ObjectiveRule],
    phases: &[PhaseRule],
    named_by: &IndexMap<String, String>,
) -> Result<(), Thrown> {
    for objective in objectives {
        let Some(until) = &objective.until else {
            continue;
        };
        let Some(to) = phase_index(phases, Some(until)) else {
            return lowering.refuse(&format!(
                "objective \"{}\" runs `until: {until}`, and no phase has that id.",
                objective.id
            ));
        };
        if let Some(from) = phase_index(phases, named_by.get(&objective.id).map(String::as_str))
            && to <= from
        {
            let named = phases.get(from).map_or("", |one| one.id.as_str());
            return lowering.refuse(&format!(
                "objective \"{}\" is named by phase \"{named}\" and runs `until: {until}`, which is not after it; the window is empty.",
                objective.id
            ));
        }
    }

    for objective in objectives {
        if objective.on_ahead.is_none() {
            continue;
        }
        let what = format!("objective \"{}\" sets `onAhead`", objective.id);
        if objective.measure.is_some() {
            return lowering.refuse(&format!(
                "{what} and is a scalar objective, which holds nothing out to be paid ahead."
            ));
        }
        if objective.over.is_some() {
            return lowering.refuse(&format!(
                "{what} and is `over: shared`; the shared files stand on no phase to be ahead of."
            ));
        }
        match phase_index(phases, named_by.get(&objective.id).map(String::as_str)) {
            None => {
                return lowering.refuse(&format!(
                    "{what} and no phase names it, so it is in window everywhere and never ahead; the setting would never apply."
                ));
            }
            Some(0) => {
                return lowering.refuse(&format!(
                    "{what} and is named by the first phase, which every sector has reached; the setting would never apply."
                ));
            }
            Some(_) => {}
        }
    }

    for (index, phase) in phases.iter().enumerate() {
        for objective_id in phase.grows.iter().flatten() {
            let Some(objective) = objectives.iter().find(|one| &one.id == objective_id) else {
                return lowering.refuse(&format!(
                    "phase \"{}\" grows an objective \"{objective_id}\" the campaign does not declare.",
                    phase.id
                ));
            };
            if objective.measure.is_none() {
                return lowering.refuse(&format!(
                    "phase \"{}\" grows \"{objective_id}\", which is not a scalar objective. A holdout is conceded by name, with a reason; only a number can be expected to rise.",
                    phase.id
                ));
            }
            if phase.objectives.is_empty() && !phase.attested {
                return lowering.refuse(&format!(
                    "phase \"{}\" is open and grows \"{objective_id}\". An open phase has no end a rise is on the way to; define the phase, or concede the rise.",
                    phase.id
                ));
            }
            // `findIndex` answers -1 for a phase no one names.
            let from = phase_index(phases, named_by.get(objective_id).map(String::as_str))
                .map_or(-1, |at| i64::try_from(at).unwrap_or(i64::MAX));
            let to = match &objective.until {
                None => i64::MAX,
                Some(until) => phase_index(phases, Some(until))
                    .map_or(-1, |at| i64::try_from(at).unwrap_or(i64::MAX)),
            };
            let at = i64::try_from(index).unwrap_or(i64::MAX);
            if at < from || at >= to {
                return lowering.refuse(&format!(
                    "phase \"{}\" grows \"{objective_id}\", which is not in window there; the entry would never apply.",
                    phase.id
                ));
            }
        }
    }
    Ok(())
}

fn lower_campaign(
    id: &str,
    campaign: &Value,
    context: &LowerContext<'_>,
) -> Result<CampaignRule, Thrown> {
    let lowering = Lowering { id, context };

    let scope_spec = field(campaign, "scope");
    let (scope_globs, extensions) = match scope_spec {
        None => (vec!["**".to_owned()], Vec::new()),
        Some(Value::Object(_)) => {
            let spec = scope_spec.unwrap_or(&Value::Null);
            (
                globs_of(field(spec, "path")),
                string_list(spec, "extensions").unwrap_or_default(),
            )
        }
        Some(other) => (globs_of(Some(other)), Vec::new()),
    };

    let mut objectives: Vec<ObjectiveRule> = Vec::new();
    if let Some(all) = field(campaign, "objectives").and_then(Value::as_object) {
        for (objective_id, spec) in all.iter() {
            objectives.push(lower_objective(&lowering, campaign, objective_id, spec)?);
        }
    }

    let perimeter = match field(campaign, "perimeter") {
        Some(spec) => Some(lower_perimeter(&lowering, spec)?),
        None => None,
    };
    if let Some(PerimeterRule::Match { probes, .. }) = &perimeter
        && probes.fires.is_empty()
    {
        return lowering.refuse(
            "has a `match` perimeter with no `probes.fires`. A perimeter is the sector's identity across every phase, so it is proven on a sector in its end shape as well as its first.",
        );
    }

    let mut phase_specs: Vec<Value> = field(campaign, "phases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(end_state) = field(campaign, "endState") {
        match phase_specs.last_mut() {
            None => phase_specs.push(object(vec![
                ("id", Some(string("end"))),
                ("endState", Some(end_state.clone())),
            ])),
            Some(last) if has(last, "endState") => {
                return lowering.refuse(
                    "writes an `endState` on the campaign and on its last phase; write one.",
                );
            }
            Some(Value::Object(last)) => last.insert("endState", end_state.clone()),
            Some(_) => {}
        }
    }

    let (mut phases, named_by) = lower_phases(&lowering, campaign, &phase_specs, &mut objectives)?;

    check_phase_windows(&lowering, &objectives, &phases, &named_by)?;

    let definitions: Vec<Value> = phases
        .iter()
        .map(|phase| phase_definition(phase, &objectives, lowering.context.filters))
        .collect();
    for (phase, definition) in phases.iter_mut().zip(definitions) {
        phase.hash = digest(&definition);
        phase.definition = definition;
    }

    if matches!(perimeter, Some(PerimeterRule::Marker { .. }))
        && phases.iter().any(|phase| phase.end_state.is_some())
    {
        return lowering.refuse(
            "carries an `endState` over a `marker` perimeter. A marker may list the globs it owns, so a sector may have several roots, and a sector-relative tree needs one: use a `glob`, `file` or `nx` perimeter, or reach one root first with a `oneRoot` objective.",
        );
    }

    let paths = |globs: Vec<String>| -> Result<Vec<String>, Thrown> {
        globs.iter().map(|one| lowering.as_path(one)).collect()
    };
    Ok(CampaignRule {
        name: format!("campaign/{id}"),
        id: id.to_owned(),
        title: opt_text(campaign, "title"),
        why: opt_text(campaign, "why"),
        owner: opt_text(campaign, "owner"),
        scope: paths(scope_globs)?,
        extensions,
        legacy: match field(campaign, "legacy") {
            Some(one) => Some(paths(globs_of(Some(one)))?),
            None => None,
        },
        shared: match field(campaign, "shared") {
            Some(one) => Some(paths(globs_of(Some(one)))?),
            None => None,
        },
        perimeter,
        on_touch: opt_text(campaign, "onTouch"),
        on_ahead: opt_text(campaign, "onAhead"),
        phases,
        objectives,
        stale_after: text_of(campaign, "staleAfter").map(duration_ms),
        on_complete: text_of(campaign, "onComplete").unwrap_or("keep").to_owned(),
    })
}

/// Every campaign in the manifest, lowered (`lowerCampaigns`).
pub fn lower_campaigns(
    spec: &CampaignsSpec,
    context: &LowerContext<'_>,
) -> Result<Vec<CampaignRule>, Thrown> {
    spec.campaigns
        .iter()
        .map(|(id, campaign)| lower_campaign(id, campaign, context))
        .collect()
}
