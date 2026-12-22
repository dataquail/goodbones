//! What `campaigns …` and `objectives …` were asked, read off argv as
//! `packages/cli/src/campaigns/verbs.ts` reads it.

use goodbones_core::kernel::js_text::is_js_whitespace;

/// The flags whose next argument is their value, whatever it is.
const VALUE_FLAGS: [&str; 10] = [
    "--reason",
    "--by",
    "--holdouts",
    "--entries",
    "--sector",
    "--campaign",
    "--evidence",
    "--base",
    "--since",
    "--hotfix",
];

const CAMPAIGN_SUBCOMMANDS: [&str; 6] = ["status", "attest", "note", "history", "clear", "concede"];

/// `--flag=value`, for a value flag, as the two arguments `--flag value`: read as an unknown
/// flag, `--base=main` compared with HEAD and passed the gate. Split at the first `=`, so a value
/// may hold one; `--base=` leaves an empty value, which [`Argv::missing_value`] refuses.
pub(crate) fn split_value_flags(argv: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(argv.len());
    for one in argv {
        match one.split_once('=') {
            Some((flag, value)) if VALUE_FLAGS.contains(&flag) => {
                out.push(flag.to_owned());
                out.push(value.to_owned());
            }
            _ => out.push(one.clone()),
        }
    }
    out
}

/// The verbs the family shipped with, refused by name: each has a new name or no place.
const RETIRED: [(&str, &str); 3] = [
    (
        "init",
        "`campaigns init` is gone: `objectives clear <campaign>` writes a first ledger, recording each sector's initial.",
    ),
    ("prune", "`campaigns prune` is now `objectives clear`."),
    ("allow", "`campaigns allow` is now `objectives concede`."),
];

/// What a retired subcommand is refused with.
pub(crate) fn retired(subcommand: &str) -> Option<&'static str> {
    RETIRED
        .iter()
        .find(|(name, _)| *name == subcommand)
        .map(|(_, sentence)| *sentence)
}

/// The arguments after the command.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Argv<'a>(pub &'a [String]);

impl<'a> Argv<'a> {
    pub(crate) fn has(self, flag: &str) -> bool {
        self.0.iter().any(|one| one == flag)
    }

    /// The argument after the flag's first use; none when it is missing or another `--flag`.
    pub(crate) fn flag(self, flag: &str) -> Option<&'a str> {
        let at = self.0.iter().position(|one| one == flag)?;
        self.0
            .get(at + 1)
            .map(String::as_str)
            .filter(|value| !value.starts_with("--"))
    }

    /// The first value flag with no value after it: missing, empty, or another `--flag`. Read as
    /// absent, `--base --main` would compare with HEAD and pass the gate, so it is refused
    /// instead. A flag's value is stepped over, so `--reason --by` names `--reason` alone.
    pub(crate) fn missing_value(self) -> Option<&'a str> {
        let mut rest = self.0.iter();
        while let Some(one) = rest.next() {
            if !VALUE_FLAGS.contains(&one.as_str()) {
                continue;
            }
            match rest.next() {
                Some(value) if !value.is_empty() && !value.starts_with("--") => {}
                _ => return Some(one.as_str()),
            }
        }
        None
    }

    /// `--holdouts`, or its older name, as a list.
    pub(crate) fn holdouts(self) -> Option<Vec<String>> {
        let named = self.flag("--holdouts").or_else(|| self.flag("--entries"))?;
        Some(
            named
                .split(',')
                .map(|one| one.trim_matches(is_js_whitespace).to_owned())
                .collect(),
        )
    }

    /// The arguments that are no flag and no flag's value.
    fn positionals(self) -> Vec<&'a str> {
        let mut out = Vec::new();
        let mut rest = self.0.iter();
        while let Some(one) = rest.next() {
            if VALUE_FLAGS.contains(&one.as_str()) {
                rest.next();
            } else if !one.starts_with("--") {
                out.push(one.as_str());
            }
        }
        out
    }
}

fn owned(all: &[&str]) -> Vec<String> {
    all.iter().map(|one| (*one).to_owned()).collect()
}

/// `campaigns [<subcommand> <its arguments>] [roots…]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CampaignArgs {
    pub subcommand: Option<String>,
    pub args: Vec<String>,
    pub roots: Vec<String>,
}

pub(crate) fn campaign_args_of(argv: Argv<'_>, ids: &[&str]) -> CampaignArgs {
    let positional = argv.positionals();
    let Some((first, rest)) = positional.split_first() else {
        return CampaignArgs::default();
    };
    if retired(first).is_none() && !CAMPAIGN_SUBCOMMANDS.contains(first) {
        return CampaignArgs {
            roots: owned(&positional),
            ..CampaignArgs::default()
        };
    }
    let named = |name: &str| ids.contains(&name);
    let taken = match (*first, rest.first()) {
        ("attest" | "note", _) => rest.len().min(2),
        ("history", Some(second)) if named(second) => 1,
        ("clear" | "concede", Some(second))
            if named(second.split('/').next().unwrap_or_default()) =>
        {
            1
        }
        _ => 0,
    };
    let (args, roots) = rest.split_at_checked(taken).unwrap_or((&[], rest));
    CampaignArgs {
        subcommand: Some((*first).to_owned()),
        args: owned(args),
        roots: owned(roots),
    }
}

/// `<campaign>[/<objective>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub campaign: String,
    pub objective: Option<String>,
}

/// `objectives (clear | concede) [<campaign>[/<objective>]] [roots…]`. A name no campaign has is
/// read as a root.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ObjectiveArgs {
    pub subcommand: Option<String>,
    pub target: Option<Target>,
    pub roots: Vec<String>,
}

pub(crate) fn objective_args_of(argv: Argv<'_>, ids: &[&str]) -> ObjectiveArgs {
    let positional = argv.positionals();
    let Some((first, rest)) = positional.split_first() else {
        return ObjectiveArgs::default();
    };
    let mut parts = rest.first().copied().unwrap_or_default().split('/');
    let campaign = parts.next().unwrap_or_default();
    let target = (["clear", "concede"].contains(first)
        && !rest.is_empty()
        && ids.contains(&campaign))
    .then(|| Target {
        campaign: campaign.to_owned(),
        objective: parts.next().map(ToOwned::to_owned),
    });
    ObjectiveArgs {
        subcommand: Some((*first).to_owned()),
        roots: owned(
            rest.get(usize::from(target.is_some())..)
                .unwrap_or_default(),
        ),
        target,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(line: &[&str]) -> Vec<String> {
        owned(line)
    }

    #[test]
    fn a_value_flag_is_stepped_over_with_whatever_follows_it() {
        let line = argv(&[
            "note", "--by", "--json", "s", "--reason", "why", "text", "src",
        ]);
        let parsed = campaign_args_of(Argv(&line), &[]);
        assert_eq!(parsed.args, ["s", "text"]);
        assert_eq!(parsed.roots, ["src"]);
        assert_eq!(Argv(&line).flag("--by"), None);
        assert_eq!(Argv(&line).flag("--reason"), Some("why"));
        assert_eq!(Argv(&argv(&["--by"])).flag("--by"), None);
        // One dash is a value.
        assert_eq!(Argv(&argv(&["--base", "-x"])).flag("--base"), Some("-x"));
    }

    #[test]
    fn a_name_no_campaign_has_is_a_root() {
        let parse = |line: &[&str]| objective_args_of(Argv(&argv(line)), &["c"]);
        assert_eq!(parse(&["clear", "src"]).target, None);
        assert_eq!(parse(&["clear", "src", "lib"]).roots, ["src", "lib"]);
        let named = parse(&["clear", "c/o/x", "src"]);
        let target = named.target.unwrap();
        assert_eq!(target.objective.as_deref(), Some("o"));
        assert_eq!(named.roots, ["src"]);
        assert_eq!(
            parse(&["clear", "c/"]).target.unwrap().objective.as_deref(),
            Some("")
        );
        assert_eq!(parse(&["cleer", "c", "src"]).roots, ["c", "src"]);

        let parse = |line: &[&str]| campaign_args_of(Argv(&argv(line)), &["c"]);
        assert_eq!(parse(&["src"]).roots, ["src"]);
        assert_eq!(parse(&["src"]).subcommand, None);
        assert_eq!(parse(&["history", "c", "src"]).args, ["c"]);
        assert_eq!(parse(&["history", "src"]).roots, ["src"]);
        assert_eq!(parse(&["clear", "c/o", "src"]).roots, ["src"]);
        assert_eq!(
            parse(&["prune", "src"]).subcommand.as_deref(),
            Some("prune")
        );
    }

    #[test]
    fn a_value_flag_without_its_value_is_named() {
        let missing = |line: &[&str]| Argv(&argv(line)).missing_value().map(str::to_owned);
        assert_eq!(
            missing(&["status", "--changed", "--base", "--main"]).as_deref(),
            Some("--base")
        );
        assert_eq!(
            missing(&["concede", "--reason"]).as_deref(),
            Some("--reason")
        );
        assert_eq!(
            missing(&["--reason", "--by", "me"]).as_deref(),
            Some("--reason")
        );
        assert_eq!(
            missing(&["--by", "me", "--since"]).as_deref(),
            Some("--since")
        );
        assert_eq!(
            missing(&["--by", "me", "--by", "--json"]).as_deref(),
            Some("--by")
        );
        assert_eq!(missing(&["--base", "-x", "--json", "src"]), None);
        assert_eq!(missing(&["--json", "--changed"]), None);
        assert_eq!(missing(&["--base", ""]).as_deref(), Some("--base"));
    }

    #[test]
    fn a_value_flag_and_its_value_may_be_one_argument() {
        let split = |line: &[&str]| split_value_flags(&argv(line));
        assert_eq!(
            split(&["status", "--base=main", "--reason=a=b", "--json", "src"]),
            [
                "status", "--base", "main", "--reason", "a=b", "--json", "src"
            ]
        );
        assert_eq!(split(&["--frob=x", "a=b"]), ["--frob=x", "a=b"]);
        let line = split(&["--base="]);
        assert_eq!(Argv(&line).missing_value(), Some("--base"));
        let line = split(&["--since=--json"]);
        assert_eq!(Argv(&line).missing_value(), Some("--since"));
        let line = split(&["--base=main", "src"]);
        assert_eq!(Argv(&line).flag("--base"), Some("main"));
    }

    #[test]
    fn holdouts_are_a_list_by_either_name() {
        let line = argv(&["--entries", "a.ts, b.ts"]);
        assert_eq!(Argv(&line).holdouts().unwrap(), ["a.ts", "b.ts"]);
        assert_eq!(Argv(&[]).holdouts(), None);
    }
}
