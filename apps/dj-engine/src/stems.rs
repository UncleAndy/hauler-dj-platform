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

/// Encode the six stereo model stems and install them without replacing existing output.
pub fn write_flac_stems(track: &Path, stems: &[Vec<f32>; 6]) -> Result<PathBuf, String> {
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
    let staging = create_staging_directory(base)?;
    let mut staged_names = Vec::with_capacity(STEM_NAMES.len());
    for (name, samples) in STEM_NAMES.iter().zip(stems) {
        let encoded = match encode_flac_24(samples) {
            Ok(bytes) => bytes,
            Err(error) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(error);
            }
        };
        let path = staging.join(format!("{name}.flac"));
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            file.write_all(&encoded)?;
            file.sync_all()
        })();
        if let Err(error) = result {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("write staged stem {}: {error}", path.display()));
        }
        staged_names.push(format!("{name}.flac"));
    }
    if let Err(error) = fs::create_dir(&destination) {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!(
            "create stem directory {}: {error}",
            destination.display()
        ));
    }
    let mut installed = Vec::new();
    for name in &staged_names {
        let target = destination.join(name);
        if let Err(error) = fs::hard_link(staging.join(name), &target) {
            for path in installed {
                let _ = fs::remove_file(path);
            }
            let _ = fs::remove_dir(&destination);
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("install stem {}: {error}", target.display()));
        }
        installed.push(target);
    }
    File::open(&destination)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("sync stem directory {}: {error}", destination.display()))?;
    fs::remove_dir_all(&staging)
        .map_err(|error| format!("remove staging {}: {error}", staging.display()))?;
    Ok(destination)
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
    use super::{STEM_NAMES, track_stem_directory, write_flac_stems};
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
    fn writer_creates_six_24_bit_stereo_flacs_and_refuses_overwrite() {
        let root = temp_directory();
        let track = root.join("example.flac");
        let stems = test_stems();
        let output =
            write_flac_stems(&track, &stems).unwrap_or_else(|error| panic!("save stems: {error}"));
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
        assert!(write_flac_stems(&track, &stems).is_err());
        assert_eq!(
            fs::read(output.join("drums.flac")).unwrap_or_default(),
            original
        );
        fs::remove_dir_all(root).unwrap_or_else(|error| panic!("clean temp dir: {error}"));
    }
    #[test]
    fn invalid_stem_shapes_do_not_create_any_output() {
        let root = temp_directory();
        let track = root.join("example.flac");
        let mut stems = test_stems();
        stems[5].pop();
        assert!(write_flac_stems(&track, &stems).is_err());
        assert!(!root.join(".dj-stems").exists());
        fs::remove_dir_all(root).unwrap_or_else(|error| panic!("clean temp dir: {error}"));
    }
}
