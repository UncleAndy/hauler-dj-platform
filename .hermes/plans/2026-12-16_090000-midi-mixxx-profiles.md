# Готовые MIDI-профили из данных Mixxx

> **Для Hermes:** заказ владельца 15.12: взять информацию о привязках MIDI из `./tmp/mixxx/res/controllers/` и
> сделать список готовых профилей для каждого MIDI-контроллера, чтобы они появлялись в списке профилей у каждого
> MIDI-устройства в Settings → Controller. Один коммит со свидетелями; границы clean-room — ADR-0006 п. 9.

## Цель

В выпадающем списке профилей любого MIDI-устройства (семейство `midi`) вместе с `default` видны готовые раскладки
контроллеров: «выбрал — работает», либо скопировал кнопкой Copy и правишь файл.

## Что сделано

- `scripts/make-midi-profiles.py` читает XML-факты пресетов Mixxx (`status`, `midino`, `group`, `key`, `info/name`),
  без JS и script-bound контролов, и генерирует `crates/dj-profiles/src/midi_builtin.rs`
  (`112` контроллеров, `2646` привязок).
- `dj-profiles`: `builtin_profile(family, name)`, `builtin_names(family)`; `load`, `list`, `save`, `remove`, `copy`
  видят готовые профили `midi` как вкомпилированные (surface `--profile list|show|copy --family midi`).
- Словарь действий и органы — наши (`deck_*`, `channel_fader_*`, `channel_eq_*`, `midi.chX.note/cc/pc/pb`).
- Документация: `docs/hardware/midi.md` (раздел «Готовые профили»), `docs/hardware/midi-cleanroom-log.md`,
  строка Mixxx в `THIRD_PARTY.md`.

## Карта проверок

| Что | Чем держится |
| --- | --- |
| Все готовые профили читаются, непустые, органы/действия валидны | `dj-profiles` тест `every_ready_midi_layout_loads_lists_and_copies` |
| Список профилей midi содержит default первым и все готовые имена | тот же тест + CLI `--profile list --family midi` (113 строк) |
| Копирование/запись/удаление готового | `copy` создаёт файл; `save`/`remove` готового отказывают (тот же тест) |
| Служба читает готовый профиль | `Library::load("midi", <имя>)` — общий путь `--profile show`/`serve` |

## Открытые вопросы

1. 32 script-only пресета (Xone K2, Launchpad, X1, Inpulse 500, NS6II, DDJ-SX, DJ-505 и др.) не получили готовых
   раскладок: в XML только имена JS-функций; переносить JS — вне clean-room границы. Рекомендация: оставить им
   ручное Detect/Add и, если владелец захочет, делать профили вручную по живой пробе.

## Состояние

| этап | состояние | чем проверен |
| --- | --- | --- |
| генератор + встроенные профили | сделан | `cargo test -p dj-profiles`; CLI list/show |
| UI-список профилей | сделан (тот же `--profile list --family midi`) | сборка окна и общий гейт |
| docs/clean-room | сделан | файлы выше |
| LPD8 script-банки (владелец 16.12: JS — как описание поведения) | сделан, 84 привязки | `script_action` в генераторе; `dj-profiles` тест |
| Остальные JS-маппинги (анализ тел функций, таблиц addButton, component-ключей) | сделан: 132 профиля, 4413 привязок | генератор; `dj-profiles` тест; 12 пресетов без раскладки |
