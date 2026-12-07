// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! A reporter that is handed only some of a window's families.
//!
//! One reporter can be subscribed at two cadences, each subscription
//! carrying the families that belong at that cadence. The session's
//! store is: the host sampler's families at a cadence near the
//! sampler's own interval, and every other family at the store's
//! (SRD-118 §5.1). The two filters are complements, so a family is
//! written by exactly one subscription.

use crate::scheduler::Reporter;
use crate::snapshot::MetricSet;

/// Which families a [`FamilyFilter`] passes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Families {
    /// The families whose names begin with the prefix.
    Only(&'static str),
    /// Every family but those whose names begin with the prefix.
    Except(&'static str),
}

impl Families {
    /// Whether the family named `name` is passed on.
    pub fn keeps(&self, name: &str) -> bool {
        match self {
            Families::Only(prefix) => name.starts_with(prefix),
            Families::Except(prefix) => !name.starts_with(prefix),
        }
    }
}

/// `inner`, reporting the families `families` keeps. A window that
/// holds none of them is not reported.
pub struct FamilyFilter<R: Reporter> {
    inner: R,
    families: Families,
}

impl<R: Reporter> FamilyFilter<R> {
    pub fn new(inner: R, families: Families) -> Self {
        Self { inner, families }
    }
}

impl<R: Reporter> Reporter for FamilyFilter<R> {
    fn report(&mut self, snapshot: &MetricSet) {
        let kept = snapshot.with_families(|name| self.families.keeps(name));
        if !kept.is_empty() {
            self.inner.report(&kept);
        }
    }

    fn flush(&mut self) {
        self.inner.flush();
    }

    fn finished(&self) -> bool {
        self.inner.finished()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::labels::Labels;
    use crate::snapshot::{GaugeValue, Metric, MetricFamily, MetricPoint, MetricType, MetricValue};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    struct Names(Arc<Mutex<Vec<Vec<String>>>>);

    impl Reporter for Names {
        fn report(&mut self, snapshot: &MetricSet) {
            let names = snapshot.families().map(|f| f.name().to_string()).collect();
            self.0.lock().unwrap().push(names);
        }
    }

    fn window(names: &[&str]) -> MetricSet {
        let mut set = MetricSet::new(Duration::from_secs(1));
        for name in names {
            let mut family = MetricFamily::new(*name, MetricType::Gauge);
            family.insert(Metric::single(
                Labels::default(),
                MetricPoint::untimed(MetricValue::Gauge(GaugeValue::new(1.0))),
            ));
            set.insert(family);
        }
        set
    }

    /// The two filters over one prefix split a window between them, and
    /// a window with nothing for a filter does not reach its reporter.
    #[test]
    fn complementary_filters_split_a_window() {
        let (only, except) = (Arc::default(), Arc::default());
        let mut sampler = FamilyFilter::new(Names(Arc::clone(&only)), Families::Only("sysmon_"));
        let mut rest = FamilyFilter::new(Names(Arc::clone(&except)), Families::Except("sysmon_"));
        for set in [
            window(&["sysmon_cpu_util", "result_success", "phase_sysmon_cpu_util"]),
            window(&["result_success"]),
        ] {
            sampler.report(&set);
            rest.report(&set);
        }
        assert_eq!(*only.lock().unwrap(), [["sysmon_cpu_util"]]);
        assert_eq!(
            *except.lock().unwrap(),
            [
                vec!["result_success", "phase_sysmon_cpu_util"],
                vec!["result_success"]
            ]
        );
    }
}
