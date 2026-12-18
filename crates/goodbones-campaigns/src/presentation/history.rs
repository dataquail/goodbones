//! `campaigns history`, as text (`history.presenter.ts`).

use goodbones_core::kernel::value::js_number;

use super::lines::{count_s, day, pad_end, pad_start};
use crate::modules::detectors::domain::compile::CompiledCampaign;
use crate::modules::ledgers::use_cases::replay_history::HistoryRow;

pub fn render_history(rule: &CompiledCampaign, rows: &[HistoryRow]) -> Vec<String> {
    if rows.is_empty() {
        return vec![format!(
            "{}: no history — no commit has touched its ledgers or the manifest.",
            rule.id
        )];
    }
    let ids = || rule.objectives.iter().map(|one| one.id.as_str());
    let widest = ids().map(|id| id.encode_utf16().count()).max();
    let width = widest.unwrap_or(0).max(4);
    let columns = |cell: &dyn Fn(&str) -> String| -> String {
        let cells: Vec<String> = ids().map(|id| pad_start(&cell(id), width)).collect();
        cells.join("  ")
    };
    let mut out = vec![
        format!("{}: {}", rule.id, count_s(rows.len(), "commit")),
        String::new(),
        format!(
            "  {}  {}  {}  plan",
            pad_end("when", 10),
            pad_end("sha", 10),
            columns(&ToOwned::to_owned)
        ),
    ];
    out.extend(rows.iter().map(|row| {
        format!(
            "  {}  {}  {}  {}  {}",
            day(&row.at),
            row.sha,
            columns(&|id| row
                .counts
                .get(id)
                .map_or("·".to_owned(), |count| js_number(*count))),
            if row.plan_changed { "changed" } else { "" },
            row.subject
        )
    }));
    out
}
