#!/usr/bin/env python3
"""Generate the built-in MIDI profiles from Mixxx preset *facts*.

Reads every ``*.midi.xml`` preset in ``tmp/mixxx/res/controllers`` (the owner's local copy of Mixxx) and writes
``crates/dj-profiles/src/midi_builtin.rs``: one ready profile per controller whose XML carries declarative
(engine-control) bindings.

Clean-room boundary (ADR-0006 п. 9): XML facts (which control number/status belongs to which Mixxx engine control)
and static LED facts of controller scripts (which literal MIDI message a connected callback sends for a state) are
read as behaviour descriptions; no script text, expression or table is copied. The action vocabulary, lamp-rule
syntax and MIDI organ spelling are ours (``dj-controller-core``), so the output is a table of facts in our format,
not a copy of a Mixxx mapping file. Stateful/banked LED logic and SysEx RGB are not guessed.

Usage: python3 scripts/make-midi-profiles.py [--mixxx DIR] [--out FILE]
"""

from __future__ import annotations

import argparse
import glob
import os
import re
import xml.etree.ElementTree as ET
from collections import Counter

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# Options that mean "this control's value is relative" (rotary encoder, jog): our level actions expect an absolute
# 0…1 value, while our relative decoder only exists for directional browser actions. Relative encoder controls are
# therefore mapped only when map_control gives browser_step/browser_place_step, and skipped otherwise.
RELATIVE_OPTIONS = {"rot64", "rot64fast", "spread64", "selectknob", "diff", "hercjogfast"}

# Owner's instruction (16.12): a GPL script may be *read as a description of behaviour* to find the equivalent of a
# control in our own Action vocabulary; no script text, expression or algorithm is copied into the profile. The table
# below is that manual translation for Akai LPD8 RK: the program banks 1..4 drive our four decks A..D (Mixxx uses
# Channel1/Channel2 and Sampler1/Sampler2), six pads are hotcues 1..6 of the default bank, the seventh pad and CC 0x05
# are a beat jump back, the 4-beat loop button activates a loop, and the program-change buttons carry transport,
# cue, sync, PFL, reverse and beat jumps. Stateful extras (hotcue banks 2..5, loop length dial, beat-jump step dial,
# loop halve/double/move, hotcue clear modifier, mute) have no counterpart in our Action vocabulary and stay unbound.
LPD8_DECKS = {"Channel1": "a", "Channel2": "b", "Sampler1": "c", "Sampler2": "d"}
LPD8_HOTCUES = {
    "Channel1": {0x2B: 1, 0x27: 2, 0x2A: 3, 0x26: 4, 0x29: 5, 0x25: 6},
    "Channel2": {0x2C: 1, 0x27: 2, 0x2E: 3, 0x2A: 4, 0x26: 5, 0x24: 6},
    "Sampler1": {0x48: 1, 0x41: 2, 0x47: 3, 0x40: 4, 0x45: 5, 0x3E: 6},
    "Sampler2": {0x30: 1, 0x29: 2, 0x2F: 3, 0x28: 4, 0x2D: 5, 0x26: 6},
}


# Lamp facts of the same preset (owner's instruction 16.12): its XML `<outputs/>` is empty, and the script drives
# the LEDs by a 300 ms timer over `hotcues`/`loops` tables through `lightLED` (state 1/0), so the static extractor
# below cannot see them. The default hotcue bank 1 and the four `loop_enabled` LEDs are the part that maps to our
# event vocabulary; banks 2..5 and the beatloop-length LEDs have no event here and stay out rather than guessed.
# Monochrome pads: every colour name turns the LED on (value 1), and `off` turns it off (value 0).
LPD8_CHANNELS = {"Channel1": 1, "Channel2": 2, "Sampler1": 3, "Sampler2": 4}
LPD8_COLOURS = [
    "off", "red", "carrot", "orange", "honey", "yellow", "lime", "green",
    "aqua", "celeste", "sky", "blue", "purple", "fuscia", "magenta",
    "azalea", "salmon", "white",
]


def lp8_lamp_facts(file_stem: str) -> list[tuple[str, str, int, int]]:
    """Static lamp facts translated by hand from the LPD8 script behaviour (no JS copied)."""
    if file_stem != "Akai-LPD8-RK":
        return []
    rules = []
    for group, deck in LPD8_DECKS.items():
        channel = LPD8_CHANNELS[group]
        for control, slot in LPD8_HOTCUES[group].items():
            rules.append((f"ch{channel}.note.{control}", f"hotcue_{slot}_{deck}", 1, 0))
        rules.append((f"ch{channel}.cc.1", f"loop_{deck}", 1, 0))
    return rules


def ddj200_lamp_facts(file_stem: str) -> list[tuple[str, str, int, int]]:
    """Static LED facts translated by hand from the DDJ-200 script behaviour (no JS copied)."""
    if file_stem not in ("Pioneer-DDJ-200", "Pioneer DDJ-200"):
        return []
    rules = []
    for deck, suffix, button_channel, pad_channel in ((1, "a", 1, 8), (2, "b", 2, 10)):
        rules.append((f"ch{button_channel}.note.11", f"playing_{suffix}", 0x7F, 0))
        rules.append((f"ch{button_channel}.note.12", f"paused_{suffix}", 0x7F, 0))
        rules.append((f"ch{button_channel}.note.84", f"monitoring_{suffix}", 0x7F, 0))
        rules.append((f"ch{button_channel}.note.88", f"synced_{suffix}", 0x7F, 0))
        for slot in range(1, 9):
            rules.append((f"ch{pad_channel}.note.{slot - 1}", f"hotcue_{slot}_{suffix}", 0x7F, 0))
    return rules


def script_action(file_stem: str, group: str, key: str, midino: str) -> str | None:
    """Script-bound control analysed by hand into one of our actions (behaviour only, no JS copied)."""
    if file_stem == "Pioneer-DDJ-400":
        # DDJ-400 MASTER / BEAT SYNC button (owner's instruction): plain press (0x58) sets this deck as
        # Master; long press (0x5C) and Shift + press (0x60) enable Sync.
        group_name = group.strip("[]")
        deck = {"Channel1": "a", "Channel2": "b"}.get(group_name)
        if deck:
            try:
                number = int(midino, 0)
            except ValueError:
                number = -1
            if key == "PioneerDDJ400.syncPressed" and number == 0x58:
                return f"deck_{deck}.master"
            if key == "PioneerDDJ400.syncLongPressed" and number == 0x5C:
                return f"deck_{deck}.sync"
            if key == "PioneerDDJ400.cycleTempoRange" and number == 0x60:
                return f"deck_{deck}.sync"
            if key == "PioneerDDJ400.jogTouch" and number in (0x36, 0x67):
                return f"deck_{deck}.jog_touch"
        return None
    if file_stem in ("Pioneer-DDJ-200", "Pioneer DDJ-200"):
        group_name = group.strip("[]")
        deck = {"Channel1": "a", "Channel2": "b"}.get(group_name)
        if deck is None:
            channel_match = re.search(r"Channel([1-4])", group)
            if channel_match:
                deck = deck_letter(int(channel_match.group(1)))
        if deck is None:
            return None
        try:
            number = int(midino, 0)
        except ValueError:
            number = -1
        if key == "DDJ200.volumeMSB":
            return f"channel_fader_{deck}"
        if key == "DDJ200.rateMSB":
            return f"deck_{deck}.pitch"
        if key in ("DDJ200.volumeLSB", "DDJ200.rateLSB"):
            return None
        if key == "DDJ200.eq":
            band = {0x0F: "low", 0x0B: "mid", 0x07: "high"}.get(number)
            return f"channel_eq_{band}_{deck}" if band else None
        if key == "DDJ200.play":
            return f"deck_{deck}.play"
        if key in ("DDJ200.cueDefault", "DDJ200.cueGotoandstop"):
            return f"deck_{deck}.cue"
        if key == "DDJ200.pfl":
            return f"channel_cue_{deck}"
        if key == "DDJ200.syncEnabled":
            return f"deck_{deck}.sync"
        if key in ("DDJ200.jog", "DDJ200.scratch", "DDJ200.seek"):
            return f"deck_{deck}.jog"
        if key == "DDJ200.touch":
            return f"deck_{deck}.jog_touch"
        if key == "DDJ200.hotcueNActivate":
            slot = number + 1
            return f"deck_{deck}.hotcue_{slot}" if 1 <= slot <= 8 else None
        return None
    if file_stem != "Akai-LPD8-RK":
        return None
    group_name = group.strip("[]")
    deck = LPD8_DECKS.get(group_name)
    try:
        number = int(midino, 0)
    except ValueError:
        return None
    if key == "LPD8RK.softXfade":
        return "crossfader"
    if deck is None:
        return None
    if key == "LPD8RK.softVolume":
        return f"channel_fader_{deck}"
    if key == "LPD8RK.softRate":
        return f"deck_{deck}.pitch"
    if key == "LPD8RK.hotcueButton":
        slot = LPD8_HOTCUES[group_name].get(number)
        return f"deck_{deck}.hotcue_{slot}" if slot else None
    if key == "LPD8RK.beatjump":
        return f"deck_{deck}.beatjump_back"
    if key == "LPD8RK.loopButton" and number == 0x08:
        return f"deck_{deck}.loop"
    if key == "LPD8RK.progChng":
        return {
            0x07: f"deck_{deck}.play",
            0x03: f"deck_{deck}.cue",
            0x06: f"deck_{deck}.sync",
            0x02: f"channel_cue_{deck}",
            0x05: f"deck_{deck}.reverse",
            0x04: f"deck_{deck}.beatjump_back",
            0x00: f"deck_{deck}.beatjump_forward",
        }.get(number)
    return None


# ---------------------------------------------------------------------------------------------------------------
# Generic analysis of Mixxx controller scripts (owner's instruction, 16.12): read the JS as a description of
# behaviour and find the matching engine control in our Action vocabulary. Only static, unambiguous cases are
# taken: a handler whose body writes one engine control (or whose control name matches the handler's own name when
# a body writes several), and component-key leaves whose own name says what they do. Dynamic expressions, stateful
# helpers (banks, shift layers, effect racks, samplers, jog/scratch) and anything with no action in our vocabulary
# stay unbound rather than guessed.

def _strip_js_comments(text: str) -> str:
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c == "/" and i + 1 < n and text[i + 1] == "/":
            j = text.find("\n", i)
            i = n if j < 0 else j
        elif c == "/" and i + 1 < n and text[i + 1] == "*":
            j = text.find("*/", i + 2)
            i = n if j < 0 else j + 2
        elif c in ("'", '"', "`"):
            q = c
            start = i
            i += 1
            while i < n and text[i] != q:
                i += 2 if text[i] == "\\" else 1
            i += 1
            out.append(text[start:i])
        else:
            out.append(c)
            i += 1
    return "".join(out)


def _balanced_body(text: str, brace: int) -> str:
    depth = 0
    i, n = brace, len(text)
    while i < n:
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[brace + 1 : i]
        i += 1
    return ""


def _js_functions(xml_path: str, root) -> dict[str, str]:
    base = os.path.dirname(xml_path)
    files = []
    for entry in root.findall(".//scriptfiles/file"):
        filename = entry.get("filename")
        if not filename:
            continue
        for candidate in (os.path.join(base, filename), os.path.join(base, os.path.basename(filename))):
            if os.path.exists(candidate):
                files.append(candidate)
                break
    functions: dict[str, str] = {}
    for path in files:
        try:
            raw = open(path, encoding="utf-8", errors="replace").read()
        except OSError:
            continue
        if not path.lower().endswith(".js"):
            continue
        text = _strip_js_comments(raw)
        for match in re.finditer(
            r"([A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)\s*(?:=|:)\s*function\s*\([^)]*\)\s*\{",
            text,
        ):
            functions[match.group(1)] = _balanced_body(text, match.end() - 1)
        for match in re.finditer(
            r"([A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)\s*=\s*\([^)]*\)\s*=>\s*\{",
            text,
        ):
            functions.setdefault(match.group(1), _balanced_body(text, match.end() - 1))
    return functions


def _js_control_tables(xml_path: str, root) -> dict[tuple[str, str, int], tuple[str, str]]:
    """Read table-driven registrations like KontrolX1.addButton(0x28, "[Channel1]", "play") into facts."""
    base = os.path.dirname(xml_path)
    tables: dict[tuple[str, str, int], tuple[str, str]] = {}
    for entry in root.findall(".//scriptfiles/file"):
        filename = entry.get("filename")
        if not filename:
            continue
        path = None
        for candidate in (os.path.join(base, filename), os.path.join(base, os.path.basename(filename))):
            if os.path.exists(candidate):
                path = candidate
                break
        if not path or not path.lower().endswith(".js"):
            continue
        raw = open(path, encoding="utf-8", errors="replace").read()
        for match in re.finditer(
            r"([A-Za-z_$][\w$]*)\s*\.\s*(add(?:LED)?(?:Button|Knob|Encoder|Fader))\s*\(\s*"
            r"(0x[0-9a-fA-F]+|\d+)\s*,\s*[\"'](\[[^\"']+\])[\"']\s*,\s*[\"']([^\"']+)[\"']",
            raw,
        ):
            prefix, helper, index_text, group, control = match.groups()
            lower = helper.lower()
            if "knob" in lower:
                kind = "knobs"
            elif "encoder" in lower:
                kind = "encoders"
            elif "fader" in lower:
                kind = "faders"
            else:
                kind = "buttons"
            try:
                index = int(index_text, 0)
            except ValueError:
                continue
            tables[(prefix, kind, index)] = (group, control)
    return tables


def _js_button_maps(xml_path: str, root) -> dict[tuple[str, int], tuple[str, str]]:
    """Parse map_button(1, {'group': '[Channel3]', 'item': 'hotcue_1_activate'}) + control_map tables."""
    base = os.path.dirname(xml_path)
    result: dict[tuple[str, int], tuple[str, str]] = {}
    for entry in root.findall(".//scriptfiles/file"):
        filename = entry.get("filename")
        if not filename:
            continue
        path = None
        for candidate in (os.path.join(base, filename), os.path.join(base, os.path.basename(filename))):
            if os.path.exists(candidate):
                path = candidate
                break
        if not path or not path.lower().endswith(".js"):
            continue
        raw = open(path, encoding="utf-8", errors="replace").read()
        # map_button(N, {'group': ..., 'item': ...}) or reversed keys
        mapped: dict[str, tuple[str, str]] = {}
        for match in re.finditer(
            r"([A-Za-z_$][\w$]*)\s*\.\s*map_button\s*\(\s*([^,]+?)\s*,\s*\{([^}]*)\}",
            raw,
        ):
            prefix, button, block = match.groups()
            group = re.search(r"['\"]group['\"]\s*:\s*['\"]([^'\"]+)['\"]", block)
            item = re.search(r"['\"]item['\"]\s*:\s*['\"]([^'\"]+)['\"]", block)
            if group and item:
                mapped[f"{prefix}:{button.strip()}"] = (group.group(1), item.group(1))
        if not mapped:
            continue
        for match in re.finditer(
            r"([A-Za-z_$][\w$]*)\s*\.\s*control_map\s*=\s*\{([^}]*)\}", raw
        ):
            prefix, block = match.groups()
            for key, value in re.findall(
                r"(0x[0-9a-fA-F]+|\d+)\s*:\s*(0x[0-9a-fA-F]+|\d+)", block
            ):
                entry = mapped.get(f"{prefix}:{value.strip()}")
                if entry is not None:
                    try:
                        result[(prefix, int(key, 0))] = entry
                    except ValueError:
                        pass
    return result


def _expand_body(body: str, functions: dict[str, str], depth: int = 2) -> str:
    if depth <= 0:
        return body
    extra = []
    for name in re.findall(r"\b([A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)\s*\(", body):
        helper = functions.get(name)
        if helper and helper != body:
            extra.append(helper)
    if not extra:
        return body
    return body + "\n" + "\n".join(extra)


def _engine_set_values(body: str, default_group: str) -> list[tuple[str, str]]:
    found: list[tuple[str, str]] = []
    for match in re.finditer(
        r"engine\.setValue\s*\(\s*([^,;]{1,80}?)\s*,\s*[\"']([^\"']+)[\"']", body
    ):
        raw_group = match.group(1).strip()
        control = match.group(2)
        literal = re.search(r"[\"'](\[[^\"']+\])[\"']", raw_group)
        if literal:
            group = literal.group(1)
        elif "group" in raw_group.lower() or raw_group in ("g", "grp"):
            group = default_group
        else:
            continue
        found.append((group, control))
    return found


_HINT_CATEGORIES = [
    (("play", "start"), ("deck_", ".play")),
    (("cue",), (".cue", "channel_cue")),
    (("sync", "beat"), (".sync",)),
    (("loop",), (".loop",)),
    (("hotcue", "hot"), (".hotcue_",)),
    (("reverse", "rev"), (".reverse",)),
    (("slip",), (".slip",)),
    (("load",), (".load",)),
    (("jump", "fwd", "back"), (".beatjump_",)),
    (("pitch", "rate", "tempo"), (".pitch", ".nudge_")),
    (("volume", "fader", "vol"), ("channel_fader", "master_gain")),
    (("gain", "trim"), ("channel_gain", "master_gain")),
    (("eq", "filter", "low", "mid", "high"), ("channel_eq",)),
    (("crossfade", "xfade", "xfader"), ("crossfader",)),
    (("pfl", "headphone", "cue"), ("channel_cue",)),
]


def _action_matches_hint(action: str, key: str) -> bool:
    lower = key.lower()
    for tokens, patterns in _HINT_CATEGORIES:
        if any(token in lower for token in tokens):
            if any(pattern in action for pattern in patterns):
                return True
    return False


def _generic_script_action(
    key: str,
    group: str,
    organ: str,
    midino: str,
    functions: dict[str, str],
    tables: dict[tuple[str, str, int], tuple[str, str]],
    button_maps: dict[tuple[str, int], tuple[str, str]],
) -> str | None:
    """Resolve one script-bound key through the JS body to a single confident Action."""
    candidates: list[str] = []
    button_match = re.match(r"^([A-Za-z_$][\w$]*)\.button_(?:down|up|press|release)$", key)
    if button_match and midino:
        try:
            index = int(midino, 0)
        except ValueError:
            index = None
        entry = button_maps.get((button_match.group(1), index))
        if entry is not None:
            action = map_control(entry[0], entry[1])
            if action:
                candidates.append(action)
    table_match = re.match(r"^([A-Za-z_$][\w$]*)\.(buttons|knobs|encoders|faders)$", key)
    if table_match and midino:
        try:
            index = int(midino, 0)
        except ValueError:
            index = None
        entry = tables.get((table_match.group(1), table_match.group(2), index))
        if entry is not None:
            action = map_control(entry[0], entry[1])
            if action:
                candidates.append(action)
    body = functions.get(key)
    if body is not None:
        expanded = _expand_body(body, functions)
        controls = _engine_set_values(expanded, group)
        for call_group, control in controls:
            action = map_control(call_group, control)
            if action and action not in candidates:
                candidates.append(action)
    if not candidates:
        # Component-style keys carry the meaning in their last segment: deck[0].playButton.input.
        action = _component_action(key, group, organ)
        if action:
            candidates.append(action)
    if not candidates:
        return None
    hinted = [action for action in candidates if _action_matches_hint(action, key)]
    if len(hinted) == 1:
        return hinted[0]
    if len(candidates) == 1:
        return candidates[0]
    if hinted:
        return None
    return None


_COMPONENT_PATTERNS = [
    (r"^(play|playbutton|play_button|start|startbutton|playtoggle)$", "play"),
    (r"^(cue|cuebutton|cue_button|cueToggle)$", "cue"),
    (r"^(sync|syncbutton|sync_button|synctoggle|beatsync)$", "sync"),
    (r"^(load|loadbutton|load_button)$", "load"),
    (r"^(slip|slipbutton|slip_button|sliptoggle)$", "slip"),
    (r"^(reverse|reversebutton|rev)$", "reverse"),
    (r"^(pfl|pflbutton|pfl_button|headphone|headbutton|headphonebutton)$", "channel_cue"),
    (r"^(crossfader|xfader|crossfaderinput)$", "crossfader"),
    (r"^(beatjumpforward|beatjump_forward|jumpforward|forward)$", "beatjump_forward"),
    (r"^(beatjumpback|beatjumpbackward|beatjump_back|jumpback|backward|back)$", "beatjump_back"),
    (r"^(pitchbendplus|pitchbendup|pitch_bend_up|nudge_forward)$", "nudge_forward"),
    (r"^(pitchbendminus|pitchbenddown|pitch_bend_down|nudge_back)$", "nudge_back"),
    (r"^(volume|volumeknob|volume_knob|fader|channelvolume)$", "channel_fader"),
    (r"^(gain|gainknob|pregain|trim)$", "channel_gain"),
    (r"^(filter|filterknob|filterlow|filtermid|filterhigh)$", "eq_filter"),
    (r"^(eq[lmh]|eqlow|eqmid|eqhigh|low|mid|high)$", "eq"),
    (r"^(rate|pitch|pitchfader|pitch_fader|ratefader|rate_fader|tempo|tempofader)$", "pitch"),
    (r"^(loop|loopbutton|loop_button|loopin|loopout|loop_in|loop_out|loopreloop|reloop)$", "loop"),
]


def _component_action(key: str, group: str, organ: str) -> str | None:
    """Map a component-style key (…playButton.input, …hotcues[2].input) from its own name."""
    if ".input" not in key and ".output" not in key and ".midi" not in key:
        return None
    while key.endswith((".input", ".output", ".midi", ".inputMSB", ".inputLSB")):
        key = key.rsplit(".", 1)[0]
    leaf = re.split(r"\.", key)[-1]
    index_match = re.search(r"\[(\d+)\]$", leaf)
    index = int(index_match.group(1)) if index_match else None
    leaf_name = re.sub(r"\[\d+\]$", "", leaf).lower()

    deck = None
    deck_match = re.search(r"decks?\[(\d+)\]", key, re.I)
    if deck_match:
        deck = deck_letter(int(deck_match.group(1)) + 1)
    if deck is None:
        group_match = re.match(r"^\[Channel([1-4])\]$", group)
        if group_match:
            deck = deck_letter(int(group_match.group(1)))
    if deck is None:
        return None

    if leaf_name in ("hotcue", "hotcues", "hotcuebutton", "hotcuebuttons", "hotcuepad", "hotcuespad", "pad"):
        if index is None:
            index_match2 = re.search(r"hotcue[s]?[_-]?(\d+)", key, re.I)
            index = int(index_match2.group(1)) if index_match2 else None
        if leaf_name == "pad":
            return None
        if index is not None and 1 <= index <= 8:
            return f"deck_{deck}.hotcue_{index}"
    if leaf_name.startswith("hotcue") and index is not None and 1 <= index <= 8:
        return f"deck_{deck}.hotcue_{index}"

    for pattern, category in _COMPONENT_PATTERNS:
        if re.match(pattern, leaf_name):
            if category == "channel_fader":
                return f"channel_fader_{deck}"
            if category == "channel_gain":
                return f"channel_gain_{deck}"
            if category == "channel_cue":
                return f"channel_cue_{deck}"
            if category == "crossfader":
                return "crossfader"
            if category == "eq":
                return None
            if category == "eq_filter":
                return None
            if category == "beatjump_forward":
                return f"deck_{deck}.beatjump_forward"
            if category == "beatjump_back":
                return f"deck_{deck}.beatjump_back"
            if category == "nudge_forward":
                return f"deck_{deck}.nudge_forward"
            if category == "nudge_back":
                return f"deck_{deck}.nudge_back"
            return f"deck_{deck}.{category}"
    return None


def deck_letter(number: int) -> str | None:
    return {1: "a", 2: "b", 3: "c", 4: "d"}.get(number)


def map_control(group: str, key: str) -> str | None:
    """Mixxx engine control (group, key) → our Action spelling, or None when we have no such action."""
    match = re.match(r"^\[Channel([1-4])\]$", group)
    if match:
        deck = deck_letter(int(match.group(1)))
        simple = {
            "play": f"deck_{deck}.play",
            "start": f"deck_{deck}.play",
            "start_stop": f"deck_{deck}.play",
            "start_play": f"deck_{deck}.play",
            "cue_default": f"deck_{deck}.cue",
            "cue_set": f"deck_{deck}.cue",
            "sync_enabled": f"deck_{deck}.sync",
            "beatsync": f"deck_{deck}.sync",
            "sync_leader": f"deck_{deck}.master",
            "reverse": f"deck_{deck}.reverse",
            "reverseroll": f"deck_{deck}.reverse",
            "slip_enabled": f"deck_{deck}.slip",
            "loop_in": f"deck_{deck}.loop",
            "loop_out": f"deck_{deck}.loop",
            "loop_enabled": f"deck_{deck}.loop",
            "reloop_exit": f"deck_{deck}.loop",
            "reloop_toggle": f"deck_{deck}.loop",
            "reloop_andstop": f"deck_{deck}.loop",
            "beatloop_activate": f"deck_{deck}.loop",
            "fwd": f"deck_{deck}.beatjump_forward",
            "back": f"deck_{deck}.beatjump_back",
            "beatjump_forward": f"deck_{deck}.beatjump_forward",
            "beatjump_backward": f"deck_{deck}.beatjump_back",
            "rate": f"deck_{deck}.pitch",
            "rate_temp_up": f"deck_{deck}.nudge_forward",
            "rate_temp_down": f"deck_{deck}.nudge_back",
            "rate_perm_up": f"deck_{deck}.nudge_forward",
            "rate_perm_down": f"deck_{deck}.nudge_back",
            "volume": f"channel_fader_{deck}",
            "pregain": f"channel_gain_{deck}",
            "filterLow": f"channel_eq_low_{deck}",
            "filterMid": f"channel_eq_mid_{deck}",
            "filterHigh": f"channel_eq_high_{deck}",
            "pfl": f"channel_cue_{deck}",
            "jog": f"deck_{deck}.jog",
            "LoadSelectedTrack": f"deck_{deck}.load",
        }
        if key in simple:
            return simple[key]
        hotcue = re.match(r"^hotcue_([1-8])_activate$", key)
        if hotcue:
            return f"deck_{deck}.hotcue_{hotcue.group(1)}"
        beatjump = re.match(r"^beatjump_\d+_(forward|backward)$", key)
        if beatjump:
            return f"deck_{deck}.beatjump_{'forward' if beatjump.group(1) == 'forward' else 'back'}"
        if re.match(r"^beatlooproll_(?:\d+(?:\.\d+)?_)?(?:toggle|activate)$", key) or re.match(
            r"^beatloop_(?:\d+(?:\.\d+)?_)?(?:toggle|activate)$", key
        ) or re.match(r"^beatloop_(?:\d+(?:\.\d+)?)$", key):
            return f"deck_{deck}.loop"
        return None
    if group == "[Master]":
        return {
            "crossfader": "crossfader",
            "volume": "master_gain",
            "gain": "master_gain",
            "headVolume": "cue_gain",
            "headGain": "cue_gain",
            "headMix": "cue_mix",
        }.get(key)
    if group in ("[Playlist]", "[Library]") and key in ("SelectTrackKnob", "MoveVertical"):
        return "browser_step"
    return None


def parse_organ(status: str, midino: str) -> str | None:
    try:
        raw_status = int(status, 0)
        number = int(midino, 0)
    except ValueError:
        return None
    channel = (raw_status & 0x0F) + 1
    kind = raw_status & 0xF0
    if kind in (0x80, 0x90):
        if not 0 <= number <= 127:
            return None
        return f"midi.ch{channel}.note.{number}"
    if kind == 0xB0:
        if not 0 <= number <= 127:
            return None
        return f"midi.ch{channel}.cc.{number}"
    if kind == 0xC0:
        if not 0 <= number <= 127:
            return None
        return f"midi.ch{channel}.pc.{number}"
    if kind == 0xE0:
        return f"midi.ch{channel}.pb"
    return None



# ---------------------------------------------------------------------------------------------------------------
# LED facts: declarative <outputs> and static callbacks of Mixxx scripts. Only states our Event vocabulary has are
# taken; a message whose status/control is an expression, a colour table or a banked timer is skipped rather than
# guessed. No JS code or table is copied into the profiles.

OUTPUT_CONTROL_EVENTS = {
    "play_indicator": "playing",
    "play": "playing",
    "pfl": "monitoring",
    "sync_enabled": "synced",
    "sync_leader": "master",
    "reverse": "reversed",
    "slip_enabled": "slipped",
    "loop_enabled": "loop",
    "beatloop_1_enabled": "loop",
    "beatloop_2_enabled": "loop",
    "beatloop_4_enabled": "loop",
    "beatloop_8_enabled": "loop",
    "end_of_track": "end_warning",
    "cue_indicator": "paused",
    "track_loaded": "loaded",
    "loop_mode": "loop_mode",
    "metronome": "metronome",
    "analyzing": "analyzing",
    "fx_enabled": "fx",
    "effect_enabled": "fx",
}

# Continuous outputs: the state is a ratio 0..1 and the profile line value is `level`.
OUTPUT_VALUE_EVENTS = {
    "vu_meter": "vu",
    "peak_indicator": "vu",
    "playposition": "position",
}


def output_event(group: str, key: str) -> str | None:
    """Mixxx output control → our Event name, or None when the state is not in our vocabulary."""
    match = re.match(r"^\[Channel([1-4])\]$", group)
    if not match:
        return None
    if key.startswith("hotcue_") and key.endswith(("_enabled", "_status")):
        slot = key.split("_")[1]
        if slot.isdigit() and 1 <= int(slot) <= 8:
            return f"hotcue_{slot}_{deck_letter(int(match.group(1)))}"
    what = OUTPUT_CONTROL_EVENTS.get(key)
    if not what:
        return None
    return f"{what}_{deck_letter(int(match.group(1)))}"


def output_value_event(group: str, key: str) -> str | None:
    """Mixxx continuous output control -> our value event name, or None outside the deck groups."""
    match = re.match(r"^\[Channel([1-4])\]$", group)
    if not match:
        return None
    what = OUTPUT_VALUE_EVENTS.get(key)
    if not what:
        return None
    return f"{what}_{deck_letter(int(match.group(1)))}"


def parse_output_organ_short(status: str, midino: str) -> str | None:
    """Output status/control → short lamp organ (`ch1.note.60` / `ch1.cc.7`), only 0x90 and 0xB0."""
    try:
        raw_status = int(status, 0)
        number = int(midino, 0)
    except (TypeError, ValueError):
        return None
    if not 0 <= number <= 127:
        return None
    channel = (raw_status & 0x0F) + 1
    kind = raw_status & 0xF0
    if kind == 0x90:
        return f"ch{channel}.note.{number}"
    if kind == 0xB0:
        return f"ch{channel}.cc.{number}"
    return None


def _output_on_off(output) -> tuple[int, int] | None:
    """The on/off values an output asks for; missing fields mean our default 127/0."""
    values = []
    for tag, default in (("on", 0x7F), ("off", 0x00)):
        text = output.findtext(tag)
        if text is None:
            values.append(default)
            continue
        try:
            value = int(text, 0)
        except ValueError:
            return None
        if not 0 <= value <= 127:
            return None
        values.append(value)
    return values[0], values[1]


def _xml_output_rules(path: str, root) -> list[tuple[str, str, int, int]]:
    rules = []
    for output in root.findall(".//outputs/output"):
        group = (output.findtext("group") or "").strip()
        key = (output.findtext("key") or "").strip()
        event = output_event(group, key)
        if not event:
            continue
        organ = parse_output_organ_short(
            (output.findtext("status") or "").strip(), (output.findtext("midino") or "").strip()
        )
        values = _output_on_off(output)
        if not organ or values is None:
            continue
        rules.append((organ, event, values[0], values[1]))
    return rules


def _xml_value_rules(path: str, root) -> list[tuple[str, str]]:
    """Declarative continuous outputs (VU, position) as (short organ, value_event) facts."""
    rules = []
    for output in root.findall(".//outputs/output"):
        group = (output.findtext("group") or "").strip()
        key = (output.findtext("key") or "").strip()
        event = output_value_event(group, key)
        if not event:
            continue
        organ = parse_output_organ_short(
            (output.findtext("status") or "").strip(),
            (output.findtext("midino") or "").strip(),
        )
        if organ:
            rules.append((organ, event))
    return rules


def _script_texts(xml_path: str, root) -> list[str]:
    base = os.path.dirname(xml_path)
    texts = []
    for entry in root.findall(".//scriptfiles/file"):
        filename = entry.get("filename")
        if not filename or not filename.lower().endswith(".js"):
            continue
        for candidate in (os.path.join(base, filename), os.path.join(base, os.path.basename(filename))):
            if os.path.exists(candidate):
                try:
                    raw = open(candidate, encoding="utf-8", errors="replace").read()
                except OSError:
                    break
                texts.append(_strip_js_comments(raw))
                break
    return texts


def _js_output_rules(xml_path: str, root, functions: dict[str, str]) -> list[tuple[str, str]]:
    """Static LED facts: a connected control callback that sends one literal short MIDI message."""
    rules = []
    for text in _script_texts(xml_path, root):
        for match in re.finditer(
            r'''engine\.(?:connectControl|makeConnection)\s*\(\s*["']([^"']+)["']\s*,\s*["']([^"']+)["']\s*,'''
            r'''\s*(?:["']([^"']+)["']|([A-Za-z_$][\w$.]*))''',
            text,
        ):
            event = output_event(match.group(1), match.group(2))
            if not event:
                continue
            callback = match.group(3) or match.group(4)
            body = functions.get(callback)
            if not body:
                continue
            expanded = _expand_body(body, functions, depth=2)
            for send in re.finditer(
                r"midi\.sendShortMsg\s*\(\s*(0x[0-9a-fA-F]+|\d+)\s*,\s*(0x[0-9a-fA-F]+|\d+)\s*,",
                expanded,
            ):
                organ = parse_output_organ_short(send.group(1), send.group(2))
                if organ:
                    rules.append((organ, event))
    return rules

def slug(text: str) -> str:
    text = text.replace("&", " and ")
    cleaned = re.sub(r"[^A-Za-z0-9]+", "_", text).strip("_")
    return cleaned[:64] or "controller"


def escape(text: str) -> str:
    return text.replace("\\", "\\\\").replace('"', '\\"')


def build(mixxx_dir: str):
    files = sorted(glob.glob(os.path.join(mixxx_dir, "*.midi.xml")))
    profiles = []
    used_names: set[str] = set()
    skipped_without_bindings = []
    conflicts = 0
    output_stats = Counter()
    for path in files:
        root = ET.parse(path).getroot()
        stem = os.path.basename(path).removesuffix(".midi.xml")
        title = (root.findtext(".//info/name") or "").strip()
        if not title:
            title = os.path.basename(path).removesuffix(".midi.xml")
        bindings: dict[str, str] = {}
        js_functions = _js_functions(path, root)
        js_tables = _js_control_tables(path, root)
        js_button_maps = _js_button_maps(path, root)
        pair14_msb: dict[tuple[str, str], str] = {}
        pair14_lsb: dict[tuple[str, str], str] = {}
        for control in root.findall(".//controls/control"):
            group = (control.findtext("group") or "").strip()
            key = (control.findtext("key") or "").strip()
            status = (control.findtext("status") or "").strip()
            midino = (control.findtext("midino") or "").strip()
            if not status or not midino:
                continue
            options = control.find("options")
            tags = [child.tag.lower() for child in options] if options is not None else []
            script_bound = "script-binding" in tags
            organ_for_pair = parse_organ(status, midino)
            if organ_for_pair:
                short = organ_for_pair.removeprefix("midi.")
                if "fourteen-bit-msb" in tags:
                    pair14_msb[(group, key)] = organ_for_pair
                if "fourteen-bit-lsb" in tags:
                    pair14_lsb[(group, key)] = short
            if script_bound:
                if stem in ("Pioneer-DDJ-200", "Pioneer DDJ-200") and key in {
                    "DDJ200.volumeLSB", "DDJ200.rateLSB", "DDJ200.hotcueNClear",
                }:
                    continue
                action = script_action(stem, group, key, midino)
                organ = parse_organ(status, midino)
                if not action and organ:
                    action = _generic_script_action(
                        key, group, organ, midino, js_functions, js_tables, js_button_maps
                    )
                if not action or not organ:
                    continue
                # A level needs a continuous control (a note mapped to a fader jumps to full on a press).
                level_action = (
                    action.startswith(("channel_fader_", "channel_gain_", "channel_eq_"))
                    or action.endswith(".pitch")
                    or action in {"crossfader", "master_gain", "cue_gain", "cue_mix"}
                )
                continuous = ".cc." in organ or organ.endswith(".pb")
                if level_action and not continuous:
                    continue
            else:
                # A 14-bit pair has its own lsb control; the msb control still sends a usable 7-bit course value.
                if "fourteen-bit-lsb" in tags:
                    continue
                action = map_control(group, key)
                if not action:
                    continue
                # Relative-option encoders are only safe for directional browser actions: our profile decoder
                # interprets CC values as signed steps for those, while other actions expect absolute 0..1 levels.
                if any(tag in RELATIVE_OPTIONS for tag in tags) and action not in ("browser_step", "browser_place_step"):
                    continue
                organ = parse_organ(status, midino)
                if not organ:
                    continue
                # A level needs a continuous control: a note/PC mapped to a fader would jump to full on the press and
                # to zero on the release. Switches may sit on a CC (old Hercules/Roland presets do this).
                level_action = (
                    action.startswith(("channel_fader_", "channel_gain_", "channel_eq_"))
                    or action.endswith(".pitch")
                    or action in {"crossfader", "master_gain", "cue_gain", "cue_mix"}
                )
                continuous = ".cc." in organ or organ.endswith(".pb")
                if level_action and not continuous:
                    continue
            if organ in bindings:
                if bindings[organ] != action:
                    conflicts += 1
                continue
            bindings[organ] = action
        for pair_key, msb_organ in pair14_msb.items():
            lsb_short = pair14_lsb.get(pair_key)
            if lsb_short and msb_organ in bindings:
                bindings[f"midi.pair14.{lsb_short}"] = msb_organ
                output_stats["pair14"] += 1
        if stem in ("Pioneer-DDJ-200", "Pioneer DDJ-200"):
            for channel in (1, 2):
                for lsb, msb in ((51, 19), (32, 0)):
                    msb_organ = f"midi.ch{channel}.cc.{msb}"
                    pair_organ = f"midi.pair14.ch{channel}.cc.{lsb}"
                    if msb_organ in bindings and pair_organ not in bindings:
                        bindings[pair_organ] = msb_organ
                        output_stats["pair14"] += 1
        if not bindings:
            skipped_without_bindings.append((os.path.basename(path), title))
            continue
        # LED facts come from the preset's declarative outputs and from static callbacks in its scripts; they are
        # rows in the same profile (`midi.lights.<short-organ>.<event> = <colour>`), never actions. A lamp value the
        # preset names differently from 127/0 gets a profile palette only when every mapped output agrees; mixed
        # values are not guessed and the uniform 127/0 rows of that preset are kept alone.
        raw_xml = _xml_output_rules(path, root)
        raw_js = [(organ, event, 0x7F, 0x00) for organ, event in _js_output_rules(path, root, js_functions)]
        manual_lamps = lp8_lamp_facts(stem) + ddj200_lamp_facts(stem)
        if stem == "Akai-LPD8-RK":
            bindings["midi.lights.refresh_ms"] = "300"
            output_stats["refresh"] += 1
        for organ, event in _xml_value_rules(path, root):
            key = f"midi.lights.{organ}.{event}"
            if key in bindings:
                output_stats["duplicate"] += 1
                continue
            bindings[key] = "level"
            output_stats["value"] += 1
        candidates = raw_xml + raw_js + manual_lamps
        pairs = {(on, off) for _, _, on, off in candidates}
        if len(pairs) > 1:
            skipped_mixed = sum(1 for _, _, on, off in candidates if (on, off) != (0x7F, 0x00))
            output_stats["mixed_onoff"] += skipped_mixed
            candidates = [row for row in candidates if (row[2], row[3]) == (0x7F, 0x00)]
            pairs = {(0x7F, 0x00)}
        pair = next(iter(pairs)) if pairs else (0x7F, 0x00)
        if pairs and pair != (0x7F, 0x00):
            # Every colour name gets the profile's single on value and off gets its off value:
            # a rule in any of the 18 colours then reaches the wire as the device expects.
            for colour in LPD8_COLOURS:
                bindings[f"midi.lights.colours.{colour}"] = (
                    f"value:{pair[1]}" if colour == "off" else f"value:{pair[0]}"
                )
            output_stats["palettes"] += 1
        for source_rules, source in ((raw_xml, "xml"), (raw_js, "js"), (manual_lamps, "manual")):
            for organ, event, on, off in source_rules:
                if (on, off) != pair:
                    continue
                key = f"midi.lights.{organ}.{event}"
                if key in bindings:
                    output_stats["duplicate"] += 1
                    continue
                bindings[key] = "red/blink" if event.startswith("end_warning") else "yellow"
                output_stats[source] += 1
        output_stats["presets"] += 1
        base = slug(title)
        name = base
        suffix = 2
        while name in used_names:
            name = f"{base}_{suffix}"
            suffix += 1
        used_names.add(name)
        profiles.append((name, title, sorted(bindings.items())))
    profiles.sort(key=lambda item: item[0])
    return profiles, skipped_without_bindings, conflicts, output_stats


def render(profiles, skipped, conflicts) -> str:
    lines = [
        "//! Generated by `scripts/make-midi-profiles.py` — do not edit by hand.",
        "//!",
        "//! Source: `tmp/mixxx/res/controllers/*.midi.xml` (Mixxx, GPL-2.0-or-later) read for facts: control status",
        "//! bytes, note/CC numbers and the Mixxx engine-control name; script-bound controls are analysed as behaviour",
        "//! by hand (owner's instruction, 16.12) and expressed in our Action vocabulary, no JS is copied (ADR-0006",
        "//! п. 9, DJP-LIC-003/006). The action vocabulary and organ spelling belong to Hauler DJ. Regenerate with",
        "//! `python3 scripts/make-midi-profiles.py`.",
        "",
        f"// {len(profiles)} controllers, {sum(len(item[2]) for item in profiles)} rows "
        f"({sum(1 for item in profiles for organ, _ in item[2] if not organ.startswith('midi.lights.'))} bindings + "
        f"{sum(1 for item in profiles for organ, _ in item[2] if organ.startswith('midi.lights.'))} lamp rules); "
        f"{len(skipped)} presets carry only script-bound controls; {conflicts} conflicting rows skipped.",
        "",
        "/// One compiled-in MIDI layout.",
        "pub struct Builtin {",
        "    /// The profile's file-name-safe name (and what `--profile show --family midi --name <name>` takes).",
        "    pub name: &'static str,",
        "    /// The controller's own name from the preset.",
        "    pub title: &'static str,",
        "    /// `organ = action` rows.",
        "    pub bindings: &'static [(&'static str, &'static str)],",
        "}",
        "",
        "/// Ready profiles generated from Mixxx MIDI preset facts.",
        "pub static MIDI_PROFILES: &[Builtin] = &[",
    ]
    for name, title, bindings in profiles:
        lines.append("    Builtin {")
        lines.append(f'        name: "{escape(name)}",')
        lines.append(f'        title: "{escape(title)}",')
        lines.append("        bindings: &[")
        for organ, action in bindings:
            lines.append(f'            ("{escape(organ)}", "{escape(action)}"),')
        lines.append("        ],")
        lines.append("    },")
    lines.append("];")
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mixxx", default=os.path.join(ROOT, "tmp/mixxx/res/controllers"))
    parser.add_argument("--out", default=os.path.join(ROOT, "crates/dj-profiles/src/midi_builtin.rs"))
    args = parser.parse_args()
    profiles, skipped, conflicts, output_stats = build(args.mixxx)
    with open(args.out, "w", encoding="utf-8") as handle:
        handle.write(render(profiles, skipped, conflicts))
    total = sum(len(item[2]) for item in profiles)
    lamps = sum(1 for item in profiles for organ, _ in item[2] if organ.startswith("midi.lights."))
    print(f"profiles: {len(profiles)} controllers, {total} rows ({total - lamps} bindings + {lamps} lamp rules)")
    print(
        f"lamp facts: xml {output_stats['xml']}, js {output_stats['js']}, manual {output_stats['manual']}, "
        f"value {output_stats['value']}, pair14 {output_stats['pair14']}, refresh {output_stats['refresh']}, "
        f"palettes {output_stats['palettes']}, mixed_onoff skipped {output_stats['mixed_onoff']}, "
        f"duplicates {output_stats['duplicate']}"
    )
    print(f"skipped script-only presets: {len(skipped)}")
    print(f"conflicting rows skipped: {conflicts}")
    if skipped:
        print("script-only:", ", ".join(title for _file, title in skipped))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
