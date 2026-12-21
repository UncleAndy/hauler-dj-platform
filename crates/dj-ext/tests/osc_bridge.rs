//! The OSC bridge on a real loopback UDP socket: six messages, custom paths, live enable/disable.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::net::UdpSocket;
use std::time::{Duration, Instant};

use dj_config::{OscSettings, OscSource};
use dj_ext::Bridge;
use rosc::{OscPacket, OscType};

fn collect(socket: &UdpSocket, wait: Duration) -> Vec<(String, Vec<OscType>)> {
    let deadline = Instant::now() + wait;
    let mut buffer = [0u8; 2048];
    let mut messages = Vec::new();
    while Instant::now() < deadline {
        match socket.recv_from(&mut buffer) {
            Ok((length, _)) => {
                if let Ok((_, packet)) = rosc::decoder::decode_udp(&buffer[..length])
                    && let OscPacket::Message(message) = packet
                {
                    messages.push((message.addr, message.args));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => break,
        }
    }
    messages
}

fn find<'a>(messages: &'a [(String, Vec<OscType>)], address: &str) -> Option<&'a [OscType]> {
    messages
        .iter()
        .find(|(path, _)| path == address)
        .map(|(_, args)| args.as_slice())
}

#[test]
fn the_bridge_emits_levels_bpm_and_a_beat_pulse_and_follows_live_settings() {
    let receiver = UdpSocket::bind("127.0.0.1:0").expect("a local receiver");
    receiver
        .set_nonblocking(true)
        .expect("nonblocking receiver");
    let port = receiver.local_addr().expect("an address").port();

    // Start disabled (the default): it must send nothing until the live settings turn it on.
    let bridge = Bridge::start(&OscSettings::default(), 48_000).expect("the bridge starts");
    let quiet = collect(&receiver, Duration::from_millis(40));
    assert!(quiet.is_empty(), "disabled bridge sent {quiet:?}");

    let mut settings = OscSettings {
        enabled: true,
        port,
        rate_hz: 60,
        ..OscSettings::default()
    };
    settings.paths.low = "/show/bass".to_string();
    bridge.apply_settings(&settings);
    std::thread::sleep(Duration::from_millis(40));

    // A 1 kHz sine at -6 dBFS: energy and mid should be clearly above the low/high bands.
    for block in 0..60 {
        let mut frames = [0.0f32; 256 * 2];
        for frame in 0..256 {
            let index = block * 256 + frame;
            let sample = (std::f32::consts::TAU * 1_000.0 * index as f32 / 48_000.0).sin() * 0.5;
            frames[frame * 2] = sample;
            frames[frame * 2 + 1] = sample;
        }
        bridge.push_audio(&frames, 256);
        std::thread::sleep(Duration::from_millis(1));
    }
    bridge.set_bpm(128.0);
    bridge.note_beat();
    std::thread::sleep(Duration::from_millis(80));

    let messages = collect(&receiver, Duration::from_millis(700));
    let energy = messages
        .iter()
        .filter(|(path, _)| path == "/audio/energy")
        .filter_map(|(_, args)| match args.first() {
            Some(OscType::Float(value)) => Some(*value),
            _ => None,
        })
        .fold(0.0f32, f32::max);
    assert!(energy > 0.05, "energy reached the receiver as {energy}");
    let mid = messages
        .iter()
        .filter(|(path, _)| path == "/audio/mid")
        .filter_map(|(_, args)| match args.first() {
            Some(OscType::Float(value)) => Some(*value),
            _ => None,
        })
        .fold(0.0f32, f32::max);
    assert!(mid > 0.05, "mid reached the receiver as {mid}");
    let low = messages
        .iter()
        .find(|(path, _)| path == "/show/bass")
        .map(|(_, args)| args.as_slice())
        .expect("the custom low path reaches the receiver");
    assert!(matches!(low.first(), Some(OscType::Float(_))));
    let bpm_seen = messages
        .iter()
        .filter(|(path, _)| path == "/audio/bpm")
        .any(|(_, args)| {
            matches!(args.first(), Some(OscType::Float(value)) if (*value - 128.0).abs() < 0.5)
        });
    assert!(bpm_seen, "bpm 128 did not reach the receiver: {messages:?}");
    assert!(
        messages
            .iter()
            .any(|(path, args)| path == "/audio/beat" && args == &[OscType::Int(1)]),
        "beat pulse starts: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|(path, args)| path == "/audio/beat" && args == &[OscType::Int(0)]),
        "beat pulse resets to zero: {messages:?}"
    );

    // Live-disable stops packets without restarting the engine.
    settings.enabled = false;
    bridge.apply_settings(&settings);
    std::thread::sleep(Duration::from_millis(40));
    let _drain = collect(&receiver, Duration::from_millis(60));
    let after_off = collect(&receiver, Duration::from_millis(150));
    assert!(
        after_off.is_empty(),
        "disabled bridge kept sending {after_off:?}"
    );
}

#[test]
fn the_pre_master_source_is_configurable() {
    let receiver = UdpSocket::bind("127.0.0.1:0").expect("a local receiver");
    receiver
        .set_nonblocking(true)
        .expect("nonblocking receiver");
    let port = receiver.local_addr().expect("an address").port();
    let settings = OscSettings {
        enabled: true,
        port,
        rate_hz: 60,
        source: OscSource::PreMaster,
        ..OscSettings::default()
    };
    let bridge = Bridge::start(&settings, 48_000).expect("the bridge starts");
    assert!(bridge.source_pre_master());
    bridge.set_bpm(120.0);
    bridge.push_audio(&[0.25, 0.25, 0.25, 0.25], 2);
    std::thread::sleep(Duration::from_millis(80));
    let messages = collect(&receiver, Duration::from_millis(300));
    assert!(find(&messages, "/audio/bpm").is_some());
    assert!(find(&messages, "/audio/energy").is_some());
}
