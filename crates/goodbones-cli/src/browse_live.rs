//! The repository as `browse` serves it: collected again from the disk each time, with what the
//! collection read, for the watcher.

use std::cell::RefCell;

use goodbones_browse::modules::live::domain::ports::clients::{Collection, RepositoryClient};
use goodbones_browse::modules::live::domain::watched::{Named, Watched};
use goodbones_browse::modules::site::use_cases::render_documents::{
    Documents, render_documents_use_case,
};
use goodbones_campaigns::modules::manifest::domain::rules::PerimeterRule;
use goodbones_campaigns::modules::manifest::domain::spec::DEFAULT_LEDGER_DIR;
use goodbones_core::kernel::paths::{basename, resolve};
use goodbones_core::kernel::value::Value;
use goodbones_core::modules::baseline::infrastructure::baseline_repository_live::BaselineRepositoryLive;
use goodbones_core::modules::manifest::domain::expand::expand_manifest;
use goodbones_core::modules::manifest::domain::file_names::MANIFEST_FILENAMES;
use goodbones_js::Quarantine;

use crate::browse::collect;
use crate::composition::{Loaded, load_policy_to_watch, with_host_now};
use crate::domain::CliFailure;
use crate::evaluation::family_of;
use crate::host::Host;
use crate::use_cases::baseline_unread_use_case;

pub(crate) struct RepositoryLive<'r, 'h> {
    host: &'r Host<'h>,
    roots: &'r [String],
    with_nudge: bool,
    /// A module of the policy's that is stuck costs a thread once, not at each load.
    quarantine: Quarantine,
    /// The policy is loaded at every change, so what it says is said again only when it differs.
    said: RefCell<Vec<String>>,
}

/// What decides what a walked file is, or where its imports lead, and is no source file.
fn named() -> Vec<Named> {
    let mut named: Vec<Named> = ["package.json", "project.json", "Cargo.toml"]
        .map(|one| Named::Is(one.to_owned()))
        .into();
    named.push(Named::Between {
        starts: "tsconfig".to_owned(),
        ends: ".json".to_owned(),
    });
    named
}

/// The same, at the top of the repository, which is above the roots.
const AT_THE_TOP: [&str; 5] = [
    "package.json",
    "tsconfig.json",
    "tsconfig.base.json",
    "Cargo.toml",
    "Cargo.lock",
];

/// Every `tsconfig` the manifest's `resolve` names.
fn tsconfigs_in(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Array(items) => items.iter().for_each(|one| tsconfigs_in(one, out)),
        Value::Object(object) => {
            for (key, one) in object.iter() {
                if key == "tsconfig" {
                    out.extend(one.as_str().map(ToOwned::to_owned));
                }
                tsconfigs_in(one, out);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// What the collection read, as far as it got. The ledgers and the baseline are taken off the
/// manifest as it is written, not off the policy: a ledger that does not parse is what keeps the
/// policy from loading, and its repair is the change to hear of.
pub(crate) fn watched_by(
    host: &Host<'_>,
    roots: &[String],
    with_nudge: bool,
    loaded: &Loaded<'_>,
) -> Watched {
    let at = |path: &str| resolve(&host.repo_root, path);
    let read = loaded.policy.as_ref().ok();
    let mut watched = Watched {
        roots: roots.iter().map(|one| at(one)).collect(),
        extensions: host
            .languages
            .iter()
            .flat_map(|one| one.extensions().iter().cloned())
            .collect(),
        named: named(),
        folders: Vec::new(),
        files: AT_THE_TOP.iter().map(|one| at(one)).collect(),
    };
    // Each name a manifest goes by, for a second one is refused and the first may be to come.
    match host.config.as_deref() {
        Some(config) => watched.files.push(at(config)),
        None => watched
            .files
            .extend(MANIFEST_FILENAMES.iter().map(|one| at(one))),
    }
    let files = read.map_or(&loaded.refused_at, |read| &read.read.files);
    watched.files.extend(files.iter().map(|one| at(one)));
    watched.files.extend(loaded.module_files());

    let written = read
        .map(|one| &one.read.manifest)
        .or(loaded.refused.as_ref());
    if let Some(manifest) = written.and_then(|one| expand_manifest(one).ok()) {
        let stated = |key: &str| {
            let value = manifest.value.as_object()?.get(key)?;
            value.as_str().map(ToOwned::to_owned)
        };
        watched.files.extend(stated("baseline").map(|one| at(&one)));
        let ledgers = stated("ledger").unwrap_or_else(|| DEFAULT_LEDGER_DIR.to_owned());
        watched.folders.push(at(&ledgers));
        if let Some(resolved) = manifest
            .value
            .as_object()
            .and_then(|one| one.get("resolve"))
        {
            let mut named = Vec::new();
            tsconfigs_in(resolved, &mut named);
            watched.files.extend(named.iter().map(|one| at(one)));
        }
    }

    if let Some(family) = read.and_then(|one| family_of(&one.policy)) {
        watched.extensions.extend(family.widened_extensions());
        // The policy has the last word on where its ledgers are.
        watched.folders.push(at(&family.ledger_dir));
        let markers = family
            .lowered
            .iter()
            .filter_map(|one| match &one.perimeter {
                Some(PerimeterRule::Marker { marker, .. }) => Some(marker),
                _ => None,
            });
        watched
            .named
            .extend(markers.flatten().map(|one| Named::Is(basename(one))));
        if with_nudge && !family.campaign_rules.is_empty() {
            watched.files.extend(host.git.state_files());
        }
    }
    watched
}

impl<'r, 'h> RepositoryLive<'r, 'h> {
    pub(crate) fn new(host: &'r Host<'h>, roots: &'r [String], with_nudge: bool) -> Self {
        Self {
            host,
            roots,
            with_nudge,
            quarantine: Quarantine::new(),
            said: RefCell::default(),
        }
    }

    fn say(&self, lines: Vec<String>) {
        if *self.said.borrow() != lines {
            for line in &lines {
                self.host.terminal.err(line);
            }
            *self.said.borrow_mut() = lines;
        }
    }

    fn documents(
        &self,
        host: &Host<'_>,
        loaded: &Loaded<'_>,
        live: bool,
    ) -> Result<Documents, CliFailure> {
        let read = loaded.policy.as_ref().map_err(Clone::clone)?;
        let baselines = BaselineRepositoryLive::new(host.file_system, &host.repo_root);
        let unread = baseline_unread_use_case(&read.policy, &baselines, "browse");
        self.say(unread.iter().map(|one| format!("warning: {one}")).collect());
        let collected = collect(host, read, &baselines, self.roots, self.with_nudge)?;
        render_documents_use_case(&collected, live)
            .map_err(|error| CliFailure::new(error.to_string()))
    }
}

impl RepositoryClient<Documents> for RepositoryLive<'_, '_> {
    fn collect(&self, live: bool) -> Collection<Documents> {
        with_host_now(self.host, |host| {
            let loaded = load_policy_to_watch(host, &self.quarantine);
            let documents = self.documents(host, &loaded, live);
            Collection {
                documents: documents.map_err(|failure| failure.message),
                watched: watched_by(host, self.roots, self.with_nudge, &loaded),
            }
        })
    }
}
