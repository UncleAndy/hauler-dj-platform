//! The recorder: the header it writes, the samples it keeps, and the frames it drops when the writer
//! cannot keep up.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::cast_precision_loss)]

use dj_recording::Recorder;
use dj_recording::clock::{civil_from_days, file_stem};
use dj_recording::wav::Wav;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("dj-rec-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("a scratch folder");
    path
}

/// The fields of a WAV header a reader actually needs.
struct Header {
    rate: u32,
    channels: u16,
    bits: u16,
    data_bytes: u32,
}

fn read_header(path: &Path) -> Header {
    let bytes = std::fs::read(path).expect("the written file");
    assert_eq!(&bytes[0..4], b"RIFF", "not a RIFF file");
    assert_eq!(&bytes[8..12], b"WAVE", "not a WAVE file");
    assert_eq!(&bytes[12..16], b"fmt ", "no fmt chunk");
    let channels = u16::from_le_bytes([bytes[22], bytes[23]]);
    let rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    let bits = u16::from_le_bytes([bytes[34], bytes[35]]);
    assert_eq!(&bytes[36..40], b"data", "no data chunk");
    let data_bytes = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]);
    Header {
        rate,
        channels,
        bits,
        data_bytes,
    }
}

#[test]
fn a_date_follows_the_calendar() {
    // 2026-11-30 21:55:00 UTC, the day this was written.
    let seconds = 1796075700i64;
    assert_eq!(file_stem(seconds), "rec-20261130-215500");
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(20788), (2026, 12, 1));
    assert_eq!(civil_from_days(11016), (2000, 2, 29));
}

#[test]
fn the_file_carries_the_header_the_settings_asked_for() {
    for bits in [16u8, 24, 32] {
        let folder = scratch(&format!("header-{bits}"));
        let path = folder.join("one.wav");
        let mut file = Wav::create(&path, 44_100, bits).expect("a file");
        let block: Vec<f32> = (0..2_000).map(|index| (index % 7) as f32 / 16.0).collect();
        file.write(&block, 1_000).expect("the block");
        let frames = file.frames();
        file.finish().expect("a closed file");
        assert_eq!(frames, 1_000);
        let header = read_header(&path);
        assert_eq!(header.rate, 44_100);
        assert_eq!(header.channels, 2);
        assert_eq!(header.bits, u16::from(bits));
        assert_eq!(
            header.data_bytes as usize,
            1_000 * 2 * (bits as usize / 8),
            "{bits}-bit data length"
        );
        std::fs::remove_dir_all(&folder).ok();
    }
}

#[test]
fn nothing_is_written_while_the_recording_is_off() {
    let folder = scratch("off");
    let recorder = Recorder::start(&folder, 24, 48_000).expect("a recorder");
    let block = vec![0.25f32; 512];
    recorder.push(&block, 256);
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(recorder.frames(), 0);
    assert!(recorder.path().is_none(), "a file was opened while off");
    assert!(
        std::fs::read_dir(&folder)
            .expect("the folder")
            .next()
            .is_none()
    );
    recorder.shutdown();
    std::fs::remove_dir_all(&folder).ok();
}

#[test]
fn a_switched_on_recording_opens_a_file_and_keeps_the_sound() {
    let folder = scratch("session");
    let recorder = Recorder::start(&folder, 24, 48_000).expect("a recorder");
    recorder.set_recording(true);
    // A second of a known tone, in blocks, as the callback would hand it over.
    let block_frames = 192;
    let blocks = 48_000 / block_frames;
    for _ in 0..blocks {
        let mut block = Vec::with_capacity(block_frames * 2);
        for _ in 0..block_frames {
            block.push(0.5);
            block.push(-0.5);
        }
        recorder.push(&block, block_frames);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while recorder.frames() < 48_000 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    recorder.set_recording(false);
    std::thread::sleep(Duration::from_millis(60));
    let path = recorder.path().expect("a file that was opened");
    let error = recorder.error();
    assert!(error.is_none(), "the writer complained: {error:?}");
    recorder.shutdown();

    let header = read_header(&path);
    assert_eq!(header.rate, 48_000);
    assert_eq!(header.data_bytes, 48_000 * 2 * 3);
    let bytes = std::fs::read(&path).expect("the file");
    // The first frame is +0.5 and −0.5 at 24 bits: 0x400000 and 0xC00000.
    assert_eq!(&bytes[44..47], &[0x00, 0x00, 0x40]);
    assert_eq!(&bytes[47..50], &[0x00, 0x00, 0xC0]);
    assert_eq!(recorder.overruns(), 0, "the writer fell behind");
    std::fs::remove_dir_all(&folder).ok();
}

#[test]
fn a_second_switch_on_writes_a_second_file() {
    let folder = scratch("two");
    let recorder = Recorder::start(&folder, 16, 48_000).expect("a recorder");
    let block = vec![0.1f32; 1_024];
    for _ in 0..2 {
        recorder.set_recording(true);
        for _ in 0..8 {
            recorder.push(&block, 512);
        }
        std::thread::sleep(Duration::from_millis(40));
        recorder.set_recording(false);
        std::thread::sleep(Duration::from_millis(40));
    }
    recorder.shutdown();
    let files = std::fs::read_dir(&folder)
        .expect("the folder")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "wav"))
        .count();
    assert_eq!(files, 2, "two runs did not leave two files");
    std::fs::remove_dir_all(&folder).ok();
}

#[test]
fn a_reconfigured_recorder_writes_the_next_file_in_the_new_folder_and_depth() {
    let first = scratch("first-folder");
    let second = scratch("second-folder");
    let recorder = Recorder::start(&first, 24, 48_000).expect("a recorder");
    let block = vec![0.25f32; 2_048];
    let record_once = |folder: &Path| -> PathBuf {
        recorder.set_recording(true);
        for _ in 0..16 {
            recorder.push(&block, 1_024);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(path) = recorder.path()
                && path.starts_with(folder)
                && std::fs::metadata(&path).is_ok()
            {
                break;
            }
            if Instant::now() >= deadline {
                panic!("the recorder never opened a file in {folder:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        recorder.set_recording(false);
        std::thread::sleep(Duration::from_millis(80));
        recorder.path().expect("the finished file")
    };
    let one = record_once(&first);
    assert!(one.starts_with(&first), "the first file went to {:?}", one);
    recorder.set_config(&second, 16).expect("the new target");
    assert_eq!(recorder.bit_depth(), 16);
    let two = record_once(&second);
    assert!(
        two.starts_with(&second),
        "the second file went to {:?}",
        two
    );
    recorder.shutdown();
    assert_eq!(read_header(&one).bits, 24);
    assert_eq!(read_header(&two).bits, 16);
    std::fs::remove_dir_all(&first).ok();
    std::fs::remove_dir_all(&second).ok();
}

#[test]
fn a_shut_down_recorder_stays_shut() {
    // The writer is a thread, and a shutdown that happens before the run leaves it dead: the engine logged
    // "recording started" and no file ever appeared (owner's report, 30.11). A recorders that has been shut
    // down must not pretend to record afterwards, so the failure is a missing file and not a silent lie.
    let folder = scratch("shut");
    let recorder = Recorder::start(&folder, 24, 48_000).expect("a recorder");
    recorder.shutdown();
    recorder.set_recording(true);
    recorder.push(&vec![0.5f32; 1_024], 512);
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(recorder.frames(), 0);
    let files = std::fs::read_dir(&folder).expect("the folder").count();
    assert_eq!(files, 0, "a shut-down recorder opened a file");
    std::fs::remove_dir_all(&folder).ok();
}
