//! A Svelte component is markup around at most two `<script>` blocks, and only those hold the
//! imports, exports and calls this pack reads. This finds where their text may stand.
//!
//! Svelte takes a `<script>` at the root of the markup for the component's own. Telling the root
//! takes a parser of Svelte's templates, JavaScript expressions included, and one that is wrong
//! about where an expression ends loses the script behind it, in silence. So this does not tell:
//! every `<script` is a candidate, in a string or in an element as well, and each is parsed by
//! itself. What is no code gives no facts. A script too many is seen; one that is lost is not.
//!
//! For a component Svelte accepts (5.61.1 and 4.2.20 agree), the text of each of its scripts is
//! among the candidates, but for the bound of [`TRIED`].

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

/// Of the candidates that end at one closing tag, how many are parsed at each side: the first 32
/// and the last 32. It bounds what one reading of a component parses to 64 times the file.
///
/// A candidate is a place where a script's text may start. A tag has one, and two where a quoted
/// value of it holds a `>`. A component loses a script to the bound only with 32 candidates before
/// the script's own and 32 behind it, and no `</script>` between them: 32 tags on each side, or as
/// few as 16 that all have such a value.
const TRIED: usize = 32;

const OPEN: &str = "<script";
const CLOSE: &str = "</script";

pub fn is_svelte_component(file: &str) -> bool {
    file.ends_with(".svelte")
}

/// A JavaScript `\s`: `WhiteSpace` and `LineTerminator`.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

fn rest(text: &str, at: usize) -> &str {
    text.get(at..).unwrap_or_default()
}

/// Where the first character at or after `at` stands that is not one of these.
fn past(text: &str, at: usize, skipped: impl Fn(char) -> bool) -> usize {
    rest(text, at)
        .find(|c| !skipped(c))
        .map_or(text.len(), |found| at + found)
}

/// Whether the `<script` at `at` is a tag's whole name.
fn opens(text: &str, at: usize) -> bool {
    names(text, at, OPEN)
}

/// Whether the tag at `at` is this one, its name written whole.
fn names(text: &str, at: usize, open: &str) -> bool {
    rest(text, at).strip_prefix(open).is_some_and(|after| {
        after.is_empty() || after.starts_with(|c| is_js_space(c) || matches!(c, '/' | '>'))
    })
}

/// Every `</script\s*>`, in order: where it starts and where it ends.
fn closing_tags(text: &str) -> Vec<(usize, usize)> {
    text.match_indices(CLOSE)
        .filter_map(|(start, _)| {
            let end = past(text, start + CLOSE.len(), is_js_space);
            rest(text, end).starts_with('>').then_some((start, end + 1))
        })
        .collect()
}

/// The first closing tag that starts at or after `at`.
fn closing_tag(closing: &[(usize, usize)], at: usize) -> Option<(usize, usize)> {
    closing
        .get(closing.partition_point(|&(start, _)| start < at))
        .copied()
}

/// Where the text of a script may stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub body: Range<usize>,
    /// Whether its tag has a `type` that is no script's, as `application/ld+json`. Its facts are
    /// read like any other's. It is only not expected to parse.
    pub data: bool,
    /// Whether it is certainly a script of the component's own, and code: see [`Head`]. Of any other
    /// that does not parse nobody can tell whether it is one.
    pub own: bool,
    /// Whether it starts at the first `>` of a tag that Svelte ends further on. That such a one is
    /// refused says nothing.
    pub guess: bool,
}

/// An opening tag's end: where the text behind it starts, whether that is data, and whether every
/// attribute is one a script may have. A tag that Svelte refuses has no such place, or attributes
/// that are none: where the `>` is missing, the code behind the tag is read as its attributes, up
/// to the first `>` in it.
#[derive(Debug, Clone, Copy)]
struct TagEnd {
    body: Option<usize>,
    data: bool,
    sound: bool,
}

/// The opening tags, read as Svelte reads one at the root: a value is quoted, or runs to a space
/// or a `>`, and a `{` is a character like any other.
struct Tags<'t> {
    text: &'t str,
    /// Where the tag ends, by each place between two attributes that was met. What follows such a
    /// place does not depend on where the tag began, so no stretch is read for every `<script` in
    /// front of it.
    ends: HashMap<usize, TagEnd>,
}

impl Tags<'_> {
    /// The end of a tag, from behind its name.
    fn end(&mut self, name: usize) -> TagEnd {
        let mut met = Vec::new();
        let mut at = name;

        let mut end = loop {
            at = past(self.text, at, is_js_space);
            if let Some(&known) = self.ends.get(&at) {
                break known;
            }
            let next = self.attribute(at);
            let attribute = next.and_then(|next| self.text.get(at..next));
            met.push((
                at,
                attribute.is_some_and(says_data),
                attribute.is_none_or(is_sound),
            ));
            match next {
                Some(next) if next > at => at = next,
                Some(_) | None => {
                    let closes = next.is_some() && rest(self.text, at).starts_with('>');
                    break TagEnd {
                        body: closes.then_some(at + 1),
                        data: false,
                        sound: closes,
                    };
                }
            }
        };

        for (at, data, sound) in met.into_iter().rev() {
            end.data |= data;
            end.sound &= sound;
            self.ends.insert(at, end);
        }
        end
    }

    /// Where the attribute at `at` ends: at `at` itself where there is none, and `None` where an
    /// `=` has no value.
    fn attribute(&self, at: usize) -> Option<usize> {
        let name = past(self.text, at, |c| {
            !is_js_space(c) && !matches!(c, '/' | '>' | '"' | '\'' | '=')
        });
        // Svelte 4 takes a space before the `=`, and 5 does not.
        let equals = past(self.text, name, is_js_space);

        if name == at || !rest(self.text, equals).starts_with('=') {
            return Some(name);
        }
        let value = past(self.text, equals + 1, is_js_space);
        let quoted = rest(self.text, value)
            .chars()
            .next()
            .filter(|&c| c == '"' || c == '\'')
            .and_then(|quote| rest(self.text, value + 1).find(quote));

        if let Some(length) = quoted {
            return Some(value + length + 2);
        }
        let end = past(self.text, value, |c| c != '>' && !is_js_space(c));
        (end > value).then_some(end)
    }
}

/// The words a declaration or an import starts with. No attribute of a script is named so. `async` is
/// one, and what follows it in a declaration is here.
const DECLARES: [&str; 13] = [
    "export",
    "import",
    "const",
    "let",
    "var",
    "function",
    "class",
    "interface",
    "enum",
    "namespace",
    "declare",
    "abstract",
    "return",
];

/// Whether what was read as an attribute may be one of a script, and is not code that a missing `>`
/// or a quote left open put there. A quoted value with a `>` is one that a quote left open made when
/// it goes on to another line or declares something; that of `generics` may do the first.
fn is_sound(attribute: &str) -> bool {
    let (name, value) = attribute
        .split_once('=')
        .map_or((attribute, ""), |(name, value)| (name, value));
    let name = name.trim_matches(is_js_space);
    let value = value.trim_matches(is_js_space);
    let quoted = value.starts_with(['"', '\'']) && value.len() > 1;

    name.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.'))
        && !DECLARES.contains(&name)
        && if quoted {
            let mut words = value.split(|c: char| !c.is_alphanumeric());
            !value.contains('>')
                || if name == "generics" {
                    // In quotes it is a type, as in `Pick<T, 'export'>`.
                    !value
                        .split(|c| is_js_space(c) || matches!(c, '>' | ';'))
                        .any(|word| word == "export")
                } else {
                    !value.contains('\n') && !words.any(|word| DECLARES.contains(&word))
                }
        } else {
            !value.contains(['"', '\'', '<', '=', '`'])
        }
}

/// Whether an attribute is a `type` that no script has. A script's is empty, `module`, or names a
/// language, as `text/javascript` does.
fn says_data(attribute: &str) -> bool {
    attribute
        .strip_prefix("type")
        .and_then(|after| after.trim_start_matches(is_js_space).strip_prefix('='))
        .is_some_and(|value| {
            let value = value.trim_matches(|c| is_js_space(c) || matches!(c, '"' | '\''));
            let value = value.to_ascii_lowercase();
            !value.is_empty() && value != "module" && !value.contains("script")
        })
}

const OPTIONS: &str = "<svelte:options";

/// Where the `<svelte:options>` at `at` ends, which Svelte takes only empty: `None` where that is
/// not certain. An expression is read over only as far as nothing in it can hide a brace: one with a
/// `/`, which may start a comment or a regex, or with a `${`, is not.
fn options_end(text: &str, at: usize) -> Option<usize> {
    let mut chars = rest(text, at + OPTIONS.len()).char_indices().peekable();
    let base = at + OPTIONS.len();
    let mut depth = 0_usize;

    while let Some((offset, c)) = chars.next() {
        match c {
            '"' | '\'' | '`' => loop {
                match chars.next()?.1 {
                    '\\' if depth > 0 => {
                        chars.next();
                    }
                    '$' if c == '`' => return None,
                    end if end == c => break,
                    _ => {}
                }
            },
            '{' => depth += 1,
            '}' => depth = depth.checked_sub(1)?,
            '/' if depth > 0 => return None,
            '/' if chars.peek().is_some_and(|&(_, next)| next == '>') => {
                return Some(base + offset + 2);
            }
            '>' if depth == 0 => {
                let close = past(text, base + offset + 1, is_js_space);
                let name = rest(text, close).strip_prefix("</svelte:options")?;
                let name = name.trim_start_matches(is_js_space);
                return name.starts_with('>').then(|| text.len() - name.len() + 1);
            }
            _ => {}
        }
    }
    None
}

/// The head of the file: what comes before any other markup than script blocks, comments and
/// `<svelte:options>`. There nothing is open that a `<!--` or a `<script` could be inside of, so
/// each is what it looks like.
#[derive(Debug, Default)]
struct Head {
    comments: Vec<Range<usize>>,
    /// Where the text of each script starts, but for those that hold data.
    scripts: Vec<usize>,
    /// Whether something there does not end: a comment, or a script, not one of data, whose
    /// opening tag has no end or that no tag closes. Svelte refuses each.
    unended: bool,
}

fn head_of(tags: &mut Tags<'_>, closing: &[(usize, usize)]) -> Head {
    let text = tags.text;
    let mut head = Head::default();
    let mut at = 0;

    loop {
        at = past(text, at, is_js_space);
        let next = if let Some(comment) = rest(text, at).strip_prefix("<!--") {
            let end = comment.find("-->").map(|length| at + 4 + length + 3);
            head.comments.extend(end.map(|end| at..end));
            head.unended |= end.is_none();
            end
        } else if opens(text, at) {
            let tag = tags.end(at + OPEN.len());
            let close = tag.body.and_then(|body| closing_tag(closing, body));
            if !tag.data {
                head.scripts.extend(tag.body);
                head.unended |= !tag.sound || close.is_none();
            }
            close.map(|(_, end)| end)
        } else if names(text, at, OPTIONS) {
            options_end(text, at)
        } else {
            None
        };

        match next {
            Some(next) => at = next,
            None => return head,
        }
    }
}

/// Every `<script` that may be one of the component's own: all but those in a comment.
///
/// This is the one place where a script is hidden, so it takes proof. The first is
/// [`Head`]. The second holds anywhere: a `<!--` stands before the `<script` with no `>`
/// and no `}` between the two, and a `-->` comes behind it. Then either
///
/// - the `<!--` starts a comment. It has not ended before the `<script`, since `-->` has a `>`.
/// - or it is inside of something else: an expression, with its strings, templates, regexes and
///   comments; an opening tag, with its quoted values; or the text of a `<style>`, a `<textarea>`
///   or another `<script>`. The way back to the root from an expression takes a `}`, and from a
///   tag or such a text a `>`. There is neither, so the `<script` is still inside of it.
///
/// In both cases it is not at the root. `{"<!--"}` hides nothing: its own `}` comes after.
fn openings(text: &str, head: &[Range<usize>]) -> Vec<usize> {
    let last_end = text.rfind("-->");
    let mut head = head.iter().peekable();
    let mut found = Vec::new();
    let mut before = 0;
    let mut enclosed = false;

    for (at, _) in text.match_indices(OPEN).filter(|&(at, _)| opens(text, at)) {
        let between = text.get(before..at).unwrap_or_default();
        before = at;
        enclosed = match (between.rfind("<!--"), between.rfind(['>', '}'])) {
            (Some(start), Some(way_out)) => start > way_out,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => enclosed,
        };
        while head.next_if(|comment| comment.end <= at).is_some() {}

        let in_head = head.peek().is_some_and(|comment| comment.contains(&at));
        let commented = enclosed && last_end.is_some_and(|end| end > at);
        if !in_head && !commented {
            found.push(at);
        }
    }
    found
}

/// What [`script_candidates`] finds in a component.
#[derive(Debug, Default)]
pub(crate) struct Scripts {
    pub groups: Vec<Vec<Candidate>>,
    /// Whether something at the head of the file does not end, so that a script of the component's
    /// own is not among the candidates, or not as it was meant: see [`Head`].
    pub unended: bool,
    /// Whether further on there is a script tag that starts no text, or text no closing tag ends, or
    /// a `</script>` that nothing opened. It may be the component's own with a slip in it, or text
    /// of an expression.
    pub loose: bool,
}

/// Whether some `</script>` closes nothing: no `<script` stands between it and the one before. One
/// in a comment counts, as its closing tag may be there too.
fn has_stray_close(text: &str, closing: &[(usize, usize)]) -> bool {
    let mut before = 0;
    closing.iter().any(|&(start, end)| {
        let between = text.get(before..start).unwrap_or_default();
        let base = std::mem::replace(&mut before, end);
        !between
            .match_indices(OPEN)
            .any(|(at, _)| opens(text, base + at))
    })
}

/// Where the text of the component's scripts may stand: a group for each closing tag that ends
/// one, holding the candidates that end there, in order.
///
/// A candidate starts where Svelte ends the opening tag, and as well at the first `>`, which is
/// where the author of a tag with a quote left open ended it.
pub(crate) fn script_candidates(text: &str) -> Scripts {
    let closing = closing_tags(text);
    let mut tags = Tags {
        text,
        ends: HashMap::new(),
    };
    let head = head_of(&mut tags, &closing);
    let mut groups: BTreeMap<usize, Vec<(usize, bool, bool)>> = BTreeMap::new();
    let mut bracket = Some(0);
    let mut loose = has_stray_close(text, &closing);

    for at in openings(text, &head.comments) {
        let name = at + OPEN.len();
        // The first `>` behind the tag before may be the first behind this one too.
        if bracket.is_some_and(|body| body <= name) {
            bracket = rest(text, name).find('>').map(|found| name + found + 1);
        }
        let end = tags.end(name);
        let own = end.body.and_then(|body| closing_tag(&closing, body));
        loose |= !end.data && (!end.sound || own.is_none());
        let places = end.body.map(|body| (body, false));
        for (body, guess) in places.into_iter().chain(bracket.map(|body| (body, true))) {
            if let Some((close, _)) = closing_tag(&closing, body) {
                groups
                    .entry(close)
                    .or_default()
                    .push((body, end.data, guess));
            }
        }
    }

    let groups = groups
        .into_iter()
        .map(|(close, mut bodies)| {
            bodies.sort_unstable();
            // One place is code if any of its tags says so: `false` sorts first, and stays.
            bodies.dedup_by_key(|&mut (body, ..)| body);
            let last = bodies.len().saturating_sub(TRIED);
            loose |= last > TRIED;
            bodies
                .into_iter()
                .enumerate()
                .filter(|&(index, _)| index < TRIED || index >= last)
                .map(|(_, (body, data, guess))| Candidate {
                    body: body..close,
                    data,
                    own: head.scripts.contains(&body),
                    guess,
                })
                .collect()
        })
        .collect();
    Scripts {
        groups,
        unended: head.unended,
        loose,
    }
}

#[cfg(test)]
mod tests {
    use goodbones_core::kernel::facts::DeclarationKind;

    use super::{TRIED, script_candidates};
    use crate::{parses, read_text};

    /// What a component imports, in the order it is read.
    fn imports(text: &str) -> Vec<String> {
        let read = read_text("page.svelte", text);
        for edge in &read.edges {
            let written = text.get(edge.span.start as usize..edge.span.end as usize);
            assert!(
                written.is_some_and(|written| written.contains(&edge.specifier)),
                "{written:?} in {text}"
            );
        }
        read.edges.into_iter().map(|edge| edge.specifier).collect()
    }

    const OWN: &str = "<script lang=\"ts\">\nimport \"own\";\n</script>";

    #[test]
    fn reads_both_script_blocks() {
        let text = "<script module>\nimport \"a\";\n</script>\n<script lang=\"ts\">\nimport \"b\";\n</script >\n<p>{x}</p>\n";
        assert_eq!(imports(text), ["a", "b"]);
    }

    fn unparsed(text: &str) -> bool {
        read_text("page.svelte", text).unparsed
    }

    #[test]
    fn a_script_at_the_head_that_does_not_parse_is_said() {
        for text in [
            "<script>const = ;</script><p>a</p>",
            "\n<!-- one --><script lang=\"ts\">const = ;</script>",
            "<script module>const = ;</script><script>let a = 1</script>",
            "<script module>let a = 1</script>\n<script>const = ;</script>",
            // Another language, which goodbones does not read.
            "<script lang=\"coffee\">square = (x) -> x * x</script>",
            // Never closed.
            "<script>let a = 1",
            "<script>let a = 1</script><script>let b = 2",
            "<!-- <script>let a = 1</script>",
            // The opening tag never ends, and what is behind it was read as its attributes.
            "<script module\nexport const a = 1;\n</script>",
            "<script module\nexport const a = (x) => x;\n</script>",
            "<script module\nexport const a = b > c;\n</script>",
            "<script module\nexport type A = B<C>;\n</script>",
            "<script module lang=>\nexport const a = ;\n</script>",
            "<script module lang=\"ts>\nexport const a = \"a\";\n</script>",
            "<script module lang=\"ts>\nexport const a = \"a\", b = \"b\";\n</script>",
            "<script async\nfunction a() {}\n</script>",
            "<script generics=\"T>\nexport const a = \"a\";\n</script>",
            "<script generics=\"T>export const a = \"a\";\n</script>",
            "<script module",
            "<script",
            // Behind what else may stand at the head.
            "<svelte:options runes />\n<script>const = ;</script>",
            "<svelte:options runes={true}></svelte:options >\n<script>const = ;</script>",
            "<svelte:options customElement={{ tag: \"x-}>\", props: { a: {} } }}/><script>const = ;</script>",
        ] {
            assert!(unparsed(text), "{text}");
        }
        assert_eq!(
            imports("<script module>const = ;</script><script>import \"own\"</script>"),
            ["own"]
        );
    }

    // Svelte accepts all but the last two, whose broken script nobody can tell from these.
    #[test]
    fn a_script_that_may_not_be_the_components_own_is_not_said() {
        for text in [
            "",
            "<p>a</p>",
            "<script></script>",
            "<script>let a = 1 // <script>\n</script>",
            "<!-- <script>const = ;</script> --><p>a</p>",
            "<script type=\"application/ld+json\">{\"a\": 1}</script>",
            "<script type=\"text/template\"><b></script><script>let a = 1</script>",
            "<script>let a = 1</script>{@html `<script>${a}</script>`}",
            "<p>{\"<script>\"}</p><script>let a = 1</script>",
            "<svelte:head><script>{a b}</script></svelte:head>",
            "<p>a</p><script>const = ;</script>",
            "<style>p { color: red }</style><script>const = ;</script>",
            // An expression that is not read over for certain.
            "<svelte:options customElement={{ extend: (a) => a / 2 }}/><script>const = ;</script>",
            "<svelte:options runes>",
            "<svelte:optionsx/><script>const = ;</script>",
            "<script lang=\"ts\" generics=\"T extends Map<\n  K, V>\">let a = 1</script>",
            "<script data-x=\"it's >\" data-y={a} lang = ts>let a = 1</script>",
            "<script async src=\"https://x.js\"></script>",
            "<script async>let a = 1</script>",
            "<script lang=\"ts\" generics=\"T extends Pick<A, 'export'>\">let a = 1</script>",
        ] {
            assert!(!unparsed(text), "{text}");
        }
    }

    #[test]
    fn a_component_with_a_slip_that_may_be_in_its_own_script_is_unsure() {
        let unsure = |text: &str| read_text("page.svelte", text).unsure;
        for text in [
            "<p>a</p><script>const = ;</script>",
            "stray <script>const = ;</script>",
            "<p>a</p><script>let a = 1",
            "<p>a</p><script module\nexport const a = (x) => x;\n</script>",
            "<svelte:head><script>{a b}</script></svelte:head>",
            // The name is mistyped: only the closing tag is left to tell.
            "<scrpt module>export const a = 1;</script>",
            "< script module>export const a = 1;</script>",
            "<script>let a = 1</script><scrpt>let b = 1;</script>",
        ] {
            assert!(unsure(text), "{text}");
        }
        for text in [
            "",
            "<p>a</p>",
            "<script>let a = 1 // <script>\n</script><p>a</p>",
            "<p>a</p><script lang=\"ts\" generics=\"T extends Map<K, V>\">let a = 1</script>",
            "<!-- <script>const = ;</script> --><p>a</p>",
            "<p>a</p><!-- <script>const = ;</script> -->",
            "<svelte:head><script type=\"application/ld+json\">{\"a\": 1}</script></svelte:head>",
            "<svelte:head><script src=\"https://x.js\"></script></svelte:head><script>let a</script>",
            "<svelte:head><script async src=\"https://x.js\"></script></svelte:head>",
        ] {
            assert!(!unsure(text), "{text}");
        }
    }

    // Svelte 5 parses each block by itself too (#333).
    #[test]
    fn reads_each_block_by_itself() {
        for first in ["let a = 1", "let a = 1 // one", "const = ;", "let b"] {
            let text = format!("<script module>{first}</script><script>import \"own\"</script>");
            assert_eq!(imports(&text), ["own"], "{first}");
        }
    }

    #[test]
    fn reads_an_opening_tag_by_its_attributes() {
        for tag in [
            "<script lang=\"ts\" generics=\"T extends Map<K, V>\">",
            "<script lang='ts' generics='T extends \"a>\" | Map<K, V>'>",
            "<script\n  lang=\"ts\"\n  generics=\"T extends Map<\n    K, V>\"\n>",
            "<script lang= \"ts\" data-x=\"it's >\">",
            "<script lang=ts data-x={a} data-y=b/>",
            "<script module>",
            // Svelte refuses these.
            "<script lang=\"ts>",
            "<script lang=>",
            "<script / >",
            "<<script lang=\"ts\">",
            "<script src=\"a.ts\" /><script>",
        ] {
            assert_eq!(
                imports(&format!("{tag}\nimport \"own\";</script\n>")),
                ["own"],
                "{tag}"
            );
        }
    }

    #[test]
    fn what_is_no_script_tag_gives_nothing() {
        for text in [
            "<scripts>import \"x\"</scripts>",
            "<SCRIPT>import \"x\"</SCRIPT>",
            "<script>import \"x\"",
            "<script lang=\"ts\"",
            "",
        ] {
            assert!(script_candidates(text).groups.is_empty(), "{text}");
        }
    }

    // Each of these once cost the component its script. Where a `/` divides and where it starts a
    // regex is not asked any more, so the script's own text does not matter either.
    #[test]
    fn no_markup_hides_the_script_behind_it() {
        for markup in [
            "<p title=\"<script>\">x</p>",
            "<style>/* <script> ' { */</style>",
            "<textarea><script></textarea>",
            "{@html `<script>${`}`}</div>`}",
            "<svelte:head><script type=\"application/ld+json\">{\"a\": 1}</script></svelte:head>",
            "<svelte:head><script src=https://x.js/></svelte:head>",
            "<p>{total as Money<USD> / 100}</p>",
            "<p>{@html (() => { if (a) {} / `/.test(b) })()}</p>",
            "{{ a: 1 }/2 + `/`}",
            "<p>{f(() => { let m\n/`/.test(b) })}</p>",
            "{++/`/.lastIndex}",
            "{let f = () => { let m\n/`/.test(b) }}",
            "<p>{a // c\r}</p>",
            "<p>{a // c\u{2028}}</p>",
            "{\"<!--\"}",
            "{'<!-- <p>'}<p title='<!--'>",
            "<style>/* <!-- */</style>",
            // Svelte refuses these, and an editor sees them at every other key.
            "<!-- a",
            "<div",
            "<div class=\"a>",
            "{'a}",
            "{`${a}",
            "a < b",
            "<",
            "<style>",
            "<textarea>",
        ] {
            for script in [
                OWN,
                "<script lang=\"ts\">\nimport \"own\";\nconst close = `})()}`;\n</script>",
            ] {
                for after in [
                    "",
                    "<p>{total / 2}</p>",
                    "\n<style>p { color: red }</style>",
                ] {
                    let text = format!("{markup}\n{script}{after}");
                    assert_eq!(imports(&text), ["own"], "{text}");
                }
            }
        }
        // What only looks like a comment's start may meet a real one's end.
        for markup in [
            "{\"<!--\"}",
            "<p title='<!--'>",
            "<style>/* <!-- */</style>",
        ] {
            let text = format!("{markup}\n{OWN}\n<!-- a -->");
            assert_eq!(imports(&text), ["own"], "{text}");
        }
    }

    #[test]
    fn a_script_in_a_comment_is_not_read() {
        for text in [
            format!("<!-- <script>import \"x\";</script> -->\n{OWN}"),
            format!("{OWN}\n<p>{{'a'}}</p>\n<!-- <script>import \"x\";</script> -->"),
            // At the head of the file, whatever the comment holds.
            format!("<!-- <p>a</p> {{b}} <script>import \"x\";</script> -->\n{OWN}"),
            format!(
                "{OWN}\n<!-- <script>import \"x\";</script>\n<script>import \"y\";</script> -->"
            ),
        ] {
            assert_eq!(imports(&text), ["own"], "{text}");
        }
    }

    // Svelte reads none of these. Leaving them out would take telling where an expression ends.
    #[test]
    fn a_script_too_many_is_read() {
        for text in [
            format!("<div><script>import \"x\";</script></div>\n{OWN}"),
            format!("<svelte:head><script>import \"x\";</script></svelte:head>\n{OWN}"),
            format!("{{#if a}}<script>import \"x\";</script>{{/if}}\n{OWN}"),
            format!("{{@html \"<script>import 'x';</script>\"}}\n{OWN}"),
            format!("<textarea><script>import \"x\";</script></textarea>\n{OWN}"),
            // Behind other markup, a comment is one for certain only up to its first `>` or `}`.
            format!("<p>a</p><!-- <b>a</b> <script>import \"x\";</script> -->\n{OWN}"),
        ] {
            assert_eq!(imports(&text), ["x", "own"], "{text}");
        }
    }

    // The text behind the inner tag parses as well: the same import, at the same place.
    #[test]
    fn a_fact_two_candidates_share_is_read_once() {
        let text = "<script>\nimport \"a\";\n// <script>\nimport \"b\";\nb();\n</script>";
        assert_eq!(
            script_candidates(text).groups.first().map(Vec::len),
            Some(2)
        );
        assert_eq!(imports(text), ["a", "b"]);
        assert_eq!(read_text("page.svelte", text).member_sites.len(), 1);
    }

    #[test]
    fn a_script_is_lost_with_too_many_others_on_both_sides() {
        let read = |before: usize, behind: usize| {
            let text = format!(
                "{}<script>import \"own\";{}</script>",
                "{\"<script>\"}\n".repeat(before),
                "\"<script>\";".repeat(behind)
            );
            imports(&text).len()
        };
        assert_eq!(read(TRIED - 1, 5 * TRIED), 1);
        assert_eq!(read(5 * TRIED, TRIED - 1), 1);
        assert_eq!(read(TRIED, TRIED), 0);

        // A tag with a `>` in a quoted value is two candidates.
        let read_quoted = |each: usize| {
            let mention = "\"<script a='>'>\";\n".repeat(each);
            imports(&format!(
                "{{{mention}}}<script>import \"own\";{mention}</script>"
            ))
            .len()
        };
        assert_eq!(read_quoted(TRIED / 2 - 1), 1);
        assert_eq!(read_quoted(TRIED / 2), 0);
    }

    /// What a component exports, each with what it was declared as.
    fn exports(text: &str) -> Vec<(String, DeclarationKind)> {
        read_text("page.svelte", text)
            .export_sites
            .into_iter()
            .map(|site| (site.name, site.declares))
            .collect()
    }

    #[test]
    fn an_export_sees_what_the_other_block_declares() {
        for (module, own, expected) in [
            (
                "class Store {}",
                "export { Store };",
                DeclarationKind::Class,
            ),
            (
                "const Store = 1;",
                "export { Store };",
                DeclarationKind::Variable,
            ),
            (
                "export { Store };",
                "function Store() {}",
                DeclarationKind::Function,
            ),
            // Its own declaration goes first.
            (
                "class Store {}",
                "let Store; export { Store };",
                DeclarationKind::Variable,
            ),
            // What it imports, no declaration elsewhere explains.
            (
                "class Store {}",
                "import Store from \"a\"; export { Store };",
                DeclarationKind::Other,
            ),
            // Text of a comment declares nothing, though it parses.
            (
                "// <script> class Store {}\nlet a;",
                "export { Store };",
                DeclarationKind::Other,
            ),
            ("let a;", "export { Store };", DeclarationKind::Other),
        ] {
            let text = format!("<script module>{module}</script>\n<script>{own}</script>");
            assert_eq!(exports(&text), [("Store".to_owned(), expected)], "{text}");
        }
        assert_eq!(
            exports("<script module>class A {}</script><script>export default A;</script>"),
            [("default".to_owned(), DeclarationKind::Class)]
        );
    }

    // The text behind the comment's tag is a candidate that does not see what stands before it.
    #[test]
    fn an_export_two_candidates_share_is_the_outermost_ones() {
        for (export, name) in [("export { a };", "a"), ("export default a;", "default")] {
            for tag in ["<script>", "<script lang=\"ts\">", "<script a='>'>"] {
                let text = format!("<script>\nlet a = 1; // usage: {tag}\n{export}\n</script>");
                assert_eq!(
                    exports(&text),
                    [(name.to_owned(), DeclarationKind::Variable)],
                    "{text}"
                );
            }
        }
    }

    // Each of these once took a time that grows with the square of the text.
    #[test]
    fn reads_what_never_ends_in_linear_time() {
        for unit in [
            "{{}/}/\n",
            "{{} /} /",
            "<script a='></script>' ",
            "<",
            "<!--",
            "<!-- <script>",
            "<script ",
            "<script a='",
            "<script a=\"",
            "<script>",
            "<script>//\n",
            "<script></script>",
            "</script",
        ] {
            let text = format!("{}</script>", unit.repeat(400_000 / unit.len()));
            let parsed: usize = script_candidates(&text)
                .groups
                .iter()
                .flatten()
                .map(|one| one.body.len())
                .sum();
            assert!(parsed <= 2 * TRIED * text.len(), "{unit}: {parsed}");
        }
    }

    #[test]
    fn a_component_parses_when_each_closing_tag_ends_a_script_that_does() {
        assert!(parses(
            "a.svelte",
            &format!("<p title=\"<script>\">\n{OWN}")
        ));
        assert!(parses("a.svelte", "<p>a</p>"));
        assert!(!parses("a.svelte", "<script>import { a</script>"));
        // One more is being typed in.
        assert!(!parses(
            "a.svelte",
            "<script module>\nexport const b = 1;\n<script>let a = 1</script>\n<p>a</p>"
        ));
        assert!(!parses(
            "a.svelte",
            "<script>let a = 1</script>\n<script module>\nexport const b"
        ));

        // JSON is not expected to parse, and costs the script beside it nothing.
        for data in [
            "type=\"application/ld+json\"",
            "id=a type='importmap'",
            "type=application/json data-x=\"a>b\"",
        ] {
            let json = format!("<svelte:head><script {data}>{{\"a\": 1}}</script></svelte:head>");
            assert!(parses("a.svelte", &format!("{json}\n{OWN}")), "{data}");
            assert!(
                !parses("a.svelte", &format!("{json}\n<script>import {{ a</script>")),
                "{data}"
            );
        }
        for code in [
            "",
            "type=\"module\"",
            "type=\"text/javascript\"",
            "type",
            "data-type=\"a\"",
        ] {
            assert!(
                !parses("a.svelte", &format!("<script {code}>{{\"a\": 1}}</script>")),
                "{code}"
            );
        }
    }

    // A span is a byte range in the file, whatever the markup before the script holds.
    #[test]
    fn keeps_a_span_at_its_byte_offset_in_the_file() {
        let text = "<h1>Café 😀</h1>\n<script>import x from \"./x\";\nexport { y }; z();</script>";
        let read = read_text("page.svelte", text);
        let written = |span: oxc_span::Span| text.get(span.start as usize..span.end as usize);
        let edge = read.edges.first().unwrap();

        assert_eq!(written(edge.span), Some("import x from \"./x\";"));
        assert_eq!(written(edge.bindings.first().unwrap().span), Some("x"));
        assert!(
            written(read.member_sites.first().unwrap().span)
                .unwrap()
                .contains('z')
        );
        assert!(
            written(read.export_sites.first().unwrap().span)
                .unwrap()
                .contains('y')
        );
    }
}
