//! The base sides kept under the repository's `node_modules/.cache/goodbones/`
//! (`base-sides.client-live.ts`), one file per key, under a name the TypeScript engine does not
//! read. A repository with no `node_modules` keeps none: the cache is never a file the tool leaves
//! where it would be committed.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use goodbones_core::kernel::value::Value;
use serde::{Deserialize, Serialize};

use crate::kernel::digest::digest;
use crate::modules::ledgers::domain::base_side::BaseSide;
use crate::modules::ledgers::domain::ports::clients::{BaseSideKey, BaseSidesClient};

/// Raised when what a kept side means changes.
const FORMAT: u32 = 1;

pub struct BaseSidesLive {
    modules: PathBuf,
    /// The build that answers: its version says nothing until the crates are released. `None`,
    /// where it cannot be told, keeps nothing.
    engine: Option<String>,
}

/// The running executable, by its size and when it was written.
fn this_build() -> Option<String> {
    let found = std::env::current_exe().ok()?.metadata().ok()?;
    let written = found.modified().ok()?;
    let written = written.duration_since(std::time::UNIX_EPOCH).ok()?;
    let version = env!("CARGO_PKG_VERSION");
    Some(format!("{version}-{}-{}", found.len(), written.as_nanos()))
}

/// The file: the whole of what the answer is for beside the answer, so one kept for anything else
/// is not taken for this.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept<K, S> {
    format: u32,
    engine: String,
    key: K,
    side: S,
}

impl BaseSidesLive {
    pub fn new(repo_root: &str) -> Self {
        Self {
            modules: Path::new(repo_root).join("node_modules"),
            engine: this_build(),
        }
    }

    fn folder(&self) -> PathBuf {
        self.modules.join(".cache").join("goodbones")
    }

    fn at(&self, engine: &str, key: &BaseSideKey) -> PathBuf {
        let named = serde_json::json!([FORMAT, engine, key]);
        let digest = digest(&Value::from_serde(&named));
        self.folder()
            .join(format!("base-rust-{}-{digest}.json", key.commit))
    }
}

impl BaseSidesClient for BaseSidesLive {
    fn read(&self, key: &BaseSideKey) -> Option<BaseSide> {
        let engine = self.engine.as_ref()?;
        let text = std::fs::read(self.at(engine, key)).ok()?;
        let kept: Kept<BaseSideKey, BaseSide> = serde_json::from_slice(&text).ok()?;
        (kept.format == FORMAT && kept.engine == *engine && kept.key == *key).then_some(kept.side)
    }

    fn write(&self, key: &BaseSideKey, side: &BaseSide) {
        let Some(engine) = self.engine.as_ref().filter(|_| self.modules.exists()) else {
            return;
        };
        let kept = Kept {
            format: FORMAT,
            engine: engine.clone(),
            key,
            side,
        };
        // Whole or not at all, for a run that reads beside this one. What cannot be kept is
        // evaluated again next time.
        let folder = self.folder();
        let keep = || -> std::io::Result<()> {
            std::fs::create_dir_all(&folder)?;
            let mut file = tempfile::NamedTempFile::new_in(&folder)?;
            file.write_all(&serde_json::to_vec(&kept)?)?;
            file.persist(self.at(engine, key))?;
            Ok(())
        };
        let _ = keep();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::modules::ledgers::domain::base_side::{BaseCampaign, BaseSector, Exact};

    #[test]
    fn it_answers_only_what_was_kept_for_the_same_key() {
        let dir = tempfile::tempdir().unwrap();
        let live = BaseSidesLive::new(&dir.path().to_string_lossy());
        let engine = live.engine.clone().unwrap();
        let key = BaseSideKey {
            commit: "abc".to_owned(),
            roots: vec!["src".to_owned()],
            manifest: None,
            locale: Some("sv".to_owned()),
        };
        let number = |id: &str, value: f64| (id.to_owned(), Exact(value));
        let side = BaseSide(vec![BaseCampaign {
            id: "move".to_owned(),
            sectors: HashMap::from([(
                "a".to_owned(),
                BaseSector {
                    counts: HashMap::from([number("x", f64::INFINITY), number("y", 0.1 + 0.2)]),
                    values: HashMap::from([("y".to_owned(), None)]),
                    phase: None,
                },
            )]),
            hits: Vec::new(),
        }]);

        live.write(&key, &side);
        assert!(!dir.path().join("node_modules").exists());
        std::fs::create_dir(dir.path().join("node_modules")).unwrap();
        live.write(&key, &side);
        assert_eq!(live.read(&key), Some(side.clone()));
        // Another build asks again, and one that cannot tell which it is keeps nothing.
        for engine in [Some("0.0.0-1-2".to_owned()), None] {
            let other = BaseSidesLive {
                engine,
                ..BaseSidesLive::new(&dir.path().to_string_lossy())
            };
            assert_eq!(other.read(&key), None);
        }

        for other in [
            BaseSideKey {
                roots: vec!["lib".to_owned()],
                ..key.clone()
            },
            BaseSideKey {
                locale: None,
                ..key.clone()
            },
            BaseSideKey {
                manifest: Some("other.yaml".to_owned()),
                ..key.clone()
            },
        ] {
            assert_eq!(live.read(&other), None);
            // Nor does another key's answer pass for this one's, wherever it is found.
            live.write(&other, &side);
            std::fs::copy(live.at(&engine, &other), live.at(&engine, &key)).unwrap();
            assert_eq!(live.read(&key), None);
        }
        for text in ["", "{", "[]", r#"{"format":1}"#] {
            std::fs::write(live.at(&engine, &key), text).unwrap();
            assert_eq!(live.read(&key), None);
        }
        // Nothing half-written is left beside them.
        let names = std::fs::read_dir(live.folder()).unwrap();
        assert!(names.flatten().all(|one| {
            let name = one.file_name().into_string().unwrap();
            name.starts_with("base-rust-abc-")
        }));
    }
}
