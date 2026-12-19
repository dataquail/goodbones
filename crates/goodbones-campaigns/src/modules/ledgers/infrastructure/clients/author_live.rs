//! The author git is configured with (`authorOf` in `git.client-live.ts`), else the one
//! `GIT_AUTHOR_EMAIL` names.

use goodbones_core::kernel::js_text::decode_text;
use goodbones_core::kernel::js_text::is_js_whitespace;

use super::git_process::git;
use crate::modules::ledgers::domain::ports::clients::AuthorClient;

pub struct AuthorLive {
    repo_root: String,
    environment: Option<String>,
}

impl AuthorLive {
    /// `environment` is what `GIT_AUTHOR_EMAIL` holds.
    pub fn new(repo_root: &str, environment: Option<String>) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
            environment,
        }
    }

    fn configured(&self) -> Option<String> {
        let run = git(&self.repo_root)
            .args(["config", "user.email"])
            .output()
            .ok()?;
        let email = decode_text(&run.stdout);
        let email = email.trim_matches(is_js_whitespace);
        (run.status.success() && !email.is_empty()).then(|| email.to_owned())
    }
}

impl AuthorClient for AuthorLive {
    fn email(&self) -> Option<String> {
        self.configured()
            .or_else(|| self.environment.clone().filter(|one| !one.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ledgers::domain::services::author::author_of;

    #[test]
    fn it_is_the_repositorys_configured_email_then_the_environments() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy();
        let run = |args: &[&str]| assert!(git(&root).args(args).status().unwrap().success());
        run(&["init", "-q"]);
        run(&["config", "user.email", " me@example.com "]);
        let live = AuthorLive::new(&root, Some("env@example.com".to_owned()));
        assert_eq!(live.email().as_deref(), Some("me@example.com"));
        assert_eq!(author_of(Some("you"), &live).as_deref(), Some("you"));
        assert_eq!(
            author_of(Some(""), &live).as_deref(),
            Some("me@example.com")
        );

        // An empty one in the repository hides any the user's own configuration holds.
        run(&["config", "user.email", ""]);
        assert_eq!(live.email().as_deref(), Some("env@example.com"));
        assert_eq!(AuthorLive::new(&root, None).email(), None);
        assert_eq!(AuthorLive::new(&root, Some(String::new())).email(), None);
    }
}
