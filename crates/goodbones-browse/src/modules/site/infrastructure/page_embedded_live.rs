//! The page `astro build` left, inside this binary: with the feature `page`, whose build needs it
//! built, and not without.

use std::borrow::Cow;

use crate::modules::site::domain::ports::{Page, PageFile, SiteFailed};

#[cfg(feature = "page")]
const FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/page.rs"));
#[cfg(not(feature = "page"))]
const FILES: &[(&str, &[u8])] = &[];

pub struct PageEmbeddedLive;

impl Page for PageEmbeddedLive {
    fn files(&self) -> Result<Vec<PageFile>, SiteFailed> {
        if FILES.is_empty() {
            return Err(SiteFailed(
                "this build has no page to browse: it was built without the cargo feature `page`"
                    .to_owned(),
            ));
        }
        let files = FILES.iter().map(|(path, bytes)| PageFile {
            path: (*path).to_owned(),
            bytes: Cow::Borrowed(bytes),
        });
        Ok(files.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::PageEmbeddedLive;
    use crate::modules::site::domain::ports::Page;

    #[cfg(feature = "page")]
    #[test]
    fn the_page_is_whole() {
        let files = PageEmbeddedLive.files().unwrap();
        let index = files.iter().find(|one| one.path == "index.html").unwrap();
        let html = String::from_utf8_lossy(&index.bytes);
        let mut loaded = 0;
        for (at, _) in html.match_indices("/_astro/") {
            let rest = html.get(at + 1..).unwrap();
            let path = rest.split(['"', '\'', ')', '&']).next().unwrap();
            assert!(files.iter().any(|one| one.path == path), "{path}");
            loaded += 1;
        }
        assert!(loaded > 0, "{html}");
    }

    #[cfg(not(feature = "page"))]
    #[test]
    fn a_build_without_the_page_says_so_in_one_line() {
        let said = PageEmbeddedLive.files().unwrap_err().to_string();
        assert!(said.contains("the cargo feature `page`"), "{said}");
        assert_eq!(said.lines().count(), 1);
    }
}
