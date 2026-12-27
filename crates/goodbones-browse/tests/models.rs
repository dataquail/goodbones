//! The two models over small repositories in memory: what the corpus
//! (`goodbones-cli/src/browse_corpus_tests.rs`) cannot show, and what a reader should find here.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::rc::Rc;

use goodbones_browse::kernel::position::WrittenManifest;
use goodbones_browse::modules::atlas::domain::document::{Atlas, AtlasFile, EdgeStatus};
use goodbones_browse::modules::atlas::use_cases::build_atlas::{AtlasInput, build_atlas_use_case};
use goodbones_browse::modules::campaign_view::use_cases::view_campaigns::{
    CampaignViewInput, view_campaigns_use_case,
};
use goodbones_browse::modules::site::use_cases::render_documents::{
    Collected, render_documents_use_case,
};
use goodbones_campaigns::load::campaign_policy::{CampaignPolicy, campaigns_of};
use goodbones_campaigns::load::extension::CampaignsExtension;
use goodbones_campaigns::modules::ledgers::domain::services::campaign_evaluation::{
    Readers, SeenFiles,
};
use goodbones_campaigns::modules::ledgers::use_cases::evaluate_campaigns::evaluate_campaigns_use_case;
use goodbones_campaigns::modules::ledgers::use_cases::nudge_result::{Mode, Nudge};
use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::modules::baseline::domain::baseline::Baseline;
use goodbones_core::modules::manifest::infrastructure::manifest_file::{
    ManifestFile, read_manifest_file,
};
use goodbones_core::modules::policy::domain::evaluate::structure::{Read, Texts};
use goodbones_core::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use goodbones_core::modules::policy::use_cases::collect_findings::{
    CollectOptions, collect_findings_use_case,
};
use goodbones_core::ports::Language;
use goodbones_core::testing::{
    FactExtractorFake, FileSystemFake, LanguageFake, ModuleResolverFake,
};
use serde_json::{Value, json};

const MANIFEST: &str = r#"
resolve: { scopes: [{ files: "", language: typescript }] }
tree:
  src/:
    layout: open
    imports: { message: "Not listed.", allow: [src/pure/**, src/odd/**], external: [lodash] }
    children:
      pure/: { layout: open, children: {} }
      "p*/": { layout: open, children: { deep/: { layout: open, children: {} } } }
      odd/:
        layout: open
        children: {}
        imports: { deny: [{ match: src/pure/b.ts, message: "Not {name}." }] }
campaigns:
  move:
    why: w
    how: Port the file.
    scope: { path: ["src/**"] }
    staleAfter: 36h
    objectives:
      old:
        holdout: file
        match: { path: { file: a.ts$ } }
        probes: { fires: [{ path: src/pure/a.ts }], ignores: [{ path: src/x.ts }] }
"#;

const RECORD: &str = r#"{
  "version": 1, "campaign": "move", "sector": "scope", "reached": null, "since": "2026-09-01",
  "attested": [
    { "phase": "p", "reason": "r", "evidence": "e", "at": "2026-09-01", "by": "me" },
    { "phase": "p", "reason": "r", "at": "2026-09-01", "by": "me",
      "revoked": { "at": "2026-09-02", "by": "me", "reason": "back" } }
  ],
  "notes": [{ "at": "2026-09-01", "by": "me", "phase": null, "text": "start with a" }]
}"#;

struct Repo {
    files: Vec<String>,
    file_system: FileSystemFake,
    policy: LoadedPolicy<'static>,
    read: ManifestFile,
}

/// The fake pack, leaked: a test's policy lives as long as the test.
fn repo_of(files: &[&str], manifest: &str) -> Repo {
    let file_system = FileSystemFake::new(
        files.iter().copied(),
        &[
            ("architecture.yaml", manifest),
            (".architecture-campaigns/move/sectors/scope.json", RECORD),
        ],
    );
    let read = read_manifest_file(&file_system, None, "architecture.yaml").unwrap();
    let resolver = ModuleResolverFake::new()
        .path("./b", "src/pure/b.ts")
        .path("./b.js", "src/pure/b.ts")
        .path("../out", "vendor.ts");
    let language: &'static LanguageFake = Box::leak(Box::new(LanguageFake::typescript(
        FactExtractorFake::new(),
        resolver,
    )));
    let languages: &'static [&'static dyn Language] =
        Box::leak(vec![language as &dyn Language].into_boxed_slice());
    let policy = load_policy(&LoadPolicyInput {
        repo_root: ".",
        config_path: "architecture.yaml",
        manifest: &read.manifest,
        locate: read.locate.as_ref(),
        languages,
        file_system: &file_system,
        extensions: &[&CampaignsExtension::new()],
        uninstalled: &[],
        now: 0.0,
    })
    .map_err(|error| error.to_string())
    .unwrap();
    Repo {
        files: files.iter().map(|one| (*one).to_owned()).collect(),
        file_system,
        policy,
        read,
    }
}

fn repo() -> Repo {
    repo_of(&FILES, MANIFEST)
}

const FILES: [&str; 4] = [
    "src/odd/c.ts",
    "src/pure/a.ts",
    "src/pure/b.ts",
    "src/pure/deep/d.ts",
];

fn facts_of(file: &str) -> Rc<SourceFacts> {
    let specifiers: &[&str] = match file {
        "src/pure/a.ts" => &["./b", "../out", "./b.js"],
        "src/odd/c.ts" => &["./b"],
        _ => &[],
    };
    Rc::new(SourceFacts {
        specifiers: specifiers.iter().map(|one| (*one).to_owned()).collect(),
        ..SourceFacts::default()
    })
}

impl Repo {
    fn manifest(&self) -> WrittenManifest<'_> {
        WrittenManifest {
            path: "architecture.yaml",
            locate: self.read.locate.as_ref(),
        }
    }

    fn atlas(&self, manifest: WrittenManifest<'_>) -> Atlas {
        let findings = collect_findings_use_case(
            &self.policy,
            &self.file_system,
            &self.files,
            &Texts::new(&|_| Rc::default(), &|_| Read::default()),
            facts_of,
            CollectOptions { graph: true },
        );
        build_atlas_use_case(AtlasInput {
            policy: &self.policy,
            file_system: &self.file_system,
            findings: &findings,
            graph: findings.graph.as_ref().unwrap(),
            facts_of: &facts_of,
            baseline: &Baseline::default(),
            collation: &Collation::from_env(None, None, None),
            name: "repo",
            roots: &["src".to_owned()],
            manifest,
            texts: Vec::new(),
        })
        .unwrap()
    }

    fn family(&self) -> &CampaignPolicy {
        let (_, state) = &self.policy.extensions[0];
        campaigns_of(state.as_ref()).unwrap()
    }

    /// `campaigns.json`, as a value.
    fn campaigns(&self, nudge: Option<Nudge>) -> Value {
        let collation = Collation::from_env(None, None, None);
        let evaluations = evaluate_campaigns_use_case(
            &self.policy,
            self.family(),
            SeenFiles {
                walked: &self.files,
                widened: &self.files,
            },
            &Readers {
                text_of: &|_| "".into(),
                as_is_of: &|_| "".into(),
                facts_of: &facts_of,
                is_unparsed: &|_| false,
                is_unsure: &|_| false,
                file_system: &self.file_system,
                collation: &collation,
            },
            &|| Ok(Vec::new()),
        )
        .unwrap();
        let view = view_campaigns_use_case(CampaignViewInput {
            family: self.family(),
            evaluations: &evaluations,
            now: self.policy.now,
            collation: &collation,
            name: "repo",
            manifest: self.manifest(),
            written: &self.read.manifest,
            nudge,
        });
        let collected = Collected {
            atlas: self.atlas(self.manifest()),
            campaigns: view,
        };
        let documents = render_documents_use_case(&collected, true).unwrap();
        assert_eq!(
            documents.status,
            r#"{"name":"repo","generatedAt":"1970-01-01T00:00:00.000Z","live":true}"#
        );
        serde_json::from_str(&documents.campaigns).unwrap()
    }
}

fn file<'a>(atlas: &'a Atlas, path: &str) -> &'a AtlasFile {
    atlas.files.iter().find(|one| one.path == path).unwrap()
}

#[test]
fn the_deepest_node_governs_and_the_plainer_key_wins_a_tie() {
    let repo = repo();
    let atlas = repo.atlas(repo.manifest());
    // `p*/` covers `pure/` too, and so does `p*/deep/`: a chain never crosses into another
    // branch, so `deep/` is dropped with the branch it hangs from.
    assert_eq!(file(&atlas, "src/pure/a.ts").chain, ["src", "src/pure"]);
    assert_eq!(
        file(&atlas, "src/pure/deep/d.ts").chain,
        ["src", "src/pure"]
    );
    let node = |id: &str| {
        let found = atlas.manifest.nodes.iter().find(|one| one.id == id);
        found.unwrap()
    };
    assert_eq!((node("src/pure").files, node("src").files), (3, 0));
    assert_eq!(node("src").children, ["src/pure", "src/p*", "src/odd"]);
}

/// `buildAtlas` finds a node by its id, so it counts both nodes' files on each and hangs a child
/// of one under the other. Ids that collide are #298's to refuse.
#[test]
fn nodes_of_one_id_are_still_told_apart() {
    const NODES: &str = r#"
resolve: { scopes: [{ files: "", language: typescript }] }
tree:
  src/:
    children:
      k/: { layout: open, children: {} }
      "k|m/": { layout: open, children: { z.ts: {} } }
"#;
    let repo = repo_of(&["src/k/z.ts", "src/m/z.ts"], NODES);
    let atlas = repo.atlas(repo.manifest());
    let nodes = atlas.manifest.nodes.iter();
    let counted: Vec<_> = nodes.map(|one| (one.id.as_str(), one.files)).collect();
    assert_eq!(
        counted,
        [("src", 0), ("src/k", 1), ("src/k", 0), ("src/k/z.ts", 1)]
    );
    assert_eq!(file(&atlas, "src/k/z.ts").chain, ["src", "src/k"]);
    assert_eq!(
        file(&atlas, "src/m/z.ts").chain,
        ["src", "src/k", "src/k/z.ts"]
    );
}

#[test]
fn a_violation_is_of_the_nodes_whose_entries_report_it_and_not_of_all_that_share_the_id() {
    const SHARED: &str = r#"
resolve: { scopes: [{ files: "", language: typescript }] }
tree:
  src/:
    children:
      odd/: { layout: open, imports: { message: Its list., allow: ["src/odd/**"], deny: [{ id: no-pure, match: "src/pure/**", message: Not this. }] } }
      pure/: { layout: open, imports: { message: Its list., allow: ["src/**", "vendor.ts"], deny: [{ id: no-pure, match: "src/pure/**", message: Not this. }] } }
"#;
    let repo = repo_of(&["src/odd/c.ts", "src/pure/b.ts"], SHARED);
    let atlas = repo.atlas(repo.manifest());
    let found: Vec<_> = atlas
        .violations
        .iter()
        .map(|one| (one.rule.as_str(), one.nodes.clone()))
        .collect();
    assert_eq!(
        found,
        [
            ("no-pure", vec!["src/odd".to_owned()]),
            ("src/odd/imports", vec!["src/odd".to_owned()])
        ]
    );
}

#[test]
fn an_edge_is_judged_once_however_many_ways_it_is_written() {
    let repo = repo();
    let atlas = repo.atlas(repo.manifest());
    let edge = |from: &str, to: &str| {
        let found = atlas
            .edges
            .iter()
            .find(|one| one.from == from && one.to == to);
        found.unwrap()
    };
    let twice = edge("src/pure/a.ts", "src/pure/b.ts");
    assert_eq!(twice.specifiers, ["./b", "./b.js"]);
    assert_eq!(twice.status, EdgeStatus::Allowed);
    // On the list, and denied by name all the same: both are said.
    let denied = edge("src/odd/c.ts", "src/pure/b.ts");
    assert_eq!(denied.status, EdgeStatus::Refused);
    assert_eq!(denied.admitted_by.as_ref().unwrap().entry, "src/pure/**");
    assert_eq!(
        denied.refused_by[0].message,
        "[src/odd/deny-0] Not src/pure/b.ts."
    );
}

#[test]
fn a_target_outside_the_walk_has_a_row_and_no_governor() {
    let repo = repo();
    let atlas = repo.atlas(repo.manifest());
    let outside = file(&atlas, "vendor.ts");
    assert!(!outside.walked);
    assert_eq!((outside.node.as_ref(), outside.chain.len()), (None, 0));
    let folders: Vec<&str> = atlas.folders.iter().map(|one| one.path.as_str()).collect();
    assert_eq!(folders, ["src", "src/odd", "src/pure", "src/pure/deep"]);
}

#[test]
fn a_manifest_that_is_code_has_no_positions() {
    let repo = repo();
    let placed = repo.atlas(repo.manifest());
    assert!(
        placed
            .manifest
            .nodes
            .iter()
            .all(|one| one.position.is_some())
    );
    let code = repo.atlas(WrittenManifest {
        path: "architecture.config.mjs",
        locate: None,
    });
    assert!(code.manifest.nodes.iter().all(|one| one.position.is_none()));
}

#[test]
fn a_campaign_is_drawn_with_its_records() {
    let view = repo().campaigns(None);
    let card = &view["campaigns"][0];
    assert_eq!(card["how"], "Port the file.");
    // A day and a half rounds up, as `Math.round` has it.
    assert_eq!(card["staleAfterDays"], 2);
    assert_eq!(card["ledgered"], false);
    let sector = &card["sectors"][0];
    assert_eq!(sector["hits"][0]["file"], "src/pure/a.ts");
    assert_eq!(sector["attested"][0]["evidence"], "e");
    // What a record leaves out is left out, not null.
    assert_eq!(sector["attested"][0].get("revoked"), None);
    assert_eq!(sector["attested"][1].get("evidence"), None);
    assert_eq!(sector["attested"][1]["revoked"]["reason"], "back");
    assert_eq!(
        sector["notes"],
        json!([{ "at": "2026-09-01", "by": "me", "phase": null, "text": "start with a" }])
    );
}

#[test]
fn the_nudge_is_the_hosts_to_give() {
    assert_eq!(repo().campaigns(None)["nudge"], Value::Null);
    let nudge = Nudge {
        version: 1,
        mode: Mode::Ledger,
        base: None,
        touched: vec!["src/pure/a.ts".to_owned()],
        sectors: Vec::new(),
        unbirths: Vec::new(),
        tests_checked: "unknown",
        ok: true,
    };
    let view = repo().campaigns(Some(nudge));
    assert_eq!(view["nudge"]["mode"], "ledger");
    assert_eq!(view["nudge"]["touched"], json!(["src/pure/a.ts"]));
}

#[test]
fn what_was_collected_can_be_kept_and_shared_between_threads() {
    fn kept<T: Send + Sync + 'static>() {}
    kept::<Collected>();
}
