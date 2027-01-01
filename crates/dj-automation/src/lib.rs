//! Scripts and the event scheduler: pure logic, no engine, no I/O.

// A script is a JSON document the client sends to the engine: an ordered list of events, each with a trigger and
// the actions it fires. This crate is the one place that turns that document into something safe to run — a
// validated `dj_domain::Script` — and the one place that turns a trigger plus the deck's position into a target
// the scheduler can hand to the audio path.

// Nothing here knows about the graph, a socket, or a thread. The scheduler (in `apps/dj-engine`) does the timing;
// this crate says what a trigger means and what it costs to reach it.

use dj_domain::{BeatGrid, Script, Trigger, TriggerTarget};

/// The largest script JSON the engine will hold: a document is a trigger table, not a file.
pub const MAX_JSON_BYTES: usize = 64 * 1024;

/// The largest event list a script may carry: a script is a sequence of trigger -> action pairs,
/// not a program.
pub const MAX_EVENTS: usize = 256;

/// The largest number of scripts the engine will hold at once: a handful of trigger tables,
/// not a program.
pub const MAX_SCRIPTS: usize = 32;

/// Why a script could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptError {
    /// The JSON did not parse.
    MalformedJson(String),
    /// The JSON is larger than the engine will hold.
    JsonTooLarge { bytes: usize, max: usize },
    /// A script carries more events than the engine will hold.
    TooManyEvents { events: usize, max: usize },
    /// The id is missing or empty.
    EmptyId,
    /// The id names a file the engine would have to write, and it cannot: it contains characters
    /// that are not safe in a file name.
    UnsafeId(String),
    /// The deck is missing: a trigger fires on a deck, and an event with no deck is refused.
    MissingDeck,
    /// A linked script carries no binding.
    MissingBinding,
    /// A linked script carries a binding with no fingerprint.
    EmptyBindingFingerprint,
    /// A script carries a field that its kind does not allow.
    UnexpectedField(&'static str),
    /// The script holds no events.
    EmptyEvents,
    /// An event names no action or command.
    EmptyActions(usize),
    /// An action needs a value or direction and cannot be represented by a discrete `do` name.
    ActionNeedsCommand { event: usize, action: String },
    /// A read-only or recursive command cannot run as a scheduled event.
    UnsupportedCommand { event: usize, command: String },
    /// An action is not in the closed vocabulary.
    UnknownAction { event: usize, action: String },
    /// A trigger is out of range.
    InvalidTrigger { event: usize, reason: String },
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScriptError::MalformedJson(message) => write!(f, "malformed script JSON: {message}"),
            ScriptError::JsonTooLarge { bytes, max } => {
                write!(f, "script JSON is {bytes} bytes, over the {max} byte limit")
            }
            ScriptError::TooManyEvents { events, max } => {
                write!(
                    f,
                    "script holds {events} events, over the {max} event limit"
                )
            }
            ScriptError::EmptyId => write!(f, "the script has no id"),
            ScriptError::UnsafeId(id) => {
                write!(f, "the script id {id:?} is not safe for a file name")
            }
            ScriptError::MissingDeck => write!(f, "the script names no deck"),
            ScriptError::MissingBinding => write!(f, "a linked script carries no binding"),
            ScriptError::EmptyBindingFingerprint => {
                write!(f, "the binding of a linked script carries no fingerprint")
            }
            ScriptError::UnexpectedField(field) => {
                write!(f, "this kind of script carries no {field}")
            }
            ScriptError::EmptyEvents => write!(f, "the script holds no events"),
            ScriptError::EmptyActions(index) => {
                write!(f, "event {index} names no action or command")
            }
            ScriptError::ActionNeedsCommand { event, action } => write!(
                f,
                "event {event} action {action:?} needs a value or direction; use a DjCommand in commands"
            ),
            ScriptError::UnsupportedCommand { event, command } => {
                write!(f, "event {event} cannot schedule command {command}")
            }
            ScriptError::UnknownAction { event, action } => {
                write!(
                    f,
                    "event {event} names an action the vocabulary does not know: {action}"
                )
            }
            ScriptError::InvalidTrigger { event, reason } => {
                write!(
                    f,
                    "event {event} has a trigger that cannot be reached: {reason}"
                )
            }
        }
    }
}

impl std::error::Error for ScriptError {}

/// Parse and validate a script from its JSON form.
///
/// The parse is the validation: a malformed document is refused, and a document that parses is still checked —
/// a typo in an action name must be an error at load, not a silent dead event.
pub fn parse(json: &str) -> Result<Script, ScriptError> {
    if json.len() > MAX_JSON_BYTES {
        return Err(ScriptError::JsonTooLarge {
            bytes: json.len(),
            max: MAX_JSON_BYTES,
        });
    }
    let script: Script = serde_json::from_str(json)
        .map_err(|error| ScriptError::MalformedJson(error.to_string()))?;
    validate(&script)?;
    Ok(script)
}

/// Validate a parsed script: every field, every event, every action, every trigger.
///
/// The kinds are checked first: a script of a kind that carries no deck must not carry one, and a
/// linked script must carry the composition it is bound to. The deck of a v1 deck-bound script is
/// required — it is where the script fires when it is started.
pub fn validate(script: &Script) -> Result<(), ScriptError> {
    if script.id.trim().is_empty() {
        return Err(ScriptError::EmptyId);
    }
    if !is_safe_id(&script.id) {
        return Err(ScriptError::UnsafeId(script.id.clone()));
    }
    let kind = script.kind.unwrap_or(dj_domain::ScriptKind::Deck);
    match kind {
        dj_domain::ScriptKind::Global => {
            if script.deck.is_some() {
                return Err(ScriptError::UnexpectedField("deck"));
            }
            if script.binding.is_some() {
                return Err(ScriptError::UnexpectedField("binding"));
            }
        }
        dj_domain::ScriptKind::Linked => {
            if script.deck.is_some() {
                return Err(ScriptError::UnexpectedField("deck"));
            }
            let binding = script.binding.as_ref().ok_or(ScriptError::MissingBinding)?;
            if binding.fingerprint.trim().is_empty() {
                return Err(ScriptError::EmptyBindingFingerprint);
            }
        }
        dj_domain::ScriptKind::Deck => {
            if script.deck.is_none() {
                return Err(ScriptError::MissingDeck);
            }
            if script.binding.is_some() {
                return Err(ScriptError::UnexpectedField("binding"));
            }
        }
    }
    if script.events.is_empty() {
        return Err(ScriptError::EmptyEvents);
    }
    if script.events.len() > MAX_EVENTS {
        return Err(ScriptError::TooManyEvents {
            events: script.events.len(),
            max: MAX_EVENTS,
        });
    }
    for (index, event) in script.events.iter().enumerate() {
        if event.actions.is_empty() && event.commands.is_empty() {
            return Err(ScriptError::EmptyActions(index));
        }
        for action in &event.actions {
            let parsed = dj_controller_core::Action::parse(action).ok_or_else(|| {
                ScriptError::UnknownAction {
                    event: index,
                    action: action.clone(),
                }
            })?;
            if !parsed.discrete() {
                return Err(ScriptError::ActionNeedsCommand {
                    event: index,
                    action: action.clone(),
                });
            }
        }
        for command in &event.commands {
            match command {
                dj_domain::DjCommand::QueryCollection { .. }
                | dj_domain::DjCommand::QueryPlaylist { .. }
                | dj_domain::DjCommand::Script { .. } => {
                    return Err(ScriptError::UnsupportedCommand {
                        event: index,
                        command: format!("{command:?}"),
                    });
                }
                dj_domain::DjCommand::Action { name, .. } => {
                    let parsed = dj_controller_core::Action::parse(name).ok_or_else(|| {
                        ScriptError::UnknownAction {
                            event: index,
                            action: name.clone(),
                        }
                    })?;
                    if !parsed.discrete() {
                        return Err(ScriptError::ActionNeedsCommand {
                            event: index,
                            action: name.clone(),
                        });
                    }
                }
                _ => {}
            }
        }
        validate_trigger(&event.at).map_err(|reason| ScriptError::InvalidTrigger {
            event: index,
            reason,
        })?;
    }
    Ok(())
}

/// Rewrite an action's deck prefix to another deck.
///
/// An action names its deck in the first segment: `deck_a.play` targets deck A. A global or a
/// linked script fires on the deck it was started with, so an action named for deck A that fires
/// there must read `deck_c.play`. Non-deck actions — `master_gain`, `browser_cursor` — have no
/// prefix to rewrite and pass unchanged.
#[must_use]
pub fn rebase_action(action: &str, anchor: dj_domain::DeckId) -> String {
    let Some(rest) = action.strip_prefix("deck_") else {
        return action.to_string();
    };
    let anchor_letter = match anchor {
        dj_domain::DeckId::A => 'a',
        dj_domain::DeckId::B => 'b',
        dj_domain::DeckId::C => 'c',
        dj_domain::DeckId::D => 'd',
    };
    if rest.starts_with(anchor_letter) {
        return action.to_string();
    }
    let Some((_old_letter, tail)) = rest.split_at_checked(1) else {
        return action.to_string();
    };
    format!("deck_{anchor_letter}{tail}")
}

/// Rebase a deck-addressed command to the script's anchor deck.
///
/// Global and linked scripts follow their selected composition. A direct MCP command contains an explicit deck,
/// so replace that target with the anchor while preserving every other argument. Global mixer commands without a
/// deck (for example `SetCrossfader`) remain unchanged.
#[must_use]
pub fn rebase_command(
    mut command: dj_domain::DjCommand,
    anchor: dj_domain::DeckId,
) -> dj_domain::DjCommand {
    use dj_domain::DjCommand;
    match &mut command {
        DjCommand::Action { name, .. } => *name = rebase_action(name, anchor),
        DjCommand::Play { deck, .. }
        | DjCommand::Load { deck, .. }
        | DjCommand::AnalyzeTempo { deck, .. }
        | DjCommand::SetAnalysisLock { deck, .. }
        | DjCommand::EditGrid { deck, .. }
        | DjCommand::Eject { deck }
        | DjCommand::Metronome { deck, .. }
        | DjCommand::SetLoopMode { deck, .. }
        | DjCommand::SetPadLoop { deck, .. }
        | DjCommand::SetCueMeta { deck, .. }
        | DjCommand::Cue { deck, .. }
        | DjCommand::SetRangePoint { deck, .. }
        | DjCommand::SeekFrames { deck, .. }
        | DjCommand::SetReverse { deck, .. }
        | DjCommand::SetSlip { deck, .. }
        | DjCommand::SetStemSelection { deck, .. }
        | DjCommand::BeatJump { deck, .. }
        | DjCommand::SetTempoRatio { deck, .. }
        | DjCommand::Sync { deck, .. }
        | DjCommand::Master { deck }
        | DjCommand::Hand { deck, .. }
        | DjCommand::Nudge { deck, .. }
        | DjCommand::SetChannelGain { deck, .. }
        | DjCommand::SetChannelEq { deck, .. }
        | DjCommand::SetChannelFader { deck, .. }
        | DjCommand::SetChannelCue { deck, .. }
        | DjCommand::SetChannelSend { deck, .. }
        | DjCommand::SetDeckFx { deck, .. }
        | DjCommand::SetLoop { deck, .. }
        | DjCommand::LoopBeats { deck, .. }
        | DjCommand::LoopMove { deck, .. }
        | DjCommand::LoopPress { deck } => *deck = anchor,
        _ => {}
    }
    command
}

/// An id is safe in a file name: short, simple, and never a relative path.
///
/// The engine writes one JSON per script into a per-user directory; an id that contains a
/// path separator or a leading dot would either fail the write or write outside the directory,
/// so it is refused at load rather than at the file system.
fn is_safe_id(id: &str) -> bool {
    let length = id.chars().count();
    (1..=64).contains(&length)
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// Check one trigger's range. The grid-carrying triggers are checked against the values that make sense,
/// not against the deck: the grid is resolved against the deck where the scheduler runs.
fn validate_trigger(trigger: &Trigger) -> Result<(), String> {
    match trigger {
        Trigger::AtFrame { frame } => {
            if *frame < 1 {
                return Err("frame must be >= 1".to_string());
            }
        }
        Trigger::Beat { beat } => {
            if !beat.is_finite() || *beat < 1.0 {
                return Err("beat must be finite and >= 1".to_string());
            }
        }
        Trigger::Bar { bar } => {
            if !bar.is_finite() || *bar < 1.0 {
                return Err("bar must be finite and >= 1".to_string());
            }
        }
        Trigger::Cue { slot } => {
            if !(1..=dj_domain::HOTCUE_SLOTS as u8).contains(slot) {
                return Err(format!("slot must be 1..={}", dj_domain::HOTCUE_SLOTS));
            }
        }
        Trigger::LoopStart
        | Trigger::LoopEnd
        | Trigger::RangeStart
        | Trigger::RangeStop
        | Trigger::Now => {}
    }
    Ok(())
}

/// What the deck's position looks like to the scheduler: everything a trigger resolution reads.
///
/// The scheduler builds one of these per wake from the cells, so the pure logic below is testable without a
/// graph, a clock or a thread.
#[derive(Debug, Clone)]
pub struct TriggerContext {
    /// The deck's play head, in source frames.
    pub frame: u64,
    /// Source rate of the track in the deck, in Hz.
    pub source_rate: u32,
    /// Device sample rate the clock is counted at, in Hz.
    pub output_rate: u32,
    /// The device clock at the moment of resolution, in samples.
    pub clock: u64,
    /// Whether the deck is playing forward.
    pub playing: bool,
    /// The deck's beat grid, when it has one.
    pub grid: Option<BeatGrid>,
    /// The saved hotcue frames, index 0 = slot 1.
    pub hotcues: [Option<u64>; dj_domain::HOTCUE_SLOTS],
    /// The active loop region, when the deck holds one.
    pub loop_region: Option<(u64, u64)>,
    /// The saved range points, when the DJ set one.
    pub range_start: Option<u64>,
    /// The saved range stop point, when the DJ set one.
    pub range_stop: Option<u64>,
    /// The deck's playback step: source frames per device sample.
    ///
    /// Zero means the deck is not moving — the head is still, a hand holds the record, or the deck is paused.
    /// An event whose target is unreachable on a still deck is skipped, not fired.
    pub step: f64,
}

/// Why a trigger did not resolve to a target the scheduler can fire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skipped {
    /// The trigger needs a grid and the deck has none.
    NoGrid,
    /// The trigger needs the active loop and the deck holds none.
    NoLoop,
    /// The trigger needs a saved range and the deck holds none.
    NoRange,
    /// The trigger needs a hotcue and the deck's slot is empty.
    NoCue,
    /// The deck is not moving: the target cannot be reached.
    NotPlaying,
}

impl std::fmt::Display for Skipped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Skipped::NoGrid => write!(f, "the deck holds no grid"),
            Skipped::NoLoop => write!(f, "the deck holds no active loop"),
            Skipped::NoRange => write!(f, "the deck holds no saved range"),
            Skipped::NoCue => write!(f, "the hotcue slot is empty"),
            Skipped::NotPlaying => write!(f, "the deck is not moving"),
        }
    }
}

/// Resolve a trigger to the target the scheduler should fire, or to why it cannot.
///
/// `Now` fires at the current frame with the current clock: the event is already due.
pub fn resolve(trigger: &Trigger, ctx: &TriggerContext) -> Result<TriggerTarget, Skipped> {
    let frame = match trigger {
        Trigger::Now => {
            return Ok(TriggerTarget {
                frame: ctx.frame,
                effective_sample: ctx.clock,
            });
        }
        Trigger::AtFrame { frame } => *frame,
        Trigger::Beat { beat } => {
            let grid = ctx.grid.as_ref().ok_or(Skipped::NoGrid)?;
            let frame = grid.frame_of_beat(*beat, f64::from(ctx.source_rate));
            if !frame.is_finite() || frame < 1.0 {
                return Err(Skipped::NoGrid);
            }
            frame.round() as u64
        }
        Trigger::Bar { bar } => {
            let grid = ctx.grid.as_ref().ok_or(Skipped::NoGrid)?;
            let beats_per_bar = grid.beats_per_bar();
            if beats_per_bar < 1 {
                return Err(Skipped::NoGrid);
            }
            let beat = (*bar - 1.0) * f64::from(beats_per_bar) + 1.0;
            let frame = grid.frame_of_beat(beat, f64::from(ctx.source_rate));
            if !frame.is_finite() || frame < 1.0 {
                return Err(Skipped::NoGrid);
            }
            frame.round() as u64
        }
        Trigger::Cue { slot } => {
            ctx.hotcues[usize::from(*slot).saturating_sub(1)].ok_or(Skipped::NoCue)?
        }
        Trigger::LoopStart => {
            let (start, _) = ctx.loop_region.ok_or(Skipped::NoLoop)?;
            start
        }
        Trigger::LoopEnd => {
            let (_, end) = ctx.loop_region.ok_or(Skipped::NoLoop)?;
            end
        }
        Trigger::RangeStart => ctx.range_start.ok_or(Skipped::NoRange)?,
        Trigger::RangeStop => ctx.range_stop.ok_or(Skipped::NoRange)?,
    };
    // A deck that is not moving cannot reach anything but an event that fires now. A target the play head
    // already passed is still due — the frame is behind the head and the event fires immediately.
    if ctx.step <= 0.0 && frame > ctx.frame {
        return Err(Skipped::NotPlaying);
    }
    Ok(TriggerTarget {
        frame,
        effective_sample: effective_sample(ctx, frame),
    })
}

/// The device-clock sample at which the deck reaches `frame`, given the current position and step.
///
/// When the target is behind the play head (the deck overshoots, or the event is already due), the
/// deadline is the current clock: the event fires immediately rather than waiting a full turn around.
fn effective_sample(ctx: &TriggerContext, frame: u64) -> u64 {
    if frame <= ctx.frame || ctx.step <= 0.0 {
        return ctx.clock;
    }
    let distance = frame - ctx.frame;
    let samples = distance as f64 / ctx.step;
    ctx.clock.saturating_add(samples.ceil() as u64)
}

/// A script that is running, with its state: the pure part of the scheduler.
///
/// The scheduler thread (`apps/dj-engine`) holds one of these per script, fires events through the ordinary
/// submission path, and hands the whole list to the publisher. This module is the only place the fire logic
/// lives, so the whole thing is testable without a graph.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptRun {
    /// The loaded script.
    pub script: Script,
    /// The deck the events fire on: the anchor chosen at start. Absent for a v1 deck-bound
    /// script, where the script's own deck is the anchor.
    pub anchor: Option<dj_domain::DeckId>,
    /// Which phase the script is in.
    pub phase: dj_domain::ScriptPhase,
    /// How many events have fired.
    pub fired: usize,
    /// How many events were skipped (target unreachable, deck gone, ...).
    pub skipped: usize,
    /// The index of the first event not yet fired.
    pub next_event: Option<usize>,
    /// Why the script failed, while `phase == Failed`.
    pub failure: Option<String>,
}

impl ScriptRun {
    /// A fresh run for a loaded script.
    pub fn new(script: Script) -> Self {
        Self {
            script,
            anchor: None,
            phase: dj_domain::ScriptPhase::Loaded,
            fired: 0,
            skipped: 0,
            next_event: Some(0),
            failure: None,
        }
    }

    /// The deck the script fires on: the anchor chosen at start, or the deck the v1 script
    /// already carries.
    pub fn anchor(&self) -> Option<dj_domain::DeckId> {
        self.anchor.or(self.script.deck)
    }

    /// The public state, for the snapshot.
    pub fn state(&self) -> dj_domain::ScriptState {
        dj_domain::ScriptState {
            id: self.script.id.clone(),
            name: self.script.name.clone(),
            deck: self.script.deck,
            kind: Some(self.script.kind.unwrap_or(dj_domain::ScriptKind::Deck)),
            binding: self.script.binding.clone(),
            phase: self.phase,
            events_total: self.script.events.len(),
            fired: self.fired,
            skipped: self.skipped,
            next_event: self.next_event,
            failure: self.failure.clone(),
        }
    }

    /// The next event that has not fired, if any.
    pub fn next_event(&self) -> Option<(usize, &dj_domain::ScriptEvent)> {
        self.next_event.and_then(|index| {
            if index < self.script.events.len() {
                Some((index, &self.script.events[index]))
            } else {
                None
            }
        })
    }

    /// Whether the script has any events left.
    pub fn pending(&self) -> bool {
        self.next_event
            .is_some_and(|index| index < self.script.events.len())
    }

    /// Start the run: the script becomes running and the first event is due.
    ///
    /// The anchor is the deck the events fire on: the caller chooses it for a global or a
    /// linked script, and leaves it absent for a v1 deck-bound script, whose own deck is the
    /// anchor.
    pub fn start(&mut self, anchor: Option<dj_domain::DeckId>) {
        if matches!(self.phase, dj_domain::ScriptPhase::Loaded) {
            self.phase = dj_domain::ScriptPhase::Running;
            self.anchor = anchor;
            self.next_event = Some(0);
        }
    }

    /// Stop the run: the events not yet fired never fire.
    pub fn stop(&mut self) {
        self.phase = dj_domain::ScriptPhase::Stopped;
        self.next_event = None;
    }

    /// Reset the run to Loaded, ready to start again from the first event: the counters and the
    /// anchor are forgotten, the definition is kept.
    pub fn reset(&mut self) {
        self.phase = dj_domain::ScriptPhase::Loaded;
        self.anchor = None;
        self.fired = 0;
        self.skipped = 0;
        self.next_event = Some(0);
        self.failure = None;
    }

    /// Finish the run because every event was handled.
    fn finish(&mut self) {
        self.phase = dj_domain::ScriptPhase::Done;
        self.next_event = None;
    }

    /// Fire the first event that is due: resolve it and mark it fired, or skip it, or fail it.
    ///
    /// Returns the event that fired, with its actions and commands, or `None` when nothing fired this wake.
    pub fn fire_due(&mut self, ctx: &TriggerContext) -> Option<dj_domain::ScriptEvent> {
        if self.phase != dj_domain::ScriptPhase::Running {
            return None;
        }
        let (_index, event) = self.next_event()?;
        let event = event.clone();
        match resolve(&event.at, ctx) {
            Ok(target) => {
                if target.frame > ctx.frame && target.effective_sample > ctx.clock {
                    // Not due yet: the scheduler will wait for this one.
                    return None;
                }
                self.fired += 1;
                self.advance();
                Some(event)
            }
            Err(_skipped) => {
                self.skipped += 1;
                self.advance();
                None
            }
        }
    }

    /// Skip the next event: the target is unreachable or the deck is not moving.
    pub fn skip_next(&mut self) {
        if self.phase != dj_domain::ScriptPhase::Running {
            return;
        }
        self.skipped += 1;
        self.advance();
    }

    /// Move to the next un-fired event; finish when none remain.
    fn advance(&mut self) {
        let total = self.script.events.len();
        let next = self.next_event.map_or(0, |index| index + 1);
        if next >= total {
            self.finish();
        } else {
            self.next_event = Some(next);
        }
    }

    /// Mark the script failed: the phase change is the record, `failure` the reason.
    pub fn fail(&mut self, reason: String) {
        self.phase = dj_domain::ScriptPhase::Failed;
        self.failure = Some(reason);
        self.next_event = None;
    }
}

/// Whether a resolved event is due right now: its effective sample is at or behind the clock.
pub fn due(target: &TriggerTarget, clock: u64) -> bool {
    target.effective_sample <= clock
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use dj_domain::{ScriptEvent, Trigger};

    fn event(trigger: Trigger, actions: &[&str]) -> ScriptEvent {
        ScriptEvent {
            at: trigger,
            actions: actions.iter().map(|action| action.to_string()).collect(),
            commands: Vec::new(),
        }
    }

    fn script(events: Vec<ScriptEvent>) -> Script {
        Script {
            id: "test".to_string(),
            name: "test".to_string(),
            deck: Some(dj_domain::DeckId::A),
            kind: None,
            binding: None,
            events,
        }
    }

    #[test]
    fn parse_refuses_malformed_json() {
        assert!(parse("not json").is_err());
        assert!(parse("{\"id\": \"\"}").is_err());
    }

    #[test]
    fn parse_refuses_empty_id() {
        let value = r#"{"id":"","name":"x","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(parse(value), Err(ScriptError::EmptyId)));
    }

    #[test]
    fn parse_refuses_missing_deck() {
        let value =
            r#"{"id":"x","name":"x","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(parse(value), Err(ScriptError::MissingDeck)));
    }

    #[test]
    fn parse_refuses_empty_events() {
        let value = r#"{"id":"x","name":"x","deck":"A","events":[]}"#;
        assert!(matches!(parse(value), Err(ScriptError::EmptyEvents)));
    }

    #[test]
    fn parse_refuses_unknown_action() {
        let value = r#"{"id":"x","name":"x","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.teleport"]}]}"#;
        assert!(matches!(
            parse(value),
            Err(ScriptError::UnknownAction { .. })
        ));
    }

    #[test]
    fn parse_refuses_out_of_range_trigger() {
        let value = r#"{"id":"x","name":"x","deck":"A","events":[{"at":{"type":"beat","beat":0.5},"do":["deck_a.play"]}]}"#;
        assert!(matches!(
            parse(value),
            Err(ScriptError::InvalidTrigger { .. })
        ));
    }

    #[test]
    fn parse_accepts_a_valid_script() {
        let value = r#"{"id":"x","name":"X","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play","deck_a.master"]}]}"#;
        let script = parse(value).expect("valid script parses");
        assert_eq!(script.events.len(), 1);
        assert_eq!(script.events[0].actions.len(), 2);
    }

    #[test]
    fn a_global_script_parses_without_a_deck() {
        let value = r#"{"id":"x","name":"X","kind":"global","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        let script = parse(value).expect("valid global script parses");
        assert_eq!(script.kind, Some(dj_domain::ScriptKind::Global));
        assert_eq!(script.deck, None);
        assert_eq!(script.binding, None);
    }

    #[test]
    fn a_global_script_refuses_a_deck_or_a_binding() {
        let with_deck = r#"{"id":"x","name":"X","kind":"global","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(
            parse(with_deck),
            Err(ScriptError::UnexpectedField("deck"))
        ));
        let with_binding = r#"{"id":"x","name":"X","kind":"global","binding":{"fingerprint":"abc"},"events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(
            parse(with_binding),
            Err(ScriptError::UnexpectedField("binding"))
        ));
    }

    #[test]
    fn a_linked_script_parses_with_a_binding() {
        let value = r#"{"id":"x","name":"X","kind":"linked","binding":{"fingerprint":"size:head:tail","path":"/music/song.flac"},"events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        let script = parse(value).expect("valid linked script parses");
        assert_eq!(script.kind, Some(dj_domain::ScriptKind::Linked));
        let binding = script.binding.expect("binding");
        assert_eq!(binding.fingerprint, "size:head:tail");
        assert_eq!(binding.path.as_deref(), Some("/music/song.flac"));
    }

    #[test]
    fn a_linked_script_refuses_a_missing_binding_or_a_deck() {
        let no_binding = r#"{"id":"x","name":"X","kind":"linked","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(
            parse(no_binding),
            Err(ScriptError::MissingBinding)
        ));
        let empty_fingerprint = r#"{"id":"x","name":"X","kind":"linked","binding":{"fingerprint":""},"events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(
            parse(empty_fingerprint),
            Err(ScriptError::EmptyBindingFingerprint)
        ));
        let with_deck = r#"{"id":"x","name":"X","kind":"linked","deck":"A","binding":{"fingerprint":"abc"},"events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(
            parse(with_deck),
            Err(ScriptError::UnexpectedField("deck"))
        ));
    }

    #[test]
    fn a_deck_bound_script_refuses_a_binding() {
        let value = r#"{"id":"x","name":"X","deck":"A","binding":{"fingerprint":"abc"},"events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(
            parse(value),
            Err(ScriptError::UnexpectedField("binding"))
        ));
    }

    #[test]
    fn the_id_must_be_safe_for_a_file_name() {
        let value = r#"{"id":"a/b","name":"X","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(parse(value), Err(ScriptError::UnsafeId(_))));
        let value = r#"{"id":".hidden","name":"X","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
        assert!(matches!(parse(value), Err(ScriptError::UnsafeId(_))));
    }

    #[test]
    fn a_global_action_is_rebased_onto_the_anchor_deck() {
        let anchor = dj_domain::DeckId::C;
        assert_eq!(rebase_action("deck_a.play", anchor), "deck_c.play");
        assert_eq!(rebase_action("deck_a.hotcue_3", anchor), "deck_c.hotcue_3");
        assert_eq!(rebase_action("master_gain", anchor), "master_gain");
        assert_eq!(rebase_action("deck_c.play", anchor), "deck_c.play");
    }

    #[test]
    fn reset_clears_the_run_and_keeps_the_definition() {
        let mut run = ScriptRun::new(script(vec![event(Trigger::Now, &["deck_a.play"])]));
        run.start(None);
        run.fired = 1;
        run.skipped = 1;
        run.failure = Some("boom".to_string());
        run.anchor = Some(dj_domain::DeckId::B);
        run.reset();
        assert_eq!(run.phase, dj_domain::ScriptPhase::Loaded);
        assert_eq!(run.fired, 0);
        assert_eq!(run.skipped, 0);
        assert_eq!(run.failure, None);
        assert_eq!(run.anchor, None);
        assert_eq!(run.next_event, Some(0));
        assert_eq!(run.script.events.len(), 1);
    }

    #[test]
    fn resolve_now_is_due_immediately() {
        let ctx = TriggerContext {
            frame: 100,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: None,
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        let target = resolve(&Trigger::Now, &ctx).expect("now resolves");
        assert_eq!(target.frame, 100);
        assert_eq!(target.effective_sample, 500);
    }

    #[test]
    fn resolve_at_frame_waits_for_the_head() {
        let ctx = TriggerContext {
            frame: 100,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: None,
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        let target = resolve(&Trigger::AtFrame { frame: 200 }, &ctx).expect("resolves");
        assert_eq!(target.frame, 200);
        assert_eq!(target.effective_sample, 600);
    }

    #[test]
    fn resolve_at_frame_behind_the_head_fires_now() {
        let ctx = TriggerContext {
            frame: 300,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: None,
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        let target = resolve(&Trigger::AtFrame { frame: 200 }, &ctx).expect("resolves");
        assert_eq!(target.effective_sample, 500);
    }

    #[test]
    fn resolve_requires_a_grid_for_beat_and_bar() {
        let ctx = TriggerContext {
            frame: 100,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: None,
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        assert!(matches!(
            resolve(&Trigger::Beat { beat: 4.0 }, &ctx),
            Err(Skipped::NoGrid)
        ));
        assert!(matches!(
            resolve(&Trigger::Bar { bar: 2.0 }, &ctx),
            Err(Skipped::NoGrid)
        ));
    }

    #[test]
    fn resolve_requires_the_loop_for_loop_triggers() {
        let ctx = TriggerContext {
            frame: 100,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: None,
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        assert!(matches!(
            resolve(&Trigger::LoopStart, &ctx),
            Err(Skipped::NoLoop)
        ));
        assert!(matches!(
            resolve(&Trigger::LoopEnd, &ctx),
            Err(Skipped::NoLoop)
        ));
    }

    #[test]
    fn resolve_requires_a_range_for_range_triggers() {
        let ctx = TriggerContext {
            frame: 100,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: Some((50, 200)),
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        assert!(matches!(
            resolve(&Trigger::RangeStart, &ctx),
            Err(Skipped::NoRange)
        ));
        assert!(matches!(
            resolve(&Trigger::RangeStop, &ctx),
            Err(Skipped::NoRange)
        ));
    }

    #[test]
    fn resolve_requires_a_hotcue_for_cue_triggers() {
        let ctx = TriggerContext {
            frame: 100,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: None,
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        assert!(matches!(
            resolve(&Trigger::Cue { slot: 1 }, &ctx),
            Err(Skipped::NoCue)
        ));
    }

    #[test]
    fn run_fires_an_event_that_is_due() {
        let mut run = ScriptRun::new(script(vec![event(Trigger::Now, &["deck_a.play"])]));
        run.start(None);
        let ctx = TriggerContext {
            frame: 100,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: None,
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        let fired = run.fire_due(&ctx);
        assert_eq!(
            fired.map(|event| event.actions),
            Some(vec!["deck_a.play".to_string()])
        );
        assert_eq!(run.fired, 1);
        assert_eq!(run.phase, dj_domain::ScriptPhase::Done);
    }

    #[test]
    fn run_skips_an_event_that_is_unreachable() {
        let mut run = ScriptRun::new(script(vec![event(Trigger::LoopStart, &["deck_a.play"])]));
        run.start(None);
        let ctx = TriggerContext {
            frame: 100,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: None,
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        assert_eq!(run.fire_due(&ctx), None);
        assert_eq!(run.skipped, 1);
        assert_eq!(run.phase, dj_domain::ScriptPhase::Done);
    }

    #[test]
    fn run_waits_for_a_future_event() {
        let mut run = ScriptRun::new(script(vec![event(
            Trigger::AtFrame { frame: 200 },
            &["deck_a.play"],
        )]));
        run.start(None);
        let ctx = TriggerContext {
            frame: 100,
            source_rate: 48_000,
            output_rate: 48_000,
            clock: 500,
            playing: true,
            grid: None,
            hotcues: [None; dj_domain::HOTCUE_SLOTS],
            loop_region: None,
            range_start: None,
            range_stop: None,
            step: 1.0,
        };
        assert_eq!(run.fire_due(&ctx), None);
        assert_eq!(run.fired, 0);
        assert_eq!(run.next_event, Some(0));
    }
}
