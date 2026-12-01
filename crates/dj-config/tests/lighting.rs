//! The S4's colours: where they are written, where an older file keeps them, and the empty hotcue slot.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dj_config::{Config, ControllerLights, LightColour};

const DEVICES: &str =
    "[[controller.devices]]\nname = \"s4mk3\"\nfamily = \"s4mk3\"\nenabled = true\n";

#[test]
fn a_flat_colour_in_a_file_that_registers_devices_still_reaches_the_panel() {
    // The window wrote its colour rows at `[controller] lights` while the panel read `[controller.s4mk3.lights]`;
    // the flat values were dropped, so a colour the DJ chose did nothing (owner's report, 01.12).
    let text = format!(
        "[controller]\nenabled = true\n\n{DEVICES}\n[controller.lights]\nhotcue = \"off\"\nresting = \"off\"\n"
    );
    let config = Config::from_toml(&text).expect("a file with both a device list and flat colours");
    let lights = config.controller.s4mk3.expect("the S4 section").lights;
    assert_eq!(
        lights.hotcue,
        LightColour::Off,
        "the flat colour was dropped"
    );
    assert_eq!(lights.resting, LightColour::Off);
}

#[test]
fn the_section_beats_the_flat_place_when_a_file_holds_both() {
    let text = format!(
        "[controller]\nenabled = true\n\n{DEVICES}\n[controller.s4mk3.lights]\nhotcue = \"azalea\"\n\n\
         [controller.lights]\nhotcue = \"off\"\n"
    );
    let config = Config::from_toml(&text).expect("a file with both places");
    assert_eq!(
        config
            .controller
            .s4mk3
            .expect("the S4 section")
            .lights
            .hotcue,
        LightColour::Azalea
    );
}

#[test]
fn a_reading_falls_back_to_the_flat_place_and_prefers_the_section() {
    let folder = std::env::temp_dir().join(format!("dj-config-lighting-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a scratch folder");
    let file = folder.join("config.toml");
    std::fs::write(
        &file,
        "[controller]\nenabled = true\n\n[controller.lights]\nhotcue = \"off\"\n",
    )
    .expect("a file from before 01.12");
    assert_eq!(
        dj_config::get_value(&file, "controller.s4mk3.lights.hotcue").expect("a reading"),
        Some("\"off\"".to_string()),
        "the older place answers when the section is absent"
    );
    std::fs::write(
        &file,
        "[controller.s4mk3.lights]\nhotcue = \"azalea\"\n\n[controller.lights]\nhotcue = \"off\"\n",
    )
    .expect("a file with both places");
    assert_eq!(
        dj_config::get_value(&file, "controller.s4mk3.lights.hotcue").expect("a reading"),
        Some("\"azalea\"".to_string()),
        "the section wins"
    );
    std::fs::remove_dir_all(&folder).ok();
}

#[test]
fn an_empty_hotcue_slot_has_its_own_colour_and_starts_dark() {
    // The places between stored cues: `off` by default, so the panel says only what the record holds.
    assert_eq!(ControllerLights::default().hotcue_empty, LightColour::Off);
    let config = Config::from_toml("[controller.s4mk3.lights]\nhotcue_empty = \"lime\"\n")
        .expect("a colour");
    assert_eq!(
        config
            .controller
            .s4mk3
            .expect("the S4 section")
            .lights
            .hotcue_empty,
        LightColour::Lime
    );
}

#[test]
fn a_file_without_the_new_key_still_reads() {
    let config = Config::from_toml("[controller.s4mk3.lights]\nhotcue = \"azalea\"\n")
        .expect("an older file");
    let lights = config.controller.s4mk3.expect("the S4 section").lights;
    assert_eq!(lights.hotcue, LightColour::Azalea);
    assert_eq!(lights.hotcue_empty, LightColour::Off);
}
