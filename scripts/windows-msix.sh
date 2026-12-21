#!/usr/bin/env bash
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dist="${DJ_WIN_DIST:-$repo/dist/windows}"
out="${DJ_MSIX_OUT:-$repo/dist/msix}"
stage="${DJ_MSIX_STAGE:-$repo/.cache/msix-stage}"
cache="${DJ_MSIX_TOOL_CACHE:-$repo/.cache/rubrapack}"
version="$(grep -m1 '^version' "$repo/Cargo.toml" | cut -d'"' -f2)"
msix_version="${MSIX_VERSION:-$version.0}"
identity="${MSIX_IDENTITY_NAME:-}"
publisher="${MSIX_PUBLISHER:-}"
publisher_display="${MSIX_PUBLISHER_DISPLAY_NAME:-Hauler DJ}"
usage() { cat <<'USAGE'
scripts/windows-msix.sh [--stage|--pack|--clean]
  --stage  assemble and validate the MSIX staging directory only
  --pack   assemble staging and build a Linux MSIX with pinned rubrapack (default)
  --clean  remove local staging, packager cache and output MSIX files
Required: MSIX_IDENTITY_NAME and MSIX_PUBLISHER from Partner Center.
Optional: MSIX_PUBLISHER_DISPLAY_NAME, MSIX_VERSION, DJ_WIN_DIST, DJ_MSIX_OUT, DJ_MSIX_STAGE.
Signing: MSIX_SIGN_KEY=/path/app.pfx MSIX_SIGN_PASSWORD_ENV=PFX_PASSWORD; local test: MSIX_TEST_PACKAGE=1.
USAGE
}
mode="pack"
case "${1:-}" in --stage|--pack) mode="${1#--}" ;; --clean) rm -rf "$stage" "$out" "$cache"; exit 0 ;; -h|--help) usage; exit 0 ;; "") ;; *) usage >&2; exit 2 ;; esac
[ -n "$identity" ] || { echo "windows-msix: set MSIX_IDENTITY_NAME from Partner Center" >&2; exit 2; }
[ -n "$publisher" ] || { echo "windows-msix: set MSIX_PUBLISHER from Partner Center" >&2; exit 2; }
for f in hauler-dj.exe dj-engine.exe dj-ui.exe; do [ -f "$dist/$f" ] || { echo "windows-msix: missing $dist/$f; run scripts/windows.sh --all" >&2; exit 1; }; done
case "$msix_version" in *.*.*.*) ;; *) echo "windows-msix: MSIX_VERSION must have four numeric parts, got $msix_version" >&2; exit 2 ;; esac
rm -rf "$stage"; mkdir -p "$stage/Assets"
( cd "$dist" && tar --exclude='*.zip' --exclude='*.msi' -cf - . ) | ( cd "$stage" && tar -xf - )
rm -f "$stage/AppxManifest.xml"
nix shell nixpkgs#imagemagick --command magick "$repo/assets/icons/hauler-dj-128.png" -resize 44x44\! "$stage/Assets/Square44x44Logo.png"
nix shell nixpkgs#imagemagick --command magick "$repo/assets/icons/hauler-dj-128.png" -resize 150x150\! "$stage/Assets/Square150x150Logo.png"
nix shell nixpkgs#imagemagick --command magick "$repo/assets/icons/hauler-dj-128.png" -resize 50x50\! "$stage/Assets/StoreLogo.png"
CARGO_VERSION="$version" MSIX_VERSION="$msix_version" MSIX_IDENTITY_NAME="$identity" MSIX_PUBLISHER="$publisher" MSIX_PUBLISHER_DISPLAY_NAME="$publisher_display" nix shell nixpkgs#python3 --command python3 "$repo/scripts/msix_manifest.py" "$repo/packaging/msix/AppxManifest.xml.in" "$stage/AppxManifest.xml"
for f in hauler-dj.exe dj-engine.exe dj-ui.exe qt.conf; do [ -f "$stage/$f" ] || { echo "windows-msix: staging is missing $f" >&2; exit 1; }; done
printf 'staged: %s
' "$stage"
[ "$mode" = stage ] && exit 0
ensure_rubrapack() {
    local binary="$cache/rubrapack" expected="14a28ea4e222c201797db0f8f2a028fd392fe288ce890c88b13d4cbc0ba2bb41"
    mkdir -p "$cache"
    if [ ! -x "$binary" ]; then
        nix shell nixpkgs#curl --command curl -fsSL -o "$binary" \
          "https://github.com/rubidus-api/rubrapack/releases/download/v0.69.0/rubrapack-0.69.0-linux-x86_64"
        [ "$(sha256sum "$binary" | cut -d' ' -f1)" = "$expected" ] || { echo "windows-msix: rubrapack checksum mismatch" >&2; rm -f "$binary"; exit 1; }
        chmod +x "$binary"
        local glibc; glibc="$(nix eval --raw nixpkgs#glibc.outPath)"
        nix shell nixpkgs#patchelf --command patchelf \
          --set-interpreter "$glibc/lib64/ld-linux-x86-64.so.2" --set-rpath "$glibc/lib" "$binary"
    fi
    printf '%s' "$binary"
}
pack_with_rubrapack() {
    local tool work source sign_args=''
    tool="$(ensure_rubrapack)"; work="$(mktemp -d)"; trap 'rm -rf "$work"' RETURN
    cp -a "$stage" "$work/dist"
    # rubrapack owns the manifest it generates; the staging manifest is for the
    # makeappx-compatible --stage output and must not become an application file.
    rm -f "$work/dist/AppxManifest.xml"
    # rubrapack validates every PE while generating app.toml. The legacy x86 USB
    # co-installers stay in the payload but are marked any-arch below.
    if [ -d "$work/dist/driver/x86" ]; then
        mv "$work/dist/driver/x86" "$work/driver-x86"
    fi
    if ! ( cd "$work" && "$tool" new app --name 'Hauler DJ' --manufacturer 'Hauler DJ' --version "$msix_version" --dist dist --main hauler-dj.exe --arch x64 --install-dir 'Hauler DJ' --scope user --ui none --shortcuts none >/dev/null ); then
        [ ! -d "$work/driver-x86" ] || mv "$work/driver-x86" "$work/dist/driver/x86"
        exit 1
    fi
    [ ! -d "$work/driver-x86" ] || mv "$work/driver-x86" "$work/dist/driver/x86"
    source="$work/app.toml"
    sed -i '/^\[dir.Assets_dir\]/,/^$/d; /^\[files.Assets_files\]/,/^$/d' "$source"
    sed -i '/\[files.driver_files\]/a any-arch = true' "$source"
    cat >> "$source" <<EOF

[dir.Assets_dir]
path = "\$(INSTALLDIR)/Assets"

[file.square44]
dir = "Assets_dir"
source = "dist/Assets/Square44x44Logo.png"

[file.square150]
dir = "Assets_dir"
source = "dist/Assets/Square150x150Logo.png"

[file.store_logo]
dir = "Assets_dir"
source = "dist/Assets/StoreLogo.png"

[msix]
identity-name = "$identity"
publisher = "$publisher"
display-name = "Hauler DJ"
publisher-display-name = "$publisher_display"
min-version = "10.0.19041.0"
capabilities = ["internetClient"]

[msix-app.Main]
executable = "hauler_dj_exe"
display-name = "Hauler DJ"
description = "Hauler DJ — DJ audio platform"
logo-44 = "dist/Assets/Square44x44Logo.png"
logo-150 = "dist/Assets/Square150x150Logo.png"
store-logo = "dist/Assets/StoreLogo.png"
EOF
    if [ "${MSIX_TEST_PACKAGE:-0}" = 1 ]; then
        sign_args='--unsigned-test'
    fi
    if [ -n "${MSIX_SIGN_KEY:-}" ]; then
        [ -n "${MSIX_SIGN_PASSWORD_ENV:-}" ] || { echo "windows-msix: MSIX_SIGN_PASSWORD_ENV is required with MSIX_SIGN_KEY" >&2; exit 2; }
        sign_args="--key $MSIX_SIGN_KEY --pass-env $MSIX_SIGN_PASSWORD_ENV"
    fi
    mkdir -p "$out"; local package="$out/Hauler-DJ-$msix_version-x64.msix"; rm -f "$package"
    ( cd "$work" && "$tool" lint app.toml --target msix && "$tool" build app.toml -o "$package" $sign_args )
    "$tool" lint "$package"
    printf 'package: %s\nsha256: ' "$package"; sha256sum "$package" | cut -d' ' -f1
}
pack_with_rubrapack
