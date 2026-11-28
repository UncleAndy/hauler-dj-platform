#!/usr/bin/env bash
# Временная read-only проба Traktor Kontrol F1 на хост-машине.
# Заменяется штатным `dj-controller --capture --family f1` после этапа 1.1
# плана .hermes/plans/2026-11-28_180231-multi-controllers-z1-x1-f1.md.
# Запуск:  bash scripts/probe-f1.sh
# Читает каждый узел, ПОКА НЕ НАЖМЁТЕ Ctrl-C: данные копятся, действия можно
# делать своими темпами. После Ctrl-C дампы остаются в /tmp/f1-probe/.
# Требует: только coreutils (cat, od, ls). Ничего не пишет в систему, кроме /tmp/f1-probe/.

set -u

OUT="${1:-/tmp/f1-probe}"
mkdir -p "$OUT"

echo "== USB-дерево: устройства Native Instruments (vid 17cc) =="
found_usb=0
for d in /sys/bus/usb/devices/[0-9]*; do
  [ -e "$d/idVendor" ] || continue
  vid=$(cat "$d/idVendor" 2>/dev/null)
  case "$vid" in
    17cc|17CC) found_usb=1 ;;
    *) continue ;;
  esac
  echo "адрес:   $(basename "$d")"
  echo "  product:      $(cat "$d/product" 2>/dev/null)"
  echo "  manufacturer: $(cat "$d/manufacturer" 2>/dev/null)"
  echo "  idProduct:    $(cat "$d/idProduct" 2>/dev/null)"
  echo "  bcdDevice:    $(cat "$d/bcdDevice" 2>/dev/null)   <- прошивка"
  for i in "$d"/*:1.*; do
    [ -e "$i/uevent" ] || continue
    echo "  интерфейс:    $(basename "$i")  $(grep '^INTERFACE=' "$i/uevent" 2>/dev/null)"
  done
done
[ "$found_usb" = 0 ] && echo "  (на USB-шине устройств 17cc нет)"

echo
echo "== HID-узлы: hidraw, принадлежащие 17cc =="
NODES=""
for h in /sys/class/hidraw/hidraw*; do
  [ -e "$h" ] || continue
  u="$h/device/uevent"
  id=$(sed -n 's/^HID_ID=//p' "$u" 2>/dev/null)
  case "$id" in
    *17cc*|*17CC*) ;;
    *) continue ;;
  esac
  n=$(basename "$h")
  name=$(sed -n 's/^HID_NAME=//p' "$u" 2>/dev/null)
  phys=$(sed -n 's/^HID_PHYS=//p' "$u" 2>/dev/null)
  echo "  $n:  $id  |  $name"
  echo "    физический путь: $phys"
  NODES="$NODES $n"
done
if [ -z "$NODES" ]; then
  echo "  (HID-узлов 17cc нет: устройство не зарегистрировалось как HID)"
  echo
  echo "Если выше 'на USB-шине устройств 17cc нет' — проверьте кабель/порт и питание."
  echo "Если устройства есть, но hidraw нет — посмотрите 'dmesg -w' при втыкании."
  exit 0
fi

echo
echo "== права узлов =="
for n in $NODES; do
  ls -l "/dev/$n" 2>&1 | sed 's/^/  /'
done

echo
echo "== замер отчётов (read-only; идёт, ПОКА НЕ НАЖМЁТЕ Ctrl-C) =="
echo "Начало: 2 секунды НИЧЕГО не трогайте (покой панели), дальше своими темпами:"
echo "  - ударяйте пады (и с зажатым shift);"
echo "  - крутите ручки ДО УПОРОВ в обе стороны (важен полный ход 0..4092);"
echo "  - водите фейдеры вверх-вниз;"
echo "  - крутите энкодер, жмите его и кнопки: play, shift, browse, sync, quant,"
echo "    capture, size, type, reverse."
echo "Чтение останавливается Ctrl-C, дампы остаются в $OUT/."
trap 'echo; echo "стоп по Ctrl-C; дампы сохранены: $OUT/"; exit 0' INT
for n in $NODES; do
  if ! exec 3< "/dev/$n" 2> "$OUT/$n.open.err"; then
    echo "  (открыть /dev/$n на чтение нельзя — права или узел занят:)"
    sed 's/^/  /' "$OUT/$n.open.err"
    continue
  fi
  exec 3>&-
  stamp=$(date +%H%M%S)
  echo
  echo "--- /dev/$n (в этот узел) ---"
  cat "/dev/$n" | tee "$OUT/$n-$stamp.bin" | od -A x -t x1
done
echo
echo "== готово (все узлы прочитаны) =="
