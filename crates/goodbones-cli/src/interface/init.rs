//! `init`'s text (`init.command.ts`).

use crate::interface::output::lines;

pub(crate) fn render() -> String {
    lines(&[
        "wrote architecture.yaml.".to_owned(),
        String::new(),
        "  goodbones check       # what src/ reaches today; add it to the allowlist by name"
            .to_owned(),
        "  goodbones coverage    # how much of the tree the policy reaches".to_owned(),
    ])
}
