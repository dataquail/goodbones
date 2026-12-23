//! What `browse` was asked (`packages/browser/src/main.ts`).

pub(crate) const SERVE_USAGE: &str =
    "browse [<root>...] [--port <n>] [--host <h>] [--open] [--no-nudge]";
pub(crate) const BUILD_USAGE: &str = "browse build --out <dir> [<root>...] [--no-nudge]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BrowseArgs {
    Serve(ServeArgs),
    /// `browse build`: a static export.
    Build {
        out: String,
        roots: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServeArgs {
    pub roots: Vec<String>,
    pub host: String,
    pub port: u16,
    pub open: bool,
    /// Whether to run git for what the working tree owes.
    pub nudge: bool,
}

/// The arguments after `browse`.
pub(crate) fn parse_browse_args(rest: &[String]) -> Result<BrowseArgs, String> {
    let (is_build, rest) = match rest.split_first() {
        Some((one, rest)) if one == "build" => (true, rest),
        _ => (false, rest),
    };
    let (mut out, mut host, mut port) = (None, None, None);
    let (mut open, mut nudge, mut roots) = (false, true, Vec::new());
    let mut rest = rest.iter();
    while let Some(one) = rest.next() {
        // As the campaign verbs take a value flag: beside its value, or joined to it.
        let (flag, joined) = match one.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value)),
            _ => (one.as_str(), None),
        };
        let held = match flag {
            "--out" if is_build => &mut out,
            "--host" if !is_build => &mut host,
            "--port" if !is_build => &mut port,
            "--open" if !is_build && joined.is_none() => {
                open = true;
                continue;
            }
            // An export never carries the nudge, so there this asks for what is done anyway.
            "--no-nudge" if joined.is_none() => {
                nudge = false;
                continue;
            }
            _ if one.starts_with('-') => {
                return Err(format!(
                    "unknown flag {one}. Try: {SERVE_USAGE} | {BUILD_USAGE}"
                ));
            }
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
    if is_build {
        let out = out.ok_or_else(|| {
            format!("browse build needs --out <dir>. Try: {SERVE_USAGE} | {BUILD_USAGE}")
        })?;
        return Ok(BrowseArgs::Build { out, roots });
    }
    let port = match port {
        // Digits alone: `parse` takes a `+` too.
        Some(text) => Some(&text)
            .filter(|text| text.bytes().all(|one| one.is_ascii_digit()))
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| format!("--port needs a number from 0 to 65535, not {text}"))?,
        None => 4321,
    };
    Ok(BrowseArgs::Serve(ServeArgs {
        roots,
        host: host.unwrap_or_else(|| "127.0.0.1".to_owned()),
        port,
        open,
        nudge,
    }))
}

#[cfg(test)]
mod tests {
    use super::{BrowseArgs, ServeArgs, parse_browse_args};

    fn parse(line: &str) -> Result<BrowseArgs, String> {
        let argv: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        parse_browse_args(&argv)
    }

    fn served(line: &str) -> ServeArgs {
        match parse(line).unwrap() {
            BrowseArgs::Serve(args) => args,
            BrowseArgs::Build { .. } => panic!("{line} is served"),
        }
    }

    #[test]
    fn it_serves_unless_told_to_build() {
        let plain = ServeArgs {
            roots: vec!["packages".to_owned()],
            host: "127.0.0.1".to_owned(),
            port: 4321,
            open: false,
            nudge: true,
        };
        assert_eq!(served(""), plain);
        assert_eq!(
            served("src --port 80 --host=0.0.0.0 lib --open --no-nudge"),
            ServeArgs {
                roots: vec!["src".to_owned(), "lib".to_owned()],
                host: "0.0.0.0".to_owned(),
                port: 80,
                open: true,
                nudge: false,
            }
        );
        assert_eq!(served("--port=0").port, 0);
        assert_eq!(served("src build").roots, ["src", "build"]);
    }

    #[test]
    fn a_build_reads_its_folder_and_the_roots() {
        let built = |out: &str, roots: &[&str]| {
            Ok(BrowseArgs::Build {
                out: out.to_owned(),
                roots: roots.iter().map(|one| (*one).to_owned()).collect(),
            })
        };
        assert_eq!(
            parse("build --out site src lib --no-nudge"),
            built("site", &["src", "lib"])
        );
        assert_eq!(parse("build --out=a"), built("a", &["packages"]));
    }

    #[test]
    fn what_it_does_not_know_is_refused() {
        let refused = |line: &str| parse(line).unwrap_err();
        assert!(refused("build").contains("needs --out <dir>"));
        assert_eq!(refused("build --out --no-nudge"), "--out needs a value");
        assert_eq!(refused("build --out="), "--out needs a value");
        assert_eq!(refused("--port"), "--port needs a value");
        assert_eq!(refused("--host --open"), "--host needs a value");
        for port in ["65536", "-1", "+80", "http"] {
            let said = refused(&format!("--port {port}"));
            assert!(said.starts_with("--port needs a number"), "{said}");
        }
        for line in [
            "build --port 1",
            "build --page a",
            "--out a",
            "--open=yes",
            "--no-nudge=x",
            "-h",
        ] {
            assert!(refused(line).starts_with("unknown flag -"), "{line}");
        }
    }
}
