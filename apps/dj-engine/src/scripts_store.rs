//! The script store: one JSON per script, on disk.
//!
//! A script is a small document — a trigger table — and the engine keeps one file per script in the
//! data directory, the same place the collection lives. The file is written atomically (temp file in
//! the same directory, then a rename), so a crash mid-write never leaves a half-written script, and
//! the start of the engine reads the whole directory back.

use std::io;
use std::path::{Path, PathBuf};

use dj_domain::Script;

/// The per-user directory the scripts live in.
///
/// `None` when the platform has no data dir: the store is then unavailable and the caller
/// degrades to an in-memory registry rather than crashing on startup.
#[must_use]
pub fn scripts_dir() -> Option<PathBuf> {
    dj_paths::data_dir().map(|base| base.join("hauler-dj").join("scripts"))
}

/// What the restore found, in file order.
#[derive(Debug)]
pub enum RestoreOutcome {
    /// The file parsed and validated: the script is loaded.
    Loaded { id: String, script: Script },
    /// The file could not be used. It is skipped, never deleted — the journal is not ours to tidy.
    Skipped { id: String, reason: String },
}

/// Write one script into the store, atomically.
///
/// The file name is the id, so a reload of the same id replaces the previous file; a script with a
/// safe id cannot escape the directory.
pub fn save(dir: &Path, id: &str, json: &str) -> io::Result<()> {
    if !is_safe_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("the script id {id:?} is not safe for a file name"),
        ));
    }
    std::fs::create_dir_all(dir)?;
    let target = dir.join(format!("{id}.json"));
    let tmp = dir.join(format!(".{id}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &target)?;
    Ok(())
}

/// Remove one script from the store. A missing file is not an error.
pub fn remove_file(dir: &Path, id: &str) -> io::Result<()> {
    if !is_safe_id(id) {
        return Ok(());
    }
    let target = dir.join(format!("{id}.json"));
    match std::fs::remove_file(&target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Read the whole store, newest-ish: the files in the directory, validated one by one.
///
/// A file that cannot be read, parsed or validated is reported as `Skipped` with the reason; the
/// caller logs it and carries on. The script id reported in `Loaded` is the one in the document,
/// not the file name — a stale name never wins over the content.
#[must_use]
pub fn restore_from(dir: &Path) -> Vec<RestoreOutcome> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut outcomes = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let stem = name.to_string_lossy().to_string();
        if !stem.ends_with(".json") {
            continue;
        }
        let Ok(json) = std::fs::read_to_string(&path) else {
            outcomes.push(RestoreOutcome::Skipped {
                id: stem,
                reason: "the file could not be read".to_string(),
            });
            continue;
        };
        match dj_automation::parse(&json) {
            Ok(script) => outcomes.push(RestoreOutcome::Loaded {
                id: script.id.clone(),
                script,
            }),
            Err(error) => outcomes.push(RestoreOutcome::Skipped {
                id: stem,
                reason: error.to_string(),
            }),
        }
    }
    outcomes
}

/// Read the store from the platform's data dir.
///
/// An absent data dir is an empty store, not an error.
#[must_use]
pub fn restore() -> Vec<RestoreOutcome> {
    match scripts_dir() {
        Some(dir) => restore_from(&dir),
        None => Vec::new(),
    }
}

/// An id is safe in a file name: short, simple, and never a relative path.
///
/// Shared with `dj-automation` through the same rule: the same id is either writable or refused.
fn is_safe_id(id: &str) -> bool {
    let length = id.chars().count();
    (1..=64).contains(&length)
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

#[cfg(test)]
// A failed expectation in a test is a failure message; the workspace forbids them in library code.
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("dj-scripts-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn an_id_is_safe_only_for_simple_names() {
        assert!(is_safe_id("intro-roll"));
        assert!(is_safe_id("a.b_c-1"));
        assert!(!is_safe_id(""));
        assert!(!is_safe_id(".hidden"));
        assert!(!is_safe_id("a/b"));
        assert!(!is_safe_id("a b"));
        assert!(!is_safe_id(&"x".repeat(65)));
    }

    #[test]
    fn a_round_trip_keeps_the_file_and_the_script() {
        let dir = temp_dir("round-trip");
        let json = r#"{"id":"intro-roll","name":"Intro","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;

        save(&dir, "intro-roll", json).expect("save");
        let outcomes = restore_from(&dir);
        assert_eq!(outcomes.len(), 1);
        match &outcomes[0] {
            RestoreOutcome::Loaded { script, .. } => {
                assert_eq!(script.id, "intro-roll");
                assert_eq!(script.name, "Intro");
            }
            RestoreOutcome::Skipped { reason, .. } => {
                panic!("expected a Loaded script: {reason}")
            }
        }

        remove_file(&dir, "intro-roll").expect("remove");
        assert!(restore_from(&dir).is_empty(), "the file must be gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_file_is_skipped_and_left_on_disk() {
        let dir = temp_dir("bad-file");
        let path = dir.join("junk.json");
        std::fs::write(&path, "not json at all").expect("write");
        let outcomes = restore_from(&dir);
        assert_eq!(outcomes.len(), 1);
        match &outcomes[0] {
            RestoreOutcome::Skipped { reason, .. } => assert!(!reason.is_empty()),
            RestoreOutcome::Loaded { .. } => panic!("a bad file must not load"),
        }
        assert!(path.exists(), "the skipped file is never deleted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_without_json_suffix_are_ignored() {
        let dir = temp_dir("suffix");
        std::fs::write(dir.join("notes.txt"), "junk").expect("write");
        assert!(restore_from(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
