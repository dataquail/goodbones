//! A static export: the page as built, with the documents where it fetches them. The page finds
//! no feed there, and says it is a snapshot (`exportSite`).

use super::render_documents::Documents;
use crate::modules::site::domain::ports::{Page, SiteFailed, SiteWriter};

/// Writes over what is there, and removes nothing.
pub fn export_site_use_case(
    page: &dyn Page,
    writer: &dyn SiteWriter,
    documents: &Documents,
) -> Result<(), SiteFailed> {
    for file in page.files()? {
        writer.write(&file.path, &file.bytes)?;
    }
    for (name, text) in [
        ("atlas", &documents.atlas),
        ("campaigns", &documents.campaigns),
        ("status", &documents.status),
    ] {
        writer.write(&format!("__goodbones/{name}.json"), text.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::export_site_use_case;
    use crate::modules::site::use_cases::render_documents::Documents;
    use crate::testing::{PageFake, SiteWriterFake};

    fn documents() -> Documents {
        Documents {
            atlas: "{\"a\":1}".to_owned(),
            campaigns: "{}".to_owned(),
            status: "{\"live\":false}".to_owned(),
        }
    }

    #[test]
    fn the_page_is_written_with_the_documents_where_it_fetches_them() {
        let page = PageFake::of(&[("index.html", "<html>"), ("_astro/a.js", "a")]);
        let writer = SiteWriterFake::default();
        export_site_use_case(&page, &writer, &documents()).unwrap();
        assert_eq!(
            writer.paths(),
            [
                "__goodbones/atlas.json",
                "__goodbones/campaigns.json",
                "__goodbones/status.json",
                "_astro/a.js",
                "index.html"
            ]
        );
        assert_eq!(
            writer.text("__goodbones/atlas.json").as_deref(),
            Some("{\"a\":1}")
        );
    }

    #[test]
    fn a_page_that_is_not_there_writes_nothing() {
        let writer = SiteWriterFake::default();
        let failed = export_site_use_case(&PageFake::missing(), &writer, &documents());
        assert!(failed.is_err());
        assert!(writer.paths().is_empty());
    }
}
