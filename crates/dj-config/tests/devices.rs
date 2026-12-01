//! The registered controllers in the settings file: the spellings a file may hold, and what the writer writes.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dj_config::{Config, Device, DeviceFamily};

fn file_with_family(family: &str) -> String {
    format!(
        "[controller]\nenabled = true\n\n[[controller.devices]]\nname = \"s4mk3\"\nfamily = \"{family}\"\n         physical = \"\"\nprofile = \"default\"\nenabled = true\n"
    )
}

#[test]
fn the_service_spelling_of_a_family_is_read() {
    // `family = "s4mk3"` is what the window writes: the engine must read it, or it does not start at all.
    let config = Config::from_toml(&file_with_family("s4mk3")).expect("a file the service writes");
    assert_eq!(config.controller.devices[0].family, DeviceFamily::S4Mk3);
}

#[test]
fn the_older_spelling_of_a_family_is_still_read() {
    let config = Config::from_toml(&file_with_family("s4_mk3")).expect("a file from before 01.12");
    assert_eq!(config.controller.devices[0].family, DeviceFamily::S4Mk3);
}

#[test]
fn a_family_the_build_does_not_know_is_refused() {
    assert!(Config::from_toml(&file_with_family("s5mk3")).is_err());
}

#[test]
fn the_writer_lands_a_family_the_reader_accepts() {
    // The round trip that was broken: `device_add` wrote `name()` while the reader wanted the serde spelling.
    let folder = std::env::temp_dir().join(format!("dj-config-devices-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a scratch folder");
    let file = folder.join("config.toml");
    std::fs::write(&file, "[controller]\nenabled = true\n").expect("a settings file");
    dj_config::device_add(
        &file,
        &Device {
            name: "s4mk3".to_string(),
            family: DeviceFamily::S4Mk3,
            physical: None,
            profile: None,
            enabled: true,
        },
    )
    .expect("the device goes in");
    let text = std::fs::read_to_string(&file).expect("the written file");
    assert!(
        text.contains("family = \"s4mk3\""),
        "the writer spelled it {text}"
    );
    let config = Config::from_toml(&text).expect("the file the writer left");
    assert_eq!(config.controller.devices[0].family, DeviceFamily::S4Mk3);
    std::fs::remove_dir_all(&folder).ok();
}

#[test]
fn every_family_the_build_knows_round_trips_through_the_file() {
    // The bug was one family spelled two ways; this walks all of them, so the next one cannot hide.
    let folder = std::env::temp_dir().join(format!("dj-config-families-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a scratch folder");
    let file = folder.join("config.toml");
    std::fs::write(&file, "[controller]\nenabled = true\n").expect("a settings file");
    let families = [
        DeviceFamily::S4Mk3,
        DeviceFamily::Z1,
        DeviceFamily::F1,
        DeviceFamily::X1,
    ];
    for (index, family) in families.iter().enumerate() {
        dj_config::device_add(
            &file,
            &Device {
                name: format!("{}-{index}", family.name()),
                family: *family,
                physical: None,
                profile: None,
                enabled: true,
            },
        )
        .expect("the device goes in");
    }
    let text = std::fs::read_to_string(&file).expect("the written file");
    let config = Config::from_toml(&text).expect("the file the writer left");
    let read: Vec<DeviceFamily> = config
        .controller
        .devices
        .iter()
        .map(|device| device.family)
        .collect();
    assert_eq!(read, families, "the file reads back as {text}");
    std::fs::remove_dir_all(&folder).ok();
}
