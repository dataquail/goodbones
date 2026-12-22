//! A Svelte component is markup around at most two `<script>` blocks, and only those hold the
//! imports, exports and calls this pack reads. The markup is blanked rather than cut, so an
//! offset into the script text is an offset into the file.
//!
//! This answers as `packages/typescript/src/svelte.ts` does, whose blocks are the matches of
//! `/(<script\b[^>]*>)([\s\S]*?)(<\/script\s*>)/g`, quirks included: the opening tag ends at the
//! first `>`, so a `>` inside an attribute (`generics="T extends Map<K, V>"`) ends it early.
//!
//! The markup is blanked one space per UTF-8 byte, where the oracle blanks one per UTF-16 code
//! unit. Each keeps offsets in its own parser's units: oxc's Rust spans are byte offsets, and
//! oxc-parser's JavaScript ones count UTF-16 code units. The blanks are whitespace either way,
//! so the facts do not change.

pub fn is_svelte_component(file: &str) -> bool {
    file.ends_with(".svelte")
}

const OPEN: &str = "<script";
const CLOSE: &str = "</script";

/// A JavaScript `\w` outside unicode mode.
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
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

/// One match of the block pattern: where the body starts and ends, and where the closing tag
/// ends.
struct Block {
    body: usize,
    close: usize,
    end: usize,
}

/// The first `</script\s*>` at or after `from`: its start and its end.
fn closing_tag(text: &str, from: usize) -> Option<(usize, usize)> {
    let mut at = from;

    loop {
        let start = at + text.get(at..)?.find(CLOSE)?;
        let after = start + CLOSE.len();
        let rest = text.get(after..)?;
        let spaces: usize = rest
            .chars()
            .take_while(|&c| is_js_space(c))
            .map(char::len_utf8)
            .sum();

        if rest.get(spaces..)?.starts_with('>') {
            return Some((start, after + spaces + 1));
        }
        at = after;
    }
}

/// The first block at or after `from`, as the global regex's next `exec` finds it.
fn next_block(text: &str, from: usize) -> Option<Block> {
    let mut at = from;

    loop {
        let open = at + text.get(at..)?.find(OPEN)?;
        let after = open + OPEN.len();
        let rest = text.get(after..)?;
        // `\b` after `t`: the next character is no word character, or there is none.
        let bounded = rest.chars().next().is_none_or(|c| !is_word(c));

        if bounded {
            // `[^>]*>`: the opening tag ends at the first `>`. With none, nothing later matches.
            let body = after + rest.find('>')? + 1;
            // `[\s\S]*?` then the closing tag: the first one after the opening tag. With none,
            // no later opening tag has one either.
            let (close, end) = closing_tag(text, body)?;

            return Some(Block { body, close, end });
        }
        at = after;
    }
}

/// Every character but a line break turned to a space, one per UTF-8 byte, so a span oxc reads
/// in the script text is the same byte range in the file.
fn blank(text: &str, into: &mut String) {
    for c in text.chars() {
        if c == '\n' {
            into.push('\n');
        } else {
            for _ in 0..c.len_utf8() {
                into.push(' ');
            }
        }
    }
}

/// The component's script blocks, with every other character blanked.
pub fn script_of_svelte_component(text: &str) -> String {
    let mut script = String::with_capacity(text.len());
    let mut consumed = 0;
    let mut from = 0;

    while let Some(block) = next_block(text, from) {
        blank(
            text.get(consumed..block.body).unwrap_or_default(),
            &mut script,
        );
        script.push_str(text.get(block.body..block.close).unwrap_or_default());
        // The closing tag is left unconsumed, and blanked with the markup after it.
        consumed = block.close;
        from = block.end;
    }

    blank(text.get(consumed..).unwrap_or_default(), &mut script);
    script
}

#[cfg(test)]
mod tests {
    use super::script_of_svelte_component;

    #[test]
    // Expected values are the oracle's (`scriptOfSvelteComponent`) for the same input.
    fn keeps_both_script_blocks_and_blanks_the_markup() {
        let text = "<script module>\nexport const a = 1;\n</script>\n<script lang=\"ts\">\nimport x from \"./x\";\n</script >\n<p>{x}</p>\n";
        let script = script_of_svelte_component(text);

        assert_eq!(script.len(), text.len());
        assert_eq!(
            script,
            "               \nexport const a = 1;\n         \n                  \nimport x from \"./x\";\n          \n          \n"
        );
    }

    #[test]
    fn ends_the_opening_tag_at_the_first_angle_bracket() {
        let text = "<script lang=\"ts\" generics=\"T extends Map<K, V>\">\nlet a: T;\n</script>";
        assert_eq!(
            script_of_svelte_component(text),
            format!("{}\">\nlet a: T;\n{}", " ".repeat(47), " ".repeat(9)),
        );
    }

    #[test]
    fn needs_a_word_boundary_and_a_closing_tag() {
        assert_eq!(
            script_of_svelte_component("<scripts>a</scripts>"),
            " ".repeat(20)
        );
        assert_eq!(script_of_svelte_component("<script>a"), " ".repeat(9));
    }

    #[test]
    fn blanks_per_utf8_byte() {
        assert_eq!(script_of_svelte_component("é😀"), " ".repeat(6));
    }

    // A span read in the script text is the same byte range in the file, whatever the markup
    // before the script holds.
    #[test]
    fn keeps_a_span_at_its_byte_offset_in_the_file() {
        let text = "<h1>Café 😀</h1>\n<script>import x from \"./x\";</script>";
        let read = crate::read_text("page.svelte", text);
        let span = read.edges.first().unwrap().span;
        let at = text.find("import").unwrap();

        assert_eq!(span.start as usize, at);
        assert_eq!(
            text.get(span.start as usize..span.end as usize),
            Some("import x from \"./x\";")
        );
    }
}
