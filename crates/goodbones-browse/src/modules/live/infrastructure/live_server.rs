//! The page, served and kept current: the server and the watcher on threads of their own, and
//! the repository collected on the caller's.

use std::convert::Infallible;
use std::net::{IpAddr, TcpListener};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use goodbones_core::kernel::clock::iso_instant;
use serde_json::json;

use super::http::hosts::Hosts;
use super::http::routes::PageFiles;
use super::http::server::{Limits, Server};
use super::latest::Latest;
use super::watch::relevance::under;
use super::watch::tree::Reach;
use super::watch::watcher::{RepositoryWatcher, WatchOptions};
use crate::modules::live::domain::burst::Pace;
use crate::modules::live::domain::ports::clients::{Collection, RepositoryClient};
use crate::modules::live::domain::watched::Watched;
use crate::modules::site::domain::ports::PageFile;
use crate::modules::site::use_cases::render_documents::Documents;

/// A file system's clock may tick slower than the system's, so that a file written after a
/// collection began is dated before it.
const TICK: Duration = Duration::from_millis(20);

/// It has its address, and answers nobody yet.
pub struct LiveServer {
    listener: TcpListener,
    server: Server,
    url: String,
}

/// What a feed says of a change: the files, from the repository where they are in it.
fn change_of(repo_root: &str, files: &[String]) -> Arc<str> {
    let files: Vec<&str> = files
        .iter()
        .map(|one| under(repo_root, one).unwrap_or(one))
        .collect();
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64);
    Arc::from(json!({ "files": files, "at": iso_instant(at) }).to_string())
}

impl LiveServer {
    /// `host` is a name or an address, and port 0 is any that is free.
    pub fn bind(host: &str, port: u16, page: Vec<PageFile>) -> Result<Self, String> {
        let plain = host
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(host);
        let failed =
            |error: std::io::Error| format!("could not listen on {host}, port {port}: {error}");
        let listener = TcpListener::bind((plain, port)).map_err(failed)?;
        let bound = listener.local_addr().map_err(failed)?;
        let shown = match plain.parse::<IpAddr>() {
            _ if bound.ip().is_unspecified() => "localhost".to_owned(),
            Ok(IpAddr::V6(address)) => format!("[{address}]"),
            _ => plain.to_owned(),
        };
        Ok(Self {
            listener,
            server: Server {
                hosts: Hosts::of(plain, bound.ip()),
                page: PageFiles::of(page),
                latest: Arc::new(Latest::new()),
                limits: Limits::default(),
            },
            url: format!("http://{shown}:{}/", bound.port()),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Serves until the process ends. `say` is what the user should know, on this thread.
    pub fn run(
        self,
        repo_root: &str,
        repository: &dyn RepositoryClient<Documents>,
        say: &dyn Fn(&str),
    ) -> Result<Infallible, String> {
        let latest = Arc::clone(&self.server.latest);
        let (warn, warned) = channel();
        let (told, root) = (Arc::clone(&latest), repo_root.to_owned());
        let watcher = RepositoryWatcher::start(WatchOptions {
            reach: Reach::of_this_system(),
            pace: Pace::default(),
            changed: Box::new(move |files| told.changed(&change_of(&root, &files))),
            say: Box::new(move |said| {
                let _ = warn.send(said.to_owned());
            }),
        });
        let watcher = match watcher {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                say(&format!(
                    "the repository cannot be watched, so the page stays as it is until the next start: {error}"
                ));
                None
            }
        };
        let (server, listener) = (Arc::new(self.server), self.listener);
        std::thread::Builder::new()
            .name("browse-server".to_owned())
            .spawn(move || server.serve(&listener))
            .map_err(|error| format!("could not start the server: {error}"))?;

        let mut watched = Watched::default();
        loop {
            latest.begin();
            let began = SystemTime::now();
            let Collection {
                documents,
                watched: found,
            } = repository.collect(watcher.is_some());
            watched = if documents.is_ok() {
                found
            } else {
                found.and(&watched)
            };
            // Before anyone has the documents: whoever does hears of every change after them.
            if let Some(watcher) = &watcher {
                let since = began.checked_sub(TICK).unwrap_or(began);
                let _ = watcher.aim(watched.clone(), since).recv();
            }
            for said in warned.try_iter() {
                say(&said);
            }
            latest.finish(documents);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LiveServer, change_of};

    #[test]
    fn its_address_is_one_to_open() {
        let url = |host: &str| {
            let server = LiveServer::bind(host, 0, Vec::new()).unwrap();
            let port = server.listener.local_addr().unwrap().port().to_string();
            server.url().replace(&port, "PORT")
        };
        assert_eq!(url("127.0.0.1"), "http://127.0.0.1:PORT/");
        assert_eq!(url("0.0.0.0"), "http://localhost:PORT/");
        assert_eq!(url("localhost"), "http://localhost:PORT/");
    }

    #[test]
    fn a_port_that_is_taken_is_said() {
        let first = LiveServer::bind("127.0.0.1", 0, Vec::new()).unwrap();
        let port = first.listener.local_addr().unwrap().port();
        let refused = LiveServer::bind("127.0.0.1", port, Vec::new()).err();
        let said = refused.unwrap();
        let expected = format!("could not listen on 127.0.0.1, port {port}: ");
        assert!(said.starts_with(&expected), "{said}");
    }

    #[test]
    fn a_change_names_its_files_from_the_repository() {
        let said = change_of(
            "/repo",
            &["/repo/src/a.ts".to_owned(), "/git/HEAD".to_owned()],
        );
        assert!(said.contains("[\"src/a.ts\",\"/git/HEAD\"]"), "{said}");
    }
}
