//! The recording section of the settings file: what the window writes, and what the engine accepts.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dj_config::Config;

fn parsed(text: &str) -> Result<Config, String> {
    Config::from_toml(text).map_err(|error| error.to_string())
}

#[test]
fn a_depth_written_as_text_is_the_number_it_names() {
    // The window wrote `bit_depth = "16"` and the engine refused to start (owner's report, 01.12).
    let config = parsed(
        r#"
[record]
directory = "/tmp/records"
bit_depth = "16"
sample_rate = "48000"
"#,
    )
    .expect("a file the engine must read");
    assert_eq!(config.record.bit_depth, 16);
    assert_eq!(config.record.sample_rate, 48_000);
    assert_eq!(config.record.directory, "/tmp/records");
}

#[test]
fn a_depth_written_as_a_number_is_still_a_number() {
    let config = parsed(
        r#"
[record]
bit_depth = 24
sample_rate = 44100
"#,
    )
    .expect("a file the window writes today");
    assert_eq!(config.record.bit_depth, 24);
    assert_eq!(config.record.sample_rate, 44_100);
}

#[test]
fn a_depth_that_is_not_a_number_is_refused_aloud() {
    let broken = parsed(
        r#"
[record]
bit_depth = "sixteen"
"#,
    );
    assert!(
        broken.is_err(),
        "a depth that is not a number was taken as one"
    );
}
