# MIDI-контроллеры

Любой MIDI-контроллер подключается к приложению как источник команд (ADR-0006 п. 7, `DJP-CTRL-002`). Код, свой
для устройства, не нужен: профиль — файл, орган — само MIDI-сообщение.

## Подключение

1. Включить поддержку контроллеров (`Settings → Controller` или `[controller] enabled = true` в `config.toml`).
2. В окне `Settings → Controller` в списке контроллеров появятся все входные MIDI-порты системы строкой
   `||<имя порта>|midi|<имя порта>|Present|off||<выходной порт или пусто>`. Вход и парный выход одного
   контроллера — одна строка; **Use** регистрирует входной порт как устройство `[[controller.devices]]` с
   `family = "midi"` и `physical = "<имя порта>"`.
3. Создать профиль (New у выбранного контроллера или `dj-controller --profile new --family midi --name <имя>`) и
   переключить на него устройство.
4. Для каждого действия выбрать орган: в строке действия нажать **Detect**, подвинуть орган на контроллере — в
   списке появится `midi.ch1.cc.7` / `midi.ch1.note.60`, затем **Add**. Или вписать орган вручную в editable ComboBox.
5. Перезапустить приложение (профиль читается службой при старте).

Из командной строки то же самое:

```bash
dj-controller --midi-ports                              # пары in/out, что видит система
dj-controller --midi-send midi.ch1.note.60 127 --port "Launchpad"  # отправить короткое сообщение
dj-controller --midi-listen --port "Launchpad" --seconds 10   # что приходит: midi.ch1.cc.7 = 0.500
dj-controller --organ-detect --family midi --port "Launchpad"
dj-controller --device add --name pad1 --family midi --physical "Launchpad Control"
dj-controller --profile new --family midi --name pad1
dj-controller --profile save --family midi --name pad1 \
    --bindings 'midi.ch1.note.60=deck_a.play|midi.ch1.cc.7=channel_fader_a|midi.ch1.cc.10=browser_step'
dj-controller --device set-profile --name pad1 --with-profile pad1
```

## Написание органов

| Орган | Что это |
| --- | --- |
| `midi.ch1.note.60` | нота 60 на канале 1 (каналы в имени 1…16, `any` — любой канал) |
| `midi.ch1.cc.7` | continuous controller 7 |
| `midi.ch1.pb` | pitch bend (14 бит → уровень 0…1, центр 0.5) |
| `midi.ch1.pc.5` | program change 5 (кнопка) |

Правила чтения:

- **Note On** — нажатие, **Note Off** (включая note-on с velocity 0) — отпускание; Program Change — нажатие.
- **CC**: если действие уровневое (фейдер, trim, EQ, pitch, crossfader, громкости) — значение `0…1 = value/127`;
  если действие — переключатель — срабатывает переход через середину (0.5), а не каждое значение выше неё; если
  действие направленное (`browser_step`, `browser_place_step`) — CC читается как **относительный энкодер**
  (двух-дополнительный код: 64 — покой, 1…63 — вперёд, 65…127 — назад).
- **Pitch Bend** — уровень `0…1`, центр `0.5`.
- **Shift**: строка профиля `midi.shift = "midi.ch1.note.60"` назначает орган, который работает модификатором Shift;
  под ним ищутся ключи вида `midi.shift+ch1.note.60`. Для CC-модификатора переход через 0.5 включает/выключает Shift.


## Лампы (Lamp rules) и палитра цветов

Правило лампы — обычная строка профиля `midi.lights.<орган-выхода>.<событие> = <цвет>[/blink]`:

```
midi.lights.ch1.note.60.playing_a = green/blink
midi.lights.ch1.cc.7.monitoring_a = off
```

- Орган выхода пишется **без** ведущего `midi.`: `ch1.note.60`, `ch2.cc.7` (конкретный канал 1…16, только Note
  или CC; `any`, `pb`, `pc` и полное `midi.lights.midi.ch1...` отвергаются как ошибка профиля).
- Событие — из словаря `Event` (`playing_a`, `paused_b`, `end_warning_a`, `monitoring_a`, `master_a`, `synced_a`,
  `reversed_a`, `slipped_a`, `loop_a`, `loaded_a`, `hotcue_1_a`…`hotcue_8_d`, `recording`, `browser_open`,
  `connected`), цвет — из 18 имён, режим `steady` или `blink`.
- Без палитры: цвет `off` → value 0, любой другой → value 127 (бинарная лампа).
- Цветная лампа настраивается палитрой профиля
  `midi.lights.colours.<цвет> = [status+Δ] [control+Δ] [value:N]`:
  `value:5` — velocity/CC, `control+36` — сдвиг номера control/note (Xone K2), `status-16` — перевод Note On в
  Note Off; хотя бы одно поле, диапазоны 0…127. Палитра действует на все лампы профиля.
- Воркер MIDI открывает парный выход, отправляет начальный кадр (обычно тёмный), затем только изменившиеся сообщения;
  мигание — 250 мс. Если выхода нет или запись не удалась, входные привязки продолжают работать, причина пишется в
  журнал. RGB через SysEx и банковая/сценарная логика ламп не поддерживаются.

- **Автопрофиль по имени устройства:** если у MIDI-устройства профиль не задан (или
  `default`), `dj-controller` ищет совпадение имени/порта с названием/слагом одного из
  встроенных профилей (самое длинное уникальное совпадение); найденный профиль используется
  в `--serve` и показывается в `--devices`, иначе остаётся `default`. Явно выбранный профиль
  не переопределяется.

### Дополнительные механизмы MIDI (16.12.2026)

- **SysEx-палитра:** `midi.lights.colours.<цвет> = sysex:f0 00 20 29 02 18 0b {control} {r} {g} {b} f7`.
  Шаблон начинается с `f0`, кончается `f7`, данные 00…7f, поддерживает `{control}`/`{note}`,
  `{channel}`, `{r}`, `{g}`, `{b}` (RGB цвета берётся из `Colour::rgb()` со сдвигом в 7 бит).
  Без `sysex:` палитра работает как прежде (`status±Δ control±Δ value:N`).
- **Пересылка кадра:** `midi.lights.refresh_ms = 300` (0…10000, `0` — только изменения) —
  воркер периодически пересылает полный кадр ламп.
- **Новые события ламп:** `fx_x`, `loop_mode_x`, `metronome_x`, `analyzing_x` (x = a…d) по
  данным `DeckSnapshot` (`fx.enabled`, `loop_mode`, `metronome`, `analyzing`).
- **Несколько Shift-органов:** `midi.shift = "midi.ch1.note.60, midi.ch1.cc.1"`.
- **Числовые лампы:** `midi.lights.ch1.cc.2.position_a = level` (позиция трека) и
  `...vu_a = level` (уровень деки); 0…1 переводится в MIDI 0…127.
- **14-битные CC-пары:** `midi.pair14.ch1.cc.33 = "midi.ch1.cc.1"` (LSB-орган = MSB-орган,
  MSB-орган должен иметь привязку действия); `pair14_controls` склеивает оба байта в уровень.
- **Слои/банки:** `midi.layers = 2`, `midi.layer_select = "midi.ch1.note.0"`, строки
  `midi.layer0.<орган> = <действие>` и `midi.lights.layer0.<орган>.<событие> = <цвет>`;
  селектор переключает слой по кругу, воркер пересобирает привязки и сбрасывает кадр ламп.

## Готовые профили контроллеров

Для семейства `midi` собраны готовые раскладки по фактам XML-пресетов Mixxx (`tmp/mixxx/res/controllers/*.midi.xml`):
132 контроллера — 4471 строк привязок/настроек и 1232 строки ламп/палитр (849 правил из `<outputs>` XML, 110 из статических
callback в JS, 28 ручных правил LPD8, 144 строки палитры в 8 профилях, 100 value-ламп, 1 refresh_ms; 57 пар 14-bit; 284 дубля и 280 mixed on/off пропущено; подробный разбор —
`docs/hardware/midi-preset-coverage.md`). Они вкомпилированы в `crates/dj-profiles/src/midi_builtin.rs`, поэтому видны в
выпадающем списке профилей **у каждого** MIDI-устройства на вкладке Settings → Controller (семейство `midi` общее;
рядом с `default` перечислены все готовые имена вида `Pioneer_DDJ_SB3`, `Akai_MPD24`, …). Выбрать профиль можно сразу;
скопировать готовый в свой файл и править — кнопкой **Copy**.

Генератор: `python3 scripts/make-midi-profiles.py` (XML-факты: status/номер note/CC и имя Mixxx-контрола;
script-bound контролы разбираются по поведению их JS — без копирования JS-кода — и выражаются нашими `Action`:
вручную разобраны Akai LPD8 RK (84 привязки; для ламп — 28 правил и монохромная палитра по фактам `lightLED`/`setLeds`), остальные JS-маппинги разобраны автоматически по телам функций
(`engine.setValue(group, "<control>")`), таблицам `addButton/addKnob/...` и именам component-ключей, когда
соответствие однозначно). Для ламп: `<outputs>` дают `group`/`key`/`status`/`midino` (только Note/CC, конкретный
канал, значения 127/0), а из JS берутся только статические callback-и `engine.connectControl` с буквальными
`midi.sendShortMsg(status, control, …)` для известных состояний; цветные таблицы, банки, таймеры и SysEx-RGB не
угадываются.
12 пресетов Mixxx остались без готовой раскладки: у трёх (Behringer BCR2000, DDM4000, MIDI for light) в XML вообще
нет `<control>`; у девяти (DJ TechTools MIDI Fighter Spectra, DJ-Tech Kontrol One, Novation Launchpad ×4, Stanton
SCS.3d/3m, Vestax VCI-100 Hile) JS построен на таблицах режимов/банков, которые нельзя однозначно перевести в один
статичный `Action` — их органы назначаются через **Detect/Add**. Если контроллер в списке готовых не нашёлся — это не поломка, а отсутствие
декларативной карты в исходных данных.

## Ограничения

- Выходной транспорт — короткие MIDI-сообщения Note/CC/Pitch Bend; Lamp rules и палитра цветов подключены в
  `midi_worker`, `--midi-send` проверяет порт вручную. SysEx (в том числе RGB Launchpad MK2/Pro), цветные таблицы
  и банковая/сценарная логика ламп не поддерживаются.
- Только 7-битные CC и 14-битный pitch bend; пары CC 0…31/32…63 (14-битные контроллеры) не склеиваются.
- SysEx, system real-time (clock) и triggering наружу не входят (`DJP-SYNC-006` — отдельно).
- Устройство без `physical` (имени порта): если зарегистрировано одно MIDI-устройство, служба берёт первый доступный
  вход; при двух и более экземплярах имя порта обязательно (валидация конфига).
