// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! An error reported while the display owns the terminal is laid out
//! as written.
//!
//! The display puts the terminal in raw mode to watch for keys. A
//! message printed straight to stderr in that state has its line
//! feeds taken literally: each line starts in the column the last one
//! ended in. A session directory that already holds a session used to
//! be reported that way, from inside the session's constructor, which
//! then exited the process without putting the terminal back.
//!
//! Two things stand against it. That error is now returned to the
//! run's one error path. And while only the key watcher has the
//! terminal, output processing stays on, so a writer that knows
//! nothing of the display (a direct `eprintln!`, a panic, a native
//! driver's log) still gets its carriage returns.
//!
//! These run `nmbrs` in a pseudo-terminal and read the screen.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use shadow_terminal::shadow_terminal::Config;
use shadow_terminal::steppable_terminal::SteppableTerminal;

mod pty_support;

/// A fresh directory under the test tmp dir.
fn sandbox() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nmbrs-error-layout-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    std::fs::create_dir_all(&dir).expect("create sandbox");
    dir
}

/// A workload whose adapter leaves the display on, so the key watcher
/// has the terminal in raw mode while the run starts. An adapter that
/// owns the console (`stdout`) turns the display off, and the fault
/// these tests are for cannot show.
fn workload_in(dir: &std::path::Path) -> PathBuf {
    let workload = dir.join("one_op.yaml");
    std::fs::write(
        &workload,
        "params:\n  adapter: testkit\nphases:\n  only:\n    cycles: 1\n    ops:\n      say:\n        stmt: \"hello\"\n",
    )
    .expect("write workload");
    workload
}

/// Run `nmbrs run <args>` under `sh` in a pseudo-terminal and return
/// the screen once `sh` has printed a marker after it, as a shell
/// prints its prompt. Where the marker lands shows where the cursor
/// was left.
async fn screen_after(args: &str) -> String {
    // The marker printed first is for the terminal emulator, which
    // gives up on a child that prints nothing at once. The sleep at
    // the end keeps the child alive until the screen has been read:
    // what a child writes just before it exits can be lost. The
    // emulator kills the child when the test lets go of it.
    let script = format!(
        "echo before-the-run; {} run {args}; echo after-the-run; sleep 30",
        env!("CARGO_BIN_EXE_nmbrs")
    );
    let command: Vec<OsString> = vec!["sh".into(), "-c".into(), script.into()];
    let mut stepper = SteppableTerminal::start(Config {
        width: 200,
        height: 40,
        command,
        scrollback_size: 500,
        scrollback_step: 5,
    })
    .await
    .expect("start the terminal");
    pty_support::wait_for(&mut stepper, "after-the-run", Duration::from_secs(20)).await;
    pty_support::settle(&mut stepper).await;
    stepper.screen_as_string().expect("read the screen")
}

/// The marker `sh` printed after the run starts at the margin.
fn assert_marker_at_the_margin(screen: &str) {
    let marker = screen
        .lines()
        .find(|l| l.contains("after-the-run"))
        .expect("the marker line");
    assert!(
        marker.starts_with("after-the-run"),
        "the line after the error should start at the margin:\n{screen}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_directory_in_use_is_reported_from_the_left_margin() {
    let dir = sandbox();
    let workload = workload_in(&dir);
    // A directory that already holds a session's artifacts.
    let session = dir.join("session");
    std::fs::create_dir_all(&session).expect("create the session directory");
    std::fs::write(session.join("metrics.db"), b"").expect("leave an artifact");

    let screen = screen_after(&format!(
        "workload={} --session-path {}",
        workload.display(),
        session.display()
    ))
    .await;

    // Each line of the message starts where it was written to start.
    for (line, indent) in [
        ("error: session directory", 0),
        ("Pick a reuse policy:", 2),
        ("--session-reuse=restart", 4),
        ("--session-reuse=resume", 4),
    ] {
        let found = screen
            .lines()
            .find(|l| l.contains(line))
            .unwrap_or_else(|| panic!("`{line}` is not on the screen:\n{screen}"));
        assert_eq!(
            found.len() - found.trim_start().len(),
            indent,
            "`{line}` should start in column {indent}:\n{screen}"
        );
    }
    assert_marker_at_the_margin(&screen);
}

/// A message printed straight to stderr while the key watcher has the
/// terminal, by a site that then exits the process.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_message_while_keys_are_watched_returns_the_carriage() {
    let dir = sandbox();
    let workload = workload_in(&dir);
    let screen = screen_after(&format!(
        "workload={} error_rate_max=abc --session-path {}",
        workload.display(),
        dir.join("session").display()
    ))
    .await;
    assert!(screen.contains("error_rate_max must be"), "{screen}");
    assert_marker_at_the_margin(&screen);
}
