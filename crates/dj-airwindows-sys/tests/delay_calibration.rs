use dj_airwindows_sys::AirwindowsEffect;

const RATE: f64 = 48_000.0;
const FRAMES: usize = 512;

/// Where the first repeat lands, in seconds, for a given first knob and the rest at `rest`.
fn arrival(knob: f32, rest: f32, build: fn(f64) -> AirwindowsEffect) -> Option<f32> {
    let mut effect = build(RATE);
    let count = effect.parameters();
    for index in 0..count {
        effect.set_parameter(index, if index == 0 { knob } else { rest });
    }
    let mut left = vec![0.0f32; FRAMES];
    let mut right = vec![0.0f32; FRAMES];
    left[0] = 0.5;
    right[0] = 0.5;
    for block in 0..400 {
        effect.process(&mut left, &mut right, FRAMES);
        for frame in 0..FRAMES {
            let index = block * FRAMES + frame;
            if index < 16 {
                continue;
            }
            if left[frame].abs() > 2.0e-3 || right[frame].abs() > 2.0e-3 {
                return Some(index as f32 / RATE as f32);
            }
        }
        for sample in left.iter_mut() {
            *sample = 0.0;
        }
        for sample in right.iter_mut() {
            *sample = 0.0;
        }
    }
    None
}

/// What the knob means, measured: these are the numbers a beat-synced unit needs, so the test keeps them honest.
///
/// `TapeDelay2` has a real time knob and it runs backwards — 1.83 s at 0.10 down to 0.07 s at 1.00 — which is the
/// usable one. `Echojam` puts its repeat near seven milliseconds wherever the first knob sits, so its first knob is not
/// a delay time; `PurestEcho` spreads four taps at quarters of a time and none of them reached this probe's floor.
#[test]
fn the_usable_delay_knob_runs_backwards_and_covers_dj_times() {
    let grid = [
        0.10f32, 0.20, 0.30, 0.40, 0.50, 0.60, 0.70, 0.80, 0.90, 1.00,
    ];
    let times: Vec<f32> = grid
        .iter()
        .map(|knob| {
            arrival(*knob, 0.50, AirwindowsEffect::tapedelay2)
                .unwrap_or_else(|| panic!("tapedelay2 has no repeat at knob {knob}"))
        })
        .collect();
    for (knob, seconds) in grid.iter().zip(&times) {
        println!("tapedelay2 knob {knob:.2}: first repeat at {seconds:.4} s");
    }
    assert!(
        times[0] > 1.0,
        "the long end is {:.3} s, too short for a bar at DJ tempos",
        times[0]
    );
    assert!(
        times[times.len() - 1] < 0.15,
        "the short end is {:.3} s, too long for a sixteenth",
        times[times.len() - 1]
    );
    for pair in times.windows(2) {
        assert!(
            pair[0] >= pair[1] * 0.98,
            "the knob is not monotone: {} then {}",
            pair[0],
            pair[1]
        );
    }
}

#[test]
fn probe_delay_times() {
    for (name, build) in [
        (
            "echojam",
            AirwindowsEffect::echojam as fn(f64) -> AirwindowsEffect,
        ),
        ("tapedelay2", AirwindowsEffect::tapedelay2),
        ("purestecho", AirwindowsEffect::purestecho),
    ] {
        for knob in [
            0.10f32, 0.20, 0.30, 0.40, 0.50, 0.60, 0.70, 0.80, 0.90, 1.00,
        ] {
            match arrival(knob, 0.50, build) {
                Some(seconds) => println!("{name} knob {knob:.2}: first repeat at {seconds:.4} s"),
                None => println!("{name} knob {knob:.2}: no repeat"),
            }
        }
    }
}

/// Which of the remaining knobs is the feedback: hold the time knob, raise one other knob at a time, and see which one
/// decides how loud the tail still is a second later. The unit sets feedback by number, so this number has to be
/// measured rather than assumed.
#[test]
fn the_feedback_is_the_second_knob() {
    const SECONDS: f32 = 6.0;
    let mut tail_levels = Vec::new();
    for index in 1..6 {
        let mut effect = AirwindowsEffect::tapedelay2(RATE);
        let count = effect.parameters();
        for knob in 0..count {
            effect.set_parameter(knob, 0.50);
        }
        effect.set_parameter(0, 0.60);
        effect.set_parameter(index, 0.90);
        let mut left = vec![0.0f32; FRAMES];
        let mut right = vec![0.0f32; FRAMES];
        left[0] = 0.5;
        right[0] = 0.5;
        let blocks = (SECONDS * RATE as f32 / FRAMES as f32) as usize;
        let mut loudest_after_first_second = 0.0f32;
        for block in 0..blocks {
            effect.process(&mut left, &mut right, FRAMES);
            let peak = left
                .iter()
                .chain(right.iter())
                .fold(0.0f32, |worst, s| worst.max(s.abs()));
            if (block as f32 * FRAMES as f32 / RATE as f32) > 1.0 {
                loudest_after_first_second = loudest_after_first_second.max(peak);
            }
            for sample in left.iter_mut() {
                *sample = 0.0;
            }
            for sample in right.iter_mut() {
                *sample = 0.0;
            }
        }
        println!(
            "tapedelay2 param {index} at 0.90: loudest after 1 s {loudest_after_first_second:.4}"
        );
        tail_levels.push(loudest_after_first_second);
    }
    let loudest = tail_levels
        .iter()
        .enumerate()
        .max_by(|left, right| left.1.total_cmp(right.1))
        .map(|(index, _)| index + 1)
        .unwrap_or(0);
    assert_eq!(
        loudest, 1,
        "the knob that decides how loud the tail still is turned out to be {loudest}, not the second one: {tail_levels:?}"
    );
}
