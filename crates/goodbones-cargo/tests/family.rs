//! The family through `load_policy`: what loads, what is refused, and each rule's verdicts over
//! a workspace handed in through the port.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use goodbones_cargo::testing::CargoWorkspaceFake;
use goodbones_cargo::{
    CargoCrate, CargoDependency, CargoDependencyKind, CargoExtension, CargoWorkspace, CrateRoot,
    cargo_of, evaluate_manifests_use_case, explain_manifest_use_case,
};
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use goodbones_core::ports::Language;
use goodbones_core::testing::{
    FactExtractorFake, FileSystemFake, LanguageFake, ModuleResolverFake,
};

fn with_policy<T>(manifest: &str, then: impl FnOnce(Result<&LoadedPolicy<'_>, String>) -> T) -> T {
    let language =
        LanguageFake::typescript(FactExtractorFake::new(), ModuleResolverFake::default());
    let languages: [&dyn Language; 1] = [&language];
    let text =
        format!("resolve: {{ scopes: [{{ files: \"\", language: typescript }}] }}\n{manifest}");
    let read = parse_yaml(&text).unwrap();
    let fs = FileSystemFake::default();
    let loaded = load_policy(&LoadPolicyInput {
        repo_root: "/repo",
        config_path: "/repo/architecture.yaml",
        manifest: &read.value,
        locate: None,
        languages: &languages,
        file_system: &fs,
        extensions: &[&CargoExtension],
        uninstalled: &[],
        now: 0.0,
    });
    match loaded {
        Ok(policy) => then(Ok(&policy)),
        Err(error) => then(Err(error.to_string())),
    }
}

fn refusal(manifest: &str) -> String {
    with_policy(manifest, |loaded| loaded.err().expect("loaded"))
}

/// `rule file subject` of each violation.
fn verdicts_over(manifest: &str, workspace: CargoWorkspace, fs: &FileSystemFake) -> Vec<String> {
    with_policy(manifest, |loaded| {
        let policy = cargo_of(loaded.unwrap()).unwrap();
        evaluate_manifests_use_case(policy, &CargoWorkspaceFake(Some(workspace)), fs)
            .unwrap()
            .violations
            .into_iter()
            .map(|one| {
                format!(
                    "{} {} {}",
                    one.rule_name,
                    one.file,
                    one.subject.unwrap_or_default()
                )
                .trim_end()
                .to_owned()
            })
            .collect()
    })
}

fn verdicts(manifest: &str, crates: Vec<CargoCrate>) -> Vec<String> {
    let workspace = CargoWorkspace {
        crates,
        ..CargoWorkspace::default()
    };
    verdicts_over(manifest, workspace, &FileSystemFake::default())
}

fn krate(dir: &str, package: &str, dependencies: Vec<CargoDependency>) -> CargoCrate {
    CargoCrate {
        dir: dir.to_owned(),
        package: package.to_owned(),
        member: true,
        lints_workspace: true,
        dependencies,
        ..CargoCrate::default()
    }
}

fn external(package: &str) -> CargoDependency {
    CargoDependency {
        key: package.to_owned(),
        package: package.to_owned(),
        kind: CargoDependencyKind::Normal,
        workspace: false,
        features: Vec::new(),
        default_features: true,
        optional: false,
    }
}

fn member(package: &str) -> CargoDependency {
    CargoDependency {
        workspace: true,
        ..external(package)
    }
}

fn of_kind(kind: CargoDependencyKind, one: CargoDependency) -> CargoDependency {
    CargoDependency { kind, ..one }
}

const TIERS: &str = r#"
tree:
  "crates/{module}/":
    layout: open
    cargo:
      message: A module takes the kernel.
      workspace: [kernel]
      external: [serde]
    children:
      "domain/":
        layout: open
        cargo:
          package: "{module}-domain"
          workspace: ["{module}-types"]
          devExternal: [proptest]
      "app/":
        layout: open
        cargo: { message: An app takes tokio., reset: true, external: [tokio] }
"#;

#[test]
fn a_list_is_denied_by_default_and_inherited_until_reset() {
    let found = verdicts(
        TIERS,
        vec![
            krate(
                "crates/todos/domain",
                "todos-domain",
                vec![
                    member("kernel"),
                    external("serde"),
                    member("todos-types"),
                    member("user-types"),
                    external("kernel"),
                ],
            ),
            krate(
                "crates/todos/app",
                "todos-app",
                vec![external("tokio"), external("serde")],
            ),
            krate("crates/todos/domain/sub", "other", vec![]),
            krate("tools/gen", "gen", vec![external("anything")]),
        ],
    );
    assert_eq!(
        found,
        [
            "crates-module/domain/cargo crates/todos/domain/Cargo.toml user-types",
            "crates-module/domain/cargo crates/todos/domain/Cargo.toml kernel",
            "crates-module/app/cargo crates/todos/app/Cargo.toml serde",
            "crates-module/domain/cargo crates/todos/domain/sub/Cargo.toml other",
        ]
    );
}

#[test]
fn dev_lists_admit_dev_dependencies_only_and_build_dependencies_use_the_normal_ones() {
    use CargoDependencyKind::{Build, Dev};
    let found = verdicts(
        TIERS,
        vec![krate(
            "crates/a/domain",
            "a-domain",
            vec![
                of_kind(Dev, external("proptest")),
                of_kind(Dev, external("serde")),
                of_kind(Build, external("serde")),
                of_kind(Build, external("proptest")),
            ],
        )],
    );
    assert_eq!(
        found,
        ["crates-module/domain/cargo crates/a/domain/Cargo.toml proptest"]
    );
}

#[test]
fn a_crate_wrong_twice_about_one_dependency_is_one_violation_saying_both() {
    let messages = with_policy(
        r#"
tree:
  "crates/{module}/":
    layout: open
    cargo: { message: "No.", devExternal: [sha2], only: { sha2: { module: [auth] } } }
"#,
        |loaded| {
            let workspace = CargoWorkspace {
                crates: vec![krate("crates/todos", "todos", vec![external("sha2")])],
                ..CargoWorkspace::default()
            };
            evaluate_manifests_use_case(
                cargo_of(loaded.unwrap()).unwrap(),
                &CargoWorkspaceFake(Some(workspace)),
                &FileSystemFake::default(),
            )
            .unwrap()
            .violations
        },
    );
    assert_eq!(messages.len(), 1);
    assert_eq!(
        messages[0].message,
        "No. (`todos` takes `sha2`, which only module `auth` may, not `todos`; `todos` takes external crate `sha2` as a dependency)"
    );
    assert_eq!(
        messages[0].fingerprint(),
        "cargo|crates-module/cargo|crates/todos/Cargo.toml|sha2"
    );
}

#[test]
fn an_optional_dependency_comes_in_through_its_features_alone() {
    let policy = r#"
tree:
  "kernel/":
    layout: open
    cargo: { external: [cqrs], optional: { cqrs: [application] } }
"#;
    let taking = |optional: bool, features: &[(&str, &str)]| {
        let mut one = krate(
            "kernel",
            "kernel",
            vec![CargoDependency {
                optional,
                ..external("cqrs")
            }],
        );
        one.features = features
            .iter()
            .map(|(name, implied)| ((*name).to_owned(), vec![(*implied).to_owned()]))
            .collect();
        verdicts(policy, vec![one]).len()
    };
    assert_eq!(taking(true, &[("application", "dep:cqrs")]), 0);
    assert_eq!(
        taking(
            true,
            &[("application", "dep:cqrs"), ("other", "cqrs?/full")]
        ),
        0
    );
    assert_eq!(taking(false, &[("application", "dep:cqrs")]), 1);
    assert_eq!(taking(true, &[("default", "cqrs")]), 1);
    assert_eq!(taking(true, &[("default", "cqrs/full")]), 1);
    // With no `dep:cqrs` anywhere, Cargo makes it a feature of its own name.
    assert_eq!(taking(true, &[]), 1);
    assert_eq!(taking(true, &[("application", "cqrs")]), 1);
    assert_eq!(taking(true, &[("application", "cqrs/full")]), 1);
}

#[test]
fn a_forbidden_feature_is_found_beneath_a_node_whoever_governs_the_crate() {
    let policy = r#"
tree:
  "crates/":
    layout: open
    cargo:
      features: [{ dependency: kernel, forbid: [application], message: Off. }]
    children:
      "a/": { layout: open, cargo: { reset: true, workspace: [kernel] } }
"#;
    let mut kernel = krate("kernel", "kernel", vec![]);
    kernel.features = [("default".to_owned(), vec!["application".to_owned()])]
        .into_iter()
        .collect();
    let taking = |default_features: bool| {
        let taken = CargoDependency {
            default_features,
            ..member("kernel")
        };
        verdicts(
            policy,
            vec![
                kernel.clone(),
                krate("crates/a", "a", vec![taken]),
                // Only `features` stands above this one, which is no allowlist.
                krate("crates/b", "b", vec![external("anything")]),
            ],
        )
    };
    assert_eq!(
        taking(true),
        ["crates/cargo-features-0 crates/a/Cargo.toml kernel/application"]
    );
    assert_eq!(taking(false), Vec::<String>::new());
}

const CHECKS: &str = r#"
cargo:
  checks:
    declared: { message: d }
    members: { message: m, within: ["crates/**"], withinNot: ["crates/old/**"] }
    noRenames: { message: r }
    lints: { message: l }
    workspaceForbidsUnsafe: { message: w }
    forbidUnsafe: { message: f }
tree:
  "crates/a/": { layout: open, cargo: { workspace: ["*"] } }
"#;

#[test]
fn each_check_names_the_file_that_breaks_it() {
    let root = |file: &str, forbids_unsafe| CrateRoot {
        file: file.to_owned(),
        forbids_unsafe,
    };
    let clean = || CargoWorkspace {
        crates: vec![CargoCrate {
            roots: vec![root("crates/a/src/lib.rs", Some(true))],
            ..krate("crates/a", "a", vec![])
        }],
        unsafe_code: Some("forbid".to_owned()),
        unread: Vec::new(),
    };
    let files = [
        "Cargo.toml",
        "crates/a/Cargo.toml",
        "crates/old/x/Cargo.toml",
        "crates/node_modules/x/Cargo.toml",
        "crates/out/CACHEDIR.TAG",
        "crates/out/package/x/Cargo.toml",
        "vendor/x/Cargo.toml",
    ];
    let fs = FileSystemFake::new(files, &[]);
    assert_eq!(verdicts_over(CHECKS, clean(), &fs), Vec::<String>::new());

    let mut broken = clean();
    broken.unsafe_code = Some("deny".to_owned());
    broken.crates[0].lints_workspace = false;
    broken.crates[0].roots[0].forbids_unsafe = Some(false);
    broken.crates[0].dependencies.push(CargoDependency {
        key: "other".to_owned(),
        ..member("b")
    });
    broken.crates[0]
        .roots
        .push(root("crates/a/tests/broken.rs", None));
    broken.crates[0].roots.push(root("../far/main.rs", None));
    broken.crates.push(krate("crates/b", "b", vec![]));
    // A crate outside the workspace is nobody's to judge.
    broken.crates.push(CargoCrate {
        member: false,
        lints_workspace: false,
        ..krate("vendor/x", "x", vec![external("anything")])
    });
    let fs = fs.with("crates/target/Cargo.toml", "");
    assert_eq!(
        verdicts_over(CHECKS, broken, &fs),
        [
            "cargo/declared crates/b/Cargo.toml",
            "cargo/noRenames crates/a/Cargo.toml b",
            "cargo/lints crates/a/Cargo.toml",
            "cargo/workspaceForbidsUnsafe Cargo.toml",
            "cargo/forbidUnsafe crates/a/src/lib.rs",
            "cargo/forbidUnsafe crates/a/tests/broken.rs",
            "cargo/forbidUnsafe crates/a/Cargo.toml ../far/main.rs",
            "cargo/members crates/target/Cargo.toml",
        ]
    );
}

const SLACK: &str = r#"
defs:
  narrow: { external: [http] }
cargo: { slack: { message: "Delete it.", ceiling: CEILING } }
tree:
  "crates/{module}/":
    layout: open
    children:
      "domain/":
        layout: open
        cargo: { use: narrow, workspace: [kernel], devWorkspace: [kernel, support] }
      "app/":
        layout: open
        cargo: { use: narrow, only: { http: { module: [auth, billing] } } }
      "empty/": { layout: open, cargo: { external: [unused] } }
"#;

#[test]
fn a_grant_nobody_uses_is_named_with_where_it_was_written() {
    use CargoDependencyKind::Dev;
    let details = |ceiling: &str, crates: Vec<CargoCrate>| {
        with_policy(&SLACK.replace("CEILING", ceiling), |loaded| {
            let policy = cargo_of(loaded.unwrap()).unwrap();
            let workspace = CargoWorkspace {
                crates,
                ..CargoWorkspace::default()
            };
            evaluate_manifests_use_case(
                policy,
                &CargoWorkspaceFake(Some(workspace)),
                &FileSystemFake::default(),
            )
            .unwrap()
            .violations
            .into_iter()
            .map(|one| {
                assert_eq!(one.file, "architecture.yaml");
                one.message
            })
            .collect::<Vec<String>>()
        })
    };
    let slack = |ceiling: &str, http: bool| {
        // Already granted by `workspace`, the dev-dependency is no use of the dev grant.
        let domain = vec![of_kind(Dev, member("kernel"))];
        let app = if http { vec![external("http")] } else { vec![] };
        details(
            ceiling,
            vec![
                krate("crates/auth/domain", "auth-domain", domain),
                krate("crates/auth/app", "auth-app", app),
                krate("crates/auth/empty", "auth-empty", vec![]),
            ],
        )
    };
    assert_eq!(
        slack("0", true),
        [
            "Delete it. (crates-module/domain: devWorkspace \"kernel\", which no crate uses)",
            "Delete it. (crates-module/domain: devWorkspace \"support\", which no crate uses)",
            "Delete it. (crates-module/app: only \"http\" under module \"billing\", which no crate uses)",
        ]
    );
    // Used at neither node that shares it, the fragment's entry is slack once.
    assert_eq!(
        slack("0", false)[0],
        "Delete it. (narrow: external \"http\" (via use, at 2 nodes), which no crate uses)"
    );
    assert_eq!(slack("3", true), Vec::<String>::new());
    assert_eq!(slack("2", true).len(), 3);
}

#[test]
fn a_rule_that_cannot_fire_is_refused_at_load() {
    let node = |cargo: &str| format!("tree:\n  \"crates/\": {{ layout: open, cargo: {cargo} }}\n");
    let vacuous = |manifest: &str, rule: &str| {
        let message = refusal(manifest);
        assert!(
            message.contains("they enforce nothing") && message.contains(rule),
            "{message}"
        );
    };
    vacuous(
        &node(r#"{ workspace: ["*"], external: ["*"] }"#),
        "crates/cargo",
    );
    vacuous(
        &node("{ features: [{ dependency: kernel, forbid: [] }] }"),
        "crates/cargo-features-0",
    );
    vacuous(
        &format!(
            "cargo: {{ slack: {{ message: x, ceiling: 1 }} }}\n{}",
            node("{ external: [serde] }")
        ),
        "cargo/slack",
    );
    vacuous(
        "cargo: { checks: { members: { message: x, within: [\"a/**\"], withinNot: [\"a/**\"] } } }\ntree: {}\n",
        "cargo/members",
    );
    vacuous(
        "cargo: { checks: { declared: { message: x } } }\ntree:\n  \"**/\": { layout: open, cargo: { external: [] } }\n",
        "cargo/declared",
    );
    // One list open, or both with a name to hold, still enforces something.
    for cargo in [
        r#"{ workspace: ["*"] }"#,
        r#"{ workspace: ["*"], external: ["*"], package: app }"#,
        "{}",
    ] {
        with_policy(&node(cargo), |loaded| assert!(loaded.is_ok(), "{cargo}"));
    }
}

#[test]
fn what_reads_as_a_rule_and_is_none_is_refused_where_it_is_written() {
    let node = |cargo: &str| {
        format!("tree:\n  \"crates/{{module}}/\": {{ layout: open, cargo: {cargo} }}\n")
    };
    for (manifest, expected) in [
        (
            "tree:\n  \"crates/\":\n    layout: open\n    children:\n      lib.rs: { cargo: {} }\n"
                .to_owned(),
            "children[\"lib.rs\"].cargo: `cargo` is about the crates in a folder",
        ),
        (
            node("{ external: [x], only: { x: { tier: [a] } } }"),
            "cargo.only.x.tier: `{tier}` is not a capture",
        ),
        (
            node("{ external: [x], only: { x: {} } }"),
            "cargo.only.x: `only` names no capture",
        ),
        (
            node("{ external: [x], optional: { y: [f] } }"),
            "cargo.optional.y: no list grants `y`",
        ),
        (
            node("{ workspace: [\"{tier}-x\"] }"),
            "cargo.workspace[0]: ",
        ),
        (
            node("{ externals: [x] }"),
            "cargo.externals: Unexpected key",
        ),
        (
            "cargo: { checks: { lint: { message: x } } }\ntree: {}\n".to_owned(),
            "cargo.checks.lint: Unexpected key",
        ),
    ] {
        let message = refusal(&manifest);
        assert!(message.contains(expected), "{message}\nlacks {expected}");
    }
}

#[test]
fn a_workspace_that_cannot_be_read_whole_is_not_judged() {
    with_policy(TIERS, |loaded| {
        let policy = cargo_of(loaded.unwrap()).unwrap();
        let fs = FileSystemFake::default();
        let absent = evaluate_manifests_use_case(policy, &CargoWorkspaceFake(None), &fs);
        assert!(absent.unwrap_err().to_string().contains("no `Cargo.toml`"));
        let partly = CargoWorkspace {
            unread: vec![(
                "crates/a/Cargo.toml".to_owned(),
                "does not parse".to_owned(),
            )],
            ..CargoWorkspace::default()
        };
        let partly = evaluate_manifests_use_case(policy, &CargoWorkspaceFake(Some(partly)), &fs);
        assert!(
            partly
                .unwrap_err()
                .to_string()
                .contains("  crates/a/Cargo.toml: does not parse")
        );
    });
    // Without the family's keys no workspace is asked for.
    with_policy("tree: {}\n", |loaded| {
        let policy = cargo_of(loaded.unwrap()).unwrap();
        let none = CargoWorkspaceFake(None);
        let found = evaluate_manifests_use_case(policy, &none, &FileSystemFake::default());
        assert_eq!(found.unwrap().violations, Vec::new());
    });
}

#[test]
fn a_manifest_is_explained_with_its_captures_filled_in() {
    with_policy(TIERS, |loaded| {
        let policy = cargo_of(loaded.unwrap()).unwrap();
        let one = explain_manifest_use_case(policy, "crates/todos/domain/Cargo.toml").unwrap();
        assert_eq!(one.package, ["todos-domain"]);
        assert_eq!(
            one.takes,
            [
                (
                    "workspace",
                    vec!["kernel".to_owned(), "todos-types".to_owned()]
                ),
                ("external", vec!["serde".to_owned()]),
                ("devExternal", vec!["proptest".to_owned()]),
            ]
        );
        assert_eq!(
            explain_manifest_use_case(policy, "crates/todos/domain/src/lib.rs"),
            None
        );
        assert_eq!(explain_manifest_use_case(policy, "tools/Cargo.toml"), None);
    });
}

/// The `cargo.<check>` of a policy whose one node holds `crates/a`.
fn checking(check: &str) -> String {
    format!(
        "cargo: {{ checks: {{ {check} }} }}\ntree:\n  \"crates/a/\": {{ layout: open, cargo: {{}} }}\n"
    )
}

#[test]
fn within_selects_crate_folders_as_cargo_spells_them() {
    let files = [
        "Cargo.toml",
        "crates/Cargo.toml",
        "crates/b/Cargo.toml",
        "crates/b/nested/Cargo.toml",
        "xtask/Cargo.toml",
    ];
    let strays = |within: &str| {
        verdicts_over(
            &checking(&format!("members: {{ message: m, {within} }}")),
            CargoWorkspace::default(),
            &FileSystemFake::new(files, &[]),
        )
    };
    let direct = ["cargo/members crates/b/Cargo.toml"];
    assert_eq!(strays("within: [\"crates/*\"]"), direct);
    assert_eq!(strays("within: [\"./crates/*/\"]"), direct);
    assert_eq!(strays("within: crates/b"), direct);
    assert_eq!(
        strays("within: [\"crates/**\"], withinNot: [crates]"),
        [
            "cargo/members crates/b/Cargo.toml",
            "cargo/members crates/b/nested/Cargo.toml",
        ]
    );
    assert_eq!(
        strays("within: [\"xtask/**\"]"),
        ["cargo/members xtask/Cargo.toml"]
    );
}

#[test]
fn a_within_that_can_never_fire_is_refused_beside_one_that_can() {
    for (check, never) in [
        // The root manifest is the workspace itself, and never a stray.
        ("members", "[\"crates/*\", \".\"]"),
        // The walk never comes there.
        ("members", "[\"crates/*\", \"**/node_modules/*\"]"),
        (
            "members",
            "[\"crates/*\", \"old/**\"], withinNot: [\"old/**\"]",
        ),
        (
            "declared",
            "[\"crates/*\", \"old/*\"], withinNot: [\"old/**\"]",
        ),
        // Every crate there is governed already.
        ("declared", "[\"crates/a/*\"]"),
    ] {
        let message = refusal(&checking(&format!(
            "{check}: {{ message: m, within: {never} }}"
        )));
        assert!(
            message.contains("they enforce nothing") && message.contains(&format!("cargo/{check}")),
            "{never}: {message}"
        );
    }
    for (within, expected) in [
        (
            "within: [\"crates/*/Cargo.toml\"]",
            "cargo.checks.members.within: `crates/*/Cargo.toml` names a file",
        ),
        (
            "withinNot: [\"../x\"]",
            "cargo.checks.members.withinNot: `../x` lies outside the repository",
        ),
    ] {
        let message = refusal(&checking(&format!("members: {{ message: m, {within} }}")));
        assert!(message.contains(expected), "{message}\nlacks {expected}");
    }
    for within in ["crates/[a-c]?", "crates/**", "**"] {
        let policy = checking(&format!(
            "members: {{ message: m, within: [\"{within}\"] }}"
        ));
        with_policy(&policy, |loaded| assert!(loaded.is_ok(), "{within}"));
    }
}

#[test]
fn a_root_package_can_be_left_out_of_declared() {
    let found = |rest: &str| {
        verdicts(
            &checking(&format!("declared: {{ message: d{rest} }}")),
            vec![
                krate("", "root", vec![]),
                krate("crates/a", "a", vec![]),
                krate("crates/b", "b", vec![]),
            ],
        )
    };
    let b = "cargo/declared crates/b/Cargo.toml";
    assert_eq!(found(""), ["cargo/declared Cargo.toml", b]);
    assert_eq!(found(", withinNot: [\".\"]"), [b]);
    assert_eq!(found(", within: [\"crates/*\"]"), [b]);
}

#[test]
fn a_feature_forwarded_by_the_crates_own_features_is_forbidden_too() {
    let policy = r#"
tree:
  "crates/{module}/":
    layout: open
    cargo:
      features: [{ dependency: "ker*", forbid: [application] }]
"#;
    let mut kernel = krate("kernel", "kernel", vec![]);
    kernel.features = [("full".to_owned(), vec!["application".to_owned()])]
        .into_iter()
        .collect();
    let forwarding = |entry: &str| {
        let taken = CargoDependency {
            key: "core".to_owned(),
            ..member("kernel")
        };
        let mut one = krate("crates/a", "a", vec![taken]);
        one.features = [("wire".to_owned(), vec![entry.to_owned()])]
            .into_iter()
            .collect();
        verdicts(policy, vec![kernel.clone(), one]).len()
    };
    assert_eq!(forwarding("core/application"), 1);
    assert_eq!(forwarding("core?/application"), 1);
    assert_eq!(forwarding("core/full"), 1);
    assert_eq!(forwarding("core/other"), 0);
    // The key is what `[features]` names, not the package.
    assert_eq!(forwarding("kernel/application"), 0);
}

#[test]
fn every_crate_name_is_a_glob() {
    let policy = r#"
tree:
  "crates/{module}/":
    layout: open
    cargo:
      external: ["omni-*", serde]
      workspace: ["*"]
      only: { "omni-c*": { module: [auth] } }
      optional: { "ser*": [wire] }
      features: [{ dependency: "{module}-types", forbid: [full] }]
"#;
    let full = |package: &str| CargoDependency {
        features: vec!["full".to_owned()],
        ..member(package)
    };
    let found = verdicts(
        policy,
        vec![
            krate("crates/auth", "auth", vec![external("omni-cqrs")]),
            krate(
                "crates/todos",
                "todos",
                vec![
                    external("omni-cqrs"),
                    external("omni-ddd"),
                    external("serde"),
                    full("todos-types"),
                    full("auth-types"),
                ],
            ),
        ],
    );
    assert_eq!(
        found,
        [
            "crates-module/cargo crates/todos/Cargo.toml omni-cqrs",
            "crates-module/cargo crates/todos/Cargo.toml serde",
            "crates-module/cargo-features-0 crates/todos/Cargo.toml todos-types/full",
        ]
    );
    // A narrowing is met by a grant that can name what it names, glob or not.
    let narrowing = |grant: &str, narrowed: &str| {
        let policy = format!(
            "tree:\n  \"crates/\": {{ layout: open, cargo: {{ external: [\"{grant}\"], optional: {{ \"{narrowed}\": [f] }} }} }}\n"
        );
        with_policy(&policy, |loaded| loaded.is_ok())
    };
    assert!(narrowing("omni-cqrs", "omni-*"));
    assert!(narrowing("omni-*", "omni-cqrs"));
    assert!(!narrowing("omni-*", "sha2"));
    assert!(!narrowing("sha2", "omni-*"));
}

#[test]
fn default_features_left_on_are_the_default_feature() {
    let policy = r#"
tree:
  "crates/":
    layout: open
    cargo: { external: ["*"], features: [{ dependency: reqwest, forbid: [default] }] }
"#;
    let taking = |default_features: bool| {
        let taken = CargoDependency {
            default_features,
            ..external("reqwest")
        };
        verdicts(policy, vec![krate("crates/a", "a", vec![taken])])
    };
    assert_eq!(
        taking(true),
        ["crates/cargo-features-0 crates/a/Cargo.toml reqwest/default"]
    );
    assert_eq!(taking(false), Vec::<String>::new());
}

#[test]
fn what_narrows_a_grant_adds_to_the_ancestors() {
    let policy = r#"
tree:
  "crates/{module}/":
    layout: open
    cargo:
      external: [sha2, serde]
      only: { sha2: { module: [auth] } }
      optional: { serde: [wire] }
    children:
      "domain/":
        layout: open
        cargo: { only: { sha2: { module: [billing] } }, optional: { serde: [store] } }
"#;
    let judged = |module: &str| {
        let serde = CargoDependency {
            optional: true,
            ..external("serde")
        };
        let mut one = krate(
            &format!("crates/{module}/domain"),
            module,
            vec![external("sha2"), serde],
        );
        one.features = [
            ("wire".to_owned(), vec!["dep:serde".to_owned()]),
            ("store".to_owned(), vec!["dep:serde".to_owned()]),
        ]
        .into_iter()
        .collect();
        verdicts(policy, vec![one])
    };
    assert_eq!(judged("auth"), Vec::<String>::new());
    assert_eq!(judged("billing"), Vec::<String>::new());
    assert_eq!(
        judged("todos"),
        ["crates-module/domain/cargo crates/todos/domain/Cargo.toml sha2"]
    );
}

#[test]
fn a_node_stating_an_empty_cargo_grants_nothing() {
    for cargo in ["{}", "{ features: [] }"] {
        let policy = format!("tree:\n  \"crates/a/\": {{ layout: open, cargo: {cargo} }}\n");
        assert_eq!(
            verdicts(&policy, vec![krate("crates/a", "a", vec![external("x")])]),
            ["crates-a/cargo crates/a/Cargo.toml x"],
            "{cargo}"
        );
    }
}

#[test]
fn slack_tells_two_nodes_of_one_name_apart() {
    let policy = r#"
cargo: { slack: { message: "Delete it." } }
tree:
  "crates/a/": { layout: open, cargo: { external: [x, y] } }
  "crates-a/": { layout: open, cargo: { external: [x, y] } }
"#;
    assert_eq!(
        verdicts(
            policy,
            vec![
                krate("crates/a", "a", vec![external("x")]),
                krate("crates-a", "b", vec![external("y")]),
            ]
        ),
        [
            "cargo/slack architecture.yaml crates-a (\"crates/a/\"): external \"y\"",
            "cargo/slack architecture.yaml crates-a (\"crates-a/\"): external \"x\"",
        ]
    );
}

#[test]
fn the_root_manifest_is_named_as_the_workspace_names_it() {
    let policy = |manifest: &str| {
        format!(
            "cargo: {{ manifest: {manifest}, checks: {{ members: {{ message: m }}, workspaceForbidsUnsafe: {{ message: w }} }} }}\ntree: {{}}\n"
        )
    };
    let fs = FileSystemFake::new(["Cargo.toml"], &[]);
    assert_eq!(
        verdicts_over(&policy("./Cargo.toml"), CargoWorkspace::default(), &fs),
        ["cargo/workspaceForbidsUnsafe Cargo.toml"]
    );
    assert!(
        refusal(&policy("../Cargo.toml")).contains("cargo.manifest: `../Cargo.toml` lies outside")
    );
}

#[test]
fn a_node_at_the_root_governs_the_root_package() {
    let root = || krate("", "app", vec![external("x")]);
    let judged = |tree: &str, crates: Vec<CargoCrate>| {
        verdicts(
            &format!("cargo: {{ checks: {{ declared: {{ message: d }} }} }}\ntree:\n{tree}"),
            crates,
        )
    };
    // The crate beneath has no node of its own, and the root's is not one for it.
    assert_eq!(
        judged(
            "  \"./\": { layout: open, cargo: { external: [y] } }\n",
            vec![root(), krate("crates/a", "a", vec![external("x")])],
        ),
        ["cargo/declared crates/a/Cargo.toml", "./cargo Cargo.toml x",]
    );
    // However a key spells it, and through it to the folders beneath.
    for tree in [
        "  \"./crates/a/\": { layout: open, cargo: {} }\n  \"./\": { layout: open, cargo: {} }\n",
        "  \"./\": { layout: open, cargo: {}, children: { \"crates/a/\": { layout: open, cargo: {} } } }\n",
        "  \"./ | ./crates/a/\": { layout: open, cargo: {} }\n",
        "  \"crates/./a/ | ./\": { layout: open, cargo: {} }\n",
    ] {
        let found = judged(
            tree,
            vec![root(), krate("crates/a", "a", vec![external("x")])],
        );
        let files: Vec<&str> = found
            .iter()
            .filter_map(|one| one.split(' ').nth(1))
            .collect();
        assert_eq!(files, ["Cargo.toml", "crates/a/Cargo.toml"], "{tree}");
    }
}

#[test]
fn a_forbidden_feature_is_a_glob() {
    let policy = |forbid: &str| {
        format!(
            "tree:\n  \"crates/{{module}}/\": {{ layout: open, cargo: {{ features: [{{ dependency: kernel, forbid: [{forbid}] }}] }} }}\n"
        )
    };
    let mut kernel = krate("kernel", "kernel", vec![]);
    kernel.features = [(
        "default".to_owned(),
        vec![
            "app-http".to_owned(),
            "dep:app-x".to_owned(),
            "app-y/z".to_owned(),
        ],
    )]
    .into_iter()
    .collect();
    let found = |forbid: &str| {
        let taken = CargoDependency {
            features: vec!["app-cli".to_owned(), "a-only".to_owned()],
            ..member("kernel")
        };
        verdicts(
            &policy(forbid),
            vec![kernel.clone(), krate("crates/a", "a", vec![taken])],
        )
    };
    let named = |feature: &str| {
        format!("crates-module/cargo-features-0 crates/a/Cargo.toml kernel/{feature}")
    };
    assert_eq!(found("\"app-*\""), [named("app-cli"), named("app-http")]);
    assert_eq!(found("\"{module}-only\""), [named("a-only")]);
    assert_eq!(found("app"), Vec::<String>::new());
    // What names no feature can refuse none, beside an entry that can or alone.
    for forbid in ["\"dep:x\"", "app, \"x/y\""] {
        let message = refusal(&policy(forbid));
        assert!(
            message.contains("crates-module/cargo-features-0"),
            "{message}"
        );
    }
}

#[test]
fn two_stars_in_a_within_are_no_folder_or_any_number() {
    let files = [
        "crates/tests/Cargo.toml",
        "crates/a/tests/Cargo.toml",
        "crates/a/b/tests/Cargo.toml",
        "crates/mytests/Cargo.toml",
        "fixtures/Cargo.toml",
    ];
    let strays = |within: &str| {
        verdicts_over(
            &checking(&format!("members: {{ message: m, {within} }}")),
            CargoWorkspace::default(),
            &FileSystemFake::new(files, &[]),
        )
        .into_iter()
        .map(|one| one.replace("cargo/members ", "").replace("/Cargo.toml", ""))
        .collect::<Vec<String>>()
    };
    let tests = ["crates/a/b/tests", "crates/a/tests", "crates/tests"];
    assert_eq!(strays("within: [\"crates/**/tests\"]"), tests);
    assert_eq!(strays("within: [\"**/**/tests\"]"), tests);
    assert_eq!(strays("within: [\"crates/**/**/tests/**\"]"), tests);
    assert_eq!(
        strays("withinNot: [\"crates/**/tests\", \"**/fixtures/**\"]"),
        ["crates/mytests"]
    );
}

#[test]
fn a_message_beside_features_makes_no_allowlist() {
    let policy = |cargo: &str| {
        format!(
            "tree:\n  \"crates/\":\n    layout: open\n    cargo: {{ external: [x] }}\n    children:\n      \"a/\": {{ layout: open, cargo: {cargo} }}\n"
        )
    };
    let judged = |cargo: &str, package: &str| {
        verdicts(
            &policy(cargo),
            vec![krate("crates/a", "a", vec![external(package)])],
        )
    };
    let features = "{ message: No., features: [{ dependency: x, forbid: [full] }] }";
    assert_eq!(judged(features, "x"), Vec::<String>::new());
    assert_eq!(
        judged(features, "y"),
        ["crates/cargo crates/a/Cargo.toml y"]
    );
    // Alone, it is a node that grants nothing of its own.
    assert_eq!(
        judged("{ message: No. }", "y"),
        ["crates/a/cargo crates/a/Cargo.toml y"]
    );
}

#[test]
fn a_feature_that_names_the_dependencys_own_feature_is_judged_by_that() {
    let judged = |allowed: &str, features: &[(&str, &[&str])]| {
        let mut one = krate(
            "kernel",
            "kernel",
            vec![CargoDependency {
                optional: true,
                ..external("serde")
            }],
        );
        one.features = features
            .iter()
            .map(|(name, implied)| {
                (
                    (*name).to_owned(),
                    implied.iter().map(|one| (*one).to_owned()).collect(),
                )
            })
            .collect();
        let policy = format!(
            "tree:\n  \"kernel/\": {{ layout: open, cargo: {{ external: [serde], optional: {{ serde: [{allowed}] }} }} }}\n"
        );
        verdicts(&policy, vec![one]).len()
    };
    // The ordinary layout: an implicit feature, and one that implies it.
    assert_eq!(judged("serde", &[("full", &["serde"])]), 0);
    assert_eq!(judged("serde", &[("full", &["serde/derive"])]), 0);
    let written: (&str, &[&str]) = ("serde", &["dep:serde", "serde/derive"]);
    assert_eq!(judged("serde", &[("full", &["serde"]), written]), 0);
    assert_eq!(judged("serde", &[("full", &["serde/derive"]), written]), 0);
    assert_eq!(judged("serde", &[("full", &["dep:serde"])]), 1);
    assert_eq!(judged("wire", &[("full", &["serde"]), written]), 1);
    // With no feature of its name, `serde/derive` is what brings it in.
    let wire: (&str, &[&str]) = ("wire", &["dep:serde"]);
    assert_eq!(judged("wire", &[wire, ("full", &["wire"])]), 0);
    assert_eq!(judged("wire", &[wire, ("full", &["serde/derive"])]), 1);
    assert_eq!(judged("\"wi*\"", &[wire]), 0);
}

#[test]
fn the_workspaces_own_output_is_skipped_by_name() {
    let files = [
        "target/package/x/Cargo.toml",
        "crates/target/Cargo.toml",
        "ws/target/package/x/Cargo.toml",
    ];
    let strays = |manifest: &str, within: &str| {
        let policy = format!(
            "cargo: {{ manifest: {manifest}, checks: {{ members: {{ message: m, within: [\"{within}\"] }} }} }}\ntree: {{}}\n"
        );
        with_policy(&policy, |loaded| loaded.map(|_| ()))?;
        Ok::<_, String>(verdicts_over(
            &policy,
            CargoWorkspace::default(),
            &FileSystemFake::new(files, &[]),
        ))
    };
    assert_eq!(
        strays("Cargo.toml", "**").unwrap(),
        [
            "cargo/members crates/target/Cargo.toml",
            "cargo/members ws/target/package/x/Cargo.toml",
        ]
    );
    assert_eq!(
        strays("ws/Cargo.toml", "**").unwrap(),
        [
            "cargo/members crates/target/Cargo.toml",
            "cargo/members target/package/x/Cargo.toml",
        ]
    );
    assert!(
        strays("Cargo.toml", "target/**")
            .unwrap_err()
            .contains("cargo/members")
    );
}

#[test]
fn entries_that_share_an_id_are_one_rule_with_one_message() {
    let policy = |second: &str| {
        format!(
            r#"
tree:
  "crates/":
    layout: open
    cargo:
      external: ["*"]
      features:
        - {{ id: no-tls, message: No TLS., dependency: reqwest, forbid: [default] }}
        - {{ id: no-tls, message: {second}, dependency: reqwest, forbid: [default, rustls] }}
"#
        )
    };
    let taking = || vec![krate("crates/a", "a", vec![external("reqwest")])];
    assert_eq!(
        verdicts(&policy("No TLS."), taking()),
        ["no-tls crates/a/Cargo.toml reqwest/default"]
    );
    let said = refusal(&policy("Nor this."));
    assert!(
        said.contains("cargo.features[1]: the other") && said.contains("cargo.features[0]: the id"),
        "{said}"
    );
}

fn asking(dir: &str, names: &[&str]) -> CargoCrate {
    CargoCrate {
        target_predicates: names.iter().map(|one| (*one).to_owned()).collect(),
        ..krate(dir, "zz", vec![external("serde")])
    }
}

const TARGETS: &str = r#"
tree:
  "crates/":
    layout: open
    cargo:
      cfg:
        - { id: one-host, message: Ask the runtime., forbid: ["target_*", windows], except: crates/worker }
        - { message: Nor here., forbid: [unix], except: ["crates/a/**", "crates/{b,c}"] }
"#;

#[test]
fn a_target_table_may_not_ask_for_what_is_forbidden() {
    let policy = TARGETS.replace(", \"crates/{b,c}\"", "");
    let found = verdicts(
        &policy,
        vec![
            asking("crates/a", &["target_os", "unix", "feature"]),
            asking("crates/a/b", &["unix"]),
            asking("crates/ab", &["unix", "windows"]),
            asking("crates/worker", &["target_os", "unix"]),
            asking("crates/worker/x", &["target_os"]),
            asking("crates/workers", &["target_arch", "target_os"]),
            asking("xtask", &["target_os"]),
            CargoCrate {
                member: false,
                ..asking("crates/vendored", &["target_os"])
            },
        ],
    );
    assert_eq!(
        found,
        [
            "one-host crates/a/Cargo.toml cfg(target_os)",
            "one-host crates/ab/Cargo.toml cfg(windows)",
            "crates/cargo-cfg-1 crates/ab/Cargo.toml cfg(unix)",
            "crates/cargo-cfg-1 crates/worker/Cargo.toml cfg(unix)",
            "one-host crates/workers/Cargo.toml cfg(target_arch)",
            "one-host crates/workers/Cargo.toml cfg(target_os)",
        ]
    );
    with_policy(&policy, |loaded| {
        let policy = cargo_of(loaded.unwrap()).unwrap();
        let said = |file: &str| explain_manifest_use_case(policy, file).unwrap();
        assert_eq!(
            said("crates/a/Cargo.toml").conditions,
            ["no `[target.'cfg(…)']` table that asks for target_*, windows"]
        );
        assert_eq!(
            said("crates/worker/Cargo.toml").rules,
            [("crates/cargo-cfg-1".to_owned(), "Nor here.".to_owned())]
        );
        assert!(explain_manifest_use_case(policy, "xtask/Cargo.toml").is_none());
    });
}

fn built_for(dir: &str, triples: &[&str]) -> CargoCrate {
    CargoCrate {
        target_triples: triples.iter().map(|one| (*one).to_owned()).collect(),
        ..asking(dir, &["target_os"])
    }
}

#[test]
fn a_target_table_may_not_be_for_a_triple() {
    let policy = |entry: &str| {
        format!(
            "tree:\n  \"crates/\":\n    layout: open\n    \
             cargo: {{ cfg: [{{ id: one-host, message: No., {entry} }}] }}\n"
        )
    };
    let crates = || {
        vec![
            built_for("crates/a", &["wasm32-unknown-unknown", "mine.json"]),
            built_for("crates/b", &[]),
            built_for("crates/worker", &["mine"]),
            built_for("xtask", &["mine"]),
            CargoCrate {
                member: false,
                ..built_for("crates/vendored", &["mine"])
            },
        ]
    };
    let (of_cfgs, of_triples) = (
        [
            "one-host crates/a/Cargo.toml cfg(target_os)",
            "one-host crates/b/Cargo.toml cfg(target_os)",
        ],
        [
            "one-host crates/a/Cargo.toml target.wasm32-unknown-unknown",
            "one-host crates/a/Cargo.toml target.mine.json",
        ],
    );
    let both = [of_cfgs[0], of_triples[0], of_triples[1], of_cfgs[1]];
    let of_cfg = "no `[target.'cfg(…)']` table that asks for target_*";
    let of_triple = "no `[target.<triple>]` table, whichever the triple";
    let cases: [(&str, &[&str], &[&str]); 4] = [
        ("triples: true", &of_triples, &[of_triple]),
        ("forbid: [target_*]", &of_cfgs, &[of_cfg]),
        ("forbid: [target_*], triples: false", &of_cfgs, &[of_cfg]),
        (
            "forbid: [target_*], triples: true",
            &both,
            &[of_cfg, of_triple],
        ),
    ];
    for (entry, found, explained) in cases {
        let policy = policy(&format!("{entry}, except: crates/worker"));
        assert_eq!(verdicts(&policy, crates()), found, "{entry}");
        with_policy(&policy, |loaded| {
            let policy = cargo_of(loaded.unwrap()).unwrap();
            let said = explain_manifest_use_case(policy, "crates/a/Cargo.toml").unwrap();
            assert_eq!(said.conditions, explained, "{entry}");
            assert!(explain_manifest_use_case(policy, "crates/worker/Cargo.toml").is_none());
        });
    }
}

#[test]
fn a_cfg_entry_leaves_the_allowlist_above_it_and_takes_captures() {
    let policy = r#"
tree:
  "crates/{m}/":
    layout: open
    cargo: { message: None., external: [] }
    children:
      "{tier}/":
        layout: open
        cargo:
          cfg: [{ message: No., forbid: ["{tier}_x"], except: "crates/{m}/{m}" }]
"#;
    let found = verdicts(
        policy,
        vec![
            asking("crates/a/b", &["b_x", "a_x"]),
            asking("crates/a/a", &["a_x"]),
        ],
    );
    assert_eq!(
        found,
        [
            "crates-m/cargo crates/a/b/Cargo.toml serde",
            "crates-m/cargo crates/a/a/Cargo.toml serde",
            "crates-m/{tier}/cargo-cfg-0 crates/a/b/Cargo.toml cfg(b_x)",
        ]
    );
}

#[test]
fn a_cfg_entry_that_can_never_report_is_refused() {
    let said = |entry: &str| {
        refusal(&format!(
            "tree:\n  \"crates/\":\n    layout: open\n    cargo: {{ cfg: [{entry}] }}\n"
        ))
    };
    for (entry, why) in [
        ("{ message: No., forbid: [] }", "crates/cargo-cfg-0"),
        (
            "{ message: No., forbid: [unix, \"a b\"] }",
            "cfg[0].forbid[1]",
        ),
        (
            "{ message: No., forbid: [unix], except: crates }",
            "crates/cargo-cfg-0",
        ),
        (
            "{ message: No., forbid: [unix], except: \"crates/**\" }",
            "crates/cargo-cfg-0",
        ),
        (
            "{ message: No., forbid: [unix], except: \"\" }",
            "names no path",
        ),
        (
            "{ message: No., forbid: [unix], except: crates/a/Cargo.toml }",
            "names a file",
        ),
        (
            "{ message: No., forbid: [unix], except: \"{x}\" }",
            "cargo.cfg[0].except",
        ),
        ("{ forbid: [unix] }", "message"),
        ("{ message: No. }", "cargo.cfg[0]: this forbids nothing"),
        (
            "{ message: No., triples: false }",
            "cargo.cfg[0]: this forbids nothing",
        ),
        (
            "{ message: No., forbid: [], triples: true }",
            "cfg[0].forbid: this names no predicate",
        ),
        (
            "{ message: No., triples: true, except: crates }",
            "crates/cargo-cfg-0",
        ),
        ("{ message: No., triples: [mine] }", "cfg[0].triples"),
    ] {
        let found = said(entry);
        assert!(found.contains(why), "{entry}: {found}");
    }
    assert!(refusal(TARGETS).contains("brace that is no {capture}"));
}

#[test]
fn an_except_is_about_folders_of_crates() {
    let dirs = ["crates/a", "crates/a/b", "crates/a.old", "crates/ab"];
    let held = |except: &str| -> Vec<String> {
        let policy = format!(
            "tree:\n  \"crates/\":\n    layout: open\n    \
             cargo: {{ cfg: [{{ message: No., forbid: [unix], except: \"{except}\" }}] }}\n"
        );
        let crates = dirs.iter().map(|dir| asking(dir, &["unix"])).collect();
        let name = |one: &String| one.split('/').skip(2).collect::<Vec<_>>().join("/");
        verdicts(&policy, crates)
            .iter()
            .map(name)
            .map(|one| one.replace("/Cargo.toml cfg(unix)", ""))
            .collect()
    };
    for except in ["crates/a", "crates/a/", "crates/a/**"] {
        assert_eq!(held(except), ["a.old", "ab"], "{except}");
    }
    assert_eq!(held("crates/a/*"), ["a", "a.old", "ab"]);
    assert_eq!(held("crates/a.old"), ["a", "a/b", "ab"]);
    assert!(held("crates/a*").is_empty());
}

#[test]
fn a_triple_among_the_predicates_is_refused_with_the_key_that_takes_it() {
    let said = |forbid: &str, more: &str| {
        refusal(&format!(
            "tree:\n  \"crates/\":\n    layout: open\n    \
             cargo: {{ cfg: [{{ message: No., forbid: [unix, '{forbid}']{more} }}] }}\n"
        ))
    };
    for triple in [
        "wasm32-unknown-unknown",
        "wasm32-wasip1",
        "wasm32-*",
        "*-apple-darwin",
        "x86_64-pc-windows-msvc",
        "thumbv8m.main-none-eabi",
        "mine.json",
    ] {
        let found = said(triple, "");
        assert!(found.contains("cargo.cfg[0].forbid[1]"), "{found}");
        assert!(found.contains("Write `triples: true`"), "{found}");
        assert!(!found.contains("Write `wasm32_"), "{found}");
        let found = said(triple, ", triples: true");
        assert!(found.contains("Leave it out: `triples: true`"), "{found}");
    }
    for (predicate, write) in [
        ("target-has-atomic", "Write `target_has_atomic`."),
        ("debug-assertions", "Write `debug_assertions`."),
    ] {
        let found = said(predicate, "");
        assert!(found.contains(write), "{found}");
        assert!(!found.contains("triples"), "{found}");
    }
}

#[test]
fn a_predicate_that_cargo_has_no_such_name_for_is_refused_with_the_form_to_write() {
    let entry = |forbid: &str| {
        format!(
            "tree:\n  \"crates/{{m}}/\":\n    layout: open\n    \
             cargo: {{ cfg: [{{ message: No., forbid: ['{forbid}'] }}] }}\n"
        )
    };
    for (forbid, write) in [
        ("target-os", "Write `target_os`."),
        ("target.os", "Write `target_os`."),
        ("cfg(windows)", "Write `windows`."),
        ("cfg(not(windows))", "Write `windows`."),
        ("target_os = \"linux\"", "Write `target_os`."),
        ("r#unix", "Write `unix`."),
        ("*-*", "Write `*_*`."),
        ("9x", "around it."),
        ("é", "around it."),
        ("[-.]x", "around it."),
        ("[0-9]*", "around it."),
        ("target[-.]os", "around it."),
        ("[^a-zA-Z_]x", "around it."),
        ("[!0-9]x", "write `[^0-9]x`."),
        ("[!a-z]*", "write `[^a-z]*`."),
        ("target-[ao]s", "Write `target_[ao]s`."),
        ("", "around it."),
        ("**/unix", "Write `unix`."),
        ("unix/**", "Write `unix`."),
        ("**/target-os", "none has one."),
    ] {
        let found = refusal(&entry(forbid));
        assert!(
            found.contains("cargo.cfg[0].forbid[0]"),
            "{forbid}: {found}"
        );
        assert!(found.contains(write), "{forbid}: {found}");
        let has_a_hint = |text: &str| text.to_lowercase().contains("write `");
        assert_eq!(has_a_hint(&found), has_a_hint(write), "{found}");
    }
    for live in [
        "target[-_]os",
        "[^a-z]*",
        "[.a]x",
        "**",
        "?_x",
        "{m}_x",
        "_",
        "[a-c]b",
        "true",
    ] {
        with_policy(&entry(live), |loaded| {
            assert!(loaded.is_ok(), "{live}: {:?}", loaded.err());
        });
    }
}
