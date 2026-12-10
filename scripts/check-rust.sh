#!/usr/bin/env bash
# Rust gates: toolchain pin, formatting, clippy (-D warnings), workspace tests.
# Runs inside the flake dev shell; scripts/check.sh enters the shell for you.
#
# Each gate runs even when the one before it is red, and the list of reds comes at the end: clippy
# refusing one test file must not hide the failing tests behind it (owner's request, 10.12).
set -uo pipefail
cd "$(dirname "$0")/.."

if [ -z "${DJ_PLATFORM_DEVSHELL:-}" ]; then
  echo "warning: not inside the dev shell; run scripts/check.sh instead" >&2
fi

failed=()
gate() {
  local name="$1"
  shift
  echo "== rust: $name"
  local code=0
  "$@" || code=$?
  if [ "$code" -eq 0 ]; then
    return 0
  fi
  failed+=("$name (exit $code)")
  echo "check-rust: $name failed (exit $code), going on" >&2
  return 0
}

pin="$(sed -n 's/^channel[[:space:]]*=[[:space:]]*"\(.*\)"/\1/p' rust-toolchain.toml)"
actual="$(rustc --version | cut -d' ' -f2)"
if [ -z "$pin" ] || [ "$pin" != "$actual" ]; then
  echo "toolchain pin mismatch: rust-toolchain.toml says '$pin', rustc --version says '$actual'" >&2
  failed+=("toolchain pin ('$pin' vs '$actual')")
else
  echo "toolchain: rustc $actual (matches rust-toolchain.toml)"
fi

gate fmt    cargo fmt --all -- --check
gate clippy cargo clippy --workspace --all-targets -- -D warnings
gate tests  cargo test --workspace --no-fail-fast

if [ "${#failed[@]}" -ne 0 ]; then
  echo "check-rust: ${#failed[@]} red:" >&2
  for one in "${failed[@]}"; do
    echo "  RED $one" >&2
  done
  exit 1
fi
echo "check-rust: fmt, clippy and the workspace tests are clean"
