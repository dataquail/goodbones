//! `architecture migrate`: a JavaScript manifest as the same policy in `architecture.yaml`. The
//! module is evaluated by the embedded JavaScript runtime, through the core's `ModuleReader`.

use goodbones_core::kernel::paths;
use goodbones_core::modules::manifest::domain::manifest::{DecodeOptions, decode_manifest};
use goodbones_core::modules::manifest::infrastructure::manifest_file::read_manifest_file;
use goodbones_core::modules::manifest::infrastructure::yaml_format::format_manifest_yaml;
use goodbones_core::ports::{FileSystem, ModuleReader};

use crate::domain::CliFailure;
use crate::domain::manifest_files::SCHEMA_HEADER;
use crate::ports::{FileWriter, Workspace};

/// The file migrated from, by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Migrated {
    pub from: String,
}

pub(crate) fn migrate_use_case(
    repo_root: &str,
    from: &str,
    file_system: &dyn FileSystem,
    modules: &dyn ModuleReader,
    workspace: &dyn Workspace,
    writer: &dyn FileWriter,
) -> Result<Migrated, CliFailure> {
    let name = paths::basename(from);
    let extension = match name.rfind('.') {
        Some(0) | None => "",
        Some(at) => name.get(at..).unwrap_or(""),
    };
    if ![".mjs", ".js", ".cjs"].contains(&extension) {
        return Err(CliFailure::new(format!(
            "{name} is already a data file. `migrate` reads a JavaScript manifest and writes the same policy as architecture.yaml."
        )));
    }
    let to = paths::resolve(repo_root, "architecture.yaml");
    if workspace.exists(&to) {
        return Err(CliFailure::new(
            "architecture.yaml already exists; `migrate` does not overwrite it.",
        ));
    }
    let read = read_manifest_file(file_system, Some(modules), from)
        .map_err(|error| CliFailure::of_load(&error))?;
    // Written only if it decodes: the error names why it would not load as YAML either.
    decode_manifest(
        from,
        &read.manifest,
        &DecodeOptions {
            locate: None,
            extensions: &[],
            uninstalled: &[],
        },
    )
    .map_err(|error| CliFailure::new(error.to_string()))?;
    // A function has no form in a data file, and its name there would name nothing.
    if read.inline_functions > 0 {
        return Err(CliFailure::new(format!(
            "{name} writes a function inline in a `fn` term, which a data file cannot hold. Export it from a module of its own and name it there, as \"./campaigns.mjs#predicate\"."
        )));
    }
    writer
        .write(
            &to,
            &format!("{SCHEMA_HEADER}\n{}", format_manifest_yaml(&read.manifest)),
        )
        .map_err(CliFailure::new)?;
    Ok(Migrated { from: name })
}
