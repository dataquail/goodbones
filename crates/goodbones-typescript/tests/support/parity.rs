//! Compares the Rust pack with a dump of the TypeScript pack written by
//! `scripts/rust-parity/ts-pack-dump.mjs`: each file's `facts --json` text byte for byte, and each
//! specifier's resolution as a JSON value. Shared by the committed-corpus test and the
//! `ts_pack_parity` example, which runs over any repository.

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::ports::{ModuleResolver, ResolveScope};
use goodbones_typescript::{facts_of_text, make_module_resolver};
use serde_json::{Value, json};

/// The document `packages/cli/src/interface/facts.command.ts` prints: two-space indentation,
/// keys in that order, an absent optional key omitted.
pub(crate) fn facts_json(file: &str, facts: &SourceFacts) -> Result<String, String> {
    let edges: Vec<Value> = facts
        .specifiers
        .iter()
        .map(|specifier| {
            Ok(json!({
                "specifier": specifier,
                "bindings": serde_json::to_value(facts.bindings.get(specifier).cloned().unwrap_or_default())
                    .map_err(|error| error.to_string())?,
            }))
        })
        .collect::<Result<_, String>>()?;

    let document = json!({
        "file": file,
        "edges": edges,
        "memberSites": serde_json::to_value(&facts.member_sites).map_err(|error| error.to_string())?,
        "exportSites": serde_json::to_value(&facts.export_sites).map_err(|error| error.to_string())?,
    });

    serde_json::to_string_pretty(&document).map_err(|error| error.to_string())
}

fn resolution_of(resolver: &dyn ModuleResolver, file: &str, specifier: &str) -> Value {
    match resolver.resolve(file, specifier) {
        Ok(target) => json!({ "specifier": specifier, "target": target }),
        Err(unresolved) => json!({ "specifier": specifier, "unresolved": unresolved.detail }),
    }
}

/// What the pack makes of one file: its facts as `facts --json` prints them, and each specifier's
/// resolution.
pub(crate) fn answer(
    resolver: &dyn ModuleResolver,
    file: &str,
    text: &str,
) -> Result<(String, Value), String> {
    let facts = facts_of_text(file, text);
    let resolutions = facts
        .specifiers
        .iter()
        .map(|specifier| resolution_of(resolver, file, specifier))
        .collect();

    Ok((facts_json(file, &facts)?, resolutions))
}

/// What a comparison found: how many files it read, and each difference, described.
#[derive(Debug, Default)]
pub(crate) struct Report {
    pub files: usize,
    pub differences: Vec<String>,
}

/// Compares every file the dump lists. `read` gives a file's text, repo-relative; when it is
/// `None`, the file's facts are not compared (the dump names a file the caller cannot read).
pub(crate) fn compare(
    dump: &str,
    root_override: Option<&str>,
    read: &dyn Fn(&str, &str) -> Option<String>,
    resolutions: bool,
) -> Result<Report, String> {
    let mut lines = dump.lines();
    let header: Value = serde_json::from_str(lines.next().ok_or("the dump is empty")?)
        .map_err(|error| format!("the dump's header: {error}"))?;
    let root = root_override
        .map(str::to_owned)
        .or_else(|| {
            header
                .get("root")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .ok_or("the dump's header names no root")?;
    let scopes: Vec<ResolveScope> =
        serde_json::from_value(header.get("scopes").cloned().unwrap_or(json!([])))
            .map_err(|error| format!("the dump's scopes: {error}"))?;
    let resolver = make_module_resolver(&root, &scopes).map_err(|error| error.to_string())?;

    let mut report = Report::default();

    for line in lines.filter(|line| !line.trim().is_empty()) {
        let entry: Value =
            serde_json::from_str(line).map_err(|error| format!("a dump line: {error}"))?;
        let file = entry
            .get("file")
            .and_then(Value::as_str)
            .ok_or("a dump line names no file")?;
        let Some(text) = read(&root, file) else {
            report
                .differences
                .push(format!("{file}: could not be read"));
            continue;
        };
        report.files += 1;

        let (actual, answered) = answer(&resolver, file, &text)?;
        let expected = entry
            .get("facts")
            .and_then(Value::as_str)
            .unwrap_or_default();

        if actual != expected {
            report.differences.push(format!(
                "{file}: facts differ\n--- typescript\n{expected}\n--- rust\n{actual}"
            ));
        }

        if resolutions {
            let expected = entry.get("resolutions").cloned().unwrap_or(json!([]));

            if answered != expected {
                report.differences.push(format!(
                    "{file}: resolutions differ\n--- typescript\n{expected:#}\n--- rust\n{answered:#}"
                ));
            }
        }
    }

    Ok(report)
}
