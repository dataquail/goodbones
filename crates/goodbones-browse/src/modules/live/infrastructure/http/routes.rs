//! What a path is answered with: a document under `/__goodbones/`, or a file of the page.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use goodbones_core::kernel::paths::extension;
use serde_json::json;

use crate::modules::live::infrastructure::latest::{Latest, Outcome};
use crate::modules::site::domain::ports::PageFile;
use crate::modules::site::use_cases::render_documents::Documents;

pub const PREFIX: &str = "/__goodbones/";

const JSON: &str = "application/json; charset=utf-8";
const TEXT: &str = "text/plain; charset=utf-8";

/// The page's files, by the path each is asked for under (`index.html`).
pub struct PageFiles(BTreeMap<String, Cow<'static, [u8]>>);

impl PageFiles {
    pub fn of(files: Vec<PageFile>) -> Self {
        Self(files.into_iter().map(|one| (one.path, one.bytes)).collect())
    }
}

pub enum Body {
    Said(String),
    File(Cow<'static, [u8]>),
    Document(Arc<Documents>, fn(&Documents) -> &str),
}

impl Body {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Said(text) => text.as_bytes(),
            Self::File(bytes) => bytes,
            Self::Document(documents, one) => one(documents).as_bytes(),
        }
    }
}

pub struct Reply {
    pub status: &'static str,
    pub kind: &'static str,
    /// `no-store` for a document; `no-cache` for the page, which a new build replaces.
    pub cache: &'static str,
    pub body: Body,
}

pub enum Answer {
    Reply(Reply),
    /// The feed of changes, which goes on.
    Feed,
}

impl Reply {
    pub fn text(status: &'static str, said: &str) -> Self {
        Self {
            status,
            kind: TEXT,
            cache: "no-store",
            body: Body::Said(said.to_owned()),
        }
    }

    fn error(status: &'static str, message: &str) -> Self {
        Self {
            status,
            kind: JSON,
            cache: "no-store",
            body: Body::Said(json!({ "error": message }).to_string()),
        }
    }

    fn document(outcome: Outcome, one: fn(&Documents) -> &str) -> Self {
        match outcome {
            Ok(documents) => Self {
                status: "200 OK",
                kind: JSON,
                cache: "no-store",
                body: Body::Document(documents, one),
            },
            Err(message) => Self::error("500 Internal Server Error", &message),
        }
    }
}

fn kind_of(path: &str) -> &'static str {
    match extension(path).as_str() {
        ".html" => "text/html; charset=utf-8",
        ".js" | ".mjs" => "text/javascript; charset=utf-8",
        ".css" => "text/css; charset=utf-8",
        ".json" | ".map" => JSON,
        ".svg" => "image/svg+xml",
        ".png" => "image/png",
        ".ico" => "image/x-icon",
        ".woff" => "font/woff",
        ".woff2" => "font/woff2",
        ".txt" => TEXT,
        _ => "application/octet-stream",
    }
}

/// `%41` for `A`. `None` for a `%` that says nothing, or for what is not UTF-8.
fn decoded(path: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut rest = path.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let digit = |one: u8| char::from(one).to_digit(16);
        let value = digit(rest.next()?)? * 16 + digit(rest.next()?)?;
        out.push(u8::try_from(value).ok()?);
    }
    String::from_utf8(out).ok()
}

/// A file of the page: `/` is `index.html`, and `/architecture` is `architecture.html`. It is
/// looked up by the name the build gave it, `..` and all, so a path never leaves the page.
fn page_file(page: &PageFiles, path: &str) -> Option<Reply> {
    let path = decoded(path)?;
    let wanted = path.strip_prefix('/')?;
    let wanted = if wanted.is_empty() || wanted.ends_with('/') {
        format!("{wanted}index.html")
    } else {
        wanted.to_owned()
    };
    let as_page = format!("{wanted}.html");
    let (name, bytes) = [wanted, as_page]
        .into_iter()
        .find_map(|name| page.0.get(&name).map(|bytes| (name, bytes.clone())))?;
    Some(Reply {
        status: "200 OK",
        kind: kind_of(&name),
        cache: "no-cache",
        body: Body::File(bytes),
    })
}

/// It may wait for a collection, as long as the client does. `None` when that has left.
pub fn answer(
    target: &str,
    latest: &Latest,
    page: &PageFiles,
    has_left: &dyn Fn() -> bool,
) -> Option<Answer> {
    let path = target.split(['?', '#']).next().unwrap_or(target);
    let document =
        |one: fn(&Documents) -> &str| Some(Reply::document(latest.current(has_left)?, one));
    Some(Answer::Reply(match path.strip_prefix(PREFIX) {
        Some("events") => return Some(Answer::Feed),
        Some("atlas.json") => document(|one| &one.atlas)?,
        Some("campaigns.json") => document(|one| &one.campaigns)?,
        Some("status.json") => document(|one| &one.status)?,
        Some(_) => Reply::error("404 Not Found", &format!("no such route: {path}")),
        None => page_file(page, path).unwrap_or_else(|| Reply::text("404 Not Found", "not found")),
    }))
}

#[cfg(test)]
mod tests {
    use super::decoded;

    #[test]
    fn a_path_is_decoded_once_and_whole() {
        assert_eq!(decoded("/a%20b").as_deref(), Some("/a b"));
        assert_eq!(decoded("/%252e").as_deref(), Some("/%2e"));
        assert_eq!(decoded("/é").as_deref(), Some("/é"));
        for broken in ["/%", "/%4", "/%zz", "/%+1", "/%ff"] {
            assert_eq!(decoded(broken), None, "{broken}");
        }
    }
}
