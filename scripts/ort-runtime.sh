#!/usr/bin/env bash
# Универсальная сборка ONNX Runtime в хранилище приложения.
#
# Описание — `models/runtime.toml` (версия, размер, sha256, лицензия, ссылка): скрипт читает его, а не держит свои
# копии чисел. Раскладка та же, что у модели: `<данные>/hauler-dj/models/<id>/<variant>/<version>/`, библиотека и её
# провайдер-плагины — в `lib/` (ORT ищет плагины только рядом с собой).
#
#   bash scripts/ort-runtime.sh                 # скачать и поставить
#   bash scripts/ort-runtime.sh --from <архив>  # поставить из уже скачанного
#   bash scripts/ort-runtime.sh --check         # что стоит и какие ядра в провайдере
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
manifest="$root/models/runtime.toml"
# Читаем только записи `[[model]]`: в шапке файла есть свой `version = 1`, и он не версия сборки.
# Значения бывают и строкой, и числом, поэтому кавычки снимаем все.
field() {
  awk -v key="$1" '
    /^\[\[model\]\]/ { inside = 1; next }
    inside && index($0, key " = ") == 1 { sub("^" key " = ", ""); gsub(/"/, ""); print; exit }
  ' "$manifest"
}

id="$(field id)"
variant="$(field variant)"
version="$(field version)"
artifact="$(field artifact)"
sha="$(field sha256)"
bytes="$(field bytes)"
store="${XDG_DATA_HOME:-$HOME/.local/share}/hauler-dj/models/$id/$variant/$version"

installed() { [ -f "$store/lib/libonnxruntime.so" ]; }

architectures() {
  local library="$1/lib/libonnxruntime_providers_cuda.so"
  [ -f "$library" ] || { echo "провайдер CUDA не найден в $library"; return 1; }
  if command -v strings >/dev/null 2>&1; then
    strings -a "$library" | grep -oE '(sm|compute)_[0-9]{2,3}' | sort -u | tr '\n' ' '
    echo
  else
    echo "(strings нет в PATH: ядра не перечислить)"
  fi
}

if [ "${1:-}" = "--check" ]; then
  if installed; then
    echo "ONNX Runtime $version ($variant) стоит: $store"
    echo "ядра CUDA-провайдера: $(architectures "$store")"
  else
    echo "ONNX Runtime не поставлен: ожидался $store"
    exit 1
  fi
  exit 0
fi

archive=""
if [ "${1:-}" = "--from" ]; then
  archive="${2:?--from needs a file}"
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

if [ -z "$archive" ]; then
  archive="$work/runtime.tgz"
  echo "скачиваю $artifact"
  curl -sL --fail --max-time 3600 -o "$archive" "$artifact"
fi

size="$(stat -c %s "$archive")"
if [ "$size" != "$bytes" ]; then
  echo "размер $size не совпал с манифестом ($bytes)" >&2
  exit 1
fi
actual="$(sha256sum "$archive" | cut -d' ' -f1)"
if [ "$actual" != "$sha" ]; then
  echo "sha256 $actual не совпал с манифестом ($sha)" >&2
  exit 1
fi

tar xzf "$archive" -C "$work"
unpacked="$(find "$work" -maxdepth 1 -type d -name 'onnxruntime-*' | head -1)"
if [ -z "$unpacked" ]; then
  echo "в архиве нет каталога onnxruntime-*" >&2
  exit 1
fi

mkdir -p "$store"
cp -a "$unpacked/lib" "$store/"
# Заголовки и cmake-описания нужны сборщикам, не приложению: они стоят десятки мегабайт в data-каталоге.
[ -d "$store/lib/cmake" ] && rm -rf "$store/lib/cmake"
[ -d "$store/lib/pkgconfig" ] && rm -rf "$store/lib/pkgconfig"

echo "поставлено: $store"
echo "ядра CUDA-провайдера: $(architectures "$store")"
