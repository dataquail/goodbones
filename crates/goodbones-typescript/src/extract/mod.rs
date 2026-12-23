//! The facts, read out of one source text, as `packages/typescript/src/extractor.ts` reads them.

mod exports;
mod facts;
mod names;
mod read;

use std::collections::HashSet;

use goodbones_core::kernel::facts::{Binding, ExportSite, MemberSite, SourceFacts};
use goodbones_core::ports::FactExtractor;
use oxc_allocator::Allocator;
use oxc_parser::{ParseOptions, Parser, ParserReturn};
use oxc_span::SourceType;

use exports::{Names, names_of};
pub use facts::{EdgeForm, ReadBinding, ReadEdge, ReadExportSite, ReadFacts, ReadMemberSite};
pub(crate) use read::read_program;

use crate::svelte::{Candidate, is_svelte_component, script_candidates};

/// The endings of a JavaScript file. JSX is read in all of them, as every bundler that takes it in
/// a `.js` does.
const JAVASCRIPT: [&str; 4] = [".js", ".jsx", ".mjs", ".cjs"];

/// How a file is parsed, and how one that is refused is parsed again. TypeScript has JSX in a
/// `.tsx` file and none in `.ts`, `.mts`, `.cts` and `.svelte`. The rest is JavaScript, and where
/// that is refused TypeScript, as every file was read before ADR 5: much of what is written in
/// Flow parses so. Whether a file is a module is read off the file.
fn source_types_of(file: &str) -> (SourceType, Option<SourceType>) {
    let ts = SourceType::unambiguous().with_typescript(true);

    if JAVASCRIPT.iter().any(|ending| file.ends_with(ending)) {
        (SourceType::unambiguous().with_jsx(true), Some(ts))
    } else {
        (ts.with_jsx(file.ends_with(".tsx")), None)
    }
}

/// Parses one text and reads its facts with the spans they came from. A syntax error does not
/// fail: oxc returns what it could recover, an empty program when it could not, and that is
/// read as it stands. A Svelte component is read through its script blocks alone, each parsed by
/// itself: every candidate for one adds the facts it gives, whichever others give some.
pub fn read_text(file: &str, text: &str) -> ReadFacts {
    let read = |source: &str, around: &Names| {
        parsed(file, source, |parsed| read_program(&parsed.program, around))
    };

    if !is_svelte_component(file) {
        return read(text, &Names::new());
    }
    let groups = script_candidates(text);
    let names = component_names(file, text, &groups);
    let mut facts = ReadFacts::default();
    for group in groups {
        // Candidates that end at one closing tag share text, and may give one fact twice. The
        // outermost comes first, and its reading is kept: it saw the most.
        let mut seen = HashSet::new();
        let shared = group.len() > 1;

        for Candidate { body, .. } in group {
            let start = body.start;
            let found = read(text.get(body).unwrap_or_default(), &names).moved(start);
            let keys: Vec<String> = if shared {
                found.keys().collect()
            } else {
                vec![]
            };
            facts.add(found, &seen);
            seen.extend(keys);
        }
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
/// it holds data.
pub fn parses(file: &str, text: &str) -> bool {
    let reads = |source: &str| parsed(file, source, |parsed| !parsed.fatal_error);

    if !is_svelte_component(file) {
        return reads(text);
    }
    script_candidates(text).into_iter().all(|group| {
        group.iter().all(|one| one.data)
            || group
                .into_iter()
                .any(|one| reads(text.get(one.body).unwrap_or_default()))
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
    fn facts_of(&self, file: &str, text: &str) -> SourceFacts {
        facts_of_text(file, text)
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
        assert!(parses("a.js", "export const a = <b>1</b>;\n"));
        assert!(!parses("a.js", "import { x\n"));
    }
}
