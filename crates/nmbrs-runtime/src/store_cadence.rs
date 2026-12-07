// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! The cadences a session's metrics are kept at (SRD-42 §"SQLite —
//! near-time persistence", SRD-118 §5.1).
//!
//! Everything is kept at the declared cadence nearest above
//! [`STORE_CADENCE`]. When the host sampler runs, its own families
//! (`sysmon_…`) are kept at the declared cadence nearest above the
//! sampler's interval instead, so a session's host series can be read
//! over a phase shorter than the store's cadence. Both go through the
//! cadence reporter, as two subscriptions of one reporter whose family
//! filters are complements.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use nmbrs_metrics::cadence::CadenceTree;
use nmbrs_metrics::cadence_reporter::{CadenceReporter, SubscriptionOpts};
use nmbrs_metrics::reporters::family_filter::{Families, FamilyFilter};
use nmbrs_metrics::scheduler::Reporter;
use nmbrs_metrics::snapshot::MetricSet;

/// The cadence a session's metrics are kept at when nothing asks for
/// finer: coarse enough for a long run's volume, fine enough to
/// analyse afterwards.
pub const STORE_CADENCE: Duration = Duration::from_secs(30);

/// The prefix of the session sampler's families. A phase's own host
/// families (`phase_sysmon_…`) do not begin with it: they are written
/// once, when the phase ends.
pub const SAMPLER_PREFIX: &str = "sysmon_";

/// One reporter under two subscriptions.
pub struct Shared<R>(Arc<Mutex<R>>);

impl<R> Shared<R> {
    pub fn new(reporter: R) -> Self {
        Self(Arc::new(Mutex::new(reporter)))
    }
}

impl<R> Clone for Shared<R> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<R: Reporter> Reporter for Shared<R> {
    fn report(&mut self, snapshot: &MetricSet) {
        if let Ok(mut reporter) = self.0.lock() {
            reporter.report(snapshot);
        }
    }

    fn flush(&mut self) {
        if let Ok(mut reporter) = self.0.lock() {
            reporter.flush();
        }
    }
}

/// The cadences a keeper of the session's metrics was subscribed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kept {
    /// The cadence of everything but the sampler's families.
    pub general: Duration,
    /// The cadence of the sampler's families, when it is finer.
    pub sampler: Option<Duration>,
}

impl std::fmt::Display for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "every {:?}", self.general)?;
        if let Some(sampler) = self.sampler {
            write!(f, ", the host sampler's every {sampler:?}")?;
        }
        Ok(())
    }
}

/// The cadences for a session whose sampler reads every
/// `sampler_interval` (`None` when it does not run). `None` when the
/// tree declares no cadence.
pub fn plan(tree: &CadenceTree, sampler_interval: Option<Duration>) -> Option<Kept> {
    let general = tree.align_to_declared(STORE_CADENCE)?;
    let sampler = sampler_interval
        .and_then(|interval| tree.align_to_declared(interval))
        .filter(|cadence| *cadence < general);
    Some(Kept { general, sampler })
}

/// Subscribe `reporter` at the cadences of [`plan`].
pub fn subscribe<R: Reporter + Clone>(
    cadence_reporter: &Arc<CadenceReporter>,
    tree: &CadenceTree,
    sampler_interval: Option<Duration>,
    reporter: R,
) -> Result<Kept, String> {
    let kept = plan(tree, sampler_interval).ok_or_else(|| "no cadence is declared".to_string())?;
    let subscribe = |cadence: Duration, reporter: Box<dyn Reporter>| {
        cadence_reporter
            .subscribe(cadence, reporter, SubscriptionOpts::default())
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    match kept.sampler {
        None => subscribe(kept.general, Box::new(reporter))?,
        Some(sampler) => {
            subscribe(
                kept.general,
                Box::new(FamilyFilter::new(
                    reporter.clone(),
                    Families::Except(SAMPLER_PREFIX),
                )),
            )?;
            subscribe(
                sampler,
                Box::new(FamilyFilter::new(reporter, Families::Only(SAMPLER_PREFIX))),
            )?;
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nmbrs_metrics::cadence::Cadences;

    fn tree() -> CadenceTree {
        let secs = |s| Duration::from_secs(s);
        CadenceTree::plan_default(Cadences::new(&[secs(1), secs(10), secs(30), secs(60)]).unwrap())
    }

    #[test]
    fn without_the_sampler_everything_is_kept_at_the_store_cadence() {
        let kept = plan(&tree(), None).unwrap();
        assert_eq!(kept.general, STORE_CADENCE);
        assert_eq!(kept.sampler, None);
        assert_eq!(kept.to_string(), "every 30s");
    }

    /// The sampler's families go to the declared cadence nearest above
    /// its interval.
    #[test]
    fn the_samplers_cadence_follows_its_interval() {
        for (interval_ms, cadence_s) in [(250, 1), (1000, 1), (5000, 10), (10_000, 10)] {
            let kept = plan(&tree(), Some(Duration::from_millis(interval_ms))).unwrap();
            assert_eq!(
                kept.sampler,
                Some(Duration::from_secs(cadence_s)),
                "{interval_ms}ms"
            );
        }
        let kept = plan(&tree(), Some(Duration::from_millis(250))).unwrap();
        assert_eq!(kept.to_string(), "every 30s, the host sampler's every 1s");
    }

    /// An interval at or above the store's cadence needs no second
    /// subscription: one would write the same windows.
    #[test]
    fn a_slow_sampler_is_kept_with_everything_else() {
        for secs in [30, 45, 600] {
            let kept = plan(&tree(), Some(Duration::from_secs(secs))).unwrap();
            assert_eq!(kept.sampler, None, "{secs}s");
        }
    }
}
