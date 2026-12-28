//! `load_policy`, ported from `packages/core/src/load/policy.test.ts`, with ADR 3's kind
//! refusal and the extension seam's capability view beside it.
#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

mod support;

use std::any::Any;

use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::facts::{
    BindingKind, DeclarationKind, MemberSite, MemberSubject, SourceFacts,
};
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::lower::PlacedNode;
use goodbones_core::modules::manifest::domain::manifest::{
    Describe, ManifestExtension, UninstalledExtension,
};
use goodbones_core::modules::manifest::domain::schema::{Field, Schema, optional};
use goodbones_core::modules::manifest::infrastructure::yaml::parse_yaml;
use goodbones_core::modules::policy::load::{
    ExtensionContext, KindRefusal, LoadPolicyInput, LoadedExtension, LoadedPolicy, PolicyExtension,
    load_policy,
};
use goodbones_core::ports::{ExportFix, FactExtractor, Language, ModuleResolver};
use goodbones_core::testing::{FactExtractorFake, FileSystemFake};
use support::TableLanguage;

const PORT_SOURCE: &str = "type Repo interface { FindOne() }";

/// A language that does not exist, answering from tables: if this loads, a second real pack
/// needs no change in the loader.
fn go(extractor: FactExtractorFake) -> TableLanguage {
    TableLanguage {
        id: "go".to_owned(),
        extensions: vec![".go".to_owned()],
        emitted: Vec::new(),
        markers: vec!["go.mod".to_owned()],
        roots: Vec::new(),
        fixes: Vec::new(),
        bindings: vec![BindingKind::Named, BindingKind::Namespace],
        declarations: DeclarationKind::ALL
            .iter()
            .copied()
            .filter(|kind| *kind != DeclarationKind::Expression)
            .collect(),
        extractor,
        resolves: vec![(
            "svc/domain/repo".to_owned(),
            "svc/domain/repo.go".to_owned(),
        )],
        refuses_scopes: None,
    }
}

fn manifest(members: &str, extra: &str) -> Value {
    parse_yaml(&manifest_text(members, extra)).unwrap().value
}

/// The same manifest, with every file outside `svc/` in TypeScript.
fn manifest_over_two(extra: &str) -> Value {
    let text = manifest_text("[]", extra).replace(
        "      language: go\n",
        "      language: go\n    - files: \"\"\n      language: typescript\n",
    );
    parse_yaml(&text).unwrap().value
}

fn manifest_text(members: &str, extra: &str) -> String {
    format!(
        r#"
resolve:
  scopes:
    - files: "^svc/"
      language: go
baseline: .architecture-baseline.json
graph:
  cycles:
    - name: no-cycles
      message: "…"
      within: "svc/**"
{extra}
tree:
  svc/:
    children:
      main.go: {{}}
      domain/:
        imports:
          message: domain reaches itself.
          allow: ["svc/domain/**"]
        members: {members}
        children:
          "*.go": {{}}
"#
    )
}

fn load_with<'a>(
    value: &Value,
    languages: &'a [&'a dyn Language],
    extensions: &[&dyn PolicyExtension],
    uninstalled: &[UninstalledExtension],
) -> Result<LoadedPolicy<'a>, LoadError> {
    let fs = FileSystemFake::new(Vec::<String>::new(), &[]);
    load_policy(&LoadPolicyInput {
        repo_root: "/repo",
        config_path: "/repo/architecture.yaml",
        manifest: value,
        locate: None,
        languages,
        file_system: &fs,
        extensions,
        uninstalled,
        now: 0.0,
    })
}

fn load<'a>(
    value: &Value,
    languages: &'a [&'a dyn Language],
) -> Result<LoadedPolicy<'a>, LoadError> {
    load_with(value, languages, &[], &[])
}

fn refusal(outcome: Result<LoadedPolicy<'_>, LoadError>) -> String {
    match outcome {
        Ok(_) => panic!("loaded"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn compiles_and_probes_a_manifest_whose_files_are_all_in_another_language() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    let policy = load(&manifest("[]", ""), &languages).unwrap();
    let names: Vec<&str> = policy
        .import_rules
        .iter()
        .map(|rule| rule.name.as_str())
        .collect();
    assert_eq!(names, ["svc/domain/imports"]);
    assert_eq!(policy.import_rules[0].probe.from, "svc/domain/zzprobe.go");
    let folders: Vec<&str> = policy
        .structure
        .folders
        .iter()
        .map(|rule| rule.name.as_str())
        .collect();
    assert_eq!(folders, ["svc/layout", "svc/domain/layout"]);
    let ids: Vec<&str> = policy.languages.iter().map(|one| one.id()).collect();
    assert_eq!(ids, ["go"]);
}

#[test]
fn resolves_through_the_scopes_language_and_refuses_a_file_no_scope_covers() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    let policy = load(&manifest("[]", ""), &languages).unwrap();
    assert_eq!(
        policy
            .resolver
            .resolve("svc/main.go", "svc/domain/repo")
            .unwrap()
            .path,
        "svc/domain/repo.go"
    );
    assert_eq!(
        policy
            .resolver
            .resolve("web/index.ts", "svc/domain/repo")
            .unwrap_err()
            .to_string(),
        "web/index.ts imports \"svc/domain/repo\", which does not resolve: no resolve scope in the architecture config matches this file"
    );
}

#[test]
fn a_file_is_unparsed_when_the_pack_its_scope_names_says_so() {
    let language = go(FactExtractorFake::new().refusing("broken"));
    let languages: Vec<&dyn Language> = vec![&language];
    let policy = load(&manifest("[]", ""), &languages).unwrap();
    let unparsed = |file: &str, text: &str| policy.extractor().read(file, text).unparsed;
    assert!(unparsed("svc/main.go", "broken"));
    assert!(!unparsed("svc/main.go", "whole"));
    // A campaign may have brought it in, and used its facts while it was whole.
    assert!(unparsed("svc/page.vue", "broken"));
    assert!(!unparsed("svc/page.vue", "whole"));
    // No scope covers it, so nobody was asked to parse it.
    assert!(!unparsed("web/main.go", "broken"));
    assert!(!policy.reads("web/main.go"));
}

const PORT_RULE: &str = r#"[{ message: "m", subject: members, in: Repo, allow: [FindMany], probe: { source: "type Repo interface { FindOne() }", name: FindOne } }]"#;

#[test]
fn parses_a_source_probe_through_the_scopes_language() {
    let facts = SourceFacts {
        member_sites: vec![MemberSite {
            file: String::new(),
            subject: MemberSubject::Members,
            name: "FindOne".to_owned(),
            in_: Some("Repo".to_owned()),
            declares: Some(DeclarationKind::Interface),
            kind: None,
        }],
        ..SourceFacts::default()
    };
    let language = go(FactExtractorFake::new().with(PORT_SOURCE, facts));
    let languages: Vec<&dyn Language> = vec![&language];
    assert_eq!(
        load(&manifest(PORT_RULE, ""), &languages)
            .unwrap()
            .member_rules
            .len(),
        1
    );
}

#[test]
fn names_the_language_and_the_scope_when_a_source_probe_reads_as_nothing() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    assert_eq!(
        refusal(load(&manifest(PORT_RULE, ""), &languages)),
        "/repo/architecture.yaml: these rules do not report their own probe, so they enforce nothing: svc/domain/members-0 — probe parsed by go, selected by the scope \"^svc/\". Fix the rule or its probe — a rule that cannot flag a violation it was written for is worse than no rule. A probe with a source snippet fails when the parser reads no site of that name out of it; `goodbones facts` shows what the parser reads."
    );
}

const WITH_FIX: &str = r#"exports:
  - name: subpaths
    message: "…"
    module: "svc/domain/**"
    fix: subpath-namespace-import"#;

#[test]
fn refuses_an_exports_rule_naming_a_fix_no_loaded_language_implements() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    assert_eq!(
        refusal(load(&manifest("[]", WITH_FIX), &languages)),
        "/repo/architecture.yaml: these exports rules name a fix no loaded language implements: subpaths (subpath-namespace-import). Drop the fix, or load a language pack that carries it."
    );
    let mut fixing = go(FactExtractorFake::new());
    fixing.fixes = vec![ExportFix::SubpathNamespaceImport];
    let languages: Vec<&dyn Language> = vec![&fixing];
    assert!(load(&manifest("[]", WITH_FIX), &languages).is_ok());
}

#[test]
fn refuses_a_scope_naming_a_language_no_loaded_pack_answers_to() {
    let outcome = load(&manifest("[]", ""), &[]);
    assert!(matches!(outcome, Err(LoadError::Config(_))));
    assert_eq!(
        refusal(outcome),
        "/repo/architecture.yaml: resolve scope \"^svc/\" names the language \"go\", and no language pack by that name is loaded (loaded: none)."
    );
}

#[test]
fn refuses_a_scope_the_language_cannot_build_a_resolver_from() {
    let mut language = go(FactExtractorFake::new());
    language.refuses_scopes = Some("unknown option `tsconfig`".to_owned());
    let languages: Vec<&dyn Language> = vec![&language];
    assert_eq!(
        refusal(load(&manifest("[]", ""), &languages)),
        "/repo/architecture.yaml: resolve scope \"^svc/\" (go): unknown option `tsconfig`"
    );
}

#[test]
fn names_the_package_to_install_for_a_key_a_family_the_host_could_not_load_would_claim() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    let uninstalled = [UninstalledExtension {
        manifest_keys: vec!["campaigns".to_owned()],
        install: "the-family".to_owned(),
    }];
    assert_eq!(
        refusal(load_with(
            &manifest("[]", "campaigns: {}"),
            &languages,
            &[],
            &uninstalled
        )),
        "/repo/architecture.yaml: the manifest does not decode:\n  campaigns: belongs to a family that is not installed. Install `the-family` beside this host to use it."
    );
}

const DEFAULT_EXPORT: &str = r#"exports:
  - name: no-default
    message: "…"
    module: "svc/domain/**"
    kinds: [default]"#;

#[test]
fn refuses_a_kind_the_language_its_probe_routes_to_cannot_produce() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    // Each rule is proved in Go: the exports rule because its module is, the other two by where
    // they stand.
    let members = r#"[{ message: "m", subject: members, declares: [expression] }]"#;
    let surface = r#"
      svc/:
        surface:
          - message: "m"
            kinds: [default]"#;
    let mut value = manifest(members, DEFAULT_EXPORT);
    let Value::Object(root) = &mut value else {
        panic!()
    };
    let Some(Value::Object(tree)) = root.get("tree").cloned() else {
        panic!()
    };
    let Some(Value::Object(mut svc)) = tree.get("svc/").cloned() else {
        panic!()
    };
    let parsed = parse_yaml(surface).unwrap().value;
    let Value::Object(parsed) = parsed else {
        panic!()
    };
    let Some(Value::Object(surface_node)) = parsed.get("svc/").cloned() else {
        panic!()
    };
    svc.insert("surface", surface_node.get("surface").cloned().unwrap());
    let mut tree = tree;
    tree.insert("svc/", Value::Object(svc));
    root.insert("tree", Value::Object(tree));
    assert_eq!(
        refusal(load(&value, &languages)),
        "/repo/architecture.yaml: these rules name a kind a language they reach cannot produce: no-default (kinds \"default\", go), no-default (probe.kind \"default\", go), svc/domain/members-0 (declares \"expression\", go), svc/domain/members-0 (probe.declares \"expression\", go), svc/surface-0 (kinds \"default\", go), svc/surface-0 (probe.sites[0].kind \"default\", go). Drop the kind, or narrow the rule to files of a language that produces it."
    );
}

#[test]
fn refuses_a_kind_over_the_walked_files_its_rule_selects() {
    let (first, second) = (
        go(FactExtractorFake::new()),
        TableLanguage::typescript(FactExtractorFake::new()),
    );
    let languages: Vec<&dyn Language> = vec![&first, &second];
    // The module is TypeScript's, which has such an export. The rule is over Go's files too.
    let rule = DEFAULT_EXPORT.replace("svc/domain/**", "web/**");
    let policy = load(&manifest_over_two(&rule), &languages).unwrap();
    assert_eq!(
        policy.kind_refusals_over(&[
            "svc/main.go".to_owned(),
            "svc/domain/repo.go".to_owned(),
            "web/a.ts".to_owned()
        ]),
        ["kinds", "probe.kind"].map(|field| KindRefusal {
            rule: "no-default".to_owned(),
            field: field.to_owned(),
            kind: "default".to_owned(),
            language: "go".to_owned(),
            because: None,
        })
    );
    assert!(
        policy
            .kind_refusals_over(&["web/a.ts".to_owned()])
            .is_empty()
    );
}

#[test]
fn proves_an_exports_rule_in_the_language_of_its_module() {
    let (first, second) = (
        go(FactExtractorFake::new()),
        TableLanguage::typescript(FactExtractorFake::new()),
    );
    let languages: Vec<&dyn Language> = vec![&first, &second];
    let from = |module: &str, except: &str| {
        let rule = format!(
            "exports: [{{ name: e, message: m, module: \"{module}\", symbols: [x], except: [{except}] }}]"
        );
        let policy = load(&manifest_over_two(&rule), &languages).unwrap();
        policy.lowered.exports.first().unwrap().probe.from.clone()
    };
    assert_eq!(from("web/**", ""), "packages/zzprobe/anywhere.ts");
    assert_eq!(from("svc/domain/**", ""), "svc/zzprobe.go");
    assert_eq!(from("svc/domain/**", "svc/*.go"), "svc/domain/zzprobe.go");
}

/// A family that claims `widgets`, and refuses a kind and a probe through the seam.
struct Widgets;

impl ManifestExtension for Widgets {
    fn id(&self) -> &'static str {
        "widgets"
    }
    fn manifest_fields(&self) -> Vec<Field> {
        vec![optional("widgets", Schema::Unknown)]
    }
    fn decode(&self, slice: &Object, describe: &Describe<'_>) -> Result<Box<dyn Any>, Vec<String>> {
        match slice.get("widgets") {
            Some(Value::Object(_)) | None => Ok(Box::new(slice.clone())),
            Some(_) => Err(vec![describe(&["widgets".into()], "Expected object")]),
        }
    }
}

impl PolicyExtension for Widgets {
    #[expect(
        clippy::panic_in_result_fn,
        reason = "the fake asserts what the loader hands it, and the trait's `load` answers a `Result`"
    )]
    fn load(&self, context: &ExtensionContext<'_, '_, '_>) -> Result<LoadedExtension, LoadError> {
        let spec = context
            .spec
            .and_then(|spec| spec.downcast_ref::<Object>())
            .cloned()
            .unwrap_or_default();
        let language = context
            .capabilities
            .language_of("svc/x.go")
            .map(|one| one.id().to_owned());
        assert_eq!(language.as_deref(), Some("go"));
        assert!(context.capabilities.language_of("web/x.ts").is_none());
        Ok(LoadedExtension {
            reads_literals: false,
            ids: Vec::new(),
            value: Box::new(spec.len()),
            vacuous: vec!["widgets/vacuous".to_owned()],
            refusals: context
                .capabilities
                .refuse_binding(
                    "widgets/default",
                    "exports.kinds",
                    BindingKind::Default,
                    "svc/x.go",
                )
                .into_iter()
                .collect(),
        })
    }
}

#[test]
fn merges_an_extensions_kind_refusals_with_the_cores_into_one_sentence() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    assert_eq!(
        refusal(load_with(
            &manifest("[]", "widgets: {}"),
            &languages,
            &[&Widgets],
            &[]
        )),
        "/repo/architecture.yaml: these rules name a kind a language they reach cannot produce: widgets/default (exports.kinds \"default\", go). Drop the kind, or narrow the rule to files of a language that produces it."
    );
}

/// The same family, refusing no kind.
struct QuietWidgets;

impl ManifestExtension for QuietWidgets {
    fn id(&self) -> &'static str {
        "widgets"
    }
    fn manifest_fields(&self) -> Vec<Field> {
        vec![optional("widgets", Schema::Unknown)]
    }
    fn decode(&self, slice: &Object, describe: &Describe<'_>) -> Result<Box<dyn Any>, Vec<String>> {
        Widgets.decode(slice, describe)
    }
}

impl PolicyExtension for QuietWidgets {
    fn load(&self, context: &ExtensionContext<'_, '_, '_>) -> Result<LoadedExtension, LoadError> {
        let mut loaded = Widgets.load(context)?;
        loaded.refusals.clear();
        Ok(loaded)
    }
}

#[test]
fn merges_an_extensions_vacuous_rules_into_the_probe_refusal_and_keeps_its_value() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    let message = refusal(load_with(
        &manifest("[]", "widgets: {}"),
        &languages,
        &[&QuietWidgets],
        &[],
    ));
    assert!(
        message.contains("they enforce nothing: widgets/vacuous. Fix the rule"),
        "{message}"
    );
}

#[test]
fn decodes_an_extensions_keys_through_the_cores_describe() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    assert_eq!(
        refusal(load_with(
            &manifest("[]", "widgets: 3"),
            &languages,
            &[&Widgets],
            &[]
        )),
        "/repo/architecture.yaml: the manifest does not decode:\n  widgets: Expected object"
    );
}

#[test]
fn refuses_two_families_claiming_one_key() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    assert_eq!(
        refusal(load_with(
            &manifest("[]", ""),
            &languages,
            &[&Widgets, &QuietWidgets],
            &[]
        )),
        "/repo/architecture.yaml: two loaded families both claim the manifest key `widgets` (\"widgets\" and \"widgets\"). Load one of them."
    );
}

#[test]
fn refuses_a_key_no_family_claims() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    assert_eq!(
        refusal(load(&manifest("[]", "widgets: {}"), &languages)),
        "/repo/architecture.yaml: the manifest does not decode:\n  widgets: Unexpected key with value {}"
    );
}

/// A family that states `tag` on tree nodes, and loads where each was placed.
struct Tags(&'static str);

impl ManifestExtension for Tags {
    fn id(&self) -> &'static str {
        "tags"
    }
    fn manifest_fields(&self) -> Vec<Field> {
        Vec::new()
    }
    fn node_fields(&self) -> Vec<Field> {
        vec![optional(self.0, Schema::String)]
    }
    fn decode(&self, _: &Object, _: &Describe<'_>) -> Result<Box<dyn Any>, Vec<String>> {
        Ok(Box::new(()))
    }
}

impl PolicyExtension for Tags {
    fn load(&self, context: &ExtensionContext<'_, '_, '_>) -> Result<LoadedExtension, LoadError> {
        Ok(LoadedExtension {
            reads_literals: false,
            ids: Vec::new(),
            value: Box::new(context.nodes.to_vec()),
            vacuous: Vec::new(),
            refusals: Vec::new(),
        })
    }
}

const TAGGED: &str = r#"
resolve: { scopes: [{ files: "", language: go }] }
tree:
  "svc/{module}/":
    layout: open
    tag: outer
    children:
      "domain/": { layout: open, tag: inner }
      "{tier}/": { layout: open, tag: any }
      "plain/": { layout: open }
"#;

#[test]
fn places_the_nodes_that_state_a_familys_field_as_the_core_places_them() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    let value = parse_yaml(TAGGED).unwrap().value;
    let policy = load_with(&value, &languages, &[&Tags("tag")], &[]).unwrap();
    let nodes = policy.extensions[0]
        .1
        .downcast_ref::<Vec<PlacedNode>>()
        .unwrap();
    let placed: Vec<(&str, &str, &str)> = nodes
        .iter()
        .map(|one| (one.name.as_str(), one.glob.as_str(), one.source.as_str()))
        .collect();
    assert_eq!(
        placed,
        [
            ("svc-module", "svc/{module}", "svc/([^/]+)"),
            (
                "svc-module/domain",
                "svc/{module}/domain",
                "svc/([^/]+)/domain"
            ),
            (
                "svc-module/{tier}",
                "svc/{module}/{tier}",
                "svc/([^/]+)/(?!(?:domain|plain)(?:/|$))([^/]+)"
            ),
        ]
    );
    assert_eq!(nodes[2].captures.get("tier"), Some(&2));
    assert_eq!(
        nodes[1].fields.get("tag"),
        Some(&Value::String("inner".to_owned()))
    );
}

#[test]
fn refuses_a_node_field_unclaimed_misshapen_or_claimed_twice() {
    let language = go(FactExtractorFake::new());
    let languages: Vec<&dyn Language> = vec![&language];
    let value = parse_yaml(TAGGED).unwrap().value;
    assert!(
        refusal(load(&value, &languages))
            .contains("tree[\"svc/{module}/\"].tag: Unexpected key with value \"outer\"")
    );
    let misshapen = parse_yaml(&TAGGED.replace("tag: inner", "tag: 3"))
        .unwrap()
        .value;
    let message = refusal(load_with(&misshapen, &languages, &[&Tags("tag")], &[]));
    assert!(
        message.contains("domain/\"].tag: Expected string, got 3"),
        "{message}"
    );
    assert_eq!(
        refusal(load_with(&value, &languages, &[&Tags("name")], &[])),
        "/repo/architecture.yaml: two loaded families both claim the tree node key `name` (\"core\" and \"tags\"). Load one of them."
    );
}
