//! What the campaigns' ledgers say, by what is in them and not by what is heard of them: one save
//! of a ledger is heard of twice, and a command may write whatever it likes beside them.

use std::collections::BTreeMap;

use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::Value;
use sha2::{Digest as _, Sha256};

use crate::campaigns::{CAMPAIGNS, ledger_dir_of};
use crate::text::is_or_holds;

/// Where a manifest's ledgers are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ledgers {
    /// Absolute.
    dir: String,
    campaigns: Vec<String>,
}

/// Each ledger, sector's record and plan there is, with a digest of what is in it, or why it
/// cannot be read.
pub(crate) type Contents = BTreeMap<String, Result<Vec<u8>, String>>;

impl Ledgers {
    /// `None` when the manifest states no campaign.
    pub(crate) fn of(manifest: &Value, repo_root: &str) -> Option<Self> {
        let dir = paths::resolve(repo_root, &ledger_dir_of(manifest)?);
        let stated = manifest.as_object()?.get(CAMPAIGNS)?.as_object();
        let campaigns = stated
            .into_iter()
            .flat_map(|one| one.iter().map(|(id, _)| id.clone()))
            .collect();
        Some(Self { dir, campaigns })
    }

    /// Whether a path is where ledgers are, or a folder holding them.
    pub(crate) fn concern(&self, absolute: &str) -> bool {
        is_or_holds(&self.dir, absolute) || is_or_holds(absolute, &self.dir)
    }

    pub(crate) fn read(&self) -> Contents {
        let mut out = Contents::new();
        for campaign in &self.campaigns {
            let own = format!("{}/{campaign}", self.dir);
            // The first layout had one file a campaign.
            add(&mut out, format!("{own}.json"));
            for folder in [own.clone(), format!("{own}/sectors")] {
                for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                    if let Some(name) = entry.file_name().to_str()
                        && paths::extension(name) == ".json"
                    {
                        add(&mut out, format!("{folder}/{name}"));
                    }
                }
            }
        }
        out
    }
}

fn add(out: &mut Contents, file: String) {
    let held = match std::fs::read(&file) {
        Ok(bytes) => Ok(Sha256::digest(&bytes).to_vec()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => Err(error.to_string()),
    };
    out.insert(file, held);
}
