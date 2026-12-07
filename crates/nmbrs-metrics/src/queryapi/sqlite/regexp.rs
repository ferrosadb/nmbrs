// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! The `REGEXP` function sqlite is given for label matchers.

use super::*;

/// Register a connection-scoped `REGEXP(pattern, value)`
/// scalar function backed by the Rust `regex` crate. SQLite
/// recognises `value REGEXP pattern` as syntactic sugar for
/// `regexp(pattern, value)` (note the argument order — SQLite
/// passes the pattern first, the value second), so the
/// matcher-emitted SQL `v.value REGEXP ?` resolves through
/// this function for every row scan.
///
/// MetricsQL regex matchers are anchored — `label=~"pat"`
/// matches when `pat` matches the full label value, not a
/// substring. We anchor with `^(?:...)$` here so a bare
/// pattern like `label.*` matches values like `label_00`
/// without inadvertently matching `prefix_label_x`.
///
/// The compiled `Regex` is cached per query via a small LRU
/// (capacity 16) so repeated row evaluations don't re-compile
/// the pattern. Compilation errors surface as a sqlite
/// runtime error so the metricsql evaluator's error path
/// reports a useful diagnostic.
pub(super) fn register_regexp(conn: &Connection) -> Result<(), DataSourceError> {
    use rusqlite::functions::FunctionFlags;
    use std::collections::HashMap;
    use std::sync::Mutex as StdMutex;
    // Compiled regex cache keyed by pattern string. Bounded
    // by the number of distinct patterns within one query —
    // metricsql evaluators only emit a handful of regex
    // matchers per expression, so a `HashMap` without
    // eviction is the right shape; cleared at the next
    // open() since the closure owns it.
    let cache: StdMutex<HashMap<String, regex::Regex>> = StdMutex::new(HashMap::new());
    conn.create_scalar_function(
        "regexp",
        2,
        FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_UTF8,
        move |ctx| {
            let pattern: String = ctx.get(0)?;
            let value: String = ctx.get(1)?;
            let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
            let re = match guard.get(&pattern) {
                Some(r) => r.clone(),
                None => {
                    let anchored = format!("^(?:{pattern})$");
                    let r = regex::Regex::new(&anchored).map_err(|e| {
                        rusqlite::Error::UserFunctionError(
                            format!("regexp pattern '{pattern}': {e}").into(),
                        )
                    })?;
                    guard.insert(pattern, r.clone());
                    r
                }
            };
            Ok(re.is_match(&value))
        },
    )
    .map_err(|e| DataSourceError::new(format!("register REGEXP function: {e}")))?;
    Ok(())
}
