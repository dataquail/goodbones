//! The verbs, each named once. A new one is a variant here, and the compiler then names every
//! place that has to answer for it.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verb {
    Check,
    Test,
    Conformance,
    Baseline,
    Campaigns,
    Objectives,
    Coverage,
    Explain,
    Facts,
    Init,
    Infer,
    Migrate,
    Browse,
}

impl Verb {
    /// Every verb, in the order the help lists them.
    pub(crate) const ALL: [Self; 13] = [
        Self::Check,
        Self::Test,
        Self::Conformance,
        Self::Baseline,
        Self::Campaigns,
        Self::Objectives,
        Self::Coverage,
        Self::Explain,
        Self::Facts,
        Self::Init,
        Self::Infer,
        Self::Migrate,
        Self::Browse,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Test => "test",
            Self::Conformance => "conformance",
            Self::Baseline => "baseline",
            Self::Campaigns => "campaigns",
            Self::Objectives => "objectives",
            Self::Coverage => "coverage",
            Self::Explain => "explain",
            Self::Facts => "facts",
            Self::Init => "init",
            Self::Infer => "infer",
            Self::Migrate => "migrate",
            Self::Browse => "browse",
        }
    }

    pub(crate) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|one| one.name() == name)
    }

    /// Whether it evaluates a campaign, and so reads every `report` one names first.
    pub(crate) fn reads_reports(self) -> bool {
        match self {
            Self::Check
            | Self::Conformance
            | Self::Baseline
            | Self::Campaigns
            | Self::Objectives
            | Self::Explain => true,
            Self::Test
            | Self::Coverage
            | Self::Facts
            | Self::Init
            | Self::Infer
            | Self::Migrate
            | Self::Browse => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Verb;

    #[test]
    fn a_verb_is_known_by_its_name_alone() {
        for verb in Verb::ALL {
            assert_eq!(Verb::named(verb.name()), Some(verb));
        }
        for name in ["", "Check", "checks", "--json"] {
            assert_eq!(Verb::named(name), None);
        }
    }
}
