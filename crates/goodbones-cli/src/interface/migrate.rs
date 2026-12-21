//! `migrate`'s text (`migrate.command.ts`).

use crate::interface::output::lines;
use crate::use_cases::migrate::Migrated;

pub(crate) fn render(migrated: &Migrated) -> String {
    lines(&[
        format!("wrote architecture.yaml from {}.", migrated.from),
        String::new(),
        "Comments were not carried over; port the ones worth keeping by hand.".to_owned(),
        format!(
            "Then delete {}: a repository with two manifests is refused.",
            migrated.from
        ),
    ])
}
