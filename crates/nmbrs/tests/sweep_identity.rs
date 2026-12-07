// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! A swept phase's activations are told apart wherever a phase is
//! identified (SRD-76, SRD-44): each has its own `phase_outcomes` row
//! and its own checkpoint identity, made of the iteration's
//! coordinates, under both forms of a sweep.

use std::path::{Path, PathBuf};
use std::process::Command;

const SWEEPS: &str = r#"
scenarios:
  default:
    - a
    - for: "m in 7, 8"
      phases:
        - b
    - for: "x in 1, 2"
      phases:
        - for: "y in 5, 6"
          phases:
            - c
phases:
  a:
    for_each: "n in 1, 2, 3"
    cycles: 2
    ops:
      one:
        raw: "n={n}"
  b:
    cycles: 2
    ops:
      one:
        raw: "m={m}"
  c:
    cycles: 1
    ops:
      one:
        raw: "x={x} y={y}"
"#;

/// A fresh directory under the test tmp dir.
fn sandbox(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nmbrs-sweep-identity-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    std::fs::create_dir_all(&dir).expect("create sandbox");
    dir
}

/// Run the sweeps in `dir` under the session `sessions/s`.
fn run(dir: &Path) {
    std::fs::write(dir.join("workload.yaml"), SWEEPS).expect("write workload");
    let output = Command::new(env!("CARGO_BIN_EXE_nmbrs"))
        .current_dir(dir)
        .env("HOME", "/nonexistent")
        .env_remove("CARGO_MANIFEST_DIR")
        .args([
            "run",
            "workload=workload.yaml",
            "adapter=stdout",
            "--session-path",
            "sessions/s",
        ])
        .output()
        .expect("nmbrs failed to start");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Every activation, in the order it runs. A nested sweep's labels
/// are its strata innermost first.
const ACTIVATIONS: [(&str, &str); 9] = [
    ("a", "(n=1)"),
    ("a", "(n=2)"),
    ("a", "(n=3)"),
    ("b", "(m=7)"),
    ("b", "(m=8)"),
    ("c", "(y=5), (x=1)"),
    ("c", "(y=6), (x=1)"),
    ("c", "(y=5), (x=2)"),
    ("c", "(y=6), (x=2)"),
];

#[test]
fn each_activation_of_a_swept_phase_has_its_own_outcome_row() {
    let dir = sandbox("outcomes");
    run(&dir);
    let conn = rusqlite::Connection::open(dir.join("sessions/s/metrics.db")).expect("open store");
    let mut stmt = conn
        .prepare(
            "SELECT phase_name, phase_labels, status FROM phase_outcomes \
             ORDER BY started_at_nanos",
        )
        .expect("prepare");
    let rows: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("query")
        .map(|r| r.expect("row"))
        .collect();
    let expected: Vec<(String, String, String)> = ACTIVATIONS
        .iter()
        .map(|(name, labels)| {
            (
                name.to_string(),
                labels.to_string(),
                "completed".to_string(),
            )
        })
        .collect();
    assert_eq!(rows, expected);
}

/// What the run records of a phase is recorded under the identity the
/// plan declared for it, so a resume finds each activation's record.
#[test]
fn each_activation_runs_under_the_identity_it_was_declared_with() {
    let dir = sandbox("checkpoint");
    run(&dir);
    let log = std::fs::read_to_string(dir.join("sessions/s/checkpoint.jsonl")).expect("checkpoint");
    let mut seen: std::collections::BTreeMap<String, Vec<(String, String)>> = Default::default();
    for line in log.lines() {
        let event: serde_json::Value = serde_json::from_str(line).expect("event");
        let Some(identity) = event.get("identity") else {
            continue;
        };
        let phase = identity["yaml_path"]
            .as_array()
            .and_then(|path| path.last())
            .and_then(|leaf| leaf["Phase"].as_str())
            .expect("a phase at the leaf of the path")
            .to_string();
        let coords = identity["coords"].as_str().expect("coords").to_string();
        seen.entry(event["type"].as_str().expect("type").to_string())
            .or_default()
            .push((phase, coords));
    }
    let expected: Vec<(String, String)> = ACTIVATIONS
        .iter()
        .map(|(name, labels)| (name.to_string(), labels.to_string()))
        .collect();
    for kind in ["phase_declared", "phase_started", "phase_completed"] {
        assert_eq!(seen.get(kind), Some(&expected), "{kind}");
    }
}

/// A sweep whose activations are prerequisites, and a probe after it.
const STICKY: &str = r#"
stick_session: true
params:
  run_tag: "a"
  probe_tag: "x"
scenarios:
  default:
    - prep
    - probe
phases:
  prep:
    for_each: "shard in 1, 2, 3"
    checkpoint: idempotent
    cycles: 1
    bindings: |
      const tag := "{run_tag}"
    ops:
      t:
        stmt: "PREP shard={shard}"
  probe:
    cycles: 1
    bindings: |
      const ptag := "{probe_tag}"
    ops:
      t:
        stmt: "PROBE"
"#;

/// Run the sticky workload in `dir` with `args`; what it printed and
/// what it logged.
fn run_sticky(dir: &Path, args: &[&str]) -> (String, String) {
    std::fs::write(dir.join("workload.yaml"), STICKY).expect("write workload");
    let output = Command::new(env!("CARGO_BIN_EXE_nmbrs"))
        .current_dir(dir)
        .env("HOME", "/nonexistent")
        .env_remove("CARGO_MANIFEST_DIR")
        .args(["run", "workload=workload.yaml", "adapter=stdout"])
        .args(args)
        .output()
        .expect("nmbrs failed to start");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{printed}");
    // What the run decided is in the session's log; what the ops wrote
    // is on the console.
    let log = std::fs::read_to_string(dir.join("sessions/latest/session.log")).expect("log");
    (printed, log)
}

/// A later run of the session decides each activation on that
/// activation's own outcome: unchanged, each is skipped by its
/// coordinates and nothing of it runs again. A phase the gate skips is
/// not left started in the checkpoint, so the run does not end by
/// advising a resume.
#[test]
fn a_later_run_skips_each_activation_on_its_own_outcome() {
    let dir = sandbox("skip");
    let (first, _) = run_sticky(&dir, &[]);
    assert_eq!(first.matches("PREP shard=").count(), 3, "{first}");

    let (second, log) = run_sticky(&dir, &["phases=probe", "probe_tag=y"]);
    for shard in 1..=3 {
        assert!(
            log.contains(&format!("skipping phase 'prep' [(shard={shard})]")),
            "{log}"
        );
    }
    assert!(!second.contains("PREP shard="), "{second}");
    assert!(second.contains("PROBE"), "{second}");
    // Each skipped activation is counted once: the summary and the
    // stored tree hold the four phases that were planned, none of
    // them left running.
    assert!(
        second.contains("4 completed, 0 failed, 0 not run (of 4 total)"),
        "{second}"
    );
    let tree =
        std::fs::read_to_string(dir.join("sessions/latest/scenario_tree.txt")).expect("tree");
    assert_eq!(tree.matches("] prep").count(), 3, "{tree}");
    assert!(!tree.contains("still running"), "{tree}");
    assert!(
        !second.contains("resumable phases") && !log.contains("resumable phases"),
        "{second}\n{log}"
    );
}

/// A param the sweep reads, changed, runs each activation again.
#[test]
fn a_changed_param_reruns_each_activation() {
    let dir = sandbox("rerun");
    run_sticky(&dir, &[]);
    let (second, log) = run_sticky(&dir, &["phases=probe", "run_tag=b"]);
    assert!(log.contains("param 'run_tag' changed"), "{log}");
    assert_eq!(second.matches("PREP shard=").count(), 3, "{second}");
    assert!(
        !second.contains("resumable phases") && !log.contains("resumable phases"),
        "{second}\n{log}"
    );
}
