//! That each part of omni-template's policy does something (#361). `parts.test.yaml`, beside the
//! policy, plants what a part alone refuses and names the part by `holds`. Here every part that the
//! manifest has must be one of those, and with the parts of a plant taken out none of its verdicts
//! may hold.
//!
//! A part is of one entry of a rule: two entries with the same list have it twice. An entry, an
//! allowlist and a list of what a file owes are parts too, `the whole`. One with a smaller part that is
//! held is held by it, since what the part alone refuses is not refused without the entry either.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use serde_json::{Value, json};

use crate::omni_tests::{FIXTURE, POLICY, held, yaml};
use crate::tests::{invoke_by, write};

const PLANTS: &str = include_str!("../../goodbones-rust/tests/fixtures/omni/parts.test.yaml");

/// The parts that can go and leave every answer as it is, each with the reason.
const IDLE: [(&str, &str); 10] = [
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
        "a-tier-has-one-name: match *_live, entry 1",
        "it is in the list that a-tier-is-a-file shares, and `matchNot` takes it out",
    ),
    (
        "a-tier-has-one-name: match *_live, entry 2",
        "it is in the list that a-tier-is-a-file shares, and `matchNot` takes it out",
    ),
    (
        "platform-seams-name-no-persistence: except crates/platform-infra/src/email/daily_capped_mailer.rs at crates/platform-infra/src/runtime",
        "the entry is shared with email/, and the file is there",
    ),
    (
        "platform-seams-name-no-persistence: except crates/platform-infra/src/email/mailer_live.rs at crates/platform-infra/src/runtime",
        "the entry is shared with email/, and the file is there",
    ),
    (
        "target-cfg-only-in-runtime: except crates/platform-worker/ at xtask/src",
        "the entry is shared with crates/, and nothing under xtask/ is there",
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

const WHOLE: &str = "the whole";

/// How a part is taken out of the manifest.
#[derive(Debug, Clone)]
enum Cut {
    /// The key itself, or the entry of a list.
    Key(Vec<String>),
    /// One text of the list there.
    Item(Vec<String>, String),
    /// The glob there, alone or by its place in the list, takes in the folder above it.
    Widen(Vec<String>, usize, String),
}

/// A part of the manifest: the rule, what of it, the node, and the path of the entry around it.
struct Part {
    rule: String,
    what: String,
    node: String,
    entry: Vec<String>,
    cut: Cut,
}

/// Where the walk is: the path in the manifest, and the node, the rule, its entry and the family there.
#[derive(Clone, Default)]
struct At {
    path: Vec<String>,
    node: String,
    rule: String,
    entry: Vec<String>,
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

/// The manifest with each `use` as what it names, so that a part is cut where it is used alone.
fn expanded(value: &Value, defs: &Value) -> Value {
    match value {
        Value::Array(all) => all.iter().map(|one| expanded(one, defs)).collect(),
        Value::Object(fields) => match (fields.len(), fields.get("use")) {
            (1, Some(Value::String(name))) => expanded(&defs[name], defs),
            _ => fields
                .iter()
                .map(|(key, one)| (key.clone(), expanded(one, defs)))
                .collect(),
        },
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => value.clone(),
    }
}

#[derive(Default)]
struct Parts(Vec<Part>);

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

impl Parts {
    fn put(&mut self, at: &At, what: String, cut: Cut) {
        self.0.push(Part {
            rule: at.rule.clone(),
            what,
            node: at.node.clone(),
            entry: at.entry.clone(),
            cut,
        });
    }

    /// What is at `at` is an entry, and a part.
    fn whole(&mut self, at: &mut At) {
        at.entry.clone_from(&at.path);
        self.put(at, WHOLE.to_owned(), Cut::Key(at.path.clone()));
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
        let mut at = at.clone();
        let name = if at.family == "graph" { "name" } else { "id" };
        if let Some(name) = value[name].as_str() {
            name.clone_into(&mut at.rule);
            self.whole(&mut at);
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
                    // A rule of a node with several names has one name for each: the first will do.
                    let name_of = name.split(" | ").next().unwrap().trim_end_matches('/');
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
                    self.whole(&mut at);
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
        let owed = key == "requires" && one[0].is_string();
        if key == "cargo" {
            at.rule = format!("{}/cargo", at.node);
            at.entry.clone_from(&at.path);
        } else if key == "imports" || owed {
            at.rule = format!("{}/{key}", at.node);
            self.whole(&mut at);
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

/// How many of `all` there are.
fn distinct<T: Ord>(all: impl Iterator<Item = T>) -> usize {
    all.collect::<BTreeSet<_>>().len()
}

/// Every part of the manifest by the name a plant gives it, `<rule>: <key> <text>`: with its node after
/// it where the rule has the same at another, and with which of its entries where the node has it twice.
fn parts_of(manifest: &Value) -> BTreeMap<String, Part> {
    let mut parts = Parts::default();
    parts.walk(manifest, &At::default());
    let parts = parts.0;
    let names: Vec<String> = parts
        .iter()
        .map(|part| {
            let same = || {
                parts
                    .iter()
                    .filter(|one| one.rule == part.rule && one.what == part.what)
            };
            let mut name = format!("{}: {}", part.rule, part.what);
            if distinct(same().map(|one| &one.node)) > 1 {
                name = format!("{name} at {}", part.node);
            }
            if same().filter(|one| one.node == part.node).count() > 1 {
                let mut entries: Vec<_> = parts
                    .iter()
                    .filter(|one| one.rule == part.rule && one.node == part.node)
                    .map(|one| &one.entry)
                    .collect();
                entries.dedup();
                let place = entries.iter().position(|one| **one == part.entry).unwrap();
                name = format!("{name}, entry {}", place + 1);
            }
            name
        })
        .collect();
    let count = names.len();
    let out: BTreeMap<_, _> = names.into_iter().zip(parts).collect();
    assert_eq!(out.len(), count, "two parts have one name");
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

/// Takes out the entries that were set to nothing, and a list that has none left.
fn prune(value: &mut Value) {
    match value {
        Value::Array(all) => {
            all.retain(|one| !one.is_null());
            all.iter_mut().for_each(prune);
        }
        Value::Object(fields) => {
            let emptied = |one: &Value| {
                let all = one.as_array().map_or(&[][..], Vec::as_slice);
                !all.is_empty() && all.iter().all(Value::is_null)
            };
            fields.retain(|_, one| !emptied(one));
            fields.values_mut().for_each(prune);
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn without(manifest: &Value, cuts: &[&Cut]) -> Value {
    let mut out = manifest.clone();
    for cut in cuts {
        match cut {
            Cut::Key(path) => {
                let (key, above) = path.split_last().unwrap();
                match at(&mut out, above) {
                    // The others keep their places until all are cut.
                    Value::Array(all) => all[key.parse::<usize>().unwrap()] = Value::Null,
                    one @ (Value::Object(_)
                    | Value::Null
                    | Value::Bool(_)
                    | Value::Number(_)
                    | Value::String(_)) => {
                        one.as_object_mut().unwrap().remove(key);
                    }
                }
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
    prune(&mut out);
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

/// The rows of `test` for an entry under a manifest, or none where that manifest is refused, or has no
/// rule left by the name that a verdict gives.
pub(crate) fn verdicts(folder: &Path, manifest: &Value, entry: &Value) -> Option<Vec<Value>> {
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
        let known = ["architecture.json", "the policy has no rule named"];
        assert!(known.iter().any(|one| why.contains(one)), "{why}");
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
    parts: &BTreeMap<String, Part>,
    entry: &Value,
    held: &[String],
) -> Vec<String> {
    let cuts: Vec<&Cut> = held.iter().map(|one| &parts[one].cut).collect();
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

fn whole_policy() -> Value {
    let policy = yaml(POLICY);
    expanded(&policy, &policy["defs"])
}

#[test]
fn every_part_of_the_policy_is_held() {
    let policy = whole_policy();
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

    // An entry is held by a part in it that something is refused for.
    let refused: Vec<&Part> = entries
        .iter()
        .flat_map(|entry| {
            let rules = entry["refused"].as_array().cloned().unwrap_or_default();
            let mut held = held_by(entry);
            held.retain(|one| rules.iter().any(|rule| *rule == parts[one].rule));
            held
        })
        .map(|one| &parts[&one])
        .collect();
    let by_a_part = |part: &Part| {
        let inside = |one: &&Part| one.what != WHOLE && one.entry.starts_with(&part.entry);
        part.what == WHOLE && refused.iter().any(inside)
    };
    // What nothing is planted for: either the policy is refused without it, or it is idle.
    let entry = json!({ "name": "none", "plant": [], "allowed": ["domain-no-panics"] });
    let folder = tempfile::tempdir().unwrap();
    let bare: Vec<&str> = parts
        .iter()
        .filter(|(name, part)| !once.contains(name) && !by_a_part(part))
        .filter(|(_, part)| {
            let left = without(&policy, &[&part.cut]);
            verdicts(folder.path(), &left, &entry).is_some()
        })
        .map(|(name, _)| name.as_str())
        .collect();
    let mut known = IDLE.map(|(name, _)| name);
    known.sort_unstable();
    assert_eq!(bare, known);

    // With a wider exception a rule may have nothing left to show that it reports, and the policy is
    // refused, as is a verdict on a rule whose one entry is gone: those go one at a time, so that the
    // others of a plant can go at once.
    let lonely =
        |part: &String| parts[part].what == WHOLE || matches!(parts[part].cut, Cut::Widen(..));
    let idle = over_all(&entries, |folder, entry| {
        let (alone, together): (Vec<_>, Vec<_>) = held_by(entry).into_iter().partition(lonely);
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
    let policy = whole_policy();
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
