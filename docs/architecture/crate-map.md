# Карта крейтов и владения

Выход G0 требует зафиксировать владельца каждого базового крейта. Разделение — границы
ответственности, а не обязанность делать отдельный крейт на каждую функцию (ТЗ §10).

## Созданы и наполнены

Статус в колонке «Реализовано»: `A00` — каркас, `A01` — есть поведение и тесты.

| Крейт | Владелец (роль) | Задача | Релиз | Требования |
|---|---|---|---|---|
| `dj-domain` | audio-core | A01 | R0 | DJP-ARCH-001, -002, -004; DJP-DATA-002 — **реализовано в A01**: протокол `command-v1`/`state-v1`, golden-тесты формата |
| `dj-audio-core` | audio-core | A01 | R0 | DJP-ARCH-001, -003, -005; DJP-NFR-001 — **реализовано в A01**: очередь, scheduler, рендер, замер блока |
| `dj-audio-io` | architect (audio-platform) | A05 | R0 | DJP-NFR-002, -003; DJP-ARCH-007 — CPAL 0.18, на Linux PipeWire-бэкенд (ADR-002) |
| `dj-codec` | media | A02 | R0 | DJP-MEDIA-001, -002 — **реализовано в A02**: декодирование, seek, bounded prefetch, PCM-кэш по формату (ADR-0008) |
| `dj-deck` | audio-core | A03 | R0 | DJP-DECK-001…004 — **реализовано в A03**: transport, loop на точном сэмпле, 8 hotcue, снимок для дисплеев; **A14**: EQ канала сразу после трима, значения уходят в снапшот |
| `dj-dsp` | dsp | A14 | R0.5 | DJP-MIX-002; DJP-NFR-008 — **реализовано в A14**: трёхполосный EQ (low shelf / mid peak / high shelf), таблица коэффициентов по 0,125 дБ, построенная вне аудиоколбэка; свип `dj-headless eq` |
| `dj-mixer` | dsp | A04 | R0 | DJP-MIX-001; DJP-ARCH-006, -007 — **реализовано в A04**: канальные стрипы, кроссфейдер, лимитер, метры, шина cue |
| `dj-analysis` | media | A07 | R0 | DJP-MEDIA-003 |
| `dj-library` | media | A08 | R0 | DJP-DATA-001…006 — переносимые метаданные трека (`.djmeta`), индекс SQLite только для поиска и сортировки; коллекция, теги и идентичность по длительности и отпечатку — `docs/architecture/library.md` |
| `dj-session` | media | A08 | R0 | DJP-ENV-006; DJP-SET-002, -003 |
| `dj-sync` | audio-core | B03 | R1 | DJP-SYNC-001, -002 — **ядро (часть B03)**: `BeatClock` (источник темпа и фазы: дека, MIDI, Link — планировщику всё равно), `DeckClock` поверх `BeatGrid`, `plan()` (Tempo/Beat Sync, отказ вне питч-диапазона), `choose_master()` (явный/авто), `DriftMeter` для AC-SYNC, `RateTrim` для хода питча. Проводки в движок и оболочки пока нет |
| `dj-bridge` | ui | A06 | R0 | DJP-ARCH-004; DJP-UI-001, -002 | — **реализовано в A06 (часть 1)**: кадры с длиной, рукопожатие `command-v1`, снапшоты, отказ чужому протоколу, замена протухшего сокета
| `dj-controller-core` | hardware | A09 | R0 | DJP-CTRL-001, -002, -004 |
| `dj-signalsmith-sys` | audio-core | A04 (B04) | R0 | Вендоренные Signalsmith DSP и Basics (MIT) за C ABI: метры с баллистикой (`PeakDecayLinear`), мастер-лимитер с lookahead (`LimiterFloat`, задержка публикуется как `master_latency_frames`) ресемплер 16 отводов Кайзера (`InterpolatorKaiserSincN`) для смены частоты и темпа и трёхполосный изолятор на LR-кроссовере (`BiquadStatic`). Каждый новый потребитель добавляет свою функцию, а не общий доступ ко всем заголовкам |
| `dj-stretch-sys` | audio-core | A03 (B04) | R0 | DJP-DECK-008 — **реализовано**: key lock через вендоренную MIT-библиотеку Signalsmith Stretch (спектральный фазовый вокодер), обёрнутую C ABI; `vendor/` хранит копию и лицензии (THIRD_PARTY.md) |
| `dj-testkit` | qa | A11 | R0 | DJP-NFR-001 — `rt::CountingAllocator`/`RtScope` уже в A01; фикстуры и остальная инструментация — A11 |
| `dj-ext` | audio-core | D17 | R3 | DJP-SYNC-010 (предложено): non-RT OSC-мост `/audio/{low,mid,high,energy,beat,bpm}`, настраиваемые unicast/broadcast, источник master/pre_master; аудиопоток сюда не входит |

Приложения: `apps/dj-headless` (A01/A13, audio-core), `apps/dj-cli` (A08, media),
`apps/dj-ui` (A06, ui; Qt/C++ + QML, собирается CMake, вне cargo-воркспейса; содержит клиент моста `BridgeClient`, который говорит по command-v1/state-v1 и не владеет ни звуком, ни состоянием),
`apps/dj-controller` (A09, hardware; сервис контроллера — отдельный процесс, ADR-0006).

* `apps/dj-audio-probe` (A05, architect/audio-platform) — read-only перечисление устройств и короткий прогон для ADR-002: что видит CPAL, сколько каналов, как ведут себя callback'и. Уже в репозитории.

**Планируется вместе с A01/A06:** `apps/dj-engine` — процесс, владеющий аудиоустройством и живущий — **реализовано в A06 (часть 1)**: null-sink, команды с ack, снапшоты 20 Гц. снапшоты собирает отдельный поток-публикатор из атомарных ячеек (`StateCells`); рендер-поток не берёт блокировок и не аллоцирует
независимо от UI (ADR-003). `dj-bridge` — протокол этого моста: серверная сторона в движке, клиентская
в UI; `dj-headless` поднимает тот же движок без сокета.

## Запланированы (создаются вместе с задачей)

| Крейт | Владелец | Когда |
|---|---|---|
| `dj-time-stretch` | dsp | M2 (DJP-DECK-008) |
| `dj-fx` | dsp | M4 (DJP-FX-001…004) |
| `dj-stems` | ml | M5 (DJP-STEM-*) |
| `dj-remix` | ml | M5 (DJP-REMIX-*) |
| `dj-pattern` | ml | M5 |
| `dj-hid` | hardware | A09 (транспорт HID через `hidapi`: Linux, macOS, Windows — ADR-0006; решение владельца, 2026-11-28) |
| `dj-midi` | hardware | A09 (транспорт ALSA-seq / CoreMIDI / WinMM, DJP-CTRL-002); на нём же MIDI Clock (`C18`) и
MIDI-триггеры ритма (`D16`) — отправка из non-RT потока, время события из beat timeline |
| `dj-display` | hardware | A09+ (состояние/события экрана и трейт рендера, ADR-0006) |
| `dj-controller-s4mk3` | hardware | M3 (DJP-CTRL-003…007); драйвер пишется по `docs/hardware/s4mk3/protocol-notes.md` |
| `dj-recording` | dsp | M4 (DJP-MIX-005); сделано 30.11: кольцо, WAV 16/24/32, поток-писатель, `Record` в протоколе |
| `services/stem-worker` | ml | M5 |

## Правила зависимости

1. `dj-domain` не зависит ни от одного крейта репозитория; все остальные могут зависеть от него.
2. `dj-audio-core` не зависит от `dj-codec`, `dj-library`, `dj-bridge` и Qt: только контракты и
   заранее подготовленные буферы (DJP-ARCH-005).
3. Крейты GUI/бриджа не попадают в граф RT-потока. `apps/dj-ui` — единственный потребитель Qt.
4. Крейт другого владельца не редактируется без согласованного ADR (план §6.2).
