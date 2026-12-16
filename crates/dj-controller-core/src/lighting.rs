//! The settings a controller's profile can carry besides its bindings: how the panel lights, and how its keys behave.
//!
//! A profile is a file of `organ = action` lines. Most lines bind a key to something the engine does; these lines bind
//! nothing and name a preference of the controller itself — the colour of a cue's pad, the level of the resting light,
//! whether Shift stays down. They live in the same file because they belong to the same instrument: a second F1 with a
//! second profile has its own palette, and neither profile can change the other's panel (owner's design, 29.11).

/// One of the eighteen colour names the panel's own protocol uses.
///
/// The same list as the S4's palette, so a person picks a colour by the name the hardware names it, not by a hex code
/// they have to invent. `off` is a colour like the others: a pad told `off` is dark on purpose, not by accident.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Colour {
    /// No light.
    Off,
    /// Red.
    Red,
    /// Carrot.
    Carrot,
    /// Orange.
    Orange,
    /// Honey.
    Honey,
    /// Yellow.
    Yellow,
    /// Lime.
    Lime,
    /// Green.
    Green,
    /// Aqua.
    Aqua,
    /// Celeste.
    Celeste,
    /// Sky.
    Sky,
    /// Blue.
    Blue,
    /// Purple.
    Purple,
    /// Fuscia.
    Fuscia,
    /// Magenta.
    Magenta,
    /// Azalea.
    Azalea,
    /// Salmon.
    Salmon,
    /// White.
    White,
}

impl Colour {
    /// Every colour, in the order the protocol names them.
    #[must_use]
    pub fn all() -> [Self; 18] {
        [
            Self::Off,
            Self::Red,
            Self::Carrot,
            Self::Orange,
            Self::Honey,
            Self::Yellow,
            Self::Lime,
            Self::Green,
            Self::Aqua,
            Self::Celeste,
            Self::Sky,
            Self::Blue,
            Self::Purple,
            Self::Fuscia,
            Self::Magenta,
            Self::Azalea,
            Self::Salmon,
            Self::White,
        ]
    }

    /// The name a profile file spells: `off`, `red`, `carrot`, … `white`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Red => "red",
            Self::Carrot => "carrot",
            Self::Orange => "orange",
            Self::Honey => "honey",
            Self::Yellow => "yellow",
            Self::Lime => "lime",
            Self::Green => "green",
            Self::Aqua => "aqua",
            Self::Celeste => "celeste",
            Self::Sky => "sky",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Fuscia => "fuscia",
            Self::Magenta => "magenta",
            Self::Azalea => "azalea",
            Self::Salmon => "salmon",
            Self::White => "white",
        }
    }

    /// Reads a profile's spelling of a colour name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let wanted = text.trim().to_ascii_lowercase();
        Self::all()
            .into_iter()
            .find(|colour| colour.name() == wanted)
    }

    /// What the colour looks like on an RGB pad: three components, 0…255.
    ///
    /// The names come from the protocol, which says nothing about their hue; these are the values the window shows for
    /// the same names, so a pad and the deck's button read as one colour.
    #[must_use]
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Off => [0x00, 0x00, 0x00],
            Self::Red => [0xff, 0x00, 0x00],
            Self::Carrot => [0xff, 0x66, 0x00],
            Self::Orange => [0xff, 0x99, 0x00],
            Self::Honey => [0xff, 0xcc, 0x00],
            Self::Yellow => [0xff, 0xff, 0x00],
            Self::Lime => [0x99, 0xff, 0x00],
            Self::Green => [0x00, 0xff, 0x00],
            Self::Aqua => [0x00, 0xff, 0xcc],
            Self::Celeste => [0x00, 0xcc, 0xff],
            Self::Sky => [0x00, 0x99, 0xff],
            Self::Blue => [0x00, 0x00, 0xff],
            Self::Purple => [0x66, 0x00, 0xff],
            Self::Fuscia => [0xcc, 0x00, 0xff],
            Self::Magenta => [0xff, 0x00, 0xcc],
            Self::Azalea => [0xff, 0x66, 0x99],
            Self::Salmon => [0xff, 0x66, 0x66],
            Self::White => [0xff, 0xff, 0xff],
        }
    }
}

/// A lighting preference of one controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightSetting {
    /// The colour a cue's pad glows when the file wrote no colour for that cue.
    Hotcue(Colour),
    /// The colour a loop's pad glows.
    Loop(Colour),
    /// The colour of everything that is doing nothing, in night mode.
    Resting(Colour),
    /// How bright the keys are, 0…0x7f.
    Brightness(u8),
    /// Whether inactive keys glow faintly at all.
    Night(bool),
    /// A MIDI panel that only shows LEDs for its current program/page is refreshed every N ms
    /// (`midi.lights.refresh_ms`); `0` means only changes are sent.
    RefreshMs(u16),
}

/// A behavioural preference of one controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeSetting {
    /// Shift stays down after one press until the next, so a modifier chord takes one hand.
    ShiftLock(bool),
    /// The window folds its deck buttons away while this controller is in use: the panel's own keys do the same job,
    /// and a deck whose buttons are half on the screen and half under a hand is a deck nobody can read at a glance.
    ///
    /// It is the controller's own wish, not the window's: with two controllers on the desk, the one that wants the
    /// screen's buttons gone says so, and unplugging it puts them back (owner's instruction, 29.11).
    HideDeckButtons(bool),
}

/// One thing the program can be doing, as a lamp may answer it.
///
/// A lamp that only knows its colour is a lamp that says nothing: the deck's own buttons answer what the deck does, and
/// a panel's pads are no different — playing, paused, nearly over, master, synced, looping, with the browser open
/// (owner's design, 29.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The deck is running.
    Playing(u8),
    /// The deck stands.
    Paused(u8),
    /// The track is inside its last seconds.
    EndWarning(u8),
    /// The channel is in the headphones (monitoring) — the app's own state, not the panel's.
    Monitoring(u8),
    /// The deck holds the lead.
    Master(u8),
    /// The deck follows a master.
    Synced(u8),
    /// The deck plays backwards.
    Reversed(u8),
    /// The deck slips under a loop or a scratch.
    Slipped(u8),
    /// The deck runs a loop.
    LoopActive(u8),
    /// The deck has a track loaded (even while it plays).
    Loaded(u8),
    /// The deck's effect is switched on.
    FxEnabled(u8),
    /// Loop mode repeats the deck's loops.
    LoopMode(u8),
    /// The metronome clicks this deck's grid.
    Metronome(u8),
    /// A measurement is running over this deck's file.
    Analyzing(u8),
    /// The deck holds a stored hotcue in this slot (0-based, 0…7).
    Hotcue(u8, u8),
    /// The master is being written to a file — a fact of the whole program, not of one deck: the record bus takes the
    /// master after processing, whatever the decks are doing.
    Recording,
    /// The browser is on screen.
    BrowserOpen,
    /// The service is talking to the engine.
    Connected,
}

impl Event {
    /// What a profile may write for an event: `playing_a`, `end_warning_b`, `browser_open`, …
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Playing(deck) => format!("playing_{}", deck_letter(deck)),
            Self::Paused(deck) => format!("paused_{}", deck_letter(deck)),
            Self::EndWarning(deck) => format!("end_warning_{}", deck_letter(deck)),
            Self::Monitoring(deck) => format!("monitoring_{}", deck_letter(deck)),
            Self::Master(deck) => format!("master_{}", deck_letter(deck)),
            Self::Synced(deck) => format!("synced_{}", deck_letter(deck)),
            Self::Reversed(deck) => format!("reversed_{}", deck_letter(deck)),
            Self::Slipped(deck) => format!("slipped_{}", deck_letter(deck)),
            Self::LoopActive(deck) => format!("loop_{}", deck_letter(deck)),
            Self::Loaded(deck) => format!("loaded_{}", deck_letter(deck)),
            Self::FxEnabled(deck) => format!("fx_{}", deck_letter(deck)),
            Self::LoopMode(deck) => format!("loop_mode_{}", deck_letter(deck)),
            Self::Metronome(deck) => format!("metronome_{}", deck_letter(deck)),
            Self::Analyzing(deck) => format!("analyzing_{}", deck_letter(deck)),
            Self::Hotcue(deck, slot) => format!("hotcue_{}_{}", slot + 1, deck_letter(deck)),
            Self::Recording => "recording".to_string(),
            Self::BrowserOpen => "browser_open".to_string(),
            Self::Connected => "connected".to_string(),
        }
    }

    /// Reads an event's name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        match text.as_str() {
            "recording" => return Some(Self::Recording),
            "browser_open" => return Some(Self::BrowserOpen),
            "connected" => return Some(Self::Connected),
            _ => {}
        }
        if let Some(rest) = text.strip_prefix("hotcue_") {
            let (slot, letter) = rest.split_once('_')?;
            let slot: u8 = slot.parse().ok()?;
            if !(1..=8).contains(&slot) {
                return None;
            }
            let deck = match letter {
                "a" => 0,
                "b" => 1,
                "c" => 2,
                "d" => 3,
                _ => return None,
            };
            return Some(Self::Hotcue(deck, slot - 1));
        }
        let (what, letter) = text.rsplit_once('_')?;
        let deck = match letter {
            "a" => 0,
            "b" => 1,
            "c" => 2,
            "d" => 3,
            _ => return None,
        };
        match what {
            "playing" => Some(Self::Playing(deck)),
            "paused" => Some(Self::Paused(deck)),
            "end_warning" => Some(Self::EndWarning(deck)),
            "monitoring" => Some(Self::Monitoring(deck)),
            "master" => Some(Self::Master(deck)),
            "synced" => Some(Self::Synced(deck)),
            "reversed" => Some(Self::Reversed(deck)),
            "slipped" => Some(Self::Slipped(deck)),
            "loop" => Some(Self::LoopActive(deck)),
            "loaded" => Some(Self::Loaded(deck)),
            "fx" => Some(Self::FxEnabled(deck)),
            "loop_mode" => Some(Self::LoopMode(deck)),
            "metronome" => Some(Self::Metronome(deck)),
            "analyzing" => Some(Self::Analyzing(deck)),
            _ => None,
        }
    }

    /// How a lamp weighs this event against another that also holds.
    ///
    /// A lamp answers one thing, and «the track is nearly over» has to win over «the deck is playing», or the warning
    /// is never seen: the panel would be telling the DJ the ordinary news while the record is about to end.
    #[must_use]
    pub fn weight(self) -> u8 {
        match self {
            Self::EndWarning(_) => 90,
            // A recording is a fact about to be lost, not a state: while it runs it has to be visible under a hand that
            // may be on any pad, so it outranks what a deck is doing and loses only to «the record is nearly over».
            Self::Recording => 80,
            Self::Paused(_) => 70,
            Self::Playing(_) => 60,
            Self::Reversed(_) | Self::Slipped(_) => 50,
            // Above «the deck leads», below «the track is nearly over»: what the headphones carry is a fact the DJ
            // set a moment ago and wants to see, but not one that may hide the end of a record.
            Self::Monitoring(_) => 45,
            Self::Master(_) => 40,
            Self::Synced(_) => 30,
            Self::LoopActive(_) => 20,
            Self::Analyzing(_) => 19,
            Self::FxEnabled(_) => 18,
            Self::LoopMode(_) => 17,
            Self::Metronome(_) => 16,
            Self::Hotcue(_, _) => 15,
            Self::Loaded(_) => 12,
            Self::BrowserOpen => 10,
            Self::Connected => 5,
        }
    }
}

/// A continuous value a lamp can follow (`midi.lights.<organ>.position_a = level`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueEvent {
    /// Position in the deck's track as a ratio 0…1.
    Position(u8),
    /// Deck VU level as 0…1.
    Vu(u8),
}

impl ValueEvent {
    /// The profile's spelling: `position_a`, `vu_b`, ...
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Position(deck) => format!("position_{}", deck_letter(deck)),
            Self::Vu(deck) => format!("vu_{}", deck_letter(deck)),
        }
    }

    /// Reads the value event name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let lowered = text.trim().to_ascii_lowercase();
        let (what, letter) = lowered.rsplit_once('_')?;
        let deck = match letter {
            "a" => 0,
            "b" => 1,
            "c" => 2,
            "d" => 3,
            _ => return None,
        };
        match what {
            "position" => Some(Self::Position(deck)),
            "vu" => Some(Self::Vu(deck)),
            _ => None,
        }
    }
}

/// A lamp driven by a continuous value rather than an on/off event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueRule {
    /// The lamp's organ (without the family prefix).
    pub organ: String,
    /// The value it follows.
    pub event: ValueEvent,
}

impl ValueRule {
    /// Reads `<organ>.<value_event>` with the value `level`; `None` when this is not a value rule,
    /// `Some(Err)` for a malformed one.
    #[must_use]
    pub fn parse(rest: &str, value: &str) -> Option<Result<Self, String>> {
        if value.trim() != "level" {
            return None;
        }
        let Some((organ, event)) = rest.rsplit_once('.') else {
            return Some(Err(format!(
                "a value lamp needs an organ and an event, not {rest:?}"
            )));
        };
        if organ.is_empty() || event.is_empty() {
            return Some(Err(format!(
                "a value lamp needs an organ and an event, not {rest:?}"
            )));
        }
        let Some(event) = ValueEvent::parse(event) else {
            return Some(Err(format!("no such value event: {event}")));
        };
        Some(Ok(Self {
            organ: organ.to_string(),
            event,
        }))
    }
}

/// Which deck letter an index stands for.
fn deck_letter(deck: u8) -> char {
    match deck {
        1 => 'b',
        2 => 'c',
        3 => 'd',
        _ => 'a',
    }
}

/// How a lamp is lit: steady, or blinking at the panel's blink rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blink {
    /// Lit while the event holds.
    Steady,
    /// Lit and dark in turn, twice a second.
    Blink,
}

/// One line of a lamp's own table: when this event holds, this lamp wears this colour this way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// The lamp: an organ of this family without its prefix (`grid1`, `play2`, `browse`, `panel.encoder`).
    pub organ: String,
    /// The event the lamp answers.
    pub event: Event,
    /// The colour it wears while the event holds.
    pub colour: Colour,
    /// Whether it blinks.
    pub mode: Blink,
}

impl Rule {
    /// Reads `lights.<organ>.<event> = <colour>[/blink]`.
    ///
    /// `None` when the line is not a lamp rule at all (no third word), `Some(Err)` when it is one but does not make
    /// sense — a misspelled event, a colour that does not exist, a mode nobody has.
    #[must_use]
    pub fn parse(rest: &str, value: &str) -> Option<Result<Self, String>> {
        let (organ, event) = rest.rsplit_once('.')?;
        if organ.is_empty() || event.is_empty() {
            return Some(Err(format!(
                "a lamp rule needs a lamp and an event, not {rest:?}"
            )));
        }
        let Some(event) = Event::parse(event) else {
            return Some(Err(format!("no such event: {event}")));
        };
        let (colour_text, mode_text) = match value.split_once('/') {
            Some((colour, mode)) => (colour.trim(), Some(mode.trim())),
            None => (value.trim(), None),
        };
        let Some(colour) = Colour::parse(colour_text) else {
            return Some(Err(format!(
                "a lamp rule wants a colour name, not {colour_text:?}"
            )));
        };
        let mode = match mode_text {
            None => Blink::Steady,
            Some(text) => match text.to_ascii_lowercase().as_str() {
                "steady" | "on" => Blink::Steady,
                "blink" | "flash" => Blink::Blink,
                other => return Some(Err(format!("a lamp is steady or blinking, not {other:?}"))),
            },
        };
        Some(Ok(Self {
            organ: organ.to_string(),
            event,
            colour,
            mode,
        }))
    }
}

/// A preference found in a profile's bindings, which is not a binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Setting {
    /// A lighting preference.
    Light(LightSetting),
    /// A lamp's own rule: an event of the program, and what the lamp does while it holds.
    Lamp(Rule),
    /// A behavioural one.
    Mode(ModeSetting),
    /// A lamp driven by a continuous value (`lights.<organ>.position_a = level`).
    Value(ValueRule),
}

/// The keys a profile uses for these preferences, without its family prefix: `lights.hotcue`, `modes.shift_lock`.
const LIGHTS: &str = "lights.";
const MODES: &str = "modes.";

impl Setting {
    /// Reads one line of a profile that is a preference rather than a binding.
    ///
    /// `key` arrives as the profile spells it (`f1.lights.hotcue`), `value` as its right-hand side (`green`). `None`
    /// means the line is not a preference at all — the caller then treats it as a binding, or refuses it.
    #[must_use]
    pub fn parse(key: &str, value: &str) -> Option<Result<Self, String>> {
        let key = key.trim();
        // `f1.lights.hotcue` and `lights.hotcue` are the same setting: the family prefix belongs to the organ's spelling,
        // and a profile written for one family must not need a different word for its own preferences.
        let body = key
            .find("lights.")
            .or_else(|| key.find("modes."))
            .map_or(key, |at| &key[at..]);
        let value = value.trim();
        if let Some(name) = body.strip_prefix(LIGHTS) {
            // `lights.<organ>.<event>` is a lamp's rule; `... = level` is a value lamp;
            // `lights.hotcue` (one word) is a palette preference.
            if let Some(rule) = ValueRule::parse(name, value) {
                return Some(rule.map(Self::Value));
            }
            if let Some(rule) = Rule::parse(name, value) {
                return Some(rule.map(Self::Lamp));
            }
            return Some(parse_light(name, value).map(Self::Light));
        }
        if let Some(name) = body.strip_prefix(MODES) {
            return Some(parse_mode(name, value).map(Self::Mode));
        }
        None
    }
}

/// `lights.hotcue = green`, `lights.brightness = 100`, `lights.night = on`.
fn parse_light(name: &str, value: &str) -> Result<LightSetting, String> {
    let colour = |what: &str| {
        Colour::parse(value)
            .ok_or_else(|| format!("{what} wants a colour name (off, red, … white), not {value:?}"))
    };
    match name {
        "hotcue" => Ok(LightSetting::Hotcue(colour("lights.hotcue")?)),
        "loop" => Ok(LightSetting::Loop(colour("lights.loop")?)),
        "resting" => Ok(LightSetting::Resting(colour("lights.resting")?)),
        "brightness" => {
            let level: u8 = value
                .parse()
                .map_err(|_| format!("lights.brightness wants a number 0…127, not {value:?}"))?;
            if level > 0x7f {
                return Err(format!(
                    "lights.brightness stops at 127 on this panel, not {level}"
                ));
            }
            Ok(LightSetting::Brightness(level))
        }
        "night" => match value.to_ascii_lowercase().as_str() {
            "on" | "true" | "yes" => Ok(LightSetting::Night(true)),
            "off" | "false" | "no" => Ok(LightSetting::Night(false)),
            _ => Err(format!("lights.night wants on or off, not {value:?}")),
        },
        "refresh_ms" => {
            let period: u16 = value
                .parse()
                .map_err(|_| format!("lights.refresh_ms wants a number 0…10000, not {value:?}"))?;
            if period > 10_000 {
                return Err(format!("lights.refresh_ms stops at 10000 ms, not {period}"));
            }
            Ok(LightSetting::RefreshMs(period))
        }
        other => Err(format!("no such lighting setting: lights.{other}")),
    }
}

/// `modes.shift_lock = on`, `modes.hide_deck_buttons = on`.
fn parse_mode(name: &str, value: &str) -> Result<ModeSetting, String> {
    let switch = |what: &str| match value.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" => Ok(true),
        "off" | "false" | "no" => Ok(false),
        _ => Err(format!("{what} wants on or off, not {value:?}")),
    };
    match name {
        "shift_lock" => switch("modes.shift_lock").map(ModeSetting::ShiftLock),
        "hide_deck_buttons" => switch("modes.hide_deck_buttons").map(ModeSetting::HideDeckButtons),
        other => Err(format!("no such mode setting: modes.{other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_has_a_name_and_reads_back() {
        for colour in Colour::all() {
            assert_eq!(Colour::parse(colour.name()), Some(colour));
        }
        assert_eq!(Colour::parse(" Green "), Some(Colour::Green));
        assert_eq!(Colour::parse("chartreuse"), None);
    }

    #[test]
    fn the_colours_the_panel_shows_differ_from_each_other() {
        let mut seen = Vec::new();
        for colour in Colour::all() {
            let rgb = colour.rgb();
            assert!(
                !seen.contains(&rgb),
                "{} looks like another colour",
                colour.name()
            );
            seen.push(rgb);
        }
    }

    #[test]
    fn a_colour_name_is_read_whatever_its_case_and_spacing() {
        assert_eq!(Colour::parse("WHITE"), Some(Colour::White));
        assert_eq!(Colour::parse("  Lime "), Some(Colour::Lime));
        assert_eq!(Colour::parse(""), None);
        assert_eq!(Colour::parse("white "), Some(Colour::White));
    }

    #[test]
    fn every_colour_reaches_the_wire_and_off_is_black_on_purpose() {
        // `off` is a colour like the others: a pad told `off` is dark by choice, not by accident.
        assert_eq!(Colour::Off.rgb(), [0, 0, 0]);
        for colour in Colour::all() {
            let [red, green, blue] = colour.rgb();
            if colour != Colour::Off {
                assert!(
                    red | green | blue != 0,
                    "{} is drawn black, which reads as a pad that failed",
                    colour.name()
                );
            }
        }
    }

    #[test]
    fn a_brightness_line_takes_every_value_the_panel_has() {
        for level in [0u8, 1, 64, 0x7e, 0x7f] {
            assert_eq!(
                Setting::parse("f1.lights.brightness", &level.to_string()),
                Some(Ok(Setting::Light(LightSetting::Brightness(level))))
            );
        }
        // Above the panel's range the line is refused, not clamped: a switch that silently lands somewhere else is a
        // switch the DJ cannot trust.
        assert!(matches!(
            Setting::parse("f1.lights.brightness", "0x80"),
            Some(Err(_))
        ));
        assert!(matches!(
            Setting::parse("f1.lights.brightness", "-1"),
            Some(Err(_))
        ));
    }

    #[test]
    fn a_value_lamp_parses_position_and_vu() {
        assert_eq!(
            Setting::parse("midi.lights.ch1.cc.2.position_a", "level"),
            Some(Ok(Setting::Value(ValueRule {
                organ: "ch1.cc.2".to_string(),
                event: ValueEvent::Position(0),
            })))
        );
        assert_eq!(
            Setting::parse("f1.lights.grid1.vu_c", "level"),
            Some(Ok(Setting::Value(ValueRule {
                organ: "grid1".to_string(),
                event: ValueEvent::Vu(2),
            })))
        );
        assert!(matches!(
            Setting::parse("midi.lights.ch1.cc.2.position_a", "green"),
            Some(Err(_))
        ));
        assert!(matches!(
            Setting::parse("midi.lights.ch1.cc.2.nope_a", "level"),
            Some(Err(_))
        ));
    }

    #[test]
    fn a_midi_refresh_period_is_a_lighting_setting() {
        assert_eq!(
            Setting::parse("midi.lights.refresh_ms", "300"),
            Some(Ok(Setting::Light(LightSetting::RefreshMs(300))))
        );
        assert_eq!(
            Setting::parse("midi.lights.refresh_ms", "0"),
            Some(Ok(Setting::Light(LightSetting::RefreshMs(0))))
        );
        assert!(matches!(
            Setting::parse("midi.lights.refresh_ms", "-1"),
            Some(Err(_))
        ));
        assert!(matches!(
            Setting::parse("midi.lights.refresh_ms", "10001"),
            Some(Err(_))
        ));
    }

    #[test]
    fn a_switch_line_reads_the_words_a_person_writes() {
        for yes in ["on", "ON", "true", "yes"] {
            assert_eq!(
                Setting::parse("f1.lights.night", yes),
                Some(Ok(Setting::Light(LightSetting::Night(true)))),
                "{yes:?} did not switch the night light on"
            );
        }
        for no in ["off", "false", "no"] {
            assert_eq!(
                Setting::parse("f1.lights.night", no),
                Some(Ok(Setting::Light(LightSetting::Night(false)))),
                "{no:?} did not switch the night light off"
            );
        }
        assert!(matches!(
            Setting::parse("f1.modes.shift_lock", "maybe"),
            Some(Err(_))
        ));
    }

    #[test]
    fn a_key_that_is_only_a_setting_in_another_build_is_not_a_setting_here() {
        // The family prefix is not part of the setting's name, and a line without the lights/modes word is a binding.
        assert_eq!(
            Setting::parse("s4mk3.modes.hide_deck_buttons", "on"),
            Some(Ok(Setting::Mode(ModeSetting::HideDeckButtons(true))))
        );
        assert_eq!(Setting::parse("f1.grid1", "deck_a.hotcue_1"), None);
        assert!(Setting::parse("lights.hotcue", "green").is_some());
    }

    #[test]
    fn a_lighting_line_is_read_from_its_key_and_value() {
        assert_eq!(
            Setting::parse("f1.lights.hotcue", "green"),
            Some(Ok(Setting::Light(LightSetting::Hotcue(Colour::Green))))
        );
        assert_eq!(
            Setting::parse("f1.lights.loop", "yellow"),
            Some(Ok(Setting::Light(LightSetting::Loop(Colour::Yellow))))
        );
        assert_eq!(
            Setting::parse("f1.lights.resting", "off"),
            Some(Ok(Setting::Light(LightSetting::Resting(Colour::Off))))
        );
        assert_eq!(
            Setting::parse("f1.lights.brightness", "18"),
            Some(Ok(Setting::Light(LightSetting::Brightness(18))))
        );
        assert_eq!(
            Setting::parse("f1.lights.night", "on"),
            Some(Ok(Setting::Light(LightSetting::Night(true))))
        );
    }

    #[test]
    fn the_headphones_are_an_event_of_their_own() {
        assert_eq!(Event::Monitoring(0).name(), "monitoring_a");
        assert_eq!(Event::Monitoring(3).name(), "monitoring_d");
        assert_eq!(Event::parse("monitoring_b"), Some(Event::Monitoring(1)));
        assert_eq!(Event::parse("monitoring_e"), None);
        assert!(Event::Monitoring(0).weight() > Event::Master(0).weight());
        assert!(Event::Monitoring(0).weight() < Event::EndWarning(0).weight());
    }

    #[test]
    fn every_event_speaks_and_reads_back() {
        let mut events = vec![Event::Recording, Event::BrowserOpen, Event::Connected];
        for deck in 0..4u8 {
            events.extend([
                Event::Playing(deck),
                Event::Paused(deck),
                Event::EndWarning(deck),
                Event::Master(deck),
                Event::Synced(deck),
                Event::Reversed(deck),
                Event::Slipped(deck),
                Event::LoopActive(deck),
                Event::Loaded(deck),
            ]);
            for slot in 0..8u8 {
                events.push(Event::Hotcue(deck, slot));
            }
        }
        for event in events {
            let name = event.name();
            assert_eq!(
                Event::parse(&name),
                Some(event),
                "{name:?} does not read back"
            );
        }
        assert_eq!(Event::parse("playing_e"), None);
        assert_eq!(Event::parse("nearly_over_a"), None);
        assert_eq!(Event::parse("hotcue_0_a"), None);
        assert_eq!(Event::parse("hotcue_9_a"), None);
        assert_eq!(Event::parse("hotcue_1_e"), None);
    }

    #[test]
    fn a_recording_is_a_state_of_the_program_and_a_lamp_answers_it() {
        // The record bus takes the master after processing, whatever the decks do, so «recording» is not a deck
        // event: one name, no letter (owner's report, 01.12).
        assert_eq!(Event::Recording.name(), "recording");
        assert_eq!(Event::parse("recording"), Some(Event::Recording));
        assert_eq!(Event::parse("recording_a"), None);
        // A recording about to be lost has to be seen under a hand that may be on any pad: it outranks what a deck
        // says, and loses only to the end of the record.
        assert!(Event::Recording.weight() > Event::Playing(0).weight());
        assert!(Event::Recording.weight() > Event::Paused(0).weight());
        assert!(Event::Recording.weight() < Event::EndWarning(0).weight());
        assert_eq!(
            Rule::parse("grid1.recording", "red/blink"),
            Some(Ok(Rule {
                organ: "grid1".to_string(),
                event: Event::Recording,
                colour: Colour::Red,
                mode: Blink::Blink,
            }))
        );
    }

    #[test]
    fn the_end_of_the_track_outweighs_the_ordinary_news() {
        // A lamp answers one thing: the warning has to win over "playing", or it is never seen.
        assert!(Event::EndWarning(0).weight() > Event::Paused(0).weight());
        assert!(Event::Paused(0).weight() > Event::Playing(0).weight());
        assert!(Event::Playing(0).weight() > Event::Master(0).weight());
        assert!(Event::Master(0).weight() > Event::Synced(0).weight());
        assert!(Event::Synced(0).weight() > Event::LoopActive(0).weight());
        assert!(Event::LoopActive(0).weight() > Event::BrowserOpen.weight());
    }

    #[test]
    fn a_lamp_rule_is_read_from_its_key_and_value() {
        assert_eq!(
            Rule::parse("grid1.playing_a", "green"),
            Some(Ok(Rule {
                organ: "grid1".to_string(),
                event: Event::Playing(0),
                colour: Colour::Green,
                mode: Blink::Steady,
            }))
        );
        assert_eq!(
            Rule::parse("grid4.end_warning_a", "red/blink"),
            Some(Ok(Rule {
                organ: "grid4".to_string(),
                event: Event::EndWarning(0),
                colour: Colour::Red,
                mode: Blink::Blink,
            })),
            "a lamp that warns has to blink"
        );
        assert_eq!(
            Rule::parse("play2.paused_b", "blue / steady"),
            Some(Ok(Rule {
                organ: "play2".to_string(),
                event: Event::Paused(1),
                colour: Colour::Blue,
                mode: Blink::Steady,
            }))
        );
    }

    #[test]
    fn a_lamp_rule_that_makes_no_sense_is_refused() {
        assert!(matches!(
            Rule::parse("grid1.nearly_over_a", "green"),
            Some(Err(_))
        ));
        assert!(matches!(
            Rule::parse("grid1.playing_a", "chartreuse"),
            Some(Err(_))
        ));
        assert!(matches!(
            Rule::parse("grid1.playing_a", "green/flicker"),
            Some(Err(_))
        ));
        assert_eq!(
            Rule::parse("grid1", "green"),
            None,
            "one word is the palette's, not a lamp's rule"
        );
        // Two words are the palette's, not a lamp's rule.
        assert_eq!(Rule::parse("hotcue", "green"), None);
    }

    #[test]
    fn a_lamp_rule_travels_with_the_profile_lines() {
        assert_eq!(
            Setting::parse("f1.lights.grid1.playing_a", "green/blink"),
            Some(Ok(Setting::Lamp(Rule {
                organ: "grid1".to_string(),
                event: Event::Playing(0),
                colour: Colour::Green,
                mode: Blink::Blink,
            })))
        );
        // The palette's own words stay palette preferences.
        assert_eq!(
            Setting::parse("f1.lights.hotcue", "green"),
            Some(Ok(Setting::Light(LightSetting::Hotcue(Colour::Green))))
        );
    }

    #[test]
    fn a_brightness_above_the_panels_range_is_refused() {
        assert!(matches!(
            Setting::parse("f1.lights.brightness", "128"),
            Some(Err(_))
        ));
        assert!(matches!(
            Setting::parse("f1.lights.brightness", "bright"),
            Some(Err(_))
        ));
    }

    #[test]
    fn a_mode_line_is_read_too_and_a_binding_is_not_a_setting() {
        assert_eq!(
            Setting::parse("f1.modes.shift_lock", "on"),
            Some(Ok(Setting::Mode(ModeSetting::ShiftLock(true))))
        );
        assert_eq!(
            Setting::parse("f1.modes.hide_deck_buttons", "off"),
            Some(Ok(Setting::Mode(ModeSetting::HideDeckButtons(false))))
        );
        assert_eq!(Setting::parse("f1.grid1", "deck_a.hotcue_1"), None);
        assert!(matches!(
            Setting::parse("f1.lights.hotcue", "chartreuse"),
            Some(Err(_))
        ));
        assert!(matches!(
            Setting::parse("f1.lights.sunrise", "red"),
            Some(Err(_))
        ));
    }
}
