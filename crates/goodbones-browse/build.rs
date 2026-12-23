#![forbid(unsafe_code)]
//! With the feature `page`, writes the table of the built page's files that
//! `page_embedded_live.rs` includes. Without it, does nothing: no Node, and no page.

use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Where `astro build` leaves the page, from this crate. The one place that says so.
const PAGE: &str = "../../packages/browser/build/site";

fn files_in(folder: &Path, under: &str, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let at = entry?.path();
        let name = at.file_name().unwrap_or_default().to_string_lossy();
        let path = format!("{under}{name}");
        if std::fs::metadata(&at)?.is_dir() {
            files_in(&at, &format!("{path}/"), out)?;
        } else {
            out.push((path, at));
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_PAGE").is_none() {
        return Ok(());
    }
    let root = std::env::var("CARGO_MANIFEST_DIR")?;
    let page = Path::new(&root).join(PAGE);
    println!("cargo::rerun-if-changed={}", page.display());
    if std::fs::metadata(page.join("index.html")).is_err() {
        println!(
            "cargo::error=the feature `page` embeds the browser's page, which is not built: {} has no index.html. Run `pnpm --filter @goodbones/browser run build:page` first.",
            page.display()
        );
        return Ok(());
    }
    let mut files = Vec::new();
    files_in(&page, "", &mut files)?;
    files.sort();
    let mut table = String::from("&[\n");
    for (path, at) in files {
        let at = std::fs::canonicalize(at)?.to_string_lossy().into_owned();
        writeln!(table, "    ({path:?}, include_bytes!({at:?})),")?;
    }
    table.push_str("]\n");
    let out = std::env::var("OUT_DIR")?;
    std::fs::write(Path::new(&out).join("page.rs"), table)?;
    Ok(())
}
