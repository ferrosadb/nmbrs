// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! A workload's `metric` rules (SRD-120): `nmbrs check` reads what a
//! run measured from the session's store and holds it to what the
//! workload says it must be.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A workload of one phase of six cycles, with `rules` after it.
fn workload(rules: &str) -> String {
    format!(
        r#"
scenarios:
  default: [a]
phases:
  a:
    cycles: 6
    ops:
      one:
        stmt: "cycle {{cycle}}"
        metrics:
          high: {{ value: "(cycle + 1) * 3.0", kind: gauge }}
          low: {{ value: "(cycle + 1) * 2.0", kind: gauge }}
{rules}"#
    )
}

/// A fresh directory under the test tmp dir.
fn sandbox(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nmbrs-metric-rules-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    std::fs::create_dir_all(&dir).expect("create sandbox");
    dir
}

/// `nmbrs check` of a workload with `rules`, run in `dir`: whether it
/// passed, and what it printed.
fn check(dir: &Path, rules: &str) -> (bool, String) {
    let path = dir.join("workload.yaml");
    std::fs::write(&path, workload(rules)).expect("write workload");
    let output = Command::new(env!("CARGO_BIN_EXE_nmbrs"))
        .current_dir(dir)
        .env("HOME", "/nonexistent")
        .env_remove("CARGO_MANIFEST_DIR")
        .arg("check")
        .arg(&path)
        .output()
        .expect("nmbrs failed to start");
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

#[test]
fn a_rule_that_holds_passes() {
    let (passed, said) = check(
        &sandbox("holds"),
        "#@ run\n\
         #@ expect 1 completed, 0 failed\n\
         #@ metric high / ignoring(family) low\n\
         #@   is 1.5\n\
         #@   within 0.1%\n\
         #@   series one\n\
         #@ metric high\n\
         #@   at-least 3\n\
         #@   at-most 18\n\
         #@   series each\n\
         #@ metric no_such_family\n\
         #@   series none\n",
    );
    assert!(passed, "{said}");
}

#[test]
fn a_rule_that_does_not_hold_fails_and_shows_the_value() {
    let (passed, said) = check(
        &sandbox("fails"),
        "#@ run\n\
         #@ metric high / ignoring(family) low\n\
         #@   is 2\n\
         #@   within 0.01\n\
         #@   series one\n",
    );
    assert!(!passed, "{said}");
    assert!(
        said.contains("= 1.5 is 0.5 from 2, more than 0.01"),
        "{said}"
    );
    assert!(
        said.contains("required: one series, is 2 within 0.01"),
        "{said}"
    );
}

/// A query that returns nothing does not pass a rule that expected a
/// value, and every rule of a case is reported.
#[test]
fn an_empty_result_fails_and_no_failure_hides_another() {
    let (passed, said) = check(
        &sandbox("empty"),
        "#@ run\n\
         #@ metric no_such_family\n\
         #@   at-least 0\n\
         #@   series each\n\
         #@ metric high\n\
         #@   series none\n",
    );
    assert!(!passed, "{said}");
    assert!(said.contains("the query returned no series"), "{said}");
    assert!(
        said.contains("returned 1 series where none was expected"),
        "{said}"
    );
}

/// A query that is not in the language is refused before the workload
/// runs.
#[test]
fn a_query_that_cannot_be_read_is_refused_before_the_run() {
    let dir = sandbox("unreadable");
    let (passed, said) = check(
        &dir,
        "#@ run\n\
         #@ metric high /\n\
         #@   series none\n",
    );
    assert!(!passed, "{said}");
    assert!(said.contains("`metric high /` was refused"), "{said}");
    assert!(!said.contains("cycle 5"), "{said}");
}

/// A case that keeps its sessions under its own directory is read from
/// the session its run made there.
#[test]
fn a_rule_reads_the_session_of_a_cwd_case() {
    let (passed, said) = check(
        &sandbox("cwd"),
        "#@ session cwd\n\
         #@ run\n\
         #@ metric high\n\
         #@   at-most 18\n\
         #@   series one\n",
    );
    assert!(passed, "{said}");
    let (passed, said) = check(
        &sandbox("cwd-fails"),
        "#@ session cwd\n\
         #@ run\n\
         #@ metric high\n\
         #@   at-least 19\n\
         #@   series one\n",
    );
    assert!(!passed, "{said}");
    assert!(said.contains("is below 19"), "{said}");
}
