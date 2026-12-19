//! The bin over real stdio. Its channels hold no message (`lsp-server` hands over one when it is
//! asked for), and its reader blocks on stdin: what the in-memory transport of `src/tests.rs`
//! cannot show.

#![forbid(unsafe_code)]
// Helpers outside a `#[test]` are test code too; clippy.toml exempts only `#[test]` bodies.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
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

    fn initialize(&mut self, root: &Path) {
        self.send(&framed(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "capabilities": {},
                "rootUri": format!("file://{}", root.to_string_lossy()),
                "initializationOptions": { "roots": ["src"] },
            },
        })));
        self.until(1);
        self.send(&framed(
            &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        ));
        self.send(&framed(
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "goodbones/sync" }),
        ));
        self.until(2);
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
