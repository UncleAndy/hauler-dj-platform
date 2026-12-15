#!/usr/bin/env python3
"""Generate the built-in MIDI profiles from Mixxx preset *facts*.

Reads every ``*.midi.xml`` preset in ``tmp/mixxx/res/controllers`` (the owner's local copy of Mixxx) and writes
``crates/dj-profiles/src/midi_builtin.rs``: one ready profile per controller whose XML carries declarative
(engine-control) bindings.

Clean-room boundary (ADR-0006 п. 9): only the XML facts are read — which control number/status belongs to which
Mixxx engine control. No JavaScript is read, parsed or translated, and no script-bound control is guessed: those
controls carry a script function name as their key, and turning that into behaviour would be translating GPL code.
The action vocabulary and the MIDI organ spelling are ours (``dj-controller-core``), so the output is a table of
facts in our format, not a copy of a Mixxx mapping file.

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
# 0…1 value and our relative decoder only exists for directional (`browser_step`) actions, so such a control is
# skipped rather than mapped to a door that jumps around.
RELATIVE_OPTIONS = {"rot64", "rot64fast", "spread64", "selectknob", "diff", "hercjogfast"}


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
        if re.match(r"^beatloop_(?:\d+(?:\.\d+)?_)?(?:toggle|activate)$", key) or re.match(
            r"^beatloop_(?:\d+(?:\.\d+)?)$", key
        ):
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
    if group == "[Playlist]" and key == "SelectTrackKnob":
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
    for path in files:
        root = ET.parse(path).getroot()
        title = (root.findtext(".//info/name") or "").strip()
        if not title:
            title = os.path.basename(path).removesuffix(".midi.xml")
        bindings: dict[str, str] = {}
        for control in root.findall(".//controls/control"):
            group = (control.findtext("group") or "").strip()
            key = (control.findtext("key") or "").strip()
            status = (control.findtext("status") or "").strip()
            midino = (control.findtext("midino") or "").strip()
            if not status or not midino:
                continue
            options = control.find("options")
            tags = [child.tag.lower() for child in options] if options is not None else []
            # Script-bound: the key is a function name in JS; we do not translate GPL script logic.
            if "script-binding" in tags:
                continue
            if any(tag in RELATIVE_OPTIONS for tag in tags):
                continue
            # A 14-bit pair has its own lsb control; the msb control still sends a usable 7-bit course value.
            if "fourteen-bit-lsb" in tags:
                continue
            action = map_control(group, key)
            if not action:
                continue
            organ = parse_organ(status, midino)
            if not organ:
                continue
            # A level needs a continuous control: a note/PC mapped to a fader would jump to full on the press and to
            # zero on the release. A switch on a CC would toggle on every crossing of the half-way point.
            level_action = (
                action.startswith(("channel_fader_", "channel_gain_", "channel_eq_"))
                or action.endswith(".pitch")
                or action in {"crossfader", "master_gain", "cue_gain", "cue_mix"}
            )
            continuous = ".cc." in organ or organ.endswith(".pb")
            if level_action != continuous:
                continue
            if organ in bindings:
                if bindings[organ] != action:
                    conflicts += 1
                continue
            bindings[organ] = action
        if not bindings:
            skipped_without_bindings.append((os.path.basename(path), title))
            continue
        base = slug(title)
        name = base
        suffix = 2
        while name in used_names:
            name = f"{base}_{suffix}"
            suffix += 1
        used_names.add(name)
        profiles.append((name, title, sorted(bindings.items())))
    profiles.sort(key=lambda item: item[0])
    return profiles, skipped_without_bindings, conflicts


def render(profiles, skipped, conflicts) -> str:
    lines = [
        "//! Generated by `scripts/make-midi-profiles.py` — do not edit by hand.",
        "//!",
        "//! Source: `tmp/mixxx/res/controllers/*.midi.xml` (Mixxx, GPL-2.0-or-later) read for XML facts only:",
        "//! control status bytes, note/CC numbers and the Mixxx engine-control name. No JavaScript and no script-bound",
        "//! controls are read or translated (ADR-0006 п. 9, DJP-LIC-003/006); the action vocabulary and organ spelling",
        "//! belong to Hauler DJ. Regenerate with `python3 scripts/make-midi-profiles.py`.",
        "",
        f"// {len(profiles)} controllers, {sum(len(item[2]) for item in profiles)} bindings; "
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
    profiles, skipped, conflicts = build(args.mixxx)
    with open(args.out, "w", encoding="utf-8") as handle:
        handle.write(render(profiles, skipped, conflicts))
    total = sum(len(item[2]) for item in profiles)
    print(f"profiles: {len(profiles)} controllers, {total} bindings")
    print(f"skipped script-only presets: {len(skipped)}")
    print(f"conflicting rows skipped: {conflicts}")
    if skipped:
        print("script-only:", ", ".join(title for _file, title in skipped))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
