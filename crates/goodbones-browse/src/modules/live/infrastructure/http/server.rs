//! The connections: how many there may be, and how long each may take.

use std::io::{Error, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use super::head::{self, Refused};
use super::hosts::Hosts;
use super::routes::{Answer, PageFiles, Reply, answer};
use crate::modules::live::infrastructure::latest::Latest;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Each has a thread.
    pub connections: usize,
    /// A feed is a connection that stays, so there are fewer of them: they never keep a page
    /// from being read.
    pub feeds: usize,
    /// For the whole of a request's head.
    pub head: Duration,
    /// For the client to take the whole of an answer, or one event of a feed.
    pub write: Duration,
    /// How often a quiet feed says that it is there.
    pub heartbeat: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 64,
            feeds: 32,
            head: Duration::from_secs(10),
            write: Duration::from_mins(1),
            heartbeat: Duration::from_secs(25),
        }
    }
}

/// How often a feed looks whether its client has left, so that a page reloaded over and over
/// does not hold a feed for each time.
const LOOK: Duration = Duration::from_secs(1);

/// One of so many, given back when it is dropped.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn of(taken: &Arc<AtomicUsize>, most: usize) -> Option<Self> {
        let slot = Self(Arc::clone(taken));
        // Dropped past the last one, it gives back what it took.
        (taken.fetch_add(1, Ordering::SeqCst) < most).then_some(slot)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Server {
    pub hosts: Hosts,
    pub page: PageFiles,
    pub latest: Arc<Latest>,
    pub limits: Limits,
}

fn write_by(stream: &mut TcpStream, mut bytes: &[u8], deadline: Instant) -> Result<(), Error> {
    while !bytes.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        stream.set_write_timeout(Some(left))?;
        match stream.write(bytes) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(written) => bytes = bytes.get(written..).unwrap_or_default(),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Whether the client has closed its end, or the half it speaks with: no browser does that and
/// still listens. What it says is not read, since it asks once.
fn has_left(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let left = match stream.peek(&mut [0]) {
        Ok(read) => read == 0,
        Err(error) => !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
    };
    left || stream.set_nonblocking(false).is_err()
}

/// Closes once the client has what it was sent: a socket closed over bytes nobody read is reset,
/// and the answer can be lost with it.
fn close(mut stream: TcpStream, within: Duration) {
    if stream.shutdown(Shutdown::Write).is_err() {
        return;
    }
    let deadline = Instant::now() + within;
    let mut chunk = [0; 4096];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return;
        }
        if !matches!(stream.read(&mut chunk), Ok(read) if read > 0) {
            return;
        }
    }
}

fn send(
    stream: &mut TcpStream,
    reply: &Reply,
    head_only: bool,
    deadline: Instant,
) -> Result<(), Error> {
    let body = reply.body.bytes();
    let refused_method = Refused::Method.status().map(|(status, _)| status);
    let allow = if refused_method == Some(reply.status) {
        "Allow: GET, HEAD\r\n"
    } else {
        ""
    };
    let head = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: {}\r\n\
         X-Content-Type-Options: nosniff\r\n{allow}Connection: close\r\n\r\n",
        reply.status,
        reply.kind,
        body.len(),
        reply.cache
    );
    write_by(stream, head.as_bytes(), deadline)?;
    if head_only {
        return Ok(());
    }
    write_by(stream, body, deadline)
}

/// On the accepting thread, so it waits for nothing: the few bytes fit the socket's buffer.
fn turn_away(mut stream: TcpStream) {
    let busy = Reply::text("503 Service Unavailable", "too many connections are open");
    let soon = Instant::now() + Duration::from_millis(100);
    if send(&mut stream, &busy, false, soon).is_ok() {
        close(stream, Duration::from_millis(1));
    }
}

const LINGER: Duration = Duration::from_millis(500);

impl Server {
    /// Answers until the process ends. A connection that could not be taken is not the last.
    pub fn serve(self: Arc<Self>, listener: &TcpListener) {
        let connections = Arc::new(AtomicUsize::new(0));
        let feeds = Arc::new(AtomicUsize::new(0));
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                // Out of file descriptors, most likely: some are given back in a moment.
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let Some(slot) = Slot::of(&connections, self.limits.connections) else {
                turn_away(stream);
                continue;
            };
            let (server, feeds) = (Arc::clone(&self), Arc::clone(&feeds));
            // A thread that does not start drops the connection, and its slot with it.
            let _ = std::thread::Builder::new()
                .name("browse-connection".to_owned())
                .spawn(move || {
                    let _slot = slot;
                    server.connection(stream, &feeds);
                });
        }
    }

    fn connection(&self, mut stream: TcpStream, feeds: &Arc<AtomicUsize>) {
        // An event is a few bytes, wanted now.
        let _ = stream.set_nodelay(true);
        let deadline = Instant::now() + self.limits.head;
        let (reply, head_only) = match head::read(&mut stream, deadline, &self.hosts) {
            Ok(asked) => match answer(&asked.target, &self.latest, &self.page, &|| {
                has_left(&stream)
            }) {
                None => return,
                Some(Answer::Reply(reply)) => (reply, asked.head_only),
                Some(Answer::Feed) => match Slot::of(feeds, self.limits.feeds) {
                    Some(_slot) => {
                        let _ = self.feed(&mut stream, asked.head_only);
                        return;
                    }
                    None => (
                        Reply::text("503 Service Unavailable", "too many feeds are open"),
                        asked.head_only,
                    ),
                },
            },
            Err(refused) => {
                let Some((status, why)) = refused.status() else {
                    return;
                };
                (Reply::text(status, why), false)
            }
        };
        let deadline = Instant::now() + self.limits.write;
        if send(&mut stream, &reply, head_only, deadline).is_ok() {
            close(stream, LINGER);
        }
    }

    /// `hello`, then `changed` for each change, until the client leaves.
    fn feed(&self, stream: &mut TcpStream, head_only: bool) -> Result<(), Error> {
        // Before `hello`: what changes once the client has heard it is heard too.
        let changes = self.latest.subscribe();
        let say = |stream: &mut TcpStream, text: &str| {
            write_by(stream, text.as_bytes(), Instant::now() + self.limits.write)
        };
        say(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\
             X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        )?;
        if head_only {
            return Ok(());
        }
        say(stream, "event: hello\ndata: {\"live\":true}\n\n")?;
        let mut last = Instant::now();
        loop {
            let left = self.limits.heartbeat.saturating_sub(last.elapsed());
            match changes.recv_timeout(left.min(LOOK)) {
                Ok(change) => say(stream, &format!("event: changed\ndata: {change}\n\n"))?,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {
                    if has_left(stream) {
                        return Ok(());
                    }
                    if last.elapsed() < self.limits.heartbeat {
                        continue;
                    }
                    say(stream, ": keep-alive\n\n")?;
                }
            }
            last = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::{Limits, PageFiles, Server};
    use crate::modules::live::infrastructure::http::hosts::Hosts;
    use crate::modules::live::infrastructure::latest::Latest;
    use crate::modules::site::domain::ports::PageFile;
    use crate::modules::site::use_cases::render_documents::Documents;

    fn page() -> PageFiles {
        let file = |path: &str, bytes: &'static [u8]| PageFile {
            path: path.to_owned(),
            bytes: Cow::Borrowed(bytes),
        };
        PageFiles::of(vec![
            file("index.html", b"<title>t</title>"),
            file("_astro/a b.js", b"export {};"),
        ])
    }

    struct Running {
        at: SocketAddr,
        latest: Arc<Latest>,
        broken: Arc<AtomicBool>,
    }

    fn running(limits: Limits) -> Running {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        let latest = Arc::new(Latest::new());
        let broken = Arc::new(AtomicBool::new(false));
        let (collected, breaks) = (Arc::clone(&latest), Arc::clone(&broken));
        std::thread::spawn(move || {
            for run in 1..u32::MAX {
                collected.begin();
                collected.finish(if breaks.load(Ordering::SeqCst) {
                    Err("the \"manifest\" does not decode".to_owned())
                } else {
                    Ok(Documents {
                        atlas: format!("{{\"run\":{run}}}"),
                        campaigns: "{\"campaigns\":[]}".to_owned(),
                        status: "{\"live\":true}".to_owned(),
                    })
                });
            }
        });
        let server = Arc::new(Server {
            hosts: Hosts::of("127.0.0.1", at.ip()),
            page: page(),
            latest: Arc::clone(&latest),
            limits,
        });
        std::thread::spawn(move || server.serve(&listener));
        Running { at, latest, broken }
    }

    impl Running {
        fn open(&self) -> TcpStream {
            let stream = TcpStream::connect(self.at).unwrap();
            let long = Some(Duration::from_secs(20));
            stream.set_read_timeout(long).unwrap();
            stream
        }

        /// The whole answer to these bytes.
        fn raw(&self, request: &[u8]) -> String {
            let mut stream = self.open();
            stream.write_all(request).unwrap();
            rest_of(&mut stream)
        }

        fn get(&self, target: &str) -> String {
            self.raw(format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
        }

        /// A feed, past its `hello`.
        fn feed(&self) -> TcpStream {
            let mut stream = self.open();
            let request = "GET /__goodbones/events HTTP/1.1\r\nHost: localhost\r\n\r\n";
            stream.write_all(request.as_bytes()).unwrap();
            let said = until(&mut stream, "}\n\n");
            assert!(said.contains("Content-Type: text/event-stream"), "{said}");
            assert!(
                said.ends_with("event: hello\ndata: {\"live\":true}\n\n"),
                "{said}"
            );
            stream
        }
    }

    fn rest_of(stream: &mut TcpStream) -> String {
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        String::from_utf8(answer).unwrap()
    }

    fn until(stream: &mut TcpStream, end: &str) -> String {
        let mut said = String::new();
        let mut byte = [0];
        while !said.ends_with(end) {
            assert_eq!(stream.read(&mut byte).unwrap(), 1, "closed after {said:?}");
            said.push(char::from(byte[0]));
        }
        said
    }

    fn status(answer: &str) -> &str {
        answer.get(9..12).unwrap_or(answer)
    }

    fn body(answer: &str) -> &str {
        answer.split_once("\r\n\r\n").unwrap().1
    }

    #[test]
    fn it_answers_the_routes_and_the_page() {
        let server = running(Limits::default());
        let atlas = server.get("/__goodbones/atlas.json?x");
        assert_eq!(status(&atlas), "200");
        assert!(atlas.contains("Content-Type: application/json; charset=utf-8\r\n"));
        assert!(atlas.contains("Cache-Control: no-store\r\n"));
        assert_eq!(body(&atlas), "{\"run\":1}");
        assert_eq!(
            body(&server.get("/__goodbones/campaigns.json")),
            "{\"campaigns\":[]}"
        );
        assert_eq!(
            body(&server.get("/__goodbones/status.json")),
            "{\"live\":true}"
        );
        let missing = server.get("/__goodbones/nope.json");
        assert_eq!(status(&missing), "404");
        assert_eq!(
            body(&missing),
            "{\"error\":\"no such route: /__goodbones/nope.json\"}"
        );

        for page in ["/", "/index", "/index.html"] {
            let page = server.get(page);
            assert_eq!(body(&page), "<title>t</title>");
            assert!(page.contains("Content-Type: text/html; charset=utf-8\r\n"));
        }
        let script = server.get("/_astro/a%20b.js");
        assert!(script.contains("Content-Type: text/javascript; charset=utf-8\r\n"));
        assert_eq!(status(&server.get("/missing.css")), "404");

        let head = server.raw(b"HEAD / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(head.contains("Content-Length: 16\r\n"));
        assert_eq!(body(&head), "");
    }

    #[test]
    fn a_path_never_leaves_the_page() {
        let server = running(Limits::default());
        for path in [
            "/../Cargo.toml",
            "/..%2F..%2Fetc%2Fpasswd",
            "/%2e%2e/%2e%2e/etc/passwd",
            "//etc/passwd",
            "/_astro/../../index.html",
            "/index.html%00",
            "/%",
            "/__goodbones/../index.html",
        ] {
            assert_eq!(status(&server.get(path)), "404", "{path}");
        }
    }

    #[test]
    fn it_refuses_a_host_it_was_not_started_for_on_every_path() {
        let server = running(Limits::default());
        for target in ["/", "/__goodbones/atlas.json", "/__goodbones/events", "/no"] {
            let request = format!("GET {target} HTTP/1.1\r\nHost: evil.example:4321\r\n\r\n");
            let answer = server.raw(request.as_bytes());
            assert_eq!(status(&answer), "403", "{answer}");
            assert!(!answer.contains("run"));
        }
    }

    #[test]
    fn it_refuses_what_is_malformed_and_closes() {
        let server = running(Limits::default());
        let refused = |request: &str| {
            let answer = server.raw(request.as_bytes());
            assert!(answer.contains("Connection: close\r\n"), "{answer}");
            status(&answer).to_owned()
        };
        assert_eq!(refused("nonsense\r\n\r\n"), "400");
        assert_eq!(refused("GET / HTTP/1.1\r\n\r\n"), "400");
        let twice = "GET / HTTP/1.1\r\nHost: localhost\r\nHost: localhost\r\n\r\n";
        assert_eq!(refused(twice), "400");
        let long = "GET / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 4\r\n\r\nbody";
        assert_eq!(refused(long), "400");
        let chunked =
            "GET / HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
        assert_eq!(refused(chunked), "400");
        let post = server.raw(b"POST / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(status(&post), "405");
        assert!(post.contains("Allow: GET, HEAD\r\n"));
        let mut huge = b"GET / HTTP/1.1\r\nHost: localhost\r\nX: ".to_vec();
        huge.resize(17 * 1024, b'x');
        assert_eq!(status(&server.raw(&huge)), "431");
        // Two requests on one connection: the first is answered, and that is the end of it.
        let two = "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n".repeat(2);
        assert_eq!(
            server.raw(two.as_bytes()).matches("HTTP/1.1 200").count(),
            1
        );
    }

    #[test]
    fn a_client_that_sends_a_byte_at_a_time_is_not_waited_for() {
        let server = running(Limits {
            head: Duration::from_millis(400),
            ..Limits::default()
        });
        let began = Instant::now();
        let mut stream = server.open();
        let mut sending = stream.try_clone().unwrap();
        std::thread::spawn(move || {
            // Never quiet for as long as the deadline.
            for byte in b"GET / HTTP/1.1\r\nX: ".iter().chain([b'x'; 200].iter()) {
                if sending.write_all(&[*byte]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        assert_eq!(status(&until(&mut stream, "\r\n")), "408");
        let took = began.elapsed();
        assert!(took >= Duration::from_millis(400), "{took:?}");
        assert!(took < Duration::from_secs(8), "{took:?}");
    }

    #[test]
    fn who_leaves_during_a_long_collection_gives_its_place_back() {
        // Nobody collects: every document is waited for.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        let server = Arc::new(Server {
            hosts: Hosts::of("127.0.0.1", at.ip()),
            page: page(),
            latest: Arc::new(Latest::new()),
            limits: Limits {
                connections: 3,
                ..Limits::default()
            },
        });
        std::thread::spawn(move || server.serve(&listener));
        let ask = |target: &str| {
            let mut stream = TcpStream::connect(at).unwrap();
            let long = Some(Duration::from_secs(20));
            stream.set_read_timeout(long).unwrap();
            let request = format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n");
            stream.write_all(request.as_bytes()).unwrap();
            stream
        };
        let answered = |mut stream: TcpStream| {
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer);
            status(&answer).to_owned()
        };
        let waiting: Vec<TcpStream> = (0..3).map(|_| ask("/__goodbones/atlas.json")).collect();
        assert_eq!(answered(ask("/")), "503");
        // One who still waits keeps its place.
        std::thread::sleep(Duration::from_millis(2500));
        assert_eq!(answered(ask("/")), "503");
        drop(waiting);
        let deadline = Instant::now() + Duration::from_secs(20);
        while answered(ask("/")) != "200" {
            assert!(Instant::now() < deadline, "the places were not given back");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn a_server_that_is_full_says_so_and_recovers() {
        let server = running(Limits {
            connections: 3,
            ..Limits::default()
        });
        let held: Vec<TcpStream> = (0..3).map(|_| server.open()).collect();
        // It sends nothing: it is turned away without being read.
        assert_eq!(status(&rest_of(&mut server.open())), "503");
        drop(held);
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            let mut stream = server.open();
            let sent = stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
            let mut answer = Vec::new();
            if sent.is_ok()
                && stream.read_to_end(&mut answer).is_ok()
                && answer.starts_with(b"HTTP/1.1 200")
            {
                return;
            }
        }
        panic!("it never took another connection");
    }

    #[test]
    fn feeds_never_take_every_connection() {
        let server = running(Limits {
            connections: 8,
            feeds: 2,
            ..Limits::default()
        });
        let feeds = [server.feed(), server.feed()];
        assert_eq!(status(&server.get("/__goodbones/events")), "503");
        assert_eq!(status(&server.get("/")), "200");
        // One that leaves gives its place back, with nothing having changed.
        drop(feeds);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let mut stream = server.open();
            let request = b"GET /__goodbones/events HTTP/1.1\r\nHost: localhost\r\n\r\n";
            stream.write_all(request).unwrap();
            if status(&until(&mut stream, "\r\n")) == "200" {
                return;
            }
            assert!(Instant::now() < deadline, "the feeds were never given back");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn a_feed_says_hello_then_each_change_and_that_it_is_there() {
        let server = running(Limits {
            heartbeat: Duration::from_millis(100),
            ..Limits::default()
        });
        let mut feed = server.feed();
        assert_eq!(until(&mut feed, "\n\n"), ": keep-alive\n\n");
        assert_eq!(body(&server.get("/__goodbones/atlas.json")), "{\"run\":1}");
        server.latest.changed(&Arc::from("{\"files\":[\"a.ts\"]}"));
        let said = until(&mut feed, "]}\n\n");
        let changed = "event: changed\ndata: {\"files\":[\"a.ts\"]}\n\n";
        assert!(said.ends_with(changed), "{said}");
        assert_eq!(body(&server.get("/__goodbones/atlas.json")), "{\"run\":2}");
    }

    #[test]
    fn a_collection_that_fails_answers_500_and_the_server_goes_on() {
        let server = running(Limits::default());
        assert_eq!(status(&server.get("/__goodbones/atlas.json")), "200");
        server.broken.store(true, Ordering::SeqCst);
        server.latest.changed(&Arc::from("{}"));
        for route in ["atlas", "campaigns", "status"] {
            let failed = server.get(&format!("/__goodbones/{route}.json"));
            assert_eq!(status(&failed), "500");
            assert_eq!(
                body(&failed),
                "{\"error\":\"the \\\"manifest\\\" does not decode\"}"
            );
        }
        assert_eq!(status(&server.get("/")), "200");
        server.broken.store(false, Ordering::SeqCst);
        assert_eq!(status(&server.get("/__goodbones/atlas.json")), "200");
    }
}
