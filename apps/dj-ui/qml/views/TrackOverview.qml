// The whole track in one strip, with a marker that slides along it (DJP-UI-004).
//
// This is the second waveform of a deck, as in the reference: the strip above it shows the seconds
// around the playhead, this one shows where those seconds are in the track. A click seeks, which is
// the one thing a full-track strip is for.
import QtQuick
import QtQuick.Controls

Item {
    id: overview

    required property var deckState
    required property var cuePalette
    property WaveformEnvelope envelope
    /// Where a loop start has been marked but not yet closed, in source frames; negative means none.
    property real pendingLoopStart: -1

    readonly property real framesPerBucket: deckState !== undefined
                                           && deckState.waveform !== undefined
                                           && deckState.waveform.frames_per_bucket !== undefined
                                           ? deckState.waveform.frames_per_bucket : 0
    readonly property int columns: deckState !== undefined && deckState.waveform !== undefined
                                   && deckState.waveform.buckets !== undefined
                                   ? deckState.waveform.buckets : 0
    readonly property real sourceFrame: deckState !== undefined && deckState.source_frame !== undefined
                                        ? deckState.source_frame : 0
    readonly property real ratio: overview.columns > 0 && overview.framesPerBucket > 0
                                  ? Math.min(1.0, (overview.sourceFrame / overview.framesPerBucket)
                                                  / overview.columns) : 0.0
    /// The track's length in frames, from the deck: markers stay put while the envelope loads.
    readonly property real totalFrames: {
        if (overview.deckState === undefined || overview.deckState.source_frame === undefined) {
            return 0;
        }
        const left = overview.deckState.remaining_frames !== undefined
                     ? overview.deckState.remaining_frames : -1;
        return left >= 0 ? overview.deckState.source_frame + left : 0;
    }
    /// The beat grid the deck publishes, as segments of one tempo each (DJP-SYNC-003): a track whose tempo
    /// changes under the hand says so on the strip, so it says so here too, at the same fractions.
    readonly property var gridSegments: {
        const state = overview.deckState;
        if (state === undefined || state === null || state.track === undefined || state.track === null
                || state.track.grid === undefined || state.track.grid === null
                || state.track.grid.segments === undefined) {
            return [];
        }
        return state.track.grid.segments;
    }
    /// The start of every additional grid, as fractions of the whole track: the corners of the overview.
    readonly property var anchorMarks: {
        const marks = [];
        const segments = overview.gridSegments;
        const total = overview.totalFrames;
        if (segments.length < 2 || total <= 0) {
            return marks;
        }
        for (let index = 1; index < segments.length; ++index) {
            const frame = segments[index].frame;
            if (frame === undefined || frame === null) {
                continue;
            }
            const ratio = frame / total;
            if (ratio >= 0 && ratio <= 1) {
                marks.push(ratio);
            }
        }
        return marks;
    }

    /// The virtual play head of slip, as a fraction of the whole track (DJP-DECK-007); negative when
    /// slip is off. The overview is the one strip where the audible head and the virtual one can be far
    /// apart, so it draws it too.
    readonly property real slipRatio: {
        const frame = overview.deckState !== undefined ? overview.deckState.slip_frame : undefined;
        if (frame === undefined || frame === null) {
            return -1.0;
        }
        return overview.ratioOfFrame(frame);
    }

    function loopIsArmed(start, end) {
        const armed = overview.deckState !== undefined && overview.deckState.active_loops !== undefined
                      ? overview.deckState.active_loops : [];
        for (let index = 0; index < armed.length; ++index) {
            const region = armed[index];
            if (region.start === start && region.end === end) {
                return true;
            }
        }
        return false;
    }

    function ratioOfFrame(frame) {
        if (frame === null || frame === undefined) {
            return -1.0;
        }
        return overview.totalFrames > 0 ? frame / overview.totalFrames : -1.0;
    }

    // The loop, if one is set: the same region the strip above draws, in miniature.
    /// Loops stored on pads, as fractions of the whole track, drawn whether or not they are in force.
    readonly property var padLoopMarks: {
        const marks = [];
        const loops = overview.deckState !== undefined && overview.deckState.pad_loops !== undefined
                      ? overview.deckState.pad_loops : [];
        for (let slot = 0; slot < loops.length; ++slot) {
            const region = loops[slot];
            if (region === null || region === undefined || region.start === undefined) {
                continue;
            }
            const from = overview.ratioOfFrame(region.start);
            const to = overview.ratioOfFrame(region.end);
            if (from >= 0.0 && to >= 0.0) {
                marks.push({ "from": from, "to": to,
                             "active": overview.loopIsArmed(region.start, region.end) });
            }
        }
        return marks;
    }

    /// An active loop wins over a remembered one.
    readonly property var paintedLoop: overview.deckState !== undefined
                                       && overview.deckState.loop_region !== undefined
                                       && overview.deckState.loop_region !== null
                                       ? overview.deckState.loop_region : null
    readonly property bool loopActive: overview.deckState !== undefined
                                       && overview.deckState.loop_region !== undefined
                                       && overview.deckState.loop_region !== null
                                       && overview.loopIsArmed(overview.deckState.loop_region.start,
                                                               overview.deckState.loop_region.end)
    readonly property real pendingRatio: overview.pendingLoopStart < 0
                                         ? -1.0 : overview.ratioOfFrame(overview.pendingLoopStart)
    readonly property real loopFrom: overview.deckState !== undefined
                                     && overview.deckState.loop_region !== undefined
                                     && overview.paintedLoop !== null
                                     && overview.paintedLoop !== undefined
                                     && overview.paintedLoop.start !== undefined
                                     ? overview.ratioOfFrame(overview.paintedLoop.start) : -1.0
    readonly property real loopTo: overview.deckState !== undefined
                                   && overview.deckState.loop_region !== undefined
                                   && overview.paintedLoop !== null
                                   && overview.paintedLoop !== undefined
                                   && overview.paintedLoop.end !== undefined
                                   ? overview.ratioOfFrame(overview.paintedLoop.end) : -1.0

    // The pads of the whole track, at the same fractions the strip above uses.
    readonly property var cueMarks: {
        const marks = [];
        const total = overview.columns * overview.framesPerBucket;
        if (total <= 0 || overview.deckState === undefined || overview.deckState.hotcues === undefined) {
            return marks;
        }
        const frames = overview.deckState.hotcues;
        const colors = overview.deckState.cue_colors !== undefined ? overview.deckState.cue_colors : [];
        const labels = overview.deckState.cue_labels !== undefined ? overview.deckState.cue_labels : [];
        for (let slot = 0; slot < frames.length; ++slot) {
            const frame = frames[slot];
            if (frame === null || frame === undefined) {
                continue;
            }
            marks.push({
                ratio: Math.max(0.0, Math.min(1.0, frame / total)),
                color: slot < colors.length && colors[slot] ? String(colors[slot])
                       : overview.cuePalette[slot % overview.cuePalette.length],
                label: slot < labels.length && labels[slot] ? String(labels[slot]) : ""
            });
        }
        // The two ends of the track belong on the whole-track strip as well as on the zoomed one: the overview is
        // where a DJ looks to see how much of the record is left before the finish he set.
        const points = [
            {frame: overview.deckState.start_point, color: UiSettings.startPointColor, label: "↦", shift: 7},
            {frame: overview.deckState.stop_point, color: UiSettings.stopPointColor, label: "↤", shift: -4}
        ];
        for (const point of points) {
            if (point.frame === null || point.frame === undefined) {
                continue;
            }
            marks.push({
                ratio: Math.max(0.0, Math.min(1.0, point.frame / total)),
                color: point.color,
                label: point.label,
                shift: point.shift
            });
        }
        return marks;
    }

    WaveformStrip {
        objectName: "overviewStrip_" + (overview.deckState !== undefined
                                        && overview.deckState.deck !== undefined
                                        ? overview.deckState.deck : "")
        id: strip
        anchors.fill: parent
        waveform: overview.envelope
        windowStart: 0.0
        span: 1.0
        playheadRatio: overview.ratio
        slipRatio: overview.slipRatio
        cues: overview.cueMarks
        // A whole track in a hundred pixels: the number has to be half the size, or it covers the
        // strip instead of naming a point on it.
        markFont: 5
        hasLoop: overview.loopFrom >= 0.0
        loopFrom: Math.max(0.0, overview.loopFrom)
        loopTo: Math.max(0.0, overview.loopTo)
        loopActive: overview.loopActive
        pendingFrom: overview.pendingRatio
        padLoops: overview.padLoopMarks
        gridAnchors: overview.anchorMarks

        coloured: UiSettings.waveformStyle === "coloured"
        barWidth: 1
        barGap: 0
        background: UiSettings.themeWaveBackground
        outside: UiSettings.waveformOutsideColor
        flat: UiSettings.waveformMidColor
        border: UiSettings.themeBorder
        accent: UiSettings.themeAccent
        marker: UiSettings.themeMarker
        playhead: UiSettings.themePlayhead
    }

    // Scrubbing, not just a click: the hand takes the playhead and moves it, and the engine follows while
    // the button is down (DJP-DECK-002). A click is the shortest scrub, so both are the same code.
    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton
        property bool scrubbing: false

        function moveTo(x) {
            if (overview.columns <= 0 || overview.framesPerBucket <= 0
                    || !Bridge.connected || overview.deckState === undefined) {
                return;
            }
            const target = Math.max(0.0, Math.min(1.0, x / Math.max(1, width)));
            const frame = Math.floor(target * overview.columns * overview.framesPerBucket);
            Bridge.seek(overview.deckState.deck, frame);
        }

        onPressed: function (mouse) {
            scrubbing = true;
            moveTo(mouse.x);
        }
        onPositionChanged: function (mouse) {
            if (scrubbing) {
                moveTo(mouse.x);
            }
        }
        onReleased: scrubbing = false
        onCanceled: scrubbing = false
        // A double click returns the playhead to the start of the track, the second thing a hand wants
        // from a scrubbed bar.
        onDoubleClicked: moveTo(0)
    }
}
