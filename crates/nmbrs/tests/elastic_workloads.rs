// Copyright (C) 2026, Ferrosa, Inc.
// SPDX-License-Identifier: Apache-2.0

//! A missing or reordered request invalidates the recorded HTTP cycles.

use serde_json::Value;
use std::path::Path;

#[test]
fn elastic_workloads_match_recorded_cycles() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../workloads/elasticsearch");
    for (name, count) in [("v8", 540), ("behavior", 152), ("examples", 38)] {
        let yaml = std::fs::read_to_string(root.join(format!("{name}.yaml"))).unwrap();
        let reference = std::fs::read_to_string(root.join(format!("{name}.jsonl"))).unwrap();
        let workload: Value = serde_yaml::from_str(&yaml).unwrap();
        let ops = workload["phases"]["contract"]["ops"].as_object().unwrap();
        assert_eq!(ops.len(), count);
        assert_eq!(reference.lines().count(), count);
        for ((id, op), line) in ops.iter().zip(reference.lines()) {
            let case: Value = serde_json::from_str(line).unwrap();
            assert_eq!(case["id"], id.as_str());
            assert_eq!(op["method"], case["method"], "{id}");
            let uri = case["uri"].as_str().unwrap();
            assert_eq!(op["uri"], format!("{{endpoint}}{uri}"), "{id}");
            assert_eq!(op["ok_status"], case["status"].to_string(), "{id}");
            assert_eq!(op.get("body").is_some(), case.get("body").is_some(), "{id}");
        }
    }
}
