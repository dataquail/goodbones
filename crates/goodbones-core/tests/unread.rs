//! What a policy states a rule over and no pack reads (ADR 7, #338): which files count, by which
//! rules, and what they are named with.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use goodbones_core::kernel::facts::{BindingKind, DeclarationKind};
use goodbones_core::kernel::walked::Standing;
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::domain::unread::{UnreadFolder, unread_line, ways_out};
use goodbones_core::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use goodbones_core::modules::policy::use_cases::explain_file::{
    Whereabouts, explain_file_use_case,
};
use goodbones_core::ports::Language;
use goodbones_core::testing::{FactExtractorFake, FileSystemFake};
use support::TableLanguage;

/// None of these policies has a strict folder, which is all that asks.
const NOWHERE: Whereabouts = Whereabouts {
    standing: Standing::Outside,
    is_source: false,
};

fn pack(id: &str, extension: &str) -> TableLanguage {
    TableLanguage {
        id: id.to_owned(),
        extensions: vec![extension.to_owned()],
        emitted: Vec::new(),
        markers: Vec::new(),
        roots: Vec::new(),
        fixes: Vec::new(),
        bindings: BindingKind::ALL.to_vec(),
        declarations: DeclarationKind::ALL.to_vec(),
        extractor: FactExtractorFake::default(),
        resolves: Vec::new(),
        refuses_scopes: None,
    }
}

const GO: &str = r#"[{ files: "^svc/", language: go }]"#;
const IMPORTS: &str = r#"imports: { message: m, allow: ["scripts/**"] }"#;

/// `ask` of the policy that states `scripts` (a node's own keys) and `extra` at the top.
fn with_policy<R>(
    scopes: &str,
    extra: &str,
    scripts: &str,
    ask: impl FnOnce(&LoadedPolicy<'_>) -> R,
) -> R {
    let (go, ts) = (pack("go", ".go"), pack("ts", ".ts"));
    let languages: [&dyn Language; 2] = [&go, &ts];
    let text = format!(
        "resolve: {{ scopes: {scopes} }}\n{extra}\ntree:\n  \"scripts/\": {{ layout: open, {scripts} }}\n"
    );
    let policy = load_policy(&LoadPolicyInput {
        repo_root: "/repo",
        config_path: "/repo/architecture.yaml",
        manifest: &parse_yaml(&text).unwrap().value,
        locate: None,
        languages: &languages,
        file_system: &FileSystemFake::new(Vec::<String>::new(), &[]),
        extensions: &[],
        uninstalled: &[],
        now: 0.0,
    })
    .unwrap();
    ask(&policy)
}

fn unread(scopes: &str, extra: &str, scripts: &str, files: &[&str]) -> Vec<UnreadFolder> {
    let files: Vec<String> = files.iter().map(|one| (*one).to_owned()).collect();
    with_policy(scopes, extra, scripts, |policy| {
        policy.unread_among(&files, &[])
    })
}

/// Each as `node rules files language`.
fn said(found: &[UnreadFolder]) -> Vec<String> {
    let one = |one: &UnreadFolder| {
        format!(
            "{} [{}] {} {}",
            one.node,
            one.rules.join(" "),
            one.files.join(" "),
            one.language.as_deref().unwrap_or("-")
        )
    };
    found.iter().map(one).collect()
}

#[test]
fn names_a_file_no_scope_covers_and_one_handed_to_the_wrong_pack() {
    assert_eq!(
        said(&unread(GO, "", IMPORTS, &["scripts/a.go", "svc/b.go"])),
        ["scripts/ [scripts/imports] scripts/a.go -"]
    );
    let everything = r#"[{ files: "", language: go }]"#;
    assert_eq!(
        said(&unread(
            everything,
            "",
            IMPORTS,
            &["scripts/a.go", "scripts/b.ts"]
        )),
        ["scripts/ [scripts/imports] scripts/b.ts go"]
    );
    // No scope at all is no reader for anything.
    assert_eq!(
        said(&unread("[]", "", IMPORTS, &["scripts/a.go"])),
        ["scripts/ [scripts/imports] scripts/a.go -"]
    );
}

#[test]
fn leaves_out_what_no_pack_of_the_host_reads_and_what_is_unparsed() {
    assert!(unread(GO, "", IMPORTS, &["scripts/README.md", "scripts/a.vue"]).is_empty());
    let file = "scripts/a.go".to_owned();
    let found = with_policy(GO, "", IMPORTS, |policy| {
        policy.unread_among([&file], std::slice::from_ref(&file))
    });
    assert!(found.is_empty());
}

#[test]
fn counts_only_what_a_node_states_over_its_own_files() {
    let deny = r#"deny: [{ message: m, match: "legacy/**" }]
exports: [{ name: e, message: m, module: "lib/**", symbols: [x] }]"#;
    let imported_by = r#"importedBy: { message: m, allow: ["svc/**"] }"#;
    let files = ["scripts/a.go", "other/a.go"];
    assert!(unread(GO, deny, "children: {}", &files).is_empty());
    assert!(unread(GO, "", imported_by, &files).is_empty());
    with_policy(GO, deny, imported_by, |policy| {
        assert!(policy.walked_for_unread().is_empty());
    });
    with_policy(GO, "", IMPORTS, |policy| {
        let ids: Vec<&str> = policy
            .walked_for_unread()
            .iter()
            .map(|one| one.id())
            .collect();
        assert_eq!(ids, ["ts"]);
    });
}

#[test]
fn members_surface_and_a_denial_count_as_an_allowlist_does() {
    let all = r#"imports: { unrestricted: true, deny: [{ message: m, match: "legacy/**" }] },
      members: [{ message: m, subject: calls, match: ["f*"] }],
      surface: [{ message: m, forbid: true }]"#;
    let found = unread(GO, "", all, &["scripts/a.go"]);
    assert_eq!(
        said(&found),
        ["scripts/ [scripts/deny-0 scripts/members-0 scripts/surface-0] scripts/a.go -"]
    );
}

/// `lines` needs no pack, so it is unread only where the file is not judged at all.
#[test]
fn a_ceiling_counts_where_the_file_is_not_judged() {
    let lines = "lines: [{ message: m, max: 1 }]";
    // Go alone is reached: a TypeScript file is walked for no rule.
    let beside = ["scripts/a.ts", "scripts/README.md", "scripts/b.sql"];
    assert_eq!(
        said(&unread(GO, "", lines, &beside)),
        ["scripts/ [scripts/lines-0] scripts/a.ts -"]
    );
    // A Go file is judged, though no scope covers it here.
    assert!(unread(GO, "", lines, &["scripts/a.go"]).is_empty());
    assert_eq!(unread(GO, "", IMPORTS, &["scripts/a.go"]).len(), 1);
}

#[test]
fn a_key_below_takes_its_files_out() {
    let files = ["scripts/a.ts", "scripts/gen/b.ts", "scripts/gen/c.ts"];
    let below = format!(
        r#"{IMPORTS}, children: {{ "gen/": {{ layout: open, imports: {{ unrestricted: true }} }} }}"#
    );
    assert_eq!(
        said(&unread(GO, "", &below, &files)),
        ["scripts/ [scripts/imports] scripts/a.ts -"]
    );
    // Stated at the key of the sources, the rule is over no other file.
    let at_the_files = format!(r#"children: {{ "*.go": {{ {IMPORTS} }} }}"#);
    assert!(unread(GO, "", &at_the_files, &files).is_empty());
}

#[test]
fn says_it_once_for_each_folder() {
    let files = ["scripts/a.ts", "scripts/gen/b.ts", "scripts/gen/c.ts"];
    let found = unread(GO, "", IMPORTS, &files);
    let lines: Vec<String> = found.iter().map(unread_line).collect();
    assert_eq!(
        lines,
        [
            "scripts/a.ts: under scripts/imports, and no resolve scope covers it",
            "scripts/gen/ (2 files, such as scripts/gen/b.ts): under scripts/imports, and no resolve scope covers them",
        ]
    );
}

/// The endings that a key beneath each node may take out, as `settle` finds.
fn exempt(scopes: &str, scripts: &str, files: &[&str]) -> Vec<(String, Vec<String>)> {
    let found = unread(scopes, "", scripts, files).into_iter();
    found.map(|one| (one.node, one.exempt)).collect()
}

#[test]
fn a_key_is_named_only_where_the_manifest_makes_it_safe() {
    let ts = || vec![".ts".to_owned()];
    let none = Vec::<String>::new;
    let scripts = || "scripts/".to_owned();
    let of_ts = &["scripts/a.ts"];
    assert_eq!(exempt(GO, IMPORTS, of_ts), [(scripts(), ts())]);
    // Some scope is for the pack that reads the ending, whatever this run walked.
    let both = r#"[{ files: "^svc/", language: go }, { files: "^web/", language: ts }]"#;
    assert_eq!(exempt(both, IMPORTS, of_ts), [(scripts(), none())]);
    // A file key has nothing beneath it, and goes by itself as it is written.
    let at_a_file = format!(r#"children: {{ "*.ts|*.go": {{ {IMPORTS} }} }}"#);
    assert_eq!(
        exempt(GO, &at_a_file, of_ts),
        [("scripts/*.ts|*.go".to_owned(), none())]
    );
    // Nothing ends a denial but its own `except`, which is not offered.
    let more =
        r#"imports: { message: m, allow: ["scripts/**"], deny: [{ message: m, match: "x/**" }] }"#;
    assert_eq!(exempt(GO, more, of_ts), [(scripts(), none())]);
}

#[test]
fn a_way_out_that_settles_half_is_none() {
    // `a.ts` is under both nodes' rules, and nothing takes it out of the inner one's.
    let inner = r#"children: { "gen/": { layout: open, surface: [{ message: m, forbid: true, files: ["*.go", "a.*"] }] } }"#;
    let found = exempt(GO, &format!("{IMPORTS}, {inner}"), &["scripts/gen/a.ts"]);
    assert_eq!(found.len(), 2);
    assert!(
        found.iter().all(|(_, endings)| endings.is_empty()),
        "{found:?}"
    );
}

#[test]
fn the_message_gives_a_scope_and_the_page_and_a_key_where_there_is_one() {
    let everything = r#"[{ files: "", language: go }]"#;
    let page = "https://dataquail.github.io/goodbones/architecture-rules/enforcement/cli/#files-no-pack-reads";
    let keyed = ways_out(&unread(everything, "", IMPORTS, &["scripts/a.ts"]));
    assert!(
        keyed.contains("before the scope that covers them now."),
        "{keyed}"
    );
    assert!(
        keyed.contains(
            r#"put `"*.ts|**/*.ts": { imports: { unrestricted: true } }` beneath `scripts/`,"#
        ),
        "{keyed}"
    );
    assert!(keyed.ends_with(page), "{keyed}");

    let deny = r#"imports: { unrestricted: true, deny: [{ message: m, match: "x/**" }] }"#;
    let unkeyed = ways_out(&unread(GO, "", deny, &["scripts/a.ts"]));
    assert!(!unkeyed.contains("`except`"), "{unkeyed}");
    assert!(!unkeyed.contains("beneath"), "{unkeyed}");
    assert!(!unkeyed.contains("before the scope"), "{unkeyed}");
    assert!(unkeyed.ends_with(page), "{unkeyed}");
}

#[test]
fn an_except_is_offered_for_each_entry_that_still_reports_with_it() {
    let said = |scopes: &str, stated: &str| {
        let ways = ways_out(&unread(scopes, "", stated, &["scripts/a.ts"]));
        ways.split_once(" Or, since no scope is for their language, ")
            .map(|(_, rest)| rest.split_once(" Other ways").unwrap().0.to_owned())
    };
    let calls = r#"members: [{ id: x, message: m, subject: calls, match: "f*" }]"#;
    let surface = "surface: [{ message: m, forbid: true }]";
    assert_eq!(
        said(GO, &format!("{calls}, {surface}")).as_deref(),
        Some(
            r#"add `"*.ts", "**/*.ts"` to the `except` of `scripts/members-0`, `scripts/surface-0`."#
        )
    );
    assert_eq!(
        said(GO, &format!("{IMPORTS}, {surface}")).as_deref(),
        Some(
            r#"put `"*.ts|**/*.ts": { imports: { unrestricted: true } }` beneath `scripts/`, which `limits.unrestricted` counts. And add `"*.ts", "**/*.ts"` to the `except` of `scripts/surface-0`."#
        )
    );
    let both = r#"[{ files: "^svc/", language: go }, { files: "^web/", language: ts }]"#;
    assert_eq!(said(both, surface), None);
    // Nothing is left of a rule whose files all end so.
    let of_ts = format!(r#"children: {{ "*.ts": {{ {surface} }} }}"#);
    assert_eq!(said(GO, &of_ts), None);
    let files = r#"surface: [{ message: m, forbid: true, files: ["*.go", "a.*"] }]"#;
    assert_eq!(said(GO, files), None);
}

#[test]
fn a_way_out_names_a_few_nodes_and_counts_the_rest() {
    let nodes: Vec<String> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|one| format!("\"{one}/\": {{ layout: open, {IMPORTS} }}"))
        .collect();
    let below = format!("children: {{ {} }}", nodes.join(", "));
    let files = ["a", "b", "c", "d", "e"].map(|one| format!("scripts/{one}/x.ts"));
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let ways = ways_out(&unread(GO, "", &below, &files));
    assert!(
        ways.contains("beneath `scripts/a/`, `scripts/b/`, `scripts/c/` and 2 more,"),
        "{ways}"
    );
}

#[test]
fn explain_says_that_nobody_reads_the_file() {
    with_policy(GO, "", IMPORTS, |policy| {
        let unread = |file: &str| explain_file_use_case(policy, &[], &NOWHERE, file).unread;
        assert_eq!(
            unread("scripts/a.ts").as_deref(),
            Some("no resolve scope covers it")
        );
        assert!(unread("svc/a.go").is_none());
        assert!(unread("scripts/README.md").is_none());
        assert!(
            unread("svc/a.ts")
                .unwrap()
                .contains("is for go, and another pack reads its ending")
        );
    });
}
