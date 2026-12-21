{
  description = "DJ Platform — independent DJ software for Linux/NixOS (Rust core + Qt 6/QML UI)";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    # Linux only (DJP-ENV-001): the shell contains ALSA/PipeWire/Qt, which do not exist on
    # Darwin. Windows/macOS become separate adapters after ADR-006.
    flake-utils.lib.eachSystem [ "x86_64-linux" ] (system:
      let
        # cuDNN и CUDA несвободные, и разрешение даётся по именам, а не на весь nixpkgs: в замыкание шелла
        # попадают только библиотеки, которые просит CUDA-провайдер ONNX Runtime. Ничего из них мы не
        # распространяем — пакеты приходят из nixpkgs в store этой машины.
        pkgs = import nixpkgs {
          inherit system;
          # Разрешение по семействам NVIDIA, а не по одному имени: у CUDA несвободные зависимости идут цепочкой
          # (cuda_cudart → cuda_cccl → …), и перечислять их по одной — лотерея на каждом обновлении nixpkgs.
          config.allowUnfreePredicate = pkg:
            let name = nixpkgs.lib.getName pkg;
            in nixpkgs.lib.hasPrefix "cuda" name
               || builtins.elem name [ "cudnn" "libcublas" "libcurand" "libnvjitlink" "libcusparse" "libcusolver" ];
        };

        # Ровно те библиотеки, что объявлены в NEEDED у `libonnxruntime_providers_cuda.so` (плюс cuDNN, который он
        # грузит по имени). Выход `lib` у этих пакетов — единственный, где лежат `.so`: в `out` только лицензия.
        cudaRuntime = with pkgs.cudaPackages; [
          # У `cuda_cudart` раздельного выхода `lib` нет: библиотека лежит в основном, у остальных — в `lib`.
          cuda_cudart
          libcublas.lib
          libcurand.lib
          cudnn.lib
        ];

        # Qt modules the UI shell links against. qtwayland is only needed so the
        # shell can actually start on the owner's Wayland session; the build itself
        # needs qtbase + qtdeclarative.
        qt = pkgs.qt6;
        qtModules = with qt; [ qtbase qtdeclarative qtsvg ];
        qtRuntime = with qt; [ qtbase qtdeclarative qtsvg qtwayland ];

        # Native libraries whose build scripts probe the environment:
        # cpal -> alsa-sys (bindgen) and libspa-sys (PipeWire headers), openssl for tls.
        pkgConfigPath = pkgs.lib.makeSearchPath "lib/pkgconfig" [
          pkgs.alsa-lib.dev
          pkgs.pipewire.dev
          pkgs.openssl.dev
        ];

        # Libraries the binaries dlopen or link at run time: GL / Wayland / xkb /
        # fontconfig for the scene graph, ALSA + PipeWire for the audio backend.
        runtimeLibs = with pkgs; [
          alsa-lib
          pipewire
          openssl
          libGL
          libglvnd
          wayland
          libxkbcommon
          fontconfig
          freetype
          zlib
          stdenv.cc.cc.lib
        ] ++ qtRuntime ++ cudaRuntime;

        # Written into .cargo/config.toml by the shell hook so cargo subprocesses
        # (and rust-analyzer outside the shell) see the same bindgen/pkg-config setup.
        cargoConfig = pkgs.writeText "dj-platform-cargo-config.toml" ''
          [env]
          PKG_CONFIG_PATH = { value = "${pkgConfigPath}", relative = false }
          LIBCLANG_PATH = { value = "${pkgs.llvmPackages.libclang.lib}/lib", relative = false }
          BINDGEN_EXTRA_CLANG_ARGS = { value = "-isystem ${pkgs.glibc.dev}/include", relative = false }
          ASIO_INCLUDE_DIR = { value = "${pkgs.asio}/include", relative = false }
        '';
        # One command for both halves of the application: the engine (cargo) and the shell (CMake + Qt). They are
        # built by different tools into different folders, and the launcher looks for them exactly there, so a
        # single command leaves the tree ready to start.
        #
        #   dj-build              engine and shell, release
        #   dj-build --debug      engine in debug (the shell has one profile)
        #   dj-build --engine-only / --ui-only
        #
        # Outside `nix develop` the script re-enters the shell itself: the pinned rust and Qt live there, and a
        # build made with the machine's own toolchain is the class of bug this project already knows.
        djController = pkgs.writeShellScriptBin "dj-controller" ''
          set -eu
          # Run the controller service from where it is built. Without this the service is a binary nobody knows the
          # path to, which reads as "dj-controller: не найден" to the person asked to sweep the lights.
          repo="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
          target="''${CARGO_TARGET_DIR:-$repo/target}"
          binary=""
          # The newer of the two builds wins: a release left over from an earlier day used to be picked just because
          # of its name, and the window then talked to a program that did not know the arguments it was given
          # («unknown argument: --devices» in the settings window's log).
          newest=0
          for candidate in "$target/release/dj-controller" "$target/debug/dj-controller"; do
            if [ -x "$candidate" ]; then
              stamp=$(stat -c %Y "$candidate" 2>/dev/null || echo 0)
              if [ "$stamp" -gt "$newest" ]; then
                newest="$stamp"
                binary="$candidate"
              fi
            fi
          done
          if [ -z "$binary" ]; then
            echo "dj-controller: not built yet — run 'dj-build' (or 'cargo build --release -p dj-controller')" >&2
            exit 1
          fi
          exec "$binary" "$@"
        '';
        djControllerEmu = pkgs.writeShellScriptBin "dj-controller-emu" ''
          set -eu
          repo="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
          ui_build="''${DJ_UI_BUILD_DIR:-''${XDG_CACHE_HOME:-$HOME/.cache}/dj-platform-ui-build}"
          binary="$ui_build/apps/dj-controller-emu/dj-controller-emu"
          if [ ! -x "$binary" ]; then
            echo "dj-controller-emu: not built yet — run 'dj-build --ui-only'" >&2
            exit 1
          fi
          exec "$binary" "$@"
        '';
        djBuild = pkgs.writeShellScriptBin "dj-build" ''
          set -eu

          profile=release
          want_engine=1
          want_ui=1

          usage() {
            cat <<'EOF'
          dj-build — build the engine and the shell.

            --release      engine in release (default)
            --debug        engine in debug; the shell has one profile
            --engine-only  only the engine
            --ui-only      only the shell
            -h, --help     this text

          Built where the launcher looks for them: the engine in $CARGO_TARGET_DIR/$profile, the shell in
          $XDG_CACHE_HOME/dj-platform-ui-build. Start it with: cargo run --release -p dj-launcher
          EOF
          }

          for arg in "$@"; do
            case "$arg" in
              --debug) profile=debug ;;
              --release) profile=release ;;
              --engine-only) want_ui=0 ;;
              --ui-only) want_engine=0 ;;
              -h|--help) usage; exit 0 ;;
              *) echo "dj-build: unknown option $arg (try --help)" >&2; exit 2 ;;
            esac
          done

          # Outside the dev shell there is no cargo and no Qt: enter it and come back here.
          if [ -z "''${DJ_PLATFORM_DEVSHELL:-}" ]; then
            if command -v nix >/dev/null 2>&1; then
              repo="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
              exec nix develop "$repo" --command dj-build "$@"
            fi
            echo "dj-build: run me inside 'nix develop' (cargo and Qt live there)" >&2
            exit 1
          fi

          repo="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
          cd "$repo"

          if [ "$want_engine" = 1 ]; then
            echo "== engine ($profile)"
            # Ableton Link is built into the engine whenever the licensed SDK is checked out where
            # crates/dj-link/build.rs looks for it; without the SDK the build stays the stub that
            # never touches the network (D15, ADR-0016).
            . "$repo/scripts/link-features.sh"
            link_flags="$(engine_link_flags)"
            if [ -n "$link_flags" ]; then
              echo "   Ableton Link: built in from $(engine_link_sdk)"
            else
              echo "   Ableton Link: SDK not found (tmp/ableton-link or LINK_SDK_DIR) — stub only"
            fi
            # The controller service is built beside the engine: the launcher starts it from the same folder, so a
            # build that skips it leaves the switch in Settings with nothing to start.
            if [ "$profile" = debug ]; then
              cargo build $link_flags -p dj-engine -p dj-controller
            else
              cargo build --release $link_flags -p dj-engine -p dj-controller
            fi
            engine_dir="''${CARGO_TARGET_DIR:-$repo/target}/$profile"
            # ONNX Runtime is loaded from beside the engine, so a copy there is what makes the beat model work
            # without any environment variable at run time.
            if [ -n "''${DJ_ORT_LIBRARY:-}" ] && [ -f "$DJ_ORT_LIBRARY" ]; then
              cp -f "$DJ_ORT_LIBRARY" "$engine_dir/libonnxruntime.so"
            fi
            echo "   $engine_dir/dj-engine"
          fi

          if [ "$want_ui" = 1 ]; then
            echo "== shell (Qt 6, CMake)"
            ui_build="''${DJ_UI_BUILD_DIR:-''${XDG_CACHE_HOME:-$HOME/.cache}/dj-platform-ui-build}"
            BUILD_DIR="$ui_build" bash "$repo/scripts/ui.sh" --build-only
            echo "   $ui_build/apps/dj-ui/dj-ui"
          fi

          if [ "$profile" = debug ]; then
            echo "== ready: cargo run -p dj-launcher"
          else
            echo "== ready: cargo run --release -p dj-launcher"
          fi
        '';
        # dj-build-win — the Windows build, one word.
        #
        # The work is `scripts/windows.sh`, which brings its own toolchains (mingw-w64 and rustup from nix, Qt for
        # mingw from the official binaries) and touches nothing outside dist/windows and the caches. This wrapper only
        # gives it a name, the repository as the working directory, and a default of "everything": engine, shell,
        # launcher, runtime, package.
        djBuildWin = pkgs.writeShellScriptBin "dj-build-win" ''
          set -eu

          usage() {
            cat <<'EOF'
          dj-build-win — build the Windows version.

            (no arguments)  the whole package: engine, shell, launcher, runtime, zip and MSI
            --engine        only dj-engine.exe
            --ui            only dj-ui.exe (Qt for mingw downloads once)
            --launcher      only hauler-dj.exe
            --ort           place onnxruntime.dll (MIT) and, with ORT_CRT_DIR, the MSVC runtime
            --dist          gather the files beside the exes and build the zip
            --msi           build the installer (needs a ready distribution)
            --all           the same as no arguments
            --clean         remove dist/windows, the Qt cache and the Windows shell build
            -h, --help      this text

          Writes to dist/windows. Variables: HAULER_QT_VERSION (6.8.1), HAULER_QT_ROOT, HAULER_ORT_DLL.
          The Linux build is untouched: this reads the tree and writes only into dist/windows and the caches.
          EOF
          }

          case "''${1:-}" in
            -h|--help) usage; exit 0 ;;
          esac

          repo="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
          if [ ! -f "$repo/scripts/windows.sh" ]; then
            echo "dj-build-win: run me inside the repository (scripts/windows.sh not found)" >&2
            exit 2
          fi
          cd "$repo"

          if [ "$#" -eq 0 ]; then
            exec bash "$repo/scripts/windows.sh" --all
          fi
          exec bash "$repo/scripts/windows.sh" "$@"
        '';
        # dj-release — one word for a whole release: the packages, the notes, the GitHub draft.
        #
        # The work is `scripts/release.sh`; this wrapper only puts it in the dev shell (cargo and Qt live there) and hands
        # it the repository. It publishes a *draft*: the tag appears when the owner presses Publish.
        djRelease = pkgs.writeShellScriptBin "dj-release" ''
          set -eu

          case "''${1:-}" in
            -h|--help)
              cat <<'EOF'
          dj-release — build the release: packages for Linux and Windows, notes, a GitHub draft.

            (no arguments)  all of it: --linux --windows --notes --github
            --linux         Linux packages: tar.gz with .desktop and licences, plus deb, rpm and AppImage
            --windows       Windows zip and MSI through scripts/windows.sh --all
            --notes         docs/release-notes-<version>.md from a template, if absent
            --github        gh release create --draft with every file and SHA256SUMS
            --version X.Y.Z must match Cargo.toml
            --dry-run       build and sum, do not send anything to GitHub
            -h, --help      this text

          The draft becomes a release when you press Publish; this script makes neither a tag nor a push.
          EOF
              exit 0
              ;;
          esac

          # Outside the dev shell there is no cargo and no Qt: enter it and come back here.
          if [ -z "''${DJ_PLATFORM_DEVSHELL:-}" ]; then
            if command -v nix >/dev/null 2>&1; then
              repo="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
              exec nix develop "$repo" --command dj-release "$@"
            fi
            echo "dj-release: run me inside 'nix develop' (cargo and Qt live there)" >&2
            exit 1
          fi

          repo="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
          exec bash "$repo/scripts/release.sh" "$@"
        '';
      in
      {
        formatter = pkgs.nixfmt-rfc-style;

        # `nix run .#build` and `nix run` do the same thing from outside the shell.
        apps.build = {
          type = "app";
          program = "${djBuild}/bin/dj-build";
        };
        apps.windows = {
          type = "app";
          program = "${djBuildWin}/bin/dj-build-win";
        };
        apps.release = {
          type = "app";
          program = "${djRelease}/bin/dj-release";
        };
        apps.default = {
          type = "app";
          program = "${djBuild}/bin/dj-build";
        };

        devShells.default = pkgs.mkShell {
          name = "dj-platform-dev";

          nativeBuildInputs = with pkgs; [
            pkg-config
            clang
            cmake
            ninja
            gnumake
            rustc
            cargo
            rustfmt
            clippy
            rust-analyzer
            llvmPackages.libclang
            qt.qtdeclarative # qmllint, qmlformat, qmltestrunner
            # Упаковка для дистрибутивов: deb, rpm и AppImage собираются этими инструментами.
            dpkg
            rpm
            squashfsTools
            curl
            patchelf
            # Самопроверка пакетов ставит статический busybox под /bin/sh для rpmbuild внутри песочницы. В PATH его
            # быть не должно: его апплеты перекрывают find и остальные утилиты, а `find -printf` busybox не знает.
            bubblewrap
            djBuild
            djController
            djControllerEmu
            djBuildWin
            djRelease
          ];

          buildInputs = with pkgs; [
            # ONNX Runtime: движок грузит его динамически для внешней модели удара (ADR-0012).
            # Без библиотеки модель остаётся установленной, но не используется.
            onnxruntime
            # NOTE: do NOT add glibc.dev to buildInputs here. It puts -isystem <glibc-dev>/include
            # ahead of libstdc++ in the include search order, and then <cstdlib> -> #include_next
            # <stdlib.h> fails ("stdlib.h: No such file"). bindgen gets the headers via
            # BINDGEN_EXTRA_CLANG_ARGS below, which is all the Rust side needs.
            alsa-lib
            # HID: the controller's buttons, lights and wheels go through hidapi on every platform (owner's decision,
            # 2026-11-28), and the crate links the system library rather than compiling a second copy.
            hidapi
            pipewire
            openssl
            libGL
            libglvnd
            wayland
            libxkbcommon
          ] ++ qtModules;

          # Keep cargo artifacts out of the checkout: the tree is shared between the
          # owner and the agent, and a target/ directory owned by one of them breaks
          # the other. Override CARGO_TARGET_DIR to change it.
          shellHook = ''
            export CARGO_TARGET_DIR="''${CARGO_TARGET_DIR:-''${XDG_CACHE_HOME:-$HOME/.cache}/dj-platform-target}"

            # Public Microsoft Store identity metadata used by scripts/windows-msix.sh.
            # Replace the placeholders after creating the product in Partner Center.
            # Do not put certificate files, private keys or signing passwords here.
            export MSIX_IDENTITY_NAME="''${MSIX_IDENTITY_NAME:-VelikoredhcaninSon.HaulerDJ}"
            export MSIX_PUBLISHER="''${MSIX_PUBLISHER:-CN=3DCC6224-03BD-4204-82DB-6205C355D00A}"
            export MSIX_PUBLISHER_DISPLAY_NAME="''${MSIX_PUBLISHER_DISPLAY_NAME:-Velikoredhcanin & Son}"
            export MSIX_VERSION="''${MSIX_VERSION:-0.4.0.0}"
            
            export DJ_WIN_DIST="$HOME/.cache/dj-platform-win-dist"
            export DJ_MSIX_STAGE="$HOME/.cache/hauler-msix-stage-$MSIX_VERSION"
            export DJ_MSIX_OUT="$HOME/dist/hauler-msix-$MSIX_VERSION"
            export DJ_MSIX_TOOL_CACHE="$HOME/.cache/rubrapack"

            export PKG_CONFIG_PATH="${pkgConfigPath}:''${PKG_CONFIG_PATH:-}"
            export LIBCLANG_PATH="${pkgs.llvmPackages.libclang.lib}/lib"
            export BINDGEN_EXTRA_CLANG_ARGS="-isystem ${pkgs.glibc.dev}/include"

            export CMAKE_PREFIX_PATH="${qt.qtbase}:${qt.qtdeclarative}:''${CMAKE_PREFIX_PATH:-}"
            export QT_PLUGIN_PATH="${qt.qtbase}/lib/qt-6/plugins:${qt.qtsvg}/lib/qt-6/plugins:${qt.qtwayland}/lib/qt-6/plugins"
            export QML2_IMPORT_PATH="${qt.qtdeclarative}/lib/qt-6/qml:${qt.qtbase}/lib/qt-6/qml"
            export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath runtimeLibs}:''${LD_LIBRARY_PATH:-}"
            # `libcuda.so.1` — драйвер, а не пакет nixpkgs: на NixOS он лежит здесь, и без него CUDA-провайдер
            # ONNX Runtime не поднимется даже с полным набором библиотек.
            if [ -d /run/opengl-driver/lib ]; then
              export LD_LIBRARY_PATH="/run/opengl-driver/lib:$LD_LIBRARY_PATH"
            fi

            if ! cmp -s ${cargoConfig} .cargo/config.toml 2>/dev/null; then
              mkdir -p .cargo
              cp ${cargoConfig} .cargo/config.toml 2>/dev/null \
                || echo "dj-platform: .cargo/config.toml is not writable; env vars are set for this shell only" >&2
            fi

            # Путь к libonnxruntime.so: скрипты кладут копию рядом с dj-engine, и переменная
            # окружения при запуске уже не нужна.
            export DJ_ORT_LIBRARY="$(ls ${pkgs.onnxruntime}/lib/libonnxruntime.so* 2>/dev/null | head -1)"

            export DJ_PLATFORM_DEVSHELL=1
            echo "dj-platform dev shell — rust $(rustc --version | cut -d" " -f2), qt ${qt.qtbase.version}, cmake $(cmake --version | head -1 | cut -d" " -f3)"
            echo "  dj-build   (движок и оболочка одной командой)    cargo test --workspace    bash scripts/check.sh"
          '';
        };
      })
    // {
      # Real-time priority for the audio thread is granted by the system, not requested by the
      # application (ADR-0010): the app checks the policy it actually got and warns. The module
      # lives in its own file so it can be evaluated on its own.
      #
      #   imports = [ inputs.hauler-dj.nixosModules.dj-audio-rt ];
      #   services.dj-audio-rt.enable = true;
      #
      # The user still has to be in the `audio` group:
      #   users.users.<name>.extraGroups = [ "audio" ];
      nixosModules.dj-audio-rt = import ./nix/module.nix;
      nixosModules.default = self.nixosModules.dj-audio-rt;
    };
}
