//! The program that opens an address: `open` on macOS, `xdg-open` elsewhere.

use std::process::{Command, Stdio};

use crate::ports::Opener;

pub(crate) struct OpenerLive;

impl Opener for OpenerLive {
    fn open(&self, url: &str) {
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let started = Command::new(program)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = started {
            // Waited for apart, so that it is not left a zombie while the server runs.
            std::thread::spawn(move || child.wait());
        }
    }
}
