//! One process answers every value of the file: the shell reads a whole page from this table.
//!
//! No `expect` anywhere: the workspace denies it even in tests, and a helper that panics with the
//! reason reads no worse than the call it replaces.

use std::collections::BTreeMap;
use std::path::PathBuf;

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dj-config-dump-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir.join("settings.toml")
}

const SAMPLE: &str = concat!(
    "# A comment is not a value.\n",
    "[audio]\n",
    "device = \"hw:CARD=U192\"\n",
    "master = [0, 1]\n",
    "block_frames = 256\n",
    "enabled = true\n",
    "\n",
    "[controller.s4mk3.lights]\n",
    "hotcue = \"green\"\n",
    "\n",
    "[[controller.devices]]\n",
    "name = \"s4mk3\"\n",
    "family = \"s4mk3\"\n",
);

#[test]
fn nested_tables_become_dotted_keys_and_keep_their_toml_text() {
    let path = scratch("nested");
    ok(std::fs::write(&path, SAMPLE), "the file");
    let values = ok(dj_config::dump_values(&path), "the dump");
    let map: BTreeMap<String, String> = values.into_iter().collect();
    assert_eq!(
        map.get("audio.device").map(String::as_str),
        Some("\"hw:CARD=U192\"")
    );
    assert_eq!(map.get("audio.master").map(String::as_str), Some("[0, 1]"));
    assert_eq!(
        map.get("audio.block_frames").map(String::as_str),
        Some("256")
    );
    assert_eq!(map.get("audio.enabled").map(String::as_str), Some("true"));
    assert_eq!(
        map.get("controller.s4mk3.lights.hotcue")
            .map(String::as_str),
        Some("\"green\"")
    );
    assert!(
        !map.keys().any(|key| key.starts_with("controller.devices")),
        "an array of tables has no dotted value: {map:?}"
    );
    assert_eq!(map.len(), 5, "{map:?}");
}

#[test]
fn every_dumped_key_reads_back_what_get_value_answers() {
    let path = scratch("parity");
    ok(std::fs::write(&path, SAMPLE), "the file");
    let values = ok(dj_config::dump_values(&path), "the dump");
    assert!(!values.is_empty());
    for (key, value) in values {
        let single = ok(dj_config::get_value(&path, &key), "the single read");
        assert_eq!(
            single.as_deref(),
            Some(value.as_str()),
            "the dump and the single-key command disagree about {key}"
        );
    }
}

#[test]
fn a_missing_file_is_an_empty_table_not_an_error() {
    let path = scratch("missing");
    let values = ok(dj_config::dump_values(&path), "the dump");
    assert!(values.is_empty());
}
