//! What this host is composed of: the language packs, each with the reader that places its facts,
//! and the families it carries. The server builds these once, when it learns the repository.

use goodbones_core::kernel::facts::{ExportSite, MemberSite};
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::ports::Language;
use goodbones_typescript::{EdgeForm, ReadFacts, TypescriptLanguage, parses, read_text};

use crate::campaigns::CampaignsHost;
use crate::overlay::Overlay;
use crate::rust_pack::RustPack;
use crate::sites::{Placed, SiteBinding, SiteEdge, SiteReader, Sites, Span};

/// Everything the server is composed with.
pub(crate) struct Composition<'a> {
    pub languages: &'a [&'a dyn Language],
    pub site_readers: &'a [&'a dyn SiteReader],
    /// The files the packs and the families read.
    pub overlay: &'a Overlay,
    /// The Rust pack, which is also the one reader of a `Cargo.toml`.
    pub rust: &'a RustPack<'a>,
    pub campaigns: CampaignsHost,
    /// The order `localeCompare` sorts by in this process's locale.
    pub collation: &'a Collation,
}

/// The TypeScript pack's spans (#167), for the files the pack reads.
pub(crate) struct TypescriptSites<'l> {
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

fn sites_of_read(file: &str, read: ReadFacts) -> Sites {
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
                        path: None,
                        glob: false,
                        declares: false,
                    })
                    .collect(),
                specifier: edge.specifier,
            })
            .collect(),
        member_sites: read
            .member_sites
            .into_iter()
            .map(|site| Placed {
                span: span_of!(site.span),
                site: MemberSite {
                    file: file.to_owned(),
                    subject: site.subject,
                    name: site.name,
                    in_: site.in_,
                    declares: site.declares,
                    kind: None,
                },
            })
            .collect(),
        export_sites: read
            .export_sites
            .into_iter()
            .map(|site| Placed {
                span: span_of!(site.span),
                site: ExportSite {
                    file: file.to_owned(),
                    name: site.name,
                    kind: site.kind,
                    declares: site.declares,
                    reexport: site.reexport,
                },
            })
            .collect(),
        ..Sites::default()
    }
}

impl TypescriptSites<'_> {
    fn reads(&self, file: &str) -> bool {
        self.language
            .extensions()
            .iter()
            .any(|extension| file.ends_with(extension.as_str()))
    }
}

impl SiteReader for TypescriptSites<'_> {
    fn sites_of(&self, file: &str, text: &str, _with_literals: bool) -> Option<Sites> {
        self.reads(file)
            .then(|| sites_of_read(file, read_text(file, text)))
    }

    fn parses(&self, file: &str, text: &str) -> Option<bool> {
        self.reads(file).then(|| parses(file, text))
    }
}
