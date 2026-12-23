//! Every ledger, sector record and plan of the corpus, and of the two campaigns this repository ran
//! on its npm packages, read by the repositories and saved elsewhere, byte for byte.
//!
//! The corpus's are the `files` and the `resaved` of `fixtures/cli-campaigns.json`, this
//! repository's are `fixtures/goodbones-ledgers`, and all are frozen: the npm versions wrote them, as they wrote the ledgers repositories hold today, so no run
//! of this engine rewrites them. `resaved` is what those versions write of a file edited by hand.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::collections::HashMap;
use std::path::Path;

use goodbones_campaigns::modules::ledgers::domain::ports::repositories::{
    LedgerId, ObjectiveLedgersRepository, PlansRepository, SectorRecordsRepository,
};
use goodbones_campaigns::modules::ledgers::infrastructure::repositories::live::{
    LedgerStore, ObjectiveLedgersLive, PlansLive, SectorRecordsLive,
};
use goodbones_core::infrastructure::FileSystemLive;
use serde_json::Value;

const DIR: &str = ".architecture-campaigns";

/// The files of one tree's ledger folder by their path in it, each saved again as `resaved` says,
/// or else as it was read.
fn round_trips(files: &HashMap<String, String>, resaved: &HashMap<String, String>) -> usize {
    let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (at, text) in files {
        let full = from.path().join(DIR).join(at);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    let roots = [from.path(), to.path()].map(|one| one.to_str().unwrap().to_owned());
    let systems = [
        FileSystemLive::new(&roots[0]),
        FileSystemLive::new(&roots[1]),
    ];
    let store = |at: usize| LedgerStore {
        file_system: &systems[at],
        repo_root: roots[at].as_str().into(),
        ledger_dir: DIR.into(),
    };
    let mut saved = 0;
    for at in files.keys() {
        let parts: Vec<&str> = at.trim_end_matches(".json").split('/').collect();
        match parts.as_slice() {
            [campaign, "sectors", _] => {
                for record in SectorRecordsLive(store(0)).find_all(campaign).unwrap() {
                    SectorRecordsLive(store(1)).save(&record).unwrap();
                }
            }
            [campaign, "plan"] => {
                let plan = PlansLive(store(0)).find_one(campaign).unwrap().unwrap();
                PlansLive(store(1)).save(&plan).unwrap();
            }
            [campaign, objective] => {
                let id = LedgerId {
                    campaign,
                    objective: Some(objective),
                };
                let ledger = ObjectiveLedgersLive(store(0))
                    .find_one(id)
                    .unwrap()
                    .unwrap();
                ObjectiveLedgersLive(store(1)).save(&ledger).unwrap();
            }
            _ => continue,
        }
        let written = std::fs::read_to_string(to.path().join(DIR).join(at)).unwrap();
        let expected = resaved.get(at).or(files.get(at)).unwrap();
        assert_eq!(&written, expected, "{at}");
        saved += 1;
    }
    saved
}

fn committed(dir: &Path, under: &str, out: &mut HashMap<String, String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let at = format!("{under}{}", path.file_name().unwrap().to_str().unwrap());
        if path.is_dir() {
            committed(&path, &format!("{at}/"), out);
        } else {
            out.insert(at, std::fs::read_to_string(path).unwrap());
        }
    }
}

#[test]
fn the_ledgers_this_repository_kept_are_saved_as_they_were_read() {
    let mut files = HashMap::new();
    let kept = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/goodbones-ledgers");
    committed(&kept, "", &mut files);
    assert!(round_trips(&files, &HashMap::new()) > 0);
}

#[test]
fn the_corpus_ledgers_are_saved_as_the_npm_versions_save_them() {
    let corpus: Value = serde_json::from_str(include_str!("fixtures/cli-campaigns.json")).unwrap();
    let mut saved = 0;
    for scenario in corpus.as_array().unwrap() {
        // Its ledgers are broken, or edited by hand, on purpose.
        if scenario["name"] == "ledgers a load refuses" {
            continue;
        }
        let mut files: HashMap<String, String> = HashMap::new();
        let mut resaved: HashMap<String, String> = HashMap::new();
        for state in scenario["states"].as_array().unwrap() {
            for (at, text) in state["files"].as_object().unwrap() {
                let Some(at) = at.strip_prefix(&format!("{DIR}/")) else {
                    continue;
                };
                resaved.remove(at);
                match text.as_str() {
                    Some(text) => files.insert(at.to_owned(), text.to_owned()),
                    None => files.remove(at),
                };
            }
            for (at, text) in state["resaved"].as_object().into_iter().flatten() {
                let at = at.strip_prefix(&format!("{DIR}/")).unwrap();
                resaved.insert(at.to_owned(), text.as_str().unwrap().to_owned());
            }
            saved += round_trips(&files, &resaved);
        }
    }
    assert!(saved > 20, "{saved}");
}
