// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! Lowering of a scenario-tree `set: { name: value, … }` node to the
//! polydat matter of a `bindings:` node (SRD-18 §"Sugar form: set:").
//!
//! A `set:` overrides workload params for the subtree under it, so a
//! value is coerced to the type of the param it overrides, by the rule
//! a CLI override follows (SRD-21 §"A param's type is its declared
//! default's"): a numeric param takes a numeric value whether it is
//! written `5000`, `"5000"` or `5k`, and a string param takes a string
//! whether it is written `"x"`, `5` or `true`. A name that is no
//! workload param, and a value that is a reference to a wire, are
//! lowered as written.

use std::collections::HashMap;

use serde_json::Value as JVal;

/// The polydat source of one `set:` node: a `const NAME := <rhs>` line
/// per pair, in declaration order. `param_defaults` are the workload's
/// params as written (after `extends:` merging), the source of each
/// overridden param's type.
pub(crate) fn lower_set_pairs(
    pairs: &[(String, JVal)],
    param_defaults: &HashMap<String, String>,
) -> String {
    let mut source = String::new();
    for (name, value) in pairs {
        let rhs = match param_defaults.get(name) {
            Some(default) => coerce_to_param(default, value),
            None => emit_set_value_literal(value),
        };
        source.push_str(&format!("const {name} := {rhs}\n"));
    }
    source
}

/// What kind of value a param's declared default makes it.
enum ParamKind {
    /// A `u64` or `f64` default: overrides are numbers.
    Numeric,
    /// A list default (`[…]`): overrides are lowered as written.
    List,
    /// An `env:` default, whose value is read at resolution: its type
    /// is not known here, so overrides are lowered as written.
    Deferred,
    /// Any other default, `true`/`false` included (a workload-root
    /// param of that shape is a string): overrides are strings.
    Text,
}

fn param_kind(default: &str) -> ParamKind {
    let d = default.trim();
    if d.parse::<u64>().is_ok() || d.parse::<f64>().is_ok() {
        ParamKind::Numeric
    } else if d.starts_with('[') && d.ends_with(']') {
        ParamKind::List
    } else if d.starts_with("env:") {
        ParamKind::Deferred
    } else {
        ParamKind::Text
    }
}

/// The `set:` RHS for `value` overriding a param whose default is
/// `default`.
fn coerce_to_param(default: &str, value: &JVal) -> String {
    match (param_kind(default), value) {
        (ParamKind::Numeric, JVal::String(s)) => {
            let text = s.trim();
            let text = if is_polydat_quoted_string(text) {
                &text[1..text.len() - 1]
            } else {
                text
            };
            let coerced = crate::magnitude::coerce_param_override(default, text);
            if coerced.parse::<u64>().is_ok() || coerced.parse::<f64>().is_ok() {
                coerced
            } else {
                // Not a number: a reference, or text the binding will
                // refuse with the param's type named.
                emit_set_value_literal(value)
            }
        }
        (ParamKind::Text, JVal::Number(n)) => quote(&n.to_string()),
        (ParamKind::Text, JVal::Bool(b)) => quote(&b.to_string()),
        _ => emit_set_value_literal(value),
    }
}

/// A polydat string literal of `text`.
fn quote(text: &str) -> String {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// The polydat RHS for a `set:` value as written. A **bare identifier
/// is a wire REFERENCE**, consistent with comprehension r-values
/// (SRD-18f): so `set: { x: mnc }` binds `mnc`'s value, and an
/// unresolved bare name is a hard error at scope synthesis. A
/// number/bool is that literal; a YAML sequence is a list (of
/// references / literals). A STRING literal must be written explicitly
/// as a polydat-quoted scalar — `'"verbose"'` in YAML — because the
/// pipeline's serde round-trips strip ordinary YAML quotes, leaving a
/// bare word indistinguishable from a reference.
fn emit_set_value_literal(value: &JVal) -> String {
    match value {
        JVal::Number(n) => n.to_string(),
        JVal::Bool(b) => b.to_string(),
        JVal::Null => "\"\"".to_string(),
        // A YAML sequence is a list literal; its elements are references
        // (bare) or literals.
        JVal::Array(elems) => {
            let parts: Vec<String> = elems.iter().map(emit_set_array_element).collect();
            format!("[{}]", parts.join(", "))
        }
        JVal::String(s) => {
            let t = s.trim();
            if is_polydat_quoted_string(t) || crate::bindpoints::is_bare_identifier(t) {
                // An explicit polydat string literal (`'"verbose"'` in
                // YAML), or a bare identifier: a wire reference that
                // polydat resolves against the in-scope chain.
                t.to_string()
            } else {
                // Free text / `{name}` templates ⇒ a string literal.
                quote(s)
            }
        }
        other => quote(&other.to_string()),
    }
}

/// One element of a `set:` sequence value: a bare-identifier element is a
/// reference (unquoted), a number/bool is its literal, any other string is a
/// quoted string element.
fn emit_set_array_element(e: &JVal) -> String {
    match e {
        JVal::String(s) if crate::bindpoints::is_bare_identifier(s.trim()) => s.trim().to_string(),
        JVal::Number(n) => n.to_string(),
        JVal::Bool(b) => b.to_string(),
        JVal::String(s) => quote(s),
        other => other.to_string(),
    }
}

/// True for text that is one polydat string literal, `"…"`, with no
/// unescaped quote inside.
pub(crate) fn is_polydat_quoted_string(s: &str) -> bool {
    if s.len() < 2 || !s.starts_with('"') || !s.ends_with('"') {
        return false;
    }
    let bytes = s.as_bytes();
    let mut i = 1;
    let last = bytes.len() - 1;
    while i < last {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lower(defaults: &[(&str, &str)], pairs: &[(&str, JVal)]) -> String {
        let defaults: HashMap<String, String> = defaults
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let pairs: Vec<(String, JVal)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        lower_set_pairs(&pairs, &defaults)
    }

    #[test]
    fn a_quoted_number_over_a_numeric_param_is_a_number() {
        let src = lower(&[("main_ms", "60000")], &[("main_ms", json!("5000"))]);
        assert_eq!(src, "const main_ms := 5000\n");
        let src = lower(&[("main_ms", "60000")], &[("main_ms", json!("\"5000\""))]);
        assert_eq!(src, "const main_ms := 5000\n");
    }

    #[test]
    fn a_magnitude_over_a_numeric_param_is_resolved() {
        let src = lower(&[("rows", "1000")], &[("rows", json!("5k"))]);
        assert_eq!(src, "const rows := 5000\n");
        let src = lower(&[("rate", "1.5")], &[("rate", json!("2k"))]);
        assert_eq!(src, "const rate := 2000.0\n");
    }

    #[test]
    fn a_reference_over_a_numeric_param_stays_a_reference() {
        let src = lower(&[("rows", "1000")], &[("rows", json!("n_rows"))]);
        assert_eq!(src, "const rows := n_rows\n");
    }

    #[test]
    fn a_number_or_bool_over_a_string_param_is_a_string() {
        let src = lower(&[("mode", "fast")], &[("mode", json!(5))]);
        assert_eq!(src, "const mode := \"5\"\n");
        let src = lower(&[("flag", "false")], &[("flag", json!(true))]);
        assert_eq!(src, "const flag := \"true\"\n");
    }

    #[test]
    fn a_name_that_is_no_param_is_lowered_as_written() {
        let src = lower(&[], &[("x", json!("5000")), ("y", json!(true))]);
        assert_eq!(src, "const x := \"5000\"\nconst y := true\n");
    }

    #[test]
    fn list_and_env_params_are_lowered_as_written() {
        let src = lower(&[("xs", "[1, 2]")], &[("xs", json!([3, 4]))]);
        assert_eq!(src, "const xs := [3, 4]\n");
        let src = lower(&[("n", "env:N")], &[("n", json!("7"))]);
        assert_eq!(src, "const n := \"7\"\n");
    }
}
