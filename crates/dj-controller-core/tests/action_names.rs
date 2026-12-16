//! Every action the profile vocabulary can name, and every name read back.
//!
//! The vocabulary is data: a profile writes `hotcue_a_1 = "pod_b.hotcue_3"`, and the right-hand side has to be a
//! closed list of names the service can turn into commands. A name that does not read back is worse than a typo —
//! the service writes it, the parser refuses it, and the DJ sees a pad that does nothing while the profile looks
//! correct. So the whole enumeration walks the circle once: name it, read it back, expect the same action.
//!
//! The list below is written out by hand on purpose. Rust has no reflection, and a `match` that tried to derive the
//! list would be the very thing under test: a variant the name function forgot would simply not appear, and the test
//! would pass while the vocabulary lied. Adding a variant to `Action` without adding it here is caught by the
//! `discrete()` classifier's own test, which walks the same list and requires the two halves to cover it.

use dj_controller_core::Action;

/// Every variant, with the deck and slot numbers a profile can actually use.
fn everything() -> Vec<Action> {
    let mut all = vec![
        Action::CueGain,
        Action::CueMix,
        Action::MasterGain,
        Action::Crossfader,
        Action::BrowserStep,
        Action::BrowserShow,
        Action::BrowserPlaceStepByTurn,
        Action::BrowserPlaceToggle,
        Action::BrowserPlaceStep { down: true },
        Action::BrowserPlaceStep { down: false },
        Action::Record,
        Action::LoadStoppedLeft,
        Action::LoadStoppedRight,
    ];
    for deck in 0..4u8 {
        all.push(Action::DeckPlay { deck });
        all.push(Action::DeckLoad { deck });
        all.push(Action::DeckCue { deck });
        all.push(Action::DeckSync { deck });
        all.push(Action::DeckMaster { deck });
        all.push(Action::DeckReverse { deck });
        all.push(Action::DeckSlip { deck });
        for lane in 0..4u8 {
            all.push(Action::DeckStem { deck, lane });
        }
        all.push(Action::DeckLoop { deck });
        all.push(Action::DeckPitch { deck });
        all.push(Action::DeckBeatJump {
            deck,
            forward: true,
        });
        all.push(Action::DeckBeatJump {
            deck,
            forward: false,
        });
        all.push(Action::DeckNudge {
            deck,
            forward: true,
        });
        all.push(Action::DeckNudge {
            deck,
            forward: false,
        });
        all.push(Action::DeckJog { deck });
        all.push(Action::DeckJogTouch { deck });
        for slot in 1..=8u8 {
            all.push(Action::Hotcue { deck, slot });
            all.push(Action::DeckPadLoop { deck, slot });
        }
    }
    for channel in 0..4u8 {
        all.push(Action::ChannelFader { channel });
        all.push(Action::ChannelCue { channel });
        all.push(Action::ChannelGain { channel });
        for band in 0..=2u8 {
            all.push(Action::ChannelEq { channel, band });
        }
    }
    all
}

#[test]
fn every_action_names_itself_and_reads_its_name_back() {
    let mut seen = std::collections::BTreeSet::new();
    for action in everything() {
        let name = action.name();
        assert!(!name.is_empty(), "{action:?} has no name");
        assert!(
            !name.contains(char::is_whitespace),
            "{action:?} is named {name:?}: a name with a space in it is a name nobody can type in a profile"
        );
        assert_eq!(
            Action::parse(&name),
            Some(action),
            "{name} did not read back as the action that named itself"
        );
        assert!(
            seen.insert(name.clone()),
            "{name} is the name of two different actions"
        );
    }
}

#[test]
fn the_discrete_half_names_every_switch_and_no_level() {
    let levels: Vec<Action> = vec![
        Action::ChannelFader { channel: 0 },
        Action::ChannelGain { channel: 0 },
        Action::ChannelEq {
            channel: 0,
            band: 1,
        },
        Action::Crossfader,
        Action::CueGain,
        Action::CueMix,
        Action::MasterGain,
        Action::DeckPitch { deck: 0 },
        Action::DeckJog { deck: 0 },
        Action::DeckJogTouch { deck: 0 },
    ];
    for level in &levels {
        assert!(
            !level.discrete(),
            "{level:?} is a level and cannot be bound to a key"
        );
    }

    // The printed list and the discrete half of the vocabulary have to be the same list: one is produced by the other,
    // and a variant that appears in one and not the other is an action the settings page would hide or invent.
    let every = everything();
    let mut from_vocabulary: Vec<String> = every
        .iter()
        .filter(|action| action.discrete())
        .map(|action| action.name())
        .collect();
    let mut printed = Action::discrete_names();
    from_vocabulary.sort();
    printed.sort();
    assert_eq!(printed, from_vocabulary);
}

/// A stem lane with no material is ignored, not refused: no command leaves the resolver, so nothing
/// reaches the engine and nothing is printed as a refusal on a button that had nothing to switch.
#[test]
fn a_stem_lane_without_material_is_ignored() {
    let bare = dj_controller_core::ActionState::default();
    for lane in 0..4u8 {
        let action = Action::DeckStem { deck: 0, lane };
        assert!(
            dj_controller_core::resolve(action, &bare).is_empty(),
            "{action:?} must not send anything to a deck without stems"
        );
    }

    let loaded = dj_controller_core::ActionState {
        stem_available: [[true; 4]; 4],
        ..dj_controller_core::ActionState::default()
    };
    let commands = dj_controller_core::resolve(Action::DeckStem { deck: 0, lane: 1 }, &loaded);
    assert_eq!(commands.len(), 1);
    match &commands[0] {
        dj_domain::DjCommand::SetStemSelection { deck, selection } => {
            assert_eq!(*deck, dj_domain::DeckId::A);
            assert_eq!(*selection, [false, true, false, false]);
        }
        other => panic!("a stem press must set the selection, not {other:?}"),
    }

    // A second press of the same lane turns it off again: the press is a switch, and the state it
    // reads is what the engine published, not what the profile hoped.
    let again = dj_controller_core::ActionState {
        stem_selection: [[false, true, false, false]; 4],
        ..loaded
    };
    let commands = dj_controller_core::resolve(Action::DeckStem { deck: 0, lane: 1 }, &again);
    match &commands[0] {
        dj_domain::DjCommand::SetStemSelection { selection, .. } => {
            assert_eq!(*selection, [false; 4]);
        }
        other => panic!("a second stem press must clear the lane, not {other:?}"),
    }
}

/// Every discrete name resolves to at least one command, and no level resolves to any. The list is the one the service
/// prints, parsed back — so a name the settings page offers cannot be a key that does nothing.
#[test]
fn every_discrete_name_resolves_to_at_least_one_command() {
    // A deck with stems attached: the stem lanes are the one family whose press is ignored when the
    // deck holds no material (owner's rule, 14.12), so the state has to offer the material for the
    // rule below to be about names and not about the track.
    let state = dj_controller_core::ActionState {
        stem_available: [[true; 4]; 4],
        ..dj_controller_core::ActionState::default()
    };
    for name in Action::discrete_names() {
        let action = Action::parse(&name).unwrap_or_else(|| panic!("{name} did not parse"));
        let commands = dj_controller_core::resolve(action, &state);
        assert!(!commands.is_empty(), "{name} resolves to nothing");
    }
    let levels = [
        Action::ChannelFader { channel: 0 },
        Action::ChannelGain { channel: 0 },
        Action::ChannelEq {
            channel: 0,
            band: 0,
        },
        Action::Crossfader,
        Action::CueGain,
        Action::CueMix,
        Action::MasterGain,
        Action::DeckPitch { deck: 0 },
    ];
    for level in levels {
        assert!(
            dj_controller_core::resolve(level, &state).is_empty(),
            "{level:?} is a level and must not resolve to a command"
        );
    }
}

/// A press means what the deck's state says it means: the same key starts a stopped deck and stops a playing one, an
/// empty hotcue stores a point and a filled one jumps to it.
#[test]
fn a_press_reads_the_state_it_finds() {
    use dj_domain::DjCommand;

    let mut state = dj_controller_core::ActionState::default();
    let play = dj_controller_core::resolve(Action::DeckPlay { deck: 0 }, &state);
    assert!(
        matches!(play.as_slice(), [DjCommand::Play { enabled: true, .. }]),
        "a stopped deck must start: {play:?}"
    );
    state.playing[0] = true;
    let stop = dj_controller_core::resolve(Action::DeckPlay { deck: 0 }, &state);
    assert!(
        matches!(stop.as_slice(), [DjCommand::Play { enabled: false, .. }]),
        "a playing deck must stop: {stop:?}"
    );

    let store = dj_controller_core::resolve(Action::Hotcue { deck: 0, slot: 3 }, &state);
    assert!(
        matches!(
            store.as_slice(),
            [DjCommand::Cue {
                action: dj_domain::CueAction::Set(3),
                ..
            }]
        ),
        "an empty slot stores: {store:?}"
    );
    state.hotcues[0][3] = true;
    let jump = dj_controller_core::resolve(Action::Hotcue { deck: 0, slot: 3 }, &state);
    assert!(
        matches!(
            jump.as_slice(),
            [DjCommand::Cue {
                action: dj_domain::CueAction::Jump(3),
                ..
            }]
        ),
        "a filled slot jumps: {jump:?}"
    );
}
