# Controller hotspot layouts

One JSON per controller picture embedded at build time (39 files, 5043 positions).
Format:

```json
{
  "controller": "Hercules_DJControl_Inpulse_500.midi.xml",
  "image": "hercules_djcontrol_inpulse_500",
  "positions": {
    "note:1:7": { "x": 0.03, "y": 0.04, "w": 0.032, "h": 0.027 }
  }
}
```

Coordinates are normalised to the painted picture area (`0..1`), with `x/y` the top-left of the
hotspot. Keys are the emulator's MIDI address ids (`note:<ch>:<n>`, `cc:<ch>:<n>`, `pc:...`, `pb:...`).

How the positions were derived (Mixxx XML has no geometry):

- SVG drawings/labels: direct `<text>` extraction with SVG transforms, plus OCR (Tesseract TSV)
  on the rendered picture for outlined labels and raster images.
- Raster/vector geometry: connected components of fill colours plus Hough circles to find button,
  knob and fader-like shapes.
- Semantic matching: XML `<description>`/`<key>` tokens are matched to picture labels (including
  side awareness from `left/right` and `Deck/Channel` numbers), and matched controls snap to the
  nearest shape of the same kind; unmatched controls are placed on detected shapes of the same kind
  and side.

Limits: XML does not name physical coordinates, images without labels (some script-only presets)
fall back to detected shapes by kind/side, and several MIDI variants of one physical control share
one hotspot. Use `--layout <file>` to override a controller, or regenerate with the image analysis
pipeline when a better picture becomes available.


## Verified controller: Pioneer DDJ-400

`pioneer_ddj_400.json` is the pilot for the high-quality reference cycle: its coordinates were
measured from the official Quick Start Guide part diagram and a clean 900px top-view photo,
cross-checked against the manual front-panel drawing, and paired with the locally authored vector
illustration `../assets/pioneer_ddj_400.svg`. All 215 MIDI addresses of the Mixxx DDJ-400 mapping
are bound (see `../assets/README.md` for sources and binding details).

Optional `"virtualControls"` array (used by DDJ-400 for hardware-only `HEADPHONES MIXING` and
`MASTER LEVEL` knobs) adds local-only UI controls without a MIDI address:
`{id, label, kind, group, detail, address, x, y, w, h}`. The model marks them `localControl`;
dragging them updates only the local value and never emits MIDI.

## Verified controller: Pioneer DDJ-200

`pioneer_ddj_200.json` maps all **80** MIDI addresses of `Pioneer DDJ-200.midi.xml` onto the
picture fetched at build time from the Mixxx manual (`pioneer_ddj_200.svg`, 530.15×292.19 viewBox).
Coordinates were measured from the rendered drawing rather than guessed from XML descriptions:

- each deck has a jog wheel (outer ring = Seek `cc 0x29`, inner platter = Jog `cc 0x21` / Scratch
  `cc 0x22` / Touch `note 0x36`), four columns × two rows of hotcue pads (pads 1–4 top row,
  5–8 bottom row; the Shift/clear notes share the pads), two round PLAY/CUE buttons, a small
  SHIFT button, the BEAT SYNC button (BPM tap shares it), PFL and the vertical tempo fader;
- the centre mixer has HIGH/MID/LOW/CFX knobs and a channel fader per channel, the headMix
  button (Shift variant = four-deck mode), the two CUE buttons, the Auto DJ / fade buttons and
  the horizontal crossfader;
- no virtual controls are needed: every drawn control carries an XML address except the
  hardware-only TEMPO RANGE buttons, which stay picture-only.

The DDJ-200 preset combines volume and tempo as script-level 14-bit pairs (`...MSB` / `...LSB`);
both halves share the fader hotspot and the emulator pairs them by the shared group/description.
Its LEDs are driven by script callbacks (the XML `<outputs>` are commented out), so the profile's
lamp rules come from the hand-translated behaviour facts in `scripts/make-midi-profiles.py`.
The hardware-only TEMPO RANGE buttons have no MIDI address in the preset and stay picture-only.
