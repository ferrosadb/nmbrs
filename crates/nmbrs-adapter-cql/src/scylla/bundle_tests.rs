// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

//! The scylla engine and a secure connect bundle (SRD-123).

use super::*;

/// The engine does not take a bundle. It says so before it opens
/// anything, and names the engine that does.
#[tokio::test]
async fn a_bundle_is_refused_by_name() {
    let config = CqlConfig {
        endpoint: CqlEndpoint::Bundle("/some/where/scb.zip".into()),
        ..CqlConfig::default()
    };
    let err = match ScyllaCqlAdapter::connect(&config).await {
        Ok(_) => panic!("a bundle should be refused"),
        Err(e) => e,
    };
    assert!(
        err.contains("the scylla engine cannot use a secure connect bundle"),
        "{err}"
    );
    assert!(err.contains("cassandra-cpp"), "{err}");
}
