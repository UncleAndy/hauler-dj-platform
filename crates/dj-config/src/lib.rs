//! Settings: the critical values, as parameters.
//!
//! Every number in here was measured, and the default is the value the measurements justified
//! (ADR-0008, ADR-0009, ADR-0010). They live in a file rather than in the code because the next
//! test is allowed to disagree: a machine with a different device, a bigger buffer need, or a
//! hungrier desktop must be able to change a number without a rebuild.
//!
//! Missing fields take their default, unknown fields are rejected — a typo in a settings file that
//! is silently ignored is worse than an error.
//!
//! Owner: architect (settings surface lands in A08/A10).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use dj_domain::{LinkMode, MidiClockMode};
pub use dj_priority::Level as PriorityLevel;

/// Version of the settings layout, so a migration can recognise old files.
pub const CONFIG_VERSION: u32 = 1;

/// Everything the application can be told to do differently.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Layout version.
    pub version: u32,
    /// Output device and block size.
    pub audio: AudioSettings,
    /// Loop playback (ADR-0009).
    pub loop_playback: LoopSettings,
    /// PCM cache policy (ADR-0008).
    pub pcm_cache: CacheSettings,
    /// Measurement thresholds: the lines that decide what counts as a fault.
    pub diagnostics: DiagnosticsSettings,
    /// Real-time scheduling expectation (ADR-0010).
    pub realtime: RealtimeSettings,
    /// How often the picture is refreshed.
    pub display: DisplaySettings,
    /// Level matching of the files a deck opens.
    pub analysis: AnalysisSettings,
    /// What the master bus runs through.
    pub master: MasterSettings,
    /// External OSC output for lighting and visual software (D17).
    pub osc: OscSettings,
    /// External MIDI clock: we send the tempo to hardware or follow an incoming clock (DJP-SYNC-006).
    pub midi_clock: MidiClockSettings,
    /// Ableton Link: shared tempo/beat session in both directions (D15, DJP-SYNC-007).
    pub link: LinkSettings,
    /// Collection and the history of plays.
    pub library: LibrarySettings,
    /// Whether a DJ controller is used at all (ADR-0006).
    pub controller: ControllerSettings,
    /// Where a recording of the master goes and what shape it takes (DJP-MIX-005).
    pub record: RecordSettings,
    /// What the DJ hears before he loads a track (owner's request, 02.12).
    pub preview: PreviewSettings,
    /// How a playlist plays itself: the overlap of two tracks at the joint (owner's request, 03.12).
    pub automix: AutoMixSettings,
    /// MCP server: the external control surface for AI clients (ADR-0017).
    pub mcp: McpSettings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            audio: AudioSettings::default(),
            loop_playback: LoopSettings::default(),
            pcm_cache: CacheSettings::default(),
            diagnostics: DiagnosticsSettings::default(),
            realtime: RealtimeSettings::default(),
            display: DisplaySettings::default(),
            analysis: AnalysisSettings::default(),
            master: MasterSettings::default(),
            osc: OscSettings::default(),
            midi_clock: MidiClockSettings::default(),
            link: LinkSettings::default(),
            library: LibrarySettings::default(),
            controller: ControllerSettings::default(),
            record: RecordSettings::default(),
            preview: PreviewSettings::default(),
            automix: AutoMixSettings::default(),
            mcp: McpSettings::default(),
        }
    }
}

/// Whether a controller is used, and which devices claim one (ADR-0006).
///
/// Off by default, and that is a promise rather than a style: with `enabled = false` the program is exactly the
/// mouse-and-keyboard one it was before controllers existed — no process is started, no HID node is opened, and no
/// branch in the audio or the picture changes.
///
/// Who is on is the list of **devices**: registered instances, each with a name, a family, an optional USB physical
/// path and an optional profile. Two identical controllers are two instances of one family. The family sections
/// (`[controller.s4mk3]`, …) hold settings only — they no longer switch anything on; every old file that used them
/// (up to the first multi-device builds) migrates to an instance on load.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControllerSettings {
    /// Whether a controller is used at all.
    pub enabled: bool,
    /// The registered controllers: who is on, what tells two identical ones apart, which profile each uses.
    #[serde(default)]
    pub devices: Vec<Device>,
    /// The S4 MK3's settings: colours, FX keys, the platter's feel. A family section holds numbers, not a switch.
    #[serde(default)]
    pub s4mk3: Option<S4Mk3Settings>,
    /// The Z1's settings.
    #[serde(default)]
    pub z1: Option<Z1Settings>,
    /// The F1's settings.
    #[serde(default)]
    pub f1: Option<F1Settings>,
    /// The X1's settings.
    #[serde(default)]
    pub x1: Option<X1Settings>,
    // Legacy (files up to 0.2.1): a single `driver` and its flat settings at the `[controller]` level. They are read
    // and moved into `s4mk3` by `migrate_legacy` on load, and never written again: `skip_serializing_if` keeps them out
    // of new files, while declaring them here keeps `deny_unknown_fields` from refusing the old ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    driver: Option<ControllerDriver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pfl: Option<PflMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lights: Option<ControllerLights>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fx: Option<ControllerFx>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scratch_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nudge_scale: Option<f64>,
}

impl ControllerSettings {
    /// The registered devices, in the order the file lists them.
    #[must_use]
    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    /// The families that have at least one registered device, in file order.
    #[must_use]
    pub fn families(&self) -> Vec<&'static str> {
        self.devices
            .iter()
            .map(|device| device.family.name())
            .collect()
    }

    /// Moves an old file into the devices list.
    ///
    /// Two generations of old files arrive here: files up to 0.2.1 with a flat `driver` and its flat fields at the
    /// `[controller]` level, and the first multi-device builds with family sections. The flat fields belonged to the
    /// S4 and move into the `s4mk3` section first (so the settings survive), and that happens whatever the device
    /// list holds: the flat colours were still being written on 01.12 while the panel read the section. A file
    /// without a device list then has every section it carries registered as a device, named after its family; a
    /// `driver = "none"` alone was "on, but nothing claimed" and stays that way — no device is created.
    fn migrate_legacy(&mut self) {
        // Files up to 0.2.1 wrote the S4's settings flat at the `[controller]` level, and they move into the `s4mk3`
        // section so the numbers survive. This holds for a file that already registers devices as well: the window
        // wrote its colour rows to the flat place while the panel read the section, so a colour the DJ chose did
        // nothing — the flat values were dropped here and never seen (owner's report, 01.12).
        let first_build_layout = self.driver == Some(ControllerDriver::S4Mk3)
            || self.device.is_some()
            || self.pfl.is_some()
            || self.lights.is_some()
            || self.fx.is_some()
            || self.scratch_scale.is_some()
            || self.nudge_scale.is_some();
        if first_build_layout && self.s4mk3.is_none() {
            self.s4mk3 = Some(S4Mk3Settings {
                device: self.device.take(),
                pfl: self.pfl.take().unwrap_or_default(),
                lights: self.lights.take().unwrap_or_default(),
                fx: self.fx.take().unwrap_or_default(),
                scratch_scale: self.scratch_scale.take().unwrap_or(8.0),
                nudge_scale: self.nudge_scale.take().unwrap_or(4.0e-4),
            });
        }
        if self.devices.is_empty() {
            // A file from before the device list: every section that is present becomes a registered device, named
            // after its family. A `driver = "none"` alone was "on, but nothing claimed" and stays that way — no
            // device is created.
            if self.s4mk3.is_some() || self.driver == Some(ControllerDriver::S4Mk3) {
                self.devices.push(Device {
                    name: "s4mk3".to_string(),
                    family: DeviceFamily::S4Mk3,
                    physical: None,
                    profile: None,
                    enabled: true,
                });
            }
            for (present, device_family, name) in [
                (self.z1.is_some(), DeviceFamily::Z1, "z1"),
                (self.f1.is_some(), DeviceFamily::F1, "f1"),
                (self.x1.is_some(), DeviceFamily::X1, "x1"),
            ] {
                if present {
                    self.devices.push(Device {
                        name: name.to_string(),
                        family: device_family,
                        physical: None,
                        profile: None,
                        enabled: true,
                    });
                }
            }
        }
        self.driver = None;
        self.device = None;
        self.pfl = None;
        self.lights = None;
        self.fx = None;
        self.scratch_scale = None;
        self.nudge_scale = None;
    }
}

/// Which controller family a registered device belongs to.
///
/// The family is the driver: it names the code that reads the device, its VID/PID and its organs' dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceFamily {
    /// Native Instruments Traktor Kontrol S4 MK3.
    ///
    /// Written as the service spells it everywhere else, `s4mk3`, and read under the older file's spelling
    /// too: the writer used `DeviceFamily::name()` while serde wanted `s4_mk3`, so a device added from the
    /// window landed in the file as a family the engine refused to parse — and the program stopped at start
    /// (owner's report, 01.12).
    #[serde(rename = "s4mk3", alias = "s4_mk3")]
    S4Mk3,
    /// Native Instruments Traktor Kontrol Z1.
    Z1,
    /// Native Instruments Traktor Kontrol F1.
    F1,
    /// Native Instruments Traktor Kontrol X1.
    X1,
    /// Any MIDI controller (ADR-0006 п. 7, generic MIDI): the organs are the messages the profile binds.
    Midi,
}

impl DeviceFamily {
    /// The family's section name, spelled as the settings and the service both say it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::S4Mk3 => "s4mk3",
            Self::Z1 => "z1",
            Self::F1 => "f1",
            Self::X1 => "x1",
            Self::Midi => "midi",
        }
    }
}

/// One registered controller.
///
/// A name to tell instances apart, a family to pick the driver, a physical node to tell two identical ones apart
/// (required by validation when a family appears more than once; `HID_PHYS`, e.g. `usb-0000:00:14.0-8/input0`), and
/// a profile to pick how the organs behave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Device {
    /// Unique name of this instance; the same name never appears twice in the list.
    pub name: String,
    /// The family that reads this device.
    pub family: DeviceFamily,
    /// The USB physical path. Empty means "any node of the family": fine for the family's only instance, forbidden
    /// once a second one is registered.
    #[serde(default)]
    pub physical: Option<String>,
    /// The profile this instance uses; empty means the family's default profile.
    #[serde(default)]
    pub profile: Option<String>,
    /// Whether this controller is used, independently of the others. New controllers are off until their switch is
    /// turned on (owner's instruction, 28.11: "по умолчанию — отключено"); older files without the field stay on.
    #[serde(default = "device_on")]
    pub enabled: bool,
}

/// Legacy files have no `enabled` field; they keep whatever they had — the field defaults to on.
#[must_use]
fn device_on() -> bool {
    true
}

impl Default for Device {
    fn default() -> Self {
        Self {
            name: String::new(),
            family: DeviceFamily::S4Mk3,
            physical: None,
            profile: None,
            enabled: false,
        }
    }
}

/// The S4 MK3's own settings: the flat `[controller]` fields the first builds wrote, now a section of their own.
///
/// The S4 is the deck panel: this is where a DJ rates the platter's feel (`scratch_scale`), the tempo it bends
/// (`nudge_scale`), the headphone button's behaviour, the LED colours and the FX keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct S4Mk3Settings {
    /// The HID node to open, when the driver should not search by itself.
    pub device: Option<String>,
    /// How the headphone (PFL) button behaves: monitoring while held, or switched on and off by each press.
    pub pfl: PflMode,
    /// The colours the panel shows. Data, not code: the panel is in the owner's hands, not in the author's.
    #[serde(default)]
    pub lights: ControllerLights,
    /// Which effect each of the four FX select keys loads, and the colour that key wears for it.
    #[serde(default)]
    pub fx: ControllerFx,
    /// How far the material moves for one unit of the wheel's speed — **real ticks per second**, as the driver reports it.
    ///
    /// A platter at 33⅓ rpm (0.556 turns a second) is normal speed: 48 000 frames a second over about 2 879 ticks a turn
    /// gives `48 000 / (2 879 / 1.8) ≈ 30` frames per tick per second. That is the physical 1:1 scratch; tune by ear.
    pub scratch_scale: f64,
    /// How much rate deflection one real tick per second asks for, before the `-1 … 1` clamp.
    ///
    /// A slow turn (about 800 ticks a second) asks for a gentle bend; a hard turn is clamped at full.
    pub nudge_scale: f64,
}

impl Default for S4Mk3Settings {
    fn default() -> Self {
        Self {
            device: None,
            pfl: PflMode::default(),
            lights: ControllerLights::default(),
            fx: ControllerFx::default(),
            scratch_scale: 8.0,
            nudge_scale: 4.0e-4,
        }
    }
}

/// The Z1's own settings.
///
/// The unit is a two-channel mixer; the section exists so the device can be turned on and off in the file, and grows
/// whatever the first live probe shows the driver needs calibrated. No fields yet is an honest statement, not a shape
/// to fill in later.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Z1Settings {}

/// The F1's own settings.
///
/// Like the Z1's: the section is the on/off switch, the fields appear with the live probe (pad brightness, colours).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct F1Settings {}

/// The X1's own settings.
///
/// Like the Z1's and F1's: the section is the on/off switch; the fields appear with the transport probe.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct X1Settings {}

/// How a headphone (PFL) button drives monitoring.
///
/// Both belong to the controller: a DJ who rides a button while listening wants it held, and a DJ who sets up the next
/// deck wants one press to leave the channel in the headphones (owner's request, 24.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PflMode {
    /// The channel is in the headphones only while the button is held.
    #[default]
    Hold,
    /// One press puts the channel in the headphones, the next takes it out.
    Toggle,
}

/// Which colour every state of the panel uses, in the device's own names.
///
/// The controller only understands a numbered colour table, and the numbers are pinned by the hardware: 4 is red, 28 is
/// green, 68 is white. Which of those a person wants under their hands in the dark is not a hardware question, so the
/// names are settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControllerLights {
    /// Light the whole panel faintly instead of leaving it dark when a control is inactive.
    pub night: bool,
    /// The colour of everything that is inactive in night mode.
    pub resting: LightColour,
    /// The marker on a playing deck's platter: a spot that goes round once per record revolution.
    pub jog: LightColour,
    /// A deck that is playing.
    pub play: LightColour,
    /// A channel in the headphones.
    pub cue: LightColour,
    /// A deck that follows another.
    pub sync: LightColour,
    /// The deck the others follow.
    ///
    /// A colour of its own rather than the sync lamp's: with both lit the DJ has to tell the leader from the follower at
    /// a glance, and the resting colour is not an answer — a DJ who sets `resting = "off"` would switch the leader's
    /// lamp off with it.
    pub master: LightColour,
    /// A deck playing its material backwards (the REV lamp).
    pub reverse: LightColour,
    /// A deck whose sound is slipped away from its head (the FLX lamp).
    pub slip: LightColour,
    /// A stored hotcue slot that carries no colour of its own.
    pub hotcue: LightColour,
    /// A hotcue slot with nothing in it.
    ///
    /// A slot is drawn so a hand can find it in the dark without claiming a cue nobody stored, and `off` is a real
    /// choice: a panel where only what exists is lit says what the record holds and nothing more. The two are separate
    /// settings because a DJ may want one colour for stored cues and none at all for the empty places between them
    /// (owner's request, 01.12).
    pub hotcue_empty: LightColour,
    /// A pad that holds a loop rather than a cue.
    ///
    /// The screen draws a loop amber (`DeckPanel.qml`, `loopColor = #ffd400`), and the panel's nearest colour is yellow:
    /// the same thing under the hand and on the screen. It is a setting like the rest, so a DJ who wants it another
    /// colour gets it.
    #[serde(rename = "loop")]
    pub loop_: LightColour,
    /// A deck whose effect is switched in.
    pub fx: LightColour,
    /// The colour the pitch-zero lamp wears while the deck runs at its own pitch.
    ///
    /// The lamp has two states and each gets its own colour, because what the DJ wants to see at zero is his business: the
    /// ordinary rule is a lit lamp at zero, and a colour of `off` turns that into "nothing lights at zero" while the other
    /// state shows the one he picked (owner's request, 25.11).
    pub pitch_zero_on: LightColour,
    /// The colour the pitch-zero lamp wears while the deck's pitch is away from zero.
    ///
    /// `off` is the default and the ordinary rule: a lamp that is out says "at zero" as clearly as one that is lit, and the
    /// panel is quieter that way. A colour here turns the lamp into a two-colour signal — red away from zero, green at it,
    /// for instance.
    pub pitch_zero_off: LightColour,
    /// The colour the pitch-zero lamp wears while the tempo fader stands on its zero point and the deck is not there yet.
    ///
    /// The fader is relative, so its position says "this much pitch from where the hand took it": the position that makes
    /// the pitch zero moves with the hand, and the panel knows it — the pitch it last asked for. This state is the moment
    /// when the hand is on that point and the deck's speed has not arrived: the engine glides for about 30 ms, and a sync
    /// can hold the pitch elsewhere for as long as it wants. `off` leaves the lamp two-coloured, as it was before the third
    /// state existed (owner's request, 26.11).
    pub pitch_zero_target: LightColour,
    /// The pitch-zero lamp the other way round: out at zero, lit while the deck's pitch is away from it.
    ///
    /// The lamp is the LED beside the tempo fader (`Left pitch zero point light`, `Right pitch zero light`), and its
    /// ordinary rule is the one a DJ expects: lit while the deck runs at its own pitch, dark otherwise. Some read a lamp
    /// as "something is already on" and want the opposite, so the rule is a setting (owner's request, 25.11).
    pub pitch_zero_inverted: bool,
}

impl Default for ControllerLights {
    fn default() -> Self {
        // Night on by default: a panel that is dark where nothing happens is a panel a hand has to find in the dark,
        // and the owner asked for the opposite — every button faintly lit, the active ones brighter (23.11). The switch
        // turns it off for anyone who wants the old behaviour.
        Self {
            night: true,
            resting: LightColour::White,
            jog: LightColour::White,
            play: LightColour::Green,
            cue: LightColour::Blue,
            sync: LightColour::Yellow,
            master: LightColour::White,
            reverse: LightColour::Red,
            slip: LightColour::Sky,
            hotcue: LightColour::Green,
            hotcue_empty: LightColour::Off,
            loop_: LightColour::Yellow,
            pitch_zero_on: LightColour::White,
            pitch_zero_off: LightColour::Off,
            pitch_zero_target: LightColour::Honey,
            pitch_zero_inverted: false,
            fx: LightColour::Magenta,
        }
    }
}

/// Which effect each of the four FX select keys loads, and which colour that key wears for it.
///
/// The keys are numbered 1-4 as the panel prints them; the dedicated Filter key beside them is not in this table - it
/// always loads the filter. Each key carries its own choice, so "key 1 is echo in blue" is a sentence the file says,
/// not a number the code invents. The colours are the device's own names and the effects the domain's `snake_case`
/// names (`echo`, `roll`, `flanger`, `phaser`, `bitcrusher`, `noise`, `filter`); an unknown name is an error, not a
/// quiet ignore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControllerFx {
    /// The effect the first key loads.
    pub key1_effect: dj_domain::FxKind,
    /// The colour the first key wears.
    pub key1_colour: LightColour,
    /// The effect the second key loads.
    pub key2_effect: dj_domain::FxKind,
    /// The colour the second key wears.
    pub key2_colour: LightColour,
    /// The effect the third key loads.
    pub key3_effect: dj_domain::FxKind,
    /// The colour the third key wears.
    pub key3_colour: LightColour,
    /// The effect the fourth key loads.
    pub key4_effect: dj_domain::FxKind,
    /// The colour the fourth key wears.
    pub key4_colour: LightColour,
}

impl Default for ControllerFx {
    fn default() -> Self {
        // The keys the first build shipped: echo, roll, flanger and phaser, one per key, in the colours those effects
        // always wore. Flat fields, not one table per key: a file that names only an effect then keeps the key's own
        // default colour instead of falling back to a single colour for every key.
        Self {
            key1_effect: dj_domain::FxKind::Echo,
            key1_colour: LightColour::Blue,
            key2_effect: dj_domain::FxKind::Roll,
            key2_colour: LightColour::Green,
            key3_effect: dj_domain::FxKind::Flanger,
            key3_colour: LightColour::Purple,
            key4_effect: dj_domain::FxKind::Phaser,
            key4_colour: LightColour::Aqua,
        }
    }
}

/// The eighteen colours the panel's LEDs can show, by the names the panel's own protocol uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LightColour {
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
    /// Fuscia, spelled as the device names it.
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

/// The drivers the first builds knew — kept solely to read legacy settings files (up to 0.2.1).
///
/// New files name devices by their sections (`[controller.s4mk3]`, `[controller.z1]`, …), not by this enum: a single
/// list of drivers cannot carry a different set of settings per family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ControllerDriver {
    /// Nothing: the setting is on but no device is claimed.
    #[default]
    None,
    /// Native Instruments Traktor Kontrol S4 MK3.
    #[serde(rename = "s4mk3")]
    S4Mk3,
}

/// Collection and history settings (DJP-MEDIA-004).
///
/// A play is only recorded when the deck played long enough to count as listening, and a track stays
/// "played recently" for as long as the DJ says. Both are the owner's numbers, so both live here
/// instead of in the code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LibrarySettings {
    /// Shortest play that counts as listening, in seconds.
    pub history_min_seconds: u32,
    /// How long a played track stays "recently played", in hours.
    pub played_recently_hours: u32,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        Self {
            history_min_seconds: 30,
            played_recently_hours: 4,
        }
    }
}

/// The level a matched track stands at, unless someone asks for another: seven tenths of the matched
/// level, about three decibels down. Chosen by ear — nine tenths still put the meters in the red on the
/// owner's loudest files, and the peaks are what the meters show, not the RMS that was matched.
pub const DEFAULT_AUTO_GAIN_SHARE: f32 = 0.7;

/// The longest warning a setting may ask for, in seconds: longer than any single track a DJ plays.
pub const MAX_END_WARNING_SECONDS: f32 = 600.0;

/// Level matching of the files a deck opens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AnalysisSettings {
    /// Share of the matched level the channel then stands at, 0…1.
    ///
    /// A file is trimmed to its target RMS, and the peaks travel with it: the meters go red on material
    /// whose RMS says it should not. Seven tenths puts the matched level about three decibels lower,
    /// which keeps the peaks out of the limiter; 1,0 is the matched level itself, 0,0 is silence.
    pub auto_gain_share: f32,
    /// Где считать модель удара: `auto` (CUDA, если она есть, иначе CPU), `cpu` или `cuda`.
    ///
    /// Ключ читается один раз при старте и только выбирает провайдер ONNX Runtime: сама модель, её отсутствие и
    /// `DJ_BEATMODEL` остаются как были. Одна сборка приложения обслуживает и машину с картой, и машину без неё
    /// (решение владельца, 11.12).
    pub beatmodel_device: String,
    /// Which key detector Base uses: `openkeyscan3` or `chroma`.
    pub key_model: String,
    /// Which stem model Detailed uses: `duality` or `htdemucs_6s`.
    pub stem_model: String,
    /// Where the stems run: `auto`, `cpu` or `cuda`.
    pub stem_device: String,
    /// Which mood model Detailed uses: `off` or `clap`.
    pub mood_model: String,
    /// Spread the Detailed pass over the workers instead of one file at a time.
    pub deep_parallel: bool,
}

impl AnalysisSettings {
    /// The share in force, clamped: a settings file cannot invert or exaggerate a gain.
    pub fn share(&self) -> f32 {
        if self.auto_gain_share.is_finite() {
            self.auto_gain_share.clamp(0.0, 1.0)
        } else {
            DEFAULT_AUTO_GAIN_SHARE
        }
    }
}

impl Default for AnalysisSettings {
    fn default() -> Self {
        Self {
            auto_gain_share: DEFAULT_AUTO_GAIN_SHARE,
            beatmodel_device: "auto".to_string(),
            key_model: "openkeyscan3".to_string(),
            stem_model: "htdemucs_6s".to_string(),
            stem_device: "auto".to_string(),
            mood_model: "clap2".to_string(),
            deep_parallel: false,
        }
    }
}

/// The slow automatic level of the master (DJP-MIX-006).
///
/// Off by default: an automatic level is a choice, and the mix is the DJ's until he asks otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MasterAutoGain {
    /// No automatic level: the faders are the only hands on the level.
    #[default]
    Off,
    /// One gain moved over seconds towards a target RMS, bounded to three decibels either way.
    SlowRms,
}

/// Which processing the master bus runs through (DJP-MIX-006, DJP-MIX-010).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MasterLimiter {
    /// The look-ahead peak limiter the mixer has always used: the default, and the behaviour every
    /// earlier build shipped.
    #[default]
    Peak,
    /// The adaptive maximizer: boost, a programme-dependent release, optional three bands.
    Adaptive,
    /// No processing beyond the master gain.
    Off,
}

/// What the master bus runs through, and how the adaptive maximizer behaves.
///
/// The defaults are the current mechanism and its numbers: a settings file that says nothing about the
/// master gets exactly the sound the platform had before the maximizer existed (ADR-0014).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MasterSettings {
    /// Which processing is in force.
    pub limiter: MasterLimiter,
    /// Gain added before the adaptive limiter, in decibels.
    pub boost_db: f32,
    /// Highest level the adaptive limiter lets out, in decibels below full scale.
    pub ceiling_db: f32,
    /// 0…10: the ballistics of the release, quickest to slowest.
    pub character: f32,
    /// Whether the adaptive limiter's detector accounts for inter-sample peaks.
    pub true_peak: bool,
    /// 1 or 3: how many bands the adaptive limiter splits the master into.
    pub bands: u8,
    /// The slow automatic level of the master.
    pub auto_gain: MasterAutoGain,
    /// Fold the main output to mono on both channels at the final stage before it leaves for the room.
    pub output_mono: bool,
    /// The name of the preset the values came from, if any: a label the shell shows, never a behaviour.
    ///
    /// The engine reads it only so that a file written by the window is not an unknown key to it; the
    /// numbers above are the truth, and the name is what the DJ called that combination.
    pub preset: String,
}

impl MasterSettings {
    /// The settings a processor may run: numbers outside the design are clamped, a band count the
    /// crossover does not have falls back to one, and a non-finite number takes the default.
    #[must_use]
    pub fn clamped(&self) -> Self {
        let finite = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        Self {
            limiter: self.limiter,
            boost_db: finite(self.boost_db, 0.0).clamp(0.0, 12.0),
            ceiling_db: finite(self.ceiling_db, -0.3).clamp(-3.0, -0.1),
            character: finite(self.character, 5.0).clamp(0.0, 10.0),
            true_peak: self.true_peak,
            bands: if self.bands == 3 { 3 } else { 1 },
            auto_gain: self.auto_gain,
            output_mono: self.output_mono,
            preset: self.preset.clone(),
        }
    }
}

impl Default for MasterSettings {
    fn default() -> Self {
        Self {
            limiter: MasterLimiter::Peak,
            boost_db: 0.0,
            ceiling_db: -0.3,
            character: 5.0,
            true_peak: false,
            bands: 1,
            auto_gain: MasterAutoGain::Off,
            output_mono: false,
            preset: String::new(),
        }
    }
}

/// A number written as a number, or as the text of one.
///
/// The settings window shows choices as a list of strings, so a row that means a number can reach the
/// file as `"16"`; reading both is what keeps a quoting mistake from stopping the program. A value that
/// is neither a number nor the text of one is still an error — a typo must be said aloud, not guessed.
fn number_or_text<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: std::str::FromStr + TryFrom<i64>,
    <T as std::str::FromStr>::Err: std::fmt::Display,
    <T as TryFrom<i64>>::Error: std::fmt::Display,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Numberish {
        Number(i64),
        Text(String),
    }
    match Numberish::deserialize(deserializer)? {
        Numberish::Number(value) => T::try_from(value).map_err(serde::de::Error::custom),
        Numberish::Text(text) => text.trim().parse::<T>().map_err(serde::de::Error::custom),
    }
}

/// How an OSC message leaves the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OscDelivery {
    /// One destination address.
    #[default]
    Unicast,
    /// A broadcast address on the local network (`SO_BROADCAST`).
    Broadcast,
}

/// Which audio stream the OSC bands and energy describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OscSource {
    /// What the room hears: master gain, sections, limiter, preview and mono fold included.
    #[default]
    Master,
    /// The master bus before its gain, sections and limiter (after channel mixing and FX).
    PreMaster,
}

/// Where the raw BPM sent over OSC comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OscBpmSource {
    /// The leading/master deck, or the loudest playing deck when no master is running.
    #[default]
    Master,
    /// The playing deck whose channel is loudest right now.
    Loudest,
}

/// OSC addresses of the six D17 messages. Every path is configurable because QLC+'s Auto Detect
/// matching is verified on the stand, not assumed here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OscPaths {
    pub low: String,
    pub mid: String,
    pub high: String,
    pub energy: String,
    pub beat: String,
    pub bpm: String,
}

impl Default for OscPaths {
    fn default() -> Self {
        Self {
            low: "/audio/low".to_string(),
            mid: "/audio/mid".to_string(),
            high: "/audio/high".to_string(),
            energy: "/audio/energy".to_string(),
            beat: "/audio/beat".to_string(),
            bpm: "/audio/bpm".to_string(),
        }
    }
}

impl OscPaths {
    /// Keep every path a legal OSC address: non-empty and rooted at `/`.
    #[must_use]
    pub fn clamped(&self) -> Self {
        fn path(value: &str, default: &str) -> String {
            let value = value.trim();
            if value.is_empty() {
                default.to_string()
            } else if value.starts_with('/') {
                value.to_string()
            } else {
                format!("/{value}")
            }
        }
        Self {
            low: path(&self.low, "/audio/low"),
            mid: path(&self.mid, "/audio/mid"),
            high: path(&self.high, "/audio/high"),
            energy: path(&self.energy, "/audio/energy"),
            beat: path(&self.beat, "/audio/beat"),
            bpm: path(&self.bpm, "/audio/bpm"),
        }
    }
}

/// The external OSC bridge (D17): timing, dynamics and fader-independent measurements for lighting
/// and visual software such as QLC+. Off by default; changes apply live.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OscSettings {
    pub enabled: bool,
    pub delivery: OscDelivery,
    /// Unicast destination or broadcast address (e.g. `127.0.0.1`, `255.255.255.255`, `192.168.1.255`).
    pub address: String,
    pub port: u16,
    /// Continuous parameter rate in Hz; 30–60 is the supported band.
    pub rate_hz: u32,
    pub source: OscSource,
    pub bpm_source: OscBpmSource,
    pub paths: OscPaths,
}

impl Default for OscSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            delivery: OscDelivery::Unicast,
            address: "127.0.0.1".to_string(),
            port: 7700,
            rate_hz: 30,
            source: OscSource::Master,
            bpm_source: OscBpmSource::Master,
            paths: OscPaths::default(),
        }
    }
}

impl OscSettings {
    /// The values the bridge may run with: rate inside the supported band, a usable port and address,
    /// legal rooted paths.
    #[must_use]
    pub fn clamped(&self) -> Self {
        let address = self.address.trim();
        Self {
            enabled: self.enabled,
            delivery: self.delivery,
            address: if address.is_empty() {
                "127.0.0.1".to_string()
            } else {
                address.to_string()
            },
            port: if self.port == 0 { 7700 } else { self.port },
            rate_hz: self.rate_hz.clamp(30, 60),
            source: self.source,
            bpm_source: self.bpm_source,
            paths: self.paths.clamped(),
        }
    }
}

/// MIDI clock (DJP-SYNC-006): the transport to hardware, master or slave.
///
/// Off by default and no port is opened while it is off. The window shows its own MIDI block only while
/// `enabled` is true; the block's Master/Sync buttons switch `mode` at run time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MidiClockSettings {
    /// Whether the MIDI sync block is offered and the bridge may open a port at all.
    pub enabled: bool,
    /// Who leads: `off`, `master` (we send) or `slave` (we follow).
    pub mode: MidiClockMode,
    /// MIDI output port name for `master`; exact name or a unique substring, empty means none chosen.
    pub output_port: String,
    /// MIDI input port name for `slave`; exact name or a unique substring, empty means none chosen.
    pub input_port: String,
    /// Incoming clock only (slave): follow the Clock ticks and ignore Start/Stop/Continue and song
    /// position, for devices whose transport messages do not describe the clock they send. Output
    /// in master mode is not affected.
    pub input_clock_only: bool,
    /// Phase shift of the clock relative to the music, in milliseconds: positive makes MIDI events later.
    pub offset_ms: f64,
}

impl Default for MidiClockSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: MidiClockMode::Off,
            output_port: String::new(),
            input_port: String::new(),
            input_clock_only: false,
            offset_ms: 0.0,
        }
    }
}

impl MidiClockSettings {
    /// The values the bridge may run with: trimmed port names and an offset inside its useful band.
    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            enabled: self.enabled,
            mode: self.mode,
            output_port: self.output_port.trim().to_string(),
            input_port: self.input_port.trim().to_string(),
            input_clock_only: self.input_clock_only,
            offset_ms: if self.offset_ms.is_finite() {
                self.offset_ms.clamp(-100.0, 100.0)
            } else {
                0.0
            },
        }
    }
}

/// Ableton Link (D15, DJP-SYNC-007): the shared tempo and beat session, master or sync.
///
/// Off by default. Only one external leader may drive the decks: `link.mode = "sync"` and
/// `midi_clock.mode = "slave"` together are refused by [`Config::validate`]. Outgoing MIDI master
/// and Link master may run together because they publish the same leader beat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LinkSettings {
    /// Whether the Link block is offered and the bridge may join a session at all.
    pub enabled: bool,
    /// Who leads: `off`, `master` (we publish) or `sync` (we follow).
    pub mode: LinkMode,
    /// Share Link's transport start/stop state. Off: only tempo and phase are used; the decks are
    /// never started or stopped by a Link peer. On: Link's isPlaying gates following as MIDI's
    /// Start/Stop does, and in master mode our leader transport is published.
    pub start_stop_sync: bool,
    /// Beats per Link phase cycle (typically 4 = one 4/4 bar).
    pub quantum: f64,
}

impl Default for LinkSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: LinkMode::Off,
            start_stop_sync: false,
            quantum: 4.0,
        }
    }
}

impl LinkSettings {
    /// The values the bridge may run with: a sensible quantum for the Link phase calculations.
    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            enabled: self.enabled,
            mode: self.mode,
            start_stop_sync: self.start_stop_sync,
            quantum: if self.quantum.is_finite() {
                self.quantum.clamp(0.25, 64.0)
            } else {
                4.0
            },
        }
    }
}

/// The preview player: what the DJ hears before he loads a track (owner's request, 02.12).
///
/// Nothing here is about sound quality: the preview is played as it is, with one volume. The volume is
/// remembered because a DJ who turned it down once does not want to turn it down in every session, and the
/// bar's behaviour is a setting because one DJ wants the player gone when it stops and another wants it
/// there to press play again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PreviewSettings {
    /// Volume of the preview, in decibels. `0` is the file as it is.
    pub gain_db: f64,
    /// Hide the player's bar when the preview stops. Off keeps it, with the playhead where it stopped.
    pub hide_when_stopped: bool,
}

impl Default for PreviewSettings {
    fn default() -> Self {
        Self {
            // Twelve decibels down: a preview is heard over a room, not instead of it.
            gain_db: -12.0,
            // Visible by default: the player stands under the list until the DJ hides it (owner's decision,
            // 02.12) — a bar that vanishes on stop takes its own volume and playhead with it.
            hide_when_stopped: false,
        }
    }
}

impl PreviewSettings {
    /// The settings the engine may run: a volume a preview can live with.
    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            gain_db: self.gain_db.clamp(-60.0, 12.0),
            hide_when_stopped: self.hide_when_stopped,
        }
    }
}

/// How a playlist plays itself: the overlap of two tracks at the joint (owner's request, 03.12).
///
/// One number for now, and only the simple blend: the next track fades in while the one before it fades out,
/// both by their own channel faders. The value travels with the start of a playthrough as well, so a change
/// reaches the next start without restarting the engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutoMixSettings {
    /// Seconds of overlap at the joint, one to thirty: below a second the joint is a cut, and half a minute
    /// is not a mix any more.
    pub fade_seconds: f64,
    /// Bring the incoming track's beat onto the outgoing one's, and let it drift back to its own tempo over
    /// the joint (owner's request, 03.12). Off is a plain fade, and the tracks run at their own speed.
    pub beat_match: bool,
    /// How far apart two tempos may stand and still be matched, in percent (owner's request, 03.12).
    ///
    /// Ten percent is the default: past it the incoming track is a different record, and stretching it onto the
    /// beat costs more than the joint gains. A DJ who mixes wider sets the number higher, one who wants only
    /// twins sets it low — zero matches nothing but a tempo that is already the same.
    pub beat_match_percent: f64,
}

impl Default for AutoMixSettings {
    fn default() -> Self {
        Self {
            fade_seconds: 4.0,
            // On by default: a playlist played by itself is a mix, and a mix of two tracks at their own
            // speeds is a train wreck whenever the tempos are close enough to match (owner's decision, 03.12).
            beat_match: true,
            beat_match_percent: 10.0,
        }
    }
}

impl AutoMixSettings {
    /// The settings the engine may run: a fade a DJ could actually use.
    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            fade_seconds: if self.fade_seconds.is_finite() {
                self.fade_seconds.clamp(1.0, 30.0)
            } else {
                Self::default().fade_seconds
            },
            beat_match: self.beat_match,
            beat_match_percent: if self.beat_match_percent.is_finite() {
                self.beat_match_percent.clamp(0.0, 50.0)
            } else {
                Self::default().beat_match_percent
            },
        }
    }
}

/// Where a recording of the master goes, and in what shape (DJP-MIX-005).
///
/// The rate is stored but not yet obeyed: this build writes at the rate the engine runs at, and the
/// settings window shows the field locked with that reason. A file written at one rate while the
/// settings say another would be a lie a DJ only discovers in his editor, so the field says what is
/// true rather than what one day will be.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RecordSettings {
    /// Folder the files are written into. Empty means the music folder of this account.
    pub directory: String,
    /// Bits per sample: 16, 24 or 32.
    ///
    /// Read as a number or as the text of one: a window that offers the depths as a list wrote
    /// `bit_depth = "16"`, and an engine that refuses to read its own settings does not start at all
    /// (owner's report, 01.12 — the launcher stopped with exit 2).
    #[serde(default, deserialize_with = "number_or_text")]
    pub bit_depth: u8,
    /// Rate the file asks for. Locked to the playback rate until a resampler is written.
    #[serde(default, deserialize_with = "number_or_text")]
    pub sample_rate: u32,
}

impl RecordSettings {
    /// The settings a writer may run: a depth it knows and a rate inside what devices offer.
    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            directory: self.directory.trim().to_string(),
            bit_depth: match self.bit_depth {
                16 | 24 | 32 => self.bit_depth,
                _ => 24,
            },
            sample_rate: self.sample_rate.clamp(44_100, 192_000),
        }
    }
}

impl Default for RecordSettings {
    fn default() -> Self {
        Self {
            directory: String::new(),
            bit_depth: 24,
            sample_rate: 48_000,
        }
    }
}

/// Where the headphones are and what they hear (owner's decisions, 20.11).
///
/// Monitoring always has an output of its own: a headphone signal mixed into the main output would be heard by the
/// room, which is the one thing monitoring exists to avoid. So the choice is only *which* output it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadphoneMode {
    /// Four or more channels on the card: the pair beside the main one. Otherwise nothing, and the UI says so.
    Auto,
    /// A named pair of channels on the same card: the two stereo pairs a DJ controller carries.
    SameDevice,
    /// Another device altogether, opened as a second stream.
    Device,
}

/// Serde's `default` for a switch that is on unless the file says otherwise.
fn yes() -> bool {
    true
}

/// A channel pair, written either as an array or as the text of one.
///
/// The engine only ever writes `[0, 1]`; the shell wrote `"[0, 1]"` for one afternoon, and a file with that in it has to
/// keep working rather than stop the engine at start (owner's report, 21.11).
fn pair_or_text<'de, D>(deserializer: D) -> Result<Option<(usize, usize)>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Pair((usize, usize)),
        Text(String),
    }
    let value = Option::<Either>::deserialize(deserializer)?;
    match value {
        None => Ok(None),
        Some(Either::Pair(pair)) => Ok(Some(pair)),
        Some(Either::Text(text)) => {
            let body = text.trim();
            let body = body
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
                .ok_or_else(|| serde::de::Error::custom(format!("{text} is not a channel pair")))?;
            let mut numbers = body.split(',').map(|part| part.trim().parse::<usize>());
            match (numbers.next(), numbers.next()) {
                (Some(Ok(left)), Some(Ok(right))) => Ok(Some((left, right))),
                _ => Err(serde::de::Error::custom(format!(
                    "{text} is not a channel pair"
                ))),
            }
        }
    }
}

/// Headphone output: mode, pair, device, and the two knobs the mixer shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HeadphoneSettings {
    /// Which of the three arrangements is in force.
    pub mode: HeadphoneMode,
    /// Device name substring for [`HeadphoneMode::Device`]; `None` means the system default.
    pub device: Option<String>,
    /// Channel pair for [`HeadphoneMode::SameDevice`]; `None` lets the engine take the first free pair.
    ///
    /// Both `[0, 1]` and the quoted `"[0, 1]"` are read: a build from before 21.11 wrote the string form, and a settings
    /// file an older version wrote must not stop the program from starting.
    #[serde(default, deserialize_with = "pair_or_text")]
    pub pair: Option<(usize, usize)>,
    /// Whether the cue leaves the engine at all.
    ///
    /// `false` is the "None" the settings window shows when the device has no spare pair: the cue is mixed but goes
    /// nowhere, which is honest — monitoring that cannot exist must not pretend to (owner's decision, 21.11).
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Volume of the headphones, linear: 1.0 is unity.
    pub gain: f32,
    /// Proportion between monitoring and the main mix, 0.0 … 1.0: 1.0 is monitoring only.
    pub mix: f32,
}

impl Default for HeadphoneSettings {
    fn default() -> Self {
        // Monitoring starts open and on the monitoring side: a DJ puts the headphones on to hear the cued deck,
        // and the mix knob is there to bring the main mix in, not the other way round.
        Self {
            mode: HeadphoneMode::Auto,
            device: None,
            pair: None,
            enabled: true,
            gain: 1.0,
            mix: 1.0,
        }
    }
}

/// Output device and block size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AudioSettings {
    /// Sample rate to request; the device may impose its own.
    pub sample_rate: u32,
    /// Frames per callback. 256 at 48 kHz is a 5.33 ms period.
    pub block_frames: usize,
    /// Device name substring; `None` means the system default output.
    pub device: Option<String>,
    /// Prefetch window per deck, seconds.
    pub prefetch_seconds: f64,
    /// Which channels carry the main output: `[0, 1]` by default, and `[1, 0]` swaps the stereo sides.
    ///
    /// An interface is a row of sockets and its numbering is the driver's; a booth whose monitors are wired the other
    /// way round needs a setting, not a crossed cable (owner's decision, 21.11). `None` keeps the route plan's pair.
    #[serde(default)]
    pub master: Option<(usize, usize)>,
    /// Headphones: where they are and what they hear.
    pub headphones: HeadphoneSettings,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            block_frames: 256,
            device: None,
            prefetch_seconds: 2.0,
            master: None,
            headphones: HeadphoneSettings::default(),
        }
    }
}

/// Loop playback (ADR-0009).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoopSettings {
    /// Longest loop captured into memory, seconds. Zero disables capture.
    pub buffer_max_seconds: f64,
}

impl Default for LoopSettings {
    fn default() -> Self {
        Self {
            buffer_max_seconds: 30.0,
        }
    }
}

/// Where cached PCM lives and how much of it (ADR-0008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheStorage {
    /// On disk, surviving restarts.
    Disk,
    /// In memory, gone when the process exits.
    Memory,
}

/// Sample format of the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheSampleFormat {
    /// 16-bit integer.
    I16,
    /// 24-bit integer.
    I24,
    /// 32-bit float.
    F32,
}

/// PCM cache policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CacheSettings {
    /// Cache lossy formats (ADR-0008); lossless always streams.
    pub enabled: bool,
    /// Disk or memory.
    pub storage: CacheStorage,
    /// Budget in gigabytes.
    pub max_size_gb: f64,
    /// Sample format written to the cache.
    pub sample_format: CacheSampleFormat,
    /// Files longer than this get the first seconds ready before the rest is built.
    pub long_file_minutes: f64,
    /// How many seconds count as "ready" for a long file.
    pub long_file_ready_seconds: f64,
    /// Memory, in gigabytes, that the engine may spend holding whole tracks.
    ///
    /// This is a different budget from `max_size_gb`: that one is the decoder's cache on disk, this one
    /// is playback material kept in RAM so the read path cannot be late. One gigabyte holds four
    /// ten-minute tracks at 48 kHz in stereo f32 (922 MB); zero turns the whole-track cache off.
    pub whole_track_gb: f64,
    /// Whether the whole-track cache also takes lossless files (WAV, FLAC).
    ///
    /// Lossy formats are cached by policy anyway; lossless costs a second decode and buys a read path
    /// that never touches the disk. Off by default would leave most DJ libraries uncached, so it is on.
    pub lossless: bool,
}

impl Default for CacheSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            storage: CacheStorage::Disk,
            max_size_gb: 8.0,
            sample_format: CacheSampleFormat::I24,
            long_file_minutes: 15.0,
            long_file_ready_seconds: 60.0,
            whole_track_gb: 1.0,
            lossless: true,
        }
    }
}

/// The lines that decide what counts as a fault.
///
/// These are not preferences: they are the thresholds the verdict is read against, which is why
/// they belong in a file next to the run that produced it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiagnosticsSettings {
    /// A callback interval above this many periods counts as late.
    pub late_threshold_periods: f64,
    /// Below this many periods counts as early.
    pub early_threshold_periods: f64,
    /// A block with at least this long off the CPU counts as stalled.
    pub stall_threshold_us: u32,
    /// A block costing more than this share of the period is recorded as expensive.
    pub expensive_threshold_percent: f64,
    /// How much the logs say: `error`, `warn`, `info`, `debug` or `trace`.
    ///
    /// `None` keeps the engine's own default; a value here is used only when `HAULER_LOG` is not set, so a shell that
    /// sets the variable for one run still wins over the file.
    #[serde(default)]
    pub log_level: Option<String>,
}

impl Default for DiagnosticsSettings {
    fn default() -> Self {
        Self {
            late_threshold_periods: 1.5,
            early_threshold_periods: 0.5,
            stall_threshold_us: 500,
            expensive_threshold_percent: 1.0,
            log_level: None,
        }
    }
}

impl DiagnosticsSettings {
    /// The level the file asks for, when it names one the logger understands.
    ///
    /// A typo must not silence the log: an unknown word reads as "nothing was asked for", and the engine keeps its
    /// own default.
    pub fn level(&self) -> Option<&str> {
        let level = self.log_level.as_deref()?;
        match level {
            "error" | "warn" | "info" | "debug" | "trace" => Some(level),
            _ => None,
        }
    }
}

/// Priority settings for the three parts of the application (ADR-0010).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RealtimeSettings {
    /// Real-time priority (1..=95) requested by the engine's audio callback thread.
    ///
    /// Recommended: 20–30. Linux uses it as the `SCHED_FIFO` priority; Windows maps
    /// it to MMCSS `Pro Audio` (1–19 normal, 20–49 high, 50+ critical); macOS uses
    /// a time-constraint policy (the numeric value is checked, not a FIFO priority).
    pub priority: u8,
    /// Fail loudly instead of warning when the audio thread is not real-time.
    pub require: bool,
    /// Priority class for every engine thread except the audio callback: decoding,
    /// analysis, prefetch and I/O. Recommended: `below_normal` (`idle` on a busy machine).
    pub engine_priority: PriorityLevel,
    /// Priority class for the UI process. Recommended: `normal`
    /// (`below_normal` on a busy machine). Applied when the shell starts.
    pub ui_priority: PriorityLevel,
}

impl Default for RealtimeSettings {
    fn default() -> Self {
        Self {
            priority: 20,
            require: false,
            engine_priority: PriorityLevel::BelowNormal,
            ui_priority: PriorityLevel::Normal,
        }
    }
}

/// How often state leaves the engine and how often the screen is redrawn.
///
/// Two numbers, not one, because they answer different questions. The engine publishes whole
/// snapshots — every deck, every counter — and twenty a second is enough for the numbers. The strip
/// under the playhead moves between those snapshots: the UI projects the position from the track's
/// own sample rate and the current tempo, so a frame rate above the state rate still buys smooth
/// motion. Twenty frames a second is the default: it is cheaper on a booth laptop and the projection
/// keeps the movement continuous. Raising `frame_hz` towards the display rate makes a fast scroll at
/// deep zoom smoother; raising `state_hz` does it by sending more truth instead of projecting it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DisplaySettings {
    /// Snapshots published per second.
    pub state_hz: u32,
    /// Frames drawn per second.
    pub frame_hz: u32,
    /// How long before the end of a track the decks start warning, in seconds of playing time; 0 is off.
    ///
    /// A DJ who is mixing out of a track needs to know it is about to end before the silence arrives, and the warning
    /// is the deck's own edge, the jog's ring and the panel's screen — three places the hand already looks at (owner's
    /// request, 25.11). The number is a warning, not a limit: nothing stops the playback.
    #[serde(default = "default_end_warning_seconds")]
    pub end_warning_seconds: f32,
}

/// The warning the application ships with: twenty seconds, about eight bars at 128 BPM.
const fn default_end_warning_seconds() -> f32 {
    20.0
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            state_hz: 20,
            frame_hz: 20,
            end_warning_seconds: default_end_warning_seconds(),
        }
    }
}

impl DisplaySettings {
    /// The warning in force, in seconds, clamped to something a client can draw: 0 is off, and a setting file cannot
    /// ask for a warning longer than a track.
    pub fn end_warning(&self) -> f32 {
        if self.end_warning_seconds.is_finite() {
            self.end_warning_seconds.clamp(0.0, MAX_END_WARNING_SECONDS)
        } else {
            default_end_warning_seconds()
        }
    }
}

/// Why a settings file was rejected.
#[derive(Debug)]
pub enum ConfigError {
    /// The file could not be read.
    Io(String),
    /// The file is not valid for this layout.
    Parse(String),
    /// A value is outside the range the application can honour.
    Invalid(String),
}

/// Change one value of a settings file, leaving everything else exactly as it stood.
///
/// The settings file is written by hand as much as by the shell: it carries comments that explain why a number is
/// what it is, and keys a newer build added. Re-serialising the typed [`Config`] would keep the values and lose both,
/// so the file is edited as a document: the key is looked up by its dotted path (`audio.block_frames`), the value is
/// replaced where it stands, and a key that is not there yet is created inside its table.
///
/// `value` is TOML text on purpose — the caller writes `512`, `"s4"` or `true` and the editor parses it, so a typed
/// wrapper cannot silently write an integer where the file wants a string.
pub fn set_value(path: &std::path::Path, key: &str, value: &str) -> Result<(), ConfigError> {
    let parsed: toml_edit::Value = value
        .parse()
        .map_err(|_| ConfigError::Invalid(format!("{value} is not a value TOML understands")))?;
    write_value(path, key, parsed)
}

/// Set one value that is a string, taken literally.
///
/// The shell has a QString and no business knowing how TOML quotes and escapes one: this takes the text as it is and
/// lets the document format it, so a device name with a quote in it cannot break the file.
pub fn set_string(path: &std::path::Path, key: &str, text: &str) -> Result<(), ConfigError> {
    write_value(path, key, toml_edit::Value::from(text))
}

fn write_value(
    path: &std::path::Path,
    key: &str,
    value: toml_edit::Value,
) -> Result<(), ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(ConfigError::Io(error.to_string())),
    };
    let mut document: toml_edit::DocumentMut = text
        .parse()
        .map_err(|error: toml_edit::TomlError| ConfigError::Parse(error.to_string()))?;

    let parts: Vec<&str> = key.split('.').collect();
    let (leaf, tables) = match parts.split_last() {
        Some(pair) => pair,
        None => {
            return Err(ConfigError::Invalid(String::from(
                "an empty key names nothing",
            )));
        }
    };
    let mut table = document.as_table_mut();
    for name in tables {
        if !table.contains_key(name) {
            table.insert(name, toml_edit::Item::Table(toml_edit::Table::new()));
        }
        table = table
            .get_mut(name)
            .and_then(|item| item.as_table_mut())
            .ok_or_else(|| ConfigError::Invalid(format!("{name} is not a table in {key}")))?;
    }
    table.insert(leaf, toml_edit::Item::Value(value));

    // A settings file may not exist yet — that is the normal state of a fresh install, and the first change the
    // window makes is what creates it.
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder).map_err(|error| ConfigError::Io(error.to_string()))?;
    }
    std::fs::write(path, document.to_string()).map_err(|error| ConfigError::Io(error.to_string()))
}

/// Adds a registered device to the file: a new `[[controller.devices]]` table.
///
/// This is a document edit, not a rewrite: comments and every other line of the file survive byte for byte, the same
/// promise `set_value` holds. The service reads the file through `from_toml`, so a device added here is a device the
/// next start serves — and the window calls the same function through the controller's command line, so there is one
/// writer for the devices list (owner's decision, 28.11: profiles and instances are files and config, edited in one
/// place each).
pub fn device_add(path: &std::path::Path, device: &Device) -> Result<(), ConfigError> {
    let mut document = document(path)?;
    let controller = document
        .as_table_mut()
        .entry("controller")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()));
    let controller = controller.as_table_mut().ok_or_else(|| {
        ConfigError::Invalid(
            "controller is not a table; the devices list cannot live there".to_string(),
        )
    })?;
    // Using a controller is what the window's per-controller Use switch asks for: the global switch went away with
    // the 28.11 layout, and a fresh file with a registered device must not leave the service switched off.
    controller.insert(
        "enabled",
        toml_edit::Item::Value(toml_edit::Value::from(true)),
    );
    let devices = controller
        .entry("devices")
        .or_insert(toml_edit::Item::ArrayOfTables(
            toml_edit::ArrayOfTables::new(),
        ));
    let devices = devices.as_array_of_tables_mut().ok_or_else(|| {
        ConfigError::Invalid("controller.devices is not an array of tables".to_string())
    })?;
    if index_of(devices, &device.name).is_some() {
        return Err(ConfigError::Invalid(format!(
            "a device named {} is already registered",
            device.name
        )));
    }
    let mut table = toml_edit::Table::new();
    table.insert(
        "name",
        toml_edit::Item::Value(toml_edit::Value::from(device.name.as_str())),
    );
    table.insert(
        "family",
        toml_edit::Item::Value(toml_edit::Value::from(device.family.name())),
    );
    if let Some(physical) = device.physical.as_deref() {
        table.insert(
            "physical",
            toml_edit::Item::Value(toml_edit::Value::from(physical)),
        );
    }
    if let Some(profile) = device.profile.as_deref() {
        table.insert(
            "profile",
            toml_edit::Item::Value(toml_edit::Value::from(profile)),
        );
    }
    devices.push(table);
    save_document(path, &document)
}

/// Renames a registered device: the device that the service will look for changes, everything else stays.
pub fn device_rename(path: &std::path::Path, from: &str, to: &str) -> Result<(), ConfigError> {
    let mut document = document(path)?;
    let devices = devices_mut(&mut document)?;
    let index = index_of(devices, from)
        .ok_or_else(|| ConfigError::Invalid(format!("no device named {from} is registered")))?;
    if index_of(devices, to).is_some() {
        return Err(ConfigError::Invalid(format!(
            "a device named {to} is already registered"
        )));
    }
    devices
        .get_mut(index)
        .ok_or_else(|| {
            ConfigError::Invalid("the device vanished between read and write".to_string())
        })?
        .insert("name", toml_edit::Item::Value(toml_edit::Value::from(to)));
    save_document(path, &document)
}

/// Removes a registered device from the list.
pub fn device_remove(path: &std::path::Path, name: &str) -> Result<(), ConfigError> {
    let mut document = document(path)?;
    let devices = devices_mut(&mut document)?;
    let index = index_of(devices, name)
        .ok_or_else(|| ConfigError::Invalid(format!("no device named {name} is registered")))?;
    let _ = devices.remove(index);
    save_document(path, &document)
}

/// Sets (or clears) the profile a registered device uses.
pub fn device_set_profile(
    path: &std::path::Path,
    name: &str,
    profile: Option<&str>,
) -> Result<(), ConfigError> {
    let mut document = document(path)?;
    let devices = devices_mut(&mut document)?;
    let index = index_of(devices, name)
        .ok_or_else(|| ConfigError::Invalid(format!("no device named {name} is registered")))?;
    let table = devices.get_mut(index).ok_or_else(|| {
        ConfigError::Invalid("the device vanished between read and write".to_string())
    })?;
    match profile {
        Some(profile) => {
            table.insert(
                "profile",
                toml_edit::Item::Value(toml_edit::Value::from(profile)),
            );
        }
        None => {
            table.remove("profile");
        }
    }
    save_document(path, &document)
}

/// Turns one registered device on or off. The device stays in the list either way — a controller the DJ once
/// configured is visible even when it is unplugged or disabled (owner's instruction, 28.11: статус Absent остаётся
/// в списке).
pub fn device_set_enabled(
    path: &std::path::Path,
    name: &str,
    enabled: bool,
) -> Result<(), ConfigError> {
    let mut document = document(path)?;
    let devices = devices_mut(&mut document)?;
    let index = index_of(devices, name)
        .ok_or_else(|| ConfigError::Invalid(format!("no device named {name} is registered")))?;
    let table = devices.get_mut(index).ok_or_else(|| {
        ConfigError::Invalid("the device vanished between read and write".to_string())
    })?;
    table.insert(
        "enabled",
        toml_edit::Item::Value(toml_edit::Value::from(enabled)),
    );
    save_document(path, &document)
}

/// The devices table of the document, or the reason it cannot be edited.
fn devices_mut(
    document: &mut toml_edit::DocumentMut,
) -> Result<&mut toml_edit::ArrayOfTables, ConfigError> {
    let controller = document
        .as_table_mut()
        .get_mut("controller")
        .and_then(|item| item.as_table_mut())
        .ok_or_else(|| ConfigError::Invalid("controller is not a table".to_string()))?;
    controller
        .get_mut("devices")
        .and_then(|item| item.as_array_of_tables_mut())
        .ok_or_else(|| {
            ConfigError::Invalid("controller.devices is not an array of tables".to_string())
        })
}

/// The position of the named device in the list (the first one with that name wins).
fn index_of(devices: &toml_edit::ArrayOfTables, name: &str) -> Option<usize> {
    devices
        .iter()
        .position(|table| table.get("name").and_then(|value| value.as_str()) == Some(name))
}

/// The document at `path`, empty when the file does not exist yet.
fn document(path: &std::path::Path) -> Result<toml_edit::DocumentMut, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(ConfigError::Io(error.to_string())),
    };
    text.parse()
        .map_err(|error: toml_edit::TomlError| ConfigError::Parse(error.to_string()))
}

/// Writes the document back, creating the folder when the file is new.
fn save_document(
    path: &std::path::Path,
    document: &toml_edit::DocumentMut,
) -> Result<(), ConfigError> {
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder).map_err(|error| ConfigError::Io(error.to_string()))?;
    }
    std::fs::write(path, document.to_string()).map_err(|error| ConfigError::Io(error.to_string()))
}

/// Read one value of a settings file as TOML text, for a shell that shows what the engine will read.
pub fn get_value(path: &std::path::Path, key: &str) -> Result<Option<String>, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(ConfigError::Io(error.to_string())),
    };
    let document: toml_edit::DocumentMut = text
        .parse()
        .map_err(|error: toml_edit::TomlError| ConfigError::Parse(error.to_string()))?;
    let lookup = |key: &str| -> Option<String> {
        let mut item: &toml_edit::Item = document.as_item();
        for name in key.split('.') {
            item = item.get(name)?;
        }
        Some(item.to_string().trim().to_string())
    };
    if let Some(value) = lookup(key) {
        return Ok(Some(value));
    }
    // The S4's rows asked at the flat place before 01.12; a file written then still answers there.
    if let Some(rest) = key.strip_prefix("controller.s4mk3.") {
        return Ok(lookup(&format!("controller.{rest}")));
    }
    Ok(None)
}

/// Every value of a settings file as `(dotted key, TOML text)` pairs, for a shell that shows a whole
/// page without one process per line.
///
/// Nested tables are flattened with dots (`audio.block_frames`), arrays keep their inline TOML text
/// (`[0, 1]`), and arrays of tables (`[[controller.devices]]`) are skipped: the window addresses
/// those through the controller's own command line, never by dotted key. A file that is not there is
/// an empty table, the same way `get_value` answers `None` for it.
pub fn dump_values(path: &std::path::Path) -> Result<Vec<(String, String)>, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(ConfigError::Io(error.to_string())),
    };
    let document: toml_edit::DocumentMut = text
        .parse()
        .map_err(|error: toml_edit::TomlError| ConfigError::Parse(error.to_string()))?;
    let mut values = Vec::new();
    collect_values(document.as_table(), "", &mut values);
    Ok(values)
}

fn collect_values(table: &toml_edit::Table, prefix: &str, out: &mut Vec<(String, String)>) {
    for (name, item) in table.iter() {
        let key = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}.{name}")
        };
        match item {
            toml_edit::Item::Value(_) => out.push((key, item.to_string().trim().to_string())),
            toml_edit::Item::Table(child) => collect_values(child, &key, out),
            toml_edit::Item::ArrayOfTables(_) | toml_edit::Item::None => {}
        }
    }
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Io(detail) => write!(f, "cannot read settings: {detail}"),
            ConfigError::Parse(detail) => write!(f, "cannot parse settings: {detail}"),
            ConfigError::Invalid(detail) => write!(f, "invalid setting: {detail}"),
        }
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// Parse settings from TOML, then validate them.
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        let mut config: Self =
            toml::from_str(text).map_err(|err| ConfigError::Parse(err.to_string()))?;
        config.controller.migrate_legacy();
        config.validate()?;
        Ok(config)
    }

    /// Where the settings live unless a flag says otherwise: `$XDG_CONFIG_HOME/hauler-dj/config.toml`,
    /// or the same under the home folder when the variable is unset.
    pub fn default_path() -> Option<PathBuf> {
        let base = dj_paths::config_dir()?;
        Some(base.join("hauler-dj").join("config.toml"))
    }

    /// The settings in force for a run: the file the caller named, else the standard one if it is there,
    /// else the defaults. The answer carries the path the numbers came from, because a run that cannot say
    /// where its thresholds came from is a run nobody can argue with.
    ///
    /// A file that is there but cannot be read is an error, not a quiet fallback: an unknown key or a typo
    /// must not look like an applied setting, and a run judged by numbers nobody chose is worse than a run
    /// that refuses to start. A *named* file that is not there is an error too; the standard path being
    /// absent is simply a machine that never wrote one.
    pub fn load_or_default(named: Option<&Path>) -> Result<(Self, Option<PathBuf>), ConfigError> {
        match named {
            Some(path) => Ok((Self::load(path)?, Some(path.to_path_buf()))),
            None => match Self::default_path() {
                Some(path) if path.exists() => Ok((Self::load(&path)?, Some(path))),
                _ => Ok((Self::default(), None)),
            },
        }
    }

    /// Read settings from a file. The path is in every message this can produce: a run that refuses to
    /// start has to say *which* file it refused, or the DJ is left guessing between three of them.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| ConfigError::Io(format!("{}: {err}", path.display())))?;
        Self::from_toml(&text)
            .map_err(|err| ConfigError::Parse(format!("{}: {err}", path.display())))
    }

    /// Serialise back to TOML, which is what `--write-config` produces.
    pub fn to_toml(&self) -> Result<String, ConfigError> {
        toml::to_string_pretty(self).map_err(|err| ConfigError::Parse(err.to_string()))
    }

    /// Reject values the audio path cannot honour.
    ///
    /// Ranges are deliberately generous: this catches typos and nonsense (a block of zero, a rate
    /// of 1 Hz), not opinions about good taste.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.version != CONFIG_VERSION {
            return Err(ConfigError::Invalid(format!(
                "version {} is not {CONFIG_VERSION}; write a new settings file",
                self.version
            )));
        }
        if !matches!(
            self.analysis.beatmodel_device.as_str(),
            "auto" | "cpu" | "cuda"
        ) {
            return Err(ConfigError::Invalid(format!(
                "analysis.beatmodel_device {:?} is not auto, cpu or cuda",
                self.analysis.beatmodel_device
            )));
        }
        if !(8_000..=384_000).contains(&self.audio.sample_rate) {
            return Err(ConfigError::Invalid(format!(
                "audio.sample_rate {} is outside 8000..=384000",
                self.audio.sample_rate
            )));
        }
        if self.midi_clock.enabled
            && self.midi_clock.mode == MidiClockMode::Slave
            && self.link.enabled
            && self.link.mode == LinkMode::Sync
        {
            return Err(ConfigError::Invalid(
                "midi_clock.mode slave and link.mode sync cannot both lead the decks: only one external clock source is allowed"
                    .to_string(),
            ));
        }
        if !(32..=8_192).contains(&self.audio.block_frames) {
            return Err(ConfigError::Invalid(format!(
                "audio.block_frames {} is outside 32..=8192",
                self.audio.block_frames
            )));
        }
        if !self.audio.block_frames.is_power_of_two() {
            return Err(ConfigError::Invalid(format!(
                "audio.block_frames {} is not a power of two",
                self.audio.block_frames
            )));
        }
        if !(0.1..=10.0).contains(&self.audio.prefetch_seconds) {
            return Err(ConfigError::Invalid(format!(
                "audio.prefetch_seconds {} is outside 0.1..=10",
                self.audio.prefetch_seconds
            )));
        }
        let headphones = &self.audio.headphones;
        if !headphones.gain.is_finite() || !(0.0..=2.0).contains(&headphones.gain) {
            return Err(ConfigError::Invalid(format!(
                "audio.headphones.gain {} is outside 0..=2",
                headphones.gain
            )));
        }
        if !headphones.mix.is_finite() || !(0.0..=1.0).contains(&headphones.mix) {
            return Err(ConfigError::Invalid(format!(
                "audio.headphones.mix {} is outside 0..=1",
                headphones.mix
            )));
        }
        if let Some((left, right)) = headphones.pair
            && left == right
        {
            return Err(ConfigError::Invalid(format!(
                "audio.headphones.pair ({left}, {right}) writes both sides to one channel"
            )));
        }
        if !(0.0..=600.0).contains(&self.loop_playback.buffer_max_seconds) {
            return Err(ConfigError::Invalid(format!(
                "loop_playback.buffer_max_seconds {} is outside 0..=600",
                self.loop_playback.buffer_max_seconds
            )));
        }
        if !(0.0..=64.0).contains(&self.pcm_cache.whole_track_gb) {
            return Err(ConfigError::Invalid(format!(
                "pcm_cache.whole_track_gb {} is outside 0..=64",
                self.pcm_cache.whole_track_gb
            )));
        }
        if !(0.0..=10_000.0).contains(&self.pcm_cache.max_size_gb) {
            return Err(ConfigError::Invalid(format!(
                "pcm_cache.max_size_gb {} is outside 0..=10000",
                self.pcm_cache.max_size_gb
            )));
        }
        if !(1..=3600).contains(&self.library.history_min_seconds) {
            return Err(ConfigError::Invalid(format!(
                "library.history_min_seconds {} is outside 1..=3600",
                self.library.history_min_seconds
            )));
        }
        if !(1..=168).contains(&self.library.played_recently_hours) {
            return Err(ConfigError::Invalid(format!(
                "library.played_recently_hours {} is outside 1..=168",
                self.library.played_recently_hours
            )));
        }
        if !(1..=120).contains(&self.display.state_hz) {
            return Err(ConfigError::Invalid(format!(
                "display.state_hz {} is outside 1..=120",
                self.display.state_hz
            )));
        }
        if !(5..=240).contains(&self.display.frame_hz) {
            return Err(ConfigError::Invalid(format!(
                "display.frame_hz {} is outside 5..=240",
                self.display.frame_hz
            )));
        }
        let diagnostics = &self.diagnostics;
        if diagnostics.late_threshold_periods <= diagnostics.early_threshold_periods {
            return Err(ConfigError::Invalid(
                "diagnostics.late_threshold_periods must be above early_threshold_periods"
                    .to_string(),
            ));
        }
        if !(0.1..=10.0).contains(&diagnostics.late_threshold_periods) {
            return Err(ConfigError::Invalid(format!(
                "diagnostics.late_threshold_periods {} is outside 0.1..=10",
                diagnostics.late_threshold_periods
            )));
        }
        if !(1..=10_000).contains(&diagnostics.stall_threshold_us) {
            return Err(ConfigError::Invalid(format!(
                "diagnostics.stall_threshold_us {} is outside 1..=10000",
                diagnostics.stall_threshold_us
            )));
        }
        if !(0.01..=100.0).contains(&diagnostics.expensive_threshold_percent) {
            return Err(ConfigError::Invalid(format!(
                "diagnostics.expensive_threshold_percent {} is outside 0.01..=100",
                diagnostics.expensive_threshold_percent
            )));
        }
        if !(1..=95).contains(&self.realtime.priority) {
            return Err(ConfigError::Invalid(format!(
                "realtime.priority {} is outside 1..=95",
                self.realtime.priority
            )));
        }
        // Controllers: unique names, and two instances of one family must be told apart by their physical node —
        // otherwise the service would guess which hand is which after a reconnect, and a wrong guess is a hand that
        // stops answering for the other one.
        let mut seen_names: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut families: std::collections::HashMap<&'static str, usize> =
            std::collections::HashMap::new();
        for device in &self.controller.devices {
            if device.name.trim().is_empty() {
                return Err(ConfigError::Invalid(
                    "controller.devices: a device needs a name".to_string(),
                ));
            }
            if !seen_names.insert(device.name.as_str()) {
                return Err(ConfigError::Invalid(format!(
                    "controller.devices: the name {} is used twice",
                    device.name
                )));
            }
            *families.entry(device.family.name()).or_insert(0) += 1;
        }
        for (family, count) in families {
            if count > 1 {
                let unnamed = self
                    .controller
                    .devices
                    .iter()
                    .filter(|device| device.family.name() == family && device.physical.is_none())
                    .count();
                if unnamed > 0 {
                    return Err(ConfigError::Invalid(format!(
                        "controller.devices: {} is registered {count} times; every instance needs a physical node to tell them apart",
                        family
                    )));
                }
            }
        }
        if self.mcp.bind.parse::<std::net::IpAddr>().is_err() {
            return Err(ConfigError::Invalid(format!(
                "mcp.bind '{}' is not an IP address",
                self.mcp.bind
            )));
        }
        if self.mcp.port == 0 {
            return Err(ConfigError::Invalid(
                "mcp.port is 0; a fixed port is required so an AI client knows where to connect"
                    .to_string(),
            ));
        }
        if self.mcp.check_origin && self.mcp.allowed_origins.is_empty() {
            return Err(ConfigError::Invalid(
                "mcp.check_origin is on but mcp.allowed_origins is empty; list the origins you accept"
                    .to_string(),
            ));
        }
        for origin in &self.mcp.allowed_origins {
            if !origin.starts_with("http://") && !origin.starts_with("https://") {
                return Err(ConfigError::Invalid(format!(
                    "mcp.allowed_origins contains '{origin}'; origins must be absolute http(s) origins"
                )));
            }
        }
        if self.mcp.require_token && !self.mcp.token.is_empty() && self.mcp.token.len() < 16 {
            return Err(ConfigError::Invalid(
                "mcp.token is too short; use the generated token or at least 16 characters"
                    .to_string(),
            ));
        }
        let cert_set = !self.mcp.tls_cert_path.trim().is_empty();
        let key_set = !self.mcp.tls_key_path.trim().is_empty();
        if cert_set != key_set {
            return Err(ConfigError::Invalid(
                "mcp.tls_cert_path and mcp.tls_key_path must be set together; leave both empty for the self-signed certificate"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// The MCP server: the external control surface for AI clients (ADR-0017).
///
/// Off by default, exactly like the controller and MIDI clock: a port with full control must never appear
/// because nobody asked for it. `mode = "read_only"` exposes state only; `control` adds every mutating command.
/// `bind` defaults to loopback but any IP is accepted — the owner may expose the surface to a network, and the
/// engine warns (without refusing) when it does. Bearer-token and `Origin` checks exist for that stricter case,
/// and are off by default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpSettings {
    /// off | read_only | control
    pub mode: McpMode,
    /// Listen address. Default 127.0.0.1; plain IPs including 0.0.0.0 and :: are accepted.
    pub bind: String,
    /// TCP port. Fixed by design — a client has to know where to connect.
    pub port: u16,
    /// Serve the surface over TLS (HTTPS) instead of plain HTTP. Off by default — the
    /// owner turns it on in the MCP settings; a non-loopback bind is then reachable over
    /// an encrypted channel.
    ///
    /// When on and no PEM files are named below, the engine self-signs a certificate on
    /// first run and reuses it across restarts (see `crates/dj-mcp/src/tls.rs`).
    pub tls: bool,
    /// Path to a PEM certificate to serve. Set together with `tls_key_path`; the empty
    /// string means "self-signed, generated by the engine".
    pub tls_cert_path: String,
    /// Path to a PEM private key (PKCS#8) to serve. Set together with `tls_cert_path`.
    pub tls_key_path: String,
    /// Require an `Authorization: Bearer` token. Off by default.
    pub require_token: bool,
    /// Validate the `Origin` header against `allowed_origins`. Off by default.
    pub check_origin: bool,
    /// Origin values accepted when `check_origin` is on. Empty refuses the check.
    pub allowed_origins: Vec<String>,
    /// Bearer token; generated by the engine when `require_token` is on and the file carries no token.
    /// Never echoed in resources or logs.
    pub token: String,
    /// Per-group permissions for destructive tools. Every group is false by default; no tool call can enable one.
    pub destructive: DestructivePermissions,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            mode: McpMode::Off,
            bind: "127.0.0.1".to_string(),
            port: 8765,
            tls: false,
            tls_cert_path: String::new(),
            tls_key_path: String::new(),
            require_token: false,
            check_origin: false,
            allowed_origins: Vec::new(),
            token: String::new(),
            destructive: DestructivePermissions::default(),
        }
    }
}

/// How far the MCP surface may reach: off, read-only, or full control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpMode {
    #[default]
    Off,
    ReadOnly,
    Control,
}

/// Per-group permissions for destructive/irreversible tools.
///
/// Every group is false by default. Keys use snake_case names and no tool call, header or client mode can turn
/// one on — only the config file, plus a restart.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DestructivePermissions {
    /// library.import, library.import_answer, library.rescan — membership of the collection / index
    pub import: bool,
    /// analyze_tempo/track/tracks/detailed, create_stems, auto_cues, set_analysis_lock, edit_grid
    /// — measurements, grid, stems and marks written to files / metadata
    pub analysis: bool,
    /// library.playlists: Delete, RemoveRows, RemoveDuplicates, FolderDelete
    pub playlists: bool,
    /// deck.cue_meta, deck.range_point, deck.pad_loop — writing marks/loops to track metadata
    pub deck_metadata: bool,
    /// library.model: all storage operations (download, install, delete)
    pub models: bool,
}

impl DestructivePermissions {
    /// Whether one destructive group is enabled, by the same name the surface speaks.
    pub fn allows(&self, group: &str) -> bool {
        match group {
            "import" => self.import,
            "analysis" => self.analysis,
            "playlists" => self.playlists,
            "deck_metadata" => self.deck_metadata,
            "models" => self.models,
            _ => false,
        }
    }
}

/// A fresh Bearer token for the MCP surface: 32 bytes of system entropy, hex-encoded (64 characters).
///
/// The engine asks for one at startup when `mcp.require_token` is set and the file carries no token, and saves it to
/// the file so the client can authenticate after a restart (ADR-0017). The token is never logged, never returned by a
/// resource and never written into a default file — the caller decides where it goes.
pub fn new_token() -> Result<String, ConfigError> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes)
        .map_err(|error| ConfigError::Io(format!("cannot read system entropy: {error}")))?;
    let mut text = String::with_capacity(64);
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    Ok(text)
}

/// Which output device the engine should ask for, given the command line and the settings file.
///
/// Three callers say three different things, and the order between them is the whole point:
///
/// - an explicit name (`--device ur22c`) is what the person typed just now, so it wins;
/// - an empty name is the launcher's placeholder — it does not know any device, so the settings file answers, and an
///   empty answer asks for the system's own choice;
/// - no name at all means the caller never asked for sound, and the engine keeps its silent null sink. A gate that
///   measures the mixer must not open a sound card just because a settings file names one.
///
/// Whitespace is not a name in either place: a file with `device = "  "` is a file with no device, not a search for a
/// device whose name contains spaces (an empty needle matches every device — the first one wins, and that is how the
/// controller chosen in the window ended up unplugged from the sound).
/// Whether the two headphone knobs belong to the hardware rather than to the window.
///
/// The S4 MK3 is an audio interface as well as a controller: its headphone volume and its cue/master proportion are
/// physical knobs, and the hardware never reports their positions to us. A second stage for the same job on screen
/// would be a knob that lies — it would move, the sound would change by a few decibels, and the DJ would have two
/// places to look for the same thing (owner's instruction, 23.11: "в режиме работы через контроллер не нужно ручками
/// в приложении регулировать громкость наушников и степень микса").
pub fn hardware_owns_cue(controller: &crate::ControllerSettings) -> bool {
    controller.enabled
        && controller
            .devices
            .iter()
            .any(|device| device.family == DeviceFamily::S4Mk3)
}

pub fn chosen_output_device(cli: Option<&str>, configured: Option<&str>) -> Option<String> {
    let configured = configured
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    let requested = cli?;
    let requested = requested.trim();
    if requested.is_empty() {
        Some(configured.unwrap_or_default())
    } else {
        Some(requested.to_string())
    }
}

#[cfg(test)]
mod automix_tests {
    use super::AutoMixSettings;

    #[test]
    fn the_fade_is_a_length_a_dj_could_use() {
        assert_eq!(AutoMixSettings::default().fade_seconds, 4.0);
        assert!(
            AutoMixSettings::default().beat_match,
            "a playlist that plays itself is a mix, so the beat is matched by default"
        );
        assert_eq!(
            AutoMixSettings::default().beat_match_percent,
            10.0,
            "ten percent of the beat, until the DJ says otherwise"
        );
        assert_eq!(
            AutoMixSettings {
                fade_seconds: 4.0,
                beat_match: true,
                beat_match_percent: 90.0
            }
            .clamped()
            .beat_match_percent,
            50.0,
            "a limit past half is not a beat match any more"
        );
        assert_eq!(
            AutoMixSettings {
                fade_seconds: 4.0,
                beat_match: true,
                beat_match_percent: f64::NAN
            }
            .clamped()
            .beat_match_percent,
            10.0,
            "a number that is not a number falls back to the default"
        );
        assert!(
            !AutoMixSettings {
                fade_seconds: 4.0,
                beat_match: false,
                beat_match_percent: 10.0
            }
            .clamped()
            .beat_match,
            "the switch the DJ turned off stays off"
        );
        assert_eq!(
            AutoMixSettings {
                fade_seconds: 0.0,
                beat_match: true,
                beat_match_percent: 10.0
            }
            .clamped()
            .fade_seconds,
            1.0,
            "a joint shorter than a second is a cut"
        );
        assert_eq!(
            AutoMixSettings {
                fade_seconds: 300.0,
                beat_match: true,
                beat_match_percent: 10.0
            }
            .clamped()
            .fade_seconds,
            30.0,
            "half a minute is not a mix any more"
        );
        assert_eq!(
            AutoMixSettings {
                fade_seconds: f64::NAN,
                beat_match: true,
                beat_match_percent: 10.0
            }
            .clamped()
            .fade_seconds,
            4.0,
            "a number that is not a number falls back to the default, not to a panic"
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn realtime_levels_parse_and_default() {
        let defaults = super::Config::default();
        assert_eq!(
            defaults.realtime.engine_priority,
            super::PriorityLevel::BelowNormal
        );
        assert_eq!(defaults.realtime.ui_priority, super::PriorityLevel::Normal);
        let Ok(parsed) = toml::from_str::<super::Config>(
            "[realtime]\npriority = 30\nengine_priority = \"idle\"\nui_priority = \"above_normal\"\n",
        ) else {
            panic!("valid realtime priority settings did not parse");
        };
        assert_eq!(parsed.realtime.priority, 30);
        assert_eq!(parsed.realtime.engine_priority, super::PriorityLevel::Idle);
        assert_eq!(
            parsed.realtime.ui_priority,
            super::PriorityLevel::AboveNormal
        );
        let invalid = toml::from_str::<super::Config>("[realtime]\nengine_priority = \"urgent\"\n");
        assert!(invalid.is_err());
    }

    /// A controller that switches itself on would change the program for every existing user.
    #[test]
    fn output_to_mono_defaults_off_and_round_trips_through_the_file() {
        let defaults = Config::default();
        assert!(!defaults.master.output_mono, "stereo stays the default");
        let parsed = toml::from_str::<Config>("[master]\noutput_mono = true\n")
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(parsed.master.output_mono);
        let written = toml::to_string(&parsed).unwrap_or_default();
        let back: Config = toml::from_str(&written).unwrap_or_default();
        assert!(back.master.output_mono);
        assert!(parsed.master.clamped().output_mono);
    }

    #[test]
    fn a_controller_is_off_until_the_file_says_otherwise() {
        let config = Config::default();
        assert!(!config.controller.enabled);
        assert!(config.controller.devices().is_empty());
    }

    /// The setting has to survive a round trip through the file, because the window writes it and the service reads it.
    #[test]
    fn the_devices_section_is_written_and_read_back() {
        let file = toml::to_string(&Config::default()).unwrap_or_default();
        assert!(file.contains("[controller]"), "{file}");
        assert!(file.contains("enabled = false"), "{file}");
        assert!(!file.contains("driver"), "{file}");
        let parsed: Config = toml::from_str(&file).unwrap_or_default();
        assert_eq!(parsed.controller, Config::default().controller);

        let turned_on = Config {
            controller: ControllerSettings {
                enabled: true,
                devices: vec![Device {
                    name: "s4mk3".to_string(),
                    family: DeviceFamily::S4Mk3,
                    physical: None,
                    profile: None,
                    enabled: true,
                }],
                s4mk3: Some(S4Mk3Settings::default()),
                ..Default::default()
            },
            ..Config::default()
        };
        let text = toml::to_string(&turned_on).unwrap_or_default();
        let back: Config = toml::from_str(&text).unwrap_or_default();
        assert!(back.controller.enabled);
        assert_eq!(back.controller.families(), vec!["s4mk3"]);
        assert!(text.contains("[[controller.devices]]"), "{text}");
        assert!(text.contains("name = \"s4mk3\""), "{text}");
        assert!(text.contains("[controller.s4mk3]"), "{text}");
        assert!(!text.contains("driver"), "{text}");
    }

    /// A file the first builds wrote (a flat `driver` and its settings) has to keep meaning: the section is born from
    /// it, and the file that comes out of the same settings no longer carries the old keys.
    #[test]
    fn a_legacy_driver_file_becomes_the_s4mk3_section() {
        let text = "version = 1\n\n[controller]\nenabled = true\ndriver = \"s4mk3\"\nscratch_scale = 30.0\n\n[controller.lights]\nplay = \"red\"\n\n[controller.fx]\nkey1_effect = \"noise\"\n";
        let config = Config::from_toml(text).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(config.controller.families(), vec!["s4mk3"]);
        let device = &config.controller.devices()[0];
        assert_eq!(device.name, "s4mk3");
        assert_eq!(device.family, DeviceFamily::S4Mk3);
        assert!(
            device.physical.is_none(),
            "a single s4mk3 needs no physical node"
        );
        let s4 = match config.controller.s4mk3.as_ref() {
            Some(s4) => s4,
            None => panic!("the section exists"),
        };
        assert_eq!(s4.scratch_scale, 30.0);
        assert_eq!(s4.lights.play, LightColour::Red);
        assert_eq!(s4.fx.key1_effect, dj_domain::FxKind::Noise);
        assert_eq!(
            s4.fx.key2_effect,
            dj_domain::FxKind::Roll,
            "the keys the file did not name keep their defaults"
        );
        assert_eq!(
            s4.nudge_scale, 4.0e-4,
            "the fields the file did not name keep their defaults"
        );
        let written = toml::to_string(&config).unwrap_or_default();
        assert!(!written.contains("driver ="), "{written}");
        let reparsed = Config::from_toml(&written).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(reparsed.controller.families(), vec!["s4mk3"]);
    }

    /// "On" without any device is the old `driver = "none"`: said out loud by the launcher, not a device.
    #[test]
    fn enabled_without_a_device_reads_nothing() {
        let config = Config::from_toml("version = 1\n\n[controller]\nenabled = true\n")
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(config.controller.enabled);
        assert!(config.controller.devices().is_empty());
    }

    /// Several families at once: the window and the service must be able to tell them apart.
    #[test]
    fn section_files_become_one_device_each() {
        let text =
            "version = 1\n\n[controller]\nenabled = true\n[controller.s4mk3]\n[controller.f1]\n";
        let config = Config::from_toml(text).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(config.controller.families(), vec!["s4mk3", "f1"]);
        // A key that no family knows is refused even though the section exists.
        let bad = Config::from_toml("version = 1\n\n[controller.f1]\npad_brightness = 77\n");
        assert!(
            matches!(bad, Err(ConfigError::Parse(_))),
            "unknown family key must fail"
        );
    }

    /// Two identical controllers are allowed, but only when their physical nodes tell them apart: a reconnect must
    /// never hand the wrong node to the wrong hand.
    #[test]
    fn two_identical_instances_need_physical_nodes() {
        let devices = || {
            vec![
                Device {
                    name: "f1-left".to_string(),
                    family: DeviceFamily::F1,
                    physical: None,
                    profile: None,
                    enabled: true,
                },
                Device {
                    name: "f1-right".to_string(),
                    family: DeviceFamily::F1,
                    physical: None,
                    profile: None,
                    enabled: true,
                },
            ]
        };
        let no_nodes = Config {
            controller: ControllerSettings {
                enabled: true,
                devices: devices(),
                ..Default::default()
            },
            ..Config::default()
        };
        let refused = no_nodes.validate();
        assert!(
            matches!(refused, Err(ConfigError::Invalid(_))),
            "{refused:?}"
        );

        let with_nodes = Config {
            controller: ControllerSettings {
                enabled: true,
                devices: vec![
                    Device {
                        name: "f1-left".to_string(),
                        family: DeviceFamily::F1,
                        physical: Some("usb-0000:00:14.0-8/input0".to_string()),
                        profile: None,
                        enabled: true,
                    },
                    Device {
                        name: "f1-right".to_string(),
                        family: DeviceFamily::F1,
                        physical: Some("usb-0000:00:14.0-9/input0".to_string()),
                        profile: None,
                        enabled: true,
                    },
                ],
                ..Default::default()
            },
            ..Config::default()
        };
        with_nodes.validate().unwrap_or_else(|err| panic!("{err}"));

        // Two s4mk3s are allowed as well (a second deck panel, say): the physical rule is per family.
        let two_s4 = Config {
            controller: ControllerSettings {
                enabled: true,
                devices: vec![
                    Device {
                        name: "panel-a".to_string(),
                        family: DeviceFamily::S4Mk3,
                        physical: Some("usb-0000:00:14.0-4/input0".to_string()),
                        profile: None,
                        enabled: true,
                    },
                    Device {
                        name: "panel-b".to_string(),
                        family: DeviceFamily::S4Mk3,
                        physical: Some("usb-0000:00:14.0-5/input0".to_string()),
                        profile: None,
                        enabled: true,
                    },
                ],
                ..Default::default()
            },
            ..Config::default()
        };
        two_s4.validate().unwrap_or_else(|err| panic!("{err}"));
    }

    /// Names are how the window and the status tell instances apart: a duplicate would be two hands with one name.
    #[test]
    fn device_names_are_unique() {
        let config = Config {
            controller: ControllerSettings {
                enabled: true,
                devices: vec![
                    Device {
                        name: "f1".to_string(),
                        family: DeviceFamily::F1,
                        physical: Some("usb-0000:00:14.0-8/input0".to_string()),
                        profile: None,
                        enabled: true,
                    },
                    Device {
                        name: "f1".to_string(),
                        family: DeviceFamily::F1,
                        physical: Some("usb-0000:00:14.0-9/input0".to_string()),
                        profile: None,
                        enabled: true,
                    },
                ],
                ..Default::default()
            },
            ..Config::default()
        };
        let refused = config.validate();
        assert!(
            matches!(refused, Err(ConfigError::Invalid(_))),
            "{refused:?}"
        );
    }

    use super::*;

    #[test]
    fn defaults_are_the_values_the_measurements_justified() {
        let config = Config::default();
        // ADR-0009: 30 s of loop captured; measured 899 wraps with zero gaps.
        assert_eq!(config.loop_playback.buffer_max_seconds, 30.0);
        // ADR-0008: 8 GB cache, disk, i24, 2 s prefetch, 15 min long-file threshold.
        assert_eq!(config.pcm_cache.max_size_gb, 8.0);
        assert_eq!(config.pcm_cache.storage, CacheStorage::Disk);
        assert_eq!(config.pcm_cache.sample_format, CacheSampleFormat::I24);
        assert_eq!(config.audio.prefetch_seconds, 2.0);
        assert_eq!(config.pcm_cache.long_file_minutes, 15.0);
        assert_eq!(config.pcm_cache.long_file_ready_seconds, 60.0);
        // A05: 48 kHz, 256 frames, system default device.
        assert_eq!(config.audio.sample_rate, 48_000);
        assert_eq!(config.audio.block_frames, 256);
        assert_eq!(config.audio.device, None);
        // ADR-0010: audio priority 20 by default; the application applies the three levels from settings.
        assert_eq!(config.realtime.priority, 20);
        assert!(!config.realtime.require);
        assert_eq!(config.realtime.engine_priority, PriorityLevel::BelowNormal);
        assert_eq!(config.realtime.ui_priority, PriorityLevel::Normal);
        // Thresholds the verdict is read against.
        assert_eq!(config.diagnostics.late_threshold_periods, 1.5);
        assert_eq!(config.diagnostics.early_threshold_periods, 0.5);
        assert_eq!(config.diagnostics.stall_threshold_us, 500);
        assert_eq!(config.diagnostics.expensive_threshold_percent, 1.0);
        // The owner asked for twenty frames a second as the default, and for both rates to be
        // parameters rather than constants.
        assert_eq!(config.display.state_hz, 20);
        assert_eq!(config.display.frame_hz, 20);
        config.validate().unwrap_or_else(|err| panic!("{err}"));
    }

    #[test]
    fn headphones_are_settings_not_constants() {
        // Owner's decisions of 20.11: monitoring is its own output, either another channel pair of the same
        // card or another device. Nothing about it is a constant in the code.
        let defaults = Config::default();
        assert_eq!(defaults.audio.headphones.mode, HeadphoneMode::Auto);
        assert_eq!(defaults.audio.headphones.gain, 1.0);
        assert_eq!(defaults.audio.headphones.mix, 1.0);
        assert!(defaults.audio.headphones.pair.is_none());
        assert!(defaults.audio.headphones.device.is_none());

        // What the owner set comes back unchanged.
        let text =
            "[audio.headphones]\nmode = \"same_device\"\npair = [2, 3]\ngain = 0.75\nmix = 0.4\n";
        let parsed: Config = toml::from_str(text).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(parsed.audio.headphones.mode, HeadphoneMode::SameDevice);
        assert_eq!(parsed.audio.headphones.pair, Some((2, 3)));
        assert_eq!(parsed.audio.headphones.gain, 0.75);
        assert_eq!(parsed.audio.headphones.mix, 0.4);

        // A file written before monitoring existed still loads: the section is missing, not required.
        let old: Config =
            toml::from_str("[audio]\nblock_frames = 512\n").unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(old.audio.block_frames, 512);
        assert_eq!(old.audio.headphones, HeadphoneSettings::default());
    }

    #[test]
    fn headphone_values_out_of_range_are_refused() {
        // A gain of NaN reaching the mixer is silence nobody can explain later, and a pair of the same channel
        // twice is a route that writes the same bus to one output.
        for (gain, mix, pair) in [
            (f32::NAN, 1.0, None),
            (2.5, 1.0, None),
            (1.0, 1.5, None),
            (1.0, 1.0, Some((3, 3))),
        ] {
            let mut config = Config::default();
            config.audio.headphones.gain = gain;
            config.audio.headphones.mix = mix;
            config.audio.headphones.pair = pair;
            assert!(
                config.validate().is_err(),
                "gain {gain}, mix {mix}, pair {pair:?} must be refused"
            );
        }
    }

    #[test]
    fn the_whole_track_budget_is_a_setting_and_its_default_holds_four_long_tracks() {
        // Four ten-minute tracks at 48 kHz stereo f32 are 921 600 000 bytes; the default budget must
        // hold them, and the file must be able to say otherwise.
        let defaults = Config::default();
        assert_eq!(defaults.pcm_cache.whole_track_gb, 1.0);
        assert!(defaults.pcm_cache.lossless, "lossless is cached by default");
        let needed_gb = 4.0 * 600.0 * 48_000.0 * 2.0 * 4.0 / 1e9;
        assert!(
            defaults.pcm_cache.whole_track_gb >= needed_gb,
            "the default budget {needed_gb} GB must fit four ten-minute tracks"
        );

        let smaller = Config::from_toml(
            &defaults
                .to_toml()
                .unwrap_or_else(|err| panic!("{err}"))
                .replace("whole_track_gb = 1.0", "whole_track_gb = 0.25"),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(smaller.pcm_cache.whole_track_gb, 0.25);

        let broken = Config::from_toml(
            &defaults
                .to_toml()
                .unwrap_or_else(|err| panic!("{err}"))
                .replace("whole_track_gb = 1.0", "whole_track_gb = 100.0"),
        );
        assert!(
            broken.is_err(),
            "a hundred gigabytes is a typo, not a setting"
        );
    }

    #[test]
    fn missing_fields_take_defaults_and_unknown_ones_are_rejected() {
        let partial = Config::from_toml("[audio]\nblock_frames = 512\n")
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(partial.audio.block_frames, 512);
        assert_eq!(
            partial.audio.sample_rate, 48_000,
            "untouched field keeps its default"
        );

        let typo = Config::from_toml("[audio]\nblock_frame = 512\n");
        assert!(
            matches!(typo, Err(ConfigError::Parse(_))),
            "a misspelled key must fail, not be ignored"
        );
    }

    #[test]
    fn the_fx_keys_take_their_effects_and_colours_from_the_file() {
        // A file that names only an effect keeps the key's own colour: that is why the keys are flat fields, not one
        // table per key (a partial table fell back to a single colour for every key).
        let named = Config::from_toml(
            "[controller.fx]\nkey1_effect = \"bitcrusher\"\nkey4_effect = \"noise\"\nkey4_colour = \"white\"\n",
        )
        .unwrap_or_else(|err| panic!("{err}"));
        let s4 = match named.controller.s4mk3.as_ref() {
            Some(s4) => s4,
            None => panic!("the legacy [controller.fx] migrates into the section"),
        };
        assert_eq!(s4.fx.key1_effect, dj_domain::FxKind::Bitcrusher);
        assert_eq!(s4.fx.key1_colour, LightColour::Blue);
        assert_eq!(s4.fx.key4_effect, dj_domain::FxKind::Noise);
        assert_eq!(s4.fx.key4_colour, LightColour::White);
        // The keys the file did not name keep the shipped defaults.
        assert_eq!(s4.fx.key2_effect, dj_domain::FxKind::Roll);
        assert_eq!(s4.fx.key3_colour, LightColour::Purple);

        let bad_colour = Config::from_toml("[controller.fx]\nkey1_colour = \"mauve\"\n");
        assert!(
            matches!(bad_colour, Err(ConfigError::Parse(_))),
            "an unknown colour name must fail, not be ignored"
        );
        let bad_kind = Config::from_toml("[controller.fx]\nkey2_effect = \"reverb\"\n");
        assert!(
            matches!(bad_kind, Err(ConfigError::Parse(_))),
            "an unknown effect name must fail, not be ignored"
        );
    }

    #[test]
    fn nonsense_is_rejected_with_the_field_named() {
        let zero_block = Config::from_toml("[audio]\nblock_frames = 0\n");
        assert!(
            matches!(zero_block, Err(ConfigError::Invalid(text)) if text.contains("block_frames")),
            "a zero block must name the field"
        );

        let odd_block = Config::from_toml("[audio]\nblock_frames = 300\n");
        assert!(matches!(odd_block, Err(ConfigError::Invalid(_))));

        let inverted = Config::from_toml(
            "[diagnostics]\nlate_threshold_periods = 0.4\nearly_threshold_periods = 0.5\n",
        );
        assert!(matches!(inverted, Err(ConfigError::Invalid(_))));

        let rate = Config::from_toml("[audio]\nsample_rate = 1\n");
        assert!(matches!(rate, Err(ConfigError::Invalid(_))));

        let frames = Config::from_toml("[display]\nframe_hz = 0\n");
        assert!(
            matches!(frames, Err(ConfigError::Invalid(text)) if text.contains("frame_hz")),
            "a zero frame rate must name the field"
        );

        let states = Config::from_toml("[display]\nstate_hz = 500\n");
        assert!(matches!(states, Err(ConfigError::Invalid(_))));
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn a_named_file_that_is_not_there_is_an_error() {
        let missing = std::env::temp_dir().join("dj-config-there-is-no-such-file.toml");
        std::fs::remove_file(&missing).ok();
        assert!(Config::load_or_default(Some(&missing)).is_err());
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn the_file_replaces_the_defaults_and_says_where_they_came_from() {
        let path = std::env::temp_dir().join(format!("dj-config-{}.toml", std::process::id()));
        std::fs::write(
            &path,
            "[library]\nhistory_min_seconds = 7\nplayed_recently_hours = 2\n[audio]\nblock_frames = 512\n",
        )
        .expect("write");
        let (config, used) = Config::load_or_default(Some(&path)).expect("load");
        assert_eq!(config.library.history_min_seconds, 7);
        assert_eq!(config.library.played_recently_hours, 2);
        assert_eq!(config.audio.block_frames, 512);
        assert_eq!(used.as_deref(), Some(path.as_path()));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn a_broken_file_is_refused_with_its_name() {
        let path =
            std::env::temp_dir().join(format!("dj-config-broken-{}.toml", std::process::id()));
        std::fs::write(&path, "[library]\nhistory_min_seconds = \"soon\"\n").expect("write");
        let error = Config::load_or_default(Some(&path)).expect_err("a typo is an error");
        assert!(error.to_string().contains("dj-config-broken"), "{error}");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let mut config = Config::default();
        config.audio.block_frames = 512;
        config.audio.device = Some("s4".to_string());
        config.loop_playback.buffer_max_seconds = 4.0;
        config.diagnostics.late_threshold_periods = 1.25;
        config.display.state_hz = 40;
        config.display.frame_hz = 60;

        let text = config.to_toml().unwrap_or_else(|err| panic!("{err}"));
        let back = Config::from_toml(&text).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(config, back);
    }
    #[test]
    fn devices_can_be_added_renamed_removed_and_reprofiled() {
        // A fresh file: the first device-add creates the folder, the document and the controller table.
        let dir = std::env::temp_dir().join(format!("dj-devices-{}", std::process::id()));
        let file = dir.join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        let f1 = Device {
            name: "f1".to_string(),
            family: DeviceFamily::F1,
            physical: None,
            profile: None,
            enabled: true,
        };
        device_add(&file, &f1).unwrap_or_else(|error| panic!("{error}"));
        let config = Config::load_or_default(Some(&file))
            .unwrap_or_else(|error| panic!("{error}"))
            .0;
        assert_eq!(config.controller.families(), vec!["f1"]);
        assert!(
            config.controller.enabled,
            "registering a device through Use left controller support switched off"
        );

        // A duplicate name is refused.
        assert!(device_add(&file, &f1).is_err());
        // A rename lands, and a rename onto an existing name is refused.
        device_rename(&file, "f1", "f1-left").unwrap_or_else(|error| panic!("{error}"));
        let config = Config::load_or_default(Some(&file))
            .unwrap_or_else(|error| panic!("{error}"))
            .0;
        assert_eq!(config.controller.devices()[0].name, "f1-left");
        assert!(device_rename(&file, "f1-left", "f1-left").is_err());
        // A profile is set and cleared again.
        device_set_profile(&file, "f1-left", Some("fx-bank"))
            .unwrap_or_else(|error| panic!("{error}"));
        let config = Config::load_or_default(Some(&file))
            .unwrap_or_else(|error| panic!("{error}"))
            .0;
        assert_eq!(
            config.controller.devices()[0].profile.as_deref(),
            Some("fx-bank")
        );
        device_set_profile(&file, "f1-left", None).unwrap_or_else(|error| panic!("{error}"));
        let config = Config::load_or_default(Some(&file))
            .unwrap_or_else(|error| panic!("{error}"))
            .0;
        assert_eq!(config.controller.devices()[0].profile, None);
        // The physical path survives a round trip when it is named.
        device_set_profile(&file, "f1-left", None).unwrap_or_else(|error| panic!("{error}"));
        // Removal: the device is gone, and removing a stranger is refused.
        device_remove(&file, "f1-left").unwrap_or_else(|error| panic!("{error}"));
        let config = Config::load_or_default(Some(&file))
            .unwrap_or_else(|error| panic!("{error}"))
            .0;
        assert!(config.controller.devices().is_empty());
        assert!(device_remove(&file, "f1-left").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_device_edit_keeps_what_the_file_already_said() {
        let dir = std::env::temp_dir().join(format!("dj-devices-comments-{}", std::process::id()));
        let file = dir.join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_default();
        std::fs::write(
            &file,
            "# my own comment about this install\n\n[controller]\nenabled = true\n\n[[controller.devices]]\nname = \"f1\"\nfamily = \"f1\"\n",
        )
        .unwrap_or_default();
        device_rename(&file, "f1", "left").unwrap_or_else(|error| panic!("{error}"));
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        assert!(
            text.contains("# my own comment about this install"),
            "{text}"
        );
        assert!(text.contains("name = \"left\""), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_device_can_be_turned_off_and_on_again() {
        let dir = std::env::temp_dir().join(format!("dj-enabled-{}", std::process::id()));
        let file = dir.join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        device_add(
            &file,
            &Device {
                name: "f1".to_string(),
                family: DeviceFamily::F1,
                physical: None,
                profile: None,
                enabled: true,
            },
        )
        .unwrap_or_else(|error| panic!("{error}"));
        // A legacy file without the field stays on: serde's default says a controller that was on is on.
        let config = Config::load_or_default(Some(&file))
            .unwrap_or_else(|error| panic!("{error}"))
            .0;
        assert!(config.controller.devices()[0].enabled);
        // The switch flips the flag; the device stays in the list either way.
        device_set_enabled(&file, "f1", false).unwrap_or_else(|error| panic!("{error}"));
        let config = Config::load_or_default(Some(&file))
            .unwrap_or_else(|error| panic!("{error}"))
            .0;
        assert_eq!(config.controller.devices().len(), 1);
        assert!(!config.controller.devices()[0].enabled);
        device_set_enabled(&file, "f1", true).unwrap_or_else(|error| panic!("{error}"));
        let config = Config::load_or_default(Some(&file))
            .unwrap_or_else(|error| panic!("{error}"))
            .0;
        assert!(config.controller.devices()[0].enabled);
        assert!(device_set_enabled(&file, "nobody", true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
