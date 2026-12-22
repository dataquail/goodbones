//! A small loaded policy for the use-cases' tests: `src/` under an import allowlist with one
//! unused external, a cycles rule, a baseline path and limits that can break.

use crate::modules::manifest::infrastructure::manifest_file::read_manifest_file;
use crate::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use crate::ports::Language;
use crate::testing::{FactExtractorFake, FileSystemFake, LanguageFake, ModuleResolverFake};

pub(super) const MANIFEST: &str = r#"
baseline: baseline.json
resolve:
  scopes:
    - files: ""
      language: typescript
  unresolved: error
limits:
  outside: [scripts/**]
  coverage: { imports: 1 }
  conformance: { slack: 0 }
graph:
  cycles:
    - name: no-cycles
      message: These files import each other.
      within: src/**
tree:
  src/:
    layout: open
    imports:
      message: Not on the allowlist.
      allow: ["src/**"]
      external: [lodash]
    children: {}
"#;

/// `src/a.ts` and `src/b.ts` import each other; `./missing.js` resolves nowhere.
pub(super) fn resolver() -> ModuleResolverFake {
    ModuleResolverFake::new()
        .path("./a.js", "src/a.ts")
        .path("./b.js", "src/b.ts")
}

/// The policy, loaded over the fake pack. Leaked: a test's policy lives as long as the test.
pub(super) fn policy() -> LoadedPolicy<'static> {
    let fs = FileSystemFake::new(Vec::<String>::new(), &[("architecture.yaml", MANIFEST)]);
    let read = read_manifest_file(&fs, None, "architecture.yaml").unwrap();
    let language: &'static LanguageFake = Box::leak(Box::new(LanguageFake::typescript(
        FactExtractorFake::new(),
        resolver(),
    )));
    let languages: &'static [&'static dyn Language] =
        Box::leak(vec![language as &dyn Language].into_boxed_slice());
    load_policy(&LoadPolicyInput {
        repo_root: ".",
        config_path: "architecture.yaml",
        manifest: &read.manifest,
        locate: read.locate.as_ref(),
        languages,
        file_system: &fs,
        extensions: &[],
        uninstalled: &[],
        now: 0.0,
    })
    .unwrap()
}

pub(super) fn files() -> Vec<String> {
    ["scripts/tool.ts", "src/a.ts", "src/b.ts"]
        .map(ToOwned::to_owned)
        .to_vec()
}

/// What each file reads as.
pub(super) fn facts_of(file: &str) -> crate::kernel::facts::SourceFacts {
    let specifiers: &[&str] = match file {
        "src/a.ts" => &["./b.js", "./missing.js"],
        "src/b.ts" => &["./a.js"],
        _ => &[],
    };
    crate::kernel::facts::SourceFacts {
        specifiers: specifiers.iter().map(|one| (*one).to_owned()).collect(),
        ..Default::default()
    }
}
