#!/usr/bin/env bash
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dist="${DJ_WIN_DIST:-$repo/dist/windows}"
out="${DJ_MSIX_OUT:-$repo/dist/msix}"
stage="${DJ_MSIX_STAGE:-$repo/.cache/msix-stage}"
version="$(grep -m1 '^version' "$repo/Cargo.toml" | cut -d'"' -f2)"
msix_version="${MSIX_VERSION:-$version.0}"
identity="${MSIX_IDENTITY_NAME:-}"
publisher="${MSIX_PUBLISHER:-}"
publisher_display="${MSIX_PUBLISHER_DISPLAY_NAME:-Hauler DJ}"
usage() { cat <<'USAGE'
scripts/windows-msix.sh [--stage|--pack|--clean]
  --stage  assemble and validate the MSIX staging directory only
  --pack   assemble staging and invoke makeappx (default)
  --clean  remove local staging and output MSIX files
Required: MSIX_IDENTITY_NAME and MSIX_PUBLISHER from Partner Center.
Optional: MSIX_PUBLISHER_DISPLAY_NAME, MSIX_VERSION, DJ_WIN_DIST, DJ_MSIX_OUT, DJ_MSIX_STAGE.
USAGE
}
mode="pack"
case "${1:-}" in --stage|--pack) mode="${1#--}" ;; --clean) rm -rf "$stage" "$out"; exit 0 ;; -h|--help) usage; exit 0 ;; "") ;; *) usage >&2; exit 2 ;; esac
if [ "$mode" = pack ] && ! command -v makeappx >/dev/null 2>&1; then echo "windows-msix: makeappx is required for --pack; use --stage on Linux or run on Windows SDK" >&2; exit 2; fi
[ -n "$identity" ] || { echo "windows-msix: set MSIX_IDENTITY_NAME from Partner Center" >&2; exit 2; }
[ -n "$publisher" ] || { echo "windows-msix: set MSIX_PUBLISHER from Partner Center" >&2; exit 2; }
for f in hauler-dj.exe dj-engine.exe dj-ui.exe; do [ -f "$dist/$f" ] || { echo "windows-msix: missing $dist/$f; run scripts/windows.sh --all" >&2; exit 1; }; done
case "$msix_version" in *.*.*.*) ;; *) echo "windows-msix: MSIX_VERSION must have four numeric parts, got $msix_version" >&2; exit 2 ;; esac
rm -rf "$stage"; mkdir -p "$stage/Assets"
( cd "$dist" && tar --exclude='*.zip' --exclude='*.msi' -cf - . ) | ( cd "$stage" && tar -xf - )
rm -f "$stage/AppxManifest.xml"
cp "$repo/assets/icons/hauler-dj-32.png" "$stage/Assets/Square44x44Logo.png"
cp "$repo/assets/icons/hauler-dj-128.png" "$stage/Assets/Square150x150Logo.png"
cp "$repo/assets/icons/hauler-dj-128.png" "$stage/Assets/StoreLogo.png"
CARGO_VERSION="$version" MSIX_VERSION="$msix_version" MSIX_IDENTITY_NAME="$identity" MSIX_PUBLISHER="$publisher" MSIX_PUBLISHER_DISPLAY_NAME="$publisher_display" nix shell nixpkgs#python3 --command python3 "$repo/scripts/msix_manifest.py" "$repo/packaging/msix/AppxManifest.xml.in" "$stage/AppxManifest.xml"
for f in hauler-dj.exe dj-engine.exe dj-ui.exe qt.conf; do [ -f "$stage/$f" ] || { echo "windows-msix: staging is missing $f" >&2; exit 1; }; done
printf 'staged: %s
' "$stage"
[ "$mode" = stage ] && exit 0
mkdir -p "$out"; package="$out/Hauler-DJ-$version-x64.msix"; rm -f "$package"
makeappx pack /d "$stage" /p "$package" /o
[ -s "$package" ] || { echo "windows-msix: makeappx produced no package" >&2; exit 1; }
printf 'package: %s
sha256: ' "$package"; sha256sum "$package" | cut -d' ' -f1
