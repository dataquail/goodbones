//! `baseline`'s text (`baseline.command.ts`).

use crate::interface::output::lines;
use crate::use_cases::baseline::Written;

pub(crate) fn render(written: &Written) -> String {
    lines(&[
        format!(
            "{} violations recorded in {}.",
            written.entries, written.path
        ),
        "Each one is debt the policy is carrying. Fixing one means deleting its line.".to_owned(),
    ])
}
