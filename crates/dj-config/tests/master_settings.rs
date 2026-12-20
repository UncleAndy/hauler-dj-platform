//! The `[master]` section: defaults that keep the old sound, and numbers a file cannot stretch.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dj-config-master-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir.join("settings.toml")
}

fn load(text: &str, name: &str) -> Result<dj_config::Config, dj_config::ConfigError> {
    let path = scratch(name);
    std::fs::write(&path, text).expect("the file");
    dj_config::Config::load_or_default(Some(&path)).map(|(config, _)| config)
}

#[test]
fn the_master_defaults_are_the_current_mechanism() {
    let config = dj_config::Config::default();
    assert_eq!(config.master.limiter, dj_config::MasterLimiter::Peak);
    assert_eq!(config.master.boost_db, 0.0);
    assert_eq!(config.master.bands, 1);
    assert!(!config.master.true_peak);
    assert!(
        !config.master.output_mono,
        "stereo output remains the default"
    );
}

#[test]
fn a_file_can_ask_for_mono_output() {
    let config = load("[master]\noutput_mono = true\n", "mono").expect("the file parses");
    assert!(config.master.output_mono);
    assert!(config.master.clamped().output_mono);
}

#[test]
fn a_file_can_choose_the_maximizer() {
    let config = load(
        "[master]\nlimiter = \"adaptive\"\nboost_db = 6.0\nceiling_db = -0.5\ncharacter = 7.0\ntrue_peak = true\nbands = 3\n",
        "adaptive",
    )
    .expect("the file parses");
    assert_eq!(config.master.limiter, dj_config::MasterLimiter::Adaptive);
    assert_eq!(config.master.clamped().boost_db, 6.0);
    assert_eq!(config.master.clamped().bands, 3);
    assert!(config.master.clamped().true_peak);
}

#[test]
fn numbers_outside_the_design_are_clamped() {
    let config = load(
        "[master]\nlimiter = \"adaptive\"\nboost_db = 40.0\nceiling_db = -20.0\ncharacter = 99.0\nbands = 7\n",
        "clamped",
    )
    .expect("the file parses");
    let clamped = config.master.clamped();
    assert_eq!(clamped.boost_db, 12.0);
    assert_eq!(clamped.ceiling_db, -3.0);
    assert_eq!(clamped.character, 10.0);
    assert_eq!(
        clamped.bands, 1,
        "a band count the crossover does not have falls back to one"
    );
}

#[test]
fn an_unknown_limiter_is_an_error_not_a_silent_default() {
    let result = load("[master]\nlimiter = \"ozone\"\n", "unknown");
    assert!(result.is_err(), "a typo must not look like a setting");
}
