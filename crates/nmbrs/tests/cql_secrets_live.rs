// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! A run's password is in none of the files its session leaves
//! (SRD-122).
//!
//! Every test here is ignored by default: it needs a CQL database on
//! `localhost:9042` (or the host that `local/cql_live.conf` names, see
//! `live_target/mod.rs`) that accepts a session given any credentials.
//! Run them with
//!
//! ```text
//! cargo test -p nmbrs --test cql_secrets_live -- --ignored
//! ```
//!
//! Each test runs one read against the database with a password no
//! other text holds, then reads every file under the sandbox the run
//! was confined to, the session directory included, as bytes.

use std::path::{Path, PathBuf};
use std::process::Command;

mod live_target;

/// One read that any CQL database answers.
const WORKLOAD: &str = r#"description: One read, for a run given credentials (SRD-122).

params:
  adapter: cql
  host: localhost
  username: ""
  password: ""

phases:
  read:
    cycles: 3
    ops:
      version:
        raw: "SELECT release_version FROM system.local"
"#;

/// A fresh directory under the test tmp dir.
fn sandbox(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nmbrs-cql-secrets-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    std::fs::create_dir_all(&dir).expect("create sandbox");
    dir
}

/// Every file under `dir`, at any depth.
fn files_under(dir: &Path, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read a directory") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            files_under(&path, into);
        } else {
            into.push(path);
        }
    }
}

/// The files under `dir` whose bytes hold `needle`.
fn files_holding(dir: &Path, needle: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    files_under(dir, &mut files);
    files
        .into_iter()
        .filter(|path| {
            let bytes = std::fs::read(path).expect("read a file");
            bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        })
        .collect()
}

/// Run the workload in a sandbox with `credentials` on the command
/// line; the run must pass. Returns the session directory.
fn run_with(dir: &Path, credentials: &[String]) -> PathBuf {
    let target = live_target::LiveTarget::unauthenticated();
    let host = target.value("host").to_string();
    let workload = dir.join("one_read.yaml");
    std::fs::write(&workload, WORKLOAD).expect("write workload");
    let session = dir.join("session");
    let output = Command::new(env!("CARGO_BIN_EXE_nmbrs"))
        .current_dir(dir)
        .env("HOME", "/nonexistent")
        .env_remove("CARGO_MANIFEST_DIR")
        .arg("run")
        .arg(format!("workload={}", workload.display()))
        .arg(format!("host={host}"))
        .arg("username=nmbrs_probe")
        .args(credentials)
        .arg("--session-path")
        .arg(&session)
        .output()
        .expect("nmbrs failed to start");
    assert!(
        output.status.success(),
        "run against {host}:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for stream in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(stream);
        assert!(
            !text.contains("zz-secret-"),
            "the console holds it:\n{text}"
        );
    }
    session
}

#[test]
#[ignore = "needs a CQL database on localhost:9042 (or local/cql_live.conf)"]
fn a_password_is_in_no_file_of_its_session() {
    let secret = "zz-secret-on-the-command-line";
    let dir = sandbox("param");
    let session = run_with(&dir, &[format!("password={secret}")]);
    assert_eq!(files_holding(&dir, secret), Vec::<PathBuf>::new());
    // What is stored says a password was given.
    assert!(
        !files_holding(&session, "<secret>").is_empty(),
        "the session should record that a password was given"
    );
}

#[test]
#[ignore = "needs a CQL database on localhost:9042 (or local/cql_live.conf)"]
fn a_password_file_leaves_its_path_and_not_its_content() {
    let secret = "zz-secret-in-a-file";
    let dir = sandbox("file");
    // The file is kept outside the sandbox that is searched.
    let keep = sandbox("file-keep");
    let file = keep.join("password");
    std::fs::write(&file, format!("{secret}\n")).expect("write the password file");
    let session = run_with(&dir, &[format!("password_file={}", file.display())]);
    assert_eq!(files_holding(&dir, secret), Vec::<PathBuf>::new());
    assert!(
        !files_holding(&session, &file.display().to_string()).is_empty(),
        "the session should record the file's path"
    );
}

/// A workload that gives a secret param a value is refused before it
/// runs, and the refusal does not repeat the value. This needs no
/// database.
#[test]
fn a_workload_holding_a_password_is_refused() {
    let dir = sandbox("workload");
    let workload = dir.join("holds_a_password.yaml");
    std::fs::write(
        &workload,
        WORKLOAD.replace("password: \"\"", "password: zz-secret-in-a-workload"),
    )
    .expect("write workload");
    let output = Command::new(env!("CARGO_BIN_EXE_nmbrs"))
        .current_dir(&dir)
        .env("HOME", "/nonexistent")
        .env_remove("CARGO_MANIFEST_DIR")
        .arg("run")
        .arg(format!("workload={}", workload.display()))
        .arg("--session-path")
        .arg(dir.join("session"))
        .output()
        .expect("nmbrs failed to start");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "the run should be refused:\n{text}"
    );
    assert!(text.contains("secret param(s) [password]"), "{text}");
    assert!(!text.contains("zz-secret-in-a-workload"), "{text}");
}
