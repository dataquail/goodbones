//! `facts`' text and `--json` (`facts.command.ts`): what the rules selecting a file are
//! evaluated against.

use goodbones_core::kernel::facts::{
    Binding, ExportSite, ItemSite, Limit, MemberSite, MemberSubject, Site, SiteKind,
};
use serde::Serialize;

use crate::domain::text::pad_end;
use crate::interface::output::{json_document, lines};
use crate::use_cases::facts::FileFacts;

#[derive(Serialize)]
struct Edge<'f> {
    specifier: &'f str,
    bindings: &'f [Binding],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document<'f> {
    file: &'f str,
    edges: Vec<Edge<'f>>,
    member_sites: &'f [MemberSite],
    export_sites: &'f [ExportSite],
    /// Keywords, attributes, predicates, strings, names in test code, and every top-level item (ADR 7): only where a pack reads them.
    #[serde(skip_serializing_if = "<[Site]>::is_empty")]
    sites: &'f [Site],
    #[serde(skip_serializing_if = "<[ItemSite]>::is_empty")]
    items: &'f [ItemSite],
    /// What the pack could not read (ADR 3); only a Rust file has any, so a TypeScript file's
    /// document is unchanged.
    #[serde(skip_serializing_if = "<[Limit]>::is_empty")]
    limits: &'f [Limit],
    /// Only where it is so.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unparsed: bool,
}

/// The most characters of a string that the text form writes.
const SHOWN: usize = 60;

/// The start of a string, on one line. It may hold what should not be pasted, so it is never whole
/// where it is long.
fn cut(text: &str) -> String {
    let mut chars = text.chars();
    let start: String = chars
        .by_ref()
        .take(SHOWN)
        .flat_map(char::escape_debug)
        .collect();
    let rest = chars.count();
    if rest == 0 {
        return format!("\"{start}\"");
    }
    format!("\"{start}…\" and {rest} more")
}

/// What only some packs read, each list under its heading, and nothing for one that is empty.
fn items_and_tests(items: &[ItemSite], sites: &[Site]) -> Vec<String> {
    let in_test = |test: bool| if test { ", in test code" } else { "" };
    let mut out = Vec::new();
    if !items.is_empty() {
        out.extend([String::new(), "  items:".to_owned()]);
        out.extend(items.iter().map(|one| {
            format!(
                "    {} {}  ({}{})",
                pad_end(one.item.as_str(), 9),
                one.name,
                one.visibility.map_or("no visibility", |own| own.as_str()),
                in_test(one.test)
            )
        }));
    }
    let list = |heading: &str, of: &dyn Fn(&&Site) -> bool, line: &dyn Fn(&Site) -> String| {
        let mut found = sites.iter().filter(of).map(line).peekable();
        let is_empty = found.peek().is_none();
        let heading = [String::new(), format!("  {heading}:")];
        let heading = heading.into_iter().filter(move |_| !is_empty);
        heading.chain(found).collect::<Vec<_>>()
    };
    let is_value = |one: &&Site| one.kind == Some(SiteKind::Value);
    let word = |one: &Site| {
        let kind = one.kind.map_or("no kind", |kind| kind.as_str());
        format!("    {}  ({kind}{})", one.name, in_test(one.test))
    };
    for subject in [
        MemberSubject::Keywords,
        MemberSubject::Attributes,
        MemberSubject::Cfg,
        MemberSubject::Modules,
    ] {
        out.extend(list(subject.as_str(), &|one| one.subject == subject, &word));
    }
    out.extend(list("values", &is_value, &word));
    let of_holder = |one: &Site| {
        let holder = one.in_.as_deref().unwrap_or("nothing");
        format!("    {}  (in {holder}{})", one.name, in_test(one.test))
    };
    for subject in [MemberSubject::Implementations, MemberSubject::MacroNames] {
        out.extend(list(
            subject.as_str(),
            &|one| one.subject == subject,
            &of_holder,
        ));
    }
    let is_literal = |one: &&Site| one.subject == MemberSubject::Literals;
    out.extend(list("literals", &is_literal, &|one| {
        let kind = one.kind.map_or("no kind", |kind| kind.as_str());
        let holder = one.in_.as_ref();
        let holder = holder.map_or_else(String::new, |holder| format!(" in {holder}"));
        let test = in_test(one.test);
        format!("    {}  ({kind}{holder}{test})", cut(&one.name))
    }));
    let is_name = |one: &&Site| match one.subject {
        MemberSubject::Members | MemberSubject::Calls => true,
        MemberSubject::Keywords
        | MemberSubject::Attributes
        | MemberSubject::Cfg
        | MemberSubject::Modules
        | MemberSubject::Implementations
        | MemberSubject::MacroNames
        | MemberSubject::Literals => false,
    };
    out.extend(list(
        "in test code",
        &|one| is_name(one) && !is_value(one),
        &|one| {
            let holder = one
                .in_
                .as_ref()
                .map_or_else(String::new, |holder| format!("{holder}."));
            let kind = one.kind.map_or_else(
                || one.subject.as_str().to_owned(),
                |kind| format!("{}, {}", one.subject.as_str(), kind.as_str()),
            );
            format!("    {holder}{}  ({kind})", one.name)
        },
    ));
    out
}

pub(crate) fn render(read: &FileFacts, json: bool) -> String {
    let facts = &read.facts;
    let edges: Vec<Edge<'_>> = facts
        .specifiers
        .iter()
        .map(|specifier| Edge {
            specifier,
            bindings: facts.bindings.get(specifier).map_or(&[], Vec::as_slice),
        })
        .collect();
    if json {
        return json_document(&Document {
            file: &read.file,
            edges,
            member_sites: &facts.member_sites,
            export_sites: &facts.export_sites,
            sites: &facts.sites,
            items: &facts.items,
            limits: &facts.limits,
            unparsed: read.unparsed,
        });
    }
    let declared: Vec<&MemberSite> = facts
        .member_sites
        .iter()
        .filter(|site| site.subject == MemberSubject::Members)
        .collect();
    let called: Vec<&MemberSite> = facts
        .member_sites
        .iter()
        .filter(|site| site.subject == MemberSubject::Calls)
        .collect();
    let heading = |empty: bool, name: &str| {
        if empty {
            format!("  {name}: (none)")
        } else {
            format!("  {name}:")
        }
    };

    let mut out = vec![read.file.clone(), String::new()];
    if read.unparsed {
        out.push(
            "  goodbones could not parse this file: what follows is not all it says.".to_owned(),
        );
        out.push(String::new());
    }
    out.push(heading(edges.is_empty(), "edges"));
    for edge in &edges {
        out.push(format!("    {}", edge.specifier));
        if edge.bindings.is_empty() {
            out.push("        (no bindings)".to_owned());
        }
        out.extend(edge.bindings.iter().map(|binding| {
            format!(
                "        {} {}",
                pad_end(binding.kind.as_str(), 9),
                binding.whole_path()
            )
        }));
    }
    out.push(String::new());
    out.push(heading(declared.is_empty(), "members"));
    out.extend(declared.iter().map(|site| {
        format!(
            "    {}.{}  ({})",
            site.in_.as_deref().unwrap_or(""),
            site.name,
            site.declares.map_or("other", |one| one.as_str())
        )
    }));
    out.push(String::new());
    out.push(heading(called.is_empty(), "calls"));
    out.extend(called.iter().map(|site| format!("    {}", site.name)));
    out.push(String::new());
    out.push(heading(facts.export_sites.is_empty(), "exports"));
    out.extend(facts.export_sites.iter().map(|site| {
        format!(
            "    {} {}  ({})",
            pad_end(site.kind.as_str(), 9),
            site.name,
            if site.reexport {
                "re-export"
            } else {
                site.declares.as_str()
            }
        )
    }));
    out.extend(items_and_tests(&facts.items, &facts.sites));
    if !facts.limits.is_empty() {
        out.push(String::new());
        out.push("  limits:".to_owned());
        out.extend(
            facts
                .limits
                .iter()
                .map(|limit| format!("    {}:{}  {}", limit.line, limit.column, limit.reason)),
        );
    }
    lines(&out)
}
