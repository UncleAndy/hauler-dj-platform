//! Persist separated stems beside a track, without replacing earlier output.
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
pub const STEM_NAMES: [&str; 6] = ["drums", "bass", "other", "vocals", "guitar", "piano"];
const SAMPLE_BITS: usize = 24;
const SAMPLE_RATE: usize = 44_100;
const CHANNELS: usize = 2;

/// The per-track stem directory, beside the source file.
pub fn track_stem_directory(track: &Path) -> Option<PathBuf> {
    let parent = track.parent()?;
    let name = track.file_stem()?;
    if track
        .as_os_str()
        .as_encoded_bytes()
        .last()
        .is_some_and(|byte| *byte == b'/' || *byte == b'\\')
        || name.is_empty()
        || name == "."
        || name == ".."
    {
        return None;
    }
    Some(parent.join(".dj-stems").join(name))
}

/// Existing playback sidecars in Vocal, Drum, Bass, Other UI order.
pub fn playback_stem_paths(track: &Path) -> [Option<PathBuf>; 4] {
    let Some(directory) = track_stem_directory(track) else {
        return std::array::from_fn(|_| None);
    };
    ["vocals.flac", "drums.flac", "bass.flac", "other.flac"].map(|name| {
        let path = directory.join(name);
        std::fs::symlink_metadata(&path)
            .ok()
            .filter(|metadata| metadata.file_type().is_file())
            .map(|_| path)
    })
}

/// Balance below this share is treated as a model-empty stem and is not encoded.
pub const STEM_BALANCE_THRESHOLD: f32 = 0.0001;

/// Encode the audible stereo model stems and install them without replacing existing output.
///
/// Missing files are filled on a retry. Existing files are never replaced, even if a later model
/// result would classify that stem below the threshold.
pub fn write_flac_stems(
    track: &Path,
    stems: &[Vec<f32>; 6],
    stem_balance: &[f32; 6],
) -> Result<PathBuf, String> {
    let destination = track_stem_directory(track)
        .ok_or_else(|| format!("not a track file path: {}", track.display()))?;
    let samples_len = stems[0].len();
    if samples_len == 0
        || !samples_len.is_multiple_of(CHANNELS)
        || stems.iter().any(|samples| samples.len() != samples_len)
    {
        return Err(
            "stems must contain six equally sized, non-empty interleaved stereo signals"
                .to_string(),
        );
    }
    if stem_balance
        .iter()
        .any(|share| !share.is_finite() || *share < 0.0)
    {
        return Err("stem balances must be finite and non-negative".to_string());
    }

    let base = destination
        .parent()
        .ok_or_else(|| "stem directory has no parent".to_string())?;
    match fs::symlink_metadata(base) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(format!(
                "stem catalog is not a real directory: {}",
                base.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(base).map_err(|error| format!("create {}: {error}", base.display()))?
        }
        Err(error) => return Err(format!("inspect {}: {error}", base.display())),
    }
    match fs::symlink_metadata(&destination) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(format!(
                "stem destination is not a real directory: {}",
                destination.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&destination)
                .map_err(|error| format!("create {}: {error}", destination.display()))?;
        }
        Err(error) => return Err(format!("inspect {}: {error}", destination.display())),
    }

    let mut staged = Vec::new();
    let mut staging: Option<StagingDirectory> = None;
    for (index, (name, samples)) in STEM_NAMES.iter().zip(stems).enumerate() {
        let target = destination.join(format!("{name}.flac"));
        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                return Err(format!(
                    "stem output is not a regular file: {}",
                    target.display()
                ));
            }
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("inspect {}: {error}", target.display())),
        }
        if stem_balance[index] < STEM_BALANCE_THRESHOLD {
            continue;
        }
        let stage_dir = match &staging {
            Some(staging) => staging.0.clone(),
            None => {
                let path = create_staging_directory(base)?;
                staging = Some(StagingDirectory(path.clone()));
                path
            }
        };
        let encoded = encode_flac_24(samples)?;
        let staged_path = stage_dir.join(format!("{name}.flac"));
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&staged_path)?;
            file.write_all(&encoded)?;
            file.sync_all()
        })();
        result.map_err(|error| format!("write staged stem {}: {error}", staged_path.display()))?;
        staged.push((staged_path, target));
    }

    for (staged_path, target) in &staged {
        if let Err(error) = fs::hard_link(staged_path, target) {
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(format!("install stem {}: {error}", target.display()));
            }
            let metadata = fs::symlink_metadata(target)
                .map_err(|error| format!("inspect {}: {error}", target.display()))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(format!(
                    "stem output is not a regular file: {}",
                    target.display()
                ));
            }
        }
    }
    if let Some(staging) = staging {
        fs::remove_dir_all(&staging.0)
            .map_err(|error| format!("remove staging {}: {error}", staging.0.display()))?;
    }

    let track_name = track
        .file_stem()
        .ok_or_else(|| format!("track has no filename: {}", track.display()))?
        .to_string_lossy();
    let manifest_path = base.join(format!("{track_name}.json"));
    let manifest = serde_json::json!({
        "version": 1,
        "track": track_name,
        "threshold": 0.0001_f64,
        "stems": STEM_NAMES.iter().enumerate().map(|(index, name)| {
            let file = format!("{name}.flac");
            let present = destination.join(&file).is_file();
            serde_json::json!({
                "name": name,
                "stem_balance": stem_balance[index],
                "present": present,
                "file": if present { Some(file) } else { None },
            })
        }).collect::<Vec<_>>(),
    });
    write_manifest(base, &manifest_path, &manifest)?;
    File::open(base)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("sync stem catalog {}: {error}", base.display()))?;
    Ok(destination)
}

fn write_manifest(
    destination: &Path,
    manifest_path: &Path,
    manifest: &serde_json::Value,
) -> Result<(), String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("system clock: {error}"))?
        .as_nanos();
    let temporary = destination.join(format!(".manifest-{}-{nonce}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(manifest)
        .map_err(|error| format!("serialize stem manifest: {error}"))?;
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        match fs::rename(&temporary, manifest_path) {
            Ok(()) => Ok(()),
            Err(error) if manifest_path.exists() => {
                let metadata = fs::symlink_metadata(manifest_path)?;
                if metadata.file_type().is_symlink() || !metadata.is_file() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "stem manifest is not a regular file",
                    ));
                }
                fs::remove_file(manifest_path)?;
                fs::rename(&temporary, manifest_path).map_err(|_| error)
            }
            Err(error) => Err(error),
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|error| format!("write stem manifest {}: {error}", manifest_path.display()))
}

struct StagingDirectory(PathBuf);

impl Drop for StagingDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn create_staging_directory(base: &Path) -> Result<PathBuf, String> {
    for attempt in 0..32_u32 {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("system clock: {error}"))?
            .as_nanos();
        let candidate = base.join(format!(".staging-{}-{nonce}-{attempt}", std::process::id()));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "create staging directory {}: {error}",
                    candidate.display()
                ));
            }
        }
    }
    Err("could not allocate a unique stem staging directory".to_string())
}

fn encode_flac_24(samples: &[f32]) -> Result<Vec<u8>, String> {
    if !samples.len().is_multiple_of(CHANNELS) {
        return Err("stereo PCM has an incomplete frame".to_string());
    }
    let quantized: Vec<i32> = samples
        .iter()
        .map(|sample| {
            let value = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            if value <= -1.0 {
                -(1 << 23)
            } else {
                (value * (1 << 23) as f32)
                    .round()
                    .clamp(-((1 << 23) as f32), ((1 << 23) - 1) as f32) as i32
            }
        })
        .collect();
    let source =
        flacenc::source::MemSource::from_samples(&quantized, CHANNELS, SAMPLE_BITS, SAMPLE_RATE);
    let mut encoder = flacenc::config::Encoder::default();
    encoder.block_size = 4096;
    encoder.subframe_coding.fixed.order_sel = flacenc::config::OrderSel::BitCount;
    encoder.subframe_coding.qlpc.lpc_order = 24;
    encoder.subframe_coding.qlpc.quant_precision = 15;
    encoder.subframe_coding.prc.max_parameter = 14;
    let block_size = encoder.block_size;
    let config = flacenc::error::Verify::into_verified(encoder)
        .map_err(|(_, error)| format!("invalid FLAC encoder configuration: {error}"))?;
    let stream = flacenc::encode_with_fixed_block_size(&config, source, block_size)
        .map_err(|error| format!("encode FLAC stem: {error}"))?;
    let mut sink = flacenc::bitsink::MemSink::<u8>::new();
    flacenc::component::BitRepr::write(&stream, &mut sink)
        .map_err(|error| format!("serialize FLAC stem: {error}"))?;
    Ok(sink.into_inner())
}

#[cfg(test)]
mod tests {
    use super::{STEM_NAMES, encode_flac_24, track_stem_directory, write_flac_stems};
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};
    fn temp_directory() -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("dj-stems-test-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).unwrap_or_else(|error| panic!("create temp dir: {error}"));
        path
    }
    fn test_stems() -> [Vec<f32>; 6] {
        std::array::from_fn(|stem| {
            (0..4096)
                .map(|index| ((index as f32 * 0.03125).sin() * 0.6) + stem as f32 * 0.01)
                .collect()
        })
    }
    #[test]
    fn stem_directory_is_named_from_the_track_filename() {
        let track = Path::new("/collection/Artist - Song.flac");
        assert_eq!(
            track_stem_directory(track).as_deref(),
            Some(Path::new("/collection/.dj-stems/Artist - Song"))
        );
    }
    #[test]
    fn a_track_without_a_safe_filename_has_no_stem_directory() {
        assert!(track_stem_directory(Path::new("/collection/..")).is_none());
        assert!(track_stem_directory(Path::new("/collection/")).is_none());
    }
    #[test]
    fn partial_last_block_is_excluded_from_minimum_and_symphonia_opens() {
        let samples: Vec<f32> = (0..5_000)
            .flat_map(|frame| {
                let phase = frame as f32 * 0.01;
                [phase.sin() * 0.4, phase.cos() * 0.3]
            })
            .collect();
        let bytes = encode_flac_24(&samples).unwrap_or_else(|error| panic!("encode FLAC: {error}"));
        let minimum = u16::from_be_bytes([bytes[8], bytes[9]]);
        let maximum = u16::from_be_bytes([bytes[10], bytes[11]]);
        assert_eq!(minimum, 4096);
        assert_eq!(maximum, 4096);

        let root = temp_directory();
        let path = root.join("partial-final-block.flac");
        fs::write(&path, bytes).unwrap_or_else(|error| panic!("write FLAC: {error}"));
        let mut decoder = dj_codec::StreamDecoder::open(&path)
            .unwrap_or_else(|error| panic!("open FLAC with Symphonia: {error}"));
        let mut decoded = [0.0f32; 512];
        let frames = decoder
            .read_frames(&mut decoded)
            .unwrap_or_else(|error| panic!("decode FLAC: {error}"));
        assert_eq!(frames, 256);
        drop(decoder);
        fs::remove_dir_all(root).unwrap_or_else(|error| panic!("clean temp dir: {error}"));
    }
    #[test]
    fn writer_creates_six_24_bit_stereo_flacs_and_preserves_existing_files_on_retry() {
        let root = temp_directory();
        let track = root.join("example.flac");
        let stems = test_stems();
        let output = write_flac_stems(&track, &stems, &[1.0; 6])
            .unwrap_or_else(|error| panic!("save stems: {error}"));
        assert_eq!(output, root.join(".dj-stems/example"));
        for name in STEM_NAMES {
            let bytes = fs::read(output.join(format!("{name}.flac")))
                .unwrap_or_else(|error| panic!("read FLAC: {error}"));
            assert!(bytes.starts_with(b"fLaC"));
            let packed = u64::from_be_bytes(
                bytes[18..26]
                    .try_into()
                    .unwrap_or_else(|_| panic!("STREAMINFO")),
            );
            assert_eq!(((packed >> 36) & 0x1f) + 1, 24);
            assert_eq!(((packed >> 41) & 0x7) + 1, 2);
            assert_eq!((packed >> 44) & 0xfffff, 44_100);
        }
        let original = fs::read(output.join("drums.flac"))
            .unwrap_or_else(|error| panic!("read saved stem: {error}"));
        fs::remove_file(output.join("bass.flac"))
            .unwrap_or_else(|error| panic!("remove stem for retry: {error}"));
        write_flac_stems(&track, &stems, &[1.0; 6])
            .unwrap_or_else(|error| panic!("retry stem creation: {error}"));
        assert_eq!(
            fs::read(output.join("drums.flac")).unwrap_or_default(),
            original
        );
        assert!(output.join("bass.flac").is_file());
        fs::remove_dir_all(root).unwrap_or_else(|error| panic!("clean temp dir: {error}"));
    }
    #[test]
    fn stems_below_the_balance_threshold_are_omitted_and_manifest_records_every_stem() {
        let root = temp_directory();
        let track = root.join("example.flac");
        let stems = test_stems();
        let balances = [0.3, 0.2, 0.2, 0.2, 0.0001, 0.00009999];
        let output = write_flac_stems(&track, &stems, &balances)
            .unwrap_or_else(|error| panic!("save stems: {error}"));

        for name in ["drums", "bass", "other", "vocals", "guitar"] {
            assert!(output.join(format!("{name}.flac")).is_file(), "{name}");
        }
        assert!(!output.join("piano.flac").exists());
        let manifest: serde_json::Value = serde_json::from_slice(
            &fs::read(root.join(".dj-stems/example.json"))
                .unwrap_or_else(|error| panic!("read manifest: {error}")),
        )
        .unwrap_or_else(|error| panic!("parse manifest: {error}"));
        assert!(!output.join("example.json").exists());
        assert_eq!(manifest["threshold"], 0.0001);
        assert_eq!(manifest["stems"][4]["name"], "guitar");
        assert_eq!(manifest["stems"][4]["present"], true);
        assert_eq!(manifest["stems"][5]["name"], "piano");
        assert_eq!(manifest["stems"][5]["stem_balance"], balances[5]);
        assert_eq!(manifest["stems"][5]["present"], false);
        fs::remove_dir_all(root).unwrap_or_else(|error| panic!("clean temp dir: {error}"));
    }

    #[test]
    fn invalid_stem_shapes_do_not_create_any_output() {
        let root = temp_directory();
        let track = root.join("example.flac");
        let mut stems = test_stems();
        stems[5].pop();
        assert!(write_flac_stems(&track, &stems, &[1.0; 6]).is_err());
        assert!(!root.join(".dj-stems").exists());
        fs::remove_dir_all(root).unwrap_or_else(|error| panic!("clean temp dir: {error}"));
    }
}
