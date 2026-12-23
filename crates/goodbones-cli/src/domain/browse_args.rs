//! What `browse` was asked (`packages/browser/src/main.ts`).

const USAGE: &str = "browse build --out <dir> --page <dir> [<root>...] [--no-nudge]";

/// `browse build`: a static export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrowseArgs {
    pub out: String,
    /// The built page, until the bin carries its own (#277).
    pub page: String,
    pub roots: Vec<String>,
}

/// The arguments after `browse`.
pub(crate) fn parse_browse_args(rest: &[String]) -> Result<BrowseArgs, String> {
    let Some(("build", rest)) = rest.split_first().map(|(one, rest)| (one.as_str(), rest)) else {
        return Err(format!("browse only exports so far. Try: {USAGE}"));
    };
    let (mut out, mut page, mut roots) = (None, None, Vec::new());
    let mut rest = rest.iter();
    while let Some(one) = rest.next() {
        // As the campaign verbs take a value flag: beside its value, or joined to it.
        let (flag, joined) = match one.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value)),
            _ => (one.as_str(), None),
        };
        let held = match flag {
            "--out" => &mut out,
            "--page" => &mut page,
            // An export never carries the nudge, so this asks for what is done anyway.
            "--no-nudge" if joined.is_none() => continue,
            _ if one.starts_with("--") => return Err(format!("unknown flag {one}. Try: {USAGE}")),
            _ => {
                roots.push(one.clone());
                continue;
            }
        };
        match joined.or_else(|| rest.next().map(String::as_str)) {
            Some(value) if !value.is_empty() && !value.starts_with("--") => {
                *held = Some(value.to_owned());
            }
            _ => return Err(format!("{flag} needs a value")),
        }
    }
    if roots.is_empty() {
        roots.push("packages".to_owned());
    }
    let needed = |held: Option<String>, flag: &str| {
        held.ok_or_else(|| format!("browse build needs {flag} <dir>. Try: {USAGE}"))
    };
    Ok(BrowseArgs {
        out: needed(out, "--out")?,
        page: needed(page, "--page")?,
        roots,
    })
}

#[cfg(test)]
mod tests {
    use super::{BrowseArgs, parse_browse_args};

    fn parse(line: &str) -> Result<BrowseArgs, String> {
        let argv: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        parse_browse_args(&argv)
    }

    #[test]
    fn it_reads_the_folders_and_the_roots() {
        let read = parse("build --out site src --page=built lib --no-nudge").unwrap();
        assert_eq!((read.out.as_str(), read.page.as_str()), ("site", "built"));
        assert_eq!(read.roots, ["src", "lib"]);
        assert_eq!(parse("build --out a --page b").unwrap().roots, ["packages"]);
    }

    #[test]
    fn what_it_does_not_know_is_refused() {
        let refused = |line: &str| parse(line).unwrap_err();
        assert!(refused("").contains("browse build --out"));
        assert!(refused("serve").contains("browse build --out"));
        assert!(refused("build --page b").contains("needs --out <dir>"));
        assert!(refused("build --out a").contains("needs --page <dir>"));
        assert_eq!(refused("build --out --page b"), "--out needs a value");
        assert_eq!(refused("build --out="), "--out needs a value");
        assert_eq!(refused("build --page"), "--page needs a value");
        assert!(refused("build --port 1").starts_with("unknown flag --port."));
        assert!(refused("build --no-nudge=x").starts_with("unknown flag --no-nudge=x."));
    }
}
