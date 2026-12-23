//! What the composition root hands every command: the repository, the packs, the ports, and
//! what the environment pins.

use goodbones_campaigns::modules::ledgers::domain::ports::clients::{AuthorClient, GitClient};
use goodbones_cargo::CargoWorkspaceClient;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::ports::{FileSystem, Language};

use goodbones_browse::modules::site::domain::ports::Page;

use crate::ports::{FileWriter, Opener, Terminal, Workspace};

pub(crate) struct Host<'h> {
    /// The working directory, absolute: the repository.
    pub repo_root: String,
    /// The language packs this bin is composed with. A policy walks only those its manifest
    /// reaches (`LoadedPolicy::languages`).
    pub languages: &'h [&'h dyn Language],
    pub file_system: &'h dyn FileSystem,
    pub workspace: &'h dyn Workspace,
    /// What the cargo family reads the `Cargo.toml` files through.
    pub cargo: &'h dyn CargoWorkspaceClient,
    pub writer: &'h dyn FileWriter,
    pub terminal: &'h dyn Terminal,
    /// Who a ledger's record names when `--by` does not say.
    pub author: &'h dyn AuthorClient,
    pub git: &'h dyn GitClient,
    /// The base trees already evaluated.
    /// The order `localeCompare` sorts by in this process's locale.
    pub collation: &'h Collation,
    /// The built page `browse` serves, or why this bin has none.
    pub page: &'h dyn Page,
    pub opener: &'h dyn Opener,
    /// `ARCHITECTURE_CONFIG`: the manifest, named rather than discovered.
    pub config: Option<String>,
    /// `ARCHITECTURE_NOW`: the clock the campaigns are judged by, pinned.
    pub now: Option<String>,
    /// The clock, in epoch milliseconds.
    pub clock: f64,
}
