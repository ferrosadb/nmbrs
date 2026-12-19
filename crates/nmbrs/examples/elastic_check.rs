// Copyright (C) 2026, Ferrosa, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Compare HTTP adapter records to the Elasticsearch workload reference.
//! Usage: cargo run -p nmbrs --example elastic_check -- REFERENCE RECORDS

use serde_json::Value;
use std::io::{BufRead, BufReader};

fn matches_response(expected: &Value, body: &Value) -> bool {
    let Some(fields) = expected.as_object() else {
        return false;
    };
    let hits = body["hits"]["hits"].as_array();
    fields.iter().all(|(key, want)| match key.as_str() {
        "keys" => body.as_object().is_some_and(|obj| {
            want.as_array().is_some_and(|keys| {
                keys.len() == obj.len()
                    && keys
                        .iter()
                        .all(|k| k.as_str().is_some_and(|s| obj.contains_key(s)))
            })
        }),
        "empty" => body.is_null() || body == "",
        "array" => body.is_array(),
        "body" => want == "str" && body.is_string(),
        "error" if body["error"].is_string() => want == "text",
        "error" => want == &body["error"]["type"],
        "source" => want == body,
        "mapping" => want == &body["nmbrs-books"]["mappings"],
        "response" => matches_response(want, &body["response"]),
        "tokens" => body["tokens"].as_array().is_some_and(|tokens| {
            want.as_array()
                .is_some_and(|list| list.iter().eq(tokens.iter().map(|t| &t["token"])))
        }),
        "values" => body.get("rows").or_else(|| body.get("values")) == Some(want),
        "nodes" => body.as_object().is_some_and(|nodes| {
            Some(nodes.len() as u64) == want.as_u64().and_then(|n| n.checked_add(1))
        }),
        "total" if fields.contains_key("nodes") => {
            want.as_bool() == Some(body.get("total").is_some())
        }
        "total" if fields.contains_key("docs") || fields.contains_key("ids") => {
            want == &body["hits"]["total"]
        }
        "total_absent" => want == true && hits.is_some() && body["hits"].get("total").is_none(),
        "order" => hits.is_some_and(|rows| {
            want.as_array()
                .is_some_and(|ids| ids.iter().eq(rows.iter().map(|row| &row["_id"])))
        }),
        "ids" => hits.is_some_and(|rows| {
            let mut ids: Vec<_> = rows.iter().filter_map(|h| h["_id"].as_str()).collect();
            ids.sort_unstable();
            rows.len() == ids.len()
                && want.as_array().is_some_and(|list| {
                    list.iter().map(Value::as_str).eq(ids.into_iter().map(Some))
                })
        }),
        "scores" | "docs" if want.is_object() => hits.is_some_and(|rows| {
            let field = if key == "scores" { "_score" } else { "_source" };
            let map = want.as_object().unwrap();
            let mut seen = std::collections::BTreeSet::new();
            rows.len() == map.len()
                && rows.iter().all(|h| {
                    h["_id"].as_str().is_some_and(|id| {
                        seen.insert(id)
                            && map.get(id).is_some_and(|value| h.get(field) == Some(value))
                    })
                })
        }),
        "docs" | "responses" | "items" => {
            let (Some(rows), Some(list)) = (body[key].as_array(), want.as_array()) else {
                return false;
            };
            rows.len() == list.len()
                && rows.iter().zip(list).all(|(row, item)| {
                    matches_response(item, if key == "items" { &row["index"] } else { row })
                })
        }
        _ => body.get(key) == Some(want),
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let open = |path| std::fs::File::open(path).map(|file| BufReader::new(file).lines());
    let expected = open(args.next().ok_or("missing reference path")?)?;
    let mut actual = open(args.next().ok_or("missing records path")?)?;
    let mut checked = 0;
    let mut mismatches = 0;
    for (cycle, line) in expected.enumerate() {
        let case: Value = serde_json::from_str(&line?)?;
        let mut record: Value = serde_json::from_str(&actual.next().ok_or("missing cycle")??)?;
        let id = case["id"].as_str().ok_or("missing operation ID")?;
        if record["cycle"] != cycle || record["op"] != id {
            return Err(format!("expected cycle {cycle} ({id})").into());
        }
        // The scheduler adds a duration only after the first lifecycle run.
        if id == "indices-get-data-lifecycle-stats"
            && record["body"]["last_run_duration_in_millis"].is_u64()
            && let Some(obj) = record["body"].as_object_mut()
        {
            obj.remove("last_run_duration_in_millis");
        }
        if record["status"] != "ok" || !matches_response(&case["expect"], &record["body"]) {
            eprintln!("{id}: response mismatch ({})", record["status"]);
            mismatches += 1;
        }
        checked += 1;
    }
    if checked == 0 || actual.next().is_some() {
        return Err("empty reference or extra cycles".into());
    }
    if mismatches > 0 {
        return Err(format!("{mismatches} mismatches in {checked} requests").into());
    }
    println!("{checked} responses matched");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn disabled_total_requires_absence_and_checks_aggregation_values() {
        let expected = json!({"total_absent":true,"docs":{},"aggregations":{"net":{"value":3.5}}});
        let mut body = json!({"hits":{"hits":[]},"aggregations":{"net":{"value":3.5}}});
        assert!(matches_response(&expected, &body));
        body["aggregations"]["net"]["value"] = json!(0);
        assert!(!matches_response(&expected, &body));
        body["aggregations"]["net"]["value"] = json!(3.5);
        body["hits"]["total"] = Value::Null;
        assert!(!matches_response(&expected, &body));
    }

    #[test]
    fn plain_and_typed_failures_are_distinct() {
        let expected = json!({"error":"text"});
        assert!(matches_response(
            &expected,
            &json!({"error":"missing route"})
        ));
        assert!(!matches_response(
            &expected,
            &json!({"error":{"type":"missing"}})
        ));
        assert!(!matches_response(&expected, &json!({})));
    }

    #[test]
    fn check_identity_multiplicity_and_score_without_tie_order() {
        let expected = json!({"ids":["a","b"],"scores":{"a":0.0,"b":0.0}});
        let mut response =
            json!({"hits":{"hits":[{"_id":"b","_score":0.0},{"_id":"a","_score":0.0}]}});
        assert!(matches_response(&expected, &response));
        response["hits"]["hits"][0]["_score"] = json!(1.0);
        assert!(!matches_response(&expected, &response));
        response["hits"]["hits"][0] = json!({"_id":"a","_score":0.0});
        assert!(!matches_response(&expected, &response));
    }
}
