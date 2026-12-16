# MIDI-контроллер: механизмы для логики JS-пресетов Mixxx

Дата: 16.12.2026. Статус: этапы 1 (SysEx), 2 (`refresh_ms`), 3 (новые события), 4a (список Shift), 4b (слои/банки),
5 (числовые position/vu лампы), 6a (14-битные CC-пары) и 7 (палитра на все 18 цветов) сделаны;
6b (обобщённые относительные энкодеры/soft takeover) — отдельная следующая задача. Этап 0 — ручной разбор
`Akai_LPD8` — сделан: 28 правил ламп и 18 строк палитры.

## Цель

Научить generic-MIDI семейство выражать максимальную часть **поведенческих фактов** из
XML-пресетов и JS-файлов Mixxx, не копируя и не исполняя GPL-JS: цветные/SysEx-индикаторы,
периодическую пересылку кадров, больше состояний, числовые индикаторы, банки/страницы и
часть входной логики. Профиль остаётся данными; драйвер `midi_worker` — единственное место
состояния контроллера.

## Архитектура (коротко)

- `crates/dj-midi`: транспорт и `OutMessage`; добавляется SysEx как сообщение
  произвольной длины (остальные сообщения остаются короткими).
- `crates/dj-controller-core`: словарь органов/событий/правил (`MidiOrgan`, `MidiColour`,
  `Rule`, `Event`) и строгая валидация профиля.
- `apps/dj-controller`: `midi_worker` читает вход, ведёт локальное состояние (Shift, банк,
  таймер обновления), строит `lamp_frame` из `DeckFactsShared` и шлёт отличия.
- `apps/dj-ui/qml/settings/SettingsDevices.qml`: предлагает события/органы и редактирует
  строки профиля; никаких вычислений состояния интерфейс не ведёт.
- `scripts/make-midi-profiles.py`: статические факты XML/JS + таблица ручных фактов для
  контроллеров с динамической логикой; JS никогда не исполняется и не переносится кодом.

## Что уже есть (проверено по дереву)

- 132 готовых профиля: **4414 входных привязок**, **1026 строк ламп/палитр** (849 XML,
  110 статических callback JS, 28 ручных LPD8, 39 строк палитры в 8 профилях); лампы у 57.
- `OutMessage` (`crates/dj-midi/src/lib.rs:43-95`): только 3-байтные NoteOn/NoteOff/CC/PitchBend.
- `MidiColour` (`crates/dj-controller-core/src/midi.rs:98-165`): `status±Δ control±Δ value:N`;
  палитра умеет value-сдвиг, control-сдвиг и смену status, но не SysEx/RGB.
- `lamp_message` / `lamp_frame` / `send_lamp_changes` (`apps/dj-controller/src/midi.rs:214-320`):
  одна лампа — одно короткое сообщение; `send_lamp_changes` шлёт только отличия от прошлого кадра.
- `Event` (`crates/dj-controller-core/src/lighting.rs:175-301`): `playing/paused/end_warning/
  monitoring/master/synced/reversed/slipped/loop/loaded/hotcue_1..8` по декам A–D, плюс
  `recording/browser_open/connected`. В `DeckFactsShared` (`apps/dj-controller/src/main.rs:5611-5662`)
  уже есть `fx: [FxPatch; 4]`, `active_loop`, `monitoring`, `loaded` и др., но не все они
  превращены в события ламп.
- `midi.shift` (`crates/dj-controller-core/src/midi.rs:SHIFT_SETTING`): один орган-модификатор.
- JS-статистика по `tmp/mixxx/res/controllers/*-scripts.js`: 123 файла; 93 с `sendShortMsg`
  (2327 вызовов); **27 файлов с SysEx** (~154 вызова), **76 с таймерами**, 88 с
  `connectControl/makeConnection`, 49 с Shift, ~16 с цветами/velocity, 7 с банками/страницами.
- Генератор (`scripts/make-midi-profiles.py:659-683`) берёт только статические
  `connectControl → sendShortMsg(литералы)`; динамические таблицы/таймеры/банки идут ручным
  разбором (образец — `lp8_lamp_facts`).

## Целевые механизмы и порядок

Приоритет: сначала то, что даёт максимум пресетов за малую правку; большие расширения — после.

| Этап | Механизм | Что покрывает из JS | Риск |
| --- | --- | --- | --- |
| 1 | SysEx + шаблон палитры | 27 JS-файлов: Launchpad MK2/Mini MK3, Numark, Stanton, Gemini, Roland | средний: меняется тип `OutMessage` |
| 2 | `midi.lights.refresh_ms` | 76 файлов с таймерами; LPD8 и любая панель «только текущая программа» | низкий |
| 3 | Булевы события из существующего снимка | FX/keylock/loop mode/metronome/analyzing; часть 1163 XML-output | низкий, но много механических строк |
| 4 | Несколько Shift-органов и слои/банки | 49 Shift + 7 bank/page; LPD8 hotcue-банки, Launchpad pages | высокий: новое поле схемы |
| 5 | Числовые (value) лампы | VU, кольца энкодеров, позиция трека | высокий: новый вид правила + поля движка |
| 6 | Входные нюансы | 14-bit CC, относительные энкодеры, soft takeover | средний: нужны действия движка |
| 7 | Генератор/ручные факты | «серые» пресеты, палитра на все 18 цветов | низкий |

---

## Этап 1. SysEx-выход и шаблон цвета

**Задача 1.1 — `OutMessage::Sysex`.** Файлы: `crates/dj-midi/src/lib.rs:43-95`,
`crates/dj-midi/src/lib.rs` (тесты). Добавить вариант `SysEx(Vec<u8>)`; `encode()` возвращает
`Vec<u8>` (либо `encode_short()` для 3 байт + `encode()` для всех), `Output::send` отправляет
`&bytes`. Проверить: Note/CC/PB/NoteOff байты не изменились; `SysEx(vec![0xf0, 0x00, 0xf7])`
даёт ровно эти байты; пустой/слишком длинный ($> 64$ байт — предел пресетов) отвергается на
уровне сборки сообщения.

**Задача 1.2 — разбор `sysex:` в палитре.** Файлы: `crates/dj-controller-core/src/midi.rs:98-165`,
`crates/dj-controller-core/src/midi.rs` тесты, валидатор профиля `crates/dj-profiles/src/lib.rs:288`.
Расширить `MidiColour` (или ввести `MidiPatch`) полем/вариантом `sysex: Option<SysexTemplate>`;
новый синтаксис строки:

```
midi.lights.colours.red = sysex:f0 00 20 29 02 18 0b {control} {r} {g} {b} f7
```

Строгая грамматика: hex-байты `00`…`7f` (крайние `F0`/`F7` допускаются только в начале/конце),
плейсхолдеры `{control}`, `{note}`, `{channel}`, `{r}`, `{g}`, `{b}`, `{value}`; неизвестный
плейсхолдер/непарный байт/длина > 64 — ошибка загрузки профиля. `{r,g,b}` берутся из
`Colour::rgb()` (для `off` — 0,0,0). Без `sysex:` в палитре остаётся текущий `status/control/value`.

**Задача 1.3 — отправка.** Файлы: `apps/dj-controller/src/midi.rs:214-320` (и тесты),
`apps/dj-controller/src/main.rs:681-753` (`midi_worker`). `lamp_message` возвращает `OutMessage`,
`lamp_frame`/`send_lamp_changes` работают с `OutMessage` (сравнение `PartialEq`, `Clone` вместо
`Copy`); ошибка отправки SysEx так же отключает только выход и не ломает вход. Тесты: шаблон
Launchpad `[f0,00,20,29,02,18,0b,{note},r,g,b,f7]` при `red` даёт точные байты; off — чёрный;
короткий профиль без `sysex:` не меняет старые байты.

**Задача 1.4 — факты для цветных пресетов.** `scripts/make-midi-profiles.py`: явная
таблица/функция ручных фактов для RGB/SysEx-пресетов (Launchpad MK2/Mini MK3, нужные Numark/
Stanton/Roland), без переноса GPL-таблиц; для универсальной палитры писать все 18 имён, если
все принятые выходы согласны об одной паре `on/off` (для LPD8 уже так). Обновить
`docs/hardware/midi-preset-coverage.md`, `midi.md`, clean-room log.

## Этап 2. Пересылка кадра по таймеру

**Задача 2.1 — строка профиля.** Файл: `crates/dj-controller-core/src/lighting.rs` (или
`midi.rs` рядом с `SHIFT_SETTING`), `crates/dj-profiles/src/lib.rs` (валидация),
`docs/hardware/midi.md`. Настройка `midi.lights.refresh_ms = 300` (целое 0…10000; `0` —
только изменения, как сейчас; по умолчанию 0). Это `Setting::Light`/новый вариант `LightSetting`,
а не событие.

**Задача 2.2 — воркер.** Файл: `apps/dj-controller/src/main.rs:681-753`. Завести
`last_refresh`/`refresh_ms`; по истечении интервала сбрасывать `last_frame` (или отправлять
полный кадр) и слать его без изменения фазы `blink`. Не отправлять, пока выход не открыт;
ошибка — как сейчас, выход выключается, вход живёт.

Тесты: unit-тест чистой функции «пора ли переслать» (`0` никогда, `300` срабатывает на 300 мс);
`--midi-send`/`--midi-ports` не требуют железа; в `dj-profiles` тест разбора строки и
отклонения `-1`/`10001`.

## Этап 3. Булевы события из уже существующего снимка

Брать только то, что уже приехало в `DeckSnapshot` (`crates/dj-domain/src/lib.rs:1877-1990`):
`fx.enabled`, `loop_mode`, `metronome`, `analyzing`. `keylock`, `beatloop_N_enabled`, VU и
фильтры требуют полей движка/разбора DSP — это отдельные задачи, не выдумывать в UI.

**Задача 3.1 — события.** Файл: `crates/dj-controller-core/src/lighting.rs:175-301`.
Добавить `FxEnabled(deck)`, `LoopMode(deck)`, `Metronome(deck)`, `Analyzing(deck)` в `Event`,
`name()` (`fx_a`, `loop_mode_a`, `metronome_a`, `analyzing_a`), `parse()`, `weight()` (между
`loop` и `hotcue`, конкретные числа зафиксировать тестом). Словарь `Event` остаётся закрытым.

**Задача 3.2 — факты.** Файл: `apps/dj-controller/src/main.rs:5611-5662, 6891-6905, 8270-8340`.
Поля `fx_enabled[4]`, `loop_mode[4]`, `metronome[4]`, `analyzing[4]` в `DeckFactsShared`;
заполнение в `apply_engine_snapshot`; `rule_holds`; проверить, что `facts_show` запускается для
`Family::Midi`. Тесты `dj-controller` на `lamp_for` для каждого нового события и на отсутствие
срабатывания при `false`.

**Задача 3.3 — окно и генератор.** `apps/dj-ui/qml/settings/SettingsDevices.qml:960-986`:
добавить имена в `lampEvents`; `scripts/make-midi-profiles.py`: whitelist XML-состояний
(`loop_mode`/`metronome`/`analyzing`, `effect*enabled` → `fx_*`, где состояние совпадает 1:1);
`docs/hardware/midi*` — таблица «что берём, что нет». Проверка: `dj-profiles` тест всех
built-in; `SettingsChecks`/окно видят новые строки.

## Этап 4. Shift-список и слои/банки

**Задача 4.1 — несколько Shift-органов (не требует новой схемы).** Файлы:
`crates/dj-controller-core/src/midi.rs` (`parse_shift_setting`), `apps/dj-controller/src/midi.rs`
(`shift_organ` → `shift_organs`), `apps/dj-controller/src/main.rs:681+` (проверка любого из
списка). Строка `midi.shift = "midi.ch1.note.60, midi.ch1.cc.1"`; старый одиночный орган
читается как список из одного; пустой/битый элемент — ошибка. Тесты: два органа оба дают
модификатор; обычная кнопка без Shift не ломается.

**Задача 4.2 — слои/банки (новое поле схемы, только после «go»).** Предлагаемая минимальная
форма — локальный слой выбирается органом-селектором, строки получают префикс слоя:

```
midi.layer_select = "midi.ch1.note.0"   # каждое нажатие — следующий слой (1..N)
midi.layers = 2
midi.layer0.ch1.note.43 = deck_a.hotcue_1
midi.layer1.ch1.note.43 = deck_a.hotcue_7
midi.lights.layer0.ch1.note.43.hotcue_1_a = red
midi.lights.layer1.ch1.note.43.hotcue_7_a = green
```

Файлы: `crates/dj-controller-core/src/midi.rs` (разбор органа/слоя), `crates/dj-profiles/src/lib.rs`
(валидация ключей и действий), `apps/dj-controller/src/midi.rs` (`controls_for` учитывает
активный слой; `lamp_frame` отдаёт только правила активного слоя), `main.rs` (`midi_worker`
хранит `active_layer`, сбрасывает кадр при смене). Для `LPD8` это позволит описать hotcue-банки
2–5; для Launchpad — страницы. **Без выбранной формы этап не начинать** (см. вопрос 2).

## Этап 5. Числовые (value) лампы

Новый вид правила, отличающийся от `цвет[/blink]`:

```
midi.lights.ch1.cc.1.vu_a = level
midi.lights.ch1.cc.2.position_a = level
```

`Rule`/`Setting::parse` должны отличать `level` от цвета; `ValueEvent` (или отдельный enum
`ValueRule`) с событиями `vu_a..d`, `position_a..d`; `lamp_frame` для них считает 0…127 из
0…1 значения, палитра `value:` задаёт максимум/минимум. `DeckFactsShared` получает
`position_ratio` (уже есть в `DeckSnapshot`), VU — только после появления уровня в снимке
движка (`apps/dj-engine`), иначе MIL не показывает. Это отдельный подэтап с зависимостью от
движка; профиль не должен обещать молчащий уровень.

## Этап 6. Входные нюансы

- 14-битные пары CC (MSB + LSB): не угадывать; явная строка/поле связывает пару, и только
  тогда `controls_for` склеивает 14 бит для `ChannelFader`/`DeckPitch`.
- Обобщённые относительные энкодеры: сейчас relative только `BrowserStep`/
  `BrowserPlaceStepByTurn`; добавлять `Action` только вместе с командой движка (иначе строка
  профиля будет врать).
- Soft takeover/отмена: это состояние движка (сверка текущего значения при первом движении),
  не MIDI-профиль; отдельным планом, если понадобится.

## Этап 7. Генератор и ручные факты

- Вынести таблицы ручных фактов в `scripts/make-midi-profiles.py` (`MANUAL_LAMPS` по имени
  пресета + `manual_palette` для монохромных/RGB), LPD8 остаётся образцом; никаких новых
  эвристик, исполняющих JS.
- Для всех палитр: если все принятые выходы согласны о паре `on/off`, писать все 18 имён
  цветов (не только yellow/red/off), чтобы UI любой цвет давал ожидаемый байт.
- Для статических callback-ов оставить текущее правило «литеральный `sendShortMsg`»; всё
  табличное/таймерное/банковое — только ручные факты с комментарием-обоснованием.
- После каждого изменения: regenerate actual `crates/dj-profiles/src/midi_builtin.rs` (не
  только `--out /tmp`), `cargo test -p dj-profiles`, обновить отчёт покрытия.

## Карта проверок

| Что | Команда / свидетель |
| --- | --- |
| SysEx кодирование/байты, короткие сообщения | `cargo test -p dj-midi` |
| Разбор `sysex:`/`refresh_ms`/новых событий/слоя | `cargo test -p dj-controller-core -p dj-profiles` |
| `lamp_frame`/`send_lamp_changes`/refresh/слои | `cargo test -p dj-controller` |
| Все built-in профили грузятся, органы/события валидны | `dj-profiles` тест `every_ready_midi_layout_loads_lists_and_copies` |
| Окно предлагает новые события/строки | `SettingsChecks` в `scripts/ui.sh`/полный гейт |
| Полная сборка | `nix develop --command bash scripts/check.sh` → `all gates passed (13 steps)`, `GATE_EXIT=0` |
| Живой контроллер (LPD8/Launchpad) | ручной прогон владельца: `--midi-send`, Lamp rules, `--midi-ports`; без железа в CI |

## Риски и границы

- **Clean-room:** JS не исполняется и не копируется; таблицы фактов — только ручной перевод
  поведения (ADR-0006 п. 9). «Вся логика» невозможна как один в один JS-интерпретатор; план
  покрывает декларативно выразимые механизмы, остальное остаётся ручными фактами или вне.
- **SysEx:** длина/формат зависит от устройства; шаблон строгий, ошибка профиля — отказ загрузки,
  а не молчание.
- **Слои/значения:** меняют схему профиля и валидацию; новые поля вне «go» не вводить.
- **Производительность:** `midi_worker` крутится каждые 10 мс; refresh не должен спамить при
  нуле; `lamp_frame` по-прежнему считает только органы из правил.

## Файлы, которые будут затронуты

- `crates/dj-midi/src/lib.rs` (SysEx, encode/send, тесты)
- `crates/dj-controller-core/src/midi.rs` (палитра `sysex:`, shift-список, слой, разбор ламп)
- `crates/dj-controller-core/src/lighting.rs` (`Event`, `Rule`/`ValueRule`, `Setting::parse`, веса)
- `crates/dj-profiles/src/lib.rs` (валидация новых строк/палитры/слоя)
- `apps/dj-controller/src/midi.rs` (`palette_from_bindings`, `lamp_message`, `lamp_frame`,
  `controls_for`, `send_lamp_changes`, тесты)
- `apps/dj-controller/src/main.rs` (`DeckFactsShared`, `apply_engine_snapshot`, `lamp_for`,
  `midi_worker`, `facts_show`, тесты)
- `apps/dj-ui/qml/settings/SettingsDevices.qml` (`lampEvents`, `lampOrgansFor`, `lampRules` при
  новых видах правил)
- `apps/dj-engine/src/lib.rs` (только если этап 5 потребует VU/новых полей снимка)
- `scripts/make-midi-profiles.py`, `crates/dj-profiles/src/midi_builtin.rs`
- `docs/hardware/midi.md`, `docs/hardware/midi-preset-coverage.md`,
  `docs/hardware/midi-cleanroom-log.md`

## Открытые вопросы

Ответы одной строкой (`1 — а, 2 — а, …`) или «бери рекомендации».

**Блокируют старт этапа 1:**

1. **Грамматика SysEx-палитры — как в профиле записать цветной SysEx.**

   Зачем: у коротких Note/CC цвет кодируется velocity/CC-значением (`value:5`), и текущей
   палитры достаточно. У RGB-падов (Launchpad MK2/Mini MK3 и др.) сообщение длинное:
   `F0 00 20 29 02 18 0B <note> <R> <G> <B> F7`, где `<note>` — пад из правила, а `R/G/B`
   зависят от выбранного цвета. Такую строку нельзя выразить через `status/control/value`.

   Варианты:
   - **a) шаблон с плейсхолдерами (рекомендую).** Одна строка на цвет:
     `midi.lights.colours.red = sysex:f0 00 20 29 02 18 0b {control} {r} {g} {b} f7`.
     При отправке `{control}` берётся из органа конкретного правила (номер пада), `{r}{g}{b}` —
     из `Colour::rgb()`, `{channel}` — из канала органа. `off` может подставлять 0,0,0 или иметь
     свою строку. Цена: парсер hex-шаблона, подстановка и строгая проверка (неизвестный
     плейсхолдер/непарный байт/длина >64 — ошибка загрузки). Зато один шаблон покрывает все
     18 цветов и любые пады, без копирования таблиц Mixxx.
   - **b) фиксированная строка на цвет без подстановок.** Проще парсер, но номер пада у разных
     ламп разный, поэтому придётся писать отдельную строку на каждый цвет каждой лампы — на
     практике десятки/сотни строк или фиксация одного пада на цвет. Для RGB-падов это тупик.
   - **c) не делать SysEx сейчас.** Этап 1 отложить; остаются только короткие MIDI-цвета,
     Launchpad MK2/Stanton/Gemini RGB не зажигаются.

   Цена выбора **a**: ~парсер + тесты; блокирует весь этап 1. Ответ: `1 — а` (или `1 — c`).

**Можно решить во время/после этапов 1–3:**

2. **Форма слоёв/банков — как переключать страницу/банк (блокирует этап 4).**

   Зачем: в JS-пресетах один и тот же пад в банке 1 — hotcue 1, в банке 2 — hotcue 7
   (LPD8 `hotcueBank` 1…5), у Launchpad — страницы. Сейчас строка профиля `organ = action`
   и правило лампы статичны: один орган имеет одно значение одновременно. Нужно хранить
   «активный слой/банк» в `midi_worker` и выбирать по нему привязки и правила.

   Варианты:
   - **a) слои в профиле с органом-селектором (рекомендую).**
     ```
     midi.layer_select = "midi.ch1.note.0"   # нажатие переключает 0 -> 1 -> ... -> 0
     midi.layers = 2
     midi.layer0.ch1.note.43 = deck_a.hotcue_1
     midi.layer1.ch1.note.43 = deck_a.hotcue_7
     midi.lights.layer0.ch1.note.43.hotcue_1_a = red
     midi.lights.layer1.ch1.note.43.hotcue_7_a = green
     ```
     `midi_worker` держит `active_layer`, при смене сбрасывает кадр (чтобы погасить/зажечь
     лампы нового банка), `controls_for` и `lamp_frame` видят только активный слой. Цена:
     новая грамматика ключей и валидация в `dj-controller-core`/`dj-profiles`, правки
     воркера; зато покрывает LPD8, Launchpad и любые панели со страницами. Селектор может
     быть кнопкой (следующий слой) или значением CC с числом банков — уточним на этапе 4.
   - **b) слой = MIDI-канал или Program Change.** Никаких `layerN` в ключах: панель уже
     присылает разные каналы/PC, и профиль пишет `midi.bank_ch1…`/`midi.bank_pc0…`. Цена
     меньше кода, но работает только если железо само меняет канал/PC (LPD8 — да, Launchpad —
     нет), и конфликтует с текущим использованием каналов как разных дек (A–D). Для
     универсальных панелей не подходит.
   - **c) полноценный state machine/DSL.** Выразить любые JS-переходы, но это почти язык
     программирования и большой объём; выходит за рамки этого плана.

   Без ответа этап 4 не начинать; этапы 1–3 от него не зависят. Ответ: `2 — а` (или `b`/`c`).
3. **Числовые лампы (этап 5):** начинать с `position_ratio` (уже есть в `DeckSnapshot`),
   VU — только после добавления уровня в движок; или отложить VU до отдельного плана.
   Рекомендую: `position_ratio` в этап 5, VU — отдельной задачей после движка; не блокирует
   этапы 1–4.
4. **Значение по умолчанию `refresh_ms`:** 0 (только изменения) для всех, кроме профилей, где
   явно прописано; интерфейс Settings для этой строки — во втором проходе этапа 2. Не блокирует.
5. **Ручные факты vs генератор:** для динамических JS-пресетов — ручные таблицы по образцу
   LPD8; статические callback-ы — текущий генератор. Не блокирует.
