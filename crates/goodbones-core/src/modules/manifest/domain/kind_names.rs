//! The names that things of a kind have: `{subject: calls, kinds: [macro]}` is about names that end in
//! `!`, and an `impl` is named for its type. An entry whose `match` takes no such name is refused, and
//! one that can report is proved with a name of that kind.

use crate::kernel::facts::{ItemKind, ItemSite, MemberSubject, SiteKind};
use crate::modules::manifest::domain::glob::GlobError;
use crate::modules::manifest::domain::manifest::{Count, Globs, SurfaceSpec};
use crate::modules::manifest::domain::probe_names::{ProbeValues, Wanted};

/// The name of a thing that has none.
const NAMELESS: &str = "_";
const ANY: &str = "zzProbeMember";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// An identifier.
    Word,
    /// The same, held to letters, digits and `_`. For an entry that lists `value`: the others load as they did.
    Plain,
    /// An identifier, or `_`.
    WordOrNone,
    /// An identifier, `_`, or the `*` of a glob.
    Bound,
    /// Identifiers with `::` between them, as the path of an attribute.
    Path,
    /// `name!`.
    Macro,
    /// `_`, always.
    Nameless,
    /// Any text, as the ABI of an `extern` block.
    Text,
}

impl Form {
    fn of_item(kind: ItemKind) -> Self {
        match kind {
            ItemKind::Function
            | ItemKind::Struct
            | ItemKind::Union
            | ItemKind::Enum
            | ItemKind::Trait
            | ItemKind::Type
            | ItemKind::Static
            | ItemKind::Module
            | ItemKind::MacroDefinition => Self::Word,
            ItemKind::Constant | ItemKind::ExternCrate | ItemKind::Impl => Self::WordOrNone,
            ItemKind::Use => Self::Bound,
            ItemKind::Macro => Self::Macro,
            ItemKind::ExternBlock => Self::Text,
            ItemKind::Other => Self::Nameless,
        }
    }

    /// The kind of a keyword, an attribute, a predicate or a module is where it stands, and says nothing of its name.
    fn of_site(subject: MemberSubject, kind: SiteKind) -> Self {
        match subject {
            MemberSubject::Keywords
            | MemberSubject::Cfg
            | MemberSubject::Modules
            | MemberSubject::MacroNames => return Self::Word,
            MemberSubject::Implementations => return Self::WordOrNone,
            MemberSubject::Attributes => return Self::Path,
            MemberSubject::Literals => return Self::Text,
            MemberSubject::Members | MemberSubject::Calls => {}
        }
        match kind {
            SiteKind::Function
            | SiteKind::Field
            | SiteKind::Type
            | SiteKind::Constant
            | SiteKind::Method
            | SiteKind::Path
            | SiteKind::Value
            | SiteKind::Block
            | SiteKind::Closure
            | SiteKind::Impl
            | SiteKind::Trait
            | SiteKind::Extern
            | SiteKind::Attribute
            | SiteKind::Inner
            | SiteKind::Outer
            | SiteKind::Predicate
            | SiteKind::File
            | SiteKind::Inline
            | SiteKind::Code
            | SiteKind::Doc
            | SiteKind::NameValue
            | SiteKind::List => Self::Word,
            SiteKind::Macro => Self::Macro,
        }
    }

    /// Lenient about what an identifier is, which a language says and not the core.
    fn has(self, name: &str) -> bool {
        let is_word =
            |one: &str| !one.is_empty() && one != NAMELESS && one.chars().all(may_be_in_a_word);
        match self {
            Self::Word => is_word(name),
            Self::Plain => {
                is_word(name)
                    && name.chars().all(may_be_in_a_plain_word)
                    && !name.starts_with(char::is_numeric)
            }
            Self::Path => name.split("::").all(is_word),
            Self::WordOrNone => is_word(name) || name == NAMELESS,
            Self::Bound => is_word(name) || name == NAMELESS || name == "*",
            Self::Macro => name.strip_suffix('!').is_some_and(is_word),
            Self::Nameless => name == NAMELESS,
            Self::Text => !name.is_empty(),
        }
    }

    /// `name` as something of this form would have it.
    fn given(self, name: &str) -> String {
        match self {
            Self::Word | Self::Plain | Self::WordOrNone | Self::Bound | Self::Path | Self::Text => {
                name.to_owned()
            }
            Self::Macro if name.ends_with('!') => name.to_owned(),
            Self::Macro => format!("{name}!"),
            Self::Nameless => NAMELESS.to_owned(),
        }
    }

    fn described(self) -> &'static str {
        match self {
            Self::Word | Self::Plain => "is an identifier",
            Self::Path => "is a path, as `tool::name`",
            Self::WordOrNone => "is an identifier, or `_`",
            Self::Bound => "is an identifier, `*` or `_`",
            Self::Macro => "ends in `!`",
            Self::Nameless => "is `_`",
            Self::Text => "is not empty",
        }
    }

    /// A name of this form that an entry is about, or else one that its globs select.
    fn wanted(self, wanted: Wanted<'_>, at: &ProbeValues<'_>) -> Result<Option<String>, GlobError> {
        match self.selected(wanted, at)? {
            Some(name) => Ok(Some(name)),
            None => self.selected(Wanted::all(wanted.globs), at),
        }
    }

    fn selected(
        self,
        wanted: Wanted<'_>,
        at: &ProbeValues<'_>,
    ) -> Result<Option<String>, GlobError> {
        let Some(globs) = wanted.globs else {
            return Ok(Some(self.given(ANY)));
        };
        for written in globs.list() {
            if at.is_open(&written) {
                return Ok(Some(self.given(ANY)));
            }
            let (filled, _) = at.name_of(&written, &|one| self.may_hold(one));
            let glob = Globs::One(written);
            let one = Wanted {
                globs: Some(&glob),
                ..wanted
            };
            for built in [at.name_for(one, ANY)?, filled] {
                let mut shorter = built.clone();
                shorter.pop();
                // A glob may end in what stands for one character.
                let tries = [
                    format!("{shorter}!"),
                    format!("{built}!"),
                    NAMELESS.to_owned(),
                    "*".to_owned(),
                ];
                for name in std::iter::once(built).chain(tries) {
                    if self.has(&name) && at.is_wanted(one, &name)? {
                        return Ok(Some(name));
                    }
                }
            }
        }
        Ok(None)
    }

    fn may_hold(self, one: char) -> bool {
        match self {
            Self::Word | Self::WordOrNone | Self::Bound | Self::Macro => may_be_in_a_word(one),
            Self::Plain => may_be_in_a_plain_word(one),
            Self::Path => one == ':' || may_be_in_a_word(one),
            Self::Nameless => one == '_',
            Self::Text => true,
        }
    }

    /// Whether a glob that [`Self::selected`] found no name for has none. A class is tried with the
    /// characters of ASCII alone, so one that takes none of those a name may have leaves it open.
    fn is_never(self, glob: &str, at: &ProbeValues<'_>) -> bool {
        self == Self::Nameless || at.name_of(glob, &|one| self.may_hold(one)).1
    }
}

/// Whether an identifier may have a character: never what makes a path, a raw identifier or the name
/// of a macro.
fn may_be_in_a_word(one: char) -> bool {
    !['!', '*', '#', ':'].contains(&one)
}

/// Whether one that is held to more than that may.
fn may_be_in_a_plain_word(one: char) -> bool {
    one == '_' || one.is_alphanumeric()
}

/// `written` as the name of a thing is written: the last segment of a path, without its `r#`.
fn as_a_name(written: &str, form: Form) -> String {
    if form == Form::Path {
        return written.to_owned();
    }
    let last = written.rsplit("::").next().unwrap_or(written);
    form.given(last.strip_prefix("r#").unwrap_or(last))
}

/// `match` takes no name that a thing of these kinds can have, or none was found.
fn unnamed(
    rule: &str,
    globs: Option<&Globs>,
    kinds: &[(&str, Form)],
    at: &ProbeValues<'_>,
) -> GlobError {
    let written = globs.map_or_default(Globs::list);
    let is_certain = written
        .iter()
        .all(|glob| kinds.iter().all(|(_, form)| form.is_never(glob, at)));
    if !is_certain {
        return GlobError(format!(
            "rule \"{rule}\": no name was found that its `match` ({}) takes and that what it is about can have, so nothing shows that the rule can report. Prove it with a `probe`.",
            written.join(", ")
        ));
    }
    let listed: Vec<String> = kinds
        .iter()
        .map(|(kind, form)| format!("that of `{kind}` {}", form.described()))
        .collect();
    let meant = written.iter().find_map(|glob| {
        kinds.iter().find_map(|(_, form)| {
            let meant = as_a_name(glob, *form);
            let one = Globs::One(meant.clone());
            let is_a_name = matches!(form.selected(Wanted::all(Some(&one)), at), Ok(Some(_)));
            (*form != Form::Nameless && is_a_name).then_some(meant)
        })
    });
    let hint = meant.map_or_else(String::new, |one| format!(" Write `{one}`."));
    GlobError(format!(
        "rule \"{rule}\" could never report: its `match` ({}) takes no name that what it is about can have, for {}.{hint}",
        written.join(", "),
        listed.join(", ")
    ))
}

/// The kind and the name that a `members` rule with `kinds` is proved with.
pub(crate) fn member_named(
    rule: &str,
    (subject, kinds): (MemberSubject, &[SiteKind]),
    wanted: Wanted<'_>,
    at: &ProbeValues<'_>,
) -> Result<(SiteKind, String), GlobError> {
    let is_held = kinds.contains(&SiteKind::Value);
    let form = |kind: SiteKind| {
        let form = Form::of_site(subject, kind);
        if is_held && form == Form::Word {
            Form::Plain
        } else {
            form
        }
    };
    for wanted in [wanted, Wanted::all(wanted.globs)] {
        for kind in kinds {
            if let Some(name) = form(*kind).selected(wanted, at)? {
                return Ok((*kind, name));
            }
        }
    }
    let kinds: Vec<_> = kinds.iter().map(|one| (one.as_str(), form(*one))).collect();
    Err(unnamed(rule, wanted.globs, &kinds, at))
}

/// The kinds a `surface` entry over items speaks of, and none for one over the exports. Refuses the
/// keys that do not go together.
pub(crate) fn kinds_of_items(
    rule: &str,
    spec: &SurfaceSpec,
) -> Result<Option<Vec<ItemKind>>, GlobError> {
    let stated: Vec<&str> = [
        ("items", spec.items.is_some()),
        ("itemsNot", spec.items_not.is_some()),
        ("visibility", spec.visibility.is_some()),
    ]
    .into_iter()
    .filter_map(|(key, is_stated)| is_stated.then_some(key))
    .collect();
    let Some(first) = stated.first() else {
        return match spec.tests {
            None => Ok(None),
            Some(_) => Err(GlobError(format!(
                "surface rule \"{rule}\" states `tests` over the exports of a file, which are never in test code. State it beside `items`, `itemsNot` or `visibility`."
            ))),
        };
    };
    let of_exports = [
        ("kinds", spec.kinds.is_some()),
        ("declares", spec.declares.is_some()),
        ("reexport", spec.reexport.is_some()),
    ];
    if let Some((key, _)) = of_exports.iter().find(|(_, is_stated)| *is_stated) {
        return Err(GlobError(format!(
            "surface rule \"{rule}\" states `{first}`, which is about every top-level item, and `{key}`, which is about the exports. Write one entry for each."
        )));
    }
    if let Some(items) = &spec.items {
        if spec.items_not.is_some() {
            return Err(GlobError(format!(
                "surface rule \"{rule}\" states both `items` and `itemsNot`. State the kinds it speaks of, or those it does not."
            )));
        }
        return Ok(Some(items.clone()));
    }
    let left_out = spec.items_not.as_deref().unwrap_or_default();
    let mut left_in = ItemKind::ALL.to_vec();
    left_in.retain(|one| !left_out.contains(one));
    if left_in.is_empty() {
        return Err(GlobError(format!(
            "surface rule \"{rule}\" lists every kind of item in `itemsNot`, so it speaks of none."
        )));
    }
    Ok(Some(left_in))
}

/// Those of the kinds that a name `match` takes may be of, each with such a name.
pub(crate) fn items_named(
    rule: &str,
    kinds: &[ItemKind],
    wanted: Wanted<'_>,
    at: &ProbeValues<'_>,
) -> Result<Vec<(ItemKind, String)>, GlobError> {
    let mut out = Vec::new();
    for kind in kinds {
        if let Some(name) = Form::of_item(*kind).wanted(wanted, at)? {
            out.push((*kind, name));
        }
    }
    if out.is_empty() {
        let kinds: Vec<_> = kinds
            .iter()
            .map(|one| (one.as_str(), Form::of_item(*one)))
            .collect();
        return Err(unnamed(rule, wanted.globs, &kinds, at));
    }
    Ok(out)
}

/// Whether a file may well have two items of one kind and one name.
fn may_repeat(kind: ItemKind, name: &str) -> bool {
    match kind {
        ItemKind::Use
        | ItemKind::Impl
        | ItemKind::Macro
        | ItemKind::ExternBlock
        | ItemKind::Other => true,
        ItemKind::Function
        | ItemKind::Struct
        | ItemKind::Union
        | ItemKind::Enum
        | ItemKind::Trait
        | ItemKind::Type
        | ItemKind::Constant
        | ItemKind::Static
        | ItemKind::Module
        | ItemKind::MacroDefinition
        | ItemKind::ExternCrate => name == NAMELESS,
    }
}

/// The names a `surface` entry is about.
pub(crate) fn names_of(spec: &SurfaceSpec) -> Wanted<'_> {
    Wanted {
        globs: spec.match_.as_ref(),
        left_out: [spec.match_not.as_ref(), spec.allow.as_ref()],
    }
}

/// The items an entry is proved with. `violating` is a name that its convention refuses.
pub(crate) fn proving_items(
    rule: &str,
    spec: &SurfaceSpec,
    named: &[(ItemKind, String)],
    violating: Option<&str>,
    at: &ProbeValues<'_>,
) -> Result<Vec<ItemSite>, GlobError> {
    let visibility = spec.visibility.as_ref();
    let visibility = visibility.and_then(|list| list.first().copied());
    let item = |kind: ItemKind, name: String| ItemSite {
        name,
        item: kind,
        visibility,
        test: false,
    };
    let Some(count) = &spec.count else {
        return Ok(named
            .iter()
            .map(|(kind, name)| {
                let name = violating.map_or_else(
                    || name.clone(),
                    |violating| Form::of_item(*kind).given(violating),
                );
                item(*kind, name)
            })
            .collect());
    };
    let Some(length) = one_too_many(rule, count)? else {
        return Ok(Vec::new());
    };
    let repeated = named.iter().find(|(kind, name)| may_repeat(*kind, name));
    if let Some((kind, name)) = repeated {
        return Ok(vec![item(*kind, name.clone()); length]);
    }
    for (kind, name) in named {
        if length == 1 {
            return Ok(vec![item(*kind, name.clone())]);
        }
        let names: Vec<Option<String>> = (0..length)
            .map(|number| at.numbered(names_of(spec), name, number))
            .collect::<Result<_, _>>()?;
        if let Some(names) = names.into_iter().collect::<Option<Vec<String>>>() {
            return Ok(names.into_iter().map(|name| item(*kind, name)).collect());
        }
    }
    Err(GlobError(format!(
        "surface rule \"{rule}\" allows {} of what `match` selects, and no second name was found for it, so nothing shows that the rule can report. Say `max: 0`, or prove the rule with a `probe`.",
        count.max.unwrap_or_default()
    )))
}

/// How many sites break a count, and none for one that a file without any breaks.
pub(crate) fn one_too_many(rule: &str, count: &Count) -> Result<Option<usize>, GlobError> {
    if count.min.unwrap_or(0.0) > 0.0 {
        return Ok(None);
    }
    let Some(max) = count.max else {
        return Err(GlobError(format!(
            "surface rule \"{rule}\" states a count with no minimum and no maximum, which nothing can violate."
        )));
    };
    // `Array.from({ length: max + 1 })`: ToLength truncates.
    let length = (max + 1.0).max(0.0).floor();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`ToLength` truncates, and the length is clamped to [0, 1e6] here"
    )]
    let length = length.min(1_000_000.0) as usize;
    Ok(Some(length))
}
