// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! The one sink polydat's audit channel writes through.
//!
//! polydat sends its `audit::log/info/warn/...` lines to a sink the host
//! installs once per process (`polydat::audit::set_log_fn`; the first
//! install wins). With none installed they go to the `log` crate, which
//! nmbrs does not use, so they would be lost. [`install`] is that sink.
//! The binary installs it at startup, before any command compiles a
//! program, so every command reports polydat's warnings.
//!
//! Each line goes through [`crate::observer::log`] with a `[lib]` tag.
//! During a run, the run's observer files it, so it lands in
//! `session.log` beside every other diagnostic. Outside a run (`check`,
//! `describe`, `bench`, ...), info and above go to stderr. Debug and
//! trace lines, such as a JIT cone's fusion report, are developer
//! detail and only a run's observer receives them.

use crate::observer::LogLevel;

/// Install the polydat audit sink for this process. Later installs,
/// here or elsewhere, are no-ops.
pub fn install() {
    polydat::audit::set_log_fn(forward);
}

/// Forward one polydat audit line at its level.
fn forward(level: polydat::audit::LogLevel, message: &str) {
    let level = match level {
        polydat::audit::LogLevel::Trace | polydat::audit::LogLevel::Debug => LogLevel::Debug,
        polydat::audit::LogLevel::Info => LogLevel::Info,
        polydat::audit::LogLevel::Warn => LogLevel::Warn,
        polydat::audit::LogLevel::Error => LogLevel::Error,
    };
    if level < LogLevel::Info && crate::observer::global_observer().is_none() {
        return;
    }
    crate::observer::log(level, &format!("[lib] {message}"));
}
