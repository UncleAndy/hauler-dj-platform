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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// A preference found in a profile's bindings, which is not a binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// A lighting preference.
    Light(LightSetting),
    /// A behavioural one.
    Mode(ModeSetting),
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
