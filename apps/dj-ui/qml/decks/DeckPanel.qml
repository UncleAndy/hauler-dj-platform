// A deck panel driven entirely by the engine snapshot (DJP-ARCH-004).
//
// The arrangement follows the reference: the deck's letter and the track's title share one line, the
// zoomed strip takes the room, the whole track sits under it as a thin overview, and the transport
// controls are a row at the bottom. There is no load button: tracks come from the browser, into the
// deck's own button there, which is also the only place that has to say "this deck is playing". Nothing is optimistic: pressing Play sends a command and waits,
// and the button only reads "playing" once a snapshot says so.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import DjPlatform.Ui
import "../views"
import "../mixer"
import "../controls"

Pane {
    id: panel
    // Named so a check can press what the DJ presses: the panel owns the tap→grid arithmetic.
    objectName: "deckPanel_" + panel.deckId
    /// Где встало меню размера, в координатах окна, посчитанное в момент вопроса.
    ///
    /// Не связкой: `mapToItem()` — вызов, и связка может остаться с числами, снятыми до раскладки. Стенд
    /// зовёт эту функцию после открытия меню и получает то, что нарисовано.
    function metreMenuAt() {
        const content = metreMenu.contentItem.mapToItem(metreButton, 0, 0);
        return {
            "x": content.x - metreMenu.leftPadding,
            "y": content.y - metreMenu.topPadding,
            "buttonHeight": metreButton.height
        };
    }

    required property string deckId
    required property string deckLabel
    // A deck with less room than its rows need folds the rows a hand can live without — the grid editor
    // and the loop strip — and never the wave. The floor is measured, not guessed: header, transport and
    // margins cost 76 px, and the wave needs 40 px of its own (`--layout-check`, 2026-11-19).
    readonly property bool compact: height < 120
    // The deck the browser will load into; the panel shows it instead of leaving the user to guess.
    property bool targeted: false
    signal chosen()

    background: Rectangle {
        objectName: "deckFrame_" + panel.deckId
        color: UiSettings.themePanel
        // The frame answers one question — is this deck playing? A border that marks the browser's
        // target instead sits on one deck for ever and says nothing about the sound.
        border.color: panel.playing ? UiSettings.themeAccent : UiSettings.themeBorder
        border.width: panel.playing ? 2 : 1
        radius: 2

        // The end warning: a red frame that breathes, not a lamp that changes colour once — a DJ looking at the other
        // deck would miss a one-off change (owner's request, 25.11). It sits over the deck's own border and leaves the
        // controls alone: the hand still has to reach them while the track runs out.
        Rectangle {
            objectName: "endWarning_" + panel.deckId
            anchors.fill: parent
            radius: parent.radius
            color: "transparent"
            border.color: UiSettings.themeDanger
            border.width: 3
            visible: panel.endWarning
            // Off while it is invisible: an animation left running on a deck that is nowhere near its end burns a
            // frame's worth of work twenty times a second for nothing.
            SequentialAnimation on opacity {
                running: panel.endWarning
                loops: Animation.Infinite
                NumberAnimation { to: 1.0; duration: 380; easing.type: Easing.InOutQuad }
                PauseAnimation { duration: 40 }
                NumberAnimation { to: 0.1; duration: 380; easing.type: Easing.InOutQuad }
                PauseAnimation { duration: 40 }
            }
            opacity: 0.1
        }

        MouseArea {
            anchors.fill: parent
            // Behind the controls: a click on empty panel space chooses this deck as the browser's
            // target, a click on a control does what the control says.
            onClicked: panel.chosen()
        }
    }

    readonly property bool live: Bridge.connected

    /// The Loop press count last answered: -1 until the first snapshot has taught where it stands.
    property int loopPressSeen: -1
    // Whether a hand on the waveform is heard is a setting, not a button on every deck: the mode is
    // global and it lives in `UiSettings` (owner's decision, 14.11).
    readonly property var deck: {
        const decks = Bridge.snapshot.decks;
        if (decks === undefined || decks === null || decks.length === undefined) {
            return ({});
        }
        for (let index = 0; index < decks.length; ++index) {
            if (decks[index].deck === panel.deckId) {
                return decks[index];
            }
        }
        return ({});
    }

    readonly property bool playing: panel.deck.playing === true
    /// True while the engine is measuring this deck's tempo again (B02).
    readonly property bool analyzing: panel.deck.analyzing === true
    readonly property var track: panel.deck.track !== undefined ? panel.deck.track : null
    /// The grid this deck carries, or null. A track can arrive without one, and a grid that is missing is
    /// not a grid with no segments: reading `segments` off `undefined` throws, and a binding that throws
    /// answers nothing for the rest of the run.
    readonly property var grid: panel.track !== null && panel.track.grid !== undefined ? panel.track.grid : null
    /// Whether there is a grid to edit at all.
    readonly property bool gridReady: panel.grid !== null
    /// The DJ locked this track's grid: no measurement and no edit may move it.
    readonly property bool analysisLock: panel.deck ? panel.deck.analysis_lock === true : false
    // The collection draws the lock in a column that comes from the index, so a press has to come back as
    // rows: the deck's own snapshot is the witness that the write landed, and the list is asked once it does.
    property bool lockPending: false
    property bool lockWanted: false
    /// Grid edits are open only while there is a grid to edit and nobody has locked it.
    readonly property bool gridEditable: panel.gridReady && !panel.analysisLock
                                      && panel.grid.segments !== undefined
                                      && panel.grid.segments.length > 0
    /// The tools that can change the grid at all. They stay live while there is nothing to read yet — a
    /// track without a grid needs its creators — and the lock takes every one of them, creators included.
    readonly property bool gridToolsLive: panel.track !== null && !panel.analysisLock
    /// The file's own rate: a millisecond is `rate / 1000` frames of the track, not of the device.
    readonly property int gridRate: panel.deck.source_rate > 0 ? panel.deck.source_rate : 48000
    /// Taps in the last few seconds, for the tempo the DJ beats out by hand.
    property var taps: []
    /// When the snapshot behind `deck` arrived. A tap is a moment of the hand and the snapshot is up to a
    /// screen frame old, so the play head is carried forward from here (`frameAtTap`).
    property double snapshotMs: 0
    /// The track the series belongs to: another track starts another series.
    property string tapPath: ""

    /// Move the grid by ten milliseconds: one press is one step, and the ear is the judge.
    /// The tempo the buttons last asked for and the engine has not published yet.
    ///
    /// A snapshot arrives at display rate, so two presses in the same frame both read the tempo from
    /// before the first one — and the second press then asks for the same number, so the tempo moves by
    /// one tenth instead of two. This is not a copy of the state for display: nothing draws it, and it is
    /// dropped the moment the published tempo agrees with it.
    property real pendingBpm: 0
    onLocalBpmChanged: {
        if (panel.pendingBpm > 0 && Math.abs(panel.localBpm - panel.pendingBpm) < 0.05) {
            panel.pendingBpm = 0;
        }
    }
    /// Trim the tempo by a fraction of a beat per minute.
    ///
    /// The base is the tempo under the play head, rounded to a tenth first: a measured 128.00037 plus a
    /// tenth has to read 128.1 and then 128.2, not 128.10037 and 128.20037. A track with no grid has no
    /// tempo at all, and the nudge starts one from the number a deck shows when nothing is measured —
    /// the same 120 the beat button uses.
    function nudgeTempo(delta) {
        const shown = panel.pendingBpm > 0 ? panel.pendingBpm : panel.localBpm;
        const base = shown > 0 ? Math.round(shown * 10) / 10 : 120.0;
        const wanted = Math.round((base + delta) * 10) / 10;
        if (wanted < 20 || wanted > 400) {
            return;
        }
        panel.pendingBpm = wanted;
        // Темп участка под головой, а не всей сетки: на треке с переменным темпом DJ правит тот раздел,
        // где стоит голова, и остальные не должны ехать за ним.
        panel.setStretchTempo(wanted);
    }

    function shiftGrid(direction) {
        Bridge.shiftGrid(panel.deckId, Math.round(panel.frameAtTap(Date.now())),
                         direction * Math.round(panel.gridRate * 0.010));
    }

    /// Голова деки кадром: правки сетки несут её с собой, чтобы попасть в ту секцию, которую DJ слышит.
    function headFrame() {
        return Math.round(panel.frameAtTap(Date.now()));
    }

    /// Move the grid by one beat of the tempo under the play head. Ten milliseconds solve a late kick;
    /// a whole beat solves a grid that starts on the wrong one, and that is a different mistake with a
    /// different button.
    function shiftBeat(direction) {
        if (!(panel.localBpm > 0)) {
            return;
        }
        const beat = Math.round(panel.gridRate * 60 / panel.localBpm);
        Bridge.shiftGrid(panel.deckId, panel.headFrame(), direction * beat);
    }

    /// Put a beat of the grid on the play head. The two mistakes a grid makes are "a few milliseconds
    /// out" and "started on the wrong beat"; this is the third — "right tempo, wrong place here" — and it
    /// is answered by the head itself rather than by counting presses of the arrows.
    function gridHere() {
        const frame = panel.deck.source_frame !== undefined ? panel.deck.source_frame : -1;
        if (frame < 0) {
            return;
        }
        Bridge.snapStretch(panel.deckId, panel.headFrame());
    }

    /// Разбить сетку на плейхеде: новый участок начинается там, где меняется музыка.
    function splitStretch() {
        Bridge.splitGrid(panel.deckId, Math.round(panel.frameAtTap(Date.now())));
    }

    /// Убрать участок под плейхедом: его доли достаются предыдущему.
    function dropStretch() {
        Bridge.dropGridStretch(panel.deckId, Math.round(panel.frameAtTap(Date.now())));
    }

    /// Темп участка под плейхедом — ручной темп переменной сетки.
    function setStretchTempo(bpm) {
        Bridge.setGridStretchTempo(panel.deckId, Math.round(panel.frameAtTap(Date.now())), bpm);
    }

    /// The play head at `now`, in the file's frames.
    ///
    /// The snapshot is a screen frame old at best, and its `source_frame` is where the head *was*. A tap is a
    /// moment of the hand, so the head is carried forward by the deck's own speed — source rate times tempo —
    /// instead of being taken as it stands.
    function frameAtTap(now) {
        const deck = panel.deck;
        if (deck === null) {
            return 0;
        }
        const frame = deck.source_frame !== undefined ? deck.source_frame : 0;
        if (deck.playing !== true || panel.snapshotMs <= 0) {
            return frame;
        }
        const ratio = deck.tempo_ratio !== undefined ? deck.tempo_ratio : 1;
        const ahead = Math.max(0, now - panel.snapshotMs) * panel.gridRate * ratio / 1000;
        return frame + ahead;
    }

    /// One tap, kept with the place the music was at when it landed.
    ///
    /// The series is rolling: every tap refits the line, and the last eight are enough to hear a tempo change
    /// without forgetting the first beats of the count.
    function tap() {
        const now = Date.now();
        if (panel.taps.length > 0 && now - panel.taps[panel.taps.length - 1].ms > 2000) {
            panel.taps = [];
        }
        const frame = panel.frameAtTap(now);
        const taps = panel.taps.slice();
        // A hand that bounces or a double click is not a beat: a tap too close to the last one is dropped.
        if (taps.length >= 2) {
            const gaps = [];
            for (let index = 1; index < taps.length; ++index) {
                gaps.push(taps[index].frame - taps[index - 1].frame);
            }
            gaps.sort(function (a, b) { return a - b; });
            const typical = gaps[Math.floor(gaps.length / 2)];
            if (frame - taps[taps.length - 1].frame < typical * 0.45) {
                return;
            }
        }
        taps.push({ "ms": now, "frame": frame });
        while (taps.length > 8) {
            taps.shift();
        }
        panel.taps = taps;
        if (taps.length >= 4) {
            panel.applyTaps(taps);
        }
    }

    /// The grid a run of taps describes, or null when they describe nothing.
    ///
    /// The line is fitted **in the file's frames**, not in milliseconds: a deck at +8 % runs eight per cent
    /// faster than the wall clock, and a tempo counted in milliseconds comes out eight per cent high. The
    /// beats are numbered by the taps themselves, and a gap of about two intervals is a beat that was not
    /// tapped — the line passes through it instead of halving the tempo.
    function gridFromTaps(taps) {
        const count = taps.length;
        if (count < 2) {
            return null;
        }
        const gaps = [];
        for (let index = 1; index < count; ++index) {
            gaps.push(taps[index].frame - taps[index - 1].frame);
        }
        gaps.sort(function (a, b) { return a - b; });
        const typical = gaps[Math.floor(gaps.length / 2)];
        if (!(typical > 0)) {
            return null;
        }
        const beats = [0];
        for (let index = 1; index < count; ++index) {
            const step = (taps[index].frame - taps[index - 1].frame) / typical;
            beats.push(beats[index - 1] + Math.max(1, Math.round(step)));
        }
        let sumX = 0;
        let sumY = 0;
        for (let index = 0; index < count; ++index) {
            sumX += beats[index];
            sumY += taps[index].frame;
        }
        const meanX = sumX / count;
        const meanY = sumY / count;
        let num = 0;
        let den = 0;
        for (let index = 0; index < count; ++index) {
            const dx = beats[index] - meanX;
            num += dx * (taps[index].frame - meanY);
            den += dx * dx;
        }
        if (!(den > 0)) {
            return null;
        }
        const periodFrames = num / den;
        if (!(periodFrames > 0)) {
            return null;
        }
        // The frame of the first beat: every tap is a beat, so each one back-projects to beat zero, and the
        // average of those is steadier than any single tap.
        let anchor = 0;
        for (let index = 0; index < count; ++index) {
            anchor += taps[index].frame - beats[index] * periodFrames;
        }
        anchor /= count;
        return { "periodFrames": periodFrames, "anchor": anchor };
    }

    /// Put the grid where the taps were: the tempo from their slope, the first beat on their line.
    ///
    /// The series is not thrown away here: the next tap refits it, and a count that keeps improving is the
    /// point of the button.
    function applyTaps(taps) {
        const fit = panel.gridFromTaps(taps);
        if (fit === null) {
            return false;
        }
        const bpm = panel.gridRate * 60 / fit.periodFrames;
        Bridge.setGridTempo(panel.deckId, bpm);
        // Then put a beat on the fitted first tap. `Here` moves the nearest beat of the grid the engine
        // holds; a shift computed from the snapshot's first beat would be computed against a grid the
        // engine has already replaced by the `Tempo` above.
        Bridge.snapGrid(panel.deckId, Math.round(fit.anchor));
        return true;
    }

    /// What this deck follows (DJP-SYNC-002), exactly as the engine reports it: `off`, `tempo` or `beat`.
    readonly property string syncMode: panel.deck !== null && panel.deck.sync !== undefined
                                       ? panel.deck.sync : "off"

    /// Whether this deck is the one the others follow (DJP-SYNC-001).
    readonly property bool isMaster: panel.deck !== null && panel.deck.master === true

    /// Whether an external clock leads the decks right now (DJP-SYNC-006, D15): an incoming MIDI
    /// clock in slave mode, or an incoming Ableton Link session in sync mode. Then no deck may be made
    /// the master — the engine puts the deck masters down and the button is locked here — and only the
    /// deck's SYNC button decides whether it follows.
    readonly property bool externalClockLeads: (Bridge.snapshot.midi_clock !== undefined
                                                && Bridge.snapshot.midi_clock !== null
                                                && Bridge.snapshot.midi_clock.mode === "slave")
                                               || (Bridge.snapshot.link !== undefined
                                                   && Bridge.snapshot.link !== null
                                                   && Bridge.snapshot.link.mode === "sync")

    /// Distance from the master's beat in milliseconds: positive means this deck is behind and has to
    /// move forward. Null when the deck follows nothing, which is not the same as being on the beat.
    readonly property bool hasPhase: panel.deck !== null
                                     && panel.deck.phase_error_ms !== undefined
                                     && panel.deck.phase_error_ms !== null
    readonly property real phaseMs: panel.hasPhase ? panel.deck.phase_error_ms : 0.0

    /// How far the needle may swing: half a bar either side. The meter draws the bar, not the beat —
    /// a beat-level offset cannot tell "on the beat" from "on the wrong beat", and on a bar of four that
    /// is a quarter of the music.
    readonly property int barWindowBeats: 2
    readonly property real barErrorBeats: panel.hasPhase && panel.deck.bar_error_beats !== undefined
                                          ? panel.deck.bar_error_beats
                                          : 0.0

    /// The tempo under the play head, falling back to the track's own number for a client that talks to
    /// an engine which does not publish one (DJP-SYNC-003).
    readonly property real localBpm: {
        if (panel.deck.local_bpm !== undefined && panel.deck.local_bpm !== null) {
            return panel.deck.local_bpm;
        }
        return panel.track !== null && panel.track.bpm !== undefined && panel.track.bpm !== null
               ? panel.track.bpm : 0;
    }
    /// The rate the deck runs at: the tempo fader, a nudge, or a sync to the master.
    readonly property real tempoRatio: panel.deck !== null && panel.deck !== undefined
                                       && panel.deck.tempo_ratio !== undefined
                                       ? panel.deck.tempo_ratio : 1.0
    /// The tempo the room hears: the grid's number under the play head, moved by the deck's rate.
    ///
    /// Two numbers, not one, because a DJ reads both: the sounding tempo is what he mixes with, and the file's
    /// own tempo is what the track was measured at. With the fader at zero they are the same number, and after a
    /// shift only the first moves.
    readonly property real soundingBpm: panel.localBpm * panel.tempoRatio
    /// The tempo the file itself carries: the measurement, not the setting.
    readonly property real fileBpm: panel.track !== null && panel.track !== undefined
                                    && panel.track.bpm !== undefined && panel.track.bpm !== null
                                    && panel.track.bpm > 0
                                    ? panel.track.bpm : panel.localBpm
    readonly property var loop: panel.deck.loop_region !== undefined ? panel.deck.loop_region : null

    /// Whether this deck's metronome clicks its grid. The state is the engine's: the button draws it and
    /// keeps no copy of its own, or a click the engine refused would still look lit.
    readonly property bool metronome: panel.deck !== undefined && panel.deck !== null
                                      && panel.deck.metronome === true

    /// Beats in a bar, as the measurement counted them: four for almost everything, three for a waltz.
    readonly property int beatsPerBar: {
        const grid = panel.track !== null && panel.track !== undefined ? panel.track.grid : null;
        const beats = grid !== undefined && grid !== null ? grid.beats_per_bar : undefined;
        return beats !== undefined && beats !== null && beats > 0 ? beats : 4;
    }

    /// Which bar of the four-bar square the play head is in. A grid shifted by exactly one bar leaves
    /// every bar line where it was — the lines are periodic — so the count is what tells the DJ that the
    /// shift happened at all.
    readonly property string barInSquare: {
        const beat = panel.deck.beat;
        if (beat === undefined || beat === null) {
            return "";
        }
        const bar = Math.floor(beat / panel.beatsPerBar);
        return "bar " + ((((bar % 4) + 4) % 4) + 1) + "/" + panel.beatsPerBar;
    }

    // One envelope per deck, shared by the zoomed strip and the overview: loading into A can never
    // repaint B, and the two strips cannot disagree about how long the track is.
    WaveformEnvelope { id: envelope }

    function timeLabel(frames) {
        const rate = envelope.sampleRate > 0 ? envelope.sampleRate : 48000;
        if (frames === undefined || frames === null || frames < 0) {
            return "—";
        }
        const seconds = Math.floor(frames / rate);
        const minutes = Math.floor(seconds / 60);
        return minutes + ":" + ("0" + (seconds % 60)).slice(-2);
    }

    function positionLabel() {
        return panel.timeLabel(panel.deck.source_frame);
    }

    /// The point Cue returns to: hotcue 0 when it is set, the start of the file otherwise.
    function cueFrame() {
        const slots = panel.deck.hotcues !== undefined ? panel.deck.hotcues : null;
        if (slots !== null && slots.length > 0 && slots[0] !== null && slots[0] !== undefined) {
            return slots[0];
        }
        return 0;
    }

    // ---- the eight pads (DJP-DECK-003) ----------------------------------------------------
    // Eight colours, readable on a dark panel and told apart from each other in a booth. Not called
    // `palette`: that name belongs to the control's own theme palette, and shadowing it is a warning.
    readonly property var cuePalette: ["#ff4d4d", "#ff9f1a", "#7cf03d", "#00e0c6",
                                    "#3d9bff", "#b07bff", "#ff5cc8", "#ffffff"]
    /// Loops wear yellow and points never do, so a glance tells a loop from a cue point.
    readonly property string loopColor: "#ffd400"

    function hotcueFrame(slot) {
        const cues = panel.deck !== null && panel.deck.hotcues !== undefined ? panel.deck.hotcues : [];
        return slot < cues.length && cues[slot] !== null && cues[slot] !== undefined ? cues[slot] : null;
    }

    function hotcueLabel(slot) {
        const list = panel.deck !== null && panel.deck.cue_labels !== undefined
                     ? panel.deck.cue_labels : [];
        return slot < list.length && list[slot] !== null && list[slot] !== undefined ? list[slot] : "";
    }

    function padLoop(slot) {
        const loops = panel.deck !== null && panel.deck.pad_loops !== undefined
                      ? panel.deck.pad_loops : [];
        const region = slot < loops.length ? loops[slot] : null;
        return region === null || region === undefined ? null : region;
    }

    /// Setting a loop takes two presses: the first marks the start, the second closes it, switches it
    /// on and puts the playhead at its beginning, because a loop that is only drawn is not a loop.
    property bool loopPending: false
    property real loopStartFrame: 0
    function seekInto(region) {
        if (region === null || region === undefined || region.start === undefined) {
            return;
        }
        Bridge.seek(panel.deckId, region.start);
    }

    function loopContains(region, frame) {
        if (region === null || region === undefined || region.start === undefined) {
            return false;
        }
        return frame >= region.start && frame < region.end;
    }

    /// Every loop the deck is watching in loop mode: the saved ones plus the button's own. A track
    /// holds many loops and one switch arms them all.
    readonly property var activeLoops: panel.deck !== null && panel.deck.active_loops !== undefined
                                       ? panel.deck.active_loops : []

    /// Whether loop mode is on. The engine's own flag, not a count of loops: every loop is the same kind
    /// of loop here, and the button has to be lit for the one the size buttons made as well as for a pad's.
    readonly property bool loopModeOn: panel.deck !== null && panel.deck.loop_mode === true

    /// The region the playhead stands in, out of everything the deck knows: armed loops first, then
    /// the last loop the button made.
    function loopAt(frame) {
        // Every loop the deck holds counts, in force or not: one of its pads, or the button's own.
        const known = panel.activeLoops.slice();
        const saved = panel.deck !== null && panel.deck.pad_loops !== undefined
                      ? panel.deck.pad_loops : [];
        for (let slot = 0; slot < saved.length; ++slot) {
            if (saved[slot] !== null && saved[slot] !== undefined) {
                known.push(saved[slot]);
            }
        }
        if (panel.loop !== null && panel.loop !== undefined) {
            known.push(panel.loop);
        }
        for (let index = 0; index < known.length; ++index) {
            const region = known[index];
            if (region.start !== undefined && frame >= region.start && frame < region.end) {
                return region;
            }
        }
        return null;
    }

    /// A line in the deck's status when a gesture was refused, so a press that does nothing says why.
    property string loopNotice: ""

    /// Whether a region would sit on a loop that already exists. Loops never overlap: a nested loop
    /// would never play, because the outer one wraps first.
    function loopClashes(from, to) {
        const loops = panel.deck !== null && panel.deck.pad_loops !== undefined
                      ? panel.deck.pad_loops : [];
        const candidates = [];
        for (let slot = 0; slot < loops.length; ++slot) {
            if (loops[slot] !== null && loops[slot] !== undefined) {
                candidates.push(loops[slot]);
            }
        }
        if (panel.loop !== null && panel.loop !== undefined) {
            candidates.push(panel.loop);
        }
        for (let index = 0; index < candidates.length; ++index) {
            const region = candidates[index];
            if (region.start === from && region.end === to) {
                continue;
            }
            if (from < region.end && region.start < to) {
                return true;
            }
        }
        return false;
    }

    /// The strip of loop sizes and beatjumps is folded to begin with: it costs a row, and a row costs
    /// the wave. The button in the transport row decides (owner's decision, 14.11). Snap and quantize are
    /// not here any more: the two modes are global, and they live in `UiSettings`, where the mixer's
    /// switches and every deck read the one value (owner's decision, 14.11).
    property bool stripOpen: false
    property bool stemOpen: false
    readonly property var stemAvailable: panel.deck.stem_available || [false, false, false, false]
    readonly property var stemSelection: panel.deck.stem_selection || [false, false, false, false]
    readonly property bool stemReady: panel.stemAvailable[0] === true
                                       || panel.stemAvailable[1] === true
                                       || panel.stemAvailable[2] === true
                                       || panel.stemAvailable[3] === true

    /// The nearest line of this deck's grid, or the frame itself when there is no grid to snap to.
    function onTheGrid(frame) {
        if (!panel.gridReady || !(panel.localBpm > 0)) {
            return frame;
        }
        // A track's grid can be built of several sections, each with its own tempo and its own first beat. The
        // nearest marker is the one of the section the point falls in: anchoring on the first section put a Stop
        // point where no beat of that stretch is, which is what the owner saw with Snap on.
        const segments = panel.grid.segments !== undefined && panel.grid.segments !== null
                       ? panel.grid.segments : [];
        let anchor = 0;
        let bpm = panel.localBpm;
        for (let i = 0; i < segments.length; ++i) {
            const section = segments[i];
            if (section.frame === undefined || section.frame > frame) {
                continue;
            }
            anchor = section.frame;
            if (section.bpm !== undefined && section.bpm > 0) {
                bpm = section.bpm;
            }
        }
        if (!(bpm > 0)) {
            return frame;
        }
        const period = panel.gridRate * 60 / bpm;
        return Math.round(anchor + Math.round((frame - anchor) / period) * period);
    }

    /// The first line of this deck's grid strictly ahead of `frame`, or the frame itself with no grid.
    ///
    /// Loop markers use this rather than the nearest line: pressing Loop just after a beat must not
    /// put the loop start (or its closing edge) behind the play head that was just heard. The line is
    /// chosen in the section the position falls in, and a section boundary ahead is itself a line.
    function onTheGridAhead(frame) {
        if (!panel.gridReady || !(panel.localBpm > 0)) {
            return frame;
        }
        const segments = panel.grid.segments !== undefined && panel.grid.segments !== null
                       ? panel.grid.segments : [];
        if (segments.length === 0 || segments[0].frame === undefined
            || segments[0].frame === null) {
            const period = panel.gridRate * 60 / panel.localBpm;
            const beat = Math.floor(frame / period) + 1;
            let candidate = Math.round(beat * period);
            if (candidate <= frame) {
                candidate = Math.round((beat + 1) * period);
            }
            return candidate;
        }
        if (frame < segments[0].frame) {
            return Math.round(segments[0].frame);
        }
        let index = 0;
        for (let i = 0; i < segments.length; ++i) {
            const section = segments[i];
            if (section.frame === undefined || section.frame === null || section.frame > frame) {
                continue;
            }
            index = i;
        }
        const anchor = segments[index].frame;
        const bpm = segments[index].bpm !== undefined && segments[index].bpm > 0
                  ? segments[index].bpm : panel.localBpm;
        if (!(bpm > 0)) {
            return frame;
        }
        const period = panel.gridRate * 60 / bpm;
        let beat = Math.floor((frame - anchor) / period) + 1;
        let candidate = Math.round(anchor + beat * period);
        if (candidate <= frame) {
            beat += 1;
            candidate = Math.round(anchor + beat * period);
        }
        const next = segments[index + 1];
        if (next !== undefined && next.frame !== undefined && next.frame !== null
            && next.frame > frame && next.frame < candidate) {
            candidate = Math.round(next.frame);
        }
        return candidate;
    }

    /// The nearest whole number of beats from `from` to `frame`, in frames.
    function wholeBeatsBetween(from, frame) {
        if (!panel.gridReady || !(panel.localBpm > 0)) {
            return frame;
        }
        const period = panel.gridRate * 60 / panel.localBpm;
        return from + Math.max(1, Math.round((frame - from) / period)) * period;
    }

    /// The Loop button: inside a loop it switches the mode on where the playhead stands; outside it
    /// starts marking another loop. Shift only switches the mode, and never moves anything.
    function pressLoop(cancel) {
        const frame = panel.deck !== null && panel.deck.source_frame !== undefined
                      ? Math.round(panel.frameAtTap(Date.now())) : 0;

        if (cancel) {
            if (panel.loopPending) {
                panel.loopPending = false;
                return;
            }
            Bridge.setLoopMode(panel.deckId, !panel.loopModeOn);
            return;
        }

        // A pair that is waiting for its second press is always closed by the next press, wherever the
        // playhead stands: leaving it hanging because the playhead happened to be inside another loop is
        // how a press ends up doing nothing at all.
        if (panel.loopPending) {
            const closed = UiSettings.snapGrid ? panel.onTheGridAhead(frame) : frame;
            const start = panel.loopStartFrame;
            const end = UiSettings.quantizeGrid ? panel.wholeBeatsBetween(Math.min(start, closed),
                                                                 Math.max(start, closed))
                                       : Math.max(start, closed);
            const from = Math.round(Math.min(start, closed));
            const to = Math.round(Math.max(end, from + 1));
            panel.loopPending = false;
            if (to - from < 480) {
                panel.loopNotice = qsTr("too short to loop");
                return;
            }
            if (panel.loopClashes(from, to)) {
                panel.loopNotice = qsTr("it would cross another loop");
                return;
            }
            panel.loopNotice = "";
            Bridge.setLoop(panel.deckId, true, from, to);
            // With Quantize on, a playing deck arms the loop on the next beat and the engine moves
            // the play head there then; seeking at once would land before the loop exists.
            if (!(UiSettings.quantizeGrid && panel.playing && panel.gridReady)) {
                panel.seekInto({ "start": from, "end": to });
            }
            return;
        }

        // Inside a loop the button does what the button says: lit, it turns the mode off — that is how a
        // DJ leaves a loop; dark, it arms it again.
        if (panel.loopAt(frame) !== null) {
            Bridge.setLoopMode(panel.deckId, !panel.loopModeOn);
            return;
        }

        // Outside them: this press marks the start of another loop, so the mode steps aside while the
        // pair is being made — otherwise an old loop would wrap the playhead mid-gesture.
        if (panel.loopModeOn) {
            Bridge.setLoopMode(panel.deckId, false);
        }
        panel.loopPending = true;
        // Snap is about where the marker is placed, not only about the closing press: the pending
        // start marker already lands on the first grid line ahead of the play head the DJ just heard.
        panel.loopStartFrame = UiSettings.snapGrid ? panel.onTheGridAhead(frame) : frame;
    }

    function hotcueColor(slot, fallback) {
        const list = panel.deck !== null && panel.deck.cue_colors !== undefined
                     ? panel.deck.cue_colors : [];
        const hex = slot < list.length ? list[slot] : null;
        return hex !== null && hex !== undefined && String(hex).length > 0 ? String(hex) : fallback;
    }

    /// The measured level correction, in decibels: shown, never applied to a knob.
    ///
    /// `null` means the file's level was never measured, which is a different thing from a correction
    /// of zero and has to read differently too.
    readonly property var autoGainDb: {
        // The correction the file asked for, not the gain the deck runs at: the gain has the settings' share in it, and
        // a share of zero turned this label into a floor reading of −120 dB for every track (owner's report, 25.11).
        const correction = panel.deck.auto_gain_correction_db;
        if (correction !== undefined && correction !== null) {
            return Number(correction);
        }
        // An engine from before this field: its number is a gain, and the floor of a gain is not a correction — a deck
        // whose gain is zero says nothing rather than "−120 dB".
        const value = panel.deck.auto_gain_db;
        if (value === undefined || value === null) {
            return null;
        }
        const db = Number(value);
        return db <= -119.0 ? null : db;
    }

    /// Whether the deck's button rows are folded away because the panel's own hardware covers them.
    ///
    /// One place, two rows: the transport row and the grid editor fold together, because a DJ working with the panel
    /// presses the panel's own PLAY, CUE, LOOP and jump — and a deck whose buttons are half on the screen and half on the
    /// hardware is a deck nobody can read at a glance (owner's request, 25.11).
    readonly property bool buttonsFolded: {
        const controllerHere = Bridge.snapshot.panel !== undefined
                               && Bridge.snapshot.panel.present === true
        // The wish is the controller's own, not the window's: a controller that is switched on and here says whether
        // the screen's copy of its keys is redundant. Switch it off or unplug it and the buttons come back, even while
        // another controller's profile asks for them to go (owner's instruction, 29.11).
        return controllerHere && Settings.anyUsedControllerHidesDeckButtons()
    }

    /// The deck is inside the last seconds of its track: the frame flashes red until the track ends or a loop takes over.
    ///
    /// The engine decides it — it is the one place that knows the remaining frames, the tempo and the loop — and every
    /// client draws the same flag, so the window, the jog's ring and the panel's screen flash together (owner's request,
    /// 25.11).
    readonly property bool endWarning: panel.deck !== null && panel.deck.end_warning === true

    /// The correction as a person reads it, or an empty string when there is nothing measured.
    // How much of the cache budget this deck's track takes. A size alone says nothing about whether
    // the next track fits; a fraction of the whole does.
    readonly property real cacheBudget: Bridge.snapshot !== undefined
                                        && Bridge.snapshot.cache_budget_bytes !== undefined
                                        ? Number(Bridge.snapshot.cache_budget_bytes) : 0

    function cachedText() {
        const bytes = panel.deck !== null ? Number(panel.deck.cached_bytes || 0) : 0;
        if (bytes <= 0) {
            return "";
        }
        if (panel.cacheBudget > 0) {
            return "RAM " + (100.0 * bytes / panel.cacheBudget).toFixed(1) + "%";
        }
        return "RAM " + (bytes / 1048576).toFixed(0) + " MB";
    }

    // The same number in words, for the tooltip: a percentage without the megabytes behind it is
    // half an answer.
    function cachedHint() {
        const bytes = panel.deck !== null ? Number(panel.deck.cached_bytes || 0) : 0;
        const mb = bytes / 1048576;
        if (panel.cacheBudget > 0) {
            return (mb).toFixed(0) + " MB of " + (panel.cacheBudget / 1048576).toFixed(0)
                   + " MB in memory";
        }
        return mb.toFixed(0) + " MB in memory";
    }

    function autoGainText() {
        if (panel.autoGainDb === null) {
            return "";
        }
        const db = panel.autoGainDb;
        const sign = db > 0 ? "+" : (db < 0 ? "\u2212" : "");
        return sign + Math.abs(db).toFixed(1) + qsTr(" dB");
    }

    function remainingLabel() {
        return panel.timeLabel(panel.deck.remaining_frames);
    }

    function lengthLabel() {
        if (panel.columns <= 0 || panel.framesPerBucket <= 0) {
            return "—";
        }
        return panel.timeLabel(panel.columns * panel.framesPerBucket);
    }

    readonly property int columns: panel.deck.waveform !== undefined
                                   && panel.deck.waveform.buckets !== undefined
                                   ? panel.deck.waveform.buckets : 0
    readonly property real framesPerBucket: panel.deck.waveform !== undefined
                                            && panel.deck.waveform.frames_per_bucket !== undefined
                                            ? panel.deck.waveform.frames_per_bucket : 0

    // Load once per reference: the snapshot repeats the same path twenty times a second.
    function reload() {
        const reference = panel.deck.waveform !== undefined && panel.deck.waveform.path !== undefined
                          ? String(panel.deck.waveform.path) : "";
        if (reference.length === 0) {
            if (envelope.buckets > 0) {
                envelope.clear();
            }
            return;
        }
        if (envelope.source === reference) {
            return;
        }
        if (!envelope.load(reference)) {
            console.warn("waveform:", envelope.error);
        }
    }

    // The property is `deck`; `onStateChanged` would listen to every Item's built-in state and
    // fire never, which is how the strip lost its picture.
    onDeckChanged: {
        // The panel's Loop button is the window's own button: the deck counts the press, and this window answers it with
        // the same function the button runs, so the two can never mean different things (owner's request, 25.11). The
        // first snapshot only teaches where the count stands.
        if (panel.deck !== null) {
            // A count that is not on the wire yet is a count of nothing: the field is left out while it is zero, so the
            // first press is the first time it appears — and the baseline has to be read from its absence.
            const counted = panel.deck.loop_press_seq === undefined ? 0 : panel.deck.loop_press_seq;
            if (panel.loopPressSeen < 0) {
                panel.loopPressSeen = counted;
            } else if (counted !== panel.loopPressSeen) {
                panel.loopPressSeen = counted;
                panel.pressLoop(false);
            }
        }
        // A new deck means a new track: a tempo asked for on the old one means nothing here.
        panel.pendingBpm = 0;
        panel.snapshotMs = Date.now();
        // Another track is another set of taps: the head of this one says nothing about the last one.
        const held = panel.deck !== null && panel.deck.path !== undefined ? panel.deck.path : "";
        if (held !== panel.tapPath) {
            panel.stemOpen = false;
            panel.tapPath = held;
            panel.taps = [];
        }
        // A lock press is confirmed by the engine, not by the button: the collection is asked again the
        // moment the deck carries the flag that was asked for, so the row wears the lock at once.
        // `undefined === false` is false, and an unlocked deck does not carry the field at all: the flag
        // is compared as a boolean, not as a value that may be missing.
        const landed = (panel.deck !== null && panel.deck.analysis_lock === true) === panel.lockWanted;
        if (panel.lockPending && landed) {
            panel.lockPending = false;
            // The confirmed press is one flag on one track, and both are known here: the list takes the flag
            // itself instead of asking the index for a whole page. A re-asked page replaces every row, and
            // the list jerks for a change the DJ made with his own hand.
            Browser.setLocked(held, panel.lockWanted);
        }
        reload();
    }
    Component.onCompleted: reload()

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 4
        spacing: 4

        // One line: which deck it is, what is loaded, where the playhead is in the track.
        RowLayout {
            objectName: "header_" + panel.deckId
            Layout.fillWidth: true
            spacing: 6

            Label {
                text: panel.deckId
                font.pixelSize: 15
                font.bold: true
                color: panel.playing ? UiSettings.themeAccent : UiSettings.themeText
            }
            Label {
                Layout.fillWidth: true
                text: panel.track !== null && panel.track.title !== undefined
                      ? panel.track.title : qsTr("no track loaded")
                color: panel.track !== null ? UiSettings.themeText : UiSettings.themeTextDim
                font.pixelSize: 12
                elide: Text.ElideRight
            }
            RowLayout {
                spacing: 6
                Label {
                    objectName: "bpm_" + panel.deckId
                    // The tempo under the play head, one decimal: on a track that holds one tempo this is
                    // the measured number, and on a track that changes tempo it follows the play head
                    // instead of lying about the whole file (B02, DJP-SYNC-003). A grid nobody can see is
                    // a grid nobody trusts, and the deck is where the DJ looks while it is playing.
                    // The place is kept even when there is no number: the row of grid tools is centred, and
                    // a label that comes and goes moves every button beside it — while a series of taps is
                    // running the tempo it publishes is briefly nothing, and the Tap button walked 19 px
                    // out from under the hand (owner's report, 15.11.2026).
                    // Two numbers need two numbers' room: the slot is fixed so the tools beside it stand still.
                    Layout.preferredWidth: 96
                    text: panel.localBpm > 0
                          ? panel.soundingBpm.toFixed(1) + "/" + panel.fileBpm.toFixed(1) + " BPM"
                          : ""
                    color: UiSettings.themeAccent
                    font.pixelSize: 10
                }
                Label {
                    objectName: "key_" + panel.deckId
                    // The key sits beside the tempo because those are the two numbers a DJ reads to
                    // pick the next track. Nothing shows until something measured it, and a track
                    // with no key shows nothing rather than an empty slot (DJP-MEDIA-006).
                    // Same rule as the tempo: the slot is always there, the text may be empty.
                    Layout.preferredWidth: 26
                    text: panel.track !== null && panel.track.key !== undefined
                          && panel.track.key !== null ? panel.track.key : ""
                    color: UiSettings.themeText
                    font.pixelSize: 10
                }
                Label {
                    objectName: "bar_" + panel.deckId
                    visible: panel.localBpm > 0
                    text: panel.barInSquare
                    color: UiSettings.themeTextDim
                    font.pixelSize: 10
                }
                // Master and the two ways of following it. The buttons say which mode is in force
                // rather than folding three states into one: a lit SYNC that only matched the tempo
                // would be a button lying about what it does (DJP-SYNC-001/002).
                ToggleButton {
                    objectName: "syncMaster_" + panel.deckId
                    text: qsTr("MASTER")
                    font.pixelSize: 8
                    Layout.preferredWidth: 50
                    Layout.preferredHeight: 16
                    enabled: panel.live && panel.localBpm > 0 && !panel.externalClockLeads
                    focusPolicy: Qt.NoFocus
                    lit: panel.isMaster
                    ToolTip.visible: hovered
                    ToolTip.text: panel.externalClockLeads
                                  ? qsTr("A MIDI clock or Ableton Link leads: the decks follow it, not a master deck")
                                  : (panel.isMaster
                                     ? qsTr("Press again to leave the others without a leader")
                                     : qsTr("The deck the others follow"))
                    // A master is a state, not a latch: pressing the button that lit it puts it down.
                    // The decks that followed stop following and keep playing as they were.
                    onClicked: panel.isMaster ? Bridge.clearMaster() : Bridge.setMaster(panel.deckId)
                }
                ToggleButton {
                    objectName: "syncBeat_" + panel.deckId
                    text: qsTr("SYNC")
                    font.pixelSize: 8
                    Layout.preferredWidth: 40
                    Layout.preferredHeight: 16
                    enabled: panel.live && panel.localBpm > 0
                    focusPolicy: Qt.NoFocus
                    lit: panel.syncMode === "beat"
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Follow the master's beat: same tempo and the same beat")
                    onClicked: Bridge.setSync(panel.deckId,
                                              panel.syncMode === "beat" ? "off" : "beat")
                }
                ToggleButton {
                    objectName: "syncTempo_" + panel.deckId
                    text: qsTr("TEMPO")
                    font.pixelSize: 8
                    Layout.preferredWidth: 44
                    Layout.preferredHeight: 16
                    enabled: panel.live && panel.localBpm > 0
                    focusPolicy: Qt.NoFocus
                    lit: panel.syncMode === "tempo"
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Follow the master's tempo and keep this deck's beat where it is")
                    onClicked: Bridge.setSync(panel.deckId,
                                              panel.syncMode === "tempo" ? "off" : "tempo")
                }
                // The phase meter: the button says sync is on, the meter says where the deck stands in
                // the bar. Beat ticks on it, because a bar of four is read as four beats and not as a
                // distance in pixels.
                Item {
                    objectName: "phaseMeter_" + panel.deckId
                    // Shown while a mode is on. A deck that stands still still has a distance to the
                    // master's beat, and it moves with the master: the needle says where this head would
                    // land if the deck were started now.
                    visible: panel.deck !== null && panel.syncMode !== "off"
                    Layout.preferredWidth: 72
                    Layout.preferredHeight: 12
                    Rectangle {
                        anchors.fill: parent
                        radius: 2
                        color: "#20242b"
                        border.color: UiSettings.themeBorder
                        border.width: 1
                    }
                    // The beats of the bar: centre, both quarters and both edges.
                    Repeater {
                        model: 5
                        Rectangle {
                            width: 1
                            height: parent.height
                            opacity: index === 2 ? 0.6 : 0.3
                            color: UiSettings.themeTextDim
                            x: Math.round(index * (parent.width - 1) / 4)
                        }
                    }
                    Rectangle {
                        objectName: "phaseNeedle_" + panel.deckId
                        width: 2
                        height: parent.height - 2
                        y: 1
                        // Clamped to the window: a needle drawn outside the bar would say the size of
                        // the error, and the bar is there to say whether there is one.
                        x: Math.max(1, Math.min(parent.width - 3,
                                                Math.round(parent.width / 2
                                                           + (panel.barErrorBeats / panel.barWindowBeats)
                                                             * (parent.width / 2 - 2))))
                        // Amber while it is off the beat, accent while it is on it: the same language the
                        // loops use for "this is a decision about the beat". The bar says where it is
                        // standing; the colour says whether the beats themselves line up.
                        color: Math.abs(panel.phaseMs) <= 2.0 ? UiSettings.themeAccent : "#ffb300"
                    }
                    ToolTip.visible: hovered
                    // Sync holds the beat; which beat of the bar the deck stands on is the DJ's call,
                    // so the bar is shown and not forced (owner's decision, 2026-11-10).
                    ToolTip.text: panel.playing
                                  ? qsTr("%1 ms from the master's beat, %2 beats along the bar — sync holds the beat, the bar is yours")
                                  : qsTr("This head would land %1 ms from the master's beat, %2 beats along the bar — start it to take the beat")
                                      .arg(panel.phaseMs.toFixed(1))
                                      .arg(panel.barErrorBeats.toFixed(2))
                }
                Label {
                    objectName: "cached_" + panel.deckId
                    // A track the engine keeps in memory can lose its file and keep playing. That is a
                    // property of the deck, not of the file, so it is said here and only when true.
                    visible: panel.deck !== null && panel.deck.cached === true
                    text: panel.cachedText()
                    ToolTip.visible: hovered
                    ToolTip.text: panel.cachedHint()
                    color: UiSettings.themeAccent
                    opacity: 0.7
                    font.pixelSize: 9
                }
                Label {
                    objectName: "autogain_" + panel.deckId
                    // Every measured track says what was done to its level: a DJ who cannot see the
                    // correction cannot trust the fader either. A track nobody measured says nothing.
                    visible: panel.autoGainDb !== null
                    text: panel.autoGainText()
                    // A correction worth a glance is bright; one under half a decibel is a footnote.
                    opacity: panel.autoGainDb !== null && Math.abs(panel.autoGainDb) >= 0.5 ? 1.0 : 0.55
                    color: UiSettings.themeTextDim
                    font.pixelSize: 9
                }
            }
        }

        // The sticks and the fader in one row: the tempo belongs to the deck, and a hand riding the
        // fader has to see the playhead at the same time.
        RowLayout {
            objectName: "wave_" + panel.deckId
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 4

            PitchFader {
                deckId: panel.deckId
                ratio: panel.deck !== null && panel.deck.tempo_ratio !== undefined
                       ? panel.deck.tempo_ratio : 1.0
                Layout.fillHeight: true
                Layout.preferredWidth: 24
                Layout.minimumWidth: 18
            }

            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 4

                Item {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 22
                    // The clock of the deck, centred over the strip: the playhead of the zoomed strip is always its
                    // middle, so the number stands exactly over the line it times. Above the wave, not on it
                    // (owner's correction, 2026-11-20). Elapsed first, then what is left (DJP-DECK-002).
                    Label {
                        objectName: "clock_" + panel.deckId
                        anchors.fill: parent
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        text: panel.positionLabel() + " / −" + panel.remainingLabel()
                        color: UiSettings.themeTextDim
                        font.pixelSize: 11
                    }
                    // The "ready" state: it used to sit in the transport row next to the pads. It is a fact
                    // about the deck, not a control the hand reaches for, so it lives in the clock row,
                    // pressed to the left edge of the strip — just clear of the pitch control. The other
                    // states (preparing, cannot play, empty, a refused loop) keep the transport row.
                    Label {
                        objectName: "ready_" + panel.deckId
                        anchors.left: parent.left
                        anchors.verticalCenter: parent.verticalCenter
                        text: qsTr("ready")
                        visible: panel.readyNow
                        color: UiSettings.themeTextDim
                        font.pixelSize: 10
                    }
                }

                // The zoomed strip: what is around the playhead right now.
                WaveformView {
                    id: detail
                    objectName: "deckDetail_" + panel.deckId
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.minimumHeight: 40
                    deckState: panel.deck
                    envelope: envelope
                    scrubAudio: UiSettings.scrubAudible
                    pendingLoopStart: panel.loopPending ? panel.loopStartFrame : -1
                }

                // The whole track, with a marker that slides along it; a click here seeks.
                TrackOverview {
                    objectName: "deckOverview_" + panel.deckId
                    Layout.fillWidth: true
                    // Twice the detail strip's old overview height: the whole track is easier to aim at for
                    // a seek than a hairline, and the zoomed strip still keeps the most room.
                    Layout.preferredHeight: 44
                    Layout.minimumHeight: 28
                    deckState: panel.deck
                    cuePalette: panel.cuePalette
                    envelope: envelope
                    pendingLoopStart: panel.loopPending ? panel.loopStartFrame : -1
                }
            }
        }

        // Transport, at the bottom where the hand already is.
        RowLayout {
            id: transportRow
            objectName: "transport_" + panel.deckId
            // With a controller under the hands, its own PLAY, CUE, LOOP, jump, REV and FLX do this row's work: the row
            // folds away so the deck keeps the wave and the numbers (owner's request, 25.11). The switch in Settings
            // brings it back for a DJ who wants both.
            visible: !panel.buttonsFolded
            Layout.fillWidth: true
            spacing: 4
            // Play and Cue are one pair, and a pair of buttons of two widths reads as two sizes of one
            // control. Each takes half of what the two would take together, so the row keeps exactly the
            // room it had and the pair lines up (owner's decision, 14.11).
            readonly property real controlHeight: 40
            // Every tall control is constrained to this exact height. Layout.preferredHeight alone can
            // still be reduced by a sibling's implicit size in a RowLayout, so min/max close that gap.
            // The pair doubles in height; a width under the height turns both halves square.
            readonly property real pairWidth:
                Math.max(Math.round((playButton.implicitWidth + cueButton.implicitWidth) / 2), controlHeight)

            ToggleButton {
                id: playButton
                objectName: "play_" + panel.deckId
                // One caption, whatever the transport is doing: the lit face says "this deck is running",
                // and a word that swaps under the hand reads as a different button (owner's decision).
                text: qsTr("▶ / ⏸")
                font.pixelSize: 11
                Layout.preferredWidth: transportRow.pairWidth
                Layout.preferredHeight: transportRow.controlHeight
                Layout.minimumHeight: 40
                Layout.maximumHeight: 40
                enabled: panel.live
                // Buttons must not take keyboard focus: Space belongs to the browser, not to
                // whichever control happened to be focused.
                focusPolicy: Qt.NoFocus
                lit: panel.playing
                onClicked: Bridge.play(panel.deckId, !panel.playing)
            }
            // The cue button of a transport, not a hotcue button. A tap keeps the gesture every DJ
            // knows: the head goes back to the cue point and the deck plays on from there. A hold of
            // 400 ms sets the point where the hand landed and leaves the deck standing there — that is
            // what the Set button used to do, and there is no Set button any more (owner's decision).
            HoverButton {
                id: cueButton
                objectName: "cue_" + panel.deckId
                text: qsTr("Cue")
                font.pixelSize: 11
                Layout.preferredWidth: transportRow.pairWidth
                Layout.preferredHeight: transportRow.controlHeight
                Layout.minimumHeight: 40
                Layout.maximumHeight: 40
                enabled: panel.live
                focusPolicy: Qt.NoFocus
                // Where the hand landed: the hold sets the point there and not where the deck has run
                // to while the timer waited.
                property double pressFrame: 0
                onPressed: {
                    pressFrame = panel.deck.source_frame !== undefined ? panel.deck.source_frame : 0;
                    cueHold.restart();
                }
                onReleased: {
                    // A quick release: the head goes back to the point and the deck plays on.
                    if (cueHold.running) {
                        cueHold.stop();
                        Bridge.seek(panel.deckId, panel.cueFrame());
                        Bridge.play(panel.deckId, true);
                    }
                    // After a hold the deck stands where the point was set: nothing to do on release.
                }
                Timer {
                    id: cueHold
                    interval: 400
                    repeat: false
                    onTriggered: {
                        Bridge.play(panel.deckId, false);
                        Bridge.seek(panel.deckId, cueButton.pressFrame);
                        Bridge.cue(panel.deckId, "Set", 0);
                    }
                }
            }
            // A Button's clicked signal carries no mouse, so the shift modifier has to be read where
            // the click happens: this is a flat button drawn like its neighbours.
            Rectangle {
                objectName: "loop_" + panel.deckId
                readonly property bool pending: panel.loopPending
                // The button is lit while loop mode is on, and only then: a loop that is merely
                // remembered has edges on the strip, not a lit button.
                readonly property bool active: panel.loopModeOn
                // Twice as tall as the rest of the controls; if the caption's width would be under
                // the height, the button is square.
                Layout.preferredWidth: Math.max(loopLabel.implicitWidth + 14, 40)
                Layout.preferredHeight: 40
                Layout.minimumHeight: 40
                Layout.maximumHeight: 40
                radius: 2
                color: panel.loopPending || active ? UiSettings.themeAccent : UiSettings.themeRaised
                border.width: 1
                border.color: UiSettings.themeBorder

                Text {
                    id: loopLabel
                    anchors.centerIn: parent
                    // The caption stays put while the press is in flight: the face already lights for
                    // a pending or an active loop, and dots that arrive under the hand widen the button.
                    text: qsTr("Loop")
                    font.pixelSize: 11
                    // The caption uses the same theme text as the neighbouring transport buttons,
                    // whether the face is raised or lit by an active loop.
                    color: UiSettings.themeText
                }

                MouseArea {
                    anchors.fill: parent
                    enabled: panel.live
                    acceptedButtons: Qt.LeftButton
                    onClicked: function (mouse) {
                        panel.pressLoop((mouse.modifiers & Qt.ShiftModifier) !== 0);
                    }
                }
            }
            // Loop/Jump and Stem keep the height they had — they are not part of the doubled pair —
            // but they stack instead of running side by side, so the row keeps its width.
            // Loop/Jump is the one grid control whose row folds: folded there is no row at all and
            // the wave keeps its height; unfolded the strip takes that height and gives it back.
            ColumnLayout {
                Layout.preferredWidth: Math.max(loopJumpBtn.implicitWidth, stemBtn.implicitWidth)
                spacing: 2

                ToggleButton {
                    id: loopJumpBtn
                    objectName: "loopJumpToggle_" + panel.deckId
                    text: qsTr("Loop/Jump") + (panel.stripOpen ? " ▾" : " ▸")
                    font.pixelSize: 10
                    Layout.fillWidth: true
                    Layout.preferredHeight: 20
                    enabled: panel.gridReady
                    opacity: panel.gridReady ? 1.0 : 0.45
                    focusPolicy: Qt.NoFocus
                    lit: panel.stripOpen
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Show the loop sizes and the beatjumps of this deck")
                    onClicked: panel.stripOpen = !panel.stripOpen
                }
                ToggleButton {
                    id: stemBtn
                    objectName: "stemDisclosure_" + panel.deckId
                    text: qsTr("Stem") + (panel.stemOpen ? " ▾" : " ▸")
                    font.pixelSize: 10
                    Layout.fillWidth: true
                    Layout.preferredHeight: 20
                    enabled: panel.live && panel.stemReady
                    focusPolicy: Qt.NoFocus
                    lit: panel.stemOpen
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Choose the stems of this deck")
                    onClicked: panel.stemOpen = !panel.stemOpen
                }
            }
            // Slip wears the same colour as Loop when it is on: a mode has to look like a mode.
            ToggleButton {
                objectName: "slip_" + panel.deckId
                text: qsTr("Slip")
                font.pixelSize: 11
                Layout.preferredWidth: 52
                Layout.preferredHeight: transportRow.controlHeight
                Layout.minimumHeight: 40
                Layout.maximumHeight: 40
                enabled: panel.live
                focusPolicy: Qt.NoFocus
                lit: panel.deck.slip === true
                ToolTip.visible: hovered
                ToolTip.text: qsTr("The sound may jump or repeat while the track under it keeps "
                                   + "running; leaving a loop puts the sound back on the track's clock")
                onClicked: Bridge.setSlip(panel.deckId, panel.deck.slip !== true)
            }
            // Reverse walks the material backwards from the playhead. It lights like the other modes,
            // and it refuses on a track that is still streaming: the engine says so instead of stalling.
            ToggleButton {
                objectName: "reverse_" + panel.deckId
                text: qsTr("Rev")
                font.pixelSize: 11
                Layout.preferredWidth: 46
                Layout.preferredHeight: transportRow.controlHeight
                Layout.minimumHeight: 40
                Layout.maximumHeight: 40
                enabled: panel.live
                focusPolicy: Qt.NoFocus
                lit: panel.deck.reverse === true
                ToolTip.visible: hovered
                ToolTip.text: qsTr("Plays the material backwards from the playhead; a track held in "
                                   + "the cache can do it, one still reading from disk cannot")
                onClicked: Bridge.setReverse(panel.deckId, panel.deck.reverse !== true)
            }
            Label {
                objectName: "status_" + panel.deckId
                // The "ready" state lives in the clock row; the transport row keeps the rest.
                visible: !panel.readyNow
                text: panel.statusText()
                color: panel.deck.load !== undefined && panel.deck.load.Failed !== undefined
                       ? UiSettings.themeDanger : UiSettings.themeTextDim
                font.pixelSize: 10
                elide: Text.ElideRight
                Layout.maximumWidth: 140
            }
            // The pads of this deck, in the row where the hand already is: the wave keeps the height a
            // separate row used to take, and the lock of the grid row stands to their right.
            RowLayout {
                objectName: "cuepads_" + panel.deckId
                Layout.fillWidth: true
                spacing: 3

            // The Start point of the track: where a load puts the playhead.
            // The gestures are the pads': click sets an empty point or jumps to a set one, shift-click clears it.
            Rectangle {
                objectName: "rangestart_" + panel.deckId
                readonly property var frame: rangePointFrame("start")
                // Twice as tall as the pads around it; 24 px wide would be under the height, so the button is square.
                Layout.preferredWidth: 40
                Layout.preferredHeight: transportRow.controlHeight
                Layout.minimumHeight: 40
                Layout.maximumHeight: 40
                radius: 2
                color: frame !== null ? UiSettings.startPointColor : UiSettings.themeRaised
                border.width: 1
                border.color: UiSettings.themeBorder
                opacity: frame !== null ? 1.0 : 0.7

                Text {
                    anchors.fill: parent
                    text: qsTr("↦")
                    font.pixelSize: 14
                    font.bold: true
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    color: parent.frame !== null ? "#101010" : UiSettings.themeTextDim
                }

                MouseArea {
                    anchors.fill: parent
                    acceptedButtons: Qt.LeftButton
                    onClicked: function (mouse) {
                        rangePointClicked("start", mouse);
                    }
                }
            }

                Repeater {
                    model: 8
                    delegate: padDelegate
                }

            // The Stop point of the track: the finish AutoMix counts back from.
            // The gestures are the pads': click sets an empty point or jumps to a set one, shift-click clears it.
            Rectangle {
                objectName: "rangestop_" + panel.deckId
                readonly property var frame: rangePointFrame("stop")
                // Twice as tall as the pads around it; 24 px wide would be under the height, so the button is square.
                Layout.preferredWidth: 40
                Layout.preferredHeight: transportRow.controlHeight
                Layout.minimumHeight: 40
                Layout.maximumHeight: 40
                radius: 2
                color: frame !== null ? UiSettings.stopPointColor : UiSettings.themeRaised
                border.width: 1
                border.color: UiSettings.themeBorder
                opacity: frame !== null ? 1.0 : 0.7

                Text {
                    anchors.fill: parent
                    text: qsTr("↤")
                    font.pixelSize: 14
                    font.bold: true
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    color: parent.frame !== null ? "#101010" : UiSettings.themeTextDim
                }

                MouseArea {
                    anchors.fill: parent
                    acceptedButtons: Qt.LeftButton
                    onClicked: function (mouse) {
                        rangePointClicked("stop", mouse);
                    }
                }
            }
            }
            // The lock of the grid, in the first row and to the right of the pads: it is the one grid control
            // that has to survive the folded panel, because from a locked deck it is the way back (owner's decision).
            ToggleButton {
                objectName: "gridLock_" + panel.deckId
                // A drawn lock, not a character: the monospace face carries no padlock glyph, and on Windows the
                // button showed the missing-glyph mark instead (owner's report, 2026-11-20).
                text: ""
                contentItem: Item {
                    LockGlyph {
                        anchors.centerIn: parent
                        width: 11
                        height: 13
                        colour: panel.analysisLock ? UiSettings.themeTextOnAccent : UiSettings.themeText
                        opacity: panel.track !== null ? 1.0 : 0.45
                    }
                }
                lit: panel.analysisLock
                enabled: panel.track !== null
                font.pixelSize: 11
                // Twice as tall as before; 24 px wide would be under the height, so the button is square.
                Layout.preferredWidth: 40
                Layout.preferredHeight: transportRow.controlHeight
                Layout.minimumHeight: 40
                Layout.maximumHeight: 40
                ToolTip.visible: hovered
                ToolTip.text: qsTr("Lock the grid: no measurement and no edit may move it")
                onClicked: {
                    panel.lockWanted = !panel.analysisLock;
                    panel.lockPending = true;
                    Bridge.setAnalysisLock(panel.deckId, panel.lockWanted);
                }
            }
        }

        RowLayout {
            objectName: "stemRow_" + panel.deckId
            Layout.fillWidth: true
            visible: panel.stemOpen && !panel.compact
            spacing: 3
            Repeater {
                model: [qsTr("Vocal"), qsTr("Drum"), qsTr("Bass"), qsTr("Other")]
                ToggleButton {
                    required property int index
                    required property string modelData
                    objectName: "stem_" + panel.deckId + "_" + ["Vocal", "Drum", "Bass", "Other"][index]
                    text: modelData
                    font.pixelSize: 10
                    Layout.preferredWidth: 54
                    Layout.preferredHeight: 20
                    enabled: panel.live && panel.stemAvailable[index] === true
                    focusPolicy: Qt.NoFocus
                    lit: panel.stemSelection[index] === true
                    onClicked: {
                        const mask = [false, false, false, false];
                        for (let i = 0; i < 4; ++i) {
                            mask[i] = panel.stemSelection[i] === true;
                        }
                        mask[index] = !mask[index];
                        Bridge.setStemSelection(panel.deckId, mask);
                    }
                }
            }
            ToggleButton {
                objectName: "stem_" + panel.deckId + "_Original"
                text: qsTr("Original")
                font.pixelSize: 10
                Layout.preferredWidth: 64
                Layout.preferredHeight: 20
                enabled: panel.live && panel.stemReady
                focusPolicy: Qt.NoFocus
                lit: !panel.stemSelection.some(selected => selected === true)
                onClicked: Bridge.setStemSelection(panel.deckId, [false, false, false, false])
            }
            Item { Layout.fillWidth: true }
        }

        // A loop of the music rather than of the hand: the sizes make a loop of whole beats and the arrows
        // move it (DJP-DECK-005). Only a grid knows where a beat is, so without one the row is not there.
        RowLayout {
            objectName: "loopsize_" + panel.deckId
            Layout.fillWidth: true
            // Folded there is no row at all; a track without a grid has no sizes to offer either.
            visible: panel.gridReady && panel.stripOpen && !panel.compact
            spacing: 3
            Label {
                objectName: "stripLabel_" + panel.deckId
                text: qsTr("Loop")
                font.pixelSize: 10
                color: UiSettings.themeTextDim
            }
            Repeater {
                model: [
                    { label: "1/4", beats: 0.25 },
                    { label: "1/2", beats: 0.5 },
                    { label: "1", beats: 1 },
                    { label: "2", beats: 2 },
                    { label: "4", beats: 4 },
                    { label: "8", beats: 8 },
                    { label: "16", beats: 16 },
                    { label: "32", beats: 32 },
                    { label: "64", beats: 64 }
                ]
                HoverButton {
                    required property var modelData
                    objectName: "loopSize_" + panel.deckId + "_" + modelData.label.replace("/", "_")
                    text: modelData.label
                    font.pixelSize: 10
                    Layout.preferredWidth: 26
                    Layout.preferredHeight: 20
                    enabled: panel.live
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Loop %1 beat(s) from the nearest beat").arg(modelData.label)
                    onClicked: Bridge.loopBeats(panel.deckId, modelData.beats)
                }
            }
            HoverButton {
                objectName: "loopBack_" + panel.deckId
                text: qsTr("‹")
                font.pixelSize: 11
                Layout.preferredWidth: 22
                Layout.preferredHeight: 20
                enabled: panel.live && panel.loop !== null
                focusPolicy: Qt.NoFocus
                ToolTip.visible: hovered
                ToolTip.text: qsTr("Move the loop one beat back")
                onClicked: Bridge.moveLoop(panel.deckId, -1)
            }
            HoverButton {
                objectName: "loopOn_" + panel.deckId
                text: qsTr("›")
                font.pixelSize: 11
                Layout.preferredWidth: 22
                Layout.preferredHeight: 20
                enabled: panel.live && panel.loop !== null
                focusPolicy: Qt.NoFocus
                ToolTip.visible: hovered
                ToolTip.text: qsTr("Move the loop one beat on")
                onClicked: Bridge.moveLoop(panel.deckId, 1)
            }
            Item { Layout.fillWidth: true }
            // Snap puts a loop point on the nearest line of the grid; quantize makes the loop end a whole
            // number of beats after its start. Both are the DJ's switches, and they wear the same colour
            // The beatjumps of the same strip, at the right edge: a jump is measured in beats, so it
            // belongs on the grid the loop sizes do. Twelve lengths do not fit one line at every panel
            // width, so this group wraps instead of squeezing the buttons into unreadable slivers.
            Flow {
                objectName: "jumpGroup_" + panel.deckId
                Layout.preferredWidth: implicitWidth
                Layout.preferredHeight: implicitHeight
                spacing: 3

                Repeater {
                    model: [-64, -32, -16, -8, -4, -1, 1, 4, 8, 16, 32, 64]
                    HoverButton {
                        required property int modelData
                        objectName: "jump_" + panel.deckId + "_" + (modelData > 0 ? "p" : "m")
                                    + Math.abs(modelData)
                        text: (modelData > 0 ? "+" : "−") + Math.abs(modelData)
                        font.pixelSize: 10
                        width: 30
                        height: 20
                        enabled: panel.live
                        focusPolicy: Qt.NoFocus
                        ToolTip.visible: hovered
                        ToolTip.text: UiSettings.quantizeGrid
                                      ? qsTr("%1 beat(s), on the grid").arg(Math.abs(modelData))
                                      : qsTr("%1 beat(s), by time").arg(Math.abs(modelData))
                        onClicked: Bridge.beatJump(panel.deckId, modelData, UiSettings.quantizeGrid)
                    }
                }
            }
        }

        // The grid editor: the measurement is a first answer, and this is where the DJ corrects it. Each
        // press is one edit, written into the track's metadata at once and locked against the next
        // automatic measurement (DJP-SYNC-003).

        RowLayout {
            objectName: "gridedit_" + panel.deckId
            Layout.fillWidth: true
            // A track with no grid keeps the row: the tools that CREATE a grid live here (⌖, BPM…, Tap),
            // and taking them away leaves nothing to measure with; the tools that only read a grid are
            // greyed instead (DJP-MEDIA-006). Under the lock the row is gone entirely — there is nothing
            // to edit, and thirteen dead buttons cost the wave a row (owner's decision, 14.11).
            visible: panel.track !== null && !panel.analysisLock && !panel.compact && !panel.buttonsFolded
            Item { Layout.fillWidth: true }
            // The tools of the grid, centred on the deck: the row is a full-width one, and a block of
            // buttons pushed to the left edge leaves the middle of the panel empty (owner's decision).
            RowLayout {
                objectName: "gridBlock_" + panel.deckId
                spacing: 3

                // A beat a press, on the outside of the ten-millisecond arrows: the two mistakes a grid makes
                // are "a few milliseconds late" and "started on the wrong beat", and they need different
                // buttons.
                // The click, first in the row: it is the tool the ear judges everything after it with, and a
                // grid compared against itself proves nothing. Only this deck's grid clicks, so two decks are
                // compared one at a time.
                ToggleButton {
                    objectName: "metronome_" + panel.deckId
                    enabled: panel.gridEditable
                    text: qsTr("♪")
                    font.pixelSize: 9
                    Layout.preferredWidth: 24
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    // Lit while it clicks: a reference the DJ cannot see is one they cannot trust.
                    lit: panel.metronome
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Click on every beat of this deck's grid")
                    onClicked: Bridge.metronome(panel.deckId, !panel.metronome)
                }
                GridTool {
                    objectName: "gridBeatLeft_" + panel.deckId
                    enabled: panel.gridEditable
                    text: qsTr("⇤")
                    font.pixelSize: 9
                    Layout.preferredWidth: 22
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Move the grid one beat earlier")
                    onClicked: panel.shiftBeat(-1)
                }
                // Ten milliseconds a press: a grid a whole beat out is rare, and a few milliseconds is
                // what the ear actually hears.
                GridTool {
                    objectName: "gridLeft_" + panel.deckId
                    enabled: panel.gridEditable
                    text: qsTr("◀")
                    font.pixelSize: 9
                    Layout.preferredWidth: 22
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Move the grid 10 ms earlier")
                    onClicked: panel.shiftGrid(-1)
                }
                // Between the arrows: the grid is put where the play head is, by the head itself.
                // The mark is drawn, not typed: the glyph for a target — ⌖, ⊕ — is set as a dot in most fonts
                // and at nine pixels it reads as one. A ring and a cross at thirteen pixels read as a target.
                GridTool {
                    id: gridHereButton
                    objectName: "gridHere_" + panel.deckId
                    text: ""
                    Layout.preferredWidth: 22
                    Layout.preferredHeight: 18
                    // No padding: the mark is the whole button, and the eighteen pixels of its height are
                    // what makes it a target rather than a dot.
                    padding: 0
                    topPadding: 0
                    bottomPadding: 0
                    leftPadding: 0
                    rightPadding: 0
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    enabled: panel.gridToolsLive
                    ToolTip.text: qsTr("Put a beat of the grid under the play head")
                    onClicked: panel.gridHere()
                    contentItem: Item {
                        objectName: "gridHereIcon_" + panel.deckId
                        implicitWidth: 10
                        implicitHeight: 10
                        Rectangle {
                            objectName: "gridHereRing_" + panel.deckId
                            anchors.centerIn: parent
                            width: 9
                            height: 9
                            radius: width / 2
                            color: "transparent"
                            border.width: 1
                            border.color: panel.gridToolsLive ? UiSettings.themeText
                                                              : UiSettings.themeTextDim
                        }
                        Rectangle {
                            anchors.centerIn: parent
                            width: 11
                            height: 1
                            color: panel.gridToolsLive ? UiSettings.themeText : UiSettings.themeTextDim
                        }
                        Rectangle {
                            anchors.centerIn: parent
                            width: 1
                            height: 11
                            color: panel.gridToolsLive ? UiSettings.themeText : UiSettings.themeTextDim
                        }
                    }
                }
                GridTool {
                    objectName: "gridRight_" + panel.deckId
                    enabled: panel.gridEditable
                    text: qsTr("▶")
                    font.pixelSize: 9
                    Layout.preferredWidth: 22
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Move the grid 10 ms later")
                    onClicked: panel.shiftGrid(1)
                }
                GridTool {
                    objectName: "gridBeatRight_" + panel.deckId
                    enabled: panel.gridEditable
                    text: qsTr("⇥")
                    font.pixelSize: 9
                    Layout.preferredWidth: 22
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Move the grid one beat later")
                    onClicked: panel.shiftBeat(1)
                }
                GridTool {
                    objectName: "gridHalf_" + panel.deckId
                    enabled: panel.gridEditable
                    text: qsTr("½")
                    font.pixelSize: 9
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Read the grid half as fast")
                    onClicked: Bridge.levelStretch(panel.deckId, panel.headFrame(), 0.5)
                }
                GridTool {
                    objectName: "gridDouble_" + panel.deckId
                    enabled: panel.gridEditable
                    text: qsTr("×2")
                    font.pixelSize: 9
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Read the grid twice as fast")
                    onClicked: Bridge.levelStretch(panel.deckId, panel.headFrame(), 2.0)
                }
                // Размер такта: замер считает акценты низкой полосы и без акцента ставит четыре, а вальс
                // и такт на шесть — решение DJ. Кнопка показывает то, что стоит сейчас.
                GridTool {
                    id: metreButton
                    objectName: "gridMetre_" + panel.deckId
                    enabled: panel.gridToolsLive
                    text: qsTr("%1/4").arg(panel.beatsPerBar)
                    font.pixelSize: 9
                    Layout.preferredWidth: 26
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Beats in a bar")
                    // Меню встаёт под самой кнопкой: `open()` без места ставит всплывающее окно в начало
                    // координат окна, и до кнопки его приходилось искать.
                    onClicked: metreMenu.open()
                }
                // Участок сетки: переменный темп ставится там, где стоит голова — разбить в точке смены,
                // убрать лишний участок. Без этих кнопок переменную сетку можно было получить из замера,
                // но не поставить руками.
                GridTool {
                    objectName: "gridSplit_" + panel.deckId
                    enabled: panel.gridToolsLive
                    text: qsTr("＋")
                    font.pixelSize: 9
                    Layout.preferredWidth: 18
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Start a new grid stretch at the play head")
                    onClicked: panel.splitStretch()
                }
                GridTool {
                    objectName: "gridDropStretch_" + panel.deckId
                    enabled: panel.gridToolsLive
                    text: qsTr("−")
                    font.pixelSize: 9
                    Layout.preferredWidth: 18
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Drop the stretch under the play head")
                    onClicked: panel.dropStretch()
                }
                GridTool {
                    objectName: "gridTempo_" + panel.deckId
                    enabled: panel.gridToolsLive
                    text: qsTr("BPM…")
                    font.pixelSize: 9
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Type the tempo")
                    onClicked: tempoEdit.open()
                }
                // A tenth of a beat per minute either way: the number a DJ trims by ear against the other
                // deck, where a whole beat is far too much and the arrows below are a different job (they
                // move the grid, these move the tempo).
                GridTool {
                    objectName: "gridTempoDown_" + panel.deckId
                    enabled: panel.gridToolsLive
                    text: qsTr("▼")
                    font.pixelSize: 9
                    Layout.preferredWidth: 18
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Tempo down by 0.1 BPM")
                    onClicked: panel.nudgeTempo(-0.1)
                }
                GridTool {
                    objectName: "gridTempoUp_" + panel.deckId
                    enabled: panel.gridToolsLive
                    text: qsTr("▲")
                    font.pixelSize: 9
                    Layout.preferredWidth: 18
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Tempo up by 0.1 BPM")
                    onClicked: panel.nudgeTempo(0.1)
                }
                GridTool {
                    objectName: "gridTap_" + panel.deckId
                    enabled: panel.gridToolsLive
                    text: qsTr("Tap")
                    font.pixelSize: 9
                    Layout.preferredHeight: 18
                    focusPolicy: Qt.NoFocus
                    ToolTip.visible: hovered
                    ToolTip.text: qsTr("Tap the tempo: the grid is put on your taps, from the fourth one")
                    onClicked: panel.tap()
                }
            }
            Item { Layout.fillWidth: true }
        }


    }

    // A small window over the deck while its tempo is measured again: a decode of a five-minute file
    // takes seconds, and a button that answers nothing reads as a button that did nothing. Not modal —
    // the music keeps playing and the hand keeps working (B02).
    Rectangle {
        objectName: "analyzing_" + panel.deckId
        visible: panel.analyzing
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.margins: 10
        z: 100
        width: analyzeRow.implicitWidth + 18
        height: 26
        radius: 3
        color: UiSettings.themeRaised
        border.width: 1
        border.color: UiSettings.themeAccent

        RowLayout {
            id: analyzeRow
            anchors.centerIn: parent
            spacing: 6

            BusyIndicator {
                running: panel.analyzing
                visible: panel.analyzing
                Layout.preferredWidth: 16
                Layout.preferredHeight: 16
            }
            Label {
                text: qsTr("Analyze…")
                color: UiSettings.themeText
                font.pixelSize: 11
            }
        }
    }

    // What a right click offers: the eight colours, a name and a way to clear the pad.
    /// Размер такта: семь пунктов, по одному на 2/4…8/4. Пункт — команда движку, своего состояния у
    /// меню нет: что стоит, показывает кнопка.
    Menu {
        id: metreMenu
        objectName: "metreMenu_" + panel.deckId
        // Меню — сосед своей кнопки: `x`/`y` у всплывающего окна считаются от родителя, а за край окна
        // его уводит сам Qt, когда снизу места нет. Положение в начале координат окна было потому, что
        // родителя не было вовсе.
        parent: metreButton
        x: 0
        y: metreButton.height
        /// Где стоит кнопка размера, в координатах окна: по ним проверка видит, что меню открылось у неё,
        /// а не в углу.
        // Место задаётся в момент нажатия. Связка здесь не годится: `mapToItem()` — вызов, а не
        // наблюдаемое свойство, и связка один раз посчитала ноль в начале координат, оставив меню в
        // левом верхнем углу окна.

        Repeater {
            model: [2, 3, 4, 5, 6, 7, 8]
            delegate: MenuEntry {
                objectName: "metreItem_" + modelData + "_" + panel.deckId
                text: qsTr("%1/4").arg(modelData)
                onTriggered: Bridge.setGridMetre(panel.deckId, modelData)
            }
        }
    }

    Menu {
        id: cueMenu
        property int slot: 0

        MenuEntry {
            text: qsTr("Name…")
            onTriggered: {
                rename.slot = cueMenu.slot;
                rename.nameField.text = panel.hotcueLabel(cueMenu.slot);
                rename.open();
            }
        }
        MenuSeparator {}
        Repeater {
            model: 8
            delegate: MenuEntry {
                required property int index
                text: qsTr("Colour %1").arg(index + 1)
                icon.color: panel.cuePalette[index % panel.cuePalette.length]
                onTriggered: Bridge.setCueMeta(panel.deckId, cueMenu.slot, "",
                                               panel.cuePalette[index % panel.cuePalette.length])
            }
        }
        MenuSeparator {}
        MenuEntry {
            text: qsTr("Clear")
            onTriggered: Bridge.cue(panel.deckId, "Delete", cueMenu.slot)
        }
    }

    // The tempo typed by hand: the number the DJ knows, instead of the one the detector guessed.
    Popup {
        id: tempoEdit
        objectName: "tempoEdit_" + panel.deckId
        anchors.centerIn: Overlay.overlay
        modal: true
        focus: true
        padding: 10
        // Measured from the panel, not from the overlay: the overlay is not laid out when the popup is
        // created, and `overlay.width - 40` was a negative width for that instant — the content was then
        // laid out at its own width and ran out of the window on the right. The panel is laid out.
        width: Math.max(220, Math.min(280, panel.width - 20))
        contentWidth: width - 2 * padding

        onOpened: {
            tempoField.text = panel.localBpm > 0 ? panel.localBpm.toFixed(1) : "";
            tempoField.forceActiveFocus();
            tempoField.selectAll();
        }

        ColumnLayout {
            // The column is as wide as the popup, and the text wraps inside it: `Layout.fillWidth` on a
            // column that has no width of its own does nothing, and the label kept its one-line width.
            width: tempoEdit.availableWidth
            spacing: 6
            Label {
                objectName: "tempoEditLabel_" + panel.deckId
                Layout.fillWidth: true
                Layout.maximumWidth: tempoEdit.availableWidth
                wrapMode: Text.WordWrap
                text: qsTr("Tempo of deck %1, in beats per minute. The first beat stays where it is.")
                        .arg(panel.deckId)
                color: UiSettings.themeText
                font.pixelSize: 11
            }
            TextField {
                id: tempoField
                objectName: "tempoField_" + panel.deckId
                Layout.fillWidth: true
                font.pixelSize: 11
                selectByMouse: true
                // Both separators, because the field is filled with a dot (`128.0`) and a `DoubleValidator`
                // accepts only the one its locale uses — in a comma locale the number the dialog itself
                // wrote was refused. The range is checked on apply, where it can say no.
                validator: RegularExpressionValidator {
                    regularExpression: /^\d{0,3}([.,]\d{0,3})?$/
                }
                onAccepted: {
                    // Either separator: a DJ types 128.0 or 128,0 and means the same thing.
                    panel.setStretchTempo(parseFloat(text.replace(",", ".")));
                    tempoEdit.close();
                }
            }
            RowLayout {
                spacing: 6
                Item { Layout.fillWidth: true }
                HoverButton {
                    text: qsTr("Cancel")
                    font.pixelSize: 11
                    focusPolicy: Qt.NoFocus
                    onClicked: tempoEdit.close()
                }
                HoverButton {
                    objectName: "tempoApply_" + panel.deckId
                    text: qsTr("Apply")
                    font.pixelSize: 11
                    focusPolicy: Qt.NoFocus
                    onClicked: {
                        const typed = parseFloat(tempoField.text.replace(",", "."));
                        if (typed >= 20 && typed <= 400) {
                            panel.setStretchTempo(typed);
                        }
                        tempoEdit.close();
                    }
                }
            }
        }
    }

    // A pad's name, typed once and then carried with the file.
    Popup {
        id: rename
        property int slot: 0
        // Expose the field to the sibling context menu. Child ids are not properties of the Popup,
        // so `rename.field` otherwise resolves to an undefined value and the menu handler aborts
        // before opening the dialog.
        property alias nameField: cueNameField
        anchors.centerIn: Overlay.overlay
        modal: true
        focus: true
        padding: 8
        width: Math.min(320, Overlay.overlay !== null ? Overlay.overlay.width * 0.6 : 320)

        ColumnLayout {
            spacing: 6
            Label {
                text: qsTr("Name for pad %1").arg(rename.slot + 1)
                color: UiSettings.themeText
                font.pixelSize: 11
            }
            TextField {
                id: cueNameField
                Layout.fillWidth: true
                font.pixelSize: 11
                selectByMouse: true
                onAccepted: {
                    Bridge.setCueMeta(panel.deckId, rename.slot, cueNameField.text, "");
                    rename.close();
                }
            }
            RowLayout {
                spacing: 6
                Item { Layout.fillWidth: true }
                HoverButton {
                    text: qsTr("Cancel")
                    font.pixelSize: 11
                    focusPolicy: Qt.NoFocus
                    onClicked: rename.close()
                }
                HoverButton {
                    text: qsTr("Save")
                    font.pixelSize: 11
                    focusPolicy: Qt.NoFocus
                    onClicked: {
                        Bridge.setCueMeta(panel.deckId, rename.slot, cueNameField.text, "");
                        rename.close();
                    }
                }
            }
        }
    }

    // Eight pads, one row: click sets an empty pad or jumps to a set one, shift-click or the menu
    // clears it, and the menu names and colours it. A pad's colour and name travel with the file, so
    // the same cue looks the same tomorrow.
    Component {
        id: padDelegate
        Rectangle {
            id: pad
            required property int index
            objectName: "cuepad_" + panel.deckId + "_" + pad.index
            readonly property var frame: panel.hotcueFrame(pad.index)
            readonly property var loop: panel.padLoop(pad.index)
            readonly property string label: panel.hotcueLabel(pad.index)
            // Two-word cue names are deliberately split even when the complete name would fit on one line.
            // This keeps the layout stable and makes both words visible on the two-line cue face.
            readonly property string displayLabel: {
                const words = pad.label.trim().split(/\s+/);
                return words.length === 2 ? words[0] + "\n" + words[1] : pad.label;
            }
            Layout.fillWidth: true
            Layout.preferredHeight: transportRow.controlHeight
            Layout.minimumHeight: 40
            Layout.maximumHeight: 40
            Layout.minimumWidth: 40
            radius: 2
            // A loop pad is amber and says so with ⟲: the colour is the only thing a glance reads.
            color: pad.loop !== null
                   ? panel.loopColor
                   : (pad.frame !== null
                      ? panel.hotcueColor(pad.index, panel.cuePalette[pad.index % panel.cuePalette.length])
                      : UiSettings.themeRaised)
            border.width: 1
            border.color: UiSettings.themeBorder
            opacity: pad.frame !== null || pad.loop !== null ? 1.0 : 0.7

            Text {
                anchors.fill: parent
                anchors.margins: 1
                text: pad.loop !== null ? "⟲" : (pad.label.length > 0 ? pad.displayLabel
                                                                   : String(pad.index + 1))
                font.pixelSize: 8
                font.bold: true
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                // Cue names may contain several words. Keep each word intact and use the full two-line
                // face instead of eliding the name at the right edge of the pad.
                wrapMode: Text.WordWrap
                // Dark on a lit pad, dim on an empty one: a bright pad with white text is a blank.
                color: pad.frame !== null || pad.loop !== null ? "#101010" : UiSettings.themeTextDim
            }

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                onClicked: function (mouse) {
                    if (!panel.live) {
                        return;
                    }
                    if (mouse.button === Qt.RightButton) {
                        cueMenu.slot = pad.index;
                        cueMenu.popup();
                        return;
                    }
                    if (mouse.modifiers & Qt.ShiftModifier) {
                        Bridge.cue(panel.deckId, "Delete", pad.index);
                    } else if (pad.loop !== null || pad.frame !== null) {
                        Bridge.cue(panel.deckId, "Jump", pad.index);
                    } else if (panel.loop !== null && panel.loop !== undefined) {
                        // An empty pad while a loop is active stores that loop: the four bars become part
                        // of the set, which is what a DJ does between two mixes. The loop lives on the
                        // pad from now on, so the deck's own copy — and its remembered outline — go away.
                        Bridge.setPadLoop(panel.deckId, pad.index);
                    } else {
                        Bridge.cue(panel.deckId, "Set", pad.index);
                    }
                }
            }
        }
    }

    /// The frame of a range point, or `null` when the DJ has not set it. A snapshot leaves the field out entirely
    /// when the point is absent, so `undefined` and `null` mean the same thing here.
    function rangePointFrame(pointName) {
        if (panel.deck === null || panel.deck === undefined) {
            return null;
        }
        const frame = pointName === "start" ? panel.deck.start_point : panel.deck.stop_point;
        return frame === undefined ? null : frame;
    }

    /// A click on Start or Stop: set an empty point, jump to a set one, shift-click clears it — the pad's gestures.
    /// With Snap on, the point lands on the nearest beat-grid marker instead of wherever the playhead happens to be.
    function rangePointClicked(pointName, mouse) {
        if (!panel.live) {
            return;
        }
        if (mouse.modifiers & Qt.ShiftModifier) {
            Bridge.setRangePoint(panel.deckId, pointName, "delete", -1);
        } else if (rangePointFrame(pointName) !== null) {
            Bridge.setRangePoint(panel.deckId, pointName, "jump", -1);
        } else {
            const at = panel.deck !== null && panel.deck !== undefined ? panel.deck.source_frame : 0;
            const frame = UiSettings.snapGrid ? panel.onTheGrid(at) : -1;
            Bridge.setRangePoint(panel.deckId, pointName, "set", frame);
        }
    }

    // Whether the deck is ready to play: loaded, not preparing, not failed, no refused loop.
    // Written with explicit dependencies so the binding is re-evaluated when any of them change —
    // a bare function call in a binding would not carry its own dependencies.
    readonly property bool readyNow:
        panel.loopNotice.length === 0
        && panel.deck.load !== undefined
        && panel.deck.load.Loading === undefined
        && panel.deck.load.Failed === undefined

    function statusText() {
        if (panel.loopNotice.length > 0) {
            return panel.loopNotice;
        }
        const load = panel.deck.load;
        if (load === undefined) {
            return qsTr("empty");
        }
        if (load.Loading !== undefined) {
            return qsTr("preparing… %1%").arg(Math.round((load.Loading.progress || 0) * 100));
        }
        if (load.Failed !== undefined) {
            return qsTr("cannot play: %1").arg(load.Failed.message);
        }
        return qsTr("ready");
    }

}
