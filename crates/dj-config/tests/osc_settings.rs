//! `[osc]` settings of the external bridge (D17).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dj-config-osc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir.join("settings.toml")
}

fn load(text: &str, name: &str) -> dj_config::Config {
    let path = scratch(name);
    std::fs::write(&path, text).expect("the file");
    dj_config::Config::load(&path).expect("the settings parse")
}

#[test]
fn osc_is_off_by_default_with_the_canonical_paths() {
    let config = dj_config::Config::default();
    assert!(!config.osc.enabled);
    assert_eq!(config.osc.delivery, dj_config::OscDelivery::Unicast);
    assert_eq!(config.osc.address, "127.0.0.1");
    assert_eq!(config.osc.port, 7700);
    assert_eq!(config.osc.rate_hz, 30);
    assert_eq!(config.osc.source, dj_config::OscSource::Master);
    assert_eq!(config.osc.bpm_source, dj_config::OscBpmSource::Master);
    assert_eq!(config.osc.paths.low, "/audio/low");
    assert_eq!(config.osc.paths.mid, "/audio/mid");
    assert_eq!(config.osc.paths.high, "/audio/high");
    assert_eq!(config.osc.paths.energy, "/audio/energy");
    assert_eq!(config.osc.paths.beat, "/audio/beat");
    assert_eq!(config.osc.paths.bpm, "/audio/bpm");
}

#[test]
fn osc_file_can_enable_broadcast_and_custom_paths() {
    let config = load(
        "[osc]\nenabled = true\ndelivery = \"broadcast\"\naddress = \"192.168.1.255\"\nport = 9000\nrate_hz = 60\nsource = \"pre_master\"\nbpm_source = \"loudest\"\n[osc.paths]\nlow = \"bass\"\nbeat = \"/show/pulse\"\n",
        "broadcast",
    );
    assert!(config.osc.enabled);
    assert_eq!(config.osc.delivery, dj_config::OscDelivery::Broadcast);
    assert_eq!(config.osc.address, "192.168.1.255");
    assert_eq!(config.osc.port, 9000);
    assert_eq!(config.osc.rate_hz, 60);
    assert_eq!(config.osc.source, dj_config::OscSource::PreMaster);
    assert_eq!(config.osc.bpm_source, dj_config::OscBpmSource::Loudest);
    assert_eq!(config.osc.paths.low, "bass");
    assert_eq!(config.osc.paths.beat, "/show/pulse");
    let clamped = config.osc.clamped();
    assert_eq!(clamped.paths.low, "/bass");
    assert_eq!(clamped.paths.beat, "/show/pulse");
}

#[test]
fn osc_rate_is_held_to_30_60_hz_and_bad_fields_fall_back() {
    let settings = dj_config::OscSettings {
        rate_hz: 5,
        port: 0,
        address: "  ".to_string(),
        ..dj_config::OscSettings::default()
    };
    let clamped = settings.clamped();
    assert_eq!(clamped.rate_hz, 30);
    assert_eq!(clamped.port, 7700);
    assert_eq!(clamped.address, "127.0.0.1");
    let fast = dj_config::OscSettings {
        rate_hz: 500,
        ..dj_config::OscSettings::default()
    };
    assert_eq!(fast.clamped().rate_hz, 60);
}

#[test]
fn a_typo_in_an_osc_field_is_refused() {
    let path = scratch("typo");
    std::fs::write(&path, "[osc]\nrate = 30\n").expect("the file");
    assert!(dj_config::Config::load(&path).is_err());
}
