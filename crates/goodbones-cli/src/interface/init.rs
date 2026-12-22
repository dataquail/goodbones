//! `init`'s text (`init.command.ts`).

use crate::interface::output::lines;

pub(crate) fn render() -> String {
    lines(&[
        "wrote architecture.yaml.".to_owned(),
        String::new(),
        "  architecture check       # what src/ reaches today; add it to the allowlist by name"
            .to_owned(),
        "  architecture coverage    # how much of the tree the policy reaches".to_owned(),
    ])
}
