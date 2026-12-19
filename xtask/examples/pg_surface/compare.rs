// Copyright (C) 2026, Ferrosa, Inc.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use regex::bytes::Regex;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

pub(super) fn time_ns(line: &[u8]) -> Option<u64> {
    static TIME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^Time: ([0-9]+)\.([0-9]+) ms(?: \([^)]+\))?\r?\n?$").unwrap()
    });
    let m = TIME.captures(line)?;
    let ms = std::str::from_utf8(&m[1]).ok()?.parse::<u64>().ok()?;
    let frac = m[2]
        .iter()
        .copied()
        .chain(std::iter::repeat(b'0'))
        .take(6)
        .fold(0, |n, b| 10 * n + u64::from(b - b'0'));
    ms.checked_mul(1_000_000)?.checked_add(frac)
}
pub(super) fn classify(a: &str, b: &str) -> &'static str {
    match (a, b) {
        ("", _) | (_, "") => "incomplete",
        ("00000", "00000") => "match",
        ("00000", _) => "rejected",
        (_, "00000") => "unexpected_success",
        _ if a == b => "same_error",
        _ => "different_error",
    }
}
fn sql(x: &V, y: &V) -> V {
    let mut status = classify(
        x["state"].as_str().unwrap_or_default(),
        y["state"].as_str().unwrap_or_default(),
    );
    let i = if x["answers"] != y["answers"] {
        status = match status {
            "match" => "different_result",
            "same_error" => "different_prefix",
            other => other,
        };
        x["answers"]
            .as_array()
            .zip(y["answers"].as_array())
            .and_then(|(l, r)| l.iter().zip(r).position(|(a, b)| a != b))
    } else {
        None
    };
    json!({"id":x["id"],"feature":x["feature"],"status":status,"reference":x["state"],"target":y["state"],"first_difference":i})
}
type Picks = BTreeMap<(Vec<u8>, String), u64>;
#[derive(Default)]
struct Script {
    digest: Vec<u8>,
    errors: BTreeMap<u64, Vec<String>>,
    skip: bool,
    picks: Picks,
}
// One pass over raw bytes, including psql output in non-UTF8 encodings.
fn scan(mut input: impl BufRead, timing: bool) -> Result<Script> {
    static PREFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^psql:.*?\.sql:(\d+): ").unwrap());
    static ERROR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^psql:(\d+): (?:ERROR|FATAL|PANIC):\s+([0-9A-Z]{5})\s*$").unwrap()
    });
    static SELECT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^SELECT\s+[^;\\]+;$").unwrap());
    static FOOTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\([0-9]+ rows?\)$").unwrap());
    let mut result = Script::default();
    let mut all = Sha256::new();
    let mut answer = Sha256::new();
    let mut seen = BTreeMap::new();
    let mut first = true;
    let mut footer = false;
    let mut sql = None;
    let mut raw = Vec::new();
    loop {
        raw.clear();
        if input.read_until(b'\n', &mut raw)? == 0 {
            break;
        }
        if let Some(ns) = time_ns(&raw) {
            if let Some(q) = sql.take() {
                let entry = footer.then(|| (format!("{:x}", answer.finalize_reset()), ns));
                seen.entry(q).and_modify(|e| *e = None).or_insert(entry);
            }
            first = true;
            footer = false;
            continue;
        }
        let line = PREFIX.replace(&raw, b"psql:$1: ".as_slice());
        all.update(&line);
        let trimmed = line.trim_ascii();
        if !trimmed.is_empty() {
            result.skip = matches!(trimmed, b"\\quit" | b"\\q");
        }
        if let Some(m) = ERROR.captures(&line) {
            result
                .errors
                .entry(std::str::from_utf8(&m[1])?.parse()?)
                .or_default()
                .push(std::str::from_utf8(&m[2])?.to_owned());
        }
        if !timing {
            continue;
        }
        if first {
            if trimmed.is_empty() || trimmed.starts_with(b"--") {
                continue;
            }
            first = false;
            if SELECT.is_match(trimmed) {
                sql = Some(trimmed.to_vec());
                answer = Sha256::new();
            }
        } else if sql.is_some() {
            if line.starts_with(b"psql:") {
                sql = None;
            } else {
                answer.update(&raw);
                footer |= FOOTER.is_match(trimmed);
            }
        }
    }
    result.digest = all.finalize().to_vec();
    result.picks = seen
        .into_iter()
        .filter_map(|(q, p)| p.map(|(h, n)| ((q, h), n)))
        .collect();
    Ok(result)
}
pub(super) fn selects(input: impl BufRead) -> Result<Picks> {
    Ok(scan(input, true)?.picks)
}
pub(super) fn script(left: &Path, right: &Path, x: &V, y: &V) -> Result<V> {
    let mut r = json!({"id":x["id"],"reference_exit":x["exit"],"target_exit":y["exit"]});
    if [x, y]
        .iter()
        .any(|v| v["exit"] != 0 || v["bytes"].as_u64().unwrap_or(0) == 0)
    {
        r["status"] = json!("incomplete");
        return Ok(r);
    }
    let file = format!("{}.out", text(x, "id")?);
    let read = |dir: &Path| scan(BufReader::new(File::open(dir.join(&file))?), false);
    let a = read(left)?;
    let b = read(right)?;
    if a.skip || b.skip {
        r["status"] = json!("conditional_skip");
        r["reference_skipped"] = json!(a.skip);
        r["target_skipped"] = json!(b.skip);
        return Ok(r);
    }
    let mut changes = vec![];
    for n in a
        .errors
        .keys()
        .chain(b.errors.keys())
        .collect::<BTreeSet<_>>()
    {
        if a.errors.get(n) != b.errors.get(n) {
            changes.push(json!({"line":n,"reference":a.errors.get(n).cloned().unwrap_or_default(),"target":b.errors.get(n).cloned().unwrap_or_default()}));
        }
    }
    r["status"] = json!(if a.digest == b.digest {
        "match"
    } else if changes.is_empty() {
        "different_output"
    } else {
        "different_errors"
    });
    r["reference_error_lines"] = json!(a.errors.len());
    r["target_error_lines"] = json!(b.errors.len());
    r["changes"] = V::Array(changes);
    Ok(r)
}
pub(super) fn score(times: &[Option<u64>], status: &str) -> Result<V> {
    ensure!(
        times.len() >= 6 && times.len().is_multiple_of(2),
        "need three paired trials"
    );
    let side = |i| times.iter().skip(i).step_by(2).copied().collect::<Vec<_>>();
    let mut v = json!({"reference_ns":side(0),"target_ns":side(1)});
    if status != "match" || times.iter().any(|n| n.unwrap_or_default() == 0) {
        v["verdict"] = json!("unscored");
        v["reason"] = json!(if status == "match" {
            "missing_time"
        } else {
            status
        });
    } else {
        let median2 = |i| {
            let mut data = side(i);
            data.sort_unstable();
            let n = data.len();
            u128::from(data[n / 2].unwrap()) + u128::from(data[(n - 1) / 2].unwrap())
        };
        let (a, b) = (median2(0), median2(1));
        v["reference_median_ns"] = json!(a as f64 / 2.0);
        v["target_median_ns"] = json!(b as f64 / 2.0);
        v["ratio"] = json!(b as f64 / a as f64);
        v["verdict"] = json!(if b * 5 > a * 6 { "slow" } else { "within" });
    }
    Ok(v)
}
fn shared(name: &str, paths: &[PathBuf], out: &mut Vec<V>) -> Result<()> {
    let mut common = BTreeMap::new();
    for (i, p) in paths.iter().enumerate() {
        let picks = selects(BufReader::new(File::open(p.join(format!("{name}.out")))?))?;
        if i == 0 {
            common.extend(picks.into_iter().map(|(k, n)| (k, vec![Some(n)])));
        } else {
            common.retain(|k, times| {
                times.push(picks.get(k).copied());
                picks.contains_key(k)
            });
        }
    }
    for ((q, h), times) in common {
        let mut v = score(&times, "match")?;
        v["id"] = json!(name);
        v["feature"] = json!(String::from_utf8_lossy(&q));
        v["result_digest"] = json!(h);
        out.push(v);
    }
    Ok(())
}
fn save(path: &Path, rows: &mut [V], timing: bool) -> Result<()> {
    if timing {
        let ratio = |v: &V| v["ratio"].as_f64().unwrap_or_default();
        rows.sort_by(|a, b| ratio(b).total_cmp(&ratio(a)));
    }
    let mut f = BufWriter::new(File::create(path)?);
    for r in rows {
        writeln!(f, "{r}")?;
    }
    f.flush()?;
    Ok(())
}
pub(super) fn evaluate(paths: Vec<PathBuf>, out: &Path, timing: bool) -> Result<u8> {
    let paths = paths
        .iter()
        .map(fs::canonicalize)
        .collect::<std::io::Result<Vec<_>>>()?;
    ensure!(
        !timing || (paths.len() >= 6 && paths.iter().collect::<BTreeSet<_>>().len() == paths.len()),
        "need three or more independent pairs"
    );
    let base = read(&paths[0].join("run.json"))?;
    let is_sql = base["suite"] == "sqltest";
    ensure!(is_sql || base["suite"] == "regress", "unknown suite");
    for p in &paths {
        let m = read(&p.join("run.json"))?;
        ensure!(
            m["complete"] == true
                && m["suite"] == base["suite"]
                && m["revision"] == if is_sql { SQL } else { PG },
            "mixed or incomplete runs"
        );
    }
    let mut inputs = paths
        .iter()
        .map(|p| records(&p.join("cases.jsonl")))
        .collect::<Result<Vec<_>>>()?;
    let mut seen = BTreeSet::new();
    let mut counts = BTreeMap::new();
    let mut rows = vec![];
    let mut matched = vec![];
    for _ in 0..if is_sql { 743 } else { 245 } {
        let block = inputs
            .iter_mut()
            .map(|it| it.next().context("incomplete inventory")?)
            .collect::<Result<Vec<_>>>()?;
        let x = &block[0];
        let name = text(x, "id")?;
        ensure!(
            seen.insert(name.to_owned())
                && block.iter().all(|v| v["id"] == x["id"])
                && !name.contains(['/', '\\']),
            "duplicate or shifted case {name}"
        );
        let mut diff = V::Null;
        for (pair, dirs) in block
            .as_chunks::<2>()
            .0
            .iter()
            .zip(paths.as_chunks::<2>().0)
        {
            diff = if is_sql {
                sql(&pair[0], &pair[1])
            } else {
                script(&dirs[0], &dirs[1], &pair[0], &pair[1])?
            };
            if diff["status"] != "match" {
                break;
            }
        }
        let row = if timing {
            if !is_sql && block.iter().all(|v| v["exit"] == 0) {
                shared(name, &paths, &mut matched)?;
            }
            let status = if diff["status"] == "match"
                && block.iter().any(|v| v["samples"] != x["samples"])
            {
                "different_statement_counts"
            } else {
                text(&diff, "status")?
            };
            let mut v = score(
                &block
                    .iter()
                    .map(|r| r["elapsed_ns"].as_u64())
                    .collect::<Vec<_>>(),
                status,
            )?;
            v["id"] = x["id"].clone();
            v["feature"] = x.get("feature").unwrap_or(&x["id"]).clone();
            v
        } else {
            diff
        };
        *counts
            .entry(text(&row, if timing { "verdict" } else { "status" })?.to_owned())
            .or_insert(0usize) += 1;
        rows.push(row);
    }
    ensure!(
        inputs.iter_mut().all(|it| it.next().is_none()),
        "extra cases"
    );
    fresh(out)?;
    save(
        &out.join(if timing {
            "latency.jsonl"
        } else {
            "diff.jsonl"
        }),
        &mut rows,
        timing,
    )?;
    if timing && !is_sql {
        save(&out.join("selects.jsonl"), &mut matched, true)?;
    }
    let summary = serde_json::to_string(&counts)?;
    fs::write(out.join("summary.json"), &summary)?;
    println!("{summary}");
    Ok(if timing {
        if counts.contains_key("slow") || matched.iter().any(|v| v["verdict"] == "slow") {
            1
        } else if counts.contains_key("unscored") {
            2
        } else {
            0
        }
    } else if counts.contains_key("incomplete") {
        2
    } else {
        u8::from(
            counts
                .keys()
                .any(|k| !matches!(k.as_str(), "match" | "same_error")),
        )
    })
}
