#!/usr/bin/env bash
# The catalogue's own fingerprints: every kind's latency, tail and peak, measured offline and compared with the numbers
# recorded in `fixtures/fx/fingerprints.json` (owner's plan, Task 4).
#
# This is not `fx-check.sh`: that one is about a deck's chosen unit surviving a restart. This one is about the DSP — a
# change that moves an effect's timing has to be seen and recorded (`--fx-fingerprints --update`), not discovered on the
# stand.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/link-features.sh
link_flags="$(engine_link_flags)"

engine="${DJ_ENGINE:-${CARGO_TARGET_DIR:-$HOME/.cache/dj-platform-target}/release/dj-engine}"
if [ ! -x "$engine" ]; then
    cargo build --release $link_flags -p dj-engine >/dev/null
fi

"$engine" --fx-fingerprints
