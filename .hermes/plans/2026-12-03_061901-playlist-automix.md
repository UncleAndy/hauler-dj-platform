# Автовоспроизведение плейлиста (AutoMix) — план

> **Состояние на 03.12.2026:** не начато. Реализуется **только** первый алгоритм: фейд-аут за N секунд до конца
> текущей композиции и одновременный фейд-ин следующей. Прочие алгоритмы (по темпу, по точкам входа, по
> структуре) — позже, и план их не описывает.

**Цель:** кнопка на плейлисте играет его целиком: треки идут один за другим, стык — перекрёстный фейд длиной
N секунд, N настраивается. Руки диджея в этом не участвуют.

**Архитектура:** очередь движок читает из индекса по id плейлиста; следующая композиция заранее грузится в
свободную деку тем же потоком загрузчика, что и ручная; момент старта и кривая громкости считаются в
аудиоколбэке по сэмпловому счётчику, поэтому стык не зависит от частоты кадров окна. Громкость фейда —
собственный множитель канала в микшере (`automix_gain`), состояние публикуется в снапшоте, окно только рисует.

**Стек:** Rust (движок, микшер, домен), Qt/QML (оболочка), SQLite-индекс (очередь), `dj-config` (длительность).

---

## 1. На что опираемся в дереве (проверено чтением)

| Что | Где |
| --- | --- |
| Маршрутизация команд | `apps/dj-engine/src/lib.rs:2700` (`route`), ветки — в `apps/dj-engine/src/main.rs` |
| Правило ветки: **не проваливаться в граф** | `Routed::Playlists` / `Routed::PlaylistQuery` заканчиваются `continue`; без него команда уходит в аудиограф и получает `NotSupported` (баг 03.12) |
| Загрузка деки | `Routed::Load` → `work.loads` (`main.rs:2692`), поток загрузчика `main.rs:1792`; играющая дека отказывает `Busy` |
| Рендер блока | `EngineGraph::render_block`, `apps/dj-engine/src/lib.rs:3640+`: команды → `deck.render` → `process_fx` → `mix_channel` → `finish_block` → `cells.publish` |
| Микшер | `crates/dj-mixer/src/lib.rs:476` `mix_channel`: `channel_gain = trim * fader` (~488), `to_master = sample * channel_gain * cross` (~516), посыл в наушники `sample * trim` (~525), сглаживание `cross_applied` (~491) |
| Дека | `position()` (`crates/dj-deck/src/lib.rs:888`), `remaining_frames` в публикуемом состоянии (~3028), `play()` / `pause()` (1058 / 1070) |
| Очередь | `Index::playlist_tracks(playlist)` — уже используется `playlists::page` (`apps/dj-engine/src/playlists.rs:48`) |
| Настройки | `crates/dj-config/src/lib.rs:745+` — `PreviewSettings` как образец (`#[serde(default, deny_unknown_fields)]`, `clamped()`) |
| Снапшот | `crates/dj-domain/src/lib.rs:2246` `Snapshot`, поля с `#[serde(default, skip_serializing_if …)]` |
| Оболочка | `apps/dj-ui/qml/browser/BrowserPanel.qml` (шапка плейлиста ~2600, меню плейлиста ~1636), `apps/dj-ui/src/BridgeClient.{h,cpp}`, `SettingsWindow.qml`, `EngineSettings.cpp` |

## 2. Решения, принятые этим планом

1. Очередь фиксируется в момент старта. Правки плейлиста во время игры применяются со следующего запуска.
2. Играют две деки: текущая и следующая. Обе берутся из свободных; свободна одна — отказ с сообщением.
3. Кривая фейда — equal-power (`cos/sin`), длина `fade_seconds`, по умолчанию 4.0, кламп 0.5…30.
4. Старт следующей — ровно на сэмпле «конец текущей − fade_frames», по сэмпловому счётчику движка.
5. Громкость фейда — отдельный множитель канала, ручки диджея (trim, фейдер, кроссфейдер, EQ) не двигаются.
6. После последней композиции — стоп, без зацикливания.
7. Следующая не загрузилась/не декодировалась — пропуск к следующей, строка в журнал и в `lastAction`.
8. Трек короче двух длин фейда — фейд = половина остатка; короче секунды — стык без фейда.

## 3. Задачи

### Task 1: настройка длительности фейда

**Files:**
- Modify: `crates/dj-config/src/lib.rs` (рядом с `PreviewSettings`, ~745)
- Modify: `docs/operations/settings.md`
- Test: `crates/dj-config/src/lib.rs` (`#[cfg(test)]` в этом же файле, как у остальных секций)

**Step 1 — тест, который падает**

```rust
#[test]
fn the_fade_is_a_length_a_dj_could_use() {
    let defaults = AutoMixSettings::default();
    assert_eq!(defaults.fade_seconds, 4.0);
    let silly = AutoMixSettings { fade_seconds: 0.0 }.clamped();
    assert_eq!(silly.fade_seconds, 0.5, "a fade shorter than half a second is a cut");
    let long = AutoMixSettings { fade_seconds: 300.0 }.clamped();
    assert_eq!(long.fade_seconds, 30.0, "half a minute is not a mix any more");
}
```

Run: `nix develop --command cargo test -p dj-config the_fade_is_a_length` — ожидается ошибка «cannot find type».

**Step 2 — реализация**

```rust
/// How a playlist plays itself: the overlap of two tracks at the joint (owner's request, 03.12).
///
/// One number for now, and only the simple blend: the next track fades in while the one before it fades
/// out. The value travels with the Start command as well, so a change reaches the next start without a
/// restart of the engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutoMixSettings {
    /// Seconds of overlap at the joint.
    pub fade_seconds: f64,
}

impl Default for AutoMixSettings {
    fn default() -> Self {
        Self { fade_seconds: 4.0 }
    }
}

impl AutoMixSettings {
    #[must_use]
    pub fn clamped(&self) -> Self {
        Self { fade_seconds: self.fade_seconds.clamp(0.5, 30.0) }
    }
}
```

Плюс поле `pub automix: AutoMixSettings` в `Settings` (там же, где `preview`) и `[automix]` в таблице по умолчанию.

Run: `nix develop --command cargo test -p dj-config` → PASS. `docs/operations/settings.md`: строка про
`[automix] fade_seconds` (по умолчанию 4.0, диапазон 0.5…30, применяется со следующего старта).

Commit: `feat(config): длительность стыка для авто-плея плейлиста`.

### Task 2: команда и состояние на проводе

**Files:**
- Modify: `crates/dj-domain/src/lib.rs` (`DjCommand`, новая `AutoMixOp`, новая `AutoMixState`, поле в `Snapshot` ~2246)
- Test: `crates/dj-domain/tests/wire_format.rs`

**Step 1 — тест по точным байтам** (правило проекта: форма команды проверяется там, где расхождение — падающий
тест, а не молчаливый отказ движка):

```rust
#[test]
fn the_payload_of_an_auto_mix_start_is_a_command_the_engine_knows() {
    let payload = r#"{"AutoMix":{"op":{"Start":{"playlist":3,"from":0,"fade_seconds":4.0}}}}"#;
    let command: DjCommand = serde_json::from_str(payload).unwrap_or_else(|e| panic!("start: {e}"));
    assert!(matches!(command, DjCommand::AutoMix { op: AutoMixOp::Start { playlist: 3, .. } }));
    // A snapshot from a build without the field still reads.
    let old = r#"{"protocol":"state-v1","revision":1,"epoch":1,"audio_clock_samples":0,"sample_rate":48000}"#;
    let snapshot: Snapshot = serde_json::from_str(old).expect("an old snapshot");
    assert!(snapshot.automix.is_none());
}
```

**Step 2 — типы**

```rust
/// One gesture of the playlist player.
pub enum AutoMixOp {
    /// Play this playlist from `from`, with this overlap at every joint.
    Start { playlist: i64, from: usize, fade_seconds: f64 },
    /// Stop after the track that is playing now ends the joint in flight, if any.
    Stop,
    /// Cut to the next track at once.
    Next,
}

/// What the playlist player is doing, as the window draws it.
pub struct AutoMixState {
    pub playlist: i64,
    /// Which row of the fixed queue plays now, counting from zero.
    pub position: usize,
    /// How many rows the queue holds.
    pub of: usize,
    pub current_path: String,
    pub next_path: String,
    pub fade_seconds: f64,
    /// `playing` | `fading` | `stopped`.
    pub phase: String,
}
```

`DjCommand::AutoMix { op }`; в `Snapshot`:

```rust
#[serde(default, skip_serializing_if = "Option::is_none")]
pub automix: Option<AutoMixState>,
```

Run: `cargo test -p dj-domain` → PASS.

Commit: `feat(domain): команда и состояние авто-плея плейлиста`.

### Task 3: множитель громкости стыка в микшере

**Files:**
- Modify: `crates/dj-mixer/src/lib.rs` (поля `Mixer` ~131, `mix_channel` ~476)
- Test: `crates/dj-mixer/tests/automix_gain.rs`

**Step 1 — тест**

```rust
#[test]
fn the_automix_gain_quiets_the_channel_and_its_monitor() {
    // A constant input at 0 dBFS, fader open, one channel on each side of the crossfader:
    // the channel with automix gain 0.5 must measure 6 dB down in the master and in the cue.
}
```

Второй тест — без ступеньки: смена 1.0 → 0.0 не должна давать скачка больше 0.01 между соседними сэмплами
синуса 1 кГц.

**Step 2 — реализация**

- `automix: Vec<f32>` и `automix_applied: Vec<f32>` рядом с `cross_applied`; `pub fn set_automix_gain(&mut self, index: usize, gain: f32)` кладёт цель;
- в `mix_channel`: `let automix_target = self.automix.get(index).copied().unwrap_or(1.0);` и интерполяция внутри
  блока ровно как у `cross_applied` (шаг `(target - from)/frames`);
- умножить в двух местах: `to_master = sample * channel_gain * cross * automix;` и посыл в наушники
  `self.cue[index] += sample * trim * automix;` — иначе наушники слышат уходящий трек в полную силу, когда в
  комнате он уже ушёл.

Run: `cargo test -p dj-mixer` → PASS.

Commit: `feat(mixer): собственный множитель канала для стыка авто-плея`.

### Task 4: планировщик очереди

**Files:**
- Create: `apps/dj-engine/src/automix.rs`
- Modify: `apps/dj-engine/src/lib.rs` (`pub mod automix;`), `apps/dj-engine/src/main.rs` (ветка `Routed::AutoMix`)
- Test: `apps/dj-engine/tests/automix_plan.rs`

**Шаг 1 — тест** (очередь из четырёх путей, треки по 8 с, fade 2 с):

```rust
#[test]
fn the_next_track_is_asked_for_before_the_joint() {
    let mut plan = automix::Plan::new(3, vec!["/a".into(), "/b".into()], 0, 2.0, 48_000);
    plan.observe_playing(6 * 48_000 - 48_000, 8 * 48_000 - 6 * 48_000 + 48_000);
    assert!(plan.wanted_preload().is_none(), "a second early is too early");
    plan.observe_playing(6 * 48_000, 2 * 48_000);
    assert!(plan.wanted_preload().is_some(), "two seconds before the end is the moment");
}
```

**Step 2 — реализация**

```rust
/// The queue of a playlist that plays itself, and how far it has come.
pub struct Plan {
    pub playlist: i64,
    pub queue: Vec<String>,
    pub at: usize,
    pub fade_frames: u64,
    /// How much earlier than the joint the next track must be in its deck: the load is a decode, and a
    /// decode that starts at the joint starts the joint late.
    pub lead_frames: u64,
}
```

`lead_frames = fade_frames + 5 * rate` (5 секунд запаса; значение — в константу `PRELOAD_LEAD_SECONDS`).
Ветка `Routed::AutoMix` в `main.rs`: `Start` читает `Index::reader_default()?.playlist_tracks(playlist)`,
отбрасывает строки без файла, ставит поток планировщика и **`continue`** (иначе команда уйдёт в аудиограф и
получит `NotSupported` — тот же баг, что был у плейлистов).

Run: `cargo test -p dj-engine --test automix_plan` → PASS.

Commit: `feat(engine): планировщик очереди авто-плея`.

### Task 5: точный старт и кривая в аудиоколбэке

**Files:**
- Modify: `apps/dj-engine/src/lib.rs` (`EngineGraph::render_block`, перед `deck.render`)
- Test: `apps/dj-engine/tests/automix_fade.rs`

**Step 1 — тест на числа** (два синуса 8 с, fade 2 с, рендер 12 с):

- на 5.9 с второй трек ещё молчит (0.0);
- на 7.0 с (середина фейда) уровень каждого ≈ −3.0 дБ от своего одиночного, суммарная мощность в фейде
  постоянна ±0.2 дБ;
- на 8.0 с первый ровно 0, второй на своём уровне;
- на 8.5 с первый стоит (`position` не растёт).

**Step 2 — реализация**

- в начале блока, после применения команд: если фаза `Playing` и `remaining(current) <= fade_frames` →
  `next.play()`, `fade_started_at` = сэмпл клока, фаза `Fading`;
- в `Fading` для каждой деки посчитать цель и передать пару (from, to) в микшер (см. Task 3), чтобы кривая шла
  по кадрам, а не по блокам;
- конец фейда: `current.pause()`, сдвиг очереди на единицу, фаза `Playing`, публикация; если очередь кончилась —
  `Stop` и `cells.set_automix(None)`.

Аллокаций в колбэке нет: кривая считается из `fade_frames` и номера кадра.

Run: `cargo test -p dj-engine --test automix_fade` → PASS.

Commit: `feat(engine): стык двух дек по сэмпловому счёту`.

### Task 6: состояние в снапшоте

**Files:**
- Modify: `apps/dj-engine/src/lib.rs` (`StateCells`: `set_automix`, `publish`)
- Test: `apps/dj-engine/tests/automix_state.rs`

Тест: после старта в снапшоте `automix.phase == "playing"`, `position == 0`, `of == 4`, `next_path` равен второй
строке; в фейде — `"fading"`; после последнего — `automix` отсутствует.

Commit: `feat(engine): состояние авто-плея в снапшоте`.

### Task 7: оболочка — кнопка и настройка

**Files:**
- Modify: `apps/dj-ui/src/BridgeClient.h/.cpp` (`automixStart(qint64 playlist, int from, double fadeSeconds)`,
  `automixStop()`, `automixNext()`, чтение `snapshot.automix`)
- Modify: `apps/dj-ui/qml/browser/BrowserPanel.qml` — в шапке плейлиста кнопка `playlistPlay` (▶ / ■) рядом с
  `browserPlace`, подпись `Auto-mix · 3 of 12`; в `playlistMenu` — пункты `playlistAutoMix` и
  `playlistAutoMixStop`, взаимно исключающие по состоянию
- Modify: `apps/dj-ui/qml/settings/SettingsWindow.qml`, `apps/dj-ui/src/EngineSettings.cpp` — поле
  «Fade between tracks, s» (0.5…30); значение читается при старте и уходит в команду `Start`, поэтому
  работает без перезапуска движка (в отличие от прочих настроек движка)

Старт берёт выбранную строку, если выбрана ровно одна, иначе — начало плейлиста (вопрос 2).

Проверка руками: плейлист из двух треков, fade 2 → нажатие ▶ играет оба, стык слышен, ■ возвращает ручки.

Commit: `feat(ui): кнопка авто-плея плейлиста и настройка стыка`.

### Task 8: UI-проверка

**Files:**
- Modify: `apps/dj-ui/src/checks/PlaylistChecks.cpp` (или новый `--automix-check` в `BrowserChecks.cpp`)
- Modify: `scripts/ui.sh`

Проверка по образцу `--playlist-add-check`: плейлист из двух 8-секундных треков, `fade_seconds = 1`, старт
через `automixStart`, ожидание 10 с:

- в снапшоте `automix.position == 1`, `phase == "playing"`;
- в шапке — «Auto-mix · 2 of 2»;
- первый трек стоит (`deck A` не играет), второй играет.

Печать: `dj-ui: the playlist played itself: track 2 began 1.0 s before the end of track 1`.

Run: `bash scripts/ui.sh --automix-check` → PASS.

Commit: `test(ui): авто-плей плейлиста в две деки`.

## 4. Проверки целиком

```
nix develop --command bash -c 'cargo fmt --all && cargo clippy -q --workspace --all-targets -- -D warnings && cargo test -q --workspace'
nix develop --command bash -c 'bash scripts/ui.sh --build-only'
nix develop --command bash -c 'bash scripts/ui.sh --automix-check'
nix develop --command bash -c 'bash scripts/ui.sh --playlist-check'
nix develop --command bash -c 'bash scripts/ui.sh --preview-check'
nix develop --command bash -c 'bash scripts/check.sh'
```

## 5. Риски

- **Гонка загрузки:** дека может оказаться занятой (диджей успел загрузить руками) → `Busy`; правило: автомикс
  не перебивает руки, а сообщает и берёт другую свободную деку; если свободных нет — стоп.
- **Фейдеры внизу.** По умолчанию канал закрыт (`ChannelSettings::default`, `fader: 0.0`), поэтому множителя
  недостаточно, чтобы автомикс был слышен. Это вопрос 1, и от него зависит Task 7.
- **`remaining_frames` и key lock.** Остаток уже учитывает `lead()`; считать по `remaining_frames`, не по
  `position() + duration`.
- **Трек короче стыка** (решения 8): фейд укорачивается, а не «съедает» весь трек.
- **Правка плейлиста во время игры** не меняет очередь (решение 1) — это надо сказать в шапке списка, иначе
  выглядит как потеря строки.
- **Команда в графе.** Ветка `Routed::AutoMix` обязана заканчиваться `continue`; иначе повторится история с
  `NotSupported` (было 03.12 и стоило полудня поисков).

## 6. Открытые вопросы

1. **Кто владеет фейдерами и кроссфейдером во время авто-плея.**
   (a) автомикс ставит фейдеры двух дек в единицу и центрует кроссфейдер, на стопе возвращает как было —
   слышно всегда, но ручки диджея двигаются сами;
   (b) автомикс только множитель, фейдеры открывает диджей — ручки не трогаем, но при закрытых фейдерах
   нажатие ▶ даёт тишину.
   Рекомендация: (a), с записью прежних значений и возвратом. **Блокирует старт: да.**
2. **Начало:** с выбранной строки или с первой в плейлисте? Рекомендация: с выбранной, если выбрана одна, иначе
   с первой. Не блокирует.
3. **Кривая стыка:** equal-power (постоянная громкость на слух) или линейная (проще, но провал в середине).
   Рекомендация: equal-power. Не блокирует.
4. **После последнего трека:** стоп или повтор плейлиста по кругу. Рекомендация: стоп. Не блокирует.
5. **Фейд в наушниках:** повторять громкость комнаты или держать монитор в полную силу. Рекомендация: повторять
   (иначе в наушниках уходящий трек звучит поверх приходящего). Не блокирует.
6. **Пропуск трека** (`Next`) сразу или позже. Рекомендация: сразу, стоит десяток строк. Не блокирует.

Быстрый ответ: «1 — а, остальное по рекомендациям».
