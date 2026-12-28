//! Judging one declared or called name against the `members` rules that select its file.
//! Ported from the evaluation half of `packages/core/src/core/members.ts`.

use crate::kernel::violation::{Violation, ViolationKind};
use crate::modules::policy::domain::evaluate::structure::{Names, Texts};
use crate::modules::policy::domain::extract::shown;
use crate::modules::policy::domain::members::{CompiledMemberRule, Said, reported_names};
use crate::modules::policy::domain::patterns::Captures;
use crate::ports::FileSystem;

/// Why the list of a rule does not have a name, or `None` where it does.
fn unlisted(names: &Names, list: &str, (site, name): (Said<'_>, &str)) -> Option<String> {
    match names {
        Names::Missing => Some(format!("there is no {list} to list it")),
        Names::Unparsed => Some(format!("{list} does not parse, so it lists nothing")),
        Names::Read { .. } if site.is_nameless() => {
            Some(format!("{list} cannot list a type without a name"))
        }
        Names::Read { listed, in_tests } => {
            let is_listed = listed.contains(name) || (site.test && in_tests.contains(name));
            (!is_listed).then(|| format!("{list} does not list it"))
        }
    }
}

/// The violations of one site, against the rules already selected for its file, in rule order. The
/// list of a rule is said in the message and not in the subject, which stays the name alone.
pub fn evaluate_member_site(
    selected: &[(&CompiledMemberRule, Captures)],
    (file_system, texts): (&dyn FileSystem, &Texts<'_>),
    file: &str,
    site: Said<'_>,
) -> Vec<Violation> {
    let reported = selected.iter().flat_map(|(rule, captures)| {
        let names = reported_names(rule, captures, site).into_iter();
        names.map(move |name| (rule, captures, name))
    });
    reported
        .filter_map(|(rule, captures, name)| {
            let message = match &rule.listed_in {
                None => rule.message.clone(),
                Some(listing) => {
                    let list = listing.file(captures);
                    let names = texts.names(listing, captures, &list, file_system);
                    let why = unlisted(&names, &list, (site, &name))?;
                    format!("{} ({why})", rule.message)
                }
            };
            Some(Violation {
                kind: ViolationKind::Member,
                rule_name: rule.name.clone(),
                message,
                file: file.to_owned(),
                subject: Some(match &rule.extract {
                    None => name.into_owned(),
                    Some(_) => shown(&name),
                }),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::kernel::facts::{DeclarationKind, MemberSite, MemberSubject, SourceFacts};
    use crate::modules::manifest::domain::rules::MemberRule;
    use crate::modules::policy::domain::evaluate::structure::Read;
    use crate::modules::policy::domain::members::{
        compile_member_rule, compile_member_rules, member_rules_failing_their_probe,
        member_rules_selecting,
    };
    use crate::testing::{FactExtractorFake, FileSystemFake};

    const PORT: &str = "packages/server/src/modules/todos/domain/todo/todos.repository.ts";
    const VIEW: &str = "packages/web/features/todos/todos.view.tsx";

    fn compile(rules: &[Value]) -> Vec<CompiledMemberRule> {
        rules
            .iter()
            .map(|value| {
                compile_member_rule(&serde_json::from_value(value.clone()).unwrap()).unwrap()
            })
            .collect()
    }

    fn with(base: &Value, patch: Value) -> Value {
        let mut value = base.clone();
        let Value::Object(patch) = patch else {
            panic!("a patch is an object");
        };
        for (key, one) in patch {
            value[&key] = one;
        }
        value
    }

    fn dumb_reads() -> Value {
        json!({
            "name": "dumb-repository-ports-reads",
            "message": "Port method \"{name}\" is not a read this vocabulary admits.",
            "probe": { "from": PORT, "in": "TodosRepositoryShape", "name": "findOneById" },
            "from": "^packages/server/src/modules/[^/]+/domain/[^/]+/[^/]+\\.repository\\.ts$",
            "subject": "members",
            "declares": ["type", "interface"],
            "in": "Repository(Shape)?$",
            "match": "^find",
            "allow": "^find(One|Many)$",
        })
    }

    fn view_hooks() -> Value {
        json!({
            "name": "view-hooks-allowlist",
            "message": "`{name}` puts state in the View.",
            "probe": { "from": VIEW, "name": "useState" },
            "from": "^packages/web/features/.*\\.view\\.tsx$",
            "subject": "calls",
            "match": "^use[A-Z]",
            "allow": "^(useAtomValue|useId)$",
        })
    }

    fn violations_at(rules: &[Value], site: &MemberSite) -> Vec<String> {
        let compiled = compile(rules);
        evaluate_member_site(
            &member_rules_selecting(&compiled, &site.file),
            (
                &FileSystemFake::default(),
                &Texts::new(&|_| "".into(), &|_| Read::default()),
            ),
            &site.file,
            site.into(),
        )
        .into_iter()
        .map(|one| one.rule_name)
        .collect()
    }

    fn member(name: &str, declaration: &str, declares: DeclarationKind) -> MemberSite {
        MemberSite {
            file: PORT.to_owned(),
            subject: MemberSubject::Members,
            name: name.to_owned(),
            in_: Some(declaration.to_owned()),
            declares: Some(declares),
            kind: None,
        }
    }

    fn type_member(name: &str) -> MemberSite {
        member(name, "TodosRepositoryShape", DeclarationKind::Type)
    }

    fn class_member(name: &str) -> MemberSite {
        member(name, "TodosRepositoryShape", DeclarationKind::Class)
    }

    fn call(name: &str) -> MemberSite {
        MemberSite {
            file: VIEW.to_owned(),
            subject: MemberSubject::Calls,
            name: name.to_owned(),
            in_: None,
            declares: None,
            kind: None,
        }
    }

    const READS: &str = "dumb-repository-ports-reads";

    #[test]
    fn type_members() {
        assert_eq!(
            violations_at(&[dumb_reads()], &type_member("findOneByEmail")),
            [READS]
        );
        assert!(violations_at(&[dumb_reads()], &type_member("findMany")).is_empty());
        assert!(violations_at(&[dumb_reads()], &type_member("insertOne")).is_empty());
        assert!(
            violations_at(
                &[dumb_reads()],
                &member("findOneById", "TodoRow", DeclarationKind::Type)
            )
            .is_empty()
        );
        let mut elsewhere = type_member("findOneById");
        elsewhere.file =
            "packages/server/src/modules/todos/commands/create-todo.handler.ts".to_owned();
        assert!(violations_at(&[dumb_reads()], &elsewhere).is_empty());
    }

    #[test]
    fn speaks_only_to_the_declaration_kinds_it_names() {
        assert!(violations_at(&[dumb_reads()], &class_member("findOneByEmail")).is_empty());
        let classes = with(
            &dumb_reads(),
            json!({ "name": "class-reads", "declares": ["class"] }),
        );
        assert_eq!(
            violations_at(
                std::slice::from_ref(&classes),
                &class_member("findOneByEmail")
            ),
            ["class-reads"]
        );
        assert!(violations_at(&[classes], &type_member("findOneByEmail")).is_empty());
        let mut every = with(&dumb_reads(), json!({ "name": "any-reads" }));
        every.as_object_mut().unwrap().remove("declares");
        assert_eq!(
            violations_at(
                std::slice::from_ref(&every),
                &class_member("findOneByEmail")
            ),
            ["any-reads"]
        );
        assert_eq!(
            violations_at(&[every], &type_member("findOneByEmail")),
            ["any-reads"]
        );
    }

    #[test]
    fn calls() {
        assert_eq!(
            violations_at(&[view_hooks()], &call("useEffect")),
            ["view-hooks-allowlist"]
        );
        assert!(violations_at(&[view_hooks()], &call("useAtomValue")).is_empty());
        assert!(violations_at(&[view_hooks()], &call("useless")).is_empty());
        let mut as_member = call("useEffect");
        as_member.subject = MemberSubject::Members;
        assert!(violations_at(&[view_hooks()], &as_member).is_empty());
    }

    #[test]
    fn match_not_splits_one_vocabulary_across_two_rules() {
        let writes = json!({
            "name": "dumb-repository-ports-writes",
            "message": "Port method \"{name}\" reads like a domain verb.",
            "probe": { "from": PORT, "in": "TodosRepositoryShape", "name": "grantRole" },
            "from": dumb_reads()["from"],
            "subject": "members",
            "declares": ["type", "interface"],
            "in": "Repository(Shape)?$",
            "matchNot": "^find",
            "allow": "^(insert|update|delete|upsert)(One|Many)$",
        });
        let rules = [dumb_reads(), writes];
        assert_eq!(
            violations_at(&rules, &type_member("grantRole")),
            ["dumb-repository-ports-writes"]
        );
        assert_eq!(violations_at(&rules, &type_member("findOneById")), [READS]);
        assert!(violations_at(&rules, &type_member("upsertOne")).is_empty());
    }

    fn failing(rules: &[Value], extractor: &FactExtractorFake) -> Vec<String> {
        let compiled = compile(rules);
        member_rules_failing_their_probe(&compiled, extractor)
            .into_iter()
            .map(|one| one.name.clone())
            .collect()
    }

    #[test]
    fn probes_without_a_source() {
        let none = FactExtractorFake::new();
        assert!(failing(&[dumb_reads(), view_hooks()], &none).is_empty());
        assert_eq!(
            failing(&[with(&view_hooks(), json!({ "allow": "^use" }))], &none),
            ["view-hooks-allowlist"]
        );
        assert_eq!(
            failing(
                &[with(&dumb_reads(), json!({ "in": "NeverMatches$" }))],
                &none
            ),
            [READS]
        );
        assert_eq!(
            failing(
                &[with(&view_hooks(), json!({ "from": "^packages/server/" }))],
                &none
            ),
            ["view-hooks-allowlist"]
        );
    }

    #[test]
    fn probes_with_a_source() {
        const INTERSECTION: &str =
            "export type TodosRepositoryShape = Base & { findOneById(): void };";
        const LITERAL: &str = "export type TodosRepositoryShape = { findOneById(): void };";
        let parser = FactExtractorFake::new().with(
            LITERAL,
            SourceFacts {
                member_sites: vec![MemberSite {
                    file: String::new(),
                    subject: MemberSubject::Members,
                    name: "findOneById".to_owned(),
                    in_: Some("TodosRepositoryShape".to_owned()),
                    declares: Some(DeclarationKind::Type),
                    kind: None,
                }],
                ..SourceFacts::default()
            },
        );
        let sourced = |source: &str| {
            with(
                &dumb_reads(),
                json!({ "probe": { "from": PORT, "name": "findOneById", "source": source } }),
            )
        };
        assert!(failing(&[sourced(LITERAL)], &parser).is_empty());
        assert_eq!(failing(&[sourced(INTERSECTION)], &parser), [READS]);
        assert_eq!(
            failing(
                &[with(&sourced(LITERAL), json!({ "allow": "^find" }))],
                &parser
            ),
            [READS]
        );
        assert_eq!(
            failing(
                &[with(&sourced(LITERAL), json!({ "in": "NeverMatches$" }))],
                &parser
            ),
            [READS]
        );
    }

    #[test]
    fn refuses_uncompilable_patterns_by_field() {
        let broken = "^packages/(unclosed";
        for (field, patch) in [
            ("from", json!({ "from": broken })),
            ("fromNot", json!({ "fromNot": [broken] })),
            ("in", json!({ "in": broken })),
            ("match", json!({ "match": broken })),
            ("matchNot", json!({ "matchNot": [broken] })),
            ("allow", json!({ "allow": broken })),
        ] {
            let rule: MemberRule = serde_json::from_value(with(&dumb_reads(), patch)).unwrap();
            assert_eq!(compile_member_rules(&[rule]).unwrap_err().field, field);
        }
    }
}
