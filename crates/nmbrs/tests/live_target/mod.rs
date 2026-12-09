// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! Where the live CQL tests find the database they run against: files
//! under the workspace's `local/` directory, which is not committed.
//!
//! A file holds `name=value` lines, one param to a line; blank lines
//! and lines that start with `#` are skipped. The names are the `cql`
//! adapter's own params, and a test passes them to the run as written.
//!
//! `local/cql_live.conf` describes a database that takes an
//! unauthenticated session. It is optional: without the file the tests
//! use `host=localhost`.

use std::path::PathBuf;

/// The params one target file holds, in the file's order.
pub struct LiveTarget {
    /// The file the params were read from, for messages.
    file: PathBuf,
    /// `(name, value)` as written.
    params: Vec<(String, String)>,
}

/// `local/<name>` under the workspace root.
fn local_file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../local")
        .join(name)
}

impl LiveTarget {
    /// The target `local/<name>` describes, or `None` when there is no
    /// such file. A line that is not `name=value` is refused.
    fn read(name: &str) -> Option<Self> {
        let file = local_file(name);
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => panic!("{}: {e}", file.display()),
        };
        let params = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let (name, value) = line
                    .split_once('=')
                    .unwrap_or_else(|| panic!("{}: `{line}` is not `name=value`", file.display()));
                (name.trim().to_string(), value.trim().to_string())
            })
            .collect();
        Some(Self { file, params })
    }

    /// The database on this host that takes an unauthenticated
    /// session: `local/cql_live.conf`, or `host=localhost` without it.
    pub fn unauthenticated() -> Self {
        Self::read("cql_live.conf").unwrap_or_else(|| Self {
            file: local_file("cql_live.conf"),
            params: vec![("host".to_string(), "localhost".to_string())],
        })
    }

    /// The value of `param`, which the file must give.
    pub fn value(&self, param: &str) -> &str {
        self.params
            .iter()
            .find(|(name, _)| name == param)
            .map(|(_, value)| value.as_str())
            .unwrap_or_else(|| panic!("{} gives no `{param}=`", self.file.display()))
    }
}
