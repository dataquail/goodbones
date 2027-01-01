//! From what the manifest says to the rules a workspace is held to.

use goodbones_core::kernel::js_regex::JsRegex;
use goodbones_core::kernel::manifest_path::{ManifestPath, Segment};
use goodbones_core::kernel::paths;
use goodbones_core::modules::manifest::domain::expand::{Substitution, fragment_of};
use goodbones_core::modules::manifest::domain::filters::Filters;
use goodbones_core::modules::manifest::domain::glob::{
    CaptureIndex, GlobOptions, anchored, excepting, glob_to_regex_source,
};
use goodbones_core::modules::manifest::domain::lower::{PlacedNode, expand_aliases, probe_path_of};
use goodbones_core::modules::manifest::domain::manifest::Globs;
use goodbones_core::modules::manifest::domain::pattern::{Pattern, placeholder};
use goodbones_core::modules::manifest::domain::probe::no_predicate;
use goodbones_core::modules::manifest::domain::rules::StatedId;
use indexmap::IndexMap;

use crate::modules::manifests::domain::policy::{
    Allowlist, CargoPolicy, CfgRule, Check, CheckKind, FeatureRule, Grant, List, NamePattern,
    OnlyRule, OptionalRule, Selector, Slack, Within, Written,
};
use crate::modules::manifests::domain::spec::{CargoSpec, CheckSpec, NodeSpec, ScopedCheckSpec};

const DEFAULT_MESSAGE: &str = "A crate takes only the dependencies its node grants. Grant it in the manifest deliberately, or leave it out.";

/// A `cargo` the family refuses to load, where it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub path: ManifestPath,
    pub detail: String,
}

/// A node and its `cargo`.
pub struct StatedNode<'n> {
    pub placed: &'n PlacedNode,
    pub spec: NodeSpec,
}

pub struct CompileInput<'i> {
    pub spec: &'i CargoSpec,
    pub nodes: &'i [StatedNode<'i>],
    pub aliases: &'i IndexMap<String, String>,
    pub filters: Filters<'i>,
    pub substitutions: &'i [Substitution],
    pub policy_file: String,
}

fn regex(source: &str, path: &ManifestPath) -> Result<JsRegex, Refusal> {
    JsRegex::new(source).map_err(|error| Refusal {
        path: path.clone(),
        detail: error.to_string(),
    })
}

fn under(path: &ManifestPath, keys: &[Segment]) -> ManifestPath {
    path.iter().chain(keys).cloned().collect()
}

/// The name a node's rules go by. The core names `./` with nothing.
fn name_of(node: &PlacedNode) -> &str {
    if node.name.is_empty() {
        "."
    } else {
        &node.name
    }
}

/// A node's source with its `.` segments out, as a crate's folder is written: `./` is the root,
/// whose folder is `""`. The core matches keys as they are written, and goes on doing so.
fn without_dots(source: &str) -> String {
    let mut out = source.to_owned();
    while out.contains(r"/\./") {
        out = out.replace(r"/\./", "/");
    }
    // At either end of the path, or of one of a key's `a | b` alternatives.
    for (dotted, plain) in [
        (r"(?:\./", "(?:"),
        (r"|\./", "|"),
        (r"/\.|", "|"),
        (r"/\.)", ")"),
        (r"(?:\.|", "(?:|"),
        (r"|\.|", "||"),
        (r"|\.)", "|)"),
    ] {
        out = out.replace(dotted, plain);
    }
    let out = out.strip_prefix(r"\./").unwrap_or(&out);
    let out = out.strip_suffix(r"/\.").unwrap_or(out);
    if out == r"\." {
        String::new()
    } else {
        out.to_owned()
    }
}

/// The crates at a node's folder or beneath it. Nothing is beneath the root but the root
/// package: a node at `./` is about that one crate.
fn folder_regex(node: &PlacedNode) -> Result<JsRegex, Refusal> {
    let source = without_dots(&node.source);
    regex(&anchored(&format!("{source}(?:/.*)?")), &node.path)
}

/// `**/` as Cargo's globs have it: no folder, or any number. The core's wants one at least.
fn any_depth(source: &str) -> String {
    let source = match source.strip_prefix(".*/") {
        Some(rest) => format!("(?:.*/)?{rest}"),
        None => source.to_owned(),
    };
    source.replace("/.*/", "/(?:.*/)?")
}

fn name_pattern(
    written: &str,
    node: &PlacedNode,
    path: &ManifestPath,
) -> Result<NamePattern, Refusal> {
    let compiled = glob_to_regex_source(
        written,
        &node.captures,
        GlobOptions::referring(node.next_group),
    )
    .map_err(|error| Refusal {
        path: path.clone(),
        detail: error.0,
    })?;
    // Compiled once here with each `$n` read as a letter, so a bad class is refused at load.
    let source = anchored(&compiled.source);
    regex(&placeholder(&source), path)?;
    Ok(NamePattern {
        written: written.to_owned(),
        source,
    })
}

impl NodeSpec {
    fn list(&self, list: List) -> &[String] {
        match list {
            List::Workspace => &self.workspace,
            List::External => &self.external,
            List::DevWorkspace => &self.dev_workspace,
            List::DevExternal => &self.dev_external,
        }
        .as_deref()
        .unwrap_or_default()
    }
}

struct Compiler<'i> {
    substitutions: &'i [Substitution],
}

/// What a node adds up to with its ancestors'.
#[derive(Default)]
struct Merged {
    message: Option<String>,
    grants: Vec<Grant>,
    only: Vec<OnlyRule>,
    optional: Vec<OptionalRule>,
}

impl Compiler<'_> {
    fn written(&self, node: &PlacedNode, path: &[Segment]) -> Written {
        Written {
            node: name_of(node).to_owned(),
            path: node.path.clone(),
            fragment: fragment_of(self.substitutions, path),
        }
    }

    fn add(&self, stated: &StatedNode<'_>, merged: &mut Merged) -> Result<(), Refusal> {
        let StatedNode { placed, spec } = stated;
        let at = under(&placed.path, &["cargo".into()]);
        if spec.reset == Some(true) {
            *merged = Merged::default();
        }
        if spec.message.is_some() {
            merged.message.clone_from(&spec.message);
        }
        for list in List::ALL {
            for (index, entry) in spec.list(list).iter().enumerate() {
                let path = under(&at, &[list.key().into(), index.into()]);
                merged.grants.push(Grant {
                    list,
                    name: name_pattern(entry, placed, &path)?,
                    written: self.written(placed, &path),
                });
            }
        }
        for (dependency, captures) in spec.only.iter().flatten() {
            let path = under(&at, &["only".into(), dependency.as_str().into()]);
            if captures.is_empty() {
                return Err(Refusal {
                    path,
                    detail: "`only` names no capture, so it limits nothing".to_owned(),
                });
            }
            let mut rule = OnlyRule {
                dependency: name_pattern(dependency, placed, &path)?,
                under: IndexMap::new(),
            };
            for (capture, values) in captures {
                let path = under(&path, &[capture.as_str().into()]);
                if !placed.captures.contains_key(capture) {
                    return Err(Refusal {
                        path,
                        detail: format!(
                            "`{{{capture}}}` is not a capture this node's path declares"
                        ),
                    });
                }
                let values = values
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        let written = self.written(placed, &under(&path, &[index.into()]));
                        (value.clone(), written)
                    })
                    .collect();
                rule.under.insert(capture.clone(), values);
            }
            merged.only.push(rule);
        }
        for (dependency, features) in spec.optional.iter().flatten() {
            let path = under(&at, &["optional".into(), dependency.as_str().into()]);
            merged.optional.push(OptionalRule {
                dependency: name_pattern(dependency, placed, &path)?,
                features: features
                    .iter()
                    .enumerate()
                    .map(|(index, one)| name_pattern(one, placed, &under(&path, &[index.into()])))
                    .collect::<Result<_, _>>()?,
            });
        }
        // What narrows a grant is refused where nothing is granted: it reads as a permission.
        let narrowed = spec
            .only
            .iter()
            .flat_map(IndexMap::keys)
            .map(|one| ("only", one));
        let optional = spec.optional.iter().flat_map(IndexMap::keys);
        for (key, dependency) in narrowed.chain(optional.map(|one| ("optional", one))) {
            let path = under(&at, &[key.into(), dependency.as_str().into()]);
            let named = name_pattern(dependency, placed, &path)?;
            if !merged.grants.iter().any(|one| one.name.may_meet(&named)) {
                return Err(Refusal {
                    path,
                    detail: format!(
                        "no list grants `{dependency}`, so `{key}` narrows nothing. Name it in a list too"
                    ),
                });
            }
        }
        Ok(())
    }
}

fn is_beneath(node: &PlacedNode, ancestor: &PlacedNode) -> bool {
    node.path.len() > ancestor.path.len() && node.path.starts_with(&ancestor.path)
}

/// A folder as a crate's is written: normalized, and `""` at the root.
fn folder_of(path: &str) -> String {
    let path = paths::normalize(path);
    if path == "." { String::new() } else { path }
}

fn selector_of(node: &PlacedNode, from_not: Vec<JsRegex>) -> Result<Selector, Refusal> {
    Ok(Selector {
        from: folder_regex(node)?,
        from_not: from_not.into_iter().map(Pattern::from).collect(),
        captures: node.captures.clone(),
        probe: folder_of(&probe_path_of(&node.glob, "")),
    })
}

/// A path as the workspace writes one: `./Cargo.toml` is `Cargo.toml`, or no crate's would equal
/// it. The repository itself is `""`.
fn repository_path(written: &str, at: &[Segment]) -> Result<String, Refusal> {
    let path = paths::normalize(written);
    if path.starts_with('/') || path.split('/').any(|one| one == "..") {
        return Err(Refusal {
            path: at.to_vec(),
            detail: format!("`{written}` lies outside the repository"),
        });
    }
    Ok(folder_of(&path))
}

/// `within` and `withinNot`: globs over crate folders, normalized as the folders are.
fn within_of(
    check: &str,
    spec: &ScopedCheckSpec,
    aliases: &IndexMap<String, String>,
) -> Result<Within, Refusal> {
    let at = |key: &str| -> ManifestPath {
        vec!["cargo".into(), "checks".into(), check.into(), key.into()]
    };
    let folders = |globs: Option<&Globs>, key: &str| -> Result<Vec<String>, Refusal> {
        let written = globs.map_or_default(Globs::list);
        written
            .iter()
            .map(|one| {
                let glob = repository_path(&expand_aliases(one, aliases), &at(key))?;
                if paths::basename(&glob) == "Cargo.toml" {
                    return Err(Refusal {
                        path: at(key),
                        detail: format!(
                            "`{one}` names a file, and this selects the folders crates are in. Leave `Cargo.toml` off"
                        ),
                    });
                }
                // `**/**` is `**`, and `any_depth` reads each on its own.
                let mut segments: Vec<&str> = glob.split('/').collect();
                segments.dedup_by(|one, before| *one == "**" && *before == "**");
                Ok(segments.join("/"))
            })
            .collect()
    };
    let compiled = |globs: &[String], key: &str| -> Result<Vec<JsRegex>, Refusal> {
        globs
            .iter()
            .map(|glob| {
                let compiled =
                    glob_to_regex_source(glob, &CaptureIndex::new(), GlobOptions::referring(1))
                        .map_err(|error| Refusal {
                            path: at(key),
                            detail: error.0,
                        })?;
                regex(&anchored(&any_depth(&compiled.source)), &at(key))
            })
            .collect()
    };
    let globs = folders(spec.within.as_ref(), "within")?;
    let not = folders(spec.within_not.as_ref(), "withinNot")?;
    Ok(Within {
        within: compiled(&globs, "within")?,
        within_not: compiled(&not, "withinNot")?,
        globs,
    })
}

fn checks_of(spec: &CargoSpec, aliases: &IndexMap<String, String>) -> Result<Vec<Check>, Refusal> {
    let stated = &spec.checks;
    let mut out = Vec::new();
    let mut push = |name: &str, message: &str, kind: CheckKind| {
        out.push(Check {
            name: format!("cargo/{name}"),
            message: message.to_owned(),
            kind,
        });
    };
    if let Some(declared) = &stated.declared {
        let within = within_of("declared", declared, aliases)?;
        push("declared", &declared.message, CheckKind::Declared(within));
    }
    let simple: [(&str, &Option<CheckSpec>, CheckKind); 4] = [
        ("noRenames", &stated.no_renames, CheckKind::NoRenames),
        ("lints", &stated.lints, CheckKind::Lints),
        (
            "workspaceForbidsUnsafe",
            &stated.workspace_forbids_unsafe,
            CheckKind::WorkspaceForbidsUnsafe,
        ),
        (
            "forbidUnsafe",
            &stated.forbid_unsafe,
            CheckKind::ForbidUnsafe,
        ),
    ];
    for (name, check, kind) in simple {
        if let Some(check) = check {
            push(name, &check.message, kind);
        }
    }
    if let Some(members) = &stated.members {
        let within = within_of("members", members, aliases)?;
        push("members", &members.message, CheckKind::Members(within));
    }
    Ok(out)
}

/// Whether what no predicate is called reads as the name of a target: `wasm32-wasip1`, `*-apple-darwin`,
/// `mine.json`. Three words of a predicate do not, as `target-has-atomic`.
fn reads_as_a_triple(written: &str) -> bool {
    let is_of_one = |one: char| one.is_alphanumeric() || "_-.*?".contains(one);
    let mut words = written.split('-');
    let has_digit = |word: &str| word.contains(|one: char| one.is_ascii_digit());
    let begins_with_an_arch = words.next().is_some_and(has_digit);
    let more = words.count();
    written.chars().all(is_of_one)
        && !written.starts_with("target-")
        && (more > 1 || more == 1 && begins_with_an_arch || written.ends_with(".json"))
}

/// The `cfg` entries of a node.
fn add_cfgs(
    input: &CompileInput<'_>,
    stated: &StatedNode<'_>,
    policy: &mut CargoPolicy,
) -> Result<(), Refusal> {
    let StatedNode { placed, spec } = stated;
    for (index, entry) in spec.cfg.iter().flatten().enumerate() {
        let at = under(&placed.path, &["cargo".into(), "cfg".into(), index.into()]);
        let place = format!("{}/cargo-cfg-{index}", name_of(placed));
        policy.ids.extend(entry.id.iter().map(|id| StatedId {
            id: id.clone(),
            message: Some(entry.message.clone()),
            path: at.clone(),
        }));
        let refused = |keys: &[Segment], detail: &str| Refusal {
            path: under(&at, keys),
            detail: detail.to_owned(),
        };
        match &entry.forbid {
            None if !entry.triples => {
                return Err(refused(
                    &[],
                    "this forbids nothing. Write `forbid`, with the names of predicates, or `triples: true`",
                ));
            }
            Some(names) if names.is_empty() && entry.triples => {
                return Err(refused(
                    &["forbid".into()],
                    "this names no predicate. Leave it out: `triples: true` stands without it",
                ));
            }
            None | Some(_) => {}
        }
        let excepted = entry.except.as_ref().map_or_default(Globs::list);
        let except = excepted
            .iter()
            .map(|glob| {
                let refused = |detail: String| Refusal {
                    path: under(&at, &["except".into()]),
                    detail,
                };
                let glob = expand_aliases(glob, input.aliases);
                if paths::basename(&glob) == "Cargo.toml" {
                    return Err(refused(format!(
                        "`{glob}` names a file, and this names the folders crates are in. Leave `Cargo.toml` off"
                    )));
                }
                // Each is a folder, with the `/` that says so or without.
                let glob = glob.trim_end_matches('/');
                let source = excepting(glob, &placed.captures, input.filters)
                    .map_err(|error| refused(error.0))?;
                Pattern::new(&source).map_err(|error| refused(error.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        policy.cfgs.push(CfgRule {
            name: entry.id.clone().unwrap_or_else(|| place.clone()),
            place,
            message: entry.message.clone(),
            selector: selector_of(placed, Vec::new())?,
            except,
            triples: entry.triples,
            forbid: entry
                .forbid
                .iter()
                .flatten()
                .enumerate()
                .map(|(index, one)| {
                    let path = under(&at, &["forbid".into(), index.into()]);
                    // Cargo's names are smaller than rustc's.
                    let is_letter = |one: char| one == '_' || one.is_ascii_alphanumeric();
                    if let Some(why) = no_predicate(one, is_letter) {
                        let why = match (reads_as_a_triple(one), entry.triples) {
                            (false, _) => why,
                            (true, false) => "the name of a target, and `forbid` takes predicates. Write `triples: true` in place of this name, which refuses a table for any triple.".to_owned(),
                            (true, true) => "the name of a target, and `forbid` takes predicates. Leave it out: `triples: true` refuses a table for any triple.".to_owned(),
                        };
                        return Err(Refusal {
                            path,
                            detail: format!("this is \"{one}\", {why}"),
                        });
                    }
                    name_pattern(one, placed, &path)
                })
                .collect::<Result<_, _>>()?,
        });
    }
    Ok(())
}

pub fn compile(input: &CompileInput<'_>) -> Result<CargoPolicy, Refusal> {
    let compiler = Compiler {
        substitutions: input.substitutions,
    };
    let mut policy = CargoPolicy {
        manifest: repository_path(
            input.spec.manifest.as_deref().unwrap_or("Cargo.toml"),
            &["cargo".into(), "manifest".into()],
        )?,
        policy_file: input.policy_file.clone(),
        checks: checks_of(input.spec, input.aliases)?,
        slack: input.spec.slack.as_ref().map(|slack| Slack {
            message: slack.message.clone(),
            ceiling: slack.ceiling,
        }),
        ..CargoPolicy::default()
    };
    for stated in input.nodes {
        let StatedNode { placed, spec } = stated;
        if !placed.folder {
            return Err(Refusal {
                path: under(&placed.path, &["cargo".into()]),
                detail:
                    "`cargo` is about the crates in a folder, and this key names a file. State it on the crate's folder"
                        .to_owned(),
            });
        }
        // Ancestors come first: the tree is placed in the order it is written.
        let mut merged = Merged::default();
        for ancestor in input
            .nodes
            .iter()
            .filter(|one| is_beneath(placed, one.placed))
        {
            compiler.add(ancestor, &mut merged)?;
        }
        compiler.add(stated, &mut merged)?;
        let message = merged
            .message
            .clone()
            .unwrap_or_else(|| DEFAULT_MESSAGE.to_owned());

        for (index, feature) in spec.features.iter().flatten().enumerate() {
            let at = under(
                &placed.path,
                &["cargo".into(), "features".into(), index.into()],
            );
            let place = format!("{}/cargo-features-{index}", name_of(placed));
            let message = feature.message.as_ref().unwrap_or(&message);
            policy.ids.extend(feature.id.iter().map(|id| StatedId {
                id: id.clone(),
                message: Some(message.clone()),
                path: at.clone(),
            }));
            policy.features.push(FeatureRule {
                name: feature.id.clone().unwrap_or_else(|| place.clone()),
                place,
                message: message.clone(),
                selector: selector_of(placed, Vec::new())?,
                dependency: name_pattern(
                    &feature.dependency,
                    placed,
                    &under(&at, &["dependency".into()]),
                )?,
                forbid: feature
                    .forbid
                    .iter()
                    .enumerate()
                    .map(|(index, one)| {
                        let path = under(&at, &["forbid".into(), index.into()]);
                        name_pattern(one, placed, &path)
                    })
                    .collect::<Result<_, _>>()?,
            });
        }
        add_cfgs(input, stated, &mut policy)?;
        if !spec.states_allowlist() {
            continue;
        }
        let deeper = input
            .nodes
            .iter()
            .filter(|one| is_beneath(one.placed, placed) && one.spec.states_allowlist())
            .map(|one| folder_regex(one.placed))
            .collect::<Result<Vec<_>, _>>()?;
        let package = spec
            .package
            .as_ref()
            .map(|package| {
                let path = under(&placed.path, &["cargo".into(), "package".into()]);
                name_pattern(package, placed, &path)
            })
            .transpose()?;
        policy.allowlists.push(Allowlist {
            name: format!("{}/cargo", name_of(placed)),
            message,
            selector: selector_of(placed, deeper)?,
            package,
            grants: merged.grants,
            only: merged.only,
            optional: merged.optional,
        });
    }
    Ok(policy)
}
