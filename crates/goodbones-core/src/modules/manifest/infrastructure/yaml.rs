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
    /// An alias, with the anchor name it was written with (`*name` when stringified as a key).
    Alias(Rc<Node>, String),
    /// An alias to no anchor: converting it throws yaml's sentence.
    Hole(String),
    /// `!!binary`: Node's `Buffer`, which reaches the decoder as `{"0": …, "1": …}`.
    Bytes(Vec<u8>),
    /// `!!timestamp`: a `Date`, its time in milliseconds, which reaches the decoder as `{}`.
    Date(f64),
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

/// The node's properties, written from `at`: each whitespace-separated word that starts with `&`
/// or `!`, up to the first that does not, so a tag is never looked for in the node's text.
fn properties(source: &[char], at: usize) -> Vec<String> {
    let rest: String = source.iter().skip(at).take(1024).collect();
    rest.split([' ', '\t', '\n', '\r'])
        .filter(|word| !word.is_empty())
        .take_while(|word| word.starts_with(['&', '!']))
        .map(ToOwned::to_owned)
        .collect()
}

/// The anchor name an alias at `at` was written with: what follows `*`, up to whitespace or a
/// flow indicator.
fn alias_name(source: &[char], at: usize) -> String {
    source
        .iter()
        .skip(at + 1)
        .take_while(|one| !one.is_whitespace() && !matches!(one, ',' | '[' | ']' | '{' | '}'))
        .collect()
}

/// Days from 1970-01-01 to a proleptic Gregorian date (month 1-12).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let of_year = (153 * month_index + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_era_days - 719_468
}

/// The date of a day count from 1970-01-01: year, month (1-12), day.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// yaml's `!!timestamp` resolver: `Date.UTC` over the fields (a year below 100 is 1900's, and a
/// field past its range carries over), less the zone, in milliseconds.
fn timestamp(text: &str) -> f64 {
    let Some(groups) = TIMESTAMP.as_ref().and_then(|pattern| pattern.exec(text)) else {
        return f64::NAN;
    };
    let field = |index: usize| -> i64 {
        groups
            .get(index)
            .and_then(Option::as_deref)
            .and_then(|digits| digits.split('.').next())
            .and_then(|digits| digits.parse::<i64>().ok())
            .unwrap_or(0)
    };
    let fraction = groups.get(7).and_then(Option::as_deref).unwrap_or("");
    let millis: i64 = if fraction.is_empty() {
        0
    } else {
        format!("{fraction}00")
            .chars()
            .skip(1)
            .take(3)
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    };
    let year = field(1);
    let year = if (0..=99).contains(&year) {
        1900 + year
    } else {
        year
    };
    let month = field(2) - 1;
    let days =
        days_from_civil(year + month.div_euclid(12), month.rem_euclid(12) + 1, 1) + field(3) - 1;
    let mut time =
        days * 86_400_000 + field(4) * 3_600_000 + field(5) * 60_000 + field(6) * 1000 + millis;
    if let Some(zone) = groups
        .get(8)
        .and_then(Option::as_deref)
        .filter(|zone| *zone != "Z")
    {
        let negative = zone.starts_with('-');
        let minutes = zone
            .trim_start_matches(['-', '+'])
            .split(':')
            .fold(0_i64, |total, part| {
                total * 60 + part.parse::<i64>().unwrap_or(0)
            });
        let minutes = if minutes.abs() < 30 {
            minutes * 60
        } else {
            minutes
        };
        time -= 60_000 * if negative { -minutes } else { minutes };
    }

    time as f64
}

/// `Date.prototype.toString` in UTC, which is how a `!!timestamp` key is stringified. The
/// TypeScript engine uses the process's time zone; this engine reads every key as UTC.
fn date_string(time: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a timestamp's milliseconds are whole and within `TimeClip`'s range, far inside i64"
    )]
    let time = time as i64;
    let days = time.div_euclid(86_400_000);
    let of_day = time.rem_euclid(86_400_000) / 1000;
    let (year, month, day) = civil_from_days(days);
    let weekdays = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let weekday = usize::try_from(days.rem_euclid(7))
        .ok()
        .and_then(|index| weekdays.get(index))
        .unwrap_or(&"Thu");
    let month = usize::try_from(month - 1)
        .ok()
        .and_then(|index| months.get(index))
        .unwrap_or(&"Jan");
    format!(
        "{weekday} {month} {day:02} {year:04} {:02}:{:02}:{:02} GMT+0000 (Coordinated Universal Time)",
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60
    )
}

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
        "timestamp" if matches(&TIMESTAMP, text) => Tagged::Resolved(Kind::Date(timestamp(text))),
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
        ("binary" | "timestamp" | "merge", _) => (CollectionTag::Plain, known("scalar")),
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
        Kind::Seq(_)
        | Kind::Map(_)
        | Kind::Alias(..)
        | Kind::Hole(_)
        | Kind::Bytes(_)
        | Kind::Date(_)
        | Kind::Opaque { .. } => None,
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
        /// Where the tag is written, which yaml reports its problems at.
        tag_at: (usize, usize),
        items: Vec<Rc<Node>>,
    },
    Map {
        line: usize,
        column: usize,
        anchor: usize,
        tagged: bool,
        tag: CollectionTag,
        tag_at: (usize, usize),
        pairs: Vec<(Rc<Node>, Rc<Node>)>,
        key: Option<Rc<Node>>,
    },
}

/// Two keys are the same key when their scalars are, type and value.
/// yaml's `uniqueKeys` test, `a === b || (isScalar(a) && isScalar(b) && a.value === b.value)`:
/// an alias is never the scalar it names, and `.nan` is never itself.
#[expect(
    clippy::float_cmp,
    reason = "JavaScript's `===` over two numbers, which is exact"
)]
fn same_key(a: &Node, b: &Node) -> bool {
    match (&a.kind, &b.kind) {
        (Kind::Scalar(Scalar::Merge), _) | (_, Kind::Scalar(Scalar::Merge)) => false,
        (Kind::Scalar(Scalar::Number(x)), Kind::Scalar(Scalar::Number(y))) => x == y,
        (Kind::Scalar(x), Kind::Scalar(y)) => x == y,
        _ => false,
    }
}

/// `Array.prototype.includes` over scalar values: `SameValueZero`.
#[expect(
    clippy::float_cmp,
    reason = "`SameValueZero` over two numbers, which is exact"
)]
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
        Kind::Alias(target, _) => resolved(target),
        Kind::Scalar(_)
        | Kind::Seq(_)
        | Kind::Map(_)
        | Kind::Hole(_)
        | Kind::Bytes(_)
        | Kind::Date(_)
        | Kind::Opaque { .. } => node,
    }
}

struct Composer {
    /// The text, by character, as saphyr's markers count: `!<!>` and `!` are one tag to saphyr.
    source: Vec<char>,
    /// Aliases to no anchor, blanked out of the text so saphyr reads on, by where each starts:
    /// yaml throws for one only when it converts it, which a listed problem prevents.
    holes: Vec<(usize, String)>,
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

    /// Where a node's tag is written: past any anchor before it, as yaml reports a tag's problems
    /// at the tag; the node's own position when it has none.
    fn tag_position(&self, span: &Span, line: usize, column: usize) -> (usize, usize) {
        let (mut at, mut tag_line, mut tag_column) = (span.start.index(), line, column);
        loop {
            match self.source.get(at) {
                Some('!') => return (tag_line, tag_column),
                Some('&') => {
                    while self.source.get(at).is_some_and(|one| !one.is_whitespace()) {
                        at += 1;
                        tag_column += 1;
                    }
                }
                Some('\n') => {
                    at += 1;
                    tag_line += 1;
                    tag_column = 1;
                }
                Some(one) if one.is_whitespace() => {
                    at += 1;
                    tag_column += 1;
                }
                _ => return (line, column),
            }
        }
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
            let verbatim = format!("!<{name}>");
            if properties(&self.source, span.start.index()).contains(&verbatim) {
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
    fn tagged_map(
        &mut self,
        (line, column): (usize, usize),
        pairs: Vec<(Rc<Node>, Rc<Node>)>,
    ) -> Kind {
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
        (line, column): (usize, usize),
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
                Kind::Scalar(_)
                | Kind::Seq(_)
                | Kind::Alias(..)
                | Kind::Hole(_)
                | Kind::Bytes(_)
                | Kind::Date(_)
                | Kind::Opaque { .. } => pairs.push((item, null())),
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
        (line, column): (usize, usize),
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

    #[expect(
        clippy::too_many_lines,
        reason = "the reader's state machine: one arm per parser event, each over the one stack of open nodes"
    )]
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
                let (tag_line, tag_column) = self.tag_position(span, line, column);
                let name = self.tag_of(tag.as_deref(), span, tag_line, tag_column);
                let hole = self
                    .holes
                    .iter()
                    .find(|(at, _)| *at == span.start.index())
                    .map(|(_, message)| message.clone());
                let kind = match name.as_deref() {
                    _ if let Some(message) = hole => Kind::Hole(message),
                    Some("!") => Kind::Scalar(Scalar::String(text.to_string())),
                    Some(name) => match resolve_tagged(&text, name) {
                        Tagged::Resolved(kind) => kind,
                        Tagged::Unresolved => {
                            self.unresolved_tag(tag_line, tag_column, name);
                            Kind::Scalar(Scalar::String(text.to_string()))
                        }
                        Tagged::Refused(message) => {
                            self.errors.push(problem(
                                tag_line,
                                tag_column,
                                "TAG_RESOLVE_FAILED",
                                message,
                            ));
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
                let tag_at = self.tag_position(span, line, column);
                let tag = self.collection_start(tag.as_deref(), span, tag_at, false);
                self.stack.push(Frame::Seq {
                    line,
                    column,
                    anchor,
                    tagged,
                    tag,
                    tag_at,
                    items: Vec::new(),
                });
                Ok(())
            }
            Event::MappingStart(anchor, tag) => {
                let tagged = tag.is_some();
                let tag_at = self.tag_position(span, line, column);
                let tag = self.collection_start(tag.as_deref(), span, tag_at, true);
                self.stack.push(Frame::Map {
                    line,
                    column,
                    anchor,
                    tagged,
                    tag,
                    tag_at,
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
                        tag_at,
                        items,
                    }) => {
                        let kind = match tag {
                            CollectionTag::Plain | CollectionTag::Set => Kind::Seq(items),
                            CollectionTag::Omap | CollectionTag::Pairs => {
                                self.tagged_seq(tag_at, tag, items)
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
                        tag_at,
                        pairs,
                        ..
                    }) => {
                        let kind = if tag == CollectionTag::Set {
                            self.tagged_map(tag_at, pairs)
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
                let name = alias_name(&self.source, span.start.index());
                self.place(Rc::new(Node {
                    line,
                    column,
                    anchored: false,
                    tagged: false,
                    kind: Kind::Alias(target, name),
                }));
                Ok(())
            }
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => Ok(()),
        }
    }
}

fn compose(text: &str) -> Result<Option<Rc<Node>>, YamlError> {
    let mut source: Vec<char> = text.chars().collect();
    let mut holes: Vec<(usize, String)> = Vec::new();
    // saphyr stops at an alias to no anchor, where yaml reads on and throws only if it converts
    // it: each one is blanked out (`~`, padded to its width) and the text read again.
    'read: loop {
        let edited: String = source.iter().collect();
        let mut composer = Composer {
            source: source.clone(),
            holes: holes.clone(),
            anchors: Vec::new(),
            stack: Vec::new(),
            root: None,
            documents: 0,
            errors: Vec::new(),
            warnings: Vec::new(),
        };
        for next in Parser::new_from_str(&edited) {
            // Only the first document is read; yaml reports nothing from the others.
            if composer.documents > 1 {
                break;
            }
            match next {
                Ok((event, span)) => composer.event(event, &span)?,
                Err(error) => {
                    let marker = error.marker();
                    if let Some((star, name)) = unknown_alias(error.info(), &source, marker.index())
                        && !holes.iter().any(|(at, _)| *at == star)
                    {
                        for (offset, slot) in source
                            .iter_mut()
                            .skip(star)
                            .take(1 + name.chars().count())
                            .enumerate()
                        {
                            *slot = if offset == 0 { '~' } else { ' ' };
                        }
                        holes.push((
                            star,
                            format!(
                                "Unresolved alias (the anchor must be set before the alias): {name}"
                            ),
                        ));
                        continue 'read;
                    }
                    let (line, column) = (marker.line(), marker.col() + 1);
                    composer
                        .errors
                        .push(problem(line, column, "BAD_YAML", error.info()));
                    // saphyr reads no further, so what yaml would find past here is not seen.
                    let mut problems = composer.errors;
                    problems.extend(composer.warnings);
                    return Err(YamlError::Parse(problems));
                }
            }
        }
        if composer.errors.is_empty() && composer.warnings.is_empty() {
            return Ok(composer.root);
        }
        let mut problems = composer.errors;
        problems.extend(composer.warnings);
        return Err(YamlError::Parse(problems));
    }
}

/// saphyr refuses an alias to no anchor while parsing, its marker at the `*` or just past it
/// (by character): where the alias starts, and the name it was written with.
fn unknown_alias(info: &str, source: &[char], at: usize) -> Option<(usize, String)> {
    if !info.contains("unknown anchor") {
        return None;
    }
    let star = if source.get(at) == Some(&'*') {
        at
    } else {
        source.iter().take(at).rposition(|one| *one == '*')?
    };
    let name: String = source
        .iter()
        .skip(star + 1)
        .take_while(|one| !one.is_whitespace() && !",[]{}".contains(**one))
        .collect();
    Some((star, name))
}

/// The key a pair is set under in a JavaScript object (`yaml`'s `stringifyKey`).
fn key_string(node: &Node, js: &Value) -> Result<String, YamlError> {
    match js {
        Value::Null => return Ok(String::new()),
        Value::Bool(value) => return Ok(value.to_string()),
        Value::Number(value) => return Ok(js_number(*value)),
        Value::String(text) => return Ok(text.clone()),
        Value::Array(_) | Value::Object(_) => {}
    }
    // An object key is stringified from its node: an alias as itself, a Buffer by `toString`
    // (UTF-8), a Date by `toString`. A collection key is written in yaml's flow style, which is
    // not reproduced: it is refused.
    match &node.kind {
        Kind::Alias(_, name) => Ok(format!("*{name}")),
        Kind::Bytes(bytes) => Ok(String::from_utf8_lossy(bytes).into_owned()),
        Kind::Date(time) => Ok(date_string(*time)),
        Kind::Scalar(_) | Kind::Seq(_) | Kind::Map(_) | Kind::Hole(_) | Kind::Opaque { .. } => {
            Err(YamlError::Parse(vec![problem(
                node.line,
                node.column,
                "BAD_KEY",
                "A mapping key must be a scalar",
            )]))
        }
    }
}

/// `String(key.value)`, which is how the TypeScript locator matches a path segment to a key.
fn locator_key(node: &Node) -> Option<String> {
    match &node.kind {
        Kind::Scalar(Scalar::Null) => Some("null".to_owned()),
        Kind::Scalar(Scalar::Bool(value)) => Some(value.to_string()),
        Kind::Scalar(Scalar::Number(value)) => Some(js_number(*value)),
        Kind::Scalar(Scalar::String(text)) => Some(text.clone()),
        Kind::Scalar(_)
        | Kind::Seq(_)
        | Kind::Map(_)
        | Kind::Alias(..)
        | Kind::Hole(_)
        | Kind::Bytes(_)
        | Kind::Date(_)
        | Kind::Opaque { .. } => None,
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
        if !node.anchored || matches!(node.kind, Kind::Alias(..)) {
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
    #[expect(
        clippy::float_cmp,
        reason = "`Map.has` holds a number key by `SameValueZero`, which is exact"
    )]
    fn convert_node(&mut self, node: &Node) -> Result<Value, YamlError> {
        match &node.kind {
            Kind::Alias(target, _) => self.alias(target),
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
            Kind::Date(_) => Ok(Value::Object(Object::new())),
            Kind::Hole(message) => Err(YamlError::Compose(message.clone())),
            Kind::Opaque { pairs, keys_only } => {
                // An ordered map's `toJSON` refuses a key `Map.has` already holds: a primitive by
                // value, an object only as itself, as two aliases of one anchor are.
                let mut seen: Vec<(Value, *const Node)> = Vec::new();
                for (key, value) in pairs {
                    let js = self.convert(key)?;
                    if !keys_only {
                        self.convert(value)?;
                        let target: *const Node = resolved(key);
                        let repeated = seen.iter().any(|(earlier, at)| match (earlier, &js) {
                            (Value::Object(_) | Value::Array(_), _) => *at == target,
                            (Value::Number(x), Value::Number(y)) => {
                                x == y || (x.is_nan() && y.is_nan())
                            }
                            (earlier, js) => earlier == js,
                        });
                        if repeated {
                            return Err(YamlError::Compose(
                                "Ordered maps must not include duplicate keys".to_owned(),
                            ));
                        }
                        seen.push((js, target));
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
                        // `toJS(key)` first: an alias key is counted, an anchored key registered.
                        let js = self.convert(key)?;
                        let key = key_string(key, &js)?;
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
            Kind::Alias(target, _) => self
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
            Kind::Scalar(_) | Kind::Bytes(_) | Kind::Date(_) | Kind::Hole(_) => 1.0,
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
            Kind::Scalar(_)
            | Kind::Map(_)
            | Kind::Alias(..)
            | Kind::Hole(_)
            | Kind::Bytes(_)
            | Kind::Date(_)
            | Kind::Opaque { .. } => self.merge_one(object, source),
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

    /// Every text in the table answers as npm's `yaml` does: the same problems, or the same value.
    /// The table is frozen: that library wrote it, so no run of this engine rewrites it. A new row
    /// is its answer, read in UTC and written by hand.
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

    fn at(line: usize, column: usize) -> ManifestPosition {
        ManifestPosition {
            line,
            column,
            file: None,
        }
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
        assert_eq!(locate(&manifest_path![]), Some(at(1, 1)));
        assert_eq!(locate(&manifest_path!["resolve", "scopes"]), Some(at(2, 3)));
        assert_eq!(
            locate(&manifest_path!["resolve", "scopes", 0usize]),
            Some(at(3, 7))
        );
        assert_eq!(
            locate(&manifest_path!["resolve", "scopes", 0usize, "language"]),
            Some(at(4, 7))
        );
        assert_eq!(
            locate(&manifest_path!["tree", "src/", "imports", "allow", 1usize]),
            Some(at(7, 27))
        );
        assert_eq!(
            locate(&manifest_path!["tree", "missing", "x"]),
            Some(at(5, 1))
        );
    }

    #[test]
    fn locates_through_an_alias_the_node_it_names() {
        let document = parse_yaml(
            "defs:\n  rule: &rule\n    subject: calls\ntree:\n  src/:\n    members:\n      - *rule\n",
        )
        .unwrap();
        assert_eq!(
            (document.locate)(&manifest_path![
                "tree", "src/", "members", 0usize, "subject"
            ]),
            Some(at(3, 5))
        );
        // One that is a key's value, too.
        let document = parse_yaml("a: &a\n  b: 1\nc: *a\n").unwrap();
        assert_eq!((document.locate)(&manifest_path!["c", "b"]), Some(at(2, 3)));
    }
}
