//! What every presenter writes the same way.

/// `3 files`, `1 file`.
pub fn count(n: usize, noun: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { noun } else { plural })
}

/// [`count`] with a plain `s`.
pub fn count_s(n: usize, noun: &str) -> String {
    count(n, noun, &format!("{noun}s"))
}

fn missing(text: &str, width: usize) -> String {
    " ".repeat(width.saturating_sub(text.encode_utf16().count()))
}

/// `text.padStart(width)`.
pub fn pad_start(text: &str, width: usize) -> String {
    format!("{}{text}", missing(text, width))
}

/// `text.padEnd(width)`.
pub fn pad_end(text: &str, width: usize) -> String {
    format!("{text}{}", missing(text, width))
}

/// `stamp.slice(0, 10)`: the day of an ISO stamp.
pub fn day(stamp: &str) -> String {
    let units: Vec<u16> = stamp.encode_utf16().take(10).collect();
    String::from_utf16_lossy(&units)
}

/// The text as one word of a POSIX shell, for a command that is printed to be run: bare where no
/// shell reads anything into it, and else in single quotes.
pub fn shell_word(text: &str) -> String {
    let is_plain = |one: char| one.is_ascii_alphanumeric() || "_./@%+:,-".contains(one);
    if !text.is_empty() && text.chars().all(is_plain) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// A root as an argument of a command that is printed to be run. One that starts with `--` would be
/// read as a flag and dropped, and the command would walk other roots.
pub fn root_word(root: &str) -> String {
    if root.starts_with("--") {
        shell_word(&format!("./{root}"))
    } else {
        shell_word(root)
    }
}

/// What holds a campaign, as every presenter says it: the count, then each file under it.
pub fn held_lines(unparsed: &[String], indent: &str) -> Vec<String> {
    if unparsed.is_empty() {
        return Vec::new();
    }
    let mut out = vec![format!(
        "{indent}held: goodbones could not parse everything in {}, and what it counts may depend on that, so its numbers are not whole and no ledger of it is written:",
        count_s(unparsed.len(), "file")
    )];
    out.extend(unparsed.iter().map(|file| format!("{indent}  {file}")));
    out
}

#[cfg(test)]
mod tests {
    use super::{root_word, shell_word};

    #[test]
    fn a_word_is_quoted_where_a_shell_would_read_into_it() {
        for bare in ["src", "packages/a-b_c", ".", "../x.y", "@app/a+b"] {
            assert_eq!(shell_word(bare), bare);
        }
        for (text, word) in [
            ("", "''"),
            ("li b", "'li b'"),
            ("src/[slug]", "'src/[slug]'"),
            ("~", "'~'"),
            ("=ls", "'=ls'"),
            ("$HOME", "'$HOME'"),
            ("it's", r"'it'\''s'"),
            ("é", "'é'"),
        ] {
            assert_eq!(shell_word(text), word);
        }
    }

    #[test]
    fn a_root_is_never_read_as_a_flag() {
        for (root, word) in [
            ("--x", "./--x"),
            ("--li b", "'./--li b'"),
            ("./--x", "./--x"),
            ("-x", "-x"),
            ("src", "src"),
            ("li b", "'li b'"),
        ] {
            assert_eq!(root_word(root), word);
        }
    }
}
