//! The bin over argv the process hands it as it is: an argument that is not UTF-8 is read
//! lossily, never a panic (exit 101).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::process::Command;

#[test]
fn an_argument_that_is_not_utf8_is_read_lossily() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_architecture"))
        .current_dir(dir.path())
        .arg("check")
        .arg(OsString::from_vec(b"src/caf\xe9.ts".to_vec()))
        .env_remove("ARCHITECTURE_CONFIG")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("no architecture manifest found"),
        "{stderr}"
    );
}
