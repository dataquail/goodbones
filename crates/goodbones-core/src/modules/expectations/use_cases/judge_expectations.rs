//! Files of expectations, each judged by a loaded policy. Nothing is walked and no source is
//! read: a file named here need not exist.

use crate::kernel::errors::{ConfigInvalid, LoadError};
use crate::kernel::facts::{Binding, BindingKind};
use crate::kernel::manifest_path::Segment;
use crate::kernel::paths;
use crate::kernel::violation::Violation;
use crate::modules::expectations::domain::expectations::{
    Expectations, GraphExpectation, ImportExpectation, Verdict,
};
use crate::modules::expectations::domain::judge::{Judgement, judge_graph, judge_import};
use crate::modules::policy::load::{LoadedPolicy, route_for};
use crate::ports::Language;

/// Which rules an expectation asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectationFamily {
    Imports,
    Graph,
}

impl ExpectationFamily {
    /// The key of the file it is written under.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Imports => "imports",
            Self::Graph => "graph",
        }
    }
}

/// One expectation, and what the policy said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgedExpectation {
    pub file: String,
    pub line: Option<usize>,
    pub family: ExpectationFamily,
    pub name: String,
    pub expected: Verdict,
    pub by: Option<String>,
    /// Whether `by` names a rule of the policy.
    pub by_known: bool,
    pub actual: Verdict,
    pub holds: bool,
    pub refused_by: Vec<Violation>,
    pub selected_by: Option<Vec<String>>,
}

struct Judge<'p, 'a> {
    policy: &'p LoadedPolicy<'a>,
}

impl<'a> Judge<'_, 'a> {
    /// The language of a file `check` would evaluate. Rules say nothing of any other, so an
    /// `allowed` about one would hold whatever the policy said.
    fn language_of(&self, file: &str) -> Result<&'a dyn Language, String> {
        let Some(route) = route_for(&self.policy.routes, file) else {
            return Err(format!(
                "no resolve scope of the manifest covers {file}, so no rule is ever asked about it"
            ));
        };
        let language = route.language;
        if !language.extensions().contains(&paths::extname(file)) || language.is_ignored(file) {
            return Err(format!(
                "{file} is no source file of the {} pack, so no rule is ever asked about it",
                language.id()
            ));
        }
        Ok(language)
    }

    fn import(&self, one: &ImportExpectation) -> Result<Judgement, (Vec<Segment>, String)> {
        let at = |key: &str, detail: String| (vec![Segment::from(key)], detail);
        let language = self
            .language_of(&one.from)
            .map_err(|detail| at("from", detail))?;
        let target = language
            .stated_target(one.to.stated())
            .map_err(|detail| at("to", detail))?;
        let kind = one.kind.unwrap_or(BindingKind::Named);
        if one.symbol.is_some() && !language.binding_kinds().contains(&kind) {
            let detail = format!("no {} import is a {} one", language.id(), kind.as_str());
            return Err(at("kind", detail));
        }
        let binding = one.symbol.as_ref().map(|symbol| Binding {
            symbol: symbol.clone(),
            kind,
            local: None,
        });
        judge_import(
            &self.policy.import_rules,
            &self.policy.export_rules,
            &one.from,
            &target,
            binding,
        )
        .map_err(|error| at("to", error.to_string()))
    }

    fn graph(&self, one: &GraphExpectation) -> Result<Judgement, (Vec<Segment>, String)> {
        for (from, targets) in &one.edges {
            let at = [Segment::from("edges"), Segment::from(from.as_str())];
            self.language_of(from)
                .map_err(|detail| (at.to_vec(), detail))?;
            for (index, to) in targets.iter().enumerate() {
                self.language_of(to).map_err(|detail| {
                    let mut at = at.to_vec();
                    at.push(Segment::from(index));
                    (at, detail)
                })?;
            }
        }
        for (index, file) in one.files.iter().enumerate() {
            self.language_of(file)
                .map_err(|detail| (vec![Segment::from("files"), Segment::from(index)], detail))?;
        }
        Ok(judge_graph(&self.policy.graph, one))
    }

    fn knows(&self, family: ExpectationFamily, rule: &str) -> bool {
        let policy = self.policy;
        match family {
            ExpectationFamily::Imports => {
                policy.import_rules.iter().any(|one| one.name == rule)
                    || policy.export_rules.iter().any(|one| one.name == rule)
            }
            ExpectationFamily::Graph => {
                let graph = &policy.graph;
                graph.cycles.iter().any(|one| one.name == rule)
                    || graph.orphans.iter().any(|one| one.name == rule)
                    || graph.reach.iter().any(|one| one.name == rule)
            }
        }
    }
}

/// Judges every expectation, or refuses a file that asks what the policy could not answer.
pub fn judge_expectations_use_case(
    policy: &LoadedPolicy<'_>,
    stated: &[Expectations],
) -> Result<Vec<JudgedExpectation>, LoadError> {
    let judge = Judge { policy };
    let mut out = Vec::new();
    for file in stated {
        let mut refusals = Vec::new();
        let mut take = |family: ExpectationFamily,
                        index: usize,
                        (name, expected, by): (&str, Verdict, Option<&String>),
                        judged: Result<Judgement, (Vec<Segment>, String)>| {
            match judged {
                Err((below, detail)) => {
                    let mut at = vec![Segment::from(family.as_str()), Segment::from(index)];
                    at.extend(below);
                    refusals.push(file.describe(&at, &detail));
                }
                Ok(judgement) => out.push(JudgedExpectation {
                    file: file.path.clone(),
                    line: file.line_of(family.as_str(), index),
                    family,
                    name: name.to_owned(),
                    expected,
                    by: by.cloned(),
                    by_known: by.is_none_or(|rule| judge.knows(family, rule)),
                    actual: judgement.verdict(),
                    holds: judgement.holds(expected, by.map(String::as_str)),
                    refused_by: judgement.refused_by,
                    selected_by: judgement.selected_by,
                }),
            }
        };
        for (index, one) in file.imports.iter().enumerate() {
            let said = (one.name.as_str(), one.expect, one.by.as_ref());
            take(ExpectationFamily::Imports, index, said, judge.import(one));
        }
        for (index, one) in file.graph.iter().enumerate() {
            let said = (one.name.as_str(), one.expect, one.by.as_ref());
            take(ExpectationFamily::Graph, index, said, judge.graph(one));
        }
        if !refusals.is_empty() {
            return Err(LoadError::Config(ConfigInvalid {
                config_path: file.path.clone(),
                detail: format!(
                    "these expectations cannot be judged:\n{}",
                    refusals.join("\n")
                ),
            }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::expectations::use_cases::read_expectations::read_expectations_use_case;
    use crate::modules::manifest::infrastructure::manifest_file::read_manifest_file;
    use crate::modules::policy::load::{LoadPolicyInput, load_policy};
    use crate::testing::{FactExtractorFake, FileSystemFake, LanguageFake, ModuleResolverFake};

    const MANIFEST: &str = r#"
resolve:
  scopes:
    - { files: "^src/", language: typescript }
deny:
  - { match: "**/node_modules/stored/**", message: No stored. }
  - { match: "node_modules/hoisted/**", message: No hoisted. }
exports:
  - name: no-make
    message: No factories.
    module: src/infra/**
    symbols: [make]
graph:
  cycles: [{ name: no-cycles, message: A cycle., within: "src/**" }]
  orphans: [{ name: no-dead, message: Dead., within: "src/**", entry: ["src/main.ts"] }]
  reach:
    - { name: domain-reaches-no-infra, message: Reached., from: "src/domain/**", to: "src/infra/**" }
tree:
  "src/domain/":
    layout: open
    imports: { message: Not on the list., allow: ["src/domain/**"], external: [effect] }
    children: {}
"#;

    fn judged(text: &str) -> Result<Vec<JudgedExpectation>, String> {
        let fs = FileSystemFake::new(
            Vec::<String>::new(),
            &[("architecture.yaml", MANIFEST), ("t.yaml", text)],
        );
        let read = read_manifest_file(&fs, None, "architecture.yaml").unwrap();
        let language =
            LanguageFake::typescript(FactExtractorFake::new(), ModuleResolverFake::new());
        let languages: &[&dyn Language] = &[&language];
        let policy = load_policy(&LoadPolicyInput {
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
        .unwrap();
        let stated = read_expectations_use_case(&fs, "t.yaml").map_err(|one| one.to_string())?;
        judge_expectations_use_case(&policy, &[stated]).map_err(|one| one.to_string())
    }

    fn import(rest: &str) -> JudgedExpectation {
        judged(&format!("imports:\n  - {{ name: n, {rest} }}\n"))
            .unwrap()
            .remove(0)
    }

    fn shape(rest: &str) -> JudgedExpectation {
        judged(&format!("graph:\n  - {{ name: n, {rest} }}\n"))
            .unwrap()
            .remove(0)
    }

    fn rules(one: &JudgedExpectation) -> Vec<&str> {
        one.refused_by
            .iter()
            .map(|violation| violation.rule_name.as_str())
            .collect()
    }

    #[test]
    fn an_import_is_judged_by_the_rules_over_its_file() {
        let one = import("from: src/domain/a.ts, to: src/infra/x.ts, expect: refused");
        assert!(one.holds);
        assert_eq!(rules(&one), ["src-domain/imports"]);
        assert_eq!(one.line, Some(2));
        let one = import("from: src/domain/a.ts, to: src/domain/b.ts, expect: refused");
        assert!(!one.holds);
        assert_eq!(one.actual, Verdict::Allowed);
        assert!(import("from: src/domain/a.ts, to: { external: effect }, expect: allowed").holds);
        assert!(import("from: src/domain/a.ts, to: { external: zod }, expect: refused").holds);
    }

    #[test]
    fn a_refusal_by_another_rule_does_not_hold() {
        let edge = "from: src/domain/a.ts, to: src/infra/x.ts, expect: refused";
        assert!(import(&format!("{edge}, by: src-domain/imports")).holds);
        let one = import(&format!("{edge}, by: no-make"));
        assert!(!one.holds && one.by_known);
        let one = import(&format!("{edge}, by: gone"));
        assert!(!one.holds && !one.by_known);
    }

    #[test]
    fn a_symbol_asks_the_export_rules() {
        let edge = "from: src/app/a.ts, to: src/infra/x.ts";
        assert!(import(&format!("{edge}, expect: allowed")).holds);
        assert!(import(&format!("{edge}, symbol: other, expect: allowed")).holds);
        let one = import(&format!(
            "{edge}, symbol: make, expect: refused, by: no-make"
        ));
        assert!(one.holds);
        assert!(
            import(&format!(
                "{edge}, symbol: make, kind: default, expect: allowed"
            ))
            .holds
        );
    }

    /// The path decides, as it does for an import the resolver found there: a rule written for a
    /// store says nothing of a hoisted install, and the other way round.
    #[test]
    fn a_plain_path_to_a_package_is_judged_as_the_layout_it_spells() {
        for (path, expect) in [
            ("node_modules/hoisted/index.js", "refused"),
            (
                "node_modules/.bun/hoisted@1/node_modules/hoisted/index.js",
                "allowed",
            ),
            ("node_modules/stored/index.js", "allowed"),
            (
                "node_modules/.bun/stored@1/node_modules/stored/index.js",
                "refused",
            ),
        ] {
            let one = import(&format!("from: src/app/a.ts, to: {path}, expect: {expect}"));
            assert!(one.holds, "{path}: {:?}", rules(&one));
        }
        // An `external` allowance is by name, whatever the layout.
        let one = import(
            "from: src/domain/a.ts, to: node_modules/effect/dist/Effect.js, expect: allowed",
        );
        assert!(one.holds, "{:?}", rules(&one));
    }

    #[test]
    fn a_shape_is_judged_by_the_graph_rules() {
        let route = "edges: { src/domain/a.ts: [src/app/b.ts], src/app/b.ts: [src/infra/x.ts] }";
        assert!(
            shape(&format!(
                "{route}, expect: refused, by: domain-reaches-no-infra"
            ))
            .holds
        );
        let cycle = "edges: { src/a.ts: [src/b.ts], src/b.ts: [src/a.ts] }";
        assert!(shape(&format!("{cycle}, expect: refused, by: no-cycles")).holds);
        let one = shape(&format!("{cycle}, expect: allowed"));
        assert!(!one.holds);
        assert_eq!(rules(&one), ["no-cycles"]);
        assert_eq!(one.selected_by, None);
    }

    #[test]
    fn only_a_listed_file_is_asked_whether_anything_imports_it() {
        let edge = "edges: { src/a.ts: [src/b.ts] }";
        assert!(shape(&format!("{edge}, expect: allowed")).holds);
        assert!(
            shape(&format!(
                "{edge}, files: [src/a.ts], expect: refused, by: no-dead"
            ))
            .holds
        );
        assert!(shape(&format!("{edge}, files: [src/b.ts], expect: allowed")).holds);
        assert!(shape("files: [src/main.ts], expect: allowed").holds);
    }

    #[test]
    fn what_the_policy_could_not_answer_is_refused_with_its_line() {
        for (text, said) in [
            (
                "imports:\n  - { name: n, from: lib/a.ts, to: src/b.ts, expect: allowed }\n",
                "t.yaml:2:16  imports[0].from: no resolve scope",
            ),
            (
                "imports:\n  - { name: n, from: src/a.md, to: src/b.ts, expect: allowed }\n",
                "src/a.md is no source file of the typescript pack",
            ),
            (
                "imports:\n  - { name: n, from: src/a.ts, to: { builtin: fs }, expect: allowed }\n",
                "imports[0].to: `fs` is no builtin",
            ),
            (
                "graph:\n  - { name: n, edges: { src/a.ts: [lib/b.ts] }, expect: allowed }\n",
                "graph[0].edges[\"src/a.ts\"][0]: no resolve scope",
            ),
            (
                "graph:\n  - { name: n, files: [lib/b.ts], expect: allowed }\n",
                "graph[0].files[0]: no resolve scope",
            ),
        ] {
            let refused = judged(text).unwrap_err();
            assert!(refused.contains(said), "{refused}");
        }
    }
}
