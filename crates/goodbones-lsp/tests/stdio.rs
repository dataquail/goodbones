//! The bin over real stdio. Its channels hold no message (`lsp-server` hands over one when it is
//! asked for), and its reader blocks on stdin: what the in-memory transport of `src/tests.rs`
//! cannot show.

#![forbid(unsafe_code)]
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "an integration test's helpers are outside a `#[test]`, which clippy.toml's exemptions do not reach"
)]

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const PATIENCE: Duration = Duration::from_secs(60);

struct Server {
    child: Child,
    heard: Receiver<Value>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn framed(message: &Value) -> String {
    let body = message.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len())
}

impl Server {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_goodbones-lsp"))
            .current_dir("/")
            .env_remove("ARCHITECTURE_CONFIG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let (sender, heard) = channel();
        std::thread::spawn(move || {
            loop {
                let mut header = String::new();
                if out.read_line(&mut header).unwrap_or(0) == 0 {
                    return;
                }
                let length: usize = header
                    .trim()
                    .strip_prefix("Content-Length: ")
                    .unwrap()
                    .parse()
                    .unwrap();
                out.read_line(&mut header).unwrap();
                let mut body = vec![0; length];
                out.read_exact(&mut body).unwrap();
                if sender.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        Self { child, heard }
    }

    fn send(&mut self, text: &str) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(text.as_bytes()).unwrap();
        stdin.flush().unwrap();
    }

    /// What is heard up to the response to `id`, that included.
    fn until(&self, id: i32) -> Vec<Value> {
        let mut out = Vec::new();
        loop {
            let message = self.heard.recv_timeout(PATIENCE).unwrap();
            let last = message["id"] == id && message.get("method").is_none();
            out.push(message);
            if last {
                return out;
            }
        }
    }

    /// Opens `root`, and answers what the server says of itself.
    fn initialize(&mut self, root: &Path) -> Value {
        self.send(&framed(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "capabilities": {},
                "rootUri": format!("file://{}", root.to_string_lossy()),
                "initializationOptions": { "roots": ["src"] },
            },
        })));
        let said = self.until(1).remove(0)["result"]["serverInfo"].take();
        self.send(&framed(
            &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        ));
        self.send(&framed(
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "goodbones/sync" }),
        ));
        self.until(2);
        said
    }

    /// Closes the server's stdin, as an editor that is gone does.
    fn hang_up(&mut self) {
        self.child.stdin = None;
    }

    fn exited(&mut self) -> Option<i32> {
        let start = Instant::now();
        while start.elapsed() < PATIENCE {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }
}

const MANIFEST: &str = "resolve:
  scopes:
    - { files: \"\", language: typescript, options: { tsconfig: tsconfig.json } }
tree:
  src/:
    message: src/ reaches only itself.
    layout: open
    imports: { message: src/ reaches only itself., allow: [\"src/**\"] }
    children: {}
";

#[test]
fn edits_that_queue_while_the_tree_is_evaluated_cost_one_evaluation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("architecture.yaml"), MANIFEST).unwrap();
    std::fs::write(root.join("tsconfig.json"), "{}").unwrap();
    // Enough of a tree that evaluating it takes longer than sending an edit.
    for index in 0..300 {
        std::fs::write(
            root.join(format!("src/f{index}.ts")),
            format!(
                "import {{ x }} from \"./f{}.ts\";\nexport {{ x }};\n",
                (index + 1) % 300
            ),
        )
        .unwrap();
    }
    let mut server = Server::start();
    server.initialize(&root);

    let uri = format!("file://{}/src/f0.ts", root.to_string_lossy());
    let mut burst = String::new();
    for version in 1..=60 {
        // Each state publishes something else: one more violation than the last.
        let text: String = (0..version).fold(String::new(), |mut text, index| {
            let _ = writeln!(text, "import \"node:fs/{index}\";");
            text
        });
        burst.push_str(&framed(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": uri, "languageId": "typescript", "version": version, "text": text } },
        })));
    }
    burst.push_str(&framed(
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "goodbones/sync" }),
    ));
    server.send(&burst);

    let published: Vec<usize> = server
        .until(3)
        .iter()
        .filter(|one| one["params"]["uri"] == uri.as_str())
        .map(|one| one["params"]["diagnostics"].as_array().unwrap().len())
        .collect();
    assert_eq!(published.last(), Some(&60), "{published:?}");
    assert!(published.len() <= 15, "{published:?}");

    server.send(&framed(
        &json!({ "jsonrpc": "2.0", "id": 4, "method": "shutdown" }),
    ));
    server.until(4);
    server.send(&framed(&json!({ "jsonrpc": "2.0", "method": "exit" })));
    assert_eq!(server.exited(), Some(0));
}

#[test]
fn the_version_is_said_in_any_folder_and_to_the_client() {
    let dir = tempfile::tempdir().unwrap();
    let done = Command::new(env!("CARGO_BIN_EXE_goodbones-lsp"))
        .arg("--version")
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(done.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(done.stdout).unwrap(),
        format!("goodbones-lsp {version}\n")
    );
    assert!(done.stderr.is_empty(), "{:?}", done.stderr);

    let said = Server::start().initialize(&dir.path().canonicalize().unwrap());
    assert_eq!(said, json!({ "name": "goodbones-lsp", "version": version }));
}

#[test]
fn an_initialize_that_does_not_read_is_answered_and_ends_the_server() {
    let mut server = Server::start();
    server.send(&framed(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "capabilities": {}, "rootUri": 7 },
    })));
    // stdin stays open, as a client waiting for its answer leaves it.
    let answer = server.until(1);
    assert_eq!(answer[0]["error"]["code"], -32602, "{answer:?}");
    assert_eq!(server.exited(), Some(1));
}

#[test]
fn a_root_with_raw_brackets_is_opened() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("[demo]");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("architecture.yaml"), MANIFEST).unwrap();
    let mut server = Server::start();
    server.initialize(&root);
}

/// A campaign whose command never ends, and leaves a child of its own behind.
const HANGS: &str = "campaigns:
  type-errors:
    why: w
    how: h
    scope: [\"src/**\"]
    staleAfter: 30d
    objectives:
      tsc:
        intent: None.
        holdout: match
        match: { report: { command: sh hangs.sh, format: tsc } }
        probes: { fires: [{ path: src/a.ts, report: [{ line: 1, code: TS1, message: m }] }] }
";

fn alive(pid: &str) -> bool {
    let out = Command::new("ps")
        .args(["-o", "state=", "-p", pid.trim()])
        .output()
        .unwrap();
    !out.stdout.is_empty() && !out.stdout.starts_with(b"Z")
}

fn until(what: &str, holds: impl Fn() -> bool) {
    let start = Instant::now();
    while !holds() {
        assert!(start.elapsed() < PATIENCE, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
#[test]
fn a_command_does_not_outlive_the_server_however_it_ends() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("architecture.yaml"), format!("{MANIFEST}{HANGS}")).unwrap();
    std::fs::write(root.join("tsconfig.json"), "{}").unwrap();
    std::fs::write(
        root.join("hangs.sh"),
        "sleep 600 & echo $! $$ > pids.tmp; mv pids.tmp pids; wait\n",
    )
    .unwrap();
    let exit = framed(&json!({ "jsonrpc": "2.0", "method": "exit" }));
    let shutdown = framed(&json!({ "jsonrpc": "2.0", "id": 9, "method": "shutdown" }));
    for end in ["stdin", "exit", "shutdown"] {
        let mut server = Server::start();
        server.initialize(&root);
        until("the command starts", || root.join("pids").exists());
        let pids = std::fs::read_to_string(root.join("pids")).unwrap();
        let pids: Vec<&str> = pids.split_whitespace().collect();
        assert!(pids.iter().all(|pid| alive(pid)), "{end}");
        match end {
            "stdin" => server.hang_up(),
            "exit" => server.send(&exit),
            _ => {
                server.send(&shutdown);
                server.until(9);
                // Gone already, whenever the client gets to `exit`.
                until("gone at shutdown", || pids.iter().all(|pid| !alive(pid)));
                server.send(&exit);
            }
        }
        assert_eq!(server.exited(), Some(0), "{end}");
        until(end, || pids.iter().all(|pid| !alive(pid)));
        std::fs::remove_file(root.join("pids")).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn of_two_keys_alike_a_no_keeps_every_command_from_running() {
    let campaign = "campaigns:
  type-errors:
    why: The types hold.
    how: Fix the type.
    scope: [\"src/**\"]
    staleAfter: 30d
    objectives:
      tsc:
        intent: Nothing fails to check.
        holdout: match
        match: { report: { command: touch ran, format: tsc } }
        probes: { fires: [{ path: src/a.ts, report: [{ line: 1, code: TS1, message: m }] }] }
tree:
";
    for (options, runs) in [
        (
            r#"{"roots":["src"],"commands":false,"commands":true}"#,
            false,
        ),
        (
            r#"{"roots":["src"],"commands":true,"commands":false}"#,
            false,
        ),
        (r#"{"roots":["src"],"commands":true,"commands":true}"#, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(
            root.join("architecture.yaml"),
            MANIFEST.replace("tree:\n", campaign),
        )
        .unwrap();
        std::fs::write(root.join("tsconfig.json"), "{}").unwrap();
        let mut server = Server::start();
        let initialize = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"capabilities":{{}},"rootUri":"file://{}","initializationOptions":{options}}}}}"#,
            root.to_string_lossy()
        );
        server.send(&format!(
            "Content-Length: {}\r\n\r\n{initialize}",
            initialize.len()
        ));
        server.until(1);
        server.send(&framed(
            &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        ));
        let start = Instant::now();
        let waited = if runs {
            PATIENCE
        } else {
            Duration::from_millis(500)
        };
        while start.elapsed() < waited && !root.join("ran").exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(root.join("ran").exists(), runs, "{options}");
    }
}
