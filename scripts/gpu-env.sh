#!/usr/bin/env bash
# Окружение для CUDA-провайдера ONNX Runtime: те библиотеки, которые движок-soname требует.
#
# Провайдер (`libonnxruntime_providers_cuda.so`) объявляет NEEDED `libcublasLt.so.12`, `libcublas.so.12`,
# `libcudart.so.12`, `libcurand.so.10` и грузит `libcudnn.so.9` отдельно; `libcuda.so.1` даёт драйвер. Ничего из
# этого мы не распространяем: cuDNN и CUDA — по лицензии NVIDIA, поэтому библиотеки берутся из nixpkgs на машине
# пользователя (с его согласием на несвободный пакет), а этот скрипт только собирает из них `LD_LIBRARY_PATH`.
#
#   bash scripts/gpu-env.sh                                  — напечатать экспорт
#   bash scripts/gpu-env.sh eval                             — напечатать одну строку для eval
#   bash scripts/gpu-env.sh bash -c 'cargo run --release -p dj-launcher'   — запустить с окружением
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"

if ! nix eval --raw nixpkgs#cudaPackages.cudaMajorVersion >/dev/null 2>&1; then
  echo "nixpkgs недоступен: нужен флейк и кэш" >&2
  exit 1
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Несвободные пакеты NVIDIA: согласие даёт сам пользователь, а не репозиторий приложения.
export NIXPKGS_ALLOW_UNFREE="${NIXPKGS_ALLOW_UNFREE:-1}"

# В nixpkgs библиотеки CUDA лежат в отдельном выходе `lib` (`libcublas.lib`, `cudnn.lib`), а `cuda_cudart` — в
# основном: берём тот, который есть, иначе библиотеки не найдутся, хотя сборка «успешна».
paths=""
for package in cuda_cudart libcublas libcurand cudnn; do
  path=""
  for attribute in "$package.lib" "$package"; do
    if path="$(nix build --impure --no-link --print-out-paths "nixpkgs#cudaPackages.$attribute" 2>"$work/$package.err")"; then
      break
    fi
    path=""
  done
  if [ -z "$path" ]; then
    echo "не собралось nixpkgs#cudaPackages.$package:" >&2
    tail -3 "$work/$package.err" >&2
    exit 1
  fi
  echo "  $package → $path" >&2
  paths="$paths$path/lib:"
done

export LD_LIBRARY_PATH="${paths}/run/opengl-driver/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

if [ "$#" -eq 0 ]; then
  printf 'export LD_LIBRARY_PATH="%s"\n' "$LD_LIBRARY_PATH"
  exit 0
fi
if [ "$1" = "eval" ]; then
  printf 'export LD_LIBRARY_PATH="%s"\n' "$LD_LIBRARY_PATH"
  exit 0
fi
exec "$@"
