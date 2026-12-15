// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! The CQL dispensers against a database (SRD-121).
//!
//! Every test here is ignored by default: it needs a CQL database on
//! `localhost:9042` (or the host that `local/cql_live.conf` names, see
//! `live_target/mod.rs`) that accepts an unauthenticated session. Run
//! them with
//!
//! ```text
//! cargo test -p nmbrs --test cql_live -- --ignored
//! cargo test -p nmbrs --test cql_live --features all-engines -- --ignored
//! ```
//!
//! One workload runs each kind of CQL dispenser: raw (DDL and a
//! select), prepared (an insert) and batch (a load). Two of its ops
//! have a program of their own, under phases with a measure of their
//! own, and the workload's `metric` rules hold each op's measure to its
//! own formula. That is the case SRD-121 is about: with a dispenser
//! that reported no kernel, the op's plan read its phase's wires.
//!
//! The workload makes its keyspace and drops it. It is also what found
//! that the scylla engine could not open a session whose keyspace did
//! not exist yet, which the first phase of any schema-creating workload
//! needs.

use std::path::PathBuf;
use std::process::Command;

mod live_target;

/// The workload, for `driver`, against `host`, in `keyspace`.
fn workload(driver: &str, host: &str, keyspace: &str) -> String {
    format!(
        r#"description: |
  Live check for SRD-121: each kind of CQL dispenser (raw, prepared,
  batch) runs against a database, and an op with a program of its own
  reads its own measure while its phase's measure stays the phase's.

params:
  host: {host}
  adapter: cql
  keyspace: {keyspace}
  table: bound_op
  replication: "{{'class': 'SimpleStrategy', 'replication_factor': '1'}}"

scenarios:
  default:
    - schema
    - load
    - write
    - read
    - teardown

phases:
  schema:
    concurrency: 1
    ops:
      create_keyspace:
        raw: |
          CREATE KEYSPACE IF NOT EXISTS {{keyspace}}
          WITH replication = {{replication}}
      create_table:
        raw: |
          CREATE TABLE IF NOT EXISTS {{keyspace}}.{{table}} (
            key text, value text, PRIMARY KEY (key)
          )

  load:
    concurrency: 1
    bindings: |
      cursor row = range(0, 20)
      load_key := format_u64(row.ordinal, 10)
      load_val := format_u64(hash(row.ordinal), 10)
    ops:
      insert_batch:
        batch: 5
        batchtype: unlogged
        prepared: |
          INSERT INTO {{keyspace}}.{{table}}
          (key, value) VALUES ('{{load_key}}', '{{load_val}}')

  write:
    concurrency: 1
    cycles: 10
    bindings: |
      phase_measure := add(cycle, 1000)
      write_key := format_u64(cycle, 10)
    ops:
      insert_one:
        prepared: |
          INSERT INTO {{keyspace}}.{{table}}
          (key, value) VALUES ('{{write_key}}', '{{write_key}}')
        metrics:
          - phase_measure
          - prepared_own := phase_measure * 2

  read:
    concurrency: 1
    cycles: 10
    bindings: |
      read_phase_measure := add(cycle, 5000)
      read_key := format_u64(cycle, 10)
    ops:
      select_raw:
        raw: |
          SELECT * FROM {{keyspace}}.{{table}} WHERE key = '{{read_key}}'
        metrics:
          - read_phase_measure
          - raw_own := read_phase_measure * 3

  teardown:
    concurrency: 1
    ops:
      drop_keyspace:
        raw: DROP KEYSPACE IF EXISTS {{keyspace}}

#@ case each_op_reads_its_own_program
#@   run cqldriver={driver}
#@   expect 5 completed, 0 failed
#@   metric prepared_own / ignoring(family) phase_measure
#@     is 2
#@     within 0
#@     series one
#@   metric raw_own / ignoring(family) read_phase_measure
#@     is 3
#@     within 0
#@     series one
"#
    )
}

/// A fresh directory under the test tmp dir.
fn sandbox(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nmbrs-cql-live-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    std::fs::create_dir_all(&dir).expect("create sandbox");
    dir
}

/// `nmbrs check` of the workload under `driver`, which must pass.
fn check_under(driver: &str) {
    let target = live_target::LiveTarget::unauthenticated();
    let host = target.value("host").to_string();
    let keyspace = format!("nmbrs_live_{}", driver.replace('-', "_"));
    let dir = sandbox(driver);
    let path = dir.join("cql_bound_op.yaml");
    std::fs::write(&path, workload(driver, &host, &keyspace)).expect("write workload");
    let output = Command::new(env!("CARGO_BIN_EXE_nmbrs"))
        .current_dir(&dir)
        .env("HOME", "/nonexistent")
        .env_remove("CARGO_MANIFEST_DIR")
        .arg("check")
        .arg(&path)
        .output()
        .expect("nmbrs failed to start");
    assert!(
        output.status.success(),
        "cqldriver={driver} against {host}:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[cfg(feature = "engine-scylla")]
#[ignore = "needs a CQL database on localhost:9042 (or local/cql_live.conf)"]
fn scylla_dispensers_read_their_own_programs() {
    check_under("scylla");
}

#[test]
#[cfg(feature = "engine-cassandra-cpp")]
#[ignore = "needs a CQL database on localhost:9042 (or local/cql_live.conf)"]
fn cassandra_cpp_dispensers_read_their_own_programs() {
    check_under("cassandra-cpp");
}
