//! The passes `test` makes over planted source: for each entry of `plants`, what `check` finds in
//! its tree with the plant in it, against what it finds without. Nothing is written: the files are
//! held in memory, over the disk. Each pass has packs, a policy and an index of its own, so none
//! reads what another planted, and the passes are shared over threads, since a policy is not.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use goodbones_cargo::{
    CargoCrate, CargoWorkspace, CargoWorkspaceClient, ask_rules_use_case, cargo_of,
};
use goodbones_core::infrastructure::{FileSystemEmpty, FileSystemLive, FileSystemPlanted};
use goodbones_core::kernel::ordering::{Collation, compare_utf16};
use goodbones_core::kernel::paths::{normalize, resolve};
use goodbones_core::kernel::walked::{Entry, Link, Standing};
use goodbones_core::modules::expectations::domain::asked::{CoreRules, Touched, is_under};
use goodbones_core::modules::expectations::domain::expectations::Expectations;
use goodbones_core::modules::expectations::domain::judge_plant::{
    Brought, Found, JudgedPlant, judge_rules, unanswered,
};
use goodbones_core::modules::expectations::domain::planting::PlantedFiles;
use goodbones_core::modules::expectations::domain::plants::PlantExpectation;
use goodbones_core::modules::expectations::domain::plants::{Over, PlantedIn};
use goodbones_core::modules::expectations::use_cases::prepare_plants::{
    Nameable, PreparedPlant, prepare_plants_use_case,
};
use goodbones_core::modules::policy::domain::edges::UnresolvedEdge;
use goodbones_core::modules::policy::domain::unread::UnreadFolder;
use goodbones_core::modules::policy::load::{LoadedPolicy, Reading};
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_tree::FactsCache;
use goodbones_core::modules::policy::use_cases::load_policy_file::PolicyFile;
use goodbones_core::ports::{FileSystem, ModuleResolver};
use goodbones_typescript::Planted;

use crate::composition::{HeldManifest, load_held_policy, packs_over, without_campaigns};
use crate::domain::CliFailure;
use crate::evaluation::{Tree, WalkedFiles};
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
    /// The files whose imports and limits are wanted.
    watched: BTreeSet<&'p str>,
    /// The tree without the plant, when there is one that was judged before.
    before: Option<&'p Passed>,
}

struct Passed {
    found: Found,
    /// The files on the disk that `check` walks.
    walked: Vec<String>,
    /// What of it the strict folders judge.
    entries: Vec<Entry>,
    /// The links it goes through to them.
    links: Vec<Link>,
    /// The crates, where the policy has a rule about them.
    crates: CargoWorkspace,
    /// The rules with a say in what was planted.
    asked: BTreeSet<String>,
    unwalked: Vec<String>,
    /// The planted files that a `.gitignore` names, each with the strict rule that never judges it.
    ignored: Vec<(String, String)>,
    /// The planted files under a rule that no pack reads, which `check` fails on.
    unread: Vec<UnreadFolder>,
}

/// Every path that leads to a file: its own, and one for each link to it or to a folder it is in.
fn paths_to<'l>(links: &'l [Link], file: &'l str) -> impl Iterator<Item = String> + 'l {
    let through = links.iter().filter_map(move |(link, to)| {
        let rest = file.strip_prefix(to.as_str())?;
        (rest.is_empty() || rest.starts_with('/')).then(|| format!("{link}{rest}"))
    });
    std::iter::once(file.to_owned()).chain(through)
}

/// What `check` walks once the files are planted.
struct Walked {
    files: Vec<String>,
    /// Every path of the walk that leads to a planted file.
    written: BTreeSet<String>,
    /// Those that led to one that is taken away.
    removed: Vec<String>,
    unwalked: Vec<String>,
    entries: BTreeSet<Entry>,
    /// Those of them that are planted.
    held: Vec<Entry>,
    ignored: Vec<(String, String)>,
}

fn absent(root: &str, path: &str) -> String {
    format!(
        "ENOENT: no such file or directory, stat '{}'",
        resolve(root, path)
    )
}

impl Pass<'_> {
    /// The walk of the tree without the plant, and the links in it.
    fn walked_before(
        &self,
        policy: &LoadedPolicy<'_>,
        workspace: &dyn Workspace,
    ) -> Result<(Vec<String>, Vec<Link>), String> {
        match (self.before, &self.place.over) {
            (Some(before), _) => Ok((before.walked.clone(), before.links.clone())),
            (None, Over::Nothing) => Ok((Vec::new(), Vec::new())),
            (None, Over::Folder(_)) => {
                let roots = &self.place.roots;
                let files = workspace.source_files(&policy.languages, roots);
                let files = files.map_err(|error| error.to_string())?;
                let links = workspace.links(roots).map_err(|error| error.to_string())?;
                Ok((files, links))
            }
        }
    }

    /// The walk of the planted tree, from the one before it: a file that is planted is walked, as on
    /// the disk, by each path that leads to it.
    fn walked_after(
        &self,
        policy: &LoadedPolicy<'_>,
        workspace: &dyn Workspace,
        before: &[String],
        links: &[Link],
    ) -> Walked {
        let roots = &self.place.roots;
        let mut files: BTreeSet<String> = before.iter().cloned().collect();
        let mut written = BTreeSet::new();
        let mut removed = Vec::new();
        let mut unwalked = Vec::new();
        for (file, text) in self.files {
            let mut is_walked = false;
            for path in paths_to(links, file) {
                if text.is_none() {
                    if files.remove(&path) {
                        removed.push(path);
                    }
                } else if files.contains(&path) || workspace.walks(&policy.languages, roots, &path)
                {
                    is_walked = true;
                    files.insert(path.clone());
                    written.insert(path);
                }
            }
            let is_source = || !policy.evaluated(std::slice::from_ref(file)).is_empty();
            if text.is_some() && !is_walked && is_source() {
                unwalked.push(file.clone());
            }
        }
        let mut files: Vec<String> = files.into_iter().collect();
        files.sort_by(|left, right| compare_utf16(left, right));
        Walked {
            files,
            written,
            removed,
            unwalked,
            entries: BTreeSet::new(),
            held: Vec::new(),
            ignored: Vec::new(),
        }
    }

    /// What the strict folders judge of the tree without the plant.
    fn entries_before(
        &self,
        policy: &LoadedPolicy<'_>,
        workspace: &dyn Workspace,
    ) -> Result<Vec<Entry>, String> {
        match (self.before, &self.place.over) {
            (Some(before), _) => Ok(before.entries.clone()),
            (None, Over::Nothing) => Ok(Vec::new()),
            (None, Over::Folder(_)) => {
                let strict = policy.structure.strict_folders();
                let is_refused = |folder: &str| policy.structure.refuses_unentered(folder);
                let found = workspace.entries(&self.place.roots, &strict, &is_refused);
                Ok(found.map_err(|error| error.to_string())?.found)
            }
        }
    }

    /// The same once the files are planted. A link is an entry of its own, so a planted file is one
    /// by its own path alone. One that git leaves out is never judged on the disk, and is kept apart
    /// with the rule that would have had the say.
    fn hold(
        &self,
        policy: &LoadedPolicy<'_>,
        workspace: &dyn Workspace,
        before: &[Entry],
        walked: &mut Walked,
    ) {
        let strict = policy.structure.strict_folders();
        walked.entries = before.iter().cloned().collect();
        if self.files.is_empty() {
            walked.held = before.to_vec();
        }
        for (file, text) in self.files {
            let standing = workspace.standing(&self.place.roots, &strict, file);
            match (standing, text) {
                (Standing::Entry(entry), Some(_)) => {
                    walked.held.push(entry.clone());
                    walked.entries.insert(entry);
                }
                // Whatever else is in a folder that no walk enters is not known here.
                (Standing::Entry(entry), None) if !entry.unentered => {
                    walked.entries.remove(&entry);
                }
                (Standing::Ignored, Some(_)) if !walked.written.contains(file) => {
                    if let Some(rule) = policy.structure.strict_over(file) {
                        walked.ignored.push((file.clone(), rule.to_owned()));
                    }
                }
                (Standing::Entry(_) | Standing::Ignored | Standing::Outside, _) => {}
            }
        }
    }

    /// What a walk of the planted tree would end at: a root that is not there, or a link to a file
    /// that is taken away.
    fn unwalkable(
        &self,
        root: &str,
        file_system: &dyn FileSystem,
        links: &[Link],
    ) -> Option<String> {
        let mut roots = self.place.roots.iter();
        let gone = roots.find(|one| normalize(one) != "." && !file_system.exists(one));
        let is_removed = |file: &str| self.files.get(file).is_some_and(Option::is_none);
        let dangling = || links.iter().find(|(_, to)| is_removed(to));
        gone.or_else(|| dangling().map(|(link, _)| link))
            .map(|path| absent(root, path))
    }

    /// What of the tree the core's rules are asked about: all of it when nothing is planted.
    fn touched(&self, policy: &LoadedPolicy<'_>, walked: &Walked, links: &[Link]) -> Touched {
        let files = policy.evaluated(&walked.files);
        let is_written = |one: &&String| self.files.is_empty() || walked.written.contains(*one);
        let written: Vec<String> = files.iter().filter(is_written).cloned().collect();
        let is_read = |one: &&String| matches!(policy.reading_of(one), Reading::By(_));
        let there = self.files.iter().filter(|(_, text)| text.is_some());
        Touched {
            read: written.iter().filter(is_read).cloned().collect(),
            written,
            planted: there.flat_map(|(file, _)| paths_to(links, file)).collect(),
            removed: walked.removed.clone(),
            held: walked.held.clone(),
            walked: files,
        }
    }

    /// The imports of a watched file that resolve to nothing, each time one is written, whatever
    /// `check` says of them: no rule was asked about one. Those that `ignoreUnresolved` names are
    /// apart, since one may be a module that no file can be planted for.
    fn lost_imports(
        policy: &LoadedPolicy<'_>,
        cache: &FactsCache<'_, '_>,
        file: &str,
    ) -> (Vec<UnresolvedEdge>, Vec<UnresolvedEdge>) {
        let facts = cache.facts_of(file);
        let (mut lost, mut ignored) = (Vec::new(), Vec::new());
        for specifier in &facts.specifiers {
            if let Err(failure) = policy.resolver.resolve(file, specifier) {
                let edge = UnresolvedEdge {
                    file: file.to_owned(),
                    specifier: specifier.clone(),
                    detail: failure.detail,
                };
                let mut patterns = policy.ignore_unresolved.iter();
                let is_ignored = patterns.any(|pattern| pattern.test(specifier));
                let out = if is_ignored { &mut ignored } else { &mut lost };
                out.extend(std::iter::repeat_n(edge, facts.times(specifier)));
            }
        }
        (lost, ignored)
    }

    /// `linked` are the links outside of the walk that lead to a planted file.
    fn asked(
        &self,
        policy: &LoadedPolicy<'_>,
        walked: &Walked,
        now: &Passed,
        linked: Vec<String>,
    ) -> BTreeSet<String> {
        let mut touched = self.touched(policy, walked, &now.links);
        touched.planted.extend(linked);
        let core = core_rules(policy);
        let core = core.asked(&touched);
        let mut asked: BTreeSet<String> = core.into_iter().map(ToOwned::to_owned).collect();
        if let Some(family) = cargo_of(policy).filter(|one| !one.is_empty()) {
            // With nothing planted, each crate is one that was not there before.
            let nothing = CargoWorkspace::default();
            let before = self.before.map_or(&nothing, |one| &one.crates);
            let there = self.files.iter().filter(|(_, text)| text.is_some());
            let mut planted: BTreeSet<String> = there
                .flat_map(|(file, _)| paths_to(&now.links, file))
                .collect();
            if self.files.is_empty() {
                planted.extend(now.crates.crates.iter().map(CargoCrate::manifest));
                planted.insert(family.manifest.clone());
            }
            asked.extend(ask_rules_use_case(family, before, &now.crates, &planted));
        }
        asked
    }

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

        let (before, links) = self.walked_before(&policy, &workspace)?;
        if let Some(why) = self.unwalkable(&root, &file_system, &links) {
            return Err(why);
        }
        let mut walked = self.walked_after(&policy, &workspace, &before, &links);
        let entries = self.entries_before(&policy, &workspace)?;
        self.hold(&policy, &workspace, &entries, &mut walked);
        let tree = Tree {
            policy: &policy,
            file_system: &file_system,
            workspace: &workspace,
            cargo: &cargo,
            collation: &collation,
            roots: &self.place.roots,
        };
        let cache = tree.facts();
        let options = CollectOptions::default();
        let config_path = &ground.held.config_path;
        let whole = WalkedFiles {
            source: walked.files.clone(),
            entries: walked.entries.iter().cloned().collect(),
        };
        let found = tree
            .findings_over(whole, config_path, &cache, options)
            .map_err(|failure| failure.message)?
            .tree
            .findings;

        let watched: BTreeSet<String> = self
            .watched
            .iter()
            .flat_map(|file| paths_to(&links, file))
            .collect();
        let mut unresolved = found.unresolved;
        unresolved.retain(|one| !watched.contains(&one.file));
        let (mut ignored, mut limits) = (Vec::new(), Vec::new());
        let read = walked.files.iter();
        for file in read.filter(|one| watched.contains(*one) && policy.reads(one)) {
            let (lost, left) = Self::lost_imports(&policy, &cache, file);
            unresolved.extend(lost);
            ignored.extend(left);
            let all = cache.facts_of(file);
            limits.extend(all.limits.iter().map(|one| (file.clone(), one.clone())));
        }

        let there = self.files.iter().filter(|(_, text)| text.is_some());
        let planted: BTreeSet<String> = there
            .filter(|(file, _)| !walked.unwalked.contains(file))
            .flat_map(|(file, _)| paths_to(&links, file))
            .filter(|path| is_under(&self.place.roots, path))
            .collect();
        let unread = policy.unread_among(planted.iter(), &found.unparsed);
        let crates = match cargo_of(&policy).filter(|one| !one.is_empty()) {
            Some(family) => cargo
                .workspace(&family.manifest)
                .map_err(|error| error.to_string())?,
            None => CargoWorkspace::default(),
        };
        let mut unwalked = walked.unwalked.clone();
        let mut linked = Vec::new();
        if !unwalked.is_empty() {
            let read = core_rules(&policy).read_for(&policy.evaluated(&walked.files));
            // A link outside of the roots is none of the walk's.
            let led = read.iter().map(|one| (one, file_system.real_path(one)));
            let led: Vec<_> = led.filter(|(one, to)| *one != to).collect();
            unwalked.retain(|one| {
                let mut through = led.iter().filter(|(_, to)| to == one).peekable();
                let is_led_to = through.peek().is_some();
                linked.extend(through.map(|(link, _)| (*link).clone()));
                !is_led_to && !paths_to(&links, one).any(|path| read.contains(&path))
            });
        }
        let mut passed = Passed {
            found: Found {
                violations: found.violations,
                repeated: found.repeated,
                unresolved,
                ignored,
                unparsed: found.unparsed,
                limits,
            },
            walked: before,
            entries,
            links,
            crates,
            asked: BTreeSet::new(),
            unwalked,
            ignored: std::mem::take(&mut walked.ignored),
            unread,
        };
        passed.asked = self.asked(&policy, &walked, &passed, linked);
        Ok(passed)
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

/// The tree of each place without what is planted there, or why it cannot be judged.
type Unplanted<'p> = BTreeMap<&'p PlantedIn, Result<Passed, String>>;

/// Each tree without its plants, judged once however many entries are over it. A root that is not
/// there is left out: a plant may be what makes it, and one that does not fails for the lack of it.
fn unplanted<'p>(
    ground: &Ground,
    plants: &'p [PreparedPlant],
) -> Result<Unplanted<'p>, CliFailure> {
    let none = PlantedFiles::new();
    let mut watched: BTreeMap<&PlantedIn, BTreeSet<&str>> = BTreeMap::new();
    for one in plants.iter().filter(|one| !one.files.is_empty()) {
        // An empty tree has nothing to find, and a manifest it lacks is no fault of it.
        if matches!(one.place.over, Over::Folder(_)) {
            let files = watched.entry(&one.place).or_default();
            files.extend(one.files.keys().map(String::as_str));
        }
    }
    let places: Vec<PlantedIn> = watched
        .keys()
        .map(|place| {
            let disk = FileSystemLive::new(ground.root_of(&place.over));
            let mut there = (*place).clone();
            there.roots.retain(|root| disk.exists(root));
            there
        })
        .collect();
    let passes: Vec<Pass<'_>> = places
        .iter()
        .zip(watched.values())
        .map(|(place, watched)| Pass {
            place,
            files: &none,
            watched: watched.clone(),
            before: None,
        })
        .collect();
    let passed = shared(&passes, |one| one.run(ground))?;
    Ok(watched.into_keys().zip(passed).collect())
}

/// What a pass over the planted tree brought, and the rules that had a say in it.
fn brought_by(
    ground: &Ground,
    one: &PreparedPlant,
    before: Option<&Result<Passed, String>>,
) -> Result<(Brought, Passed), String> {
    let before = match before {
        Some(Err(why)) => {
            return Err(format!(
                "without the plant, it could not be judged either: {why}"
            ));
        }
        Some(Ok(passed)) => Some(passed),
        None => None,
    };
    let pass = Pass {
        place: &one.place,
        files: &one.files,
        watched: one.files.keys().map(String::as_str).collect(),
        before,
    };
    let mut passed = pass.run(ground)?;
    let planted: Vec<String> = one
        .files
        .keys()
        .flat_map(|file| paths_to(&passed.links, file))
        .collect();
    let nothing = Found::default();
    let found = std::mem::take(&mut passed.found);
    let mut brought = Brought::of(before.map_or(&nothing, |one| &one.found), found, &planted);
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
        brought.ignored.clear();
    }
    Ok((brought, passed))
}

/// Why an entry proves nothing, where it names the strict rule of a file that git leaves out.
fn unprovable(one: &PlantExpectation, passed: &Passed) -> Option<String> {
    let is_named = |rule: &String| one.refused.contains(rule) || one.allowed.contains(rule);
    let (file, rule) = passed.ignored.iter().find(|(_, rule)| is_named(rule))?;
    Some(format!(
        "a .gitignore names {file}, so {rule} never judges it, and a verdict on it here would prove nothing. Plant a file that git keeps"
    ))
}

fn judged(
    ground: &Ground,
    one: &PreparedPlant,
    before: Option<&Result<Passed, String>>,
) -> JudgedPlant {
    let judged = JudgedPlant {
        file: one.file.clone(),
        line: one.line,
        name: one.expectation.name.clone(),
        is_planted: !one.files.is_empty(),
        rules: unanswered(&one.expectation),
        brought: Brought::default(),
        unwalked: Vec::new(),
        unread: Vec::new(),
        failure: None,
    };
    match brought_by(ground, one, before) {
        Ok((_, passed)) if unprovable(&one.expectation, &passed).is_some() => JudgedPlant {
            failure: unprovable(&one.expectation, &passed),
            ..judged
        },
        Ok((brought, passed)) => JudgedPlant {
            rules: judge_rules(&one.expectation, &brought, &passed.asked),
            brought,
            unwalked: passed.unwalked,
            unread: passed.unread,
            ..judged
        },
        Err(why) => JudgedPlant {
            failure: Some(why),
            ..judged
        },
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
