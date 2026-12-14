//! The prefetch boundary: what the audio thread may and may not pay for (A02, ADR-0008).

mod common;

use std::time::Duration;

use dj_codec::{PrefetchConfig, Prefetcher, SeekOutcome, StreamDecoder};

use common::{fixture, peak, temp_path, write_wav};

#[test]
fn the_window_delivers_the_same_samples_as_the_decoder() {
    let path = temp_path("compare.wav");
    let frames = write_wav(&path, 44_100, 1.0, 0);

    let mut decoder = StreamDecoder::open(&path).unwrap_or_else(|err| panic!("open: {err}"));
    let mut reference = vec![0.0f32; frames as usize * 2];
    let read = decoder
        .read_frames(&mut reference)
        .unwrap_or_else(|err| panic!("read: {err}"));
    reference.truncate(read * 2);

    let mut prefetcher = Prefetcher::open(
        &path,
        PrefetchConfig {
            window_frames: 8_192,
            block_frames: 1_024,
        },
    )
    .unwrap_or_else(|err| panic!("open prefetch: {err}"));
    let ready = prefetcher
        .wait_ready(4_096, Duration::from_secs(5))
        .unwrap_or_else(|err| panic!("ready: {err}"));
    assert!(
        ready >= 4_096,
        "the window should hold several blocks, got {ready}"
    );

    let mut out = vec![0.0f32; 4_096 * 2];
    let read = prefetcher.read_frames(&mut out);
    assert_eq!(read, 4_096);
    for index in 0..read * 2 {
        let diff = (out[index] - reference[index]).abs();
        assert!(diff < 1e-6, "sample {index} differs by {diff}");
    }

    let more = prefetcher.read_frames(&mut out);
    assert!(more > 0);
}

#[test]
fn a_seek_inside_the_window_never_calls_the_decoder() {
    let path = temp_path("inside.wav");
    write_wav(&path, 44_100, 1.0, 0);

    let window = 16_384;
    let mut prefetcher = Prefetcher::open(
        &path,
        PrefetchConfig {
            window_frames: window,
            block_frames: 1_024,
        },
    )
    .unwrap_or_else(|err| panic!("open: {err}"));
    // A full window means the producer has no free space: any decode after this point would be
    // caused by the seek itself, which is exactly what must not happen.
    let filled = prefetcher
        .wait_ready(window, Duration::from_secs(5))
        .unwrap_or_else(|err| panic!("ready: {err}"));
    assert_eq!(filled, window, "the window must be completely full");

    let before = prefetcher.stats();
    match prefetcher.seek(1_024) {
        Ok(SeekOutcome::InsideWindow) => {}
        other => panic!("a seek inside the window must not refill: {other:?}"),
    }
    let after_seek = prefetcher.stats();
    assert_eq!(
        after_seek.decoder_calls, before.decoder_calls,
        "the seek alone must not run the decoder"
    );
    assert_eq!(
        after_seek.seeks, before.seeks,
        "no producer seek should be issued"
    );

    let mut out = vec![0.0f32; 1_024 * 2];
    let read = prefetcher.read_frames(&mut out);
    assert_eq!(read, 1_024);
    let after_read = prefetcher.stats();
    assert!(
        after_read
            .decoder_calls
            .saturating_sub(before.decoder_calls)
            <= 1,
        "reading 1024 frames may trigger at most one refill block, got {}",
        after_read.decoder_calls - before.decoder_calls
    );
    assert_eq!(after_read.seeks, before.seeks);
}

#[test]
fn a_seek_outside_the_window_refills_from_the_new_position() {
    let path = temp_path("outside.wav");
    write_wav(&path, 44_100, 1.0, 0);

    let mut prefetcher = Prefetcher::open(
        &path,
        PrefetchConfig {
            window_frames: 8_192,
            block_frames: 1_024,
        },
    )
    .unwrap_or_else(|err| panic!("open: {err}"));
    prefetcher
        .wait_ready(4_096, Duration::from_secs(5))
        .unwrap_or_else(|err| panic!("ready: {err}"));

    let outcome = prefetcher
        .seek(38_000)
        .unwrap_or_else(|err| panic!("seek: {err}"));
    assert!(
        matches!(outcome, SeekOutcome::Refilled { .. }),
        "got {outcome:?}"
    );

    let ready = prefetcher
        .wait_ready(1_024, Duration::from_secs(5))
        .unwrap_or_else(|err| panic!("ready after seek: {err}"));
    assert!(ready >= 1_024);
    let mut out = vec![0.0f32; 1_024 * 2];
    let read = prefetcher.read_frames(&mut out);
    assert_eq!(read, 1_024);
    assert!(peak(&out) > 0.1);
    assert!(prefetcher.stats().seeks >= 1);
}

#[test]
fn an_mp3_window_reports_the_format_and_reaches_the_end() {
    let mut prefetcher = Prefetcher::open(
        &fixture("tone-1s-44100-cbr.mp3"),
        PrefetchConfig {
            window_frames: 8_192,
            block_frames: 1_024,
        },
    )
    .unwrap_or_else(|err| panic!("open: {err}"));
    assert!(prefetcher.info().needs_pcm_cache());

    let mut out = vec![0.0f32; 1_024 * 2];
    let mut total = 0usize;
    for _ in 0..200 {
        let frames = prefetcher.read_frames(&mut out);
        if frames == 0 {
            if prefetcher.stats().eof && prefetcher.stats().buffered_frames == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        total += frames;
    }
    assert!(
        total > 40_000,
        "expected about a second of audio, got {total}"
    );
}

fn read_resampled_frames(
    prefetcher: &mut Prefetcher,
    frames: usize,
    chunk_frames: usize,
) -> Vec<f32> {
    let mut samples = vec![0.0f32; frames * 2];
    let mut filled = 0usize;
    while filled < frames {
        let want = (frames - filled).min(chunk_frames);
        let range = filled * 2..(filled + want) * 2;
        let read = prefetcher.read_frames(&mut samples[range]);
        if read == 0 {
            let ready = prefetcher
                .wait_ready(1, Duration::from_secs(5))
                .unwrap_or_else(|err| panic!("wait for resampled audio: {err}"));
            assert!(
                ready > 0,
                "resampled stream ended after {filled} of {frames} frames"
            );
            continue;
        }
        filled += read;
    }
    samples
}

#[test]
fn resampled_prefetch_reports_target_rate_and_frames() {
    let path = temp_path("resampled-info.wav");
    let source_frames = write_wav(&path, 44_100, 1.0, 0);
    let prefetcher = Prefetcher::open_resampled(
        &path,
        PrefetchConfig {
            window_frames: 2_048,
            block_frames: 256,
        },
        48_000,
    )
    .unwrap_or_else(|err| panic!("open resampled: {err}"));

    assert_eq!(source_frames, 44_100);
    assert_eq!(prefetcher.info().sample_rate, 48_000);
    assert_eq!(prefetcher.info().frames, Some(48_000));
    assert_eq!(prefetcher.info().duration_seconds(), Some(1.0));
}

#[test]
fn resampled_prefetch_seeks_on_target_timeline() {
    let path = temp_path("resampled-seek.wav");
    write_wav(&path, 44_100, 1.0, 0);
    let mut prefetcher = Prefetcher::open_resampled(
        &path,
        PrefetchConfig {
            window_frames: 2_048,
            block_frames: 256,
        },
        48_000,
    )
    .unwrap_or_else(|err| panic!("open resampled: {err}"));
    prefetcher
        .wait_ready(512, Duration::from_secs(5))
        .unwrap_or_else(|err| panic!("initial ready: {err}"));

    let target_frame = 25_000u64;
    let outcome = prefetcher
        .seek(target_frame)
        .unwrap_or_else(|err| panic!("target-rate seek: {err}"));
    assert!(
        matches!(outcome, SeekOutcome::Refilled { .. }),
        "{outcome:?}"
    );
    let ready = prefetcher
        .wait_ready(256, Duration::from_secs(5))
        .unwrap_or_else(|err| panic!("ready after target-rate seek: {err}"));
    assert!(ready >= 256, "got {ready} target-rate frames");

    let mut output = vec![0.0f32; 256 * 2];
    assert_eq!(prefetcher.read_frames(&mut output), 256);
    let expected = 0.6 * (std::f64::consts::TAU * 440.0 * target_frame as f64 / 48_000.0).sin();
    assert!(
        (f64::from(output[0]) - expected).abs() < 0.02,
        "frame {target_frame} read {}, expected {expected}",
        output[0]
    );
}

#[test]
fn resampled_prefetch_refill_is_continuous() {
    let path = temp_path("resampled-continuity.wav");
    write_wav(&path, 44_100, 2.0, 0);
    let config = PrefetchConfig {
        window_frames: 2_048,
        block_frames: 256,
    };
    let mut small_reads = Prefetcher::open_resampled(&path, config, 48_000)
        .unwrap_or_else(|err| panic!("open small-read stream: {err}"));
    let mut large_reads = Prefetcher::open_resampled(&path, config, 48_000)
        .unwrap_or_else(|err| panic!("open large-read stream: {err}"));

    let small = read_resampled_frames(&mut small_reads, 6_000, 137);
    let large = read_resampled_frames(&mut large_reads, 6_000, 1_024);
    assert_eq!(
        small, large,
        "consumer read sizes must not change refill samples"
    );
}

#[test]
fn resampled_prefetch_rejects_zero_target_rate() {
    let path = temp_path("resampled-zero-rate.wav");
    write_wav(&path, 44_100, 0.1, 0);

    let result = Prefetcher::open_resampled(
        &path,
        PrefetchConfig {
            window_frames: 2_048,
            block_frames: 256,
        },
        0,
    );
    assert!(result.is_err(), "zero target sample rate must be rejected");
}
