//! MIDI clock settings: defaults, the parsed modes, clamping and a round trip (DJP-SYNC-006).

use dj_config::{Config, MidiClockMode};

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

#[test]
fn the_midi_clock_is_off_by_default_and_holds_no_port() {
    let config = Config::default();
    assert!(!config.midi_clock.enabled);
    assert_eq!(config.midi_clock.mode, MidiClockMode::Off);
    assert!(config.midi_clock.output_port.is_empty());
    assert!(config.midi_clock.input_port.is_empty());
    assert!(!config.midi_clock.input_clock_only);
    assert_eq!(config.midi_clock.offset_ms, 0.0);
}

#[test]
fn the_section_reads_every_field_with_snake_case_mode_names() {
    let config = ok(
        Config::from_toml(
            "[midi_clock]\nenabled = true\nmode = \"slave\"\noutput_port = \" Steinberg UR22C MIDI 1 \"\ninput_port = \"Steinberg\"\ninput_clock_only = true\noffset_ms = 12.5\n",
        ),
        "a valid section",
    );
    assert!(config.midi_clock.enabled);
    assert_eq!(config.midi_clock.mode, MidiClockMode::Slave);
    assert_eq!(config.midi_clock.input_port, "Steinberg");
    assert!(config.midi_clock.input_clock_only);
    // The stored string is trimmed only when the engine takes it, so a hand-edited space is readable.
    assert_eq!(config.midi_clock.output_port, " Steinberg UR22C MIDI 1 ");
    let clamped = config.midi_clock.clamped();
    assert_eq!(clamped.output_port, "Steinberg UR22C MIDI 1");
    assert_eq!(clamped.offset_ms, 12.5);
    let round = ok(toml::to_string(&config), "the config writes");
    assert!(round.contains("mode = \"slave\""), "{round}");
    assert!(round.contains("input_clock_only = true"), "{round}");
}

#[test]
fn an_unknown_mode_is_an_error_not_a_guess() {
    assert!(Config::from_toml("[midi_clock]\nmode = \"leader\"\n").is_err());
}

#[test]
fn the_offset_stays_inside_its_band_and_a_nan_becomes_zero() {
    let low = ok(
        Config::from_toml("[midi_clock]\noffset_ms = -500.0\n"),
        "parse",
    )
    .midi_clock
    .clamped();
    assert_eq!(low.offset_ms, -100.0);
    let high = ok(
        Config::from_toml("[midi_clock]\noffset_ms = 500.0\n"),
        "parse",
    )
    .midi_clock
    .clamped();
    assert_eq!(high.offset_ms, 100.0);
    let nan = ok(
        Config::from_toml("[midi_clock]\noffset_ms = nan\n"),
        "TOML reads nan",
    )
    .midi_clock
    .clamped();
    assert_eq!(nan.offset_ms, 0.0);
}
