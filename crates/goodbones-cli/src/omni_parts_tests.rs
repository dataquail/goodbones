//! That each part of omni-template's policy does something (#361). `parts.test.yaml`, beside the
//! policy, plants what a part alone refuses and names the part by `holds`. Here every part that the
//! manifest has must be one of those, and with the parts of an entry taken out none of its verdicts
//! may hold.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use serde_json::{Value, json};

use crate::omni_tests::{FIXTURE, POLICY, held, yaml};
use crate::tests::{invoke_by, write};

const PLANTS: &str = include_str!("../../goodbones-rust/tests/fixtures/omni/parts.test.yaml");

/// The parts that can go and leave every answer as it is, each with the reason.
const IDLE: [(&str, &str); 8] = [
    (
        "endpoint-integration-test: except crates/modules/*/interface/src/*/login/endpoint.rs",
        "wider, it excepts all of login/, and the rule reads files named endpoint.rs alone",
    ),
    (
        "endpoint-integration-test: except crates/modules/*/interface/src/*/logout/endpoint.rs",
        "wider, it excepts all of logout/, and the rule reads files named endpoint.rs alone",
    ),
    (
        "root-ops-only-from-command-handlers: except crates/modules/*/domain/src/",
        "wider, it excepts all of domain/, whose layout has no source outside src/",
    ),
    (
        "constituent-ops-are-domain-private: except crates/modules/*/domain/src/",
        "wider, it excepts all of domain/, whose layout has no source outside src/",
    ),
    (
        "platform-surface-only-at-roots: matchNot crates/modules/{module}/module/src/platform.rs",
        "wider, it leaves out all of module/src/, and `match` has platform.rs alone",
    ),
    (
        "a-tier-has-one-name: match *_live",
        "it is in the list that a-tier-is-a-file shares, and `matchNot` takes it out",
    ),
    (
        "platform-seams-name-no-persistence: except crates/platform-infra/src/email/daily_capped_mailer.rs at crates/platform-infra/src/runtime/ | observability/ | auth/ | http",
        "the entry is shared with email/, and the file is there",
    ),
    (
        "platform-seams-name-no-persistence: except crates/platform-infra/src/email/mailer_live.rs at crates/platform-infra/src/runtime/ | observability/ | auth/ | http",
        "the entry is shared with email/, and the file is there",
    ),
];

/// The keys whose lists are read an item at a time.
const LISTS: [&str; 13] = [
    "match",
    "symbols",
    "external",
    "files",
    "paths",
    "items",
    "itemsNot",
    "visibility",
    "kinds",
    "within",
    "forbid",
    "module",
    "requires",
];
/// The families, which say what a `requires` or an `external` inside them is.
const FAMILIES: [&str; 7] = [
    "imports", "members", "surface", "requires", "cargo", "graph", "exports",
];
const UNREAD: [&str; 7] = [
    "message", "probe", "resolve", "aliases", "filters", "limits", "defs",
];

/// How a part is taken out of the manifest.
#[derive(Debug, Clone)]
enum Cut {
    /// The key itself.
    Key(Vec<String>),
    /// One text of the list there.
    Item(Vec<String>, String),
    /// The glob there, alone or by its place in the list, takes in the folder above it.
    Widen(Vec<String>, usize, String),
}

/// A part's rule, what it is, and the node it is at.
type Named = (String, String, String);

/// Where the walk is: the path in the manifest, and the node, the rule and the family there.
#[derive(Clone, Default)]
struct At {
    path: Vec<String>,
    node: String,
    rule: String,
    family: String,
}

impl At {
    fn below(&self, key: &str) -> At {
        let mut path = self.path.clone();
        path.push(key.to_owned());
        At {
            path,
            ..self.clone()
        }
    }
}

struct Parts<'m> {
    manifest: &'m Value,
    found: BTreeMap<Named, Vec<Cut>>,
}

/// A glob over all that is in the folder of what `glob` is over.
fn wider(glob: &str) -> Option<String> {
    let whole = glob.trim_end_matches('/');
    let (above, _) = whole
        .strip_suffix("/**")
        .unwrap_or(whole)
        .rsplit_once('/')?;
    Some(format!("{above}/**"))
}

fn texts(value: &Value) -> Vec<String> {
    let all = match value {
        Value::Array(all) => all.as_slice(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_) => {
            std::slice::from_ref(value)
        }
    };
    all.iter()
        .filter_map(|one| one.as_str().map(str::to_owned))
        .collect()
}

impl Parts<'_> {
    fn put(&mut self, at: &At, what: String, cut: Cut) {
        let named = (at.rule.clone(), what, at.node.clone());
        self.found.entry(named).or_default().push(cut);
    }

    fn walk(&mut self, value: &Value, at: &At) {
        let fields = match value {
            Value::Array(all) => {
                for (place, one) in all.iter().enumerate() {
                    self.walk(one, &at.below(&place.to_string()));
                }
                return;
            }
            Value::Object(fields) => fields,
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => return,
        };
        if let (1, Some(Value::String(name))) = (fields.len(), fields.get("use")) {
            let path = vec!["defs".to_owned(), name.clone()];
            let shared = &self.manifest["defs"][name];
            return self.walk(shared, &At { path, ..at.clone() });
        }
        let mut at = at.clone();
        if let Some(id) = value["id"].as_str() {
            id.clone_into(&mut at.rule);
        } else if let (Some(name), "graph") = (value["name"].as_str(), at.family.as_str()) {
            name.clone_into(&mut at.rule);
        }
        let bounded = fields.contains_key("min") && fields.contains_key("max");
        for (key, one) in fields {
            if !UNREAD.contains(&key.as_str()) {
                self.field(key, one, bounded, &at);
            }
        }
    }

    fn field(&mut self, key: &str, one: &Value, bounded: bool, around: &At) {
        let mut at = around.below(key);
        match key {
            "tree" | "children" => {
                for (name, child) in one.as_object().into_iter().flatten() {
                    let name_of = name.trim_end_matches('/');
                    let node = if at.node.is_empty() {
                        name_of.to_owned()
                    } else {
                        format!("{}/{name_of}", at.node)
                    };
                    let path = at.below(name).path;
                    let at = At {
                        path,
                        node,
                        ..At::default()
                    };
                    self.walk(child, &at);
                }
                return;
            }
            "checks" => {
                for (check, body) in one.as_object().into_iter().flatten() {
                    let mut at = at.below(check);
                    at.rule = format!("cargo/{check}");
                    self.walk(body, &at);
                }
                return;
            }
            "only" | "optional" => {
                for library in one.as_object().into_iter().flatten().map(|(name, _)| name) {
                    let path = at.below(library).path;
                    self.put(&at, format!("{key} {library}"), Cut::Key(path));
                }
                return;
            }
            "except" | "matchNot" | "withinNot" => {
                for (place, glob) in texts(one).into_iter().enumerate() {
                    // One over a kind of file, `**/*_test.rs`, has no folder to widen to.
                    if let (false, Some(wide)) = (glob.starts_with("**/"), wider(&glob)) {
                        let cut = Cut::Widen(at.path.clone(), place, wide);
                        self.put(&at, format!("{key} {glob}"), cut);
                    }
                }
                return;
            }
            _ => {}
        }
        if key == "cargo" {
            at.rule = format!("{}/cargo", at.node);
        }
        // Outside a `deny` it is a list of grants, and an unused one is slack.
        let grants = key == "external"
            && !(at.family == "imports" && at.path.iter().any(|one| one == "deny"));
        if FAMILIES.contains(&key) {
            key.clone_into(&mut at.family);
        }
        let is_list = LISTS.contains(&key);
        match one {
            Value::Array(all) if is_list && !grants && all.len() > 1 => {
                for text in texts(one) {
                    let cut = Cut::Item(at.path.clone(), text.clone());
                    self.put(&at, format!("{key} {text}"), cut);
                }
            }
            Value::Array(_) | Value::Object(_) | Value::Null => {}
            Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                let narrows = ["tests", "package", "buildTargets"].contains(&key)
                    || (["min", "max"].contains(&key) && bounded);
                if narrows {
                    self.put(&at, key.to_owned(), Cut::Key(at.path.clone()));
                }
            }
        }
        if !is_list || key == "requires" {
            self.walk(one, &at);
        }
    }
}

/// Every part of the manifest by the name a plant gives it, `<rule>: <key> <text>`, with its node
/// after it where the rule has the same at another.
fn parts_of(manifest: &Value) -> BTreeMap<String, Vec<Cut>> {
    let mut parts = Parts {
        manifest,
        found: BTreeMap::new(),
    };
    parts.walk(manifest, &At::default());
    let mut times: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (rule, what, _) in parts.found.keys() {
        *times.entry((rule.clone(), what.clone())).or_default() += 1;
    }
    let mut out = BTreeMap::new();
    for ((rule, what, node), cuts) in parts.found {
        let alone = times[&(rule.clone(), what.clone())] == 1;
        let place = if alone {
            String::new()
        } else {
            format!(" at {node}")
        };
        out.insert(format!("{rule}: {what}{place}"), cuts);
    }
    out
}

/// What is at `path`: a list is entered by a place in it.
fn at<'v>(value: &'v mut Value, path: &[String]) -> &'v mut Value {
    path.iter().fold(value, |inside, key| match inside {
        Value::Array(all) => &mut all[key.parse::<usize>().unwrap()],
        Value::Object(fields) => fields.get_mut(key).unwrap(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            panic!("there is nothing in {inside}")
        }
    })
}

fn without(manifest: &Value, cuts: &[&Cut]) -> Value {
    let mut out = manifest.clone();
    for cut in cuts {
        match cut {
            Cut::Key(path) => {
                let (key, above) = path.split_last().unwrap();
                at(&mut out, above).as_object_mut().unwrap().remove(key);
            }
            Cut::Item(path, text) => {
                let list = at(&mut out, path).as_array_mut().unwrap();
                list.retain(|one| one.as_str() != Some(text));
            }
            Cut::Widen(path, place, wide) => match at(&mut out, path) {
                Value::Array(all) => all[*place] = json!(wide),
                one @ (Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_)
                | Value::Object(_)) => *one = json!(wide),
            },
        }
    }
    out
}

/// The parts that the plants of an entry say they hold.
fn held_by(entry: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for plant in entry["plant"].as_array().unwrap() {
        for text in ["text", "with"]
            .iter()
            .filter_map(|key| plant[key].as_str())
        {
            out.extend(
                text.lines()
                    .filter_map(|line| line.split_once(" holds "))
                    .map(|(_, part)| part.to_owned()),
            );
        }
    }
    out
}

/// The rows of `test` for an entry under a manifest, or none where that manifest is refused.
fn verdicts(folder: &Path, manifest: &Value, entry: &Value) -> Option<Vec<Value>> {
    let stated = json!({ "roots": ["crates", "xtask"], "plants": [entry] });
    write(folder, "architecture.json", &manifest.to_string());
    write(folder, "one.test.json", &stated.to_string());
    let config = folder.join("architecture.json");
    let one = folder.join("one.test.json");
    let argv = ["test", one.to_str().unwrap(), "--json"];
    let (result, terminal, _) = invoke_by(Path::new(FIXTURE), config.to_str(), &argv, &[], true);
    let printed = terminal.stdout.take();
    if printed.is_empty() {
        let why = result.unwrap_err().to_string();
        assert!(why.contains("architecture.json"), "{why}");
        return None;
    }
    let read: Value = serde_json::from_str(&printed).unwrap();
    Some(read["expectations"].as_array().unwrap().clone())
}

/// Those of `held` without which the entry's verdicts hold all the same. A manifest that is refused
/// for one of them says nothing of the others, so it is asked by halves.
fn idle(
    folder: &Path,
    manifest: &Value,
    parts: &BTreeMap<String, Vec<Cut>>,
    entry: &Value,
    held: &[String],
) -> Vec<String> {
    let cuts: Vec<&Cut> = held.iter().flat_map(|one| &parts[one]).collect();
    let Some(rows) = verdicts(folder, &without(manifest, &cuts), entry) else {
        if held.len() < 2 {
            return Vec::new();
        }
        let (first, second) = held.split_at(held.len() / 2);
        let mut out = idle(folder, manifest, parts, entry, first);
        out.extend(idle(folder, manifest, parts, entry, second));
        return out;
    };
    let rule_holds = |part: &String| {
        let row = rows
            .iter()
            .find(|row| part.starts_with(&format!("{}: ", row["rule"].as_str().unwrap())))
            .unwrap_or_else(|| panic!("{part}: the entry has no verdict of its rule"));
        row["holds"] == true
    };
    held.iter().filter(|one| rule_holds(one)).cloned().collect()
}

/// Runs over the entries on every core, with a folder of its own for each thread.
fn over_all(entries: &[Value], run: impl Fn(&Path, &Value) -> Vec<String> + Sync) -> Vec<String> {
    let next = AtomicUsize::new(0);
    let work = || {
        let folder = tempfile::tempdir().unwrap();
        let mut out = Vec::new();
        while let Some(entry) = entries.get(next.fetch_add(1, Ordering::Relaxed)) {
            out.extend(run(folder.path(), entry));
        }
        out
    };
    let cores = thread::available_parallelism().map_or(1, usize::from);
    thread::scope(|scope| {
        let workers: Vec<_> = (0..cores)
            .map(|_| {
                // The parsers recurse, as on the main thread.
                let thread = thread::Builder::new().stack_size(8 << 20);
                thread.spawn_scoped(scope, work).unwrap()
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|one| one.join().unwrap())
            .collect()
    })
}

#[test]
fn every_part_of_the_policy_is_held() {
    let policy = yaml(POLICY);
    let parts = parts_of(&policy);
    let entries = yaml(PLANTS)["plants"].as_array().unwrap().clone();
    let named: Vec<String> = entries.iter().flat_map(held_by).collect();
    let once: BTreeSet<&String> = named.iter().collect();
    assert_eq!(once.len(), named.len(), "a part is held twice");
    // With the policy whole every verdict holds, and there is one for each part.
    assert_eq!(held("parts.test.yaml").len(), named.len());
    let unknown: Vec<_> = once
        .iter()
        .filter(|one| !parts.contains_key(**one))
        .collect();
    assert!(
        unknown.is_empty(),
        "the policy has no such part: {unknown:#?}"
    );

    // What nothing is planted for: either the policy is refused without it, or it is idle.
    let entry = json!({ "name": "none", "plant": [], "allowed": ["domain-no-panics"] });
    let folder = tempfile::tempdir().unwrap();
    let bare: Vec<&str> = parts
        .iter()
        .filter(|(name, _)| !once.contains(name))
        .filter(|(_, cuts)| {
            let cuts: Vec<&Cut> = cuts.iter().collect();
            verdicts(folder.path(), &without(&policy, &cuts), &entry).is_some()
        })
        .map(|(name, _)| name.as_str())
        .collect();
    let mut known = IDLE.map(|(name, _)| name);
    known.sort_unstable();
    assert_eq!(bare, known);

    // With a wider exception a rule may have nothing left to show that it reports, and the policy is
    // refused: those go one at a time, so that the others of an entry can go at once.
    let widens = |part: &String| matches!(parts[part][0], Cut::Widen(..));
    let idle = over_all(&entries, |folder, entry| {
        let (alone, together): (Vec<_>, Vec<_>) = held_by(entry).into_iter().partition(widens);
        let sets = alone.chunks(1).chain([together.as_slice()]);
        sets.filter(|held| !held.is_empty())
            .flat_map(|held| idle(folder, &policy, &parts, entry, held))
            .collect()
    });
    assert_eq!(
        idle,
        Vec::<String>::new(),
        "no plant is refused by it alone"
    );
}

#[test]
fn a_part_that_another_plant_covers_is_seen() {
    let policy = yaml(POLICY);
    let parts = parts_of(&policy);
    let part = "domain-no-panics: match todo!".to_owned();
    let of = |text: &str| {
        let at = "crates/modules/todos/domain/src/todo/root_ops.rs";
        let plant = json!([{ "append": at, "text": text }]);
        let entry = json!({ "name": "one", "plant": plant, "refused": ["domain-no-panics"] });
        let folder = tempfile::tempdir().unwrap();
        let held = std::slice::from_ref(&part);
        idle(folder.path(), &policy, &parts, &entry, held)
    };
    assert_eq!(of("fn zz() { todo!() }\n"), Vec::<String>::new());
    assert_eq!(
        of("fn zz() { todo!(); panic!() }\n"),
        std::slice::from_ref(&part)
    );
}
