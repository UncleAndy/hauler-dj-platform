# Ableton Link SDK flags for cargo builds of the engine (D15).
#
# The engine's `link` feature is off by default in Cargo.toml: a checkout without the licensed SDK
# (CI, the Windows cross-build) must still build, and must build the stub that never touches the
# network. Every build the DJ runs does have the SDK - `<repo>/tmp/ableton-link`, or `LINK_SDK_DIR` -
# so the normal build passes `--features link` by itself, and only a machine without the SDK gets
# the stub. Source this file and call `engine_link_flags`.
engine_link_sdk() {
    local repo_path sdk
    repo_path="${repo:-$(git rev-parse --show-toplevel 2>/dev/null || pwd)}"
    sdk="${LINK_SDK_DIR:-$repo_path/tmp/ableton-link}"
    # crates/dj-link/build.rs knows Linux and macOS; a Windows cross-build has no SDK to link.
    case "$(uname -s 2>/dev/null || echo unknown)" in
        Linux|Darwin) ;;
        *) return 0 ;;
    esac
    if [ -f "$sdk/extensions/abl_link/src/abl_link.cpp" ] && [ -f "$sdk/include/ableton/Link.hpp" ]; then
        printf '%s' "$sdk"
    fi
}

engine_link_flags() {
    if [ -n "$(engine_link_sdk)" ]; then
        printf '%s' "--features link"
    fi
}
