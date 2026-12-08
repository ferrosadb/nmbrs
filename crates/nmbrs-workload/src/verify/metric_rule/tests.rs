// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A rule for `q` with these options, finished.
fn rule(options: &[(&str, &str)]) -> Result<MetricRule, String> {
    let mut draft = MetricRuleDraft::new("q");
    for (option, value) in options {
        draft.set(option, value)?;
    }
    draft.finish()
}

/// One series with no labels and this value.
fn one(value: f64) -> Vec<(String, f64)> {
    vec![("q".to_string(), value)]
}

#[test]
fn a_rule_that_says_nothing_of_its_series_is_refused() {
    let refusal = rule(&[("at-least", "1")]).unwrap_err();
    assert!(refusal.contains("how many series"), "{refusal}");
}

#[test]
fn equality_states_its_tolerance() {
    let refusal = rule(&[("series", "one"), ("is", "3")]).unwrap_err();
    assert!(refusal.contains("no `within`"), "{refusal}");
    let refusal = rule(&[("series", "one"), ("within", "3")]).unwrap_err();
    assert!(refusal.contains("no `is`"), "{refusal}");
    let exact = rule(&[("series", "one"), ("is", "3"), ("within", "0")]).unwrap();
    assert!(exact.judge(&one(3.0)).holds);
    assert!(!exact.judge(&one(3.0000001)).holds);
}

#[test]
fn inconsistent_rules_are_refused() {
    for (options, said) in [
        (
            vec![
                ("series", "one"),
                ("is", "3"),
                ("within", "1"),
                ("at-most", "9"),
            ],
            "together with a bound",
        ),
        (
            vec![("series", "one"), ("at-least", "9"), ("at-most", "3")],
            "no value satisfies both",
        ),
        (vec![("series", "none"), ("at-least", "1")], "has no values"),
        (vec![("series", "each")], "requires nothing of the values"),
        (
            vec![("series", "some"), ("at-least", "1")],
            "is not a policy",
        ),
        (
            vec![("series", "one"), ("is", "x"), ("within", "1")],
            "is not a number",
        ),
        (
            vec![("series", "one"), ("is", "1"), ("within", "-1")],
            "below zero",
        ),
        (
            vec![("series", "one"), ("at-least", "inf")],
            "is not a number",
        ),
    ] {
        let refusal = rule(&options).unwrap_err();
        assert!(refusal.contains(said), "{options:?}: {refusal}");
    }
}

#[test]
fn an_option_that_is_not_one_is_refused() {
    let mut draft = MetricRuleDraft::new("q");
    let refusal = draft.set("at_least", "1").unwrap_err();
    assert!(refusal.contains("is not an option"), "{refusal}");
    draft.set("series", "one").unwrap();
    let refusal = draft.set("series", "each").unwrap_err();
    assert!(refusal.contains("given twice"), "{refusal}");
}

#[test]
fn a_rule_with_no_query_is_refused() {
    let mut draft = MetricRuleDraft::new("  ");
    draft.set("series", "none").unwrap();
    assert!(draft.finish().unwrap_err().contains("names no query"));
}

#[test]
fn no_series_does_not_pass_where_some_were_expected() {
    for policy in ["one", "each"] {
        let verdict = rule(&[("series", policy), ("at-least", "0")])
            .unwrap()
            .judge(&[]);
        assert!(!verdict.holds);
        assert!(
            verdict.text.contains("returned no series"),
            "{}",
            verdict.text
        );
    }
    assert!(rule(&[("series", "none")]).unwrap().judge(&[]).holds);
    assert!(!rule(&[("series", "none")]).unwrap().judge(&one(1.0)).holds);
}

#[test]
fn one_means_exactly_one() {
    let two = vec![("a".to_string(), 5.0), ("b".to_string(), 5.0)];
    let verdict = rule(&[("series", "one"), ("at-least", "1")])
        .unwrap()
        .judge(&two);
    assert!(!verdict.holds);
    assert!(
        verdict.text.contains("2 series where one"),
        "{}",
        verdict.text
    );
    assert!(
        rule(&[("series", "each"), ("at-least", "1")])
            .unwrap()
            .judge(&two)
            .holds
    );
}

#[test]
fn each_fails_on_any_series_and_names_it() {
    let mixed = vec![("a".to_string(), 5.0), ("b".to_string(), 0.5)];
    let verdict = rule(&[("series", "each"), ("at-least", "1")])
        .unwrap()
        .judge(&mixed);
    assert!(!verdict.holds);
    assert!(
        verdict.text.contains("b = 0.5 is below 1"),
        "{}",
        verdict.text
    );
    assert!(!verdict.text.contains("not held: a"), "{}", verdict.text);
}

#[test]
fn bounds_are_inclusive_and_combine() {
    let range = rule(&[("series", "one"), ("at-least", "1"), ("at-most", "2")]).unwrap();
    for (value, holds) in [(1.0, true), (2.0, true), (0.99, false), (2.01, false)] {
        assert_eq!(range.judge(&one(value)).holds, holds, "{value}");
    }
}

#[test]
fn a_share_is_of_the_value_named() {
    let near = rule(&[("series", "one"), ("is", "200"), ("within", "1%")]).unwrap();
    assert!(near.judge(&one(198.0)).holds);
    assert!(near.judge(&one(202.0)).holds);
    assert!(!near.judge(&one(202.5)).holds);
}

#[test]
fn a_value_that_is_not_finite_satisfies_nothing() {
    let any = rule(&[("series", "one"), ("at-most", "1e300")]).unwrap();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let verdict = any.judge(&one(value));
        assert!(!verdict.holds, "{value}");
        assert!(
            verdict.text.contains("not a finite number"),
            "{}",
            verdict.text
        );
    }
}

#[test]
fn a_rule_survives_its_arguments() {
    let written = rule(&[
        ("series", "each"),
        ("is", "1.2222"),
        ("within", "0.1%"),
        ("phase", "load"),
        ("phase-samples", "within"),
    ])
    .unwrap();
    let args = written.to_args();
    assert_eq!(args[0], "q");
    let mut draft = MetricRuleDraft::new(args[0].clone());
    for pair in args[1..].chunks(2) {
        draft
            .set(pair[0].strip_prefix("--").expect("an option"), &pair[1])
            .unwrap();
    }
    assert_eq!(draft.finish().unwrap(), written);
}

// ── a workload's rules ──────────────────────────────────────────────────

use crate::verify::VerifyPlan;

#[test]
fn the_two_rule_surfaces_read_the_same_rule() {
    let comments = "\
#@ case ratio
#@   run cycles=3
#@   metric high / ignoring(family) low
#@     is 1.2222
#@     within 0.001
#@     series one
#@   metric errors_total
#@     series none
#@   expect done
";
    let block = "\
verify:
  ratio:
    run: cycles=3
    expect: done
    metric:
      - query: high / ignoring(family) low
        is: 1.2222
        within: 0.001
        series: one
      - { query: errors_total, series: none }
";
    let a = VerifyPlan::parse(comments).unwrap();
    let b = VerifyPlan::parse(block).unwrap();
    assert_eq!(a.cases.len(), 1);
    assert_eq!(a.cases[0].metrics.len(), 2);
    assert_eq!(a.cases[0].metrics, b.cases[0].metrics);
    assert_eq!(a.cases[0].metrics[0].query, "high / ignoring(family) low");
    assert_eq!(a.cases[0].run_args, vec!["cycles=3"]);
    assert_eq!(a.cases[0].expects.len(), 1);
}

#[test]
fn a_single_rule_may_be_a_map() {
    let plan = VerifyPlan::parse(
        "verify: { metric: { query: q, at-least: 1, series: each }, expect: done }\n",
    )
    .unwrap();
    assert_eq!(plan.cases[0].metrics.len(), 1);
    assert_eq!(plan.cases[0].metrics[0].at_least, Some(1.0));
}

#[test]
fn rules_that_cannot_be_read_are_refused_with_their_case_and_query() {
    for (src, said) in [
        (
            "#@ case c\n#@   metric q\n#@     at-least 1\n",
            "case 'c': `metric q`: does not say how many series",
        ),
        (
            "#@ case c\n#@   series one\n",
            "`#@ series` is an option of a `metric` rule",
        ),
        (
            "#@ case c\n#@   metric q\n#@     series one\n#@     series each\n",
            "case 'c': `metric q`: `series` is given twice",
        ),
        (
            "#@ case c\n#@   metric\n#@     series none\n",
            "names no query",
        ),
        (
            "#@ case c\n#@   check f.txt\n#@   metric q\n#@     series none\n",
            "`check` and `metric` are in one case",
        ),
        (
            "verify: { c: { metric: { query: q, series: one, atleast: 1 } } }\n",
            "`atleast` is not an option",
        ),
        (
            "verify: { c: { metric: { series: none } } }\n",
            "names no query",
        ),
        (
            "verify: { c: { metric: q } }\n",
            "takes a map of `query` and options",
        ),
    ] {
        let refusal = match VerifyPlan::parse(src) {
            Ok(_) => panic!("accepted: {src}"),
            Err(refusal) => refusal,
        };
        assert!(refusal.contains(said), "{src}\n{refusal}");
    }
}

#[test]
fn a_rule_ends_at_the_next_directive() {
    let plan = VerifyPlan::parse(
        "#@ metric a\n#@   series none\n#@ case second\n#@   metric b\n#@     series none\n",
    )
    .unwrap();
    assert_eq!(plan.cases.len(), 2);
    assert_eq!(plan.cases[0].name, "default");
    assert_eq!(plan.cases[0].metrics[0].query, "a");
    assert_eq!(plan.cases[1].metrics[0].query, "b");
}
