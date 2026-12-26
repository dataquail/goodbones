//! What a policy states a rule over and no pack reads (ADR 7, #338): which files count, by which
//! rules, and what they are named with.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use goodbones_core::kernel::facts::{BindingKind, DeclarationKind};
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::domain::unread::{UnreadFolder, unread_line, ways_out};
use goodbones_core::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use goodbones_core::modules::policy::use_cases::explain_file::explain_file_use_case;
use goodbones_core::ports::Language;
use goodbones_core::testing::{FactExtractorFake, FileSystemFake};
use support::TableLanguage;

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
        ["scripts [scripts/imports] scripts/a.go -"]
    );
    let everything = r#"[{ files: "", language: go }]"#;
    assert_eq!(
        said(&unread(
            everything,
            "",
            IMPORTS,
            &["scripts/a.go", "scripts/b.ts"]
        )),
        ["scripts [scripts/imports] scripts/b.ts go"]
    );
    // No scope at all is no reader for anything.
    assert_eq!(
        said(&unread("[]", "", IMPORTS, &["scripts/a.go"])),
        ["scripts [scripts/imports] scripts/a.go -"]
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
        ["scripts [scripts/deny-0 scripts/members-0 scripts/surface-0] scripts/a.go -"]
    );
}

#[test]
fn a_key_below_takes_its_files_out() {
    let files = ["scripts/a.ts", "scripts/gen/b.ts", "scripts/gen/c.ts"];
    let below = format!(
        r#"{IMPORTS}, children: {{ "gen/": {{ layout: open, imports: {{ unrestricted: true }} }} }}"#
    );
    assert_eq!(
        said(&unread(GO, "", &below, &files)),
        ["scripts [scripts/imports] scripts/a.ts -"]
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

#[test]
fn names_only_the_ways_out_that_work_for_the_rules_at_hand() {
    let ways = |scripts: &str| ways_out(&unread(GO, "", scripts, &["scripts/a.ts"]));
    let allowlist = ways(IMPORTS);
    assert!(allowlist.contains("unrestricted: true"), "{allowlist}");
    assert!(!allowlist.contains("except"), "{allowlist}");
    // No pack reads a file under the rule, so there is no key to name for those it is meant for.
    assert!(allowlist.contains("it is meant for, and at"), "{allowlist}");
    let members = ways(r#"members: [{ message: m, subject: calls, match: ["f*"] }]"#);
    assert!(!members.contains("unrestricted"), "{members}");
    assert!(!members.contains("except"), "{members}");
    let surface = ways("surface: [{ message: m, forbid: true }]");
    assert!(
        surface.contains("`surface` can leave them out with `except`"),
        "{surface}"
    );
}

#[test]
fn a_way_out_names_the_endings_that_are_read_and_those_that_are_not() {
    let scopes = r#"[{ files: "", language: go }]"#;
    let files = ["scripts/a.go", "scripts/gen/b.ts"];
    let ways = ways_out(&unread(scopes, "", IMPORTS, &files));
    assert!(
        ways.contains("before the scope that covers them now"),
        "{ways}"
    );
    assert!(
        ways.contains(r#"`imports: { unrestricted: true }`: `"*.ts|**/*.ts"` at scripts."#),
        "{ways}"
    );
    assert!(
        ways.contains(r#"it is meant for, `"*.go|**/*.go"` at scripts, and at each key"#),
        "{ways}"
    );
    // Where no scope covers them there is none to come before.
    let uncovered = ways_out(&unread(GO, "", IMPORTS, &["scripts/a.ts"]));
    assert!(!uncovered.contains("before the scope"), "{uncovered}");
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
        ways.contains("at scripts/a, scripts/b, scripts/c and 2 more."),
        "{ways}"
    );
}

#[test]
fn explain_says_that_nobody_reads_the_file() {
    with_policy(GO, "", IMPORTS, |policy| {
        let unread = |file: &str| explain_file_use_case(policy, file).unread;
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
