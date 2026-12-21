#!/usr/bin/env bash
# Controller support is off unless the DJ asks for it (owner's rule, 22.11).
#
# The rule has three halves, and all three are checked here against the real binaries: a fresh settings file has the
# feature off; the service, asked to run, says so and leaves successfully without opening a device; and when the file
# turns it on the service goes looking. The last step turns it back off, because a check must not leave the machine
# in the state it was testing.
set -euo pipefail
cd "$(dirname "$0")/.."

repo="$(pwd)"
. scripts/link-features.sh
link_flags="$(engine_link_flags)"
target="${CARGO_TARGET_DIR:-$repo/target}/release"
service="${DJ_CONTROLLER:-$target/dj-controller}"
engine="${DJ_ENGINE:-$target/dj-engine}"

if [ ! -x "$service" ]; then
    cargo build --release -p dj-controller >/dev/null
fi
if [ ! -x "$engine" ]; then
    cargo build --release $link_flags -p dj-engine >/dev/null
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
export XDG_CONFIG_HOME="$work/config"
export XDG_DATA_HOME="$work/data"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"

fail() {
    printf 'controller-check: %s\n' "$1" >&2
    exit 1
}

# 1. A machine that has never seen a controller: the setting is off and the service does nothing at all.
value="$("$engine" --get-config controller.enabled 2>/dev/null || true)"
if [ -n "$value" ] && [ "$value" != "false" ]; then
    fail "a fresh settings file says controller.enabled=$value, and it has to be false"
fi
off="$("$service" --status)"
case "$off" in
    *"controller support is off"*) ;;
    *) fail "with nothing set, the service did not report itself as off: $off" ;;
esac

# 2. The switch is the only thing that decides: with it on, the service looks for a device and says what it found.
"$engine" --set-config controller.enabled=true >/dev/null
"$engine" --set-config-string controller.driver=s4mk3 >/dev/null
on="$("$service" --status)"
case "$on" in
    *"controller support is on"*) ;;
    *) fail "with the setting on, the service did not start looking: $on" ;;
esac
case "$on" in
    *"HID nodes"*) ;;
    *) fail "the service did not say how many nodes it found: $on" ;;
esac

# 3. And back off: the same binary stops doing anything again, without a restart dance.
"$engine" --set-config controller.enabled=false >/dev/null
back="$("$service" --status)"
case "$back" in
    *"controller support is off"*) ;;
    *) fail "with the setting off again, the service kept going: $back" ;;
esac

# 4. Nothing is sent to a device in any of this: the capture mode refuses before it opens a node, and says why.
capture="$("$service" --capture "$work/reports.txt" 2>&1 || true)"
case "$capture" in
    *"controller support is off"*) ;;
    *) fail "capture did not stop at the switch: $capture" ;;
esac
if [ -s "$work/reports.txt" ]; then
    fail "a capture file was written while controller support was off"
fi

# 5. The other half of the path, end to end without a device: a file of control events goes through the binding
#    table into a real engine, and the engine's own answers are the witness. This is what a controller adds bytes to —
#    nothing else in the chain is new when the hardware arrives.
"$engine" --set-config controller.enabled=true >/dev/null
engine_socket="$work/engine.sock"
"$engine" --null-sink --socket "$engine_socket" --block 256 >/dev/null 2>&1 &
replay_engine=$!
for _ in $(seq 1 100); do
    [ -S "$engine_socket" ] && break
    sleep 0.05
done
printf 'deck_b.sync=1\nwheel_left=1.5\n' >"$work/events.txt"
replayed="$("$service" --replay "$work/events.txt" --engine "$engine_socket" 2>&1 || true)"
kill "$replay_engine" 2>/dev/null || true
wait "$replay_engine" 2>/dev/null || true
case "$replayed" in
    *"deck_b.sync → Applied"*) ;;
    *) fail "the command never reached the engine: $replayed" ;;
esac
case "$replayed" in
    *"wheel_left=1.5 asks for nothing the engine knows"*) ;;
    *) fail "an event the table does not know was not said out loud: $replayed" ;;
esac

# 6. And with the switch off the same replay sends nothing at all.
"$engine" --set-config controller.enabled=false >/dev/null
quiet="$("$service" --replay "$work/events.txt" --engine "$engine_socket" 2>&1 || true)"
case "$quiet" in
    *"controller support is off"*) ;;
    *) fail "a replay ran while the controller was off: $quiet" ;;
esac

# 7. The screens are drawn without the device and without the switch: that is how the design is looked at before
# anything is sent, so it has to keep working with controller support off.
"$engine" --set-config controller.enabled=false >/dev/null
preview="$work/screen.ppm"
"$service" --screen-preview "$preview" --panel left > "$work/preview.log" 2>&1 || {
  fail "the screen preview failed with controller support off: $(cat "$work/preview.log")"
}
case "$(cat "$work/preview.log")" in
  *"153620 bytes as a frame"*) ;;
  *) fail "the preview does not report a full-screen frame: $(cat "$work/preview.log")" ;;
esac
size="$(wc -c < "$preview")"
[ "$size" -eq 230415 ] || fail "the preview is $size bytes, not a 320x240 PPM (230415)"

# 8. The sweep of the lights report prints the frames it would send, and sends nothing: that is the half of it that
# needs neither a device nor the switch. The other half — which byte lights which control — is answered by a person
# watching the controller, so it must not be pretended here.
sweep="$("$service" --lights-sweep --from 10 --to 12 --colour 4 2>&1 || true)"
case "$sweep" in
  *"nothing is sent without --send"*) ;;
  *) fail "the dry sweep does not say it is dry: $sweep" ;;
esac
case "$sweep" in
  *"byte 10: report 128 body 94 byte 10 = 4"*) ;;
  *) fail "the sweep does not name the byte it would light: $sweep" ;;
esac
case "$sweep" in
  *"3 reports, 95 bytes each on the wire"*) ;;
  *) fail "the sweep counts its reports wrongly: $sweep" ;;
esac

# 9. The live lights: a playing engine, a snapshot, and a report that says what would be lit. With no controller on this
# machine the service prints instead of sending, which is exactly the half a check can see.
"$engine" --set-config controller.enabled=true >/dev/null 2>&1 || true
"$engine" --set-config-string controller.driver=s4mk3 >/dev/null 2>&1 || true
# Night mode off for this step: with it on, every lamp is painted in the resting colour, the summary prints six names in
# byte order and cuts the rest, and the PLAY button — byte 55 — is never among them. The step is about a playing deck
# lighting its own button, so the panel here is dark except for what the engines says (gate report, 25.11).
"$engine" --set-config controller.lights.night=false >/dev/null 2>&1 || true
show_socket="$work/show.sock"
"$engine" --null-sink --autoplay --seconds 8 --socket "$show_socket" >/dev/null 2>&1 &
show_pid=$!
for _ in $(seq 1 40); do [ -S "$show_socket" ] && break; sleep 0.25; done
shown="$(timeout 6 "$service" --lights-show --engine "$show_socket" 2>&1 || true)"
kill "$show_pid" 2>/dev/null || true
wait "$show_pid" 2>/dev/null || true
"$engine" --set-config controller.enabled=false >/dev/null 2>&1 || true
case "$shown" in
  *"would light"*|*"lighting the panel"*) ;;
  *) fail "the live lights said nothing about a playing engine: $shown" ;;
esac
case "$shown" in
  *"PLAY button"*) ;;
  *) fail "a playing deck did not light its PLAY button: $shown" ;;
esac

# 10. The sweep's parameters are flags of their own: `--lights-map file --from 0` has to work, because that is what a
# person types. It failed on `--from` once, after the file name.
mapdry="$("$service" --lights-map "$work/map.txt" --from 0 --to 2 2>&1 || true)"
case "$mapdry" in
  *"would write the map to"*) ;;
  *) fail "the dry map does not name the file it would write: $mapdry" ;;
esac
case "$mapdry" in
  *"would ask what lit up"*) ;;
  *) fail "the dry map does not walk its bytes: $mapdry" ;;
esac
[ ! -s "$work/map.txt" ] || fail "a dry run wrote a map file"
reordered="$("$service" --from 90 --to 91 --lights-sweep 2>&1 || true)"
case "$reordered" in
  *"2 reports"*) ;;
  *) fail "the sweep rejects its own flags in another order: $reordered" ;;
esac

# 10. A colour list that is not a list is refused with words a person can act on, before any device is touched.
bad="$("$service" --lights-colours 5 --colours "4,x" 2>&1 || true)"
case "$bad" in
  *"a colour is one byte"*) ;;
  *) fail "a broken colour list was not refused: $bad" ;;
esac

# 11. A screen taken from the live engine: the same snapshot the lights use, drawn into a picture a person can open.
screen_out="$work/live.ppm"
screen_socket="$work/screen.sock"
"$engine" --set-config controller.enabled=true >/dev/null 2>&1 || true
"$engine" --set-config-string controller.driver=s4mk3 >/dev/null 2>&1 || true
"$engine" --null-sink --autoplay --seconds 8 --socket "$screen_socket" >/dev/null 2>&1 &
screen_pid=$!
for _ in $(seq 1 40); do [ -S "$screen_socket" ] && break; sleep 0.25; done
taken="$(timeout 8 "$service" --screen-from --engine "$screen_socket" --out "$screen_out" --panel left 2>&1 || true)"
kill "$screen_pid" 2>/dev/null || true
wait "$screen_pid" 2>/dev/null || true
"$engine" --set-config controller.enabled=false >/dev/null 2>&1 || true
case "$taken" in
  *"live.ppm: A"*) ;;
  *) fail "a screen was not drawn from the engine: $taken" ;;
esac
[ -s "$screen_out" ] || fail "the screen file is empty: $taken"

printf 'controller-check: off by default, on when asked, off again; commands reach the engine and events the table does not know are named; the screen draws as a 320x240 picture with the switch off; the lights sweep prints its frames and sends nothing; the sweep takes its flags in any order; the live lights follow a playing engine\n'
