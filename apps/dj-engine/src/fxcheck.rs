//! `--fx-fingerprints`: what every effect does to time and level, measured offline, with a fingerprint on disk.
//!
//! Not to be confused with `scripts/fx-check.sh`, which is about a deck's chosen unit surviving a restart. This one is
//! about the catalogue itself: forty kinds, their latency and their tail, kept in a file so a change that moves them has
//! to be recorded.
//!
//! The catalogue has forty kinds and one promise each that a DJ can be told about: an effect must be silent on silence,
//! it must let the deck through untouched when it is switched off, and it must not turn into a generator. Those three are
//! checked on every kind here, together with the two numbers the panel is meant to show — latency and tail — and the
//! numbers are kept in `fixtures/fx/fingerprints.json` so that a later change that moves them has to say so out loud
//! (`--update` rewrites the file; without it the check only reads).

use std::path::PathBuf;
use std::process::ExitCode;

use dj_domain::FxKind;

/// Where the fingerprints live, relative to the working directory of a run from the repository root.
const DEFAULT_BASELINE: &str = "fixtures/fx/fingerprints.json";

/// The numbers recorded in the fingerprints, as the catalogue needs them: kind, latency, tail.
///
/// Read from the same file the gate compares against, so the panel and the gate cannot disagree: a change of timing that
/// is not recorded here is a red gate, and a recorded change reaches the shell without anyone typing a number twice.
pub fn catalogue_numbers() -> &'static [(FxKind, u32, u32)] {
    static NUMBERS: std::sync::OnceLock<Vec<(FxKind, u32, u32)>> = std::sync::OnceLock::new();
    NUMBERS.get_or_init(|| {
        let Ok(parsed) = serde_json::from_str::<serde_json::Value>(include_str!(
            "../../../fixtures/fx/fingerprints.json"
        )) else {
            return Vec::new();
        };
        let Some(kinds) = parsed.get("kinds").and_then(|kinds| kinds.as_array()) else {
            return Vec::new();
        };
        kinds
            .iter()
            .filter_map(|entry| {
                let kind: FxKind = serde_json::from_value(entry.get("kind")?.clone()).ok()?;
                let latency = entry.get("latency")?.as_u64()? as u32;
                let tail = entry.get("tail")?.as_u64()? as u32;
                Some((kind, latency, tail))
            })
            .collect()
    })
}

fn json_for(report: &dj_mixer::FxReport, code: &str) -> serde_json::Value {
    serde_json::json!({
        "kind": report.kind,
        "code": code,
        "latency": report.latency,
        "tail": report.tail,
        "peak": (report.peak as f64 * 1.0e6).round() / 1.0e6,
        "silence_in_silence_out": report.silence_in_silence_out,
        "off_is_dry": report.off_is_dry,
        "finite": report.finite,
        "subnormals": report.subnormals,
        "realtime": (report.realtime as f64 * 10.0).round() / 10.0,
        "four_decks": (dj_mixer::four_deck_realtime(report.kind) as f64 * 10.0).round() / 10.0,
    })
}

fn read_baseline(path: &PathBuf) -> Result<Vec<serde_json::Value>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let parsed: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    parsed
        .get("kinds")
        .and_then(|kinds| kinds.as_array())
        .cloned()
        .ok_or_else(|| format!("{}: no \"kinds\" array", path.display()))
}

/// Answer `--fx-fingerprints`, or return `None` when the flag is not on the command line.
pub fn run(argv: &[String]) -> Option<ExitCode> {
    let at = argv.iter().position(|arg| arg == "--fx-fingerprints")?;
    let update = argv.iter().any(|arg| arg == "--update");
    let output = argv
        .get(at + 1)
        .filter(|next| !next.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| DEFAULT_BASELINE.to_string());
    let path = PathBuf::from(&output);

    let mut rows = Vec::new();
    let mut broken = Vec::new();
    for kind in FxKind::ALL {
        let report = dj_mixer::fx_report(kind);
        println!(
            "{:<12} {:<4} latency {:>5} frames ({:>6.1} ms)  tail {:>6} frames ({:>7.1} ms)  peak {:>7.4}  x{:>5.0} one deck, x{:>5.0} four  silence {}  off {}",
            format!("{kind:?}").to_lowercase(),
            kind.code(),
            report.latency,
            report.latency as f32 / 48.0,
            report.tail,
            report.tail as f32 / 48.0,
            report.peak,
            report.realtime,
            dj_mixer::four_deck_realtime(kind),
            if dj_mixer::generates_sound(kind) {
                "n/a (generator)"
            } else if report.silence_in_silence_out {
                "ok"
            } else {
                "BROKEN"
            },
            if report.off_is_dry { "ok" } else { "BROKEN" },
        );
        if (!report.silence_in_silence_out && !dj_mixer::generates_sound(kind))
            || !report.off_is_dry
        {
            broken.push(format!("{kind:?}"));
        }
        if !report.finite {
            broken.push(format!("{kind:?}: a sample is not finite"));
        }
        if report.subnormals > 0 {
            broken.push(format!("{kind:?}: {} subnormal samples", report.subnormals));
        }
        if report.realtime < 10.0 {
            broken.push(format!("{kind:?}: only {:.1}x real time", report.realtime));
        }
        rows.push(json_for(&report, kind.code()));
    }

    if update {
        let document = serde_json::json!({ "rate": 48_000, "kinds": rows });
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let text = serde_json::to_string_pretty(&document).unwrap_or_default();
        for line in &broken {
            println!("BROKEN: {line}");
        }
        match std::fs::write(&path, text + "\n") {
            Ok(()) => println!("fingerprints written to {}", path.display()),
            Err(error) => {
                eprintln!("cannot write {}: {error}", path.display());
                return Some(ExitCode::FAILURE);
            }
        }
        return Some(if broken.is_empty() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }

    match read_baseline(&path) {
        Ok(baseline) => {
            let mut drifted = Vec::new();
            for row in &rows {
                let kind = row
                    .get("kind")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                let Some(expected) = baseline
                    .iter()
                    .find(|entry| entry.get("kind").and_then(|value| value.as_str()) == Some(kind))
                else {
                    drifted.push(format!("{kind}: not in {}", path.display()));
                    continue;
                };
                for field in ["latency", "tail"] {
                    if row.get(field) != expected.get(field) {
                        drifted.push(format!(
                            "{kind}: {field} is {} against {} in the fingerprint",
                            row.get(field).cloned().unwrap_or_default(),
                            expected.get(field).cloned().unwrap_or_default()
                        ));
                    }
                }
                let now = row
                    .get("peak")
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
                let before = expected
                    .get("peak")
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
                if (now - before).abs() > before.abs().max(1.0e-6) * 0.05 {
                    drifted.push(format!(
                        "{kind}: peak is {now} against {before} in the fingerprint"
                    ));
                }
            }
            if drifted.is_empty() && broken.is_empty() {
                println!("OK: {} kinds match {}", rows.len(), path.display());
                Some(ExitCode::SUCCESS)
            } else {
                for line in drifted.iter().chain(broken.iter()) {
                    println!("DRIFT: {line}");
                }
                println!("run with --update once the change is understood");
                Some(ExitCode::FAILURE)
            }
        }
        Err(error) => {
            println!("no fingerprints ({error}); run with --update to record them");
            Some(if broken.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
    }
}
