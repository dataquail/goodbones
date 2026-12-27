//! A `listedIn`, lowered: the file that has to list the names of an entry of `members`, by a path
//! whose captures are filled for each file that is judged.

use crate::kernel::facts::MemberSubject;
use crate::kernel::paths::normalize;
use crate::modules::manifest::domain::entry_files::{EntryScope, stray_brace};
use crate::modules::manifest::domain::filters::Filters;
use crate::modules::manifest::domain::glob::CaptureIndex;
use crate::modules::manifest::domain::manifest::{Globs, ListingSpec, MembersSpec};
use crate::modules::manifest::domain::probe::no_identifier;
use crate::modules::manifest::domain::requires::{lowered_template, names_in};
use crate::modules::manifest::domain::rules::{Listing, PatternList};

/// What holds a name of a subject, where something does.
fn holder_of(subject: MemberSubject) -> Option<&'static str> {
    match subject {
        MemberSubject::Members => Some("declaration"),
        MemberSubject::Implementations => Some("trait"),
        MemberSubject::MacroNames => Some("macro"),
        MemberSubject::Literals => Some("attribute"),
        MemberSubject::Calls
        | MemberSubject::Keywords
        | MemberSubject::Attributes
        | MemberSubject::Cfg
        | MemberSubject::Modules => None,
    }
}

/// A pattern of `in` that nothing which holds a name of the subject goes by, with the form to write.
pub fn holder_refused(
    subject: MemberSubject,
    globs: Option<&Globs>,
    is_letter: fn(char) -> bool,
) -> Option<String> {
    let what = match subject {
        MemberSubject::Implementations => "trait",
        MemberSubject::MacroNames => "macro",
        MemberSubject::Members
        | MemberSubject::Calls
        | MemberSubject::Keywords
        | MemberSubject::Attributes
        | MemberSubject::Cfg
        | MemberSubject::Modules
        | MemberSubject::Literals => return None,
    };
    globs?.list().into_iter().find_map(|glob| {
        let refusal = no_identifier(&glob, what, is_letter)?;
        Some(format!("states \"{glob}\" in `in`, {refusal}"))
    })
}

/// The captures that a path names, by the group of each, which has to be one for every glob of the
/// entry: a file does not say which of them it was matched by.
fn captures_named(path: &str, declared: &[CaptureIndex]) -> Result<CaptureIndex, String> {
    let mut out = CaptureIndex::new();
    for name in names_in(path) {
        let groups: Vec<Option<usize>> =
            declared.iter().map(|one| one.get(&name).copied()).collect();
        let Some(Some(first)) = groups.first().copied() else {
            return Err(format!(
                "is listed in \"{path}\", which names {{{name}}}, and neither `files` nor the node's path declares that."
            ));
        };
        if groups.iter().any(|one| *one != Some(first)) {
            return Err(format!(
                "is listed in \"{path}\", which names {{{name}}}, and that is another capture in each glob of `files`, or none in some: they declare it after other captures. Write an entry for each glob, under one `id`."
            ));
        }
        out.insert(name, first);
    }
    Ok(out)
}

/// Why no file can be at a path.
fn path_refused(path: &str, filters: Filters<'_>) -> Option<String> {
    if let Some(brace) = stray_brace(path, filters) {
        return Some(brace);
    }
    if path.contains(['*', '?']) {
        return Some(format!(
            "is listed in \"{path}\", which is a pattern. The `file` of `listedIn` is one path."
        ));
    }
    if path.starts_with('/') {
        return Some(format!(
            "is listed in \"{path}\". The `file` of `listedIn` starts at the root of the repository, with no `/` before it."
        ));
    }
    if normalize(path).split('/').next() == Some("..") {
        return Some(format!(
            "is listed in \"{path}\", which is outside the repository."
        ));
    }
    let last = path.rsplit('/').next().unwrap_or(path);
    matches!(last, "" | "." | "..")
        .then(|| format!("is listed in \"{path}\", which is a folder. Name the file in it."))
}

/// Why a `listedIn` may not stand, whatever its path is.
pub fn listing_refused(spec: &MembersSpec, is_letter: fn(char) -> bool) -> Option<String> {
    let listing = spec.listed_in.as_ref()?;
    if spec.allow.is_some() {
        return Some(
            "states `allow` and `listedIn`, and each says which names are fine. State one: a name that needs no listing goes in `matchNot`.".to_owned(),
        );
    }
    if listing.in_.is_some() && holder_of(listing.subject).is_none() {
        return Some(format!(
            "states `in` in its `listedIn`, and none of the `{}` of a file is held by anything, so nothing would be listed. Leave `in` out.",
            listing.subject.as_str()
        ));
    }
    holder_refused(listing.subject, listing.in_.as_ref(), is_letter)
        .map(|refusal| format!("{refusal} (in its `listedIn`)"))
}

/// The listing of an entry over `about`. `path` is its `file` with the alias expanded, and `in_` its
/// patterns, lowered.
pub fn lower_listing(
    spec: &ListingSpec,
    path: &str,
    in_: Option<PatternList>,
    about: &EntryScope,
    filters: Filters<'_>,
) -> Result<Listing, String> {
    if let Some(refusal) = path_refused(path, filters) {
        return Err(refusal);
    }
    Ok(Listing {
        captures: captures_named(path, &about.captures)?,
        file: lowered_template(path, filters)
            .map_err(|why| format!("is listed in \"{path}\": {why}."))?,
        subject: spec.subject,
        in_,
    })
}
