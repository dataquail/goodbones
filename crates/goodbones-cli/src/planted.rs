//! The passes `test` makes over planted source: for each entry of `plants`, what `check` finds in
//! its tree with the plant in it, against what it finds without. Nothing is written: the files are
//! held in memory, over the disk. Each pass has packs, a policy and an index of its own, so none
//! reads what another planted, and the passes are shared over threads, since a policy is not.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use goodbones_cargo::{CargoCrate, CargoWorkspaceClient, ask_rules_use_case, cargo_of};
use goodbones_core::infrastructure::{FileSystemEmpty, FileSystemLive, FileSystemPlanted};
use goodbones_core::kernel::ordering::{Collation, compare_utf16};
use goodbones_core::kernel::paths::resolve;
use goodbones_core::modules::expectations::domain::asked::{CoreRules, Touched, is_under};
use goodbones_core::modules::expectations::domain::expectations::Expectations;
use goodbones_core::modules::expectations::domain::judge_plant::{
    Brought, Found, JudgedPlant, judge_rules, unanswered,
};
use goodbones_core::modules::expectations::domain::planting::PlantedFiles;
use goodbones_core::modules::expectations::domain::plants::{Over, PlantedIn};
use goodbones_core::modules::expectations::use_cases::prepare_plants::{
    Nameable, PreparedPlant, prepare_plants_use_case,
};
use goodbones_core::modules::policy::domain::unread::UnreadFolder;
use goodbones_core::modules::policy::load::{LoadedPolicy, Reading};
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::load_policy_file::PolicyFile;
use goodbones_core::ports::FileSystem;
use goodbones_typescript::Planted;

use crate::composition::{HeldManifest, load_held_policy, packs_over, without_campaigns};
use crate::domain::CliFailure;
use crate::evaluation::Tree;
use crate::host::Host;
use crate::infrastructure::WorkspaceLive;
use crate::ports::Workspace;

/// Where a tree of nothing is taken to be. The disk is not read there.
const NOWHERE: &str = "/nothing";

/// A thread's own is 2 MiB, and the parsers recurse as they do on the main one, which has 8.
const STACK: usize = 8 << 20;

/// What every pass is made with.
struct Ground {
    repo_root: String,
    held: HeldManifest,
    locale: Option<String>,
}

impl Ground {
    /// The root an entry's paths are from, absolute.
    fn root_of(&self, over: &Over) -> String {
        match over {
            // Where a link leads, as the working directory of a `check` run there would be.
            Over::Folder(folder) => {
                let real = FileSystemLive::new(&self.repo_root).real_path(folder);
                resolve(&self.repo_root, &real)
            }
            Over::Nothing => NOWHERE.to_owned(),
        }
    }
}

fn disk_of(over: &Over, root: &str) -> Box<dyn FileSystem> {
    match over {
        Over::Folder(_) => Box::new(FileSystemLive::new(root)),
        Over::Nothing => Box::new(FileSystemEmpty),
    }
}

fn core_rules<'p>(policy: &'p LoadedPolicy<'_>) -> CoreRules<'p> {
    CoreRules {
        imports: &policy.import_rules,
        exports: &policy.export_rules,
        members: &policy.member_rules,
        surface: &policy.surface_rules,
        structure: &policy.structure,
        graph: &policy.graph,
    }
}

/// A tree, and what is planted in it.
struct Pass<'p> {
    place: &'p PlantedIn,
    files: &'p PlantedFiles,
    /// The files whose limits are wanted.
    watched: BTreeSet<&'p str>,
    /// The walk of the tree without the plant, when it was made before.
    walked: Option<&'p [String]>,
}

struct Passed {
    found: Found,
    /// The files on the disk that `check` walks.
    walked: Vec<String>,
    /// The rules with a say in what was planted.
    asked: BTreeSet<String>,
    unwalked: Vec<String>,
    /// The planted files under a rule that no pack reads, which `check` fails on.
    unread: Vec<UnreadFolder>,
}

/// What of the tree the core's rules are asked about for a plant, and all of it for none.
fn touched_by(
    policy: &LoadedPolicy<'_>,
    files: &PlantedFiles,
    walked: &[String],
    before: &[String],
) -> Touched {
    let walked = policy.evaluated(walked);
    let written: Vec<String> = if files.is_empty() {
        walked.clone()
    } else {
        let is_planted = |one: &&String| files.get(*one).is_some_and(Option::is_some);
        walked.iter().filter(is_planted).cloned().collect()
    };
    let is_removed = |one: &&String| files.get(*one).is_some_and(Option::is_none);
    Touched {
        read: written
            .iter()
            .filter(|one| matches!(policy.reading_of(one), Reading::By(_)))
            .cloned()
            .collect(),
        written,
        removed: before.iter().filter(is_removed).cloned().collect(),
        walked,
    }
}

impl Pass<'_> {
    fn run(&self, ground: &Ground) -> Result<Passed, String> {
        let over = &self.place.over;
        let root = ground.root_of(over);
        let disk = disk_of(over, &root);
        let file_system = FileSystemPlanted::new(&root, disk.as_ref(), self.files);
        let alone = matches!(over, Over::Nothing);
        let packs = packs_over(&file_system, Planted::new(&root, self.files, alone));
        let languages = packs.languages();
        let cargo = packs.cargo_workspace();
        let collation = Collation::for_locale(ground.locale.as_deref());
        let workspace = WorkspaceLive::new(root.as_str(), &collation);
        let policy = load_held_policy(&ground.held, &root, &file_system, &languages)
            .map_err(|error| CliFailure::of_load(&error).message)?;

        let roots = &self.place.roots;
        let before = match (self.walked, over) {
            (Some(walked), _) => walked.to_vec(),
            (None, Over::Nothing) => Vec::new(),
            (None, Over::Folder(_)) => workspace
                .source_files(&policy.languages, roots)
                .map_err(|error| error.to_string())?,
        };
        let is_walked =
            |file: &str| is_under(roots, file) && workspace.walks(&policy.languages, file);
        let mut walked: BTreeSet<String> = before.iter().cloned().collect();
        let mut unwalked = Vec::new();
        for (file, text) in self.files {
            if text.is_none() {
                walked.remove(file);
            } else if is_walked(file) {
                walked.insert(file.clone());
            } else if !walked.contains(file)
                && !policy.evaluated(std::slice::from_ref(file)).is_empty()
            {
                unwalked.push(file.clone());
            }
        }
        let mut walked: Vec<String> = walked.into_iter().collect();
        walked.sort_by(|left, right| compare_utf16(left, right));

        let tree = Tree {
            policy: &policy,
            file_system: &file_system,
            workspace: &workspace,
            cargo: &cargo,
            collation: &collation,
            roots,
        };
        let cache = tree.facts();
        let options = CollectOptions::default();
        let found = tree
            .findings_over(walked.clone(), &ground.held.config_path, &cache, options)
            .map_err(|failure| failure.message)?
            .tree
            .findings;
        let read = walked
            .iter()
            .filter(|one| self.watched.contains(one.as_str()) && policy.reads(one));
        let limits: BTreeMap<_, _> = read
            .map(|file| (file.clone(), cache.facts_of(file).limits.clone()))
            .collect();

        let planted = self.files.iter().filter(|(file, text)| {
            text.is_some() && is_under(roots, file) && !unwalked.contains(file)
        });
        let unread = policy.unread_among(planted.map(|(file, _)| file), &found.unparsed);
        let touched = touched_by(&policy, self.files, &walked, &before);
        let core = core_rules(&policy);
        let mut asked: BTreeSet<String> = core
            .asked(&touched)
            .into_iter()
            .map(ToOwned::to_owned)
            .collect();
        if let Some(family) = cargo_of(&policy).filter(|one| !one.is_empty()) {
            let workspace = cargo
                .workspace(&family.manifest)
                .map_err(|error| error.to_string())?;
            let written: Vec<String> = if self.files.is_empty() {
                workspace.crates.iter().map(CargoCrate::manifest).collect()
            } else {
                let there = self.files.iter().filter(|(_, text)| text.is_some());
                there.map(|(file, _)| file.clone()).collect()
            };
            let gone = self.files.iter().filter(|(_, text)| text.is_none());
            let removed: Vec<String> = gone.map(|(file, _)| file.clone()).collect();
            asked.extend(ask_rules_use_case(family, &workspace, &written, &removed));
        }
        Ok(Passed {
            found: Found {
                violations: found.violations,
                unresolved: found.unresolved,
                unparsed: found.unparsed,
                limits,
            },
            walked: before,
            asked,
            unwalked,
            unread,
        })
    }
}

/// `run` over each of `items`, on as many threads as the machine has cores, in their order.
fn shared<T: Sync, R: Send>(
    items: &[T],
    run: impl Fn(&T) -> R + Sync,
) -> Result<Vec<R>, CliFailure> {
    let failed = |why: String| CliFailure::new(format!("the expectations cannot be judged: {why}"));
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            match items.get(at) {
                Some(item) => done.push((at, run(item))),
                None => return done,
            }
        }
    };
    let mut done = thread::scope(|scope| {
        let workers = (0..cores.min(items.len()))
            .map(|_| {
                thread::Builder::new()
                    .stack_size(STACK)
                    .spawn_scoped(scope, work)
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| failed(error.to_string()))?;
        let mut done = Vec::new();
        for worker in workers {
            done.extend(
                worker
                    .join()
                    .map_err(|_| failed("a thread of it died".to_owned()))?,
            );
        }
        Ok::<_, CliFailure>(done)
    })?;
    done.sort_by_key(|(at, _)| *at);
    Ok(done.into_iter().map(|(_, one)| one).collect())
}

/// Each tree without its plants, judged once however many entries are over it.
fn unplanted<'p>(
    ground: &Ground,
    plants: &'p [PreparedPlant],
) -> Result<BTreeMap<&'p PlantedIn, Passed>, CliFailure> {
    let none = PlantedFiles::new();
    let mut places: BTreeMap<&PlantedIn, BTreeSet<&str>> = BTreeMap::new();
    for one in plants.iter().filter(|one| !one.files.is_empty()) {
        // An empty tree has nothing to find, and a manifest it lacks is no fault of it.
        if matches!(one.place.over, Over::Folder(_)) {
            let watched = places.entry(&one.place).or_default();
            watched.extend(one.files.keys().map(String::as_str));
        }
    }
    let passes: Vec<Pass<'_>> = places
        .iter()
        .map(|(place, watched)| Pass {
            place,
            files: &none,
            watched: watched.clone(),
            walked: None,
        })
        .collect();
    let passed = shared(&passes, |one| one.run(ground))?;
    places
        .into_keys()
        .zip(passed)
        .map(|(place, passed)| {
            let passed = passed.map_err(|why| {
                let folder = match &place.over {
                    Over::Folder(folder) => folder.as_str(),
                    Over::Nothing => NOWHERE,
                };
                CliFailure::new(format!(
                    "the tree at {folder}, which expectations are planted over, cannot be judged as it is: {why}"
                ))
            })?;
            Ok((place, passed))
        })
        .collect()
}

fn judged(ground: &Ground, one: &PreparedPlant, before: Option<&Passed>) -> JudgedPlant {
    let nothing = Found::default();
    let planted: Vec<String> = one.files.keys().cloned().collect();
    let pass = Pass {
        place: &one.place,
        files: &one.files,
        watched: planted.iter().map(String::as_str).collect(),
        walked: before.map(|passed| passed.walked.as_slice()),
    };
    let (rules, brought, unwalked, unread, failure) = match pass.run(ground) {
        Ok(passed) => {
            let before = before.map_or(&nothing, |one| &one.found);
            let mut brought = Brought::of(before, passed.found, &planted);
            if one.files.is_empty() {
                // What else is amiss in the tree is `check`'s to say.
                let expectation = &one.expectation;
                let is_asked = |rule: &String| {
                    expectation.refused.contains(rule) || expectation.allowed.contains(rule)
                };
                brought
                    .violations
                    .retain(|found| is_asked(&found.rule_name));
                brought.unresolved.clear();
            }
            let rules = judge_rules(&one.expectation, &brought, &passed.asked);
            (rules, brought, passed.unwalked, passed.unread, None)
        }
        Err(why) => (
            unanswered(&one.expectation),
            Brought::default(),
            Vec::new(),
            Vec::new(),
            Some(why),
        ),
    };
    JudgedPlant {
        file: one.file.clone(),
        line: one.line,
        name: one.expectation.name.clone(),
        is_planted: !one.files.is_empty(),
        rules,
        brought,
        unwalked,
        unread,
        failure,
    }
}

/// Every entry of `plants`, in the order written, by the manifest `read` is of.
pub(crate) fn judge_plants(
    host: &Host<'_>,
    read: &PolicyFile<'_>,
    stated: &[Expectations],
) -> Result<Vec<JudgedPlant>, CliFailure> {
    if stated.iter().all(|one| one.plants.is_empty()) {
        return Ok(Vec::new());
    }
    let (manifest, campaigns) = without_campaigns(&read.read.manifest);
    let ground = Ground {
        repo_root: host.repo_root.clone(),
        held: HeldManifest {
            manifest,
            config_path: read.config_path.clone(),
            now: host.now.clone(),
            clock: host.clock,
        },
        locale: host.collation.locale().map(ToOwned::to_owned),
    };
    let policy = &read.policy;
    let core = core_rules(policy);
    let mut rules: BTreeSet<String> = core.names().into_iter().map(ToOwned::to_owned).collect();
    let cargo = cargo_of(policy)
        .into_iter()
        .flat_map(|one| one.rule_names());
    rules.extend(cargo.map(ToOwned::to_owned));
    let nameable = Nameable {
        rules: &rules,
        campaigns: &campaigns,
        aliases: policy.config.aliases.as_ref(),
    };
    let tree_of = |over: &Over| {
        if let Over::Folder(folder) = over
            && !host.workspace.is_directory(folder)
        {
            return Err(format!("there is no folder {folder} to plant over"));
        }
        Ok(disk_of(over, &ground.root_of(over)))
    };
    let plants = prepare_plants_use_case(stated, &nameable, &tree_of)
        .map_err(|error| CliFailure::of_load(&error))?;
    let before = unplanted(&ground, &plants)?;
    shared(&plants, |one| {
        // With nothing planted, what is asked is what the tree itself says.
        let before = before.get(&one.place).filter(|_| !one.files.is_empty());
        judged(&ground, one, before)
    })
}
