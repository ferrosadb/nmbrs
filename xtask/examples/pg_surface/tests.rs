// Copyright (C) 2026, Ferrosa, Inc.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use compare::*;
use run::*;

// Cargo redirects TMPDIR to target/test-tmp, absent on a clean checkout.
fn fixture_dir() -> tempfile::TempDir {
    fs::create_dir_all(std::env::temp_dir()).unwrap();
    tempfile::tempdir().unwrap()
}

#[test]
fn transaction_boundaries() {
    assert_eq!(
        steps(&json!({"sql":["CREATE TABLE t(i int)","SELECT 'a;b'"]})).unwrap(),
        ["BEGIN", "CREATE TABLE t(i int)", "SELECT 'a;b'", "ROLLBACK"]
    );
    assert_eq!(
        steps(&json!({"sql":["START TRANSACTION","SET LOCAL x=1"]})).unwrap(),
        ["START TRANSACTION", "SET LOCAL x=1", "ROLLBACK"]
    );
}
#[test]
fn scheduled_then_optional() {
    let root = fixture_dir();
    let p = root.path();
    fs::create_dir(p.join("sql")).unwrap();
    for n in ["a", "b", "extra"] {
        File::create(p.join(format!("sql/{n}.sql"))).unwrap();
    }
    fs::write(p.join("parallel_schedule"), "# test: ignore\ntest: b a\n").unwrap();
    assert_eq!(schedule(p).unwrap(), ["b", "a", "extra"]);
    for bad in ["test: b b", "test: missing"] {
        fs::write(p.join("parallel_schedule"), bad).unwrap();
        assert!(schedule(p).is_err());
    }
}
#[test]
fn missing_shifted_or_invalid_cycles() {
    assert!(checked(None, 0, "a").is_err());
    for v in [json!({"cycle":0,"op":"other"}), json!({"cycle":1,"op":"a"})] {
        assert!(checked(Some(Ok(v)), 0, "a").is_err());
    }
    assert_eq!(elapsed_ns(&json!({"elapsed_ns":"832166"})).unwrap(), 832166);
    assert_eq!(elapsed_ns(&json!({"elapsed_ns":42})).unwrap(), 42);
    assert!(elapsed_ns(&json!({"elapsed_ns":"NaN"})).is_err());
}
#[test]
fn sqlstates() {
    for (a, b, expected) in [
        ("00000", "42601", "rejected"),
        ("42601", "42703", "different_error"),
        ("42601", "00000", "unexpected_success"),
        ("42P01", "42P01", "same_error"),
        ("", "", "incomplete"),
    ] {
        assert_eq!(classify(a, b), expected);
    }
}
#[test]
fn private_hosts_only() {
    for ip in ["127.0.0.1", "10.2.3.4", "172.20.0.1", "192.168.5.3"] {
        assert!(host(ip).is_ok());
    }
    for ip in [
        "0.0.0.0",
        "8.8.8.8",
        "169.254.169.254",
        "host",
        "127.0.0.1 other",
    ] {
        assert!(host(ip).is_err());
    }
}
#[test]
fn script_status() {
    let a = fixture_dir();
    let b = fixture_dir();
    let x = json!({"id":"t","exit":0,"bytes":10});
    let check = |y: &V| script(a.path(), b.path(), &x, y).unwrap();
    assert_eq!(check(&json!({"exit":2}))["status"], "incomplete");
    for p in [a.path(), b.path()] {
        fs::write(p.join("t.out"), "SELECT 1;\n\\if :skip_test\n\\quit\n").unwrap();
    }
    assert_eq!(check(&x)["status"], "conditional_skip");
    for p in [a.path(), b.path()] {
        fs::write(
            p.join("t.out"),
            format!("psql:{}/t.sql:3: ERROR:  22003\n", p.display()),
        )
        .unwrap();
    }
    assert_eq!(check(&x)["status"], "match");
    fs::write(b.path().join("t.out"), "psql:t.sql:3: ERROR:  42601\n").unwrap();
    assert_eq!(
        check(&x)["changes"],
        json!([{"line":3,"reference":["22003"],"target":["42601"]}])
    );
    fs::write(a.path().join("t.out"), "a\n").unwrap();
    fs::write(b.path().join("t.out"), "b\n").unwrap();
    assert_eq!(check(&x)["status"], "different_output");
}
#[test]
fn strict_cutoff_and_medians() {
    let check = |samples: &[u64]| {
        score(
            &samples.iter().copied().map(Some).collect::<Vec<_>>(),
            "match",
        )
        .unwrap()
    };
    assert_eq!(check(&[100, 120, 100, 120, 100, 120])["verdict"], "within");
    assert_eq!(check(&[100, 10, 100, 121, 50, 500])["verdict"], "slow");
    assert_eq!(check(&[0, 12, 0, 12, 0, 12])["verdict"], "unscored");
    assert!(score(&[Some(1); 2], "match").is_err());
    for reason in [
        "different_result",
        "incomplete",
        "same_error",
        "conditional_skip",
    ] {
        assert_eq!(score(&[Some(1); 6], reason).unwrap()["verdict"], "unscored");
    }
}
#[test]
fn anchored_timing() {
    assert_eq!(time_ns(b"Time: 1.241 ms\n"), Some(1241000));
    assert_eq!(
        time_ns(b"Time: 1200.594 ms (00:01.201)\n"),
        Some(1200594000)
    );
    assert_eq!(time_ns(b" Time: 12.345 ms\n"), None);
    let good = "SELECT 42;\n val\n----\n 42\n(1 row)\n\nTime: 0.121 ms\n";
    let bad = format!("SELECT bad;\npsql:1: ERROR:  42P01\nTime: 0.050 ms\n{good}");
    let picks = |s: &str| selects(s.as_bytes()).unwrap();
    let actual = picks(&bad);
    assert_eq!(actual.values().copied().collect::<Vec<_>>(), [121000]);
    assert_eq!(actual, picks(good));
    assert!(picks(&bad.repeat(2)).is_empty());
    assert_ne!(actual, picks(&good.replace(" 42\n", " 44\n")));
}
#[test]
fn explicit_disposable_and_pairs() {
    assert!(
        Cli::try_parse_from([
            "pg_surface",
            "run",
            "sqltest",
            "--source",
            "s",
            "--out",
            "o",
            "--nmbrs",
            "n",
            "--port",
            "5432"
        ])
        .is_err()
    );
    let cli = Cli::try_parse_from([
        "pg_surface",
        "latency",
        "--pair",
        "a",
        "b",
        "--pair",
        "c",
        "d",
        "--pair",
        "e",
        "f",
        "--out",
        "o",
    ])
    .unwrap();
    let Action::Latency { pairs, .. } = cli.command else {
        panic!()
    };
    assert_eq!(pairs.len(), 6);
}
