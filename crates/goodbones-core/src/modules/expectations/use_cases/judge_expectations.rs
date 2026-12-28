//! Files of expectations, each judged by a loaded policy. Nothing is walked and no source is
//! read: a file named here need not exist.

use crate::kernel::errors::{ConfigInvalid, LoadError};
use crate::kernel::facts::{Binding, BindingKind, GLOB_IMPORT};
use crate::kernel::manifest_path::Segment;
use crate::kernel::paths;
use crate::kernel::violation::Violation;
use crate::kernel::walked::is_never_walked;
use crate::modules::expectations::domain::expectations::{
    Expectations, GraphExpectation, ImportExpectation, Target, Verdict,
};
use crate::modules::expectations::domain::judge::{
    Judgement, judge_graph, judge_import, judges_the_names,
};
use crate::modules::manifest::domain::lower::expand_aliases;
use crate::modules::manifest::domain::symbols::is_about_paths;
use crate::modules::policy::load::{LoadedPolicy, Reading};
use crate::ports::{Language, ModuleResolver};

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
    pub selected_by: Vec<String>,
    /// Allowed, and no rule names the importing file or the shape.
    pub vacuous: bool,
}

struct Judge<'p, 'a> {
    policy: &'p LoadedPolicy<'a>,
    walks: &'p dyn Fn(&str) -> bool,
}

/// A `to` that is no path is a specifier, or a name: every import resolves to a file.
fn no_file(to: &str) -> Option<String> {
    (paths::extname(to).is_empty() && !to.split('/').any(|one| one == "node_modules")).then(|| {
        format!(
            "`{to}` names no file, which every import of one resolves to. Write a package as `{{ external: \"{to}\" }}`, and a builtin as `{{ builtin: \"{to}\" }}`."
        )
    })
}

/// Why no import pulls a symbol that is written so.
fn symbol_refused(symbol: &str, reads_paths: bool, language: &str) -> Option<String> {
    if !reads_paths && is_about_paths(symbol) {
        return Some(format!(
            "a {language} import names one name of its target, and no path below it"
        ));
    }
    let named = symbol.strip_suffix(GLOB_IMPORT).unwrap_or(symbol);
    (named != "*" && named.contains('*')).then(|| {
        "it is the one name that is imported, and no pattern. `*` alone is the target's own namespace, and `\\*` at the end a glob import".to_owned()
    })
}

impl<'a> Judge<'_, 'a> {
    /// A path is matched as it is written, so one that starts with an alias is a folder of that
    /// name, which is never the one that was meant.
    fn written_out(&self, path: &str) -> Result<(), String> {
        let Some(aliases) = &self.policy.config.aliases else {
            return Ok(());
        };
        let expanded = expand_aliases(path, aliases);
        if expanded == path {
            Ok(())
        } else {
            Err(format!(
                "{path} starts with an alias of the manifest, which does not apply here. Write {expanded}."
            ))
        }
    }

    /// The language of a file `check` would evaluate. Rules say nothing of any other, so an
    /// `allowed` about one would hold whatever the policy said.
    fn language_of(&self, file: &str) -> Result<&'a dyn Language, String> {
        self.written_out(file)?;
        if is_never_walked(file) {
            return Err(format!(
                "{file} is in a folder the walk never enters: `check` judges it only when the root it is given is that folder or one inside it"
            ));
        }
        let language = match self.policy.reading_of(file) {
            Reading::By(language) => language,
            Reading::Uncovered => {
                return Err(format!(
                    "no resolve scope of the manifest covers {file}, so no rule is ever asked about it"
                ));
            }
            Reading::HandedTo(language) => {
                return Err(format!(
                    "{file} is no source file of the {} pack, so no rule is ever asked about it",
                    language.id()
                ));
            }
        };
        if !(self.walks)(file) {
            return Err(format!(
                "a `.gitignore` leaves {file} out, so `check` judges it only when the root it is given is an ignored folder that holds it"
            ));
        }
        Ok(language)
    }

    fn import(&self, one: &ImportExpectation) -> Result<Judgement, (Vec<Segment>, String)> {
        let at = |key: &str, detail: String| (vec![Segment::from(key)], detail);
        let language = self
            .language_of(&one.from)
            .map_err(|detail| at("from", detail))?;
        if let Target::File(to) = &one.to {
            self.written_out(to)
                .and_then(|()| no_file(to).map_or(Ok(()), Err))
                .map_err(|detail| at("to", detail))?;
        }
        let target = self
            .policy
            .resolver
            .stated_target(&one.from, one.to.stated())
            .map_err(|detail| at("to", detail))?;
        let reads_paths = language.vocabulary().paths;
        match &one.symbol {
            Some(symbol) => symbol_refused(symbol, reads_paths, language.id()),
            None => judges_the_names(&self.policy.import_rules, &one.from, &target).map(|rule| {
                format!(
                    "the rule \"{}\" judges the names that are imported from there. State the one that is, by its whole path below the target",
                    rule.name
                )
            }),
        }
        .map_or(Ok(()), |detail| Err(at("symbol", detail)))?;
        let pulled = one.symbol.as_deref().map(|symbol| {
            let segments: Vec<&str> = symbol.split("::").collect();
            let within = self.policy.modules_within(&one.from, &target, &segments);
            Binding::at(symbol).below_modules(within)
        });
        let kind = one.kind.unwrap_or_else(|| match one.symbol.as_deref() {
            Some(_)
                if pulled
                    .as_ref()
                    .is_some_and(|one| one.kind == BindingKind::Namespace) =>
            {
                BindingKind::Namespace
            }
            // A Rust `default` is a name like any other.
            Some("default") if language.binding_kinds().contains(&BindingKind::Default) => {
                BindingKind::Default
            }
            Some(_) | None => BindingKind::Named,
        });
        if one.symbol.is_some() && !language.binding_kinds().contains(&kind) {
            let detail = format!("no {} import is a {} one", language.id(), kind.as_str());
            return Err(at("kind", detail));
        }
        let binding = pulled.map(|pulled| Binding { kind, ..pulled });
        judge_import(
            &self.policy.import_rules,
            &self.policy.export_rules,
            &self.policy.unrestricted,
            &one.from,
            &target,
            binding,
            reads_paths,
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
        Ok(judge_graph(&self.policy.graph, one, &self.policy.resolver))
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

/// Judges every expectation, or refuses a file that asks what the policy could not answer. `walks`
/// says whether `check` over the whole repository takes in a source file, there or not.
pub fn judge_expectations_use_case(
    policy: &LoadedPolicy<'_>,
    stated: &[Expectations],
    walks: &dyn Fn(&str) -> bool,
) -> Result<Vec<JudgedExpectation>, LoadError> {
    let judge = Judge { policy, walks };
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
                    vacuous: judgement.vacuous,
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
aliases: { "@": src }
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
    except: [src/root/**]
  - { name: no-default, message: No default., module: src/infra/**, kinds: [default] }
  - { name: no-star, message: No namespace., module: src/infra/**, kinds: [namespace] }
graph:
  cycles: [{ name: no-cycles, message: A cycle., within: "src/app/**" }]
  orphans: [{ name: no-dead, message: Dead., within: "src/**", entry: ["src/main.ts"] }]
  reach:
    - { name: domain-reaches-no-infra, message: Reached., from: "src/domain/**", to: "src/infra/**" }
tree:
  "src/domain/":
    layout: open
    imports: { message: Not on the list., allow: ["src/domain/**"], external: [effect] }
    children: {}
  "src/app/":
    layout: open
    children: {}
    imports: { unrestricted: true, deny: [{ match: "src/root/**", message: No root. }] }
  "src/free/":
    layout: open
    children: {}
    imports: { unrestricted: true }
  "src/tools/":
    layout: open
    children: {}
    importedBy: { message: Tools are the scripts'., allow: ["src/scripts/**"] }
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
        judge_expectations_use_case(&policy, &[stated], &|file| !file.ends_with("ignored.ts"))
            .map_err(|one| one.to_string())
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
        let cycle = "edges: { src/app/a.ts: [src/app/b.ts], src/app/b.ts: [src/app/a.ts] }";
        assert!(shape(&format!("{cycle}, expect: refused, by: no-cycles")).holds);
        let one = shape(&format!("{cycle}, expect: allowed"));
        assert!(!one.holds);
        assert_eq!(rules(&one), ["no-cycles"]);
        assert_eq!(one.selected_by, ["no-cycles"]);
    }

    #[test]
    fn only_a_listed_file_is_asked_whether_anything_imports_it() {
        let edge = "edges: { src/a.ts: [src/b.ts] }";
        let one = shape(&format!("{edge}, expect: allowed"));
        assert_eq!(one.actual, Verdict::Allowed);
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
            (
                "imports:\n  - { name: n, from: src/a.ts, to: effect, expect: refused }\n",
                "imports[0].to: `effect` names no file",
            ),
            (
                "imports:\n  - { name: n, from: src/a.ts, to: \"node:crypto\", expect: refused }\n",
                "`{ builtin: \"node:crypto\" }`",
            ),
        ] {
            let refused = judged(text).unwrap_err();
            assert!(refused.contains(said), "{refused}");
        }
    }

    /// An alias is a folder of that name to a rule, wherever a path is written.
    #[test]
    fn an_alias_is_refused_with_what_it_stands_for() {
        for (text, at) in [
            (
                "imports: [{ name: n, from: \"@/a.ts\", to: src/b.ts, expect: allowed }]",
                "imports[0].from",
            ),
            (
                "imports: [{ name: n, from: src/b.ts, to: \"@/a.ts\", expect: refused }]",
                "imports[0].to",
            ),
            (
                "graph: [{ name: n, edges: { \"@/a.ts\": [src/b.ts] }, expect: allowed }]",
                "graph[0].edges[\"@/a.ts\"]",
            ),
            (
                "graph: [{ name: n, edges: { src/b.ts: [\"@/a.ts\"] }, expect: allowed }]",
                "graph[0].edges[\"src/b.ts\"][0]",
            ),
            (
                "graph: [{ name: n, files: [\"@/a.ts\"], expect: allowed }]",
                "graph[0].files[0]",
            ),
        ] {
            let refused = judged(text).unwrap_err();
            assert!(refused.contains(at), "{refused}");
            assert!(refused.contains("Write src/a.ts."), "{refused}");
        }
    }

    #[test]
    fn a_file_in_a_folder_the_walk_never_enters_is_refused() {
        for text in [
            "imports: [{ name: n, from: src/domain/build/a.ts, to: src/infra/x.ts, expect: refused }]",
            "graph: [{ name: n, edges: { src/dist/a.ts: [src/b.ts] }, expect: allowed }]",
            "graph: [{ name: n, edges: { src/b.ts: [src/dist/a.ts] }, expect: allowed }]",
            "graph: [{ name: n, files: [src/coverage/a.ts], expect: refused }]",
        ] {
            let refused = judged(text).unwrap_err();
            assert!(
                refused.contains("the walk never enters: `check` judges it only when"),
                "{refused}"
            );
        }
        // What is built may be imported, and may be no source file.
        for to in ["src/dist/a.js", "src/app/theme.css", "src/app/data.json"] {
            assert!(import(&format!("from: src/app/a.ts, to: {to}, expect: allowed")).holds);
        }
    }

    #[test]
    fn a_file_the_walk_leaves_out_is_refused() {
        for text in [
            "imports: [{ name: n, from: src/domain/ignored.ts, to: src/infra/x.ts, expect: refused }]",
            "graph: [{ name: n, files: [src/ignored.ts], expect: refused }]",
        ] {
            let refused = judged(text).unwrap_err();
            assert!(refused.contains("a `.gitignore` leaves src/"), "{refused}");
        }
        // It may be imported all the same.
        assert!(import("from: src/app/a.ts, to: src/app/ignored.ts, expect: allowed").holds);
    }

    #[test]
    fn a_symbol_says_how_it_is_taken() {
        let edge = "from: src/root/a.ts, to: src/infra/x.ts, expect: refused";
        assert!(import(&format!("{edge}, symbol: default, by: no-default")).holds);
        assert!(import(&format!("{edge}, symbol: \"*\", by: no-star")).holds);
        let edge = "from: src/root/a.ts, to: src/infra/x.ts, symbol: default";
        assert!(import(&format!("{edge}, kind: named, expect: allowed")).holds);
    }

    #[test]
    fn an_allowed_import_from_a_file_no_rule_names_fails() {
        // The root rules select it, as they do every file.
        let one = import("from: src/domian/a.ts, to: src/infra/x.ts, expect: allowed");
        assert!(one.vacuous && !one.holds);
        assert_eq!(one.actual, Verdict::Allowed);
        assert!(one.selected_by.contains(&"repo/deny-0".to_owned()));
        // A rule over its folder, or an exception made of it, is about the file.
        for from in ["src/app/a.ts", "src/root/a.ts"] {
            let one = import(&format!(
                "from: {from}, to: src/domain/x.ts, symbol: make, expect: allowed"
            ));
            assert!(one.holds && !one.vacuous, "{from}");
        }
        // The exception is an `exports` rule's, which no symbol asks.
        assert!(import("from: src/root/a.ts, to: src/domain/x.ts, expect: allowed").vacuous);
        // A refusal is the rule's own, whatever it is about.
        let to = "node_modules/hoisted/index.js";
        let one = import(&format!("from: src/domian/a.ts, to: {to}, expect: refused"));
        assert!(one.holds && !one.vacuous);
    }

    #[test]
    fn an_allowed_shape_no_graph_rule_has_a_say_in_fails() {
        let one = shape("edges: { src/domian/a.ts: [src/infra/x.ts] }, expect: allowed");
        assert!(one.vacuous && !one.holds);
        // The other way round, which the reach rule is also about.
        let one = shape("edges: { src/infra/x.ts: [src/domain/a.ts] }, expect: allowed");
        assert!(one.holds && !one.vacuous);
        assert_eq!(one.selected_by, ["domain-reaches-no-infra"]);
        // An entry nothing imports is an exception the orphans rule makes.
        assert!(shape("files: [src/main.ts], expect: allowed").holds);
    }

    #[test]
    fn a_file_under_an_unrestricted_node_is_one_the_policy_speaks_of() {
        let to = "to: src/infra/x.ts, expect: allowed";
        assert!(import(&format!("from: src/free/main.ts, {to}")).holds);
        assert!(import(&format!("from: src/fre/main.ts, {to}")).vacuous);
        // The rules over every file still refuse there.
        let to = "to: node_modules/hoisted/index.js, expect: refused";
        assert!(import(&format!("from: src/free/main.ts, {to}")).holds);
    }

    #[test]
    fn an_exception_says_something_of_the_targets_its_rule_is_about() {
        let from = "from: src/scripts/a.ts, expect: allowed";
        assert!(import(&format!("{from}, to: src/tools/x.ts")).holds);
        assert!(import(&format!("{from}, to: src/infra/x.ts")).vacuous);
    }

    #[test]
    fn an_acyclic_shape_is_one_a_cycles_rule_allows() {
        let diamond = "src/app/a.ts: [src/app/b.ts, src/app/c.ts], src/app/b.ts: [src/app/d.ts], src/app/c.ts: [src/app/d.ts]";
        let one = shape(&format!("edges: {{ {diamond} }}, expect: allowed"));
        assert!(one.holds && !one.vacuous);
        assert_eq!(one.selected_by, ["no-cycles"]);
    }
}
