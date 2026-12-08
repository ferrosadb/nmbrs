// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! `nmbrs metrics assert <query> --series <policy> …`: evaluate a query
//! against a session's store and say whether its result is what was
//! required (SRD-120).
//!
//! The query is evaluated as `nmbrs metrics query` evaluates one, at the
//! store's latest sample. It looks back over the whole run, so every
//! series is read at its last sample however early in the run that was:
//! what is asserted is what a finished session holds.
//!
//! The rule itself, what it refuses and how it judges, is
//! [`nmbrs_workload::verify::metric_rule`], which a workload's `metric`
//! rules are read by too. `nmbrs check` evaluates such a rule by running
//! this command.
//!
//! Exit status: `0` the rule holds, `1` it does not, `2` the rule or the
//! query cannot be read or the store cannot be opened.

use std::path::PathBuf;

use nmbrs_metrics::queryapi::sqlite::{ExecutionSelection, SqliteDataSource};
use nmbrs_metricsql::eval::{EvalContext, evaluate};
use nmbrs_workload::verify::metric_rule::{MetricRule, MetricRuleDraft, OPTIONS};

use crate::metricsql_cmd::{
    PHASE_SAMPLES, earliest_sample, format_labels, latest_sample_ts, resolve_db,
};

/// What the command line asked for.
#[derive(Debug)]
struct Asked {
    /// The rule.
    rule: MetricRule,
    /// `--db <path>`.
    db: Option<PathBuf>,
    /// `--parse-only`: read the rule and its query, and evaluate nothing.
    parse_only: bool,
}

/// Read the command line.
fn parse_args(args: &[String]) -> Result<Asked, String> {
    let mut query: Option<String> = None;
    let mut options: Vec<(String, String)> = Vec::new();
    let mut db: Option<PathBuf> = None;
    let mut parse_only = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (name, attached) = match arg.strip_prefix("--") {
            Some(flag) => match flag.split_once('=') {
                Some((name, value)) => (Some(name), Some(value.to_string())),
                None => (Some(flag), None),
            },
            None => (None, None),
        };
        let Some(name) = name else {
            if query.is_some() {
                return Err(format!(
                    "takes one query, and '{arg}' is a second; quote a query that has spaces"
                ));
            }
            query = Some(arg.clone());
            continue;
        };
        let mut value = |what: &str| -> Result<String, String> {
            match &attached {
                Some(value) => Ok(value.clone()),
                None => iter
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("--{what} requires a value")),
            }
        };
        match name {
            "parse-only" => parse_only = true,
            "db" => db = Some(PathBuf::from(value("db")?)),
            // The session flags every read command takes say which
            // store; `resolve_db` reads them from the whole line.
            "session" | "session-name" | "session-path" => {
                value(name)?;
            }
            option if OPTIONS.contains(&option) => {
                options.push((option.to_string(), value(option)?));
            }
            other => return Err(format!("unknown flag '--{other}'")),
        }
    }
    let mut draft = MetricRuleDraft::new(query.unwrap_or_default());
    for (option, value) in &options {
        draft.set(option, value)?;
    }
    let rule = draft.finish().map_err(|e| format!("the rule {e}"))?;
    if let Some(mode) = &rule.phase_samples
        && nmbrs_metrics::queryapi::phase_samples::PhaseSamples::parse(mode).is_none()
    {
        return Err(format!(
            "--phase-samples takes one of {}; got '{mode}'",
            nmbrs_metrics::queryapi::phase_samples::PhaseSamples::NAMES.join(", ")
        ));
    }
    Ok(Asked {
        rule,
        db,
        parse_only,
    })
}

/// The command. Never returns: its exit status is its answer.
pub fn assert(args: &[String]) -> ! {
    let refuse = |what: String| -> ! {
        eprintln!("nmbrs metrics assert: {what}");
        std::process::exit(2)
    };
    let asked = match parse_args(args) {
        Ok(asked) => asked,
        Err(e) => {
            eprintln!("nmbrs metrics assert: {e}");
            print_usage();
            std::process::exit(2);
        }
    };
    let rule = &asked.rule;
    let mut expr = match nmbrs_metricsql::parse(&rule.query) {
        Ok(expr) => expr,
        Err(e) => refuse(format!("parse {:?}: {e}", rule.query)),
    };
    if asked.parse_only {
        std::process::exit(0);
    }
    if let Some(phase) = &rule.phase {
        nmbrs_metricsql::query_rewrite::add_matcher(&mut expr, "phase", phase);
    }
    if let Some(mode) = &rule.phase_samples {
        nmbrs_metricsql::query_rewrite::add_matcher(&mut expr, PHASE_SAMPLES, mode);
    }

    let db = resolve_db(asked.db.clone(), args);
    if !db.exists() {
        refuse(format!("no metrics store at '{}'", db.display()));
    }
    let ds = match SqliteDataSource::open(&db) {
        // Each series from the newest execution that made it (SRD-77),
        // as `metrics query` reads.
        Ok(ds) => ds.with_execution_selection(ExecutionSelection::LatestPerInstance),
        Err(e) => refuse(format!("open '{}': {e}", db.display())),
    };
    let series = match latest_sample_ts(&db) {
        Err(e) => refuse(format!("probe latest sample: {e}")),
        // A store with no samples returns no series to any query.
        Ok(None) => Vec::new(),
        Ok(Some(anchor_ms)) => {
            let whole_run = (anchor_ms - earliest_sample(&db, anchor_ms)).max(0) + 1;
            let ctx = EvalContext {
                data: &ds,
                start_ms: anchor_ms,
                end_ms: anchor_ms,
                step_ms: 60_000,
                lookback_ms: Some(whole_run),
                query_start_ms: Some(anchor_ms),
                query_end_ms: Some(anchor_ms),
            };
            match evaluate(&ctx, &expr) {
                Ok(series) => series,
                Err(e) => refuse(format!("evaluate {:?}: {e}", rule.query)),
            }
        }
    };
    let mut read: Vec<(String, f64)> = series
        .iter()
        .map(|s| {
            let labels = format_labels(&s.labels);
            let labels = if labels.is_empty() {
                "{}".to_string()
            } else {
                labels
            };
            // A series the query returned with no sample has no value to
            // satisfy anything.
            let value = s
                .samples
                .iter()
                .max_by_key(|sample| sample.timestamp_ms)
                .map_or(f64::NAN, |sample| sample.value);
            (labels, value)
        })
        .collect();
    read.sort_by(|a, b| a.0.cmp(&b.0));

    let verdict = rule.judge(&read);
    print!("{}", verdict.text);
    std::process::exit(if verdict.holds { 0 } else { 1 })
}

/// The command's usage.
pub fn print_usage() {
    eprintln!(
        "usage: nmbrs metrics assert '<query>' --series one|each|none\n\
         \x20        [--is <n> --within <n>|<n>%] [--at-least <n>] [--at-most <n>]\n\
         \x20        [--phase <name>] [--phase-samples <mode>]\n\
         \x20        [--db <path> | --session <name> | --session-path <dir>]\n\
         \x20        [--parse-only]\n\
         \n\
         Evaluates <query> at the store's latest sample, each series at its last\n\
         sample of the run, and exits 0 when what is required holds, 1 when it\n\
         does not, 2 when the rule, the query or the store cannot be read.\n\
         \n\
         \x20 --series one     exactly one series, whose value satisfies the rule\n\
         \x20 --series each    one or more series, every value satisfying the rule\n\
         \x20 --series none    no series; takes no requirement of a value\n\
         \x20 --is N --within T   the value is within T of N (T%: that share of N)\n\
         \x20 --at-least N     the value is N or more\n\
         \x20 --at-most N      the value is N or less"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command line `words` is.
    fn line(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn a_rule_is_read_from_its_flags() {
        let asked = parse_args(&line(&[
            "a / b",
            "--series",
            "one",
            "--is=1.5",
            "--within",
            "1%",
            "--db",
            "/x/metrics.db",
        ]))
        .unwrap();
        assert_eq!(asked.rule.query, "a / b");
        assert_eq!(asked.db, Some(PathBuf::from("/x/metrics.db")));
        assert!(!asked.parse_only);
        assert_eq!(
            asked.rule.to_args(),
            line(&["a / b", "--series", "one", "--is", "1.5", "--within", "1%"])
        );
    }

    #[test]
    fn what_cannot_be_a_rule_is_refused() {
        for (words, said) in [
            (vec!["q", "--at-least", "1"], "how many series"),
            (vec!["--series", "none"], "names no query"),
            (vec!["q", "r", "--series", "none"], "is a second"),
            (
                vec!["q", "--series", "none", "--nearly", "1"],
                "unknown flag",
            ),
            (vec!["q", "--series"], "requires a value"),
            (
                vec![
                    "q",
                    "--series",
                    "one",
                    "--at-least",
                    "1",
                    "--phase-samples",
                    "x",
                ],
                "--phase-samples takes one of",
            ),
        ] {
            let refusal = parse_args(&line(&words)).unwrap_err();
            assert!(refusal.contains(said), "{words:?}: {refusal}");
        }
    }

    #[test]
    fn session_flags_are_left_for_the_store_to_be_found_by() {
        let asked = parse_args(&line(&[
            "q",
            "--series",
            "none",
            "--session-path",
            "sessions/s",
            "--parse-only",
        ]))
        .unwrap();
        assert!(asked.parse_only);
        assert_eq!(asked.db, None);
    }
}
