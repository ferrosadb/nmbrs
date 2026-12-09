// Copyright 2024-2026 Jonathan Shook
// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn parse_consistency_case_insensitive() {
    assert_eq!(
        CqlConsistency::parse("LOCAL_QUORUM"),
        Some(CqlConsistency::LocalQuorum)
    );
    assert_eq!(
        CqlConsistency::parse("local_quorum"),
        Some(CqlConsistency::LocalQuorum)
    );
    assert_eq!(
        CqlConsistency::parse("Local_Quorum"),
        Some(CqlConsistency::LocalQuorum)
    );
}

#[test]
fn parse_consistency_rejects_garbage() {
    assert_eq!(CqlConsistency::parse("INVALID"), None);
    assert_eq!(CqlConsistency::parse(""), None);
}

#[test]
fn config_from_params_minimal() {
    let mut params = HashMap::new();
    params.insert("hosts".into(), "node1,node2".into());
    params.insert("port".into(), "19042".into());
    let cfg = CqlConfig::from_params(&params).unwrap();
    assert_eq!(
        cfg.endpoint,
        CqlEndpoint::Contact {
            hosts: "node1,node2".into(),
            port: 19042
        }
    );
    assert_eq!(cfg.consistency, CqlConsistency::LocalOne); // default
}

#[test]
fn config_from_params_consistency_unknown() {
    let mut params = HashMap::new();
    params.insert("consistency".into(), "BOGUS".into());
    let err = CqlConfig::from_params(&params).unwrap_err();
    assert!(err.contains("BOGUS"), "{err}");
    assert!(
        err.contains("LOCAL_QUORUM"),
        "must list valid options: {err}"
    );
}

#[test]
fn config_connect_keyspace_overrides_keyspace() {
    let mut params = HashMap::new();
    params.insert("keyspace".into(), "default_ks".into());
    params.insert("connect_keyspace".into(), "".into());
    let cfg = CqlConfig::from_params(&params).unwrap();
    assert_eq!(cfg.keyspace, "");
}

#[test]
fn config_connection_tuning_defaults() {
    let cfg = CqlConfig::from_params(&HashMap::new()).unwrap();
    assert_eq!(cfg.connect_timeout_ms, 5_000);
    assert_eq!(cfg.request_timeout_ms, 12_000);
    assert_eq!(cfg.reconnect_base_delay_ms, 2_000);
    assert_eq!(cfg.reconnect_max_delay_ms, 600_000);
    assert!(
        !cfg.reconnect_params_explicit,
        "defaults are not explicit — no scylla warn"
    );
}

#[test]
fn config_connection_tuning_timeval_parsing() {
    let mut params = HashMap::new();
    // spec-string, bare-seconds, and ms forms all normalize to ms.
    params.insert("connect_timeout".into(), "30s".into());
    params.insert("request_timeout".into(), "45".into()); // 45s
    params.insert("reconnect_base_delay".into(), "500ms".into());
    params.insert("reconnect_max_delay".into(), "2m".into());
    let cfg = CqlConfig::from_params(&params).unwrap();
    assert_eq!(cfg.connect_timeout_ms, 30_000);
    assert_eq!(cfg.request_timeout_ms, 45_000);
    assert_eq!(cfg.reconnect_base_delay_ms, 500);
    assert_eq!(cfg.reconnect_max_delay_ms, 120_000);
    assert!(
        cfg.reconnect_params_explicit,
        "explicit reconnect params must be marked so the scylla \
         engine can warn instead of ignoring silently"
    );
}

#[test]
fn config_request_timeout_wins_over_legacy_timeout() {
    // `request_timeout` is the explicit name; it must override the
    // legacy `timeout` shorthand for the same knob when both are set.
    let mut params = HashMap::new();
    params.insert("timeout".into(), "10s".into());
    params.insert("request_timeout".into(), "60s".into());
    let cfg = CqlConfig::from_params(&params).unwrap();
    assert_eq!(cfg.request_timeout_ms, 60_000);
}

/// One param map from pairs.
fn params_of(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// A file under a fresh temp directory holding `content`.
fn file_holding(content: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().expect("a temp directory");
    let path = dir.path().join("secret");
    std::fs::write(&path, content).expect("write the file");
    let path = path.to_string_lossy().into_owned();
    (dir, path)
}

#[test]
fn a_password_file_yields_its_content_less_one_line_ending() {
    for (content, password) in [
        ("hunter2", "hunter2"),
        ("hunter2\n", "hunter2"),
        ("hunter2\r\n", "hunter2"),
        ("two\n\n", "two\n"),
        (" spaced ", " spaced "),
    ] {
        let (_dir, path) = file_holding(content);
        let cfg =
            CqlConfig::from_params(&params_of(&[("username", "u"), ("password_file", &path)]))
                .unwrap();
        assert_eq!(cfg.password.as_deref(), Some(password), "{content:?}");
    }
}

#[test]
fn password_and_password_file_together_are_refused() {
    let (_dir, path) = file_holding("hunter2");
    let err = CqlConfig::from_params(&params_of(&[("password", "x"), ("password_file", &path)]))
        .unwrap_err();
    assert!(
        err.contains("`password`") && err.contains("`password_file`"),
        "{err}"
    );
}

#[test]
fn a_missing_or_empty_password_file_is_refused_with_its_path() {
    let (dir, empty) = file_holding("\n");
    let missing = dir.path().join("absent").to_string_lossy().into_owned();
    for path in [&empty, &missing] {
        let err = CqlConfig::from_params(&params_of(&[("username", "u"), ("password_file", path)]))
            .unwrap_err();
        assert!(err.contains(path.as_str()), "{err}");
    }
}

#[test]
fn the_resource_key_hides_the_password_and_keeps_it_in_identity() {
    let with = |password: &str| {
        CqlConfig::from_params(&params_of(&[("username", "u"), ("password", password)]))
            .unwrap()
            .to_resource_key("scylla")
    };
    let (a, b) = (with("hunter2"), with("hunter3"));
    assert!(!a.fmt_for_log().contains("hunter2"));
    assert!(!a.render_key().contains("hunter2"));
    assert_ne!(a, b);
    assert_ne!(a.render_key(), b.render_key());
}

/// A workload declares a secret param with an empty default; that is
/// not a password, and it does not conflict with a password file.
#[test]
fn an_empty_password_is_no_password() {
    let cfg = CqlConfig::from_params(&params_of(&[("password", "")])).unwrap();
    assert_eq!(cfg.password, None);
    let (_dir, path) = file_holding("hunter2\n");
    let cfg = CqlConfig::from_params(&params_of(&[
        ("username", "u"),
        ("password", ""),
        ("password_file", &path),
    ]))
    .unwrap();
    assert_eq!(cfg.password.as_deref(), Some("hunter2"));
}

#[test]
fn half_a_credential_is_refused() {
    let err = CqlConfig::from_params(&params_of(&[("username", "u")])).unwrap_err();
    assert!(
        err.contains("`username`") && err.contains("`password_file`"),
        "{err}"
    );
    let err = CqlConfig::from_params(&params_of(&[("password", "p")])).unwrap_err();
    assert!(err.contains("without `username`"), "{err}");
    assert!(!err.contains("\"p\""), "{err}");
}

#[test]
fn a_bundle_is_the_endpoint_in_place_of_contact_points() {
    let (_dir, path) = file_holding("not inspected here");
    let cfg = CqlConfig::from_params(&params_of(&[(SECURE_CONNECT_BUNDLE_PARAM, &path)])).unwrap();
    assert_eq!(cfg.endpoint, CqlEndpoint::Bundle(path.clone().into()));
    // Declared-but-empty contact params are not contact params.
    let cfg = CqlConfig::from_params(&params_of(&[
        (SECURE_CONNECT_BUNDLE_PARAM, &path),
        ("hosts", ""),
    ]))
    .unwrap();
    assert_eq!(cfg.endpoint, CqlEndpoint::Bundle(path.into()));
}

#[test]
fn a_bundle_beside_contact_points_or_a_port_is_refused() {
    let (_dir, path) = file_holding("x");
    for (other, value) in [("hosts", "h1"), ("port", "9042")] {
        let err = CqlConfig::from_params(&params_of(&[
            (SECURE_CONNECT_BUNDLE_PARAM, &path),
            (other, value),
        ]))
        .unwrap_err();
        assert!(
            err.contains("`secure_connect_bundle`") && err.contains(&format!("`{other}`")),
            "{err}"
        );
    }
}

#[test]
fn a_bundle_path_that_is_not_a_readable_file_is_refused_with_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("absent.zip").to_string_lossy().into_owned();
    let a_directory = dir.path().to_string_lossy().into_owned();
    for path in [&missing, &a_directory] {
        let err =
            CqlConfig::from_params(&params_of(&[(SECURE_CONNECT_BUNDLE_PARAM, path)])).unwrap_err();
        assert!(err.contains(path.as_str()), "{err}");
    }
}

#[test]
fn the_resource_key_names_the_endpoint() {
    let (_dir_a, a) = file_holding("a");
    let (_dir_b, b) = file_holding("b");
    let key = |pairs: &[(&str, &str)]| {
        CqlConfig::from_params(&params_of(pairs))
            .unwrap()
            .to_resource_key("cassandra-cpp")
    };
    let bundle_a = key(&[(SECURE_CONNECT_BUNDLE_PARAM, &a)]);
    let bundle_b = key(&[(SECURE_CONNECT_BUNDLE_PARAM, &b)]);
    let contact = key(&[("hosts", "h1")]);
    assert_ne!(bundle_a, bundle_b);
    assert_ne!(bundle_a, contact);
    assert!(
        bundle_a.fmt_for_log().contains(&a),
        "a bundle's path is not a secret"
    );
    assert!(!bundle_a.fields.contains_key("hosts"));
    assert!(!contact.fields.contains_key(SECURE_CONNECT_BUNDLE_PARAM));
}

#[test]
fn a_bundle_is_announced_by_its_file_name() {
    assert_eq!(
        CqlEndpoint::Bundle("/some/where/scb.zip".into()).announced(),
        "through secure connect bundle scb.zip"
    );
    assert_eq!(
        CqlEndpoint::Contact {
            hosts: "h1".into(),
            port: 9042
        }
        .announced(),
        "to hosts=h1 port=9042"
    );
}

/// Workloads declare `host` for their own use as well, so it reaches
/// every run; beside a bundle it is kept apart, to be reported.
#[test]
fn a_host_beside_a_bundle_is_noted_as_not_used() {
    let (_dir, path) = file_holding("x");
    let cfg = CqlConfig::from_params(&params_of(&[
        (SECURE_CONNECT_BUNDLE_PARAM, &path),
        ("host", "localhost"),
    ]))
    .unwrap();
    assert_eq!(cfg.endpoint, CqlEndpoint::Bundle(path.into()));
    assert_eq!(cfg.host_not_used.as_deref(), Some("localhost"));
    let cfg = CqlConfig::from_params(&params_of(&[("host", "localhost")])).unwrap();
    assert_eq!(cfg.host_not_used, None);
}
