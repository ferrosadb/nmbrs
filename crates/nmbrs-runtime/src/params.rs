// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! Workload parameters as a Polydat module.
//!
//! Workload params arrive as `(name → string)` pairs from
//! the YAML `params:` block plus any CLI overrides. Rather
//! than text-substituting their values into op bindings or
//! patching them as folded constants on every kernel that
//! happens to need them, we compile them once into a
//! standalone Polydat Kernel — the **workload-params kernel** —
//! which sits at the root of the scope chain. Every kernel
//! built downstream (workload-level bindings, phase ops,
//! comprehensions, leaf phases) `materialize_wiring_from_outer`s through
//! it, so `{name}` references in any descendant resolve via
//! standard Polydat name resolution.
//!
//! ## Why a kernel instead of a string-substitution pass
//!
//! Text replacement of `{name}` placeholders into op binding
//! sources is fundamentally ambiguous: a placeholder can sit
//! inside a string literal (`"{dataset}:{profile}"`) where
//! it's Polydat string-interpolation, or as a standalone expression
//! where it's an identifier reference. A blind text pass
//! rewrites both, double-quotes the string-literal cases, and
//! produces broken Polydat source.
//!
//! The params-kernel approach is unambiguous — `final name :=
//! <literal>` is just a normal Polydat binding. Polydat's parser knows
//! string-interpolation from identifier reference; both
//! resolve correctly.
//!
//! ## Type detection
//!
//! Since workload params arrive as strings, each is written as the
//! literal [`crate::scope_synth::format_workload_param_as_polydat_literal`]
//! gives it, and its type is the type polydat gives that literal:
//!
//! - Integer-parseable → `u64`
//! - Float-parseable → `f64`
//! - An array literal `[…]` → a typed list (`vec_f64`, `vec_u64`, …)
//! - Anything else, `"true"` / `"false"` included → `str` (with
//!   proper quote / escape handling)
//!
//! Native typing matters because descendant-scope synthesis
//! relies on the parent's manifest port types when emitting
//! cascade externs (see SRD-18b §"Cascade externs"). A param
//! presented as `"100"` becomes `u64` in the manifest, not
//! `str`.

use std::collections::HashMap;

use crate::scope_kernel::ScopeKernel;

/// Build the workload-params kernel from a params map. The
/// resulting kernel exposes one `final <name> := <literal>`
/// binding per param; consumers `materialize_wiring_from_outer` to it to
/// inherit every workload param at once.
///
/// Empty params produces a kernel with a single
/// `const __empty := 0` placeholder so descendant scopes can
/// always `materialize_wiring_from_outer` to it without a "no kernel"
/// special case.
pub fn build_workload_params_kernel(
    params: &HashMap<String, String>,
) -> Result<ScopeKernel, String> {
    check_param_names(params.keys())?;
    let source = render_workload_params_source(params);
    crate::bindings::compile_scope_kernel(&source, &Default::default())
        .map_err(|e| format!("workload params kernel: {e}\n--- generated source ---\n{source}"))
}

/// Refuse a workload param whose name cannot be a binding's, naming
/// the first such in sorted order and the name to write.
///
/// A param is a binding, so its name must be one a binding can have.
/// It is said here by name: the compiler would report a line and
/// column of generated source instead.
pub fn check_param_names<'a>(names: impl Iterator<Item = &'a String>) -> Result<(), String> {
    let mut unnameable: Vec<&String> = names.filter(|name| !is_binding_name(name)).collect();
    unnameable.sort();
    match unnameable.first() {
        None => Ok(()),
        Some(name) => Err(format!(
            "workload param `{name}` cannot be named that: a param's name is letters, \
             digits and `_`, and does not start with a digit (write `{}`)",
            name.replace(|c: char| !(c.is_ascii_alphanumeric() || c == '_'), "_")
        )),
    }
}

/// True when `name` can be the name of a binding: an ASCII letter or
/// `_`, then letters, digits and `_`.
fn is_binding_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Render the Polydat source for the workload-params kernel. Public
/// so tests and diagnostics can inspect the synthesized module
/// without compiling it.
pub fn render_workload_params_source(params: &HashMap<String, String>) -> String {
    if params.is_empty() {
        return "const __empty := 0\n".to_string();
    }
    // Sort by name so the generated source is deterministic
    // across runs — matters for cache keys, diagnostic output,
    // and golden-output tests.
    let mut keys: Vec<&String> = params.keys().collect();
    keys.sort();
    let mut out = String::new();
    for name in keys {
        let value = &params[name];
        // One rule for every workload param written into a program
        // (`set:` block bindings and per-scope param bindings use a
        // different classifier: an outer scope exists there, so the
        // operator can intend a wire reference).
        let literal = crate::scope_synth::format_workload_param_as_polydat_literal(value);
        out.push_str(&format!("const {name} := {literal}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A param whose name cannot be a binding's is refused by name,
    /// with the name to write.
    #[test]
    fn a_param_that_cannot_be_named_is_refused_by_name() {
        let Err(err) = build_workload_params_kernel(&h(&[("rate", "5"), ("warm-up", "1")])) else {
            panic!("a hyphenated name was accepted");
        };
        assert_eq!(
            err,
            "workload param `warm-up` cannot be named that: a param's name is letters, \
             digits and `_`, and does not start with a digit (write `warm_up`)"
        );
    }

    fn h(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn renders_empty_params_as_placeholder() {
        let src = render_workload_params_source(&HashMap::new());
        assert_eq!(src, "const __empty := 0\n");
    }

    #[test]
    fn renders_typed_params_with_native_literals() {
        let src = render_workload_params_source(&h(&[
            ("dataset", "example"),
            ("k_values", "1,10"),
            ("count", "100"),
            ("ratio", "0.95"),
            ("strict", "true"),
        ]));
        // Sorted by name: count, dataset, k_values, ratio, strict.
        // Numbers pass through as bare literals; booleans round-
        // trip as quoted strings: a workload param is text.
        let expected = "const count := 100\n\
                        const dataset := \"example\"\n\
                        const k_values := \"1,10\"\n\
                        const ratio := 0.95\n\
                        const strict := \"true\"\n";
        assert_eq!(src, expected);
    }

    #[test]
    fn boolean_strings_compile_as_string_consts() {
        // Regression: workload params like
        //   enable_hierarchy: "false"
        // used to emit `const enable_hierarchy := false`, which
        // Polydat rejected as an unknown wire. They must round-trip as
        // quoted strings so the params-kernel compiles.
        let kernel = build_workload_params_kernel(&h(&[
            ("enable_hierarchy", "false"),
            ("debug_mode", "true"),
        ]))
        .unwrap();
        let eh = kernel
            .lookup("enable_hierarchy")
            .expect("enable_hierarchy must resolve");
        let dm = kernel
            .lookup("debug_mode")
            .expect("debug_mode must resolve");
        assert_eq!(eh.to_display_string(), "false");
        assert_eq!(dm.to_display_string(), "true");
    }

    #[test]
    fn escapes_quotes_in_string_values() {
        let src = render_workload_params_source(&h(&[
            ("replication", r#"{'class': 'SimpleStrategy'}"#),
            ("with_quote", r#"a"b"#),
        ]));
        assert!(
            src.contains(r#"const replication := "{'class': 'SimpleStrategy'}""#),
            "unexpected: {src}"
        );
        assert!(
            src.contains(r#"const with_quote := "a\"b""#),
            "embedded double-quote not escaped: {src}"
        );
    }

    #[test]
    fn deterministic_ordering_across_runs() {
        let p = h(&[("z_last", "1"), ("a_first", "2"), ("m_middle", "3")]);
        let s1 = render_workload_params_source(&p);
        let s2 = render_workload_params_source(&p);
        assert_eq!(s1, s2);
        // Names appear alphabetically.
        let a_pos = s1.find("a_first").unwrap();
        let m_pos = s1.find("m_middle").unwrap();
        let z_pos = s1.find("z_last").unwrap();
        assert!(a_pos < m_pos && m_pos < z_pos);
    }

    #[test]
    fn compiles_to_valid_kernel() {
        let kernel =
            build_workload_params_kernel(&h(&[("dataset", "example"), ("count", "100")])).unwrap();
        // Both params are reachable as Polydat constants.
        let dataset = kernel.lookup("dataset").expect("dataset must resolve");
        let count = kernel.lookup("count").expect("count must resolve");
        assert_eq!(dataset.to_display_string(), "example");
        assert_eq!(count.as_u64(), 100);
    }

    #[test]
    fn compiles_with_no_params_using_placeholder() {
        let kernel = build_workload_params_kernel(&HashMap::new()).unwrap();
        // `__empty` is folded — kernel compiles and is
        // materialize_wiring_from_outer-eligible. We don't assert the
        // placeholder is queryable since callers should
        // ignore it.
        let _ = kernel;
    }

    #[test]
    fn boolean_values_emit_quoted_strings() {
        // A workload param is text, so boolean-looking values are
        // emitted as quoted string literals; downstream consumers
        // that need a boolean comparison can `str_eq(x, "true")`.
        let src = render_workload_params_source(&h(&[("flag_t", "true"), ("flag_f", "false")]));
        assert!(src.contains("const flag_f := \"false\"\n"));
        assert!(src.contains("const flag_t := \"true\"\n"));
    }
}
