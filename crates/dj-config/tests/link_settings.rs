//! Ableton Link settings: defaults, parsed modes, clamping and the single-external-leader rule (D15).

use dj_config::{Config, LinkMode};

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

#[test]
fn link_is_off_by_default_and_names_no_session() {
    let config = Config::default();
    assert!(!config.link.enabled);
    assert_eq!(config.link.mode, LinkMode::Off);
    assert!(!config.link.start_stop_sync);
    assert_eq!(config.link.quantum, 4.0);
}

#[test]
fn the_section_reads_master_and_sync_modes_and_clamps_the_quantum() {
    let config = ok(
        Config::from_toml(
            "[link]\nenabled = true\nmode = \"sync\"\nstart_stop_sync = true\nquantum = 8\n",
        ),
        "a valid section",
    );
    assert!(config.link.enabled);
    assert_eq!(config.link.mode, LinkMode::Sync);
    assert!(config.link.start_stop_sync);
    assert_eq!(config.link.clamped().quantum, 8.0);
    let round = ok(toml::to_string(&config), "writes");
    assert!(round.contains("mode = \"sync\""), "{round}");
    let low = ok(Config::from_toml("[link]\nquantum = 0.0\n"), "clamped").link;
    assert_eq!(low.clamped().quantum, 0.25);
    let nan = ok(Config::from_toml("[link]\nquantum = nan\n"), "nan reads").link;
    assert_eq!(nan.clamped().quantum, 4.0);
}

#[test]
fn two_external_leaders_are_refused_but_two_outgoing_paths_are_allowed() {
    let both_leaders = Config::from_toml(
        "[midi_clock]\nenabled = true\nmode = \"slave\"\n[link]\nenabled = true\nmode = \"sync\"\n",
    );
    assert!(
        both_leaders.is_err(),
        "two external leaders must be refused"
    );
    let both_outgoing = Config::from_toml(
        "[midi_clock]\nenabled = true\nmode = \"master\"\n[link]\nenabled = true\nmode = \"master\"\n",
    );
    assert!(both_outgoing.is_ok(), "two outgoing paths are allowed");
    let one_disabled = Config::from_toml(
        "[midi_clock]\nenabled = true\nmode = \"slave\"\n[link]\nenabled = false\nmode = \"sync\"\n",
    );
    assert!(one_disabled.is_ok(), "a disabled source is not a leader");
}
