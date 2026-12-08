// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! A measured-value rule (SRD-120): a query in the metrics query
//! language, what each value it returns must be, and how many series
//! it is expected to return.
//!
//! The rule is read here, from a workload's verification rules and from
//! the arguments of `nmbrs metrics assert`, and judged here, so the two
//! refuse the same things and decide the same way. Evaluating the query
//! is the command's.

/// The options of a rule, as a workload writes them. The command takes
/// each with two leading dashes.
pub const OPTIONS: &[&str] = &[
    "is",
    "within",
    "at-least",
    "at-most",
    "series",
    "phase",
    "phase-samples",
];

/// How many series a rule's query is expected to return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesPolicy {
    /// Exactly one, whose value satisfies the rule.
    One,
    /// One or more, every value satisfying the rule.
    Each,
    /// None at all.
    None,
}

impl SeriesPolicy {
    /// The policy's name, as it is written.
    pub fn name(self) -> &'static str {
        match self {
            SeriesPolicy::One => "one",
            SeriesPolicy::Each => "each",
            SeriesPolicy::None => "none",
        }
    }
}

/// How far a value may be from the one an `is` names.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tolerance {
    /// By this much.
    Absolute(f64),
    /// By this many hundredths of the value named.
    Share(f64),
}

impl Tolerance {
    /// The greatest difference allowed from `expected`.
    fn allowed(self, expected: f64) -> f64 {
        match self {
            Tolerance::Absolute(by) => by,
            Tolerance::Share(percent) => expected.abs() * percent / 100.0,
        }
    }
}

impl std::fmt::Display for Tolerance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Tolerance::Absolute(by) => write!(f, "{by}"),
            Tolerance::Share(percent) => write!(f, "{percent}%"),
        }
    }
}

/// One measured-value rule, complete and consistent.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricRule {
    /// The query, in the metrics query language.
    pub query: String,
    /// How many series it is expected to return.
    pub series: SeriesPolicy,
    /// The value each series must have, and how near.
    pub is: Option<(f64, Tolerance)>,
    /// The least each value may be.
    pub at_least: Option<f64>,
    /// The greatest each value may be.
    pub at_most: Option<f64>,
    /// The phase every selector that names none is read for.
    pub phase: Option<String>,
    /// Which of a session series' samples count for a phase.
    pub phase_samples: Option<String>,
}

/// A rule being read: its query, and the options given so far.
#[derive(Debug, Clone)]
pub struct MetricRuleDraft {
    query: String,
    options: Vec<(String, String)>,
}

impl MetricRuleDraft {
    /// A rule for `query`, with no options yet.
    pub fn new(query: impl Into<String>) -> Self {
        MetricRuleDraft {
            query: query.into().trim().to_string(),
            options: Vec::new(),
        }
    }

    /// Give the rule an option. One that is not an option of a rule, or
    /// that was already given, is refused.
    pub fn set(&mut self, option: &str, value: &str) -> Result<(), String> {
        if !OPTIONS.contains(&option) {
            return Err(format!(
                "`{option}` is not an option of a `metric` rule; the options are {}",
                OPTIONS.join(", ")
            ));
        }
        if self.options.iter().any(|(given, _)| given == option) {
            return Err(format!("`{option}` is given twice"));
        }
        let value = value.trim();
        if value.is_empty() {
            return Err(format!("`{option}` has no value"));
        }
        self.options.push((option.to_string(), value.to_string()));
        Ok(())
    }

    /// The rule's query.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The option's value, if it was given.
    fn get(&self, option: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(given, _)| given == option)
            .map(|(_, value)| value.as_str())
    }

    /// The finished rule, or what is missing from it or inconsistent in
    /// it.
    pub fn finish(self) -> Result<MetricRule, String> {
        if self.query.is_empty() {
            return Err("names no query; write `metric <query>`".to_string());
        }
        let series = match self.get("series") {
            Some("one") => SeriesPolicy::One,
            Some("each") => SeriesPolicy::Each,
            Some("none") => SeriesPolicy::None,
            Some(other) => {
                return Err(format!(
                    "`series {other}` is not a policy; write `series one`, `series each` or \
                     `series none`"
                ));
            }
            None => {
                return Err(
                    "does not say how many series its query returns; write `series one`, \
                     `series each` or `series none`"
                        .to_string(),
                );
            }
        };
        let is = self.get("is").map(|v| number("is", v)).transpose()?;
        let within = self.get("within").map(tolerance).transpose()?;
        let at_least = self
            .get("at-least")
            .map(|v| number("at-least", v))
            .transpose()?;
        let at_most = self
            .get("at-most")
            .map(|v| number("at-most", v))
            .transpose()?;
        let is = match (is, within) {
            (Some(value), Some(by)) => Some((value, by)),
            (None, None) => None,
            (Some(_), None) => {
                return Err(
                    "has `is` and no `within`; say how near the value must be (`within 0` \
                     for exactly)"
                        .to_string(),
                );
            }
            (None, Some(_)) => {
                return Err("has `within` and no `is` for it to be within".to_string());
            }
        };
        if is.is_some() && (at_least.is_some() || at_most.is_some()) {
            return Err(
                "has `is` together with a bound; a value is either near one number or \
                 between two"
                    .to_string(),
            );
        }
        if let (Some(least), Some(most)) = (at_least, at_most)
            && least > most
        {
            return Err(format!(
                "has `at-least {least}` above `at-most {most}`; no value satisfies both"
            ));
        }
        let requires_a_value = is.is_some() || at_least.is_some() || at_most.is_some();
        match series {
            SeriesPolicy::None if requires_a_value => {
                return Err(
                    "has `series none` and a requirement of a value; a query that returns \
                     nothing has no values"
                        .to_string(),
                );
            }
            SeriesPolicy::One | SeriesPolicy::Each if !requires_a_value => {
                return Err(
                    "requires nothing of the values; write `is` with `within`, `at-least` \
                     or `at-most`"
                        .to_string(),
                );
            }
            _ => {}
        }
        Ok(MetricRule {
            series,
            is,
            at_least,
            at_most,
            phase: self.get("phase").map(String::from),
            phase_samples: self.get("phase-samples").map(String::from),
            query: self.query,
        })
    }
}

/// The finite number `text` is, for `option`.
fn number(option: &str, text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(value) if value.is_finite() => Ok(value),
        _ => Err(format!("`{option} {text}` is not a number")),
    }
}

/// The tolerance `text` is: a number, or a number followed by `%`.
fn tolerance(text: &str) -> Result<Tolerance, String> {
    let (digits, share) = match text.strip_suffix('%') {
        Some(digits) => (digits.trim_end(), true),
        None => (text, false),
    };
    let value = number("within", digits)
        .map_err(|_| format!("`within {text}` is not a number or a number followed by `%`"))?;
    if value < 0.0 {
        return Err(format!("`within {text}` is below zero"));
    }
    Ok(if share {
        Tolerance::Share(value)
    } else {
        Tolerance::Absolute(value)
    })
}

/// Whether a rule held, and what to print of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    /// True when the rule held.
    pub holds: bool,
    /// The series that were read, what was required, and what did not
    /// hold.
    pub text: String,
}

impl MetricRule {
    /// The rule as arguments of `nmbrs metrics assert`.
    pub fn to_args(&self) -> Vec<String> {
        let mut args = vec![
            self.query.clone(),
            "--series".to_string(),
            self.series.name().to_string(),
        ];
        let mut option = |name: &str, value: String| {
            args.push(format!("--{name}"));
            args.push(value);
        };
        if let Some((value, by)) = self.is {
            option("is", value.to_string());
            option("within", by.to_string());
        }
        if let Some(least) = self.at_least {
            option("at-least", least.to_string());
        }
        if let Some(most) = self.at_most {
            option("at-most", most.to_string());
        }
        if let Some(phase) = &self.phase {
            option("phase", phase.clone());
        }
        if let Some(mode) = &self.phase_samples {
            option("phase-samples", mode.clone());
        }
        args
    }

    /// What the rule requires, in words.
    pub fn requirement(&self) -> String {
        let mut of_a_value = Vec::new();
        if let Some((value, by)) = self.is {
            of_a_value.push(format!("is {value} within {by}"));
        }
        if let Some(least) = self.at_least {
            of_a_value.push(format!("at least {least}"));
        }
        if let Some(most) = self.at_most {
            of_a_value.push(format!("at most {most}"));
        }
        match self.series {
            SeriesPolicy::None => "no series".to_string(),
            SeriesPolicy::One => format!("one series, {}", of_a_value.join(" and ")),
            SeriesPolicy::Each => format!("one or more series, each {}", of_a_value.join(" and ")),
        }
    }

    /// Why `value` does not satisfy the rule, or `None` when it does.
    fn fault(&self, value: f64) -> Option<String> {
        if !value.is_finite() {
            return Some("is not a finite number".to_string());
        }
        if let Some((expected, by)) = self.is {
            let off = (value - expected).abs();
            let allowed = by.allowed(expected);
            if off > allowed {
                return Some(format!("is {off} from {expected}, more than {allowed}"));
            }
        }
        if let Some(least) = self.at_least
            && value < least
        {
            return Some(format!("is below {least}"));
        }
        if let Some(most) = self.at_most
            && value > most
        {
            return Some(format!("is above {most}"));
        }
        None
    }

    /// Judge the series the query returned, each its labels and its
    /// value.
    pub fn judge(&self, series: &[(String, f64)]) -> Verdict {
        let mut faults: Vec<String> = Vec::new();
        match self.series {
            SeriesPolicy::None => {
                if !series.is_empty() {
                    faults.push(format!(
                        "the query returned {} series where none was expected",
                        series.len()
                    ));
                }
            }
            SeriesPolicy::One | SeriesPolicy::Each => {
                if series.is_empty() {
                    faults.push("the query returned no series".to_string());
                }
                if self.series == SeriesPolicy::One && series.len() > 1 {
                    faults.push(format!(
                        "the query returned {} series where one was expected",
                        series.len()
                    ));
                }
                for (labels, value) in series {
                    if let Some(fault) = self.fault(*value) {
                        faults.push(format!("{labels} = {value} {fault}"));
                    }
                }
            }
        }
        let mut text = format!("metric {}\n", self.query);
        for (labels, value) in series {
            text.push_str(&format!("  {labels} = {value}\n"));
        }
        text.push_str(&format!("  required: {}\n", self.requirement()));
        for fault in &faults {
            text.push_str(&format!("  not held: {fault}\n"));
        }
        Verdict {
            holds: faults.is_empty(),
            text,
        }
    }
}

#[cfg(test)]
mod tests;
