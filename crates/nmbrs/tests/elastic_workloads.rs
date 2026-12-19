// Copyright (C) 2026, Ferrosa, Inc.
// SPDX-License-Identifier: Apache-2.0

//! A missing or reordered request invalidates the recorded HTTP cycles.

use serde_json::Value;
use std::path::Path;

#[test]
fn elastic_workloads_match_recorded_cycles() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../workloads/elasticsearch");
    for (name, count) in [("v8", 540), ("behavior", 152), ("examples", 124)] {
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

#[test]
fn application_examples_cover_bulk_and_analytics() {
    let reference = include_str!("../../../workloads/elasticsearch/examples.jsonl");
    let mut bulk = 0;
    let mut aggregations = 0;
    for line in reference.lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let expected = &case["expect"];
        if case["uri"].as_str().unwrap().contains("/_bulk") {
            let body = case["body"].as_str().unwrap();
            assert!(body.ends_with('\n'));
            assert_eq!(expected["errors"], false);
            let items = expected["items"].as_array().unwrap();
            assert_eq!(body.lines().count(), items.len() * 2);
            for (action, item) in body.lines().step_by(2).zip(items) {
                let header: Value = serde_json::from_str(action).unwrap();
                assert_eq!(header["index"]["_id"], item["_id"]);
                assert_eq!(item["result"], "created");
            }
            bulk += 1;
        }
        if expected.get("aggregations").is_some() {
            let request: Value = serde_json::from_str(case["body"].as_str().unwrap()).unwrap();
            for name in request["aggs"].as_object().unwrap().keys() {
                assert!(expected["aggregations"].get(name).is_some());
            }
            aggregations += 1;
        }
    }
    assert_eq!(bulk, 18);
    assert_eq!(aggregations, 26);
}
