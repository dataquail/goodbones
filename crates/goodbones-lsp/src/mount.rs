//! The repository's folder as the client names it, and as it really is. The resolver answers with
//! real paths, so the engine works under the real one, as `check` does from a working directory;
//! the client hears the name it opened the folder by.

#[derive(Debug, Clone)]
pub(crate) struct Mount {
    named: String,
    real: String,
}

fn moved(path: &str, from: &str, to: &str) -> Option<String> {
    let under = path.strip_prefix(from)?;
    (under.is_empty() || under.starts_with('/')).then(|| format!("{to}{under}"))
}

impl Mount {
    pub(crate) fn of(named: &str) -> Self {
        let trimmed = named.trim_end_matches('/');
        let named = if trimmed.is_empty() { named } else { trimmed };
        let real = std::fs::canonicalize(named).map_or_else(
            |_| named.to_owned(),
            |real| real.to_string_lossy().into_owned(),
        );
        Self {
            named: named.to_owned(),
            real,
        }
    }

    pub(crate) fn root(&self) -> &str {
        &self.real
    }

    /// A path the client names, under the real folder.
    pub(crate) fn real_of(&self, path: &str) -> String {
        moved(path, &self.named, &self.real).unwrap_or_else(|| path.to_owned())
    }

    /// A path under the real folder, as the client names it.
    pub(crate) fn named_of(&self, path: &str) -> String {
        moved(path, &self.real, &self.named).unwrap_or_else(|| path.to_owned())
    }
}
