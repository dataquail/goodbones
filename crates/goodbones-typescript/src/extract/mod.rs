//! The facts, read out of one source text, as `packages/typescript/src/extractor.ts` reads them.

mod exports;
mod facts;
mod names;
mod read;

use std::collections::HashSet;

use goodbones_core::kernel::facts::{Binding, ExportSite, MemberSite, SourceFacts};
use goodbones_core::ports::{Extraction, FactExtractor};
use oxc_allocator::Allocator;
use oxc_parser::{ParseOptions, Parser, ParserReturn};
use oxc_span::SourceType;

use exports::{Names, names_of};
pub use facts::{EdgeForm, ReadBinding, ReadEdge, ReadExportSite, ReadFacts, ReadMemberSite};
pub(crate) use read::read_program;

use crate::svelte::{Candidate, Scripts, is_svelte_component, script_candidates};

/// The endings of a JavaScript file. JSX is read in all of them, as every bundler that takes it in
/// a `.js` does.
const JAVASCRIPT: [&str; 4] = [".js", ".jsx", ".mjs", ".cjs"];

/// How a file is parsed, and how one that is refused is parsed again. All are TypeScript, with JSX
/// in a `.tsx` file and without elsewhere. A JavaScript file that is refused so is parsed as
/// JavaScript with JSX. That comes second, though it is the file's own language: each was read as
/// TypeScript before ADR 5, and `call<string>(1)` is one to it and two comparisons to JavaScript,
/// which would not refuse it. Whether a file is a module is read off the file.
fn source_types_of(file: &str) -> (SourceType, Option<SourceType>) {
    let ts = SourceType::unambiguous().with_typescript(true);
    let is_javascript = JAVASCRIPT.iter().any(|ending| file.ends_with(ending));

    (
        ts.with_jsx(file.ends_with(".tsx")),
        is_javascript.then(|| SourceType::unambiguous().with_jsx(true)),
    )
}

/// Parses one text and reads its facts with the spans they came from. A syntax error does not
/// fail: oxc returns what it could recover, an empty program when it could not, and that is
/// read as it stands. A Svelte component is read through its script blocks alone, each parsed by
/// itself: every candidate for one adds the facts it gives, whichever others give some.
///
/// A component is `unparsed` when a script at its head is refused, whatever its others give. One
/// that stands further on may be in a string or in an element (``{@html `<script>${code}</script>`}``),
/// and a valid component is not to be called unread for it: a broken script there makes it `unsure`,
/// and so does a tag that is no whole script's.
pub fn read_text(file: &str, text: &str) -> ReadFacts {
    let read = |source: &str, around: &Names| {
        parsed(file, source, |parsed| ReadFacts {
            unparsed: parsed.fatal_error,
            ..read_program(&parsed.program, around)
        })
    };

    if !is_svelte_component(file) {
        return read(text, &Names::new());
    }
    let Scripts {
        groups,
        unended,
        loose,
    } = script_candidates(text);
    let names = component_names(file, text, &groups);
    let mut facts = ReadFacts {
        unparsed: unended,
        unsure: loose,
        ..ReadFacts::default()
    };
    for group in groups {
        // Candidates that end at one closing tag share text, and may give one fact twice. The
        // outermost comes first, and its reading is kept: it saw the most.
        let mut seen = HashSet::new();
        let shared = group.len() > 1;

        let mut is_told = false;
        let mut refused = false;

        for Candidate {
            body,
            data,
            own,
            guess,
        } in group
        {
            let start = body.start;
            let found = read(text.get(body).unwrap_or_default(), &names).moved(start);
            facts.unparsed |= own && found.unparsed;
            is_told |= own;
            refused |= found.unparsed && !data && !guess;
            let keys: Vec<String> = if shared {
                found.keys().collect()
            } else {
                vec![]
            };
            facts.add(found, &seen);
            seen.extend(keys);
        }
        // Where one is the component's own, the others that end with it are text inside of it.
        facts.unsure |= refused && !is_told;
    }
    facts
}

/// What the script blocks of a component declare: each sees the names of the others. Of the
/// candidates that end at one closing tag only the outermost that parses is asked. One inside of it
/// is text of its own, a comment or a string, and what that spells out nobody declares.
fn component_names(file: &str, text: &str, groups: &[Vec<Candidate>]) -> Names {
    // A single script has nobody else's names to see.
    if groups.len() < 2 {
        return Names::new();
    }
    groups
        .iter()
        .filter_map(|group| {
            group.iter().find_map(|one| {
                let source = text.get(one.body.clone()).unwrap_or_default();
                parsed(file, source, |parsed| {
                    (!parsed.fatal_error).then(|| names_of(&parsed.program.body))
                })
            })
        })
        .flatten()
        .collect()
}

/// Whether a text parses. One that does not reads as a file with no facts, which is also what an
/// empty file reads as: a host that keeps a file's last facts while it is typed in asks here. A
/// Svelte component does when each closing tag ends a script that does, or one whose tag says that
/// it holds data, and whatever starts at its head ends. That is stricter than
/// [`ReadFacts::unparsed`], and refuses some valid components: the cost here is only that older facts
/// are kept.
pub fn parses(file: &str, text: &str) -> bool {
    let reads = |source: &str| parsed(file, source, |parsed| !parsed.fatal_error);

    if !is_svelte_component(file) {
        return reads(text);
    }
    let Scripts {
        groups, unended, ..
    } = script_candidates(text);
    !unended
        && groups.into_iter().all(|group| {
            let mut code = group.iter().filter(|one| !one.data).peekable();
            let has_own = group.iter().any(|one| one.own);
            let mut is_read =
                |one: &Candidate| reads(text.get(one.body.clone()).unwrap_or_default());
            // What stands inside of the component's own script does not stand for it.
            code.peek().is_none()
                || if has_own {
                    code.filter(|one| one.own).all(is_read)
                } else {
                    group.iter().any(&mut is_read)
                }
        })
}

fn parsed<T>(file: &str, source: &str, read: impl Fn(&ParserReturn<'_>) -> T) -> T {
    let (first, again) = source_types_of(file);
    let parsed_as = |source_type: SourceType| {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, source, source_type)
            .with_options(ParseOptions {
                preserve_parens: false,
                ..ParseOptions::default()
            })
            .parse();

        (read(&parsed), parsed.fatal_error)
    };

    match (parsed_as(first), again) {
        ((_, true), Some(again)) => parsed_as(again).0,
        ((read, _), _) => read,
    }
}

/// The facts with the spans stripped: one entry per specifier, in the order first written,
/// carrying every binding pulled across it.
pub fn source_facts_of(file: &str, read: &ReadFacts) -> SourceFacts {
    let mut facts = SourceFacts::default();

    for edge in &read.edges {
        let found = facts
            .bindings
            .entry(edge.specifier.clone())
            .or_insert_with(|| {
                facts.specifiers.push(edge.specifier.clone());
                Vec::new()
            });

        // A form that binds no name carries no `local`.
        found.extend(edge.bindings.iter().map(|binding| Binding {
            symbol: binding.symbol.clone(),
            kind: binding.kind,
            local: (!binding.local.is_empty()).then(|| binding.local.clone()),
        }));
    }

    facts.member_sites = read
        .member_sites
        .iter()
        .map(|site| MemberSite {
            file: file.to_owned(),
            subject: site.subject,
            name: site.name.clone(),
            in_: site.in_.clone(),
            declares: site.declares,
        })
        .collect();

    facts.export_sites = read
        .export_sites
        .iter()
        .map(|site| ExportSite {
            file: file.to_owned(),
            name: site.name.clone(),
            kind: site.kind,
            declares: site.declares,
            reexport: site.reexport,
        })
        .collect();

    facts
}

/// Parses one text and returns its facts, as `factsOfText` does.
pub fn facts_of_text(file: &str, text: &str) -> SourceFacts {
    source_facts_of(file, &read_text(file, text))
}

/// The extractor the pack hands the core.
#[derive(Debug, Clone, Copy, Default)]
pub struct TypescriptFactExtractor;

impl FactExtractor for TypescriptFactExtractor {
    fn read(&self, file: &str, text: &str) -> Extraction {
        let read = read_text(file, text);
        Extraction {
            facts: source_facts_of(file, &read),
            unparsed: read.unparsed,
            unsure: read.unsure,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parses, read_text};

    #[test]
    fn an_unfinished_import_does_not_parse_and_an_empty_file_does() {
        let unfinished = "import { b } from \"./b.ts\";\nimport { x\nexport const a = b;\n";
        assert!(!parses("a.ts", unfinished));
        assert!(read_text("a.ts", unfinished).edges.is_empty());
        assert!(parses("a.ts", ""));
        assert!(parses("a.ts", "// nothing yet\n"));
        assert!(parses("a.ts", "import { b } from \"./b.ts\";\n"));
    }

    #[test]
    fn a_file_is_unparsed_when_every_parse_it_is_given_refuses_it() {
        let unparsed = |file: &str, text: &str| read_text(file, text).unparsed;
        for file in ["a.ts", "a.tsx", "a.d.ts", "a.js", "a.mjs"] {
            assert!(unparsed(file, "import { x\n"), "{file}");
            assert!(!unparsed(file, ""), "{file}");
            assert!(!unparsed(file, "export const a = 1;\n"), "{file}");
        }
        // Refused as TypeScript, and read as JavaScript.
        assert!(!unparsed("a.js", "export const a = <p>one</p>;\n"));
        // An error the parser goes on after leaves the facts whole.
        assert!(!unparsed("a.ts", "const a = 1;\nconst a = 2;\n"));
    }

    #[test]
    fn javascript_with_type_syntax_is_read_as_typescript() {
        let flow =
            "// @flow\nimport fs from \"node:fs\";\nexport const f = (x: string): number => 1;\n";
        let types = "import type { A } from \"./a.js\";\nexport const a = 1;\n";
        for ending in [".js", ".jsx", ".mjs", ".cjs"] {
            for (text, module) in [(flow, "node:fs"), (types, "./a.js")] {
                let file = format!("a{ending}");
                assert!(parses(&file, text), "{file}: {text}");
                let read = read_text(&file, text);
                assert_eq!(read.edges.len(), 1);
                assert_eq!(read.edges[0].specifier, module);
                assert_eq!(read.export_sites.len(), 1);
            }
        }
        assert!(!parses("a.js", "import { x\n"));
    }

    fn calls(file: &str, text: &str) -> Vec<String> {
        let sites = read_text(file, text).member_sites;
        sites.into_iter().map(|one| one.name).collect()
    }

    // JavaScript accepts the first two as well, as comparisons that call nothing.
    #[test]
    fn a_call_with_type_arguments_in_a_javascript_file_is_a_call() {
        for (text, name) in [
            (
                "import { old } from \"x\";\nexport const f = () => old<string>(1);\n",
                "old",
            ),
            (
                "import fs from \"node:fs\";\nfs.readFileSync<string>(\"a\");\n",
                "readFileSync",
            ),
            ("old(1);\n", "old"),
        ] {
            for ending in [".js", ".jsx", ".mjs", ".cjs"] {
                let found = calls(&format!("a{ending}"), text);
                assert_eq!(found, calls("a.ts", text), "{text}");
                assert!(found.iter().any(|one| one.ends_with(name)), "{found:?}");
            }
        }
    }

    #[test]
    fn jsx_in_a_javascript_file_is_read() {
        let text = "import { a } from \"./a.js\";\nexport const V = () => <b id=\"c\">{a()}</b>; // note\nz();\n";
        for ending in [".js", ".jsx", ".mjs", ".cjs"] {
            let file = format!("a{ending}");
            assert!(parses(&file, text), "{file}");
            let read = read_text(&file, text);
            assert_eq!(read.edges.len(), 1);
            assert_eq!(read.export_sites.len(), 1);
            assert_eq!(calls(&file, text), ["a", "z"]);
        }
        // A cast of `{ a }` to TypeScript, and what follows it is read all the same.
        let text = "export const V = () => <b>{a}</b>; // note\nz();\n";
        assert_eq!(calls("a.js", text), ["z"]);
    }
}
