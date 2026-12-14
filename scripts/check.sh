#!/usr/bin/env bash
# Full local gate: rust (fmt/clippy/test), docs (traceability), UI build + smoke.
# Re-enters the flake dev shell when it is not active yet.
#
# Every step runs to the end: a red step is named and kept, and the run goes on to the next one. A
# gate that stops at the first red costs a whole cycle per fault, and the owner reads the list, not
# the first line (owner's request, 10.12).
set -uo pipefail
cd "$(dirname "$0")/.."

if [ -z "${DJ_PLATFORM_DEVSHELL:-}" ]; then
  # Plain `nix develop` uses the git tree, so the ignored target/ is not copied into the
  # nix store (a path: reference copies it and then fails on files owned by another uid).
  exec nix develop --command bash "$0" "$@"
fi

failed=()
passed=0
step() {
  local name="$1"
  shift
  echo
  echo "== $name"
  if "$@"; then
    passed=$((passed + 1))
  else
    local code=$?
    failed+=("$name (exit $code)")
    echo "check.sh: $name failed (exit $code), going on" >&2
  fi
}

step fixtures        bash scripts/check-fixtures.sh
step rust            bash scripts/check-rust.sh
step docs            bash scripts/check-docs.sh
step launcher        bash scripts/launcher-check.sh
step device-choice   bash scripts/device-choice-check.sh
step smoke           bash scripts/ui.sh --smoke
step stem-check      bash scripts/ui.sh --stem-check
step engine-check    bash scripts/ui.sh --engine-check
step curve           bash scripts/curve-check.sh
step fx              bash scripts/fx-check.sh
step fx-fingerprints bash scripts/fx-fingerprints.sh
step controller      bash scripts/controller-check.sh
step cue-hardware    bash scripts/cue-hardware-check.sh

echo
if [ "${#failed[@]}" -eq 0 ]; then
  echo "check.sh: all gates passed (${passed} steps)"
else
  echo "check.sh: ${passed} steps passed, ${#failed[@]} failed:" >&2
  for one in "${failed[@]}"; do
    echo "  RED $one" >&2
  done
  exit 1
fi
