//! `architecture migrate`: a JavaScript manifest as the same policy in `architecture.yaml`. A
//! module manifest is read through the embedded JavaScript runtime, which arrives with #173;
//! until then the core's reader refuses one, and so does this.

use goodbones_core::kernel::paths;
use goodbones_core::modules::manifest::domain::manifest::{DecodeOptions, decode_manifest};
use goodbones_core::modules::manifest::infrastructure::manifest_file::read_manifest_file;
use goodbones_core::modules::manifest::infrastructure::yaml_format::format_manifest_yaml;
use goodbones_core::ports::FileSystem;

use crate::domain::CliFailure;
use crate::domain::manifest_files::SCHEMA_HEADER;
use crate::ports::{FileWriter, Workspace};

/// The file migrated from, by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migrated {
    pub from: String,
}

pub fn migrate_use_case(
    repo_root: &str,
    from: &str,
    file_system: &dyn FileSystem,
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
    let read =
        read_manifest_file(file_system, None, from).map_err(|error| CliFailure::of_load(&error))?;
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
    writer
        .write(
            &to,
            &format!("{SCHEMA_HEADER}\n{}", format_manifest_yaml(&read.manifest)),
        )
        .map_err(CliFailure::new)?;
    Ok(Migrated { from: name })
}
