# Автовоспроизведение плейлиста (AutoMix) — план

> **Состояние на 03.12.2026, до работы:** не начато. Реализуется **только** первый алгоритм: фейд-аут за N секунд до конца
> текущей композиции и одновременный фейд-ин следующей. Прочие алгоритмы (по темпу, по точкам входа, по
> структуре) — позже, и план их не описывает.
>
> **Состояние на 03.12.2026, 08:20:** **сделано** (Tasks 1–10, коммиты `2a3d0122` … `c3067c6d`). Ниже — что
> где лежит, чем проверено и чем реализация отличается от плана. Не проверено руками: живой контроллер (кнопка
> на `playlists.automix` и «призрак» на реальных фейдерах) и `AutoMix::Next`.
>
> **Правка после ответа владельца (03.12, вечер):** фейд идёт **только программными фейдерами каналов**;
> кроссфейдер не трогается; аппаратные фейдеры в авто-плее игнорируются; выход — отдельное действие под кнопку
> контроллера; вводится общее правило взятия фейдера (1 % / 5 %). Пункты прежнего плана про `automix_gain` и
> «кто владеет фейдерами» сняты.

**Цель:** кнопка на плейлисте играет его целиком: треки идут один за другим, стык — перекрёстный фейд длиной
N секунд, N настраивается. Руки диджея в этом не участвуют.

**Архитектура:** очередь движок читает из индекса по id плейлиста; следующая композиция заранее грузится в
свободную деку тем же потоком загрузчика, что и ручная; момент старта и кривая громкости считаются в
аудиоколбэке по сэмпловому счётчику. Громкость стыка — это **программные фейдеры двух каналов**, которые в
режиме авто-плея ведёт движок; аппаратные фейдеры в это время только записываются, а после выхода берут
управление обратно по общему правилу «взятия» (pickup). Состояние публикуется в снапшоте, окно только рисует.

**Стек:** Rust (движок, микшер, домен, контроллер), Qt/QML (оболочка), SQLite-индекс (очередь), `dj-config`.

---

## 1. На что опираемся в дереве (проверено чтением)

| Что | Где |
| --- | --- |
| Маршрутизация команд | `apps/dj-engine/src/lib.rs:2700` (`route`), ветки — в `apps/dj-engine/src/main.rs` |
| Правило ветки: **не проваливаться в граф** | `Routed::Playlists` / `Routed::PlaylistQuery` заканчиваются `continue`; без него команда уходит в аудиограф и получает `NotSupported` (баг 03.12) |
| Загрузка деки | `Routed::Load` → `work.loads` (`main.rs:2692`), поток загрузчика `main.rs:1792`; играющая дека отказывает `Busy` |
| Рендер блока | `EngineGraph::render_block`, `apps/dj-engine/src/lib.rs:3640+`: команды → `deck.render` → `process_fx` → `mix_channel` → `finish_block` → `cells.publish` |
| Фейдер канала сегодня | `DjCommand::SetChannelFader { deck, position }` (`crates/dj-domain/src/lib.rs:811`) → `mixer.set_channel(… fader: position …)` (`apps/dj-engine/src/lib.rs:387`) |
| Микшер | `crates/dj-mixer/src/lib.rs:476` `mix_channel`: `channel_gain = trim * fader` (~488), `to_master = sample * channel_gain * cross` (~516), сглаживание кроссфейдера `cross_applied` (~491) — образец для сглаживания фейдера |
| Дека | `position()` (`crates/dj-deck/src/lib.rs:888`), `remaining_frames` в публикуемом состоянии (~3028), `play()` / `pause()` (1058 / 1070) |
| Очередь | `Index::playlist_tracks(playlist)` — уже используется `playlists::page` (`apps/dj-engine/src/playlists.rs:48`) |
| Настройки | `crates/dj-config/src/lib.rs:745+` — `PreviewSettings` как образец (`#[serde(default, deny_unknown_fields)]`, `clamped()`) |
| Снапшот | `crates/dj-domain/src/lib.rs:2246` `Snapshot`, поля с `#[serde(default, skip_serializing_if …)]` |
| Намерения контроллера | `crates/dj-controller-core/src/mapping.rs:20` `Intent`, имена — `mixer_intent_for` (~401): `"mixer.record"`, `"browser.preview"` |
| Прецедент «рука берёт ручку» | `Intent::Tempo` + `PitchFader` (`mapping.rs:129`): тембровый фейдер **относительный**, ровно чтобы ручка не прыгала |

## 2. Решения

**Приняты владельцем (03.12):**

1. Кроссфейдер в авто-плее **не трогается вообще**.
2. Фейд-ин и фейд-аут делает **только программный фейдер канала** (тот, что в окне). В режиме авто-плея он
   ведётся движком независимо от аппаратного.
3. Аппаратные фейдеры в авто-плее игнорируются: их движение не меняет ни громкость, ни раскладку — только
   запоминается, чтобы окно могло показать «призрак» позиции.
4. Выход из режима — **отдельное действие приложения**, на него вешается кнопка контроллера.
5. **Общее правило для любого режима:** аппаратный фейдер берёт программный только когда разница между ними
   ≤ 1 %. Если фейдер незадолго до этого уже был под управлением аппарата — порог смягчается до 5 %, чтобы
   резкое движение не теряло захват.
6. Выход из авто-плея фейдеры не двигает: они остаются там, где их оставил движок; аппаратные — вне захвата,
   и диджей берёт их обратно по правилу 5 (см. вопрос 2).
7. Очередь фиксируется в момент старта; правки плейлиста применяются со следующего запуска.
8. Играют две деки (текущая и следующая), обе из свободных; свободна одна — отказ с сообщением.
9. Кривая стыка — equal-power (`cos/sin`), длина `fade_seconds`, по умолчанию 4.0, кламп 1…30
   (дроби убраны после замечания владельца: поле в настройках — счётчик целых секунд).
10. Старт следующей — ровно на сэмпле «конец текущей − fade_frames», по сэмпловому счётчику движка.
11. После последней композиции — стоп, без зацикливания.
12. Следующая не загрузилась или не декодировалась — пропуск к следующей, строка в журнал и в `lastAction`.
13. Трек короче двух длин фейда — фейд = половина остатка; короче секунды — стык без фейда.

## 3. Модель фейдера: программный, аппаратный и «взятие»

Три величины на канал (новый `FaderBank` в движке, рядом с местом, где применяются команды):

| Поле | Смысл |
| --- | --- |
| `software` | то, чем реально микшируется (сегодня это `ChannelSettings::fader`) |
| `hardware` | последняя позиция, о которой сказал контроллер |
| `attached` | ведёт ли аппарат программный фейдер прямо сейчас |

Правило на каждое движение аппарата (`DjCommand::SetChannelFader`):

```text
radius = recently_attached ? 0.05 : 0.01     // recently = в пределах 2 с по сэмпловому клоку
if !attached && |position - software| <= radius { attached = true }
if attached { software = position; last_attached = clock }
hardware = position                          // записывается всегда, для «призрака»
```

Любой **не аппаратный** писатель фейдера (авто-плей, будущие пресеты, «вернуть как было») снимает захват:
`attached = false`. Иначе следующее движение аппарата вернуло бы фейдер туда, откуда диджей его только что увёл.

Почему радиусы такие: у аппаратного фейдера 7 бит, шаг ≈ 0.8 %, поэтому 1 % — это «в пределах одного шага», и
дотянуть руку до программного значения реально. 5 % после недавнего управления — тот самый запас на резкое
движение, о котором просил владелец (решение 5).

**«Призрак» в окне обязателен.** Пока канал не в захвате, на слайдере рисуется метка позиции аппаратного
фейдера (тонкая риска под бегунком). Без неё правило 1 % невидимо, и дёрганье фейдера выглядит как «сломалось».

**Отвергнутая альтернатива (для протокола).** Тот же приём, что у тембрового фейдера: сделать канальный фейдер
относительным (`PitchFader` в `mapping.rs:129`). Отвергнуто: канальный фейдер диджей читает глазами как
абсолютную величину, а относительный слайдер не даёт вернуться в известную точку.

## 4. Задачи

### Task 1: настройка длительности фейда

**Files:**
- Modify: `crates/dj-config/src/lib.rs` (рядом с `PreviewSettings`, ~745)
- Modify: `docs/operations/settings.md`
- Test: `#[cfg(test)]` в том же файле

**Step 1 — падающий тест**

```rust
#[test]
fn the_fade_is_a_length_a_dj_could_use() {
    assert_eq!(AutoMixSettings::default().fade_seconds, 4.0);
    assert_eq!(AutoMixSettings { fade_seconds: 0.0 }.clamped().fade_seconds, 0.5,
               "a fade shorter than half a second is a cut");
    assert_eq!(AutoMixSettings { fade_seconds: 300.0 }.clamped().fade_seconds, 30.0,
               "half a minute is not a mix any more");
}
```

Run: `nix develop --command cargo test -p dj-config the_fade_is_a_length` → «cannot find type».

**Step 2 — реализация**

```rust
/// How a playlist plays itself: the overlap of two tracks at the joint (owner's request, 03.12).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutoMixSettings {
    /// Seconds of overlap at the joint.
    pub fade_seconds: f64,
}
impl Default for AutoMixSettings {
    fn default() -> Self { Self { fade_seconds: 4.0 } }
}
impl AutoMixSettings {
    #[must_use]
    pub fn clamped(&self) -> Self { Self { fade_seconds: self.fade_seconds.clamp(0.5, 30.0) } }
}
```

Плюс поле `pub automix: AutoMixSettings` в `Settings` (рядом с `preview`) и таблица `[automix]` по умолчанию.
Run: `cargo test -p dj-config` → PASS. В `settings.md` — строка про `[automix] fade_seconds`.

Commit: `feat(config): длительность стыка для авто-плея плейлиста`.

### Task 2: команда и состояние на проводе

**Files:**
- Modify: `crates/dj-domain/src/lib.rs` (`DjCommand::AutoMix`, `AutoMixOp`, `AutoMixState`, поле в `Snapshot`)
- Test: `crates/dj-domain/tests/wire_format.rs`

**Step 1 — тест по точным байтам**

```rust
#[test]
fn the_payload_of_an_auto_mix_start_is_a_command_the_engine_knows() {
    let payload = r#"{"AutoMix":{"op":{"Start":{"playlist":3,"from":0,"fade_seconds":4.0}}}}"#;
    let command: DjCommand = serde_json::from_str(payload).unwrap_or_else(|e| panic!("start: {e}"));
    assert!(matches!(command, DjCommand::AutoMix { op: AutoMixOp::Start { playlist: 3, .. } }));
    let stop: DjCommand = serde_json::from_str(r#"{"AutoMix":{"op":"Stop"}}"#).expect("stop");
    assert!(matches!(stop, DjCommand::AutoMix { op: AutoMixOp::Stop }));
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
    /// Stop the joints; the track that plays goes on playing.
    Stop,
    /// Begin the joint with the next track now.
    Next,
}

/// What the playlist player is doing, as the window draws it.
pub struct AutoMixState {
    pub playlist: i64,
    /// Which row of the fixed queue plays now, counting from zero.
    pub position: usize,
    pub of: usize,
    pub current_path: String,
    pub next_path: String,
    pub fade_seconds: f64,
    /// `playing` | `fading` | `stopped`.
    pub phase: String,
}
```

`DjCommand::AutoMix { op }`; в `Snapshot` — `#[serde(default, skip_serializing_if = "Option::is_none")] pub automix: Option<AutoMixState>`.

Run: `cargo test -p dj-domain` → PASS. Commit: `feat(domain): команда и состояние авто-плея плейлиста`.

### Task 3: микшер — фейдер без ступенек на границе блока

**Files:**
- Modify: `crates/dj-mixer/src/lib.rs` (поля `Mixer` ~131, `mix_channel` ~476)
- Test: `crates/dj-mixer/tests/fader_ramp.rs`

Сегодня `channel_gain = trim * fader` берётся на весь блок: фейдер, сдвинутый между блоками, даёт ступеньку
громкости — щелчок, и в авто-плее это 200 ступенек в секунду.

**Step 1 — тест:** синус 1 кГц, фейдер меняется с 1.0 на 0.0 между блоками → максимальная разница соседних
сэмплов не больше, чем у того же синуса с постоянным фейдером, умноженная на 1.5.

**Step 2 — реализация:** `fader_applied: Vec<f32>` рядом с `cross_applied`; в `mix_channel` — интерполяция
`fader_from → fader_target` по кадрам блока, ровно как сделано для кроссфейдера (~491–510).

Run: `cargo test -p dj-mixer` → PASS. Commit: `feat(mixer): фейдер канала сглаживается внутри блока`.

### Task 4: взятие фейдера (общее правило 1 % / 5 %)

**Files:**
- Create: `apps/dj-engine/src/faders.rs` (`FaderBank`)
- Modify: `apps/dj-engine/src/lib.rs` (применение `DjCommand::SetChannelFader` ~387, `StateCells` — публикация `hardware`/`attached`)
- Test: `apps/dj-engine/tests/fader_takeover.rs`

**Step 1 — тесты (числа, не «работает»):**

```rust
#[test]
fn a_hand_that_is_far_away_does_not_take_the_fader() {
    let mut faders = FaderBank::with_software(&[1.0], 48_000);
    faders.hardware_moved(0, 0.5, 0);            // рука внизу, программный вверху
    assert_eq!(faders.software(0), 1.0, "a distance of 50 % must not grab");
    faders.hardware_moved(0, 0.995, 1);          // рука подошла к программному значению
    assert_eq!(faders.software(0), 0.995, "within one step it grabs");
    faders.hardware_moved(0, 0.2, 2);            // и дальше ведёт 1:1, без проверки радиуса
    assert_eq!(faders.software(0), 0.2);
}

#[test]
fn a_fader_that_was_just_under_the_hand_takes_a_fast_move() {
    let mut faders = FaderBank::with_software(&[0.5], 48_000);
    faders.hardware_moved(0, 0.505, 0);          // захват
    faders.release(0);                            // снят (например, авто-плей отпустил)
    faders.hardware_moved(0, 0.545, 48_000);     // через секунду, разница 4 %
    assert_eq!(faders.software(0), 0.545, "within 5 % after recent control it grabs again");
    faders.release(0);
    faders.hardware_moved(0, 0.70, 3 * 48_000);  // через три секунды, разница 15 %
    assert_eq!(faders.software(0), 0.545, "after the window the radius is back to 1 %");
}

#[test]
fn a_non_hand_writer_releases_the_fader() {
    let mut faders = FaderBank::with_software(&[1.0], 48_000);
    faders.hardware_moved(0, 1.0, 0);            // захвачен
    faders.set_software(0, 0.3);                  // авто-плей повёл фейдер
    faders.hardware_moved(0, 0.9, 10);            // рука дёрнулась
    assert_eq!(faders.software(0), 0.3, "the hand must not pull the fader back");
}
```

**Step 2 — реализация:** `FaderBank { software: Vec<f32>, hardware: Vec<f32>, attached: Vec<bool>, last_attached: Vec<u64> }`,
радиусы `PICKUP_RADIUS = 0.01`, `PICKUP_RADIUS_RECENT = 0.05`, окно `RECENT_SECONDS = 2`.
`SetChannelFader` проходит через банк, а не пишет `mixer.set_channel` напрямую.

Run: `cargo test -p dj-engine --test fader_takeover` → PASS. Commit: `feat(engine): взятие канального фейдера рукой (1 %/5 %))`.

### Task 5: планировщик очереди

**Files:**
- Create: `apps/dj-engine/src/automix.rs`
- Modify: `apps/dj-engine/src/main.rs` (ветка `Routed::AutoMix`, **обязательно с `continue`**)
- Test: `apps/dj-engine/tests/automix_plan.rs`

```rust
#[test]
fn the_next_track_is_asked_for_before_the_joint() {
    let mut plan = automix::Plan::new(3, vec!["/a".into(), "/b".into()], 0, 2.0, 48_000);
    plan.observe_playing(5 * 48_000, 3 * 48_000);
    assert!(plan.wanted_preload().is_none(), "three seconds early is too early");
    plan.observe_playing(6 * 48_000, 2 * 48_000);
    assert!(plan.wanted_preload().is_some(), "two seconds before the end is the moment");
}
```

`lead_frames = fade_frames + PRELOAD_LEAD_SECONDS (5) * rate`. `Start` читает
`Index::reader_default()?.playlist_tracks(playlist)`, отбрасывает пустые пути, ставит поток планировщика,
кладёт `LoadRequest` следующей деки за `lead_frames` до конца текущей.

Run: `cargo test -p dj-engine --test automix_plan` → PASS. Commit: `feat(engine): планировщик очереди авто-плея`.

### Task 6: стык в аудиоколбэке

**Files:**
- Modify: `apps/dj-engine/src/lib.rs` (`EngineGraph::render_block`, перед `deck.render`)
- Test: `apps/dj-engine/tests/automix_fade.rs`

**Step 1 — тест на числа** (два синуса 8 с, fade 2 с, рендер 12 с):

- 5.9 с: второй трек молчит (ровно 0.0);
- 7.0 с (середина стыка): каждый трек −3.0 дБ от своего одиночного уровня, суммарная мощность постоянна ±0.2 дБ;
- 8.0 с: первый ровно 0, второй на своём уровне;
- 8.5 с: первый стоит (`position` не растёт), фаза `playing`;
- кроссфейдер всё это время равен тому, что был до старта (тест читает его значение).

**Step 2 — реализация:** в начале блока, после применения команд:

- фаза `playing` и `remaining(current) <= fade_frames` → `next.play()`, запомнить `fade_started_at`, фаза `fading`;
- в фазе `fading` писать **программные фейдеры** двух каналов: `from = cos(t·π/2)`, `to = sin(t·π/2)` (через
  `FaderBank::set_software`, что снимает захват с этих каналов — решение 2), кроссфейдер не трогается;
- конец стыка: `current.pause()`, сдвиг очереди, фаза `playing`; очередь кончилась — `Stop` и `automix = None`.

Аллокаций в колбэке нет: кривая считается из `fade_frames` и номера кадра.

Run: `cargo test -p dj-engine --test automix_fade` → PASS. Commit: `feat(engine): стык двух дек программными фейдерами`.

### Task 7: состояние в снапшоте

**Files:**
- Modify: `apps/dj-engine/src/lib.rs` (`StateCells::set_automix`, `publish`; у канала — `hardware` и `attached`)
- Test: `apps/dj-engine/tests/automix_state.rs`

Тест: после старта `automix.phase == "playing"`, `position == 0`, `of == 4`; в стыке — `"fading"`; после
последнего — `automix` отсутствует. Отдельно: у канала, взятый рукой, `attached == true`, `hardware` равен
последней позиции контроллера.

Run: `cargo test -p dj-engine --test automix_state` → PASS. Commit: `feat(engine): состояние авто-плея в снапшоте`.

### Task 8: кнопка контроллера на выход из режима

**Files:**
- Modify: `crates/dj-controller-core/src/mapping.rs` (`Intent::AutoMix`, `mixer_intent_for`)
- Modify: `apps/dj-controller/src/main.rs` (перевод намерения в команду)
- Test: `crates/dj-controller-core/tests/` (существующий тест намерений)

```rust
Intent::AutoMix => DjCommand::AutoMix { op: AutoMixOp::Stop },   // лампа горит, пока режим включён
```

Имя для раскладки — `"playlists.automix"` в `mixer_intent_for` (~401), рядом с `"mixer.record"`.
Тест: `mixer_intent_for("playlists.automix") == Some(Intent::AutoMix)`, лампа следует за `snapshot.automix.is_some()`.

Run: `cargo test -p dj-controller-core` → PASS. Commit: `feat(controller): кнопка выхода из авто-плея`.

### Task 9: оболочка — кнопка, призрак фейдера, настройка

**Files:**
- Modify: `apps/dj-ui/src/BridgeClient.h/.cpp` — `automixStart(qint64 playlist, int from, double fadeSeconds)`,
  `automixStop()`, `automixNext()`, чтение `snapshot.automix` и `deck.hardware/attached`
- Modify: `apps/dj-ui/qml/browser/BrowserPanel.qml` — в шапке плейлиста `playlistPlay` (▶ / ■) рядом с
  `browserPlace`, подпись `Auto-mix · 3 of 12`; в `playlistMenu` — `playlistAutoMix` / `playlistAutoMixStop`
- Modify: `apps/dj-ui/qml/mixer/*` — «призрак» аппаратного фейдера под бегунком, пока `attached == false`
- Modify: `apps/dj-ui/qml/settings/SettingsWindow.qml`, `apps/dj-ui/src/EngineSettings.cpp` — поле
  «Fade between tracks, s» (0.5…30): значение читается при старте и уходит в команду `Start`, поэтому работает
  без перезапуска движка

Старт берёт выбранную строку, если выбрана ровно одна, иначе — начало плейлиста.

Проверка руками: плейлист из двух треков, fade 2 → ▶ играет оба, стык слышен, аппаратный фейдер дёргается и
ничего не меняет, ■ прекращает стыки; после ■ фейдер берётся рукой только у самого программного значения
(видно по «призраку»).

Commit: `feat(ui): авто-плей плейлиста, призрак аппаратного фейдера и настройка стыка`.

### Task 10: проверки оболочки

**Files:**
- Modify: `apps/dj-ui/src/checks/PlaylistChecks.cpp` (+ `--automix-check`, `--fader-takeover-check`)
- Modify: `scripts/ui.sh`

`--automix-check`: плейлист из двух 8-секундных треков, `fade_seconds = 1`, старт через `automixStart`,
ожидание 10 с → `automix.position == 1`, `phase == "playing"`, в шапке «Auto-mix · 2 of 2», первый трек стоит.

`--fader-takeover-check`: программный фейдер 1.0, послать `SetChannelFader` 0.4 → `snapshot.decks[0].fader`
остаётся 1.0; послать 0.995 → становится 0.995.

Commit: `test(ui): авто-плей и взятие фейдера проверены окном`.

## 5. Проверки целиком

```
nix develop --command bash -c 'cargo fmt --all && cargo clippy -q --workspace --all-targets -- -D warnings && cargo test -q --workspace'
nix develop --command bash -c 'bash scripts/ui.sh --build-only'
nix develop --command bash -c 'bash scripts/ui.sh --automix-check'
nix develop --command bash -c 'bash scripts/ui.sh --fader-takeover-check'
nix develop --command bash -c 'bash scripts/ui.sh --playlist-check'
nix develop --command bash -c 'bash scripts/ui.sh --preview-check'
nix develop --command bash -c 'bash scripts/check.sh'
```

## 6. Риски

- **Захват фейдера в момент стыка.** Стык снимает захват с двух каналов; если диджей в этот момент держит фейдер,
  его движение не подействует, пока он не подойдёт к программному значению. Это и есть решение 5, но в журнал
  стоит писать строку `fader 2 released by automix` — иначе выглядит как отказ железа.
- **Гонка загрузки:** дека занята (диджей успел загрузить руками) → `Busy`; автомикс не перебивает руки, берёт
  другую свободную деку; свободных нет — стоп.
- **`remaining_frames` и key lock.** Остаток уже учитывает `lead()`; считать по `remaining_frames`, а не по
  `position() + duration`.
- **Трек короче стыка** (решение 13): фейд укорачивается, а не «съедает» трек.
- **Правка плейлиста во время игры** не меняет очередь (решение 7) — это надо сказать в шапке, иначе выглядит
  как потеря строки.
- **Команда в графе.** Ветка `Routed::AutoMix` обязана заканчиваться `continue` — иначе повторится история с
  `NotSupported` (было 03.12).
- **Призрак без захвата** — не косметика: без него правило 1 % невидимо и выглядит как «фейдер не работает».

## 6b. Сведение по биту (запрос владельца 03.12, после того как заработал первый вариант)

Входящий трек сводится с играющим, если у обоих есть сетка и темпы ближе 10 %: скорость входящего ставится на
темп играющего, его первый бит — на фазу играющего, и за весь стык скорость плавно возвращается к собственной
(к концу фейда трек идёт со своей скоростью). Отключается галочкой «Match the beat» в Settings → Auto-mix под
«Overlap»; по умолчанию включено.

- Решение живёт в `automix::beat_joint` (`match_ratio`, `ratio_at`, `DeckClock` + `plan_sync` из `dj-sync`),
  поэтому проверяется без звуковой карты: тест `a_joint_starts_on_the_beat_of_the_track_that_plays` строит
  настоящую сетку и требует, чтобы фаза входящего на кадре старта стояла на фазе мастера.
- Стык в аудиоколбэке только применяет решение: `set_tempo_ratio(joint.ratio)`, `seek(joint.start_frame)`, на
  каждом блоке фейда — `ratio_at(matched, t)`, в конце фейда — ровно 1.0.
- Трек, который никто не мерил, не сводится: нет сетки — нет совпадения (догадка о бите хуже честного фейда).
- `--automix-check` теперь ставит второй трек с другим темпом (тот же файл с шапкой на 44.1 кГц: движок слышит
  120.00 и 110.25) и читает журнал движка: `the engine put the joint at ratio 1,0884 for tracks eight percent
  apart` — цифра приходит от движка, а не из арифметики проверки.

## 6c. Предел сведения — число в конфиге (запрос владельца 03.12)

`[automix] beat_match_percent` — насколько далеко могут стоять темпы, чтобы стык ещё сводился. По умолчанию 10,
допустимо 0…50 (0 — только совпадающие темпы, 50 — предел, дальше это уже не сведение), нечисло → 10. Поле в
Settings → Auto-mix предлагает 1…50 рядом с галочкой.

- Число идёт тем же путём, что и `fade_seconds`: окно читает файл при нажатии ▶ и кладёт в команду старта
  (`Start.beat_match_percent`, `#[serde(default = "ten")]`), движок держит его в `Slot` на весь прогон — следующий
  стык берёт то же число, даже если файл поменяли посреди сета.
- `match_ratio(from, to, percent)` и `beat_joint(..., percent)` принимают предел; `DEFAULT_BEAT_MATCH_PERCENT`
  остался только значением по умолчанию.
- Проверки: тест «одна пара, два предела, два ответа» (12 % при 10 — нет, при 15 — да; 0 — только равные темпы);
  wire-тест «клиент без числа просит десять» и «своё число доезжает»; `--automix-range-check` — поле 1…50 и запись
  25 в файл; `--automix-check` — одна и та же пара при пределе 10 сводится (шапка `beat matched`), при 5 — нет.

## 6d. Обе деки идут одним темпом (замечание владельца 03.12)

Первый вариант уводил к своему темпу только новый трек, и уходящий от него отставал: за четыре секунды стыка при
8 % разницы это около трети бита расхождения. Теперь уходящая дека идёт по своей прямой с того места, где стояла,
на темп нового трека: `joint.master_target_ratio = bpm_файла_нового / (bpm_уходящего / ratio_уходящего)`, и на каждом
кадре `slide(master_from, master_to, t)` рядом с `ratio_at(matched, t)` у нового.

- `slide(from, to, progress)` — общая прямая; `ratio_at(matched, t)` теперь частный случай `slide(matched, 1.0, t)`.
- `beat_joint(master, master_ratio, follower, enabled, percent)` получает скорость уходящей деки, чтобы перевести её
  слышимый темп в темп файла. `Joint` несёт оба конца. `Slot` хранит `master_from/master_to` до конца стыка.
- Инвариант: слышимый темп обеих дек совпадает на каждом кадре — проверен тестом на примере владельца (105 и 120,
  предел 15): `|105·ratio_in(t) − 120·ratio_out(t)| < 1e-9` для 21 точки фейда.
- Конец стыка: новый трек — ровно 1.0, уходящий — возвращается на свою скорость (`master_from`), затем pause.
- `--automix-check` теперь смотрит весь стык: уходящая дека заканчивает на ratio 0.9203 (цель 110.25/120 = 0.91875),
  а расхождение фаз за весь фейд — не больше 0.000 бита (порог 0.12). Без правки там было бы ~0.3.

## 6e. Общая волна показывает начала дополнительных сеток (запрос владельца 03.12)

`TrackOverview.qml` теперь читает `deckState.track.grid.segments` (`gridSegments`) и передаёт в свою полосу
`gridAnchors` — те же доли трека, что считает высокая полоса (`WaveformView.anchorMarks`): начало каждого
дополнительного участка сетки, кроме первого. Краску не трогали: `WaveformPainter` рисует якорь уголком сверху
(2×6 и 6×2 в цвете `marker`), поэтому обзор помечает смену темпа так же, как основная волна, но в масштабе всего
трека.

Проверка — в `--grid-check`: одиночная сетка не даёт ни одного уголка ни там, ни там; после `splitGrid` и смены
темпа участка на обеих полосах по одному уголку («the split is marked on both strips (tall 1, overview 1)»);
после `dropGridStretch` уголки снова исчезают. Заодно исправлен сам тест: он делил сетку на кадре `start + 64
доли`, то есть далеко за концом восьмисекундного фикстура, и уголок оказывался за границей полосы — теперь деление
на четырёх долях, внутри трека.

## 6a. Что сделано и где это лежит (03.12)

| Что | Где |
| --- | --- |
| Настройка стыка | `crates/dj-config/src/lib.rs` (`AutoMixSettings`), `docs/operations/settings.md` |
| Команда и состояние | `AutoMixOp`, `DjCommand::AutoMix`, `AutoMixState`, `Snapshot.automix`, `DeckSnapshot.hardware_fader/fader_attached` |
| Правило взятия фейдера | `crates/dj-mixer/src/faders.rs` (`FaderBank`), `Mixer::fader_hand_moved` / `set_fader_software` |
| Фейдер без ступенек | `crates/dj-mixer/src/lib.rs` (`fader_applied` в `mix_channel`) |
| Очередь и предзагрузка | `apps/dj-engine/src/automix.rs` (`Plan`, `Slot`, `run`), ветка `Routed::AutoMix` в `main.rs` |
| Стык | `EngineGraph::automix_step` в `apps/dj-engine/src/lib.rs` |
| Состояние в снапшоте | `StateCells::set_automix`, ячейки `hand`/`hand_attached` у деки |
| Кнопка контроллера | `Intent::AutoMixStop`, `"playlists.automix"` в `crates/dj-controller-core/src/mapping.rs` |
| Окно | `Bridge.automixStart/Stop/Next/autoMix()`, `playlistPlay`, `playlistAutoMixState`, пункты меню, строка «Overlap», `faderHand_<deck>` |
| Проверки | `--automix-check` (`scripts/ui.sh`), `crates/dj-mixer/tests/{fader_ramp,fader_takeover,automix_joint}.rs`, `apps/dj-engine/tests/automix_plan.rs`, `wire_format` |

**Чем проверено:** гейт (`fmt`, `clippy -D warnings`, `cargo test --workspace`) — зелёный; `--automix-check`
печатает «the playlist played itself: the second track came in and the player stood on row 2 of 2, then
stopped»; `--preview-check`, `--search-check`, `--columns-check`, `--playlist-add-check` (4 строки, шапка
`4 tracks · 0:32`, пункт Analyze) — зелёные.

**Отклонения от плана, сделанные по ходу:**

1. `FaderBank` живёт **в микшере**, а не в движке: фейдер — собственность полосы, и правило проверяется там же
   тестами крейта, без сборки графа. `SetChannelFader` в `apply()` зовёт `mixer.fader_hand_moved(...)`.
2. Найдена и исправлена ошибка сборки команды: без вложенного ключа `"op"` (`{"AutoMix":{"Start":…}}` вместо
   `{"AutoMix":{"op":…}}`) движок не разбирает команду **и молча закрывает связь** — ни отказа, ни строки в
   журнале. Проверка поймала это на первом прогоне.
3. Проверка `--automix-check` поднята на два реальных восьмисекундных файла и настоящий движок с `--null-sink`:
   стык слышен как смена строки в состоянии игрока, а не как число в тесте.

**Догоняющая правка (03.12, после «кнопка ничего не делает», `f3952b38`):** проверка звала
`bridge.automixStart` из C++ и потому не касалась пути «кнопка → QML → команда». Нажатие упало на трёх
ошибках оболочки: `Browser.playlistPositions()` вместо `browser.playlistPositions()`; `QVariantMap.length`
в QML; и состояние, читаемое вызовом функции, у которого нет NOTIFY, — надпись не могла обновиться в принципе.
Теперь `--automix-check` **нажимает настоящую кнопку** по её координатам и требует смену ▶ → ■ → ▶ вокруг
стыка. Правило на будущее: проверка интерфейса нажимает то, что нажимает человек, а не зовёт то, что за этим
нажатием стоит.

**Осталось непроверенным:** живой контроллер (кнопка `playlists.automix` и метка руки на физических фейдерах),
жест `Next`, и поведение на треке короче стыка (решение 13 — только код, без прогона).

## 7. Открытые вопросы

~~1. Кто владеет фейдерами и кроссфейдером во время авто-плея?~~ — отвечено 03.12: кроссфейдер не трогается,
фейд идёт программными фейдерами, аппаратные игнорируются, выход — отдельное действие под кнопку, взятие по
правилу 1 %/5 % (решения 1–5).

2. **Что происходит с программными фейдерами при выходе из режима** (решение 6 сейчас: остаются как есть, канал
   вне захвата, диджей берёт рукой). Альтернатива — вернуть значения, которые были до старта авто-плея.
   Цена первого: после ■ громкость остаётся такой, какой её оставил движок, и рука должна дойти до неё; цена
   второго: если диджей за время авто-плея подкрутил что-то ещё, возврат отменит и это.
   Рекомендация: оставить как есть. **Блокирует: нет** (можно менять позже одной строкой).
3. **Начало:** с выбранной строки или с первой в плейлисте? Рекомендация: с выбранной, если выбрана одна, иначе
   с первой. Не блокирует.
4. **Кривая стыка:** equal-power (постоянная громкость на слух) или линейная (проще, но провал в середине).
   Рекомендация: equal-power. Не блокирует.
5. **После последнего трека:** стоп или повтор плейлиста по кругу. Рекомендация: стоп. Не блокирует.
6. **Пропуск трека** (`Next`) сразу или позже. Рекомендация: сразу — он же нужен, если следующий файл битый.
   Не блокирует.

Быстрый ответ: «остальное по рекомендациям».
