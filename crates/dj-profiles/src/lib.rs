//! Controller profiles: the `organ = "action"` layout a person gives a device.
//!
//! A profile is data: a file `<data>/hauler-dj/profiles/<family>/<name>.toml` that says what each organ asks for.
//! The family's own default layout is compiled in (a fresh install works before any file exists), and every other
//! profile is a file the person made — duplicated, renamed, edited by hand, carried on a stick (owner's decision,
//! 28.11: "профили — файлами; управлять: добавлять, сохранять, удалять").
//!
//! The right side of a binding is the small closed vocabulary of [`dj_controller_core::Action`]; a spelling this
//! build does not know is an error at load, never a silent dead button.
//!
//! The library is the only place that writes profile files — the settings window and the command line both come
//! through here, so two writers can never disagree about the same file.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use dj_controller_core::Action;
use dj_controller_core::lighting::{LightSetting, Setting};
use dj_controller_core::midi::{
    MidiKind, MidiOrgan, SHIFT_SETTING, parse_lamp_organ, parse_palette_setting, parse_shift_organs,
};
use serde::{Deserialize, Serialize};

mod midi_builtin;

/// One profile: a family, a name, a title for the eye, and the table of bindings.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    /// The file name's stem; the file must agree with this.
    pub name: String,
    /// A human title, shown in the window's profile list.
    pub title: String,
    /// The bindings: organ (`f1.grid1`) → action (`deck_a.hotcue_1`).
    pub bindings: BTreeMap<String, String>,
}

/// Why a profile could not be read or written.
#[derive(Debug)]
pub enum ProfileError {
    /// The folder or file could not be read/written.
    Io(std::io::Error),
    /// The file exists but is not a profile this build understands.
    Parse(String),
    /// The file does not exist.
    NotFound(String),
    /// A binding or the shape of the profile is wrong.
    Invalid(String),
}

impl fmt::Display for ProfileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProfileError::Io(error) => write!(formatter, "profile: {error}"),
            ProfileError::Parse(text) => write!(formatter, "profile: {text}"),
            ProfileError::NotFound(text) => write!(formatter, "profile: {text}"),
            ProfileError::Invalid(text) => write!(formatter, "profile: {text}"),
        }
    }
}

/// Profile files under one root (normally [`dj_pahts::profiles_dir`]).
#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    /// A library over a given root; the folder does not have to exist yet by `save`.
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The family's compiled-in default layout, or `None` for families that ship no default yet.
    #[must_use]
    pub fn builtin(family: &str) -> Option<Profile> {
        match family {
            "f1" => Some(f1_default()),
            "s4mk3" => Some(s4mk3_default()),
            // A generic MIDI controller has no organs until the DJ learns them: the compiled-in layout is an
            // empty, readable starting point, not an invented map that would fire the wrong button.
            "midi" => Some(Profile {
                name: "default".to_string(),
                title: "Generic MIDI: learn an organ and bind it to an action".to_string(),
                bindings: BTreeMap::new(),
            }),
            // The Z1 has no driver in this build yet, so it has no layout to compile in: an honest `None` says so,
            // and the window offers it no profiles rather than an empty one that looks editable.
            _ => None,
        }
    }

    /// A compiled-in profile of a family other than `default` (today the ready MIDI layouts generated from Mixxx
    /// preset facts). `None` for a name that is not built in, so the caller falls back to the file on disk.
    #[must_use]
    pub fn builtin_profile(family: &str, name: &str) -> Option<Profile> {
        if family != "midi" || name == "default" {
            return None;
        }
        midi_builtin::MIDI_PROFILES
            .iter()
            .find(|built| built.name == name)
            .map(|built| Profile {
                name: built.name.to_string(),
                title: built.title.to_string(),
                bindings: built
                    .bindings
                    .iter()
                    .map(|(organ, action)| ((*organ).to_string(), (*action).to_string()))
                    .collect(),
            })
    }

    /// Every compiled-in name of a family, `default` first; for `midi` this is the ready-controller list that
    /// every MIDI device sees in the profile picker.
    #[must_use]
    pub fn builtin_names(family: &str) -> Vec<String> {
        let mut names = vec!["default".to_string()];
        if family == "midi" {
            names.extend(
                midi_builtin::MIDI_PROFILES
                    .iter()
                    .map(|built| built.name.to_string()),
            );
        }
        names
    }

    /// Loads a profile by family and name for the eye; `"default"` is the family's compiled-in layout, another
    /// compiled-in name (`midi` controller layouts) comes from the built-in table, anything else is
    /// `<family>/<name>.toml`.
    pub fn load(&self, family: &str, name: &str) -> Result<Profile, ProfileError> {
        if name == "default" {
            return Self::builtin(family).ok_or_else(|| {
                ProfileError::NotFound(format!("{family} has no default profile yet"))
            });
        }
        if let Some(profile) = Self::builtin_profile(family, name) {
            return Ok(profile);
        }
        if !safe_name(name) {
            return Err(ProfileError::Invalid(format!(
                "the profile name {name:?} is not a plain file name"
            )));
        }
        let file = self.root.join(family).join(format!("{name}.toml"));
        let text = std::fs::read_to_string(&file)
            .map_err(|_error| ProfileError::NotFound(file.display().to_string()))?;
        let mut profile: Profile = toml::from_str(&text)
            .map_err(|error| ProfileError::Parse(format!("{}: {error}", file.display())))?;
        if profile.name != name {
            // The name a person reads is the file's, not a claim inside it.
            profile.name = name.to_string();
        }
        validate_bindings(family, &profile)?;
        Ok(profile)
    }

    /// The names of the profiles a family has on disk: `default` is the compiled-in one and comes first; a file that
    /// happens to be called `default.toml` is ignored, because the built-in profile is not a file (a stale such file
    /// would put "default" into the list twice — owner's report).
    pub fn list(&self, family: &str) -> Result<Vec<String>, ProfileError> {
        let folder = self.root.join(family);
        // Only the files; "default" is the compiled-in profile and is put first at the end (a default.toml is
        // ignored — the built-in is not a file). Sorting before the insert would otherwise push "default" after any
        // name starting with a digit, and the "insert at 0 if not first" fallback added it again (owner's report:
        // two "default" entries).
        let mut names: Vec<String> = Vec::new();
        // A family with no folder yet has nothing but the built-in profile: a missing folder is not an error, it is the
        // first run (the command line used to fail with "No such file or directory" and the window showed no profiles).
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::builtin_names(family));
            }
            Err(error) => return Err(ProfileError::Io(error)),
        };
        for entry in entries {
            let entry = entry.map_err(ProfileError::Io)?;
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "toml")
                && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
                && safe_name(stem)
                && stem != "default"
            {
                names.push(stem.to_string());
            }
        }
        names.sort();
        names.dedup();
        let mut builtins = Self::builtin_names(family);
        if !names.iter().any(|name| name == "default") {
            names.insert(0, "default".to_string());
        }
        let shadowed = names
            .iter()
            .filter(|name| builtins.iter().any(|built| built == *name))
            .cloned()
            .collect::<Vec<_>>();
        names.retain(|name| !shadowed.contains(name));
        builtins.extend(names);
        Ok(builtins)
    }

    /// Writes a profile to `<family>/<name>.toml`, creating the folder when needed.
    pub fn save(&self, family: &str, profile: &Profile) -> Result<PathBuf, ProfileError> {
        if profile.name == "default" || Self::builtin_profile(family, &profile.name).is_some() {
            return Err(ProfileError::Invalid(format!(
                "{} is a compiled-in layout; copy it to a new name instead of writing over it",
                profile.name
            )));
        }
        if !safe_name(&profile.name) {
            return Err(ProfileError::Invalid(format!(
                "the profile name {:?} is not a plain file name",
                profile.name
            )));
        }
        validate_bindings(family, profile)?;
        let folder = self.root.join(family);
        std::fs::create_dir_all(&folder).map_err(ProfileError::Io)?;
        let text =
            toml::to_string(profile).map_err(|error| ProfileError::Parse(error.to_string()))?;
        let file = folder.join(format!("{}.toml", profile.name));
        std::fs::write(&file, text).map_err(ProfileError::Io)?;
        Ok(file)
    }

    /// Copies one profile to a new name (both on disk; `default` is never written over — the copy of a compiled-in
    /// default is a real file with a new name, built from the compiled-in layout).
    pub fn copy(&self, family: &str, from: &str, to: &str) -> Result<PathBuf, ProfileError> {
        if !safe_name(to) {
            return Err(ProfileError::Invalid(format!(
                "the profile name {to:?} is not a plain file name"
            )));
        }
        if from == to {
            return Err(ProfileError::Invalid(format!("{from} is already {from}")));
        }
        let mut profile = self.load(family, from)?;
        profile.name = to.to_string();
        self.save(family, &profile)
    }

    /// Removes a profile file; the compiled-in `default` cannot be removed.
    pub fn remove(&self, family: &str, name: &str) -> Result<(), ProfileError> {
        if name == "default" || Self::builtin_profile(family, name).is_some() {
            return Err(ProfileError::Invalid(format!(
                "the compiled-in layout {name} cannot be removed"
            )));
        }
        if !safe_name(name) {
            return Err(ProfileError::Invalid(format!(
                "the profile name {name:?} is not a plain file name"
            )));
        }
        let file = self.root.join(family).join(format!("{name}.toml"));
        std::fs::remove_file(&file).map_err(ProfileError::Io)
    }
}

/// A name that is safe as a file name and predictable to type: letters, digits, `-` and `_`, no dots.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Every line's right-hand side must be something this build knows; a typo must fail the load.
///
/// A profile carries two kinds of line: bindings (a key of the panel to what the engine does) and the controller's own
/// preferences (`f1.lights.hotcue = green`). Both are read here with the same strictness — a misspelled colour is a
/// typo like a misspelled action, not a line to skip quietly.
fn validate_bindings(family: &str, profile: &Profile) -> Result<(), ProfileError> {
    let layer_count = profile
        .bindings
        .get("midi.layers")
        .and_then(|value| value.trim().parse::<u8>().ok())
        .filter(|count| (1..=8).contains(count))
        .unwrap_or(0);
    let layer_count = if profile.bindings.contains_key("midi.layers") {
        layer_count
    } else {
        1
    };
    let layer_select = profile
        .bindings
        .get("midi.layer_select")
        .map(|value| MidiOrgan::parse(value.trim()));
    for (organ, action) in &profile.bindings {
        if organ.trim().is_empty() {
            return Err(ProfileError::Invalid(format!(
                "{}: an organ is empty",
                profile.name
            )));
        }
        if family == "midi" {
            // A MIDI profile carries bound organs (`midi.ch1.cc.7 = deck_a.play`), the Shift organ
            // (`midi.shift = midi.ch1.note.60`), Lamp rules (`midi.lights.ch1.note.60.playing_a = green/blink`)
            // and the colour palette (`midi.lights.colours.red = value:5`). Anything else is a typo: a line that
            // silently does nothing is the failure this strictness exists to prevent.
            if let Some(palette) = parse_palette_setting(organ, action) {
                if let Err(why) = palette {
                    return Err(ProfileError::Invalid(format!("{}: {why}", profile.name)));
                }
                continue;
            }
            if let Some(rest) = organ.strip_prefix("midi.pair14.") {
                let valid = match (
                    MidiOrgan::parse(&format!("midi.{rest}")),
                    MidiOrgan::parse(action.trim()),
                ) {
                    (Some(lsb), Some(msb)) => {
                        lsb != msb
                            && lsb.channel.is_some()
                            && lsb.channel == msb.channel
                            && matches!(lsb.kind, MidiKind::ControlChange(_))
                            && matches!(msb.kind, MidiKind::ControlChange(_))
                            && profile.bindings.contains_key(&msb.name())
                    }
                    _ => false,
                };
                if !valid {
                    return Err(ProfileError::Invalid(format!(
                        "{}: {organ} = {action:?} is not a MIDI 14-bit CC pair (lsb organ = msb organ, both bound)",
                        profile.name
                    )));
                }
                continue;
            }
            if organ == "midi.layer_select" {
                if !matches!(layer_select, Some(Some(_))) || layer_count < 2 {
                    return Err(ProfileError::Invalid(format!(
                        "{}: midi.layer_select = {action:?} needs a MIDI organ and midi.layers >= 2",
                        profile.name
                    )));
                }
                continue;
            }
            if organ == "midi.layers" {
                if !(1..=8).contains(&layer_count) || layer_select.is_none() && layer_count > 1 {
                    return Err(ProfileError::Invalid(format!(
                        "{}: midi.layers = {action:?} wants 1..8 and a layer_select when > 1",
                        profile.name
                    )));
                }
                continue;
            }
            if let Some(rest) = organ.strip_prefix("midi.layer") {
                let Some((number, rest)) = rest.split_once('.') else {
                    return Err(ProfileError::Invalid(format!(
                        "{}: {organ} = {action:?} is not midi.layerN.<organ>",
                        profile.name
                    )));
                };
                let number: u8 = number.parse().map_err(|_| {
                    ProfileError::Invalid(format!(
                        "{}: {organ} = {action:?} has no layer number",
                        profile.name
                    ))
                })?;
                if number >= layer_count || layer_count < 2 {
                    return Err(ProfileError::Invalid(format!(
                        "{}: {} names layer {number}, but midi.layers is {layer_count}",
                        profile.name, organ
                    )));
                }
                let stripped = format!("midi.{rest}");
                if MidiOrgan::parse(&stripped).is_none() || Action::parse(action).is_none() {
                    return Err(ProfileError::Invalid(format!(
                        "{}: {organ} = {action:?} is not a MIDI organ bound to an action",
                        profile.name
                    )));
                }
                continue;
            }
            if let Some(rest) = organ.strip_prefix("midi.lights.layer") {
                let Some((number, rest)) = rest.split_once('.') else {
                    return Err(ProfileError::Invalid(format!(
                        "{}: {organ} = {action:?} is not midi.lights.layerN.<organ>.<event>",
                        profile.name
                    )));
                };
                let number: u8 = number.parse().map_err(|_| {
                    ProfileError::Invalid(format!(
                        "{}: {organ} = {action:?} has no layer number",
                        profile.name
                    ))
                })?;
                if number >= layer_count || layer_count < 2 {
                    return Err(ProfileError::Invalid(format!(
                        "{}: {} names layer {number}, but midi.layers is {layer_count}",
                        profile.name, organ
                    )));
                }
                let stripped = format!("midi.lights.{rest}");
                match Setting::parse(&stripped, action) {
                    Some(Ok(Setting::Lamp(rule))) => {
                        if parse_lamp_organ(&rule.organ).is_none() {
                            return Err(ProfileError::Invalid(format!(
                                "{}: {organ} is not a MIDI lamp organ",
                                profile.name
                            )));
                        }
                        continue;
                    }
                    Some(Ok(Setting::Value(rule))) => {
                        if parse_lamp_organ(&rule.organ).is_none() {
                            return Err(ProfileError::Invalid(format!(
                                "{}: {organ} is not a MIDI value lamp organ",
                                profile.name
                            )));
                        }
                        continue;
                    }
                    _ => {
                        return Err(ProfileError::Invalid(format!(
                            "{}: {organ} = {action:?} is not a layered MIDI lamp rule",
                            profile.name
                        )));
                    }
                }
            }
            if organ == SHIFT_SETTING {
                if parse_shift_organs(action).is_none() {
                    return Err(ProfileError::Invalid(format!(
                        "{}: {SHIFT_SETTING} = {action:?} is not a MIDI organ",
                        profile.name
                    )));
                }
                continue;
            }
            if organ.starts_with("midi.lights.") {
                match Setting::parse(organ, action) {
                    Some(Ok(Setting::Lamp(rule))) => {
                        if parse_lamp_organ(&rule.organ).is_none() {
                            return Err(ProfileError::Invalid(format!(
                                "{}: {:?} is not a MIDI lamp organ (ch1..16.note/cc.N expected)",
                                profile.name, rule.organ
                            )));
                        }
                        continue;
                    }
                    Some(Ok(Setting::Light(LightSetting::RefreshMs(_)))) => continue,
                    Some(Ok(Setting::Value(rule))) => {
                        if parse_lamp_organ(&rule.organ).is_none() {
                            return Err(ProfileError::Invalid(format!(
                                "{}: {:?} is not a MIDI lamp organ (ch1..16.note/cc.N expected)",
                                profile.name, rule.organ
                            )));
                        }
                        continue;
                    }
                    _ => {
                        return Err(ProfileError::Invalid(format!(
                            "{}: {organ} = {action:?} is not a MIDI lamp rule (lights.<ch1..16.note|cc.N>.<event>) or midi.lights.refresh_ms",
                            profile.name
                        )));
                    }
                }
            }
            if MidiOrgan::parse(organ).is_none() {
                return Err(ProfileError::Invalid(format!(
                    "{}: {organ:?} is not a MIDI organ this build knows",
                    profile.name
                )));
            }
            if Action::parse(action).is_none() {
                return Err(ProfileError::Invalid(format!(
                    "{}: {organ} = {action:?} is not an action this build knows",
                    profile.name
                )));
            }
            continue;
        }
        if let Some(setting) = Setting::parse(organ, action) {
            if let Err(why) = setting {
                return Err(ProfileError::Invalid(format!("{}: {why}", profile.name)));
            }
            continue;
        }
        if Action::parse(action).is_none() {
            return Err(ProfileError::Invalid(format!(
                "{}: {organ} = {action:?} is not an action this build knows",
                profile.name
            )));
        }
    }
    Ok(())
}

/// The S4 MK3's compiled-in layout: one line per control the panel's protocol names (docs/hardware/s4mk3/inputs.md),
/// each doing what that control is for.
///
/// A profile is a person's own layout of a device, and every device deserves one — the same file format, the same
/// commands, the same window. The service still reads the S4's keys through its compiled-in mapping: this layout is
/// what the editor shows and what a saved copy starts from, and turning the service onto it is its own step.
fn s4mk3_default() -> Profile {
    let mut profile = Profile {
        name: "default".to_string(),
        title: "The first layout: transport and hotcues on A/B, the mixer's channels, the browser"
            .to_string(),
        bindings: BTreeMap::new(),
    };
    for deck in ["a", "b"] {
        let organ = |what: &str| format!("s4mk3.deck_{deck}.{what}");
        let action = |what: &str| format!("deck_{deck}.{what}");
        for what in ["play_pause", "cue", "sync", "master", "reverse", "slip"] {
            // The transport keys keep their own meaning: the panel's PLAY toggles, and so does the action it names.
            let named = if what == "play_pause" { "play" } else { what };
            profile.bindings.insert(organ(what), action(named));
        }
        for slot in 1..=8 {
            profile.bindings.insert(
                organ(&format!("hotcue{slot}")),
                action(&format!("hotcue_{slot}")),
            );
        }
    }
    // The mixer: four channel faders and their headphone buttons, two channels of equaliser, the crossfader.
    for letter in ["a", "b", "c", "d"] {
        profile.bindings.insert(
            format!("s4mk3.channel_{letter}.fader"),
            format!("channel_fader_{letter}"),
        );
        profile.bindings.insert(
            format!("s4mk3.channel_{letter}.pfl"),
            format!("channel_cue_{letter}"),
        );
    }
    for letter in ["a", "b"] {
        for band in ["low", "mid", "high"] {
            profile.bindings.insert(
                format!("s4mk3.channel_{letter}.eq_{band}"),
                format!("channel_eq_{band}_{letter}"),
            );
        }
    }
    profile.bindings.insert(
        "s4mk3.mixer.crossfader".to_string(),
        "crossfader".to_string(),
    );
    // The browser's keys and both knobs: the panel's VIEW toggles the list, either knob walks the rows, its press loads
    // the row under the cursor into a stopped deck on its own side, and with Shift the same knobs walk the rail. The
    // driver already turns a relative field into a direction, so these are ordinary keys (owner's instruction, 29.11).
    for (organ, action) in [
        ("panel.view", "browser_show"),
        ("panel.encoder", "browser_step"),
        ("panel.encoder_right", "browser_step"),
        ("shift+panel.encoder", "browser_place_step"),
        ("shift+panel.encoder_right", "browser_place_step"),
        ("panel.encoder_press", "load_stopped_left"),
        ("panel.encoder_press_right", "load_stopped_right"),
    ] {
        profile
            .bindings
            .insert(format!("s4mk3.{organ}"), action.to_string());
    }
    // The tempo fader and the jog's moves stay out of the profile on purpose: their value is a travel, not a position,
    // and a line for them would promise what the service cannot keep.
    profile
}

/// The F1's compiled-in layout: the same mapping the first builds wrote in code, now data.
fn f1_default() -> Profile {
    let mut profile = Profile {
        name: "default".to_string(),
        title: "The first layout: hotcues on A/B, transport, faders, phones and master".to_string(),
        bindings: BTreeMap::new(),
    };
    for slot in 1..=8 {
        profile
            .bindings
            .insert(format!("f1.grid{slot}"), format!("deck_a.hotcue_{slot}"));
    }
    for slot in 1..=8 {
        profile.bindings.insert(
            format!("f1.grid{}", slot + 8),
            format!("deck_b.hotcue_{slot}"),
        );
    }
    for (deck, letter) in [("1", "a"), ("2", "b"), ("3", "c"), ("4", "d")] {
        profile
            .bindings
            .insert(format!("f1.play{deck}"), format!("deck_{letter}.play"));
    }
    profile
        .bindings
        .insert("f1.fader1".to_string(), "channel_fader_a".to_string());
    profile
        .bindings
        .insert("f1.fader2".to_string(), "channel_fader_b".to_string());
    profile
        .bindings
        .insert("f1.fader3".to_string(), "channel_fader_c".to_string());
    profile
        .bindings
        .insert("f1.fader4".to_string(), "channel_fader_d".to_string());
    profile
        .bindings
        .insert("f1.knob1".to_string(), "cue_gain".to_string());
    profile
        .bindings
        .insert("f1.knob2".to_string(), "cue_mix".to_string());
    profile
        .bindings
        .insert("f1.knob3".to_string(), "master_gain".to_string());
    profile
        .bindings
        .insert("f1.encoder".to_string(), "browser_step".to_string());
    profile
        .bindings
        .insert("f1.select_push".to_string(), "browser_show".to_string());
    profile
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch() -> PathBuf {
        // A folder per test: the tests run side by side, and one clearing the folder while another writes into it made
        // `save` succeed into a file that was already gone.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("dj-profiles-test-{}-{serial}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap_or_default();
        dir
    }

    #[test]
    fn the_f1_default_is_the_first_layout_and_loads_without_a_file() {
        let library = Library::new(scratch());
        let profile = library
            .load("f1", "default")
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(profile.bindings.len(), 8 + 8 + 4 + 4 + 3 + 2);
        assert_eq!(profile.bindings["f1.grid1"], "deck_a.hotcue_1");
        assert_eq!(profile.bindings["f1.grid9"], "deck_b.hotcue_1");
        assert_eq!(profile.bindings["f1.play4"], "deck_d.play");
        assert_eq!(profile.bindings["f1.knob3"], "master_gain");
    }

    #[test]
    fn a_saved_profile_round_trips_and_list_names_it() {
        let library = Library::new(scratch());
        let profile = library
            .load("f1", "default")
            .unwrap_or_else(|error| panic!("{error}"));
        let copy = library
            .copy("f1", "default", "fx-bank")
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(copy.is_file());
        let names = library.list("f1").unwrap_or_else(|error| panic!("{error}"));
        assert!(names.contains(&"fx-bank".to_string()), "{names:?}");
        let loaded = library
            .load("f1", "fx-bank")
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(loaded.bindings, profile.bindings);
        assert_eq!(loaded.name, "fx-bank");
        library
            .remove("f1", "fx-bank")
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(!copy.exists());
        assert!(library.load("f1", "fx-bank").is_err());
    }

    #[test]
    fn a_typo_in_a_binding_fails_the_load() {
        let library = Library::new(scratch());
        let mut profile = library
            .load("f1", "default")
            .unwrap_or_else(|error| panic!("{error}"));
        profile.name = "broken".to_string();
        profile
            .bindings
            .insert("f1.grid1".to_string(), "deck_x_hotcue_1".to_string());
        assert!(library.save("f1", &profile).is_err());
    }

    #[test]
    fn every_family_with_a_driver_has_a_layout_of_its_own() {
        // The profile system is the same for every controller: a family with a driver has a compiled-in layout the
        // editor can open and a person can copy under a name of their own (owner's instruction, 29.11).
        for family in ["f1", "s4mk3"] {
            let layout = Library::builtin(family)
                .unwrap_or_else(|| panic!("{family} has no compiled-in layout"));
            assert_eq!(layout.name, "default");
            assert!(
                layout.bindings.len() > 10,
                "{family}'s layout names too few controls: {}",
                layout.bindings.len()
            );
            for (organ, action) in &layout.bindings {
                assert!(
                    organ.starts_with(family),
                    "{family}: the organ {organ} belongs to another family"
                );
                assert!(
                    Action::parse(action).is_some() || Setting::parse(organ, action).is_some(),
                    "{family}: {organ} = {action} is not something this build does"
                );
            }
        }
        assert!(
            Library::builtin("z1").is_none(),
            "the Z1 has no driver, so it cannot claim a layout yet"
        );
    }

    #[test]
    fn a_profile_keeps_its_lighting_and_mode_lines() {
        let library = Library::new(scratch());
        let mut profile = library
            .load("f1", "default")
            .unwrap_or_else(|error| panic!("{error}"));
        profile.name = "lamped".to_string();
        for (key, value) in [
            ("f1.lights.hotcue", "green"),
            ("f1.lights.loop", "yellow"),
            ("f1.lights.resting", "off"),
            ("f1.lights.brightness", "18"),
            ("f1.lights.night", "on"),
            ("f1.modes.shift_lock", "on"),
        ] {
            profile.bindings.insert(key.to_string(), value.to_string());
        }
        library
            .save("f1", &profile)
            .unwrap_or_else(|error| panic!("{error}"));
        let back = library
            .load("f1", "lamped")
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            back.bindings.get("f1.lights.hotcue").map(String::as_str),
            Some("green"),
            "a preference is a line like a binding"
        );
        assert_eq!(
            back.bindings.get("f1.modes.shift_lock").map(String::as_str),
            Some("on")
        );
    }

    #[test]
    fn the_s4_layout_keeps_only_what_the_service_can_honour() {
        let Some(layout) = Library::builtin("s4mk3") else {
            panic!("the S4 has no committed layout");
        };
        // The browser's keys and both knobs are the profile's.
        for organ in [
            "s4mk3.panel.view",
            "s4mk3.panel.encoder",
            "s4mk3.panel.encoder_right",
            "s4mk3.panel.encoder_press",
            "s4mk3.panel.encoder_press_right",
            "s4mk3.shift+panel.encoder",
        ] {
            assert!(
                layout.bindings.contains_key(organ),
                "the S4's layout does not name {organ}"
            );
        }
        // The tempo faders and the jogs are not: their value is a travel, and a profile line would promise what the
        // service cannot keep.
        for organ in layout.bindings.keys() {
            assert!(
                !organ.ends_with(".tempo"),
                "the S4's layout promises the tempo fader, which the service reads as a travel"
            );
            assert!(
                !organ.ends_with(".move") && !organ.ends_with(".loop"),
                "{organ} is a jog control and cannot be a profile line"
            );
        }
    }

    #[test]
    fn an_s4_profile_is_copied_like_an_f1_one() {
        let library = Library::new(scratch());
        let copy = library
            .copy("s4mk3", "default", "two-decks")
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(copy.is_file());
        let back = library
            .load("s4mk3", "two-decks")
            .unwrap_or_else(|error| panic!("{error}"));
        let builtin = Library::builtin("s4mk3").unwrap_or_else(|| panic!("no layout"));
        assert_eq!(
            back.bindings.len(),
            builtin.bindings.len(),
            "a copy lost lines on the way to the file"
        );
        let names = library
            .list("s4mk3")
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(names.contains(&"default".to_string()), "{names:?}");
        assert!(names.contains(&"two-decks".to_string()), "{names:?}");
    }

    #[test]
    fn a_typo_in_a_lighting_line_fails_the_load() {
        let library = Library::new(scratch());
        let mut profile = library
            .load("f1", "default")
            .unwrap_or_else(|error| panic!("{error}"));
        profile.name = "broken-lamp".to_string();
        profile
            .bindings
            .insert("f1.lights.hotcue".to_string(), "chartreuse".to_string());
        assert!(
            library.save("f1", &profile).is_err(),
            "a colour this build does not know is a typo, not a colour"
        );
    }

    #[test]
    fn every_ready_midi_layout_loads_lists_and_copies() {
        let library = Library::new(scratch());
        let names = library
            .list("midi")
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(names.first().map(String::as_str), Some("default"));
        let builtins = Library::builtin_names("midi");
        assert!(
            builtins.len() > 20,
            "too few ready MIDI layouts: {}",
            builtins.len()
        );
        for name in &builtins[1..] {
            assert!(names.contains(name), "{name} is missing from the list");
            let profile = library
                .load("midi", name)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(!profile.bindings.is_empty(), "{name} has no bindings");
            for (organ, action) in &profile.bindings {
                if organ.starts_with("midi.lights.colours.") {
                    assert!(
                        matches!(parse_palette_setting(organ, action), Some(Ok(_))),
                        "{name}: {organ} = {action} is not a palette line"
                    );
                } else if organ == "midi.lights.refresh_ms" {
                    assert!(
                        matches!(
                            Setting::parse(organ, action),
                            Some(Ok(Setting::Light(LightSetting::RefreshMs(_))))
                        ),
                        "{name}: {organ} = {action} is not a refresh setting"
                    );
                } else if organ.starts_with("midi.lights.") {
                    let lamp_organ = match Setting::parse(organ, action) {
                        Some(Ok(Setting::Lamp(rule))) => rule.organ,
                        Some(Ok(Setting::Value(rule))) => rule.organ,
                        other => {
                            panic!("{name}: {organ} = {action} is not a lamp rule ({other:?})")
                        }
                    };
                    assert!(
                        parse_lamp_organ(&lamp_organ).is_some(),
                        "{name}: {organ} names no MIDI lamp organ"
                    );
                } else if let Some(rest) = organ.strip_prefix("midi.pair14.") {
                    let lsb = MidiOrgan::parse(&format!("midi.{rest}"));
                    let msb = MidiOrgan::parse(action.trim());
                    assert!(
                        lsb.is_some() && msb.is_some(),
                        "{name}: {organ} = {action} is not a pair of MIDI organs"
                    );
                } else {
                    assert!(
                        organ.starts_with("midi.ch"),
                        "{name}: {organ} is not a MIDI organ"
                    );
                    assert!(
                        Action::parse(action).is_some(),
                        "{name}: {organ} = {action} is not an action"
                    );
                }
            }
        }
        let one = &builtins[1];
        let copy = library
            .copy("midi", one, "my-layout")
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(copy.is_file());
        let mut profile = library
            .load("midi", one)
            .unwrap_or_else(|error| panic!("{error}"));
        profile.name = one.clone();
        assert!(
            library.save("midi", &profile).is_err(),
            "a ready layout was overwritten by save"
        );
        assert!(library.remove("midi", one).is_err());
    }

    #[test]
    fn the_midi_family_ships_an_empty_default_and_accepts_midi_organs() {
        let library = Library::new(scratch());
        let builtin = library
            .load("midi", "default")
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(builtin.bindings.is_empty());
        let mut profile = Profile {
            name: "pad".to_string(),
            title: String::new(),
            bindings: BTreeMap::new(),
        };
        profile
            .bindings
            .insert("midi.ch1.note.60".to_string(), "deck_a.play".to_string());
        profile
            .bindings
            .insert("midi.any.cc.7".to_string(), "channel_fader_b".to_string());
        profile
            .bindings
            .insert("midi.shift".to_string(), "midi.ch1.note.61".to_string());
        library
            .save("midi", &profile)
            .unwrap_or_else(|error| panic!("{error}"));
        let back = library
            .load("midi", "pad")
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(back.bindings.len(), 3);
    }

    #[test]
    fn a_midi_profile_refuses_a_typo_in_an_organ_or_in_its_shift() {
        let library = Library::new(scratch());
        for (organ, value) in [
            ("midi.ch1.note.128", "deck_a.play"),
            ("midi.ch1.cc.7", "deck_x.play"),
            ("midi.shift", "deck_a.play"),
            ("midi.lights.hotcue", "green"),
        ] {
            let mut profile = Profile {
                name: "broken".to_string(),
                title: String::new(),
                bindings: BTreeMap::new(),
            };
            profile
                .bindings
                .insert(organ.to_string(), value.to_string());
            assert!(
                library.save("midi", &profile).is_err(),
                "{organ} = {value} was accepted"
            );
        }
    }

    #[test]
    fn a_midi_profile_keeps_lamp_rules_and_the_colour_palette() {
        let library = Library::new(scratch());
        let mut profile = Profile {
            name: "lit".to_string(),
            title: String::new(),
            bindings: BTreeMap::new(),
        };
        for (key, value) in [
            ("midi.ch1.note.60", "deck_a.play"),
            ("midi.lights.ch1.note.60.playing_a", "green/blink"),
            ("midi.lights.ch1.cc.7.monitoring_a", "off"),
            ("midi.lights.colours.off", "value:4"),
            ("midi.lights.colours.red", "status-16 control+36 value:127"),
            ("midi.lights.colours.green", "value:21"),
        ] {
            profile.bindings.insert(key.to_string(), value.to_string());
        }
        library
            .save("midi", &profile)
            .unwrap_or_else(|error| panic!("{error}"));
        let back = library
            .load("midi", "lit")
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            back.bindings
                .get("midi.lights.ch1.note.60.playing_a")
                .map(String::as_str),
            Some("green/blink")
        );
        assert_eq!(
            back.bindings
                .get("midi.lights.colours.red")
                .map(String::as_str),
            Some("status-16 control+36 value:127")
        );
        assert_eq!(
            back.bindings
                .get("midi.lights.colours.off")
                .map(String::as_str),
            Some("value:4")
        );
    }

    #[test]
    fn a_midi_lamp_rule_or_palette_typo_fails_the_load() {
        let library = Library::new(scratch());
        for (organ, value) in [
            ("midi.lights.midi.ch1.note.60.playing_a", "green"),
            ("midi.lights.any.note.60.playing_a", "green"),
            ("midi.lights.ch1.pb.playing_a", "green"),
            ("midi.lights.ch1.pc.5.playing_a", "green"),
            ("midi.lights.ch1.note.60.playing_e", "green"),
            ("midi.lights.ch1.note.60.playing_a", "chartreuse"),
            ("midi.lights.ch1.note.60.playing_a", "green/fast"),
            ("midi.lights.colours.chartreuse", "value:5"),
            ("midi.lights.colours.red", "value:128"),
            ("midi.lights.colours.red", "control+"),
            ("midi.lights.colours.red", ""),
        ] {
            let mut profile = Profile {
                name: "broken".to_string(),
                title: String::new(),
                bindings: BTreeMap::new(),
            };
            profile
                .bindings
                .insert(organ.to_string(), value.to_string());
            assert!(
                library.save("midi", &profile).is_err(),
                "{organ} = {value} was accepted"
            );
        }
    }

    #[test]
    fn default_cannot_be_removed_and_bad_names_are_refused() {
        let library = Library::new(scratch());
        assert!(library.remove("f1", "default").is_err());
        assert!(library.remove("f1", ".. / evil").is_err());
        assert!(library.save("f1", &Profile::default()).is_err());
    }
}
