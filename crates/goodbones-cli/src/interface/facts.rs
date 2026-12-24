//! `facts`' text and `--json` (`facts.command.ts`): what the rules selecting a file are
//! evaluated against.

use goodbones_core::kernel::facts::{Binding, ExportSite, Limit, MemberSite, MemberSubject};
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
    /// What the pack could not read (ADR 3); only a Rust file has any, so a TypeScript file's
    /// document is unchanged.
    #[serde(skip_serializing_if = "<[Limit]>::is_empty")]
    limits: &'f [Limit],
    /// Only where it is so.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unparsed: bool,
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
                binding.symbol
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
