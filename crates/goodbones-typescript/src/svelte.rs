//! A Svelte component is markup around at most two `<script>` blocks, and only those hold the
//! imports, exports and calls this pack reads. The markup is blanked rather than cut, one space
//! per UTF-8 byte, so an offset into the script text is an offset into the file.
//!
//! The blocks are the ones Svelte's own parser takes for the component's (5.61.1 and 4.2.20 agree):
//! a `<script>` at the root of the markup. One in a comment, a string or a `<style>` is no element,
//! and one inside an element or a `{#..}` block is an element like any other. So the markup is read
//! as far as telling those apart needs, and no further: whether the component is valid is Svelte's
//! to say. Where Svelte would refuse it, this reads a script too many sooner than lose one.

pub fn is_svelte_component(file: &str) -> bool {
    file.ends_with(".svelte")
}

/// The elements that have no content, as Svelte lists them. A doctype is one too.
const VOID: [&str; 16] = [
    "area", "base", "br", "col", "command", "embed", "hr", "img", "input", "keygen", "link",
    "meta", "param", "source", "track", "wbr",
];

/// The words an expression goes on after, so that a `/` behind one starts a regex.
const OPERATORS: [&str; 12] = [
    "return",
    "typeof",
    "instanceof",
    "in",
    "new",
    "delete",
    "void",
    "throw",
    "case",
    "await",
    "yield",
    "extends",
];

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

/// The first `</name\s*>` at or after `from`: its start and its end.
fn closing_tag(text: &str, from: usize, name: &str) -> Option<(usize, usize)> {
    let mut at = from;

    loop {
        let start = at + text.get(at..)?.find("</")?;
        let mut scan = Scan {
            text,
            at: start + 2,
        };

        if scan.eat(name) {
            scan.skip_space();
            if scan.eat(">") {
                return Some((start, scan.at));
            }
        }
        at = start + 2;
    }
}

/// What the lexer last read, which is what says whether a `/` divides or starts a regex, and
/// whether a `{` opens a block or an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Last {
    /// An operand is due: a regex, an object.
    Operator,
    /// An operand ended: a division, or the block of what it heads.
    Value,
    /// A statement may start: a regex, a block.
    Statement,
    /// `if`, `for`, `while` or `with`, whose parentheses a statement follows.
    Control,
    /// A `.`, after which every word is a name.
    Dot,
}

/// What an expression has open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nest {
    Paren {
        control: bool,
    },
    Bracket,
    Brace {
        block: bool,
    },
    /// A `${` in a template literal, whose text goes on after its `}`.
    Substitution,
}

/// A place in the text. A reading that answers `None` met what it cannot follow, and may have
/// moved.
#[derive(Debug, Clone, Copy)]
struct Scan<'t> {
    text: &'t str,
    at: usize,
}

impl<'t> Scan<'t> {
    fn rest(&self) -> &'t str {
        self.text.get(self.at..).unwrap_or_default()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, token: &str) -> bool {
        let there = self.rest().starts_with(token);
        if there {
            self.at += token.len();
        }
        there
    }

    fn take_while(&mut self, holds: impl Fn(char) -> bool) -> &'t str {
        let rest = self.rest();
        let end = rest.find(|c| !holds(c)).unwrap_or(rest.len());
        self.at += end;
        rest.get(..end).unwrap_or_default()
    }

    fn skip_space(&mut self) {
        self.take_while(is_js_space);
    }

    fn skip_past(&mut self, token: &str) -> Option<()> {
        self.at += self.rest().find(token)? + token.len();
        Some(())
    }

    /// Past a JavaScript comment, where there is one.
    fn skip_comment(&mut self) -> Option<bool> {
        if self.eat("//") {
            self.take_while(|c| c != '\n');
            Some(true)
        } else if self.eat("/*") {
            self.skip_past("*/").map(|()| true)
        } else {
            Some(false)
        }
    }

    /// Past a string's closing quote, from inside it.
    fn skip_string(&mut self, quote: char) -> Option<()> {
        loop {
            match self.next()? {
                '\\' => {
                    if self.next()? == '\r' {
                        self.eat("\n");
                    }
                }
                '\n' | '\r' => return None,
                c if c == quote => return Some(()),
                _ => {}
            }
        }
    }

    /// Past a regex and its flags, from behind its first `/`.
    fn skip_regex(&mut self) -> Option<()> {
        let mut class = false;

        loop {
            match self.next()? {
                '\\' => {
                    self.next().filter(|&c| c != '\n' && c != '\r')?;
                }
                '\n' | '\r' => return None,
                '[' => class = true,
                ']' => class = false,
                '/' if !class => {
                    self.take_while(is_word);
                    return Some(());
                }
                _ => {}
            }
        }
    }

    /// Past a stretch of a template literal's text: true at its closing backtick, false behind a
    /// `${`.
    fn skip_template(&mut self) -> Option<bool> {
        loop {
            match self.next()? {
                '\\' => {
                    self.next()?;
                }
                '`' => return Some(true),
                '$' if self.eat("{") => return Some(false),
                _ => {}
            }
        }
    }

    /// Past the `}` that ends an expression, from behind its `{`. This knows what may hold a brace
    /// that is not one: strings, template literals, comments and regexes. It keeps its own stack,
    /// so no nesting is too deep for it.
    ///
    /// What a `/` right behind a brace means takes a parser to say: a regex follows the block in
    /// `case 1: {} /a/`, a division the value in `x = class {} / 2`. Where the likelier reading
    /// does not end, the other is tried.
    fn skip_expression(&mut self) -> Option<()> {
        let from = *self;
        let mut doubted = false;

        if self.read_expression(false, &mut doubted).is_some() {
            return Some(());
        }
        *self = from;
        doubted.then_some(())?;
        self.read_expression(true, &mut doubted)
    }

    fn read_expression(&mut self, other: bool, doubted: &mut bool) -> Option<()> {
        let mut nest: Vec<Nest> = Vec::new();
        let mut last = Last::Operator;
        let mut new_line = false;

        loop {
            let from = self.at;
            let space = self.take_while(is_js_space);
            new_line |= space.contains('\n');
            if self.skip_comment()? {
                new_line |= self
                    .text
                    .get(from..self.at)
                    .is_some_and(|comment| comment.contains('\n'));
                continue;
            }

            let mut template = false;
            let c = self.next()?;
            last = match c {
                '\'' | '"' => {
                    self.skip_string(c)?;
                    Last::Value
                }
                '`' => {
                    template = true;
                    Last::Value
                }
                '/' if last == Last::Value => Last::Operator,
                '/' => {
                    self.skip_regex()?;
                    Last::Value
                }
                '(' => {
                    nest.push(Nest::Paren {
                        control: last == Last::Control,
                    });
                    Last::Operator
                }
                '[' => {
                    nest.push(Nest::Bracket);
                    Last::Operator
                }
                '{' => {
                    let block = matches!(last, Last::Statement | Last::Value);
                    nest.push(Nest::Brace { block });
                    if block {
                        Last::Statement
                    } else {
                        Last::Operator
                    }
                }
                ')' => match nest.pop()? {
                    Nest::Paren { control: true } => Last::Statement,
                    Nest::Paren { control: false } => Last::Value,
                    Nest::Bracket | Nest::Brace { .. } | Nest::Substitution => return None,
                },
                ']' => {
                    nest.pop().filter(|&open| open == Nest::Bracket)?;
                    Last::Value
                }
                '}' => match nest.pop() {
                    None => return Some(()),
                    Some(Nest::Brace { block }) => {
                        let after = self.rest().trim_start_matches(is_js_space);
                        let slash = after.starts_with('/');
                        *doubted |= slash;
                        // Nobody starts a regex with a space, and a formatter puts one in a
                        // division.
                        let value = if slash {
                            after.starts_with("/ ") != other
                        } else {
                            !block
                        };
                        if value { Last::Value } else { Last::Statement }
                    }
                    Some(Nest::Substitution) => {
                        template = true;
                        Last::Value
                    }
                    Some(Nest::Paren { .. } | Nest::Bracket) => return None,
                },
                ';' => Last::Statement,
                '.' if self.eat("..") => Last::Operator,
                '.' => Last::Dot,
                '=' if self.eat(">") => Last::Statement,
                // `a++ / 2`: nothing but a name follows a `++` that comes before its operand.
                '+' if self.eat("+") => Last::Value,
                '-' if self.eat("-") => Last::Value,
                // TypeScript's `a! / 2`, where `!/a/.test(b)` negates.
                '!' if last == Last::Value && !new_line && self.peek() != Some('=') => Last::Value,
                c if is_word(c) => {
                    self.at -= c.len_utf8();
                    self.skip_word(last, nest.last().copied())
                }
                _ => Last::Operator,
            };
            new_line = false;

            if template && !self.skip_template()? {
                nest.push(Nest::Substitution);
                last = Last::Operator;
            }
        }
    }

    /// Past a name, a keyword or a number.
    fn skip_word(&mut self, last: Last, within: Option<Nest>) -> Last {
        // `1./2`: a number's dot is its own.
        let number = self.peek().is_some_and(|c| c.is_ascii_digit());
        let word = self.take_while(|c| is_word(c) || (number && c == '.'));

        if last == Last::Dot {
            Last::Value
        } else if matches!(word, "if" | "for" | "while" | "with")
            || (word == "await" && last == Last::Control)
        {
            Last::Control
        } else if matches!(word, "else" | "do") {
            Last::Statement
        } else if OPERATORS.contains(&word)
            || (word == "of" && within == Some(Nest::Paren { control: true }))
        {
            Last::Operator
        } else {
            Last::Value
        }
    }

    fn skip_name(&mut self) -> &'t str {
        self.take_while(|c| !is_js_space(c) && !matches!(c, '/' | '>' | '"' | '\'' | '='))
    }

    /// The end of an opening tag, past its attributes: whether it closes itself.
    fn skip_tag_end(&mut self) -> Option<bool> {
        let closed = self.eat("/");
        self.eat(">").then_some(closed)
    }

    /// Past the attributes of a `<script>` or a `<style>` at the root, and the end of its tag.
    /// They are static: a value is quoted, or runs to a space or a `>`, and a `{` is a character
    /// like any other.
    fn skip_static_attributes(&mut self) -> Option<bool> {
        loop {
            self.skip_space();
            if self.skip_name().is_empty() {
                return self.skip_tag_end();
            }
            // Svelte 4 takes a space before the `=`, and 5 does not.
            self.skip_space();
            if self.eat("=") {
                self.skip_space();
                let quoted = ["\"", "'"].into_iter().any(|quote| {
                    let mut value = *self;
                    let whole = value.eat(quote) && value.skip_past(quote).is_some();
                    if whole {
                        *self = value;
                    }
                    whole
                });
                if !quoted && self.take_while(|c| c != '>' && !is_js_space(c)).is_empty() {
                    return None;
                }
            }
        }
    }

    /// Past the attributes of any other element, and the end of its tag.
    fn skip_attributes(&mut self) -> Option<bool> {
        loop {
            self.skip_space();
            if self.skip_comment()? {
                continue;
            }
            if self.eat("{") {
                self.skip_space();
                self.eat("@attach");
                self.skip_expression()?;
                continue;
            }
            let name = self.skip_name();
            if name.is_empty() {
                return self.skip_tag_end();
            }
            // To Svelte the `<script` behind an unfinished `<div` is an attribute. Nobody means it.
            if name.starts_with('<') {
                return None;
            }
            self.skip_space();
            if self.eat("=") {
                self.skip_space();
                self.skip_value()?;
            }
        }
    }

    /// Past an attribute's value, text and `{..}` in turn.
    fn skip_value(&mut self) -> Option<()> {
        let quote = self.peek().filter(|&c| c == '"' || c == '\'');
        if quote.is_some() {
            self.next();
        } else if self.rest().starts_with("/>") {
            // `<a href=/>`: the slash is the value.
            self.next();
            return Some(());
        }
        let from = self.at;

        loop {
            let ends = match (quote, self.peek()?) {
                (Some(quote), c) => c == quote,
                (None, '"' | '\'' | '=' | '<' | '>' | '`') => true,
                (None, c) => is_js_space(c) || self.rest().starts_with("/>"),
            };
            if ends {
                if quote.is_some() {
                    self.next();
                    return Some(());
                }
                return (self.at > from).then_some(());
            }
            if self.next()? == '{' {
                self.skip_expression()?;
            }
        }
    }

    /// Past a `<textarea>`'s text and its closing tag.
    fn skip_textarea(&mut self) -> Option<()> {
        const CLOSE: &str = "</textarea";

        loop {
            let rest = self.rest();
            let closes = rest
                .get(..CLOSE.len())
                .is_some_and(|tag| tag.eq_ignore_ascii_case(CLOSE))
                && rest
                    .get(CLOSE.len()..)
                    .and_then(|after| after.chars().next())
                    .is_some_and(|c| c == '>' || is_js_space(c));
            if closes {
                return self.skip_past(">");
            }
            if self.next()? == '{' {
                self.skip_expression()?;
            }
        }
    }
}

/// A character of a name, a keyword or a number.
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '_' | '$' | '#' | '\\')
        || (!c.is_ascii() && !is_js_space(c))
}

/// Whether an open element is ended by the element that starts in it, as Svelte has it: after
/// `<p>a<div>b</div>` the markup is back at the root.
fn is_ended_by(open: &str, next: &str) -> bool {
    match open {
        "li" => next == "li",
        "dt" | "dd" => matches!(next, "dt" | "dd"),
        "p" => matches!(
            next,
            "address"
                | "article"
                | "aside"
                | "blockquote"
                | "div"
                | "dl"
                | "fieldset"
                | "footer"
                | "form"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "header"
                | "hgroup"
                | "hr"
                | "main"
                | "menu"
                | "nav"
                | "ol"
                | "p"
                | "pre"
                | "section"
                | "table"
                | "ul"
        ),
        "rt" | "rp" => matches!(next, "rt" | "rp"),
        "optgroup" => next == "optgroup",
        "option" => matches!(next, "option" | "optgroup"),
        "thead" => matches!(next, "tbody" | "tfoot"),
        "tbody" => matches!(next, "tbody" | "tfoot"),
        "tfoot" => next == "tbody",
        "tr" => matches!(next, "tr" | "tbody"),
        "td" | "th" => matches!(next, "td" | "th" | "tr"),
        _ => false,
    }
}

/// Where a script's body starts and ends.
#[derive(Debug, Clone, Copy)]
struct Block {
    body: usize,
    close: usize,
}

/// An element or a `{#..}` block that is open, and how many scripts were found before it.
#[derive(Debug, Clone, Copy)]
struct Open<'t> {
    block: bool,
    name: &'t str,
    before: usize,
}

/// The markup, read from the root down.
struct Markup<'t> {
    scan: Scan<'t>,
    open: Vec<Open<'t>>,
    /// Every script that no closed element holds. One in an element is dropped as that element
    /// closes, not as it is met, so one that nothing closes yet costs the component no script.
    scripts: Vec<Block>,
}

impl<'t> Markup<'t> {
    /// Reads all of it. From what cannot be read as Svelte reads it, a quote or a brace that
    /// nothing closes for one, only the scripts and the comments are told apart.
    fn read(text: &'t str) -> Vec<Block> {
        let mut markup = Self {
            scan: Scan { text, at: 0 },
            open: Vec::new(),
            scripts: Vec::new(),
        };

        while let Some(next) = markup.scan.rest().find(['<', '{']) {
            markup.scan.at += next;
            let from = markup.scan.at;

            if markup.node().is_none() {
                markup.scan.at = from;
                markup.scripts_alone();
                break;
            }
        }
        markup.scripts
    }

    fn node(&mut self) -> Option<()> {
        if self.scan.eat("<!--") {
            self.scan.skip_past("-->")
        } else if self.scan.eat("</") {
            let name = self
                .scan
                .take_while(|c| !is_js_space(c) && !matches!(c, '/' | '>'));
            self.scan.skip_space();
            self.scan.eat(">").then_some(())?;
            self.close(false, name)
        } else if self.scan.eat("<") {
            self.element()
        } else {
            self.scan.next();
            self.tag()
        }
    }

    /// Closes the innermost one of that name with all it holds. Svelte refuses to close one that
    /// is not open.
    fn close(&mut self, block: bool, name: &str) -> Option<()> {
        loop {
            let open = self.open.pop()?;

            if open.block == block && open.name == name {
                self.scripts.truncate(open.before);
                return Some(());
            }
        }
    }

    fn push(&mut self, block: bool, name: &'t str) {
        self.open.push(Open {
            block,
            name,
            before: self.scripts.len(),
        });
    }

    /// `{expression}`, `{#if ..}`, `{:else}`, `{/if}` or `{@html ..}`, from behind the `{`.
    fn tag(&mut self) -> Option<()> {
        self.scan.skip_space();
        let rest = self.scan.rest();
        let closes = rest.starts_with('/') && !rest.starts_with("//") && !rest.starts_with("/*");
        let opens = rest.starts_with('#');
        // The word is the tag's and not the expression's: in `{#if (a) / b}` nothing is a
        // statement.
        let word = if closes || opens || rest.starts_with([':', '@']) {
            self.scan.next();
            self.scan.take_while(|c| c.is_ascii_lowercase())
        } else {
            ""
        };
        if word == "else" {
            self.scan.skip_space();
            self.scan.eat("if");
        }
        self.scan.skip_expression()?;

        if closes {
            self.close(true, word)?;
        } else if opens {
            self.push(true, word);
        }
        Some(())
    }

    /// An element's opening tag, from behind the `<`, and its content where that is not markup.
    fn element(&mut self) -> Option<()> {
        let name = self
            .scan
            .take_while(|c| !is_js_space(c) && !matches!(c, '/' | '>'));
        let raw = matches!(name, "script" | "style");

        if name.is_empty() {
            return None;
        }
        if let Some(open) = self.open.last().copied()
            && !open.block
            && is_ended_by(open.name, name)
        {
            self.close(false, open.name)?;
        }
        if raw && self.open.is_empty() {
            return if name == "script" {
                self.script()
            } else {
                self.scan.skip_static_attributes()?;
                self.raw(name).map(drop)
            };
        }
        if self.scan.skip_attributes()?
            || VOID.contains(&name)
            || name.eq_ignore_ascii_case("!doctype")
        {
            return Some(());
        }
        if raw {
            let block = self.raw(name)?;
            if name == "script" {
                self.scripts.push(block);
            }
        } else if name == "textarea" {
            self.scan.skip_textarea()?;
        } else {
            self.push(false, name);
        }
        Some(())
    }

    /// Past an element whose content is text, from behind its opening tag.
    fn raw(&mut self, name: &str) -> Option<Block> {
        let body = self.scan.at;
        let (close, end) = closing_tag(self.scan.text, body, name)?;
        self.scan.at = end;
        Some(Block { body, close })
    }

    /// The component's own script, from behind its name. A tag that is not written as Svelte reads
    /// one ends at its first `>`: with a quote left open, that is where its author ended it.
    fn script(&mut self) -> Option<()> {
        let from = self.scan;

        if let Some(closed) = self.scan.skip_static_attributes() {
            // `<script src="./a.ts" />` is a preprocessor's, and has no body.
            if closed {
                return Some(());
            }
            if let Some(block) = self.raw("script") {
                self.scripts.push(block);
                return Some(());
            }
        }
        self.scan = from;
        self.scan.skip_past(">")?;
        let block = self.raw("script")?;
        self.scripts.push(block);
        Some(())
    }

    /// Every script from here on, wherever it stands but in a comment. The first that does not end
    /// is the last: no closing tag comes after it.
    fn scripts_alone(&mut self) {
        let mut comments = true;

        while let Some(next) = self.scan.rest().find('<') {
            self.scan.at += next;
            if comments && self.scan.eat("<!--") {
                comments = self.scan.skip_past("-->").is_some();
                continue;
            }
            self.scan.next();
            let named = self.scan.eat("script")
                && self
                    .scan
                    .peek()
                    .is_none_or(|c| is_js_space(c) || matches!(c, '/' | '>'));
            if named && self.script().is_none() {
                return;
            }
        }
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

    for block in Markup::read(text) {
        blank(
            text.get(consumed..block.body).unwrap_or_default(),
            &mut script,
        );
        script.push_str(text.get(block.body..block.close).unwrap_or_default());
        // The closing tag is blanked with the markup after it.
        consumed = block.close;
    }

    blank(text.get(consumed..).unwrap_or_default(), &mut script);
    script
}

#[cfg(test)]
mod tests {
    use super::script_of_svelte_component;

    /// What is read of a component, with the blanks around it gone.
    fn read(text: &str) -> String {
        let script = script_of_svelte_component(text);
        assert_eq!(script.len(), text.len(), "{text}");
        script.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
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
    fn reads_an_opening_tag_by_its_attributes() {
        for tag in [
            "<script lang=\"ts\" generics=\"T extends Map<K, V>\">",
            "<script lang='ts' generics='T extends \"a>\" | Map<K, V>'>",
            "<script\n  lang=\"ts\"\n  generics=\"T extends Map<\n    K, V>\"\n>",
            "<script lang= \"ts\" data-x=\"it's >\">",
            "<script lang=ts data-x={a} data-y=b/>",
            "<script module>",
        ] {
            assert_eq!(read(&format!("{tag}let a;</script\n>")), "let a;", "{tag}");
        }
    }

    // Svelte refuses each of these.
    #[test]
    fn ends_a_tag_it_cannot_read_at_the_first_angle_bracket() {
        let body = "\nimport a from \"a\";\n</script>";
        for tag in ["<script lang=\"ts>", "<script lang=>", "<script / >"] {
            assert_eq!(
                read(&format!("{tag}{body}")),
                "import a from \"a\";",
                "{tag}"
            );
        }
        assert_eq!(read("<script src=\"a.ts\" /><script>a</script>"), "a");
        assert_eq!(read("<script lang=\"ts\""), "");
    }

    #[test]
    fn reads_the_scripts_at_the_root_alone() {
        for markup in [
            "<!-- <script>x</script> -->",
            "<!-- <script> -->",
            "<div><script>x</script></div>",
            "<svelte:head><script type=\"application/ld+json\">{\"a\": 1}</script></svelte:head>",
            "<svelte:head><script src=https://x.js/></svelte:head>",
            "{#if a}<script>x</script>{:else}<b>c</b>{/if}",
            "<p title=\"<script>\" {...{ a: '<script>' }} // it's\n>x</p>",
            "<style>/* <script> ' { */</style>",
            "<textarea><script></textarea>",
            "{@html `<script>${`}`}</div>`}",
            "<br><input a={a > b}><Foo href=/a/ /><!DOCTYPE html>",
            // Each `<div>` ends the `<p>` before it, and a `<li>` the one before.
            "<p><script>x</script><div>a</div>",
            "<ul><li>a<li>b</ul>",
        ] {
            let text = format!("{markup}\n<script>a</script>\n{markup}");
            assert_eq!(read(&text), "a", "{markup}");
        }
        assert_eq!(read("<SCRIPT>a</SCRIPT>"), "");
    }

    // A regex taken for a division, or the other way round, runs on into the script.
    #[test]
    fn tells_a_regex_from_a_division() {
        for expression in [
            "(a) / 2 + '<'",
            "a[0] / b / c",
            "({ a }) / 2",
            "a.return / 2",
            "1./2",
            "a++ / 2",
            "a! / 2",
            "of / 2",
            "/[/'\"}]/.test(a)",
            "a && /'/.test(b)",
            "!/}/.test(a)",
            "a !== /'/",
            "{...typeof /{/}",
            "() => /'/",
            "() => { return /\"/ }",
            "() => { if (a) /'/.test(b); (a) / 2 }",
            "() => { for (const b of /'/.exec(a)) a / 2 }",
            "() => { if (a) {} /'}/.test(b) }",
            "() => { a: { b } /'/ }",
            "() => { a = class {} / 2 }",
            "() => { let a = b\n!/'/.test(a) }",
            "a /* } ' */ / 2 // } '\n",
        ] {
            for text in [
                format!("{{{expression}}}</p><script>a</script>")
                    .replace("{{...", "<p {...")
                    .replace("}}</p>", "}></p>"),
                format!("<p a={{{expression}}} {{@attach {expression}}}></p><script>a</script>"),
                format!("{{#if {expression}}}</p>{{/if}}<script>a</script>").replace("</p>", ""),
            ] {
                assert_eq!(read(&text), "a", "{text}");
            }
        }
        // The word of a tag is not JavaScript's `if`, whose parentheses a regex may follow.
        assert_eq!(read("{#if (a) / b > '/'}{/if}<script>a</script>"), "a");
    }

    // Svelte refuses each of these, and an editor sees them at every other key.
    #[test]
    fn loses_no_script_to_markup_that_does_not_end() {
        for markup in [
            "<!-- a",
            "<div",
            "<div>",
            "<div class=\"a>",
            "{a",
            "{'a}",
            "{`${a}",
            "{#if a}",
            "</div>",
            "a < b",
            "<style>",
            "<textarea>",
        ] {
            assert_eq!(
                read(&format!("{markup}\n<script>a</script>")),
                "a",
                "{markup}"
            );
        }
        // A comment that does end is still one.
        assert_eq!(
            read("{'a}<!-- <script>x</script> --><script>a</script>"),
            "a"
        );
    }

    // Each of these once took a time that grows with the square of the text.
    #[test]
    fn reads_what_never_ends_in_one_pass() {
        for unit in ["<", "<!--", "{", "<a b={", "<a><b", "<script a='"] {
            let text = unit.repeat(200_000);
            assert_eq!(read(&text), "", "{unit}");
        }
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
