//! The manifest reader's YAML: YAML 1.2's core schema (`yes` and `on` are strings, `0o17` is
//! octal), merge keys (`<<`), duplicate keys and unknown tags refused, and a line and column for
//! every node, so a decode error can name `packages/core/architecture.yaml:12:5` (ADR 3, "The
//! YAML reader"). `saphyr-parser` reads the events; this composes them into a positioned tree,
//! then into a [`Value`] as the TypeScript engine's `yaml` library (`toJS`) does, and answers a
//! locator over the tree as written.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

use saphyr_parser::{Event, Parser, ScalarStyle, Span, Tag};

use crate::kernel::js_regex::JsRegex;
use crate::kernel::manifest_path::{ManifestLocator, ManifestPosition, Segment};
use crate::kernel::value::{Object, Value, js_number};

/// A document that did not parse, or did not compose: each problem with its position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YamlProblem {
    pub line: usize,
    pub column: usize,
    pub code: &'static str,
    pub message: String,
}

/// What reading a YAML text fails with.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum YamlError {
    /// The text is not YAML the reader accepts; rendered as the TypeScript reader's
    /// "does not parse" list by the manifest reader, which names the file.
    #[error("the manifest does not parse: {} problem(s)", .0.len())]
    Parse(Vec<YamlProblem>),
    /// The text parsed, and turning it into a value failed: an alias to no anchor, a merge of
    /// something that is not a map. The TypeScript reader throws these as plain errors.
    #[error("{0}")]
    Compose(String),
}

/// One parsed document.
pub struct YamlDocument {
    pub value: Value,
    pub locate: ManifestLocator,
}

#[derive(Debug)]
struct Node {
    line: usize,
    column: usize,
    /// Whether the node carries an anchor: yaml registers such a node when it converts it.
    anchored: bool,
    /// Whether the node carries a tag: a set's value must be an untagged null.
    tagged: bool,
    kind: Kind,
}

#[derive(Debug)]
enum Kind {
    Scalar(Scalar),
    Seq(Vec<Rc<Node>>),
    Map(Vec<(Rc<Node>, Rc<Node>)>),
    Alias(Rc<Node>),
    /// `!!binary`: Node's `Buffer`, which reaches the decoder as `{"0": …, "1": …}`.
    Bytes(Vec<u8>),
    /// `!!timestamp`: a `Date`, which reaches the decoder as `{}`.
    Date,
    /// `!!set` and `!!omap`: a `Set` and a `Map`, which reach the decoder as `{}`. yaml still
    /// converts what they hold (a set its keys only), so the aliases in them are counted.
    Opaque {
        pairs: Vec<(Rc<Node>, Rc<Node>)>,
        keys_only: bool,
    },
}

/// A collection's tag, as yaml resolves it: the ones it checks once the collection is read.
#[derive(Debug, Clone, Copy, PartialEq)]
enum CollectionTag {
    Plain,
    Set,
    Omap,
    Pairs,
}

#[derive(Debug, Clone, PartialEq)]
enum Scalar {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    /// A plain, untagged `<<`.
    Merge,
}

fn regex(source: &str) -> Option<JsRegex> {
    JsRegex::new(source).ok()
}

static NULL: LazyLock<Option<JsRegex>> = LazyLock::new(|| regex("^(?:~|[Nn]ull|NULL)?$"));
static BOOL: LazyLock<Option<JsRegex>> =
    LazyLock::new(|| regex("^(?:[Tt]rue|TRUE|[Ff]alse|FALSE)$"));
static INT_OCT: LazyLock<Option<JsRegex>> = LazyLock::new(|| regex("^0o[0-7]+$"));
static INT: LazyLock<Option<JsRegex>> = LazyLock::new(|| regex("^[-+]?[0-9]+$"));
static INT_HEX: LazyLock<Option<JsRegex>> = LazyLock::new(|| regex("^0x[0-9a-fA-F]+$"));
static FLOAT_NAN: LazyLock<Option<JsRegex>> =
    LazyLock::new(|| regex(r"^(?:[-+]?\.(?:inf|Inf|INF)|\.nan|\.NaN|\.NAN)$"));
static FLOAT_EXP: LazyLock<Option<JsRegex>> =
    LazyLock::new(|| regex(r"^[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)[eE][-+]?[0-9]+$"));
static FLOAT: LazyLock<Option<JsRegex>> =
    LazyLock::new(|| regex(r"^[-+]?(?:\.[0-9]+|[0-9]+\.[0-9]*)$"));

/// yaml's `!!timestamp` test (YAML 1.1), which the core schema knows by name.
static TIMESTAMP: LazyLock<Option<JsRegex>> = LazyLock::new(|| {
    regex(
        r"^([0-9]{4})-([0-9]{1,2})-([0-9]{1,2})(?:(?:t|T|[ \t]+)([0-9]{1,2}):([0-9]{1,2}):([0-9]{1,2}(\.[0-9]+)?)(?:[ \t]*(Z|[-+][012]?[0-9](?::[0-9]{2})?))?)?$",
    )
});

/// `Buffer.from(text, "base64")`: both alphabets, anything else skipped, the first `=` ends it,
/// and a trailing sextet too short for a byte is dropped.
fn base64(text: &str) -> Vec<u8> {
    let mut bits: u32 = 0;
    let mut held = 0;
    let mut bytes = Vec::new();
    for one in text.chars() {
        let value = match one {
            'A'..='Z' => u32::from(one) - u32::from('A'),
            'a'..='z' => u32::from(one) - u32::from('a') + 26,
            '0'..='9' => u32::from(one) - u32::from('0') + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            '=' => break,
            _ => continue,
        };
        bits = (bits << 6) | value;
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push(u8::try_from((bits >> held) & 0xff).unwrap_or(0));
        }
    }
    bytes
}

fn matches(pattern: &LazyLock<Option<JsRegex>>, text: &str) -> bool {
    pattern.as_ref().is_some_and(|one| one.test(text))
}

fn radix(digits: &str, base: u32) -> f64 {
    digits.chars().fold(0.0, |total, one| {
        total * f64::from(base) + f64::from(one.to_digit(base).unwrap_or(0))
    })
}

fn decimal(text: &str) -> f64 {
    text.parse::<f64>().unwrap_or(f64::NAN)
}

fn special_float(text: &str) -> f64 {
    if text.ends_with("nan") || text.ends_with("NaN") || text.ends_with("NAN") {
        f64::NAN
    } else if text.starts_with('-') {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    }
}

/// `null`, a boolean, an integer and a float, by the core schema's tests, in its order.
fn resolve_null(text: &str) -> Option<Scalar> {
    matches(&NULL, text).then_some(Scalar::Null)
}

fn resolve_bool(text: &str) -> Option<Scalar> {
    matches(&BOOL, text).then(|| Scalar::Bool(text.starts_with(['t', 'T'])))
}

fn resolve_int(text: &str) -> Option<Scalar> {
    if matches(&INT_OCT, text) {
        return Some(Scalar::Number(radix(text.get(2..).unwrap_or(""), 8)));
    }
    if matches(&INT, text) {
        return Some(Scalar::Number(decimal(text)));
    }
    if matches(&INT_HEX, text) {
        return Some(Scalar::Number(radix(text.get(2..).unwrap_or(""), 16)));
    }
    None
}

fn resolve_float(text: &str) -> Option<Scalar> {
    if matches(&FLOAT_NAN, text) {
        return Some(Scalar::Number(special_float(text)));
    }
    if matches(&FLOAT_EXP, text) || matches(&FLOAT, text) {
        return Some(Scalar::Number(decimal(text)));
    }
    None
}

fn resolve_plain(text: &str) -> Scalar {
    resolve_null(text)
        .or_else(|| resolve_bool(text))
        .or_else(|| resolve_int(text))
        .or_else(|| resolve_float(text))
        .unwrap_or_else(|| Scalar::String(text.to_owned()))
}

/// The tag's full name, as yaml's `directives.tagName` gives it: a verbatim tag as written, a
/// shorthand expanded through its handle.
fn tag_name(tag: &Tag) -> String {
    if tag.handle == "!" {
        format!("!{}", tag.suffix)
    } else {
        format!("{}{}", tag.handle, tag.suffix)
    }
}

const CORE: &str = "tag:yaml.org,2002:";

/// What one scalar's explicit tag resolves to, by yaml's `findScalarTagByName` and the
/// resolvers of the core schema's tags and the YAML 1.1 tags it knows by name.
enum Tagged {
    Resolved(Kind),
    /// No tag answers the name: a warning, and the text as a string.
    Unresolved,
    /// The tag's own resolver refused the text: an error, and the text as a string.
    Refused(&'static str),
}

fn resolve_tagged(text: &str, name: &str) -> Tagged {
    let Some(suffix) = name.strip_prefix(CORE) else {
        return Tagged::Unresolved;
    };
    let scalar = |one: Option<Scalar>| {
        one.map_or(Tagged::Unresolved, |one| {
            Tagged::Resolved(Kind::Scalar(one))
        })
    };
    match suffix {
        "str" => scalar(Some(Scalar::String(text.to_owned()))),
        "null" => scalar(resolve_null(text)),
        "bool" => scalar(resolve_bool(text)),
        "int" => scalar(resolve_int(text)),
        "float" => scalar(resolve_float(text)),
        // yaml resolves the tag whatever its text: a merge key.
        "merge" => scalar(Some(Scalar::Merge)),
        "binary" => Tagged::Resolved(Kind::Bytes(base64(text))),
        "timestamp" if matches(&TIMESTAMP, text) => Tagged::Resolved(Kind::Date),
        "timestamp" => Tagged::Refused("!!timestamp expects a date, starting with yyyy-mm-dd"),
        _ => Tagged::Unresolved,
    }
}

/// What a collection's explicit tag resolves to, by yaml's `composeCollection`: the problem to
/// report, if any, with whether it is a warning.
fn collection_tag(name: &str, map: bool) -> (CollectionTag, Option<(&'static str, String, bool)>) {
    let expected = if map { "map" } else { "seq" };
    let unresolved = || {
        Some((
            "TAG_RESOLVE_FAILED",
            format!("Unresolved tag: {name}"),
            true,
        ))
    };
    let Some(suffix) = name.strip_prefix(CORE) else {
        return (
            CollectionTag::Plain,
            if name == "!" { None } else { unresolved() },
        );
    };
    let known = |collection: &str| {
        Some((
            "BAD_COLLECTION_TYPE",
            format!("{name} used for {expected} collection, but expects {collection}"),
            true,
        ))
    };
    match (suffix, map) {
        ("map", true) | ("seq", false) => (CollectionTag::Plain, None),
        ("set", true) => (CollectionTag::Set, None),
        ("omap", false) => (CollectionTag::Omap, None),
        ("pairs", false) => (CollectionTag::Pairs, None),
        ("set", false) => (CollectionTag::Plain, known("map")),
        ("omap" | "pairs", true) => (CollectionTag::Plain, known("seq")),
        ("binary" | "timestamp", _) => (CollectionTag::Plain, known("scalar")),
        _ => (CollectionTag::Plain, unresolved()),
    }
}

/// `String(value)` of a scalar key, as yaml names a duplicate in an ordered map.
fn js_string(node: &Node) -> Option<String> {
    match &node.kind {
        Kind::Scalar(Scalar::Null) => Some("null".to_owned()),
        Kind::Scalar(Scalar::Bool(value)) => Some(value.to_string()),
        Kind::Scalar(Scalar::Number(value)) => Some(js_number(*value)),
        Kind::Scalar(Scalar::String(text)) => Some(text.clone()),
        Kind::Scalar(Scalar::Merge) => Some("Symbol(<<)".to_owned()),
        _ => None,
    }
}

fn position(span: &Span) -> (usize, usize) {
    (span.start.line(), span.start.col() + 1)
}

fn problem(line: usize, column: usize, code: &'static str, message: &str) -> YamlProblem {
    YamlProblem {
        line,
        column,
        code,
        message: format!("{message} at line {line}, column {column}:"),
    }
}

enum Frame {
    Seq {
        line: usize,
        column: usize,
        anchor: usize,
        tagged: bool,
        tag: CollectionTag,
        items: Vec<Rc<Node>>,
    },
    Map {
        line: usize,
        column: usize,
        anchor: usize,
        tagged: bool,
        tag: CollectionTag,
        pairs: Vec<(Rc<Node>, Rc<Node>)>,
        key: Option<Rc<Node>>,
    },
}

/// Two keys are the same key when their scalars are, type and value.
fn same_key(a: &Node, b: &Node) -> bool {
    match (&resolved(a).kind, &resolved(b).kind) {
        (Kind::Scalar(Scalar::Merge), _) | (_, Kind::Scalar(Scalar::Merge)) => false,
        (Kind::Scalar(Scalar::Number(x)), Kind::Scalar(Scalar::Number(y))) => {
            x == y || (x.is_nan() && y.is_nan())
        }
        (Kind::Scalar(x), Kind::Scalar(y)) => x == y,
        _ => false,
    }
}

/// `Array.prototype.includes` over scalar values: `SameValueZero`.
fn same_value_zero(a: &Node, b: &Node) -> bool {
    match (&a.kind, &b.kind) {
        (Kind::Scalar(Scalar::Number(x)), Kind::Scalar(Scalar::Number(y))) => {
            x == y || (x.is_nan() && y.is_nan())
        }
        (Kind::Scalar(Scalar::Merge), Kind::Scalar(Scalar::Merge)) => false,
        (Kind::Scalar(x), Kind::Scalar(y)) => x == y,
        _ => false,
    }
}

fn resolved(node: &Node) -> &Node {
    match &node.kind {
        Kind::Alias(target) => resolved(target),
        _ => node,
    }
}

struct Composer {
    /// The text, by character, as saphyr's markers count: `!<!>` and `!` are one tag to saphyr.
    source: Vec<char>,
    anchors: Vec<(usize, Rc<Node>)>,
    stack: Vec<Frame>,
    root: Option<Rc<Node>>,
    documents: usize,
    /// yaml's `errors` for the first document, in document order: duplicate keys, then the
    /// second document's start.
    errors: Vec<YamlProblem>,
    /// yaml's `warnings`, which it lists after the errors: tags that do not resolve.
    warnings: Vec<YamlProblem>,
}

impl Composer {
    /// Places a node; a duplicate key is recorded, and composing goes on, as yaml lists every one.
    fn place(&mut self, node: Rc<Node>) {
        match self.stack.last_mut() {
            None => self.root = Some(node),
            Some(Frame::Seq { items, .. }) => items.push(node),
            Some(Frame::Map { pairs, key, .. }) => match key.take() {
                None => {
                    if pairs.iter().any(|(one, _)| same_key(one, &node)) {
                        self.errors.push(problem(
                            node.line,
                            node.column,
                            "DUPLICATE_KEY",
                            "Map keys must be unique",
                        ));
                    }
                    *key = Some(node);
                }
                Some(written) => pairs.push((written, node)),
            },
        }
    }

    fn unresolved_tag(&mut self, line: usize, column: usize, name: &str) {
        self.warnings.push(problem(
            line,
            column,
            "TAG_RESOLVE_FAILED",
            &format!("Unresolved tag: {name}"),
        ));
    }

    /// The tag's full name, or `None` where yaml's `directives.tagName` refuses it: `!<!>` and
    /// `!<!!>`, which saphyr hands over as the non-specific `!` and `!!`.
    fn tag_of(
        &mut self,
        tag: Option<&Tag>,
        span: &Span,
        line: usize,
        column: usize,
    ) -> Option<String> {
        let name = tag_name(tag?);
        if name == "!" || name == "!!" {
            let written: String = self
                .source
                .iter()
                .skip(span.start.index())
                .take(span.end.index().saturating_sub(span.start.index()).max(5))
                .collect();
            let verbatim = format!("!<{name}>");
            if written.contains(&verbatim) {
                self.errors.push(problem(
                    line,
                    column,
                    "TAG_RESOLVE_FAILED",
                    &format!("Verbatim tags aren't resolved, so {verbatim} is invalid."),
                ));
                return None;
            }
        }
        Some(name)
    }

    /// yaml's checks of a `!!set`, `!!omap` or `!!pairs` once the collection is read.
    fn tagged_map(&mut self, line: usize, column: usize, pairs: Vec<(Rc<Node>, Rc<Node>)>) -> Kind {
        let all_null = pairs
            .iter()
            .all(|(_, value)| !value.tagged && matches!(value.kind, Kind::Scalar(Scalar::Null)));
        if all_null {
            return Kind::Opaque {
                pairs,
                keys_only: true,
            };
        }
        self.errors.push(problem(
            line,
            column,
            "TAG_RESOLVE_FAILED",
            "Set items must all have null values",
        ));
        Kind::Map(pairs)
    }

    fn tagged_seq(
        &mut self,
        line: usize,
        column: usize,
        tag: CollectionTag,
        items: Vec<Rc<Node>>,
    ) -> Kind {
        let null = || {
            Rc::new(Node {
                line,
                column,
                anchored: false,
                tagged: false,
                kind: Kind::Scalar(Scalar::Null),
            })
        };
        // yaml's `resolvePairs`: a one-entry map is its pair; anything else is a key with no value.
        let mut pairs = Vec::with_capacity(items.len());
        for item in items {
            match &item.kind {
                Kind::Map(entries) => {
                    if entries.len() > 1 {
                        self.errors.push(problem(
                            line,
                            column,
                            "TAG_RESOLVE_FAILED",
                            "Each pair must have its own sequence indicator",
                        ));
                    }
                    pairs.push(entries.first().map_or_else(
                        || (null(), null()),
                        |(key, value)| (Rc::clone(key), Rc::clone(value)),
                    ));
                }
                _ => pairs.push((item, null())),
            }
        }
        if tag == CollectionTag::Pairs {
            return Kind::Seq(
                pairs
                    .into_iter()
                    .map(|pair| {
                        Rc::new(Node {
                            line,
                            column,
                            anchored: false,
                            tagged: false,
                            kind: Kind::Map(vec![pair]),
                        })
                    })
                    .collect(),
            );
        }
        let mut seen: Vec<&Node> = Vec::new();
        for (key, _) in &pairs {
            if !matches!(key.kind, Kind::Scalar(_)) {
                continue;
            }
            if seen.iter().any(|one| same_value_zero(one, key)) {
                let name = js_string(key).unwrap_or_default();
                self.errors.push(problem(
                    line,
                    column,
                    "TAG_RESOLVE_FAILED",
                    &format!("Ordered maps must not include duplicate keys: {name}"),
                ));
            } else {
                seen.push(key);
            }
        }
        Kind::Opaque {
            pairs,
            keys_only: false,
        }
    }

    fn collection_start(
        &mut self,
        tag: Option<&Tag>,
        span: &Span,
        line: usize,
        column: usize,
        map: bool,
    ) -> CollectionTag {
        let Some(name) = self.tag_of(tag, span, line, column) else {
            return CollectionTag::Plain;
        };
        let (tag, problem_of) = collection_tag(&name, map);
        if let Some((code, message, _)) = problem_of {
            self.warnings.push(problem(line, column, code, &message));
        }
        tag
    }

    fn anchor(&mut self, id: usize, node: &Rc<Node>) {
        if id > 0 {
            self.anchors.push((id, Rc::clone(node)));
        }
    }

    fn event(&mut self, event: Event<'_>, span: &Span) -> Result<(), YamlError> {
        let (line, column) = position(span);
        match event {
            Event::DocumentStart(_) => {
                self.documents += 1;
                if self.documents > 1 {
                    self.errors.push(problem(
                        line,
                        column,
                        "MULTIPLE_DOCS",
                        "Source contains multiple documents; please use YAML.parseAllDocuments()",
                    ));
                }
                Ok(())
            }
            Event::Scalar(text, style, anchor, tag) => {
                let tagged = tag.is_some();
                let name = self.tag_of(tag.as_deref(), span, line, column);
                let kind = match name.as_deref() {
                    Some("!") => Kind::Scalar(Scalar::String(text.to_string())),
                    Some(name) => match resolve_tagged(&text, name) {
                        Tagged::Resolved(kind) => kind,
                        Tagged::Unresolved => {
                            self.unresolved_tag(line, column, name);
                            Kind::Scalar(Scalar::String(text.to_string()))
                        }
                        Tagged::Refused(message) => {
                            self.errors
                                .push(problem(line, column, "TAG_RESOLVE_FAILED", message));
                            Kind::Scalar(Scalar::String(text.to_string()))
                        }
                    },
                    None if style == ScalarStyle::Plain && text == "<<" => {
                        Kind::Scalar(Scalar::Merge)
                    }
                    None if style == ScalarStyle::Plain => Kind::Scalar(resolve_plain(&text)),
                    None => Kind::Scalar(Scalar::String(text.into_owned())),
                };
                let node = Rc::new(Node {
                    line,
                    column,
                    anchored: anchor > 0,
                    tagged,
                    kind,
                });
                self.anchor(anchor, &node);
                self.place(node);
                Ok(())
            }
            Event::SequenceStart(anchor, tag) => {
                let tagged = tag.is_some();
                let tag = self.collection_start(tag.as_deref(), span, line, column, false);
                self.stack.push(Frame::Seq {
                    line,
                    column,
                    anchor,
                    tagged,
                    tag,
                    items: Vec::new(),
                });
                Ok(())
            }
            Event::MappingStart(anchor, tag) => {
                let tagged = tag.is_some();
                let tag = self.collection_start(tag.as_deref(), span, line, column, true);
                self.stack.push(Frame::Map {
                    line,
                    column,
                    anchor,
                    tagged,
                    tag,
                    pairs: Vec::new(),
                    key: None,
                });
                Ok(())
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let node = match self.stack.pop() {
                    Some(Frame::Seq {
                        line,
                        column,
                        anchor,
                        tagged,
                        tag,
                        items,
                    }) => {
                        let kind = match tag {
                            CollectionTag::Plain | CollectionTag::Set => Kind::Seq(items),
                            CollectionTag::Omap | CollectionTag::Pairs => {
                                self.tagged_seq(line, column, tag, items)
                            }
                        };
                        let node = Rc::new(Node {
                            line,
                            column,
                            anchored: anchor > 0,
                            tagged,
                            kind,
                        });
                        self.anchor(anchor, &node);
                        node
                    }
                    Some(Frame::Map {
                        line,
                        column,
                        anchor,
                        tagged,
                        tag,
                        pairs,
                        ..
                    }) => {
                        let kind = if tag == CollectionTag::Set {
                            self.tagged_map(line, column, pairs)
                        } else {
                            Kind::Map(pairs)
                        };
                        let node = Rc::new(Node {
                            line,
                            column,
                            anchored: anchor > 0,
                            tagged,
                            kind,
                        });
                        self.anchor(anchor, &node);
                        node
                    }
                    None => return Ok(()),
                };
                self.place(node);
                Ok(())
            }
            Event::Alias(id) => {
                let target = self
                    .anchors
                    .iter()
                    .rev()
                    .find(|(one, _)| *one == id)
                    .map(|(_, node)| Rc::clone(node))
                    .ok_or_else(|| {
                        YamlError::Compose(
                            "Unresolved alias (the anchor must be set before the alias)".to_owned(),
                        )
                    })?;
                self.place(Rc::new(Node {
                    line,
                    column,
                    anchored: false,
                    tagged: false,
                    kind: Kind::Alias(target),
                }));
                Ok(())
            }
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => Ok(()),
        }
    }
}

fn compose(text: &str) -> Result<Option<Rc<Node>>, YamlError> {
    let mut composer = Composer {
        source: text.chars().collect(),
        anchors: Vec::new(),
        stack: Vec::new(),
        root: None,
        documents: 0,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    for next in Parser::new_from_str(text) {
        // Only the first document is read; yaml reports nothing from the others.
        if composer.documents > 1 {
            break;
        }
        match next {
            Ok((event, span)) => composer.event(event, &span)?,
            Err(error) => {
                let marker = error.marker();
                let (line, column) = (marker.line(), marker.col() + 1);
                let message = unknown_anchor(error.info(), text, marker.index())
                    .unwrap_or_else(|| error.info().to_owned());
                if message.starts_with("Unresolved alias") {
                    return Err(YamlError::Compose(message));
                }
                return Err(YamlError::Parse(vec![problem(
                    line, column, "BAD_YAML", &message,
                )]));
            }
        }
    }
    if composer.errors.is_empty() && composer.warnings.is_empty() {
        return Ok(composer.root);
    }
    let mut problems = composer.errors;
    problems.extend(composer.warnings);
    Err(YamlError::Parse(problems))
}

/// saphyr refuses an alias to no anchor while parsing; the TypeScript reader says so this way,
/// naming the alias, which saphyr's marker points at (by character).
fn unknown_anchor(info: &str, text: &str, at: usize) -> Option<String> {
    if !info.contains("unknown anchor") {
        return None;
    }
    let from_marker: String = text.chars().skip(at).collect();
    let start = if from_marker.starts_with('*') {
        at + 1
    } else {
        let before: String = text.chars().take(at).collect();
        before.rfind('*').map_or(at, |star| {
            before.get(..star).map_or(0, |head| head.chars().count()) + 1
        })
    };
    let name: String = text
        .chars()
        .skip(start)
        .take_while(|one| !one.is_whitespace() && !",[]{}".contains(*one))
        .collect();
    Some(format!(
        "Unresolved alias (the anchor must be set before the alias): {name}"
    ))
}

/// The key a pair is set under in a JavaScript object (`yaml`'s `stringifyKey`).
fn key_string(node: &Node) -> Result<String, YamlError> {
    match &resolved(node).kind {
        Kind::Scalar(Scalar::Null) => Ok(String::new()),
        Kind::Scalar(Scalar::Bool(value)) => Ok(value.to_string()),
        Kind::Scalar(Scalar::Number(value)) => Ok(js_number(*value)),
        Kind::Scalar(Scalar::String(text)) => Ok(text.clone()),
        Kind::Scalar(Scalar::Merge) => Ok("<<".to_owned()),
        _ => Err(YamlError::Parse(vec![problem(
            node.line,
            node.column,
            "BAD_KEY",
            "A mapping key must be a scalar",
        )])),
    }
}

/// `String(key.value)`, which is how the TypeScript locator matches a path segment to a key.
fn locator_key(node: &Node) -> Option<String> {
    match &node.kind {
        Kind::Scalar(Scalar::Null) => Some("null".to_owned()),
        Kind::Scalar(Scalar::Bool(value)) => Some(value.to_string()),
        Kind::Scalar(Scalar::Number(value)) => Some(js_number(*value)),
        Kind::Scalar(Scalar::String(text)) => Some(text.clone()),
        _ => None,
    }
}

/// yaml's default `maxAliasCount`, which `readManifestFile` leaves as it is.
const MAX_ALIAS_COUNT: f64 = 100.0;

/// What yaml keeps per anchored node while it converts a document (`ctx.anchors`).
struct AnchorData {
    count: f64,
    alias_count: f64,
    res: Option<Value>,
}

/// yaml's `toJS` over the composed tree: an anchored node's value is converted once and handed
/// to each alias, and every alias is counted against `maxAliasCount` as yaml counts it, so a
/// document built to expand without bound is refused with yaml's sentence rather than expanded.
struct Converter {
    anchors: HashMap<*const Node, AnchorData>,
}

impl Converter {
    /// yaml's `toJS(node)`: an anchored node is registered afresh before it is converted.
    fn convert(&mut self, node: &Node) -> Result<Value, YamlError> {
        if !node.anchored || matches!(node.kind, Kind::Alias(_)) {
            return self.convert_node(node);
        }
        let key: *const Node = node;
        self.anchors.insert(
            key,
            AnchorData {
                count: 1.0,
                alias_count: 0.0,
                res: None,
            },
        );
        let value = self.convert_node(node)?;
        if let Some(data) = self.anchors.get_mut(&key) {
            data.res = Some(value.clone());
        }
        Ok(value)
    }

    /// yaml's `node.toJSON(…)`.
    fn convert_node(&mut self, node: &Node) -> Result<Value, YamlError> {
        match &node.kind {
            Kind::Alias(target) => self.alias(target),
            Kind::Scalar(Scalar::Null) => Ok(Value::Null),
            Kind::Scalar(Scalar::Bool(value)) => Ok(Value::Bool(*value)),
            Kind::Scalar(Scalar::Number(value)) => Ok(Value::Number(*value)),
            Kind::Scalar(Scalar::String(text)) => Ok(Value::String(text.clone())),
            Kind::Scalar(Scalar::Merge) => Ok(Value::String("<<".to_owned())),
            Kind::Bytes(bytes) => {
                let mut object = Object::new();
                for (index, byte) in bytes.iter().enumerate() {
                    object.insert(index.to_string(), Value::Number(f64::from(*byte)));
                }
                Ok(Value::Object(object))
            }
            Kind::Date => Ok(Value::Object(Object::new())),
            Kind::Opaque { pairs, keys_only } => {
                for (key, value) in pairs {
                    self.convert(key)?;
                    if !keys_only {
                        self.convert(value)?;
                    }
                }
                Ok(Value::Object(Object::new()))
            }
            Kind::Seq(items) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    values.push(self.convert(item)?);
                }
                Ok(Value::Array(values))
            }
            Kind::Map(pairs) => {
                let mut object = Object::new();
                for (key, value) in pairs {
                    if matches!(key.kind, Kind::Scalar(Scalar::Merge)) {
                        self.merge_into(&mut object, value)?;
                    } else {
                        let key = key_string(key)?;
                        let value = self.convert(value)?;
                        object.insert(key, value);
                    }
                }
                Ok(Value::Object(object))
            }
        }
    }

    /// `Alias.toJSON`: the anchor's value, after counting this alias.
    fn alias(&mut self, target: &Rc<Node>) -> Result<Value, YamlError> {
        let key: *const Node = Rc::as_ptr(target);
        if !self.anchors.contains_key(&key) {
            self.convert(target)?;
        }
        let alias_count = match self.anchors.get(&key) {
            Some(data) if data.alias_count == 0.0 => self.alias_count_of(target),
            Some(data) => data.alias_count,
            None => 0.0,
        };
        let Some(data) = self.anchors.get_mut(&key) else {
            return Err(YamlError::Compose(
                "This should not happen: Alias anchor was not resolved?".to_owned(),
            ));
        };
        data.count += 1.0;
        data.alias_count = alias_count;
        if data.count * data.alias_count > MAX_ALIAS_COUNT {
            return Err(YamlError::Compose(
                "Excessive alias count indicates a resource exhaustion attack".to_owned(),
            ));
        }
        data.res.clone().ok_or_else(|| {
            YamlError::Compose("This should not happen: Alias anchor was not resolved?".to_owned())
        })
    }

    /// yaml's `getAliasCount`.
    fn alias_count_of(&self, node: &Node) -> f64 {
        match &node.kind {
            Kind::Alias(target) => self
                .anchors
                .get(&Rc::as_ptr(target))
                .map_or(0.0, |data| data.count * data.alias_count),
            Kind::Seq(items) => items
                .iter()
                .map(|item| self.alias_count_of(item))
                .fold(0.0, f64::max),
            Kind::Map(pairs) | Kind::Opaque { pairs, .. } => pairs
                .iter()
                .map(|(key, value)| self.alias_count_of(key).max(self.alias_count_of(value)))
                .fold(0.0, f64::max),
            Kind::Scalar(_) | Kind::Bytes(_) | Kind::Date => 1.0,
        }
    }

    /// yaml's `addMergeToJSMap`: an alias is followed without being counted, a sequence merges
    /// each map in turn, and a merged map is converted afresh (`source.toJSON`), so the aliases
    /// inside it are counted again.
    fn merge_into(&mut self, object: &mut Object, source: &Node) -> Result<(), YamlError> {
        match &resolved(source).kind {
            Kind::Seq(items) => {
                for item in items {
                    self.merge_one(object, item)?;
                }
                Ok(())
            }
            _ => self.merge_one(object, source),
        }
    }

    fn merge_one(&mut self, object: &mut Object, one: &Node) -> Result<(), YamlError> {
        let source = resolved(one);
        if !matches!(source.kind, Kind::Map(_)) {
            return Err(YamlError::Compose(
                "Merge sources must be maps or map aliases".to_owned(),
            ));
        }
        let Value::Object(fields) = self.convert_node(source)? else {
            return Ok(());
        };
        for (key, value) in fields {
            if !object.contains_key(&key) {
                object.insert(key, value);
            }
        }
        Ok(())
    }
}

fn to_value(node: &Node) -> Result<Value, YamlError> {
    Converter {
        anchors: HashMap::new(),
    }
    .convert(node)
}

/// The locator over the tree as written: a map key is reported at the key, a sequence item at
/// the item; a key merged in through `<<` is not found, so the map's own position answers.
fn locator(root: Option<Rc<Node>>) -> ManifestLocator {
    Rc::new(move |path: &[Segment]| {
        let root = root.as_ref()?;
        let mut position = Some((root.line, root.column));
        let mut current: &Node = resolved(root);
        for segment in path {
            match (&current.kind, segment) {
                (Kind::Map(pairs), _) => {
                    let wanted = segment.as_key();
                    let Some((key, value)) = pairs
                        .iter()
                        .find(|(key, _)| locator_key(key).as_deref() == Some(wanted.as_str()))
                    else {
                        break;
                    };
                    position = Some((key.line, key.column));
                    current = resolved(value);
                }
                (Kind::Seq(items), Segment::Index(index)) => {
                    let Some(item) = items.get(*index) else {
                        break;
                    };
                    position = Some((item.line, item.column));
                    current = resolved(item);
                }
                _ => break,
            }
        }
        position.map(|(line, column)| ManifestPosition {
            line,
            column,
            file: None,
        })
    })
}

/// Parses one YAML (or JSON) text into a value and a locator over it.
pub fn parse_yaml(text: &str) -> Result<YamlDocument, YamlError> {
    let root = compose(text)?;
    let value = match &root {
        Some(node) => to_value(node)?,
        None => Value::Null,
    };
    Ok(YamlDocument {
        value,
        locate: locator(root),
    })
}

#[cfg(test)]
mod tests {
    use super::{YamlError, parse_yaml};

    /// Every text in the table answers as yaml does: the same problems, or the same value.
    #[test]
    fn resolves_tags_as_yaml_does() {
        let table: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../../../tests/fixtures/yaml/tags.json"))
                .unwrap();
        let mut differ = Vec::new();
        for case in &table {
            let text = case["text"].as_str().unwrap();
            let expected = if let Some(problems) = case.get("problems") {
                problems
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|one| one.as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
                    .join("\n")
            } else if let Some(thrown) = case.get("thrown") {
                format!("thrown: {}", thrown.as_str().unwrap())
            } else {
                serde_json::to_string(&case["value"]).unwrap()
            };
            let actual = match parse_yaml(text) {
                Ok(document) => document.value.to_json_string(),
                Err(YamlError::Parse(problems)) => problems
                    .iter()
                    .map(|one| format!("{}:{} {}: {}", one.line, one.column, one.code, one.message))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Err(YamlError::Compose(message)) => format!("thrown: {message}"),
            };
            if actual != expected {
                differ.push(format!("{text:?}\n  yaml: {expected}\n  rust: {actual}"));
            }
        }
        assert!(differ.is_empty(), "{}", differ.join("\n"));
    }
    use crate::kernel::manifest_path::ManifestPosition;
    use crate::manifest_path;

    fn json(text: &str) -> String {
        parse_yaml(text).unwrap().value.to_json_string()
    }

    fn at(line: usize, column: usize) -> Option<ManifestPosition> {
        Some(ManifestPosition {
            line,
            column,
            file: None,
        })
    }

    #[test]
    fn resolves_scalars_by_the_core_schema() {
        let text = "a: !!str 5\nb: !!int \"7\"\nc: 0o17\nd: 0x1F\nf: ~\ng: yes\nh: 1e3\ni: -.5\nj: 012\nl: +12\nm: 1_000\nn: !!null \"\"\no: !!bool true\np: !!map {a: 1}\nq: !!seq [1]\nt: 0o\nu: 1.\nv: .5e2\nw: Null\nx: TRUE\ny: 0x\nz: 1e\naa: 08\nab: -0\nac: 2.50\nad: \"\"\nae:\naf: !!str\nag: 0xff_ff\non: off\n";
        assert_eq!(
            json(text),
            r#"{"a":"5","b":7,"c":15,"d":31,"f":null,"g":"yes","h":1000,"i":-0.5,"j":12,"l":12,"m":"1_000","n":null,"o":true,"p":{"a":1},"q":[1],"t":"0o","u":1,"v":50,"w":null,"x":true,"y":"0x","z":"1e","aa":8,"ab":0,"ac":2.5,"ad":"","ae":null,"af":"","ag":"0xff_ff","on":"off"}"#
        );
    }

    #[test]
    fn applies_merge_keys_as_the_yaml_library_does() {
        let text = "x: &a {p: 1, q: 2}\ny:\n  <<: *a\n  p: 3\nz:\n  r: 0\n  <<: [*a, {r: 9, s: 4}]\n\"0\": a\n1: b\n";
        assert_eq!(
            json(text),
            r#"{"0":"a","1":"b","x":{"p":1,"q":2},"y":{"p":3,"q":2},"z":{"r":0,"p":1,"q":2,"s":4}}"#
        );
    }

    #[test]
    fn refuses_what_the_typescript_reader_refuses() {
        let problem = |text: &str| match parse_yaml(text) {
            Err(YamlError::Parse(problems)) => {
                let one = &problems[0];
                format!("{}:{} {}: {}", one.line, one.column, one.code, one.message)
            }
            Err(YamlError::Compose(message)) => message,
            Ok(_) => "ok".to_owned(),
        };
        assert_eq!(
            problem("a: 1\na: 2\n"),
            "2:1 DUPLICATE_KEY: Map keys must be unique at line 2, column 1:"
        );
        assert_eq!(
            problem("a: !custom x\n"),
            "1:4 TAG_RESOLVE_FAILED: Unresolved tag: !custom at line 1, column 4:"
        );
        assert_eq!(
            problem("a: !!float 1\n"),
            "1:4 TAG_RESOLVE_FAILED: Unresolved tag: tag:yaml.org,2002:float at line 1, column 4:"
        );
        assert_eq!(
            problem("null: 1\n~: 2\n"),
            "2:1 DUPLICATE_KEY: Map keys must be unique at line 2, column 1:"
        );
        assert_eq!(
            problem("a:\n  <<: 5\n"),
            "Merge sources must be maps or map aliases"
        );
        assert_eq!(problem("a: 1\n---\nb: 2\n").split(' ').next(), Some("2:1"));
        assert!(problem("a: *nope\n").starts_with("Unresolved alias"));
        assert_eq!(parse_yaml("").unwrap().value.to_json_string(), "null");
        assert_eq!(
            parse_yaml("# only\n").unwrap().value.to_json_string(),
            "null"
        );
    }

    #[test]
    fn locates_keys_and_items() {
        let document = parse_yaml(
            "resolve:\n  scopes:\n    - files: x\n      language: y\ntree:\n  \"src/\":\n    imports: { allow: [a, b] }\n",
        )
        .unwrap();
        let locate = document.locate;
        assert_eq!(locate(&manifest_path![]), at(1, 1));
        assert_eq!(locate(&manifest_path!["resolve", "scopes"]), at(2, 3));
        assert_eq!(
            locate(&manifest_path!["resolve", "scopes", 0usize]),
            at(3, 7)
        );
        assert_eq!(
            locate(&manifest_path!["resolve", "scopes", 0usize, "language"]),
            at(4, 7)
        );
        assert_eq!(
            locate(&manifest_path!["tree", "src/", "imports", "allow", 1usize]),
            at(7, 27)
        );
        assert_eq!(locate(&manifest_path!["tree", "missing", "x"]), at(5, 1));
    }
}
