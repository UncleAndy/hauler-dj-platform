//! `[mcp]` settings: off by default, modes, a loopback bind with any IP accepted, and destructive
//! groups that are all false until the file says otherwise (ADR-0017).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dj_config::{Config, McpMode};

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

#[test]
fn the_default_is_off_on_loopback_with_no_token_and_no_origin_check() {
    let config = Config::default();
    assert_eq!(config.mcp.mode, McpMode::Off);
    assert_eq!(config.mcp.bind, "127.0.0.1");
    assert_eq!(config.mcp.port, 8765);
    assert!(!config.mcp.require_token);
    assert!(!config.mcp.check_origin);
    assert!(config.mcp.allowed_origins.is_empty());
    assert!(config.mcp.token.is_empty());
    assert!(!config.mcp.destructive.import);
    assert!(!config.mcp.destructive.analysis);
    assert!(!config.mcp.destructive.playlists);
    assert!(!config.mcp.destructive.deck_metadata);
    assert!(!config.mcp.destructive.models);
}

#[test]
fn every_mode_parses_from_the_file() {
    let config = ok(
        Config::from_toml("[mcp]\nmode = \"read_only\"\n"),
        "read_only",
    );
    assert_eq!(config.mcp.mode, McpMode::ReadOnly);
    let config = ok(Config::from_toml("[mcp]\nmode = \"control\"\n"), "control");
    assert_eq!(config.mcp.mode, McpMode::Control);
    let config = ok(Config::from_toml("[mcp]\nmode = \"off\"\n"), "off");
    assert_eq!(config.mcp.mode, McpMode::Off);
}

#[test]
fn loopback_and_any_valid_address_are_accepted() {
    for address in ["127.0.0.1", "::1", "0.0.0.0", "::", "192.168.1.10"] {
        let text = format!("[mcp]\nmode = \"read_only\"\nbind = \"{address}\"\n");
        let config = ok(Config::from_toml(&text), "a valid bind");
        assert_eq!(config.mcp.bind, address);
    }
}

#[test]
fn an_invalid_bind_and_a_zero_port_are_refused() {
    assert!(Config::from_toml("[mcp]\nbind = \"not-an-ip\"\n").is_err());
    assert!(Config::from_toml("[mcp]\nbind = \"\"\n").is_err());
    assert!(Config::from_toml("[mcp]\nport = 0\n").is_err());
}

#[test]
fn check_origin_requires_at_least_one_absolute_origin() {
    assert!(Config::from_toml("[mcp]\ncheck_origin = true\n").is_err());
    assert!(
        Config::from_toml("[mcp]\ncheck_origin = true\nallowed_origins = [\"app.local\"]\n")
            .is_err()
    );
    let config = ok(
        Config::from_toml(
            "[mcp]\ncheck_origin = true\nallowed_origins = [\"http://localhost:8765\", \"https://host.example\"]\n",
        ),
        "check_origin with absolute origins",
    );
    assert!(config.mcp.check_origin);
    assert_eq!(config.mcp.allowed_origins.len(), 2);
}

#[test]
fn require_token_does_not_require_a_token_in_the_file() {
    let config = ok(
        Config::from_toml("[mcp]\nmode = \"control\"\nrequire_token = true\n"),
        "require_token with an empty token: the engine generates one at startup",
    );
    assert!(config.mcp.require_token);
    assert!(config.mcp.token.is_empty());
}

#[test]
fn a_short_explicit_token_is_refused() {
    assert!(Config::from_toml("[mcp]\nrequire_token = true\ntoken = \"short\"\n").is_err());
}

#[test]
fn destructive_groups_come_from_the_file_only_and_default_to_off() {
    let config = ok(
        Config::from_toml("[mcp]\nmode = \"control\"\n[mcp.destructive]\nanalysis = true\n"),
        "analysis group on",
    );
    assert!(config.mcp.destructive.analysis);
    assert!(!config.mcp.destructive.import);
    assert!(!config.mcp.destructive.playlists);
    assert!(!config.mcp.destructive.deck_metadata);
    assert!(!config.mcp.destructive.models);
}

#[test]
fn unknown_modes_fields_and_destructive_groups_are_refused() {
    assert!(Config::from_toml("[mcp]\nmode = \"admin\"\n").is_err());
    assert!(Config::from_toml("[mcp]\nsomehow = true\n").is_err());
    assert!(Config::from_toml("[mcp]\n[mcp.destructive]\ndelete_everything = true\n").is_err());
    assert!(Config::from_toml("[mcp.destructive]\nimport = \"yes\"\n").is_err());
}

#[test]
fn tls_is_off_by_default_and_the_pem_paths_are_empty() {
    let config = Config::default();
    assert!(!config.mcp.tls);
    assert!(config.mcp.tls_cert_path.is_empty());
    assert!(config.mcp.tls_key_path.is_empty());
}

#[test]
fn tls_parses_from_the_file() {
    let config = ok(
        Config::from_toml(
            "[mcp]\nmode = \"read_only\"\ntls = true\ntls_cert_path = \"/etc/mcp/cert.pem\"\ntls_key_path = \"/etc/mcp/key.pem\"\n",
        ),
        "tls with explicit PEM files",
    );
    assert!(config.mcp.tls);
    assert_eq!(config.mcp.tls_cert_path, "/etc/mcp/cert.pem");
    assert_eq!(config.mcp.tls_key_path, "/etc/mcp/key.pem");
}

#[test]
fn a_certificate_without_its_key_the_other_way_is_refused() {
    assert!(
        Config::from_toml("[mcp]\ntls = true\ntls_cert_path = \"/etc/mcp/cert.pem\"\n").is_err(),
        "a certificate without a key is refused"
    );
    assert!(
        Config::from_toml("[mcp]\ntls = true\ntls_key_path = \"/etc/mcp/key.pem\"\n").is_err(),
        "a key without a certificate is refused"
    );
}

#[test]
fn a_settings_file_without_mcp_still_loads_with_defaults() {
    let config = ok(
        Config::from_toml("[audio]\nsample_rate = 48000\n"),
        "a file without mcp",
    );
    assert_eq!(config.mcp.mode, McpMode::Off);
    assert_eq!(config.mcp.bind, "127.0.0.1");
}

#[test]
fn a_generated_token_is_64_hex_characters_and_two_tokens_differ() {
    let first = dj_config::new_token().expect("first token");
    let second = dj_config::new_token().expect("second token");
    assert_eq!(first.len(), 64, "a token is 32 bytes hex-encoded");
    assert!(first.chars().all(|c| c.is_ascii_hexdigit()), "hex only");
    assert_ne!(first, second, "two tokens must differ");
}

#[test]
fn the_default_config_round_trips_through_toml() {
    let text = Config::default().to_toml().expect("serialize");
    let parsed = ok(Config::from_toml(&text), "round trip");
    assert_eq!(parsed.mcp, Config::default().mcp);
}
