//! `browse` as the built bin runs it: with its page inside, and in a build without one.
#![forbid(unsafe_code)]

use std::path::Path;
use std::process::Command;

fn browse(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_architecture"));
    command
        .arg("browse")
        .args(args)
        .current_dir(root)
        .env_remove("ARCHITECTURE_CONFIG")
        .env_remove("ARCHITECTURE_NOW");
    command
}

#[cfg(not(feature = "page"))]
#[test]
fn a_build_without_the_page_says_so_in_one_line() {
    let dir = tempfile::tempdir().unwrap();
    for args in [&["src"][..], &["build", "--out", "site"]] {
        let done = browse(dir.path(), args).output().unwrap();
        assert_eq!(done.status.code(), Some(1));
        assert!(done.stdout.is_empty());
        assert_eq!(
            String::from_utf8(done.stderr).unwrap(),
            "\nthis build has no page to browse: it was built without the cargo feature `page`\n"
        );
    }
}

#[cfg(feature = "page")]
#[test]
fn the_page_it_carries_is_served_with_all_that_it_loads() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::Stdio;

    struct Running(std::process::Child);
    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/a.ts"), "export const a = 1;\n").unwrap();
    std::fs::write(
        dir.path().join("architecture.yaml"),
        "resolve: { scopes: [], unresolved: \"off\" }\ntree:\n  src/: { layout: open, children: {} }\n",
    )
    .unwrap();

    let started = browse(dir.path(), &["src", "--port", "0"])
        .stdout(Stdio::piped())
        .spawn();
    let mut running = Running(started.unwrap());
    let mut said = String::new();
    BufReader::new(running.0.stdout.take().unwrap())
        .read_line(&mut said)
        .unwrap();
    let at = said.split("http://").nth(1).unwrap();
    let at = at.split('/').next().unwrap();
    let get = |path: &str| {
        let mut stream = std::net::TcpStream::connect(at).unwrap();
        let request = format!("GET {path} HTTP/1.1\r\nHost: {at}\r\n\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        String::from_utf8_lossy(&answer).into_owned()
    };
    let index = get("/");
    assert!(index.starts_with("HTTP/1.1 200 "), "{index}");
    let mut loaded = 0;
    for part in index.split("/_astro/").skip(1) {
        let name = part.split(['"', '\'', ')', '&']).next().unwrap();
        let answer = get(&format!("/_astro/{name}"));
        assert!(answer.starts_with("HTTP/1.1 200 "), "{name}: {answer}");
        loaded += 1;
    }
    assert!(loaded > 0, "{index}");
    let atlas = get("/__goodbones/atlas.json");
    assert!(atlas.contains("src/a.ts"), "{atlas}");
}
