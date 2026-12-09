// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! The cassandra-cpp engine and a secure connect bundle (SRD-123).

use super::*;

/// A file that is not a bundle is the driver's to refuse; the path in
/// the message is ours.
#[tokio::test]
async fn a_file_that_is_not_a_bundle_is_reported_with_its_path() {
    let dir = tempfile::tempdir().expect("a temp directory");
    let path = dir.path().join("not_a_bundle.zip");
    std::fs::write(&path, "not a zip").expect("write the file");
    let config = CqlConfig {
        endpoint: CqlEndpoint::Bundle(path.clone()),
        ..CqlConfig::default()
    };
    let err = match CqlAdapter::connect(&config).await {
        Ok(_) => panic!("a file that is not a bundle should not connect"),
        Err(e) => e,
    };
    assert!(
        err.contains(&format!("secure connect bundle '{}'", path.display())),
        "{err}"
    );
}
