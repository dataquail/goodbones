//! What `browse` and `browse build` print.

use goodbones_browse::modules::site::use_cases::render_documents::Collected;
use goodbones_core::kernel::paths;

/// `out` is relative where it reads well, and absolute where it leaves the repository.
pub(crate) fn render_export(repo_root: &str, out: &str, collected: &Collected) -> String {
    let relative = paths::relative(repo_root, out);
    let at = if relative.is_empty() {
        "."
    } else if relative.starts_with("..") {
        out
    } else {
        &relative
    };
    format!(
        "wrote {at}: {} files, {} campaigns. Serve it from the root of a host.\n",
        collected.atlas.files.len(),
        collected.campaigns.campaigns.len()
    )
}

/// Said once, when the address is taken.
pub(crate) fn render_serving(url: &str, repo_root: &str, roots: &[String]) -> String {
    format!(
        "browse: {url} over {} ({}); watching for changes.\n",
        paths::basename(repo_root),
        roots.join(", ")
    )
}
