//! What this host is composed of: the language packs, each with the reader that places its facts,
//! and the families it carries. `main` builds these once.

use goodbones_typescript::{EdgeForm, ReadFacts, TypescriptLanguage, read_text};

use goodbones_core::ports::Language;

use crate::campaigns::CampaignsHost;
use crate::sites::{SiteBinding, SiteEdge, SiteName, SiteReader, Sites, Span};

/// Everything the server is composed with.
pub struct Composition<'a> {
    pub languages: &'a [&'a dyn Language],
    pub site_readers: &'a [&'a dyn SiteReader],
    pub campaigns: &'a dyn CampaignsHost,
}

/// The TypeScript pack's spans (#167), for the files the pack reads.
pub struct TypescriptSites<'l> {
    pub language: &'l TypescriptLanguage,
}

fn span(start: u32, end: u32) -> Span {
    Span {
        start: start as usize,
        end: end as usize,
    }
}

macro_rules! span_of {
    ($span:expr) => {
        span($span.start, $span.end)
    };
}

fn sites_of_read(read: ReadFacts) -> Sites {
    Sites {
        edges: read
            .edges
            .into_iter()
            .map(|edge| SiteEdge {
                rewritable: edge.form == EdgeForm::Import,
                span: span_of!(edge.span),
                bindings: edge
                    .bindings
                    .into_iter()
                    .map(|binding| SiteBinding {
                        span: span_of!(binding.span),
                        symbol: binding.symbol,
                        kind: binding.kind,
                        local: binding.local,
                    })
                    .collect(),
                specifier: edge.specifier,
            })
            .collect(),
        member_sites: read
            .member_sites
            .into_iter()
            .map(|site| SiteName {
                span: span_of!(site.span),
                name: site.name,
            })
            .collect(),
        export_sites: read
            .export_sites
            .into_iter()
            .map(|site| SiteName {
                span: span_of!(site.span),
                name: site.name,
            })
            .collect(),
    }
}

impl SiteReader for TypescriptSites<'_> {
    fn sites_of(&self, file: &str, text: &str) -> Option<Sites> {
        let ours = self
            .language
            .extensions()
            .iter()
            .any(|extension| file.ends_with(extension.as_str()))
            && !self.language.is_ignored(file);
        ours.then(|| sites_of_read(read_text(file, text)))
    }
}
