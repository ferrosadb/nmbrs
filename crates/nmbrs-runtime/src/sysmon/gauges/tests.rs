// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! Tests of the sampler's gauge families.

use super::*;

/// A subject-dimensioned gauge materialises ONE cell per subject under
/// the session component, each series carrying the subject as a label —
/// and re-setting an existing subject attaches no twin.
#[test]
fn subject_gauges_dimension_by_cell_under_the_session_component() {
    let session = Arc::new(RwLock::new(nmbrs_metrics::component::Component::new(
        nmbrs_metrics::labels::Labels::of("session", "s1"),
        std::collections::HashMap::new(),
    )));
    let mut g = SubjectGauge::new("sysmon_io_util", &["device"], session.clone());
    g.set(&["nvme1n1"], 0.97);
    g.set(&["nvme2n1"], 0.40);
    g.set(&["nvme1n1"], 0.98);

    let guard = session.read().unwrap();
    assert_eq!(
        guard.child_count(),
        2,
        "one cell per device, re-sets attach no twin"
    );
    drop(guard);
    assert_eq!(g.instances.len(), 2);
    // The series carries session + device + family — the session's
    // identity refined by the subject, never replaced.
    let labels = g.instances[&vec!["nvme1n1".to_string()]]
        .labels()
        .to_prometheus();
    for owned in ["session=", "device=\"nvme1n1\"", "family="] {
        assert!(labels.contains(owned), "{owned} missing from {labels}");
    }
}

/// Only the enabled categories' families are registered, and a
/// sample for a category that is off is not written anywhere.
#[test]
fn only_enabled_categories_have_gauges() {
    let session = Arc::new(RwLock::new(nmbrs_metrics::component::Component::new(
        nmbrs_metrics::labels::Labels::of("session", "s1"),
        std::collections::HashMap::new(),
    )));
    let cats = Categories {
        ram: true,
        net: true,
        ..Categories::default()
    };
    let mut gauges = Gauges::register(&session, cats).unwrap();
    assert_eq!(gauges.host.len(), 2);
    assert_eq!(gauges.subject.len(), 2);
    gauges.publish(&SysmonSample {
        ram: Some((0.25, 0.5)),
        pressure: Some(Default::default()),
        net: vec![nmbrs_host::net::NetRate {
            iface: "eth0".into(),
            rx_bytes_per_s: 10.0,
            tx_bytes_per_s: 20.0,
        }],
        ..SysmonSample::default()
    });
    assert_eq!(gauges.host["sysmon_ram_util"].get(), 0.25);
    assert_eq!(
        gauges.subject["sysmon_net_tx_bytes_per_s"].instances[&vec!["eth0".to_string()]].get(),
        20.0
    );
}

/// A control group's I/O is one series per group and device, each
/// carrying both labels.
#[test]
fn a_groups_io_is_dimensioned_by_group_and_device() {
    let session = Arc::new(RwLock::new(nmbrs_metrics::component::Component::new(
        nmbrs_metrics::labels::Labels::of("session", "s1"),
        std::collections::HashMap::new(),
    )));
    let cats = Categories {
        cgroup: true,
        ..Categories::default()
    };
    let mut gauges = Gauges::register(&session, cats).unwrap();
    gauges.publish(&SysmonSample {
        cgroups: vec![nmbrs_host::cgroup::CgroupReading {
            name: "node".into(),
            cpu_cores: Some(1.5),
            mem_bytes: None,
            io: vec![nmbrs_host::cgroup::CgroupIoRate {
                device: "md0".into(),
                read_bytes_per_s: 1.0,
                write_bytes_per_s: 2.0,
                read_ops_per_s: 3.0,
                write_ops_per_s: 4.0,
            }],
        }],
        ..SysmonSample::default()
    });
    let key = vec!["node".to_string(), "md0".to_string()];
    let written = &gauges.subject["sysmon_cgroup_io_write_bytes_per_s"].instances[&key];
    assert_eq!(written.get(), 2.0);
    let labels = written.labels().to_prometheus();
    for owned in ["cgroup=\"node\"", "device=\"md0\""] {
        assert!(labels.contains(owned), "{owned} missing from {labels}");
    }
    // The controller that was off has no series.
    assert!(
        gauges.subject["sysmon_cgroup_mem_bytes"]
            .instances
            .is_empty()
    );
}

/// Every level is a family, and a family's subject is known by name.
#[test]
fn levels_and_subjects_are_of_the_families() {
    for level in LEVELS {
        assert!(FAMILIES.iter().any(|f| f.name == *level), "{level}");
    }
    assert!(is_level("sysmon_ram_util") && !is_level("sysmon_cpu_util"));
    assert_eq!(subject_labels("sysmon_cpu_util"), &[] as &[&str]);
    assert_eq!(
        subject_labels("sysmon_cgroup_io_write_bytes_per_s"),
        &["cgroup", "device"]
    );
}

/// A family name is given once, and each is under `sysmon_`.
#[test]
fn family_names_are_unique() {
    let mut names: Vec<&str> = FAMILIES.iter().map(|f| f.name).collect();
    assert!(names.iter().all(|n| n.starts_with("sysmon_")));
    names.sort_unstable();
    let total = names.len();
    names.dedup();
    assert_eq!(names.len(), total);
}
