//! The head of a request, read under a deadline and refused unless it is one this server answers.

use std::io::{ErrorKind, Read};
use std::net::TcpStream;
use std::time::Instant;

use super::hosts::Hosts;

/// A browser's is a kilobyte or two.
const LONGEST: usize = 16 * 1024;
const MOST_HEADERS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// As written, from its `/`.
    pub target: String,
    /// `HEAD`: the answer without its body.
    pub head_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Nothing to answer: the client left.
    Gone,
    Malformed(&'static str),
    Stranger,
    Method,
    Late,
    Long,
}

impl Refused {
    pub fn status(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Gone => None,
            Self::Malformed(why) => Some(("400 Bad Request", why)),
            Self::Stranger => Some((
                "403 Forbidden",
                "this server was not started for that host; name it with --host",
            )),
            Self::Method => Some(("405 Method Not Allowed", "only GET and HEAD are answered")),
            Self::Late => Some(("408 Request Timeout", "the request took too long to arrive")),
            Self::Long => Some((
                "431 Request Header Fields Too Large",
                "the request's head is too long",
            )),
        }
    }
}

/// `None` while there is more to come.
fn parse(bytes: &[u8], hosts: &Hosts) -> Result<Option<Asked>, Refused> {
    let mut headers = [httparse::EMPTY_HEADER; MOST_HEADERS];
    let mut request = httparse::Request::new(&mut headers);
    match request.parse(bytes) {
        Ok(httparse::Status::Complete(_)) => {}
        Ok(httparse::Status::Partial) => return Ok(None),
        Err(httparse::Error::TooManyHeaders) => return Err(Refused::Long),
        Err(_) => return Err(Refused::Malformed("the request is malformed")),
    }
    let values = |name: &str| {
        request
            .headers
            .iter()
            .filter(|one| one.name.eq_ignore_ascii_case(name))
            .map(|one| one.value)
            .collect::<Vec<_>>()
    };
    // Whose page is asking comes first: a stranger learns nothing else.
    match values("host").as_slice() {
        [host] if hosts.admits(host) => {}
        [_] => return Err(Refused::Stranger),
        _ => return Err(Refused::Malformed("a request names one Host")),
    }
    let announces_a_body = !values("transfer-encoding").is_empty()
        || values("content-length").iter().any(|one| *one != b"0");
    if announces_a_body {
        return Err(Refused::Malformed("a request here has no body"));
    }
    let head_only = match request.method {
        Some("GET") => false,
        Some("HEAD") => true,
        _ => return Err(Refused::Method),
    };
    match request.path {
        Some(target) if target.starts_with('/') => Ok(Some(Asked {
            target: target.to_owned(),
            head_only,
        })),
        _ => Err(Refused::Malformed("a request names a path here")),
    }
}

/// The deadline is for the whole head: a client that sends a byte at a time does not move it.
pub fn read(stream: &mut TcpStream, deadline: Instant, hosts: &Hosts) -> Result<Asked, Refused> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 2048];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Refused::Late);
        }
        if stream.set_read_timeout(Some(left)).is_err() {
            return Err(Refused::Gone);
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(Refused::Gone),
            Ok(read) => bytes.extend(chunk.iter().take(read)),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return Err(Refused::Late);
            }
            Err(_) => return Err(Refused::Gone),
        }
        if let Some(asked) = parse(&bytes, hosts)? {
            return Ok(asked);
        }
        if bytes.len() >= LONGEST {
            return Err(Refused::Long);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Asked, Refused, parse};
    use crate::modules::live::infrastructure::http::hosts::Hosts;

    fn read(request: &str) -> Result<Option<Asked>, Refused> {
        let hosts = Hosts::of("127.0.0.1", "127.0.0.1".parse().unwrap());
        parse(request.replace('\n', "\r\n").as_bytes(), &hosts)
    }

    fn asked(target: &str, head_only: bool) -> Asked {
        Asked {
            target: target.to_owned(),
            head_only,
        }
    }

    #[test]
    fn it_reads_a_get_and_a_head() {
        let host = "HTTP/1.1\nHost: localhost:4321\n\n";
        assert_eq!(
            read(&format!("GET /a?b {host}")),
            Ok(Some(asked("/a?b", false)))
        );
        assert_eq!(read(&format!("HEAD / {host}")), Ok(Some(asked("/", true))));
        assert_eq!(read("GET / HTTP/1.1\nHost: local"), Ok(None));
        let none = "GET / HTTP/1.1\nHost: localhost\nContent-Length: 0\n\n";
        assert_eq!(read(none), Ok(Some(asked("/", false))));
    }

    #[test]
    fn it_refuses_what_it_does_not_answer() {
        let malformed = |request: &str| matches!(read(request), Err(Refused::Malformed(_)));
        assert!(malformed("GET / HTTP/1.1\n\n"));
        assert!(malformed(
            "GET / HTTP/1.1\nHost: localhost\nhost: localhost\n\n"
        ));
        assert!(malformed(
            "GET / HTTP/1.1\nHost: localhost\nContent-Length: 3\n\nabc"
        ));
        assert!(malformed(
            "GET / HTTP/1.1\nHost: localhost\nTransfer-Encoding: chunked\n\n"
        ));
        assert!(malformed(
            "GET http://localhost/ HTTP/1.1\nHost: localhost\n\n"
        ));
        assert!(malformed("GET / HTTP/1.1\nHost localhost\n\n"));
        assert!(malformed("\u{16}\u{3}\u{1}"));
        let post = "POST / HTTP/1.1\nHost: localhost\n\n";
        assert_eq!(read(post), Err(Refused::Method));
        // A stranger is told so whatever else is wrong.
        let stranger = "POST / HTTP/1.1\nHost: evil.example\nContent-Length: 3\n\n";
        assert_eq!(read(stranger), Err(Refused::Stranger));
    }
}
