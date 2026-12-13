# Base Analyzer и Detailed Analyzer — общий план доработок

Статус: решение по ключу принято (Base — `openkeyscan3`, Detailed наследует), код не тронут. Заменяет прошлый набросок «Detailed analyze» целиком и включает определение тональности (вход — `tmp/key-detect/`) и настроение/валентность.

## 0. Два анализатора

### 0.1 Base Analyzer

Что: сетка (темп + beatgrid) и тональность, записанные в `.djmeta` и в индекс. Громкость и waveform идут своими путями (загрузка трека и кеш) и в Base Analyzer не входят, но в «паспорт» трека входят.

Когда: только по кнопке «Analyze…». В импорт и при загрузке на деку не входит.

Цена: 2–3 полных декода + модель удара + детектор ключа. Обязан оставаться быстрым — это интерактивная кнопка, а не «deep».

Точки: `run_analysis` (`apps/dj-engine/src/lib.rs:4706`), `analyze_file` (`apps/dj-engine/src/meta.rs:360`), `measure_grid` (`apps/dj-engine/src/meta.rs:386`), `measure_key` (`apps/dj-engine/src/meta.rs:417`), команда `AnalyzeTracks` (`crates/dj-domain/src/lib.rs:644`), роутинг (`apps/dj-engine/src/lib.rs:2991`), обработка (`apps/dj-engine/src/main.rs:3626`).

### 0.2 Detailed Analyzer

Что: Base целиком + deep-1 (дешёвые признаки без модели) + deep-2 (признаки из стемов и настроение). Ключ не перемеряется — наследуется результат Base.

Когда: только по явной команде, on-demand; в импорт не входит.

Цена: Base + один общий декод на deep-1 + минуты на трек на стемы/CLAP.

Точки: новая команда `AnalyzeDetailed`, расширенный `AnalyzeState` (`crates/dj-domain/src/lib.rs:2140`), UI рядом с «Analyze…» (`apps/dj-ui/qml/browser/BrowserPanel.qml:2017`, `:2112`; `apps/dj-ui/qml/decks/DeckPanel.qml:1738` оставить базовым).

### 0.3 Общие правила

* Сохранённые сетка и ключ — решение диджея: `force=false` их не перемеряет, `analysis_lock` соблюдается (`apps/dj-engine/src/lib.rs:4718`).
* Прогресс и остановка — как у `run_analysis`, плюс `AnalyzeCancel` (`crates/dj-domain/src/lib.rs:651`).
* Нет модели — не ошибка: работает прежний путь. Это философия ADR-0012 и она сохраняется для ключа, стемов и настроения.

## 1. Тональность

### 1.1 Выбор

Выбран **`openkeyscan3`** (`openkeyscan3.pt`, MIT, 18.8 МБ). На официальных 604 GiantSteps — **71.03 % exact / 76.87 % weighted**; замер и скрипты — `tmp/keybench/`.

### 1.2 Решение

* **Base: `openkeyscan3`**. MIT, 18.8 МБ, CQT-фронтенд, ~130 мс на трек сверх CQT. При отсутствии модели — прежний хрома-детектор (`crates/dj-analysis/src/key.rs`) как fallback.
* **Detailed: ключ наследует от Base.** Своего детектора у Detailed нет: перемер на стемах/CLAP выигрыша не даёт, а расхождение Base/Detailed — источник путаницы.

### 1.3 Вход — CQT, а не STFT

Детектор ест constant-Q спектрограмму, не STFT и не mel. Параметры из `tmp/key-detect/MusicalKeyCNN/preprocess_data.py:34-35, 75-82` и `predict_keys.py:75-80`:

```
sr = 44100, hop_length = 8820, n_bins = 105, bins_per_octave = 24, fmin = 65
spec = log1p(|librosa.cqt(...)|)
chunk = spec[:, 0:-2]          # 103 частотных бина
```

Дальше global average pool → один ключ на весь трек; нарезка на окна не нужна, переменная длина не мешает.

Следствие: **главная инженерная работа — воспроизвести CQT в Rust** (librosa считает её фильтрбанком/матрицей поверх FFT). Нужен паритет-тест «Rust CQT == librosa CQT» на фикстуре, иначе модель получит не тот вход и ключ будет другим.

### 1.4 Выход и хранение

* class_id 0–23 → Camelot (`8A`/`8B`) → Open Key (`1m`/`1d`) для показа. Строка пишется в `meta.key`, как сейчас; нотация проекта (Open Key) сохраняется.
* Новые поля: `key_confidence` (softmax-вероятность) и `key_model` (id/version) — рядом с ключом в detailed-блоке.
* Индекс: колонка `musical_key` уже есть (`crates/dj-library/src/index.rs:149`); добавить `key_confidence` (скаляр), чтобы критерий «только уверенные ключи» работал через WHERE.

## 2. Признаки по ярусам

### 2.1 Base Analyzer
* grid: `bpm`, anchors, `beats_per_bar` (есть); добавить хранение `tempo_confidence` — считается (`crates/dj-analysis/src/tempo.rs:129`), но не сохраняется.
* key: строка (есть), `key_confidence`, `key_model`.

### 2.2 Deep-1 (без модели, один общий декод)
* `energy` — скаляр 0…1, нормированная энергия; формула фиксируется на этапе 0 по данным.
* `energy_curve [f32;32]` — свёртка onset/RMS-огибающей по сетке тактов.
* `onset_density` — onsets/сек из flux-огибающей.
* `danceability` — скаляр 0…1 (onset_density + bass_punch + темп); формула — на этапе 0.
* `loudness_db` — интегрированная громкость (gated RMS; `auto_gain_db` уже считается, но хранится только поправка).
* `bass_punch`, `crest_factor`, `lra` — из низкой полосы и 0.4-с блоков (переиспользовать логику `loudness.rs`).
* `band_balance` — доли баса/середины/верха из уже считаемых bucket'ов waveform (`waveform.rs:18-34`), нового декода не нужно.
* `intro_end_ms` / `outro_start_ms` — novelty (Foote) по той же сетке.
* `timbre_vec [f32;32]` — MFCC mean/std + centroid/rolloff/flatness.
* `arousal` — скаляр 0…1, производное от `energy`/`danceability` (возбуждение); без модели.
* `valence_proxy` — скаляр 0…1, эвристика: режим ключа (major выше minor), яркость (`band_balance.high`), `harmonic_ratio`; **явно proxy, не эталон**.

### 2.3 Deep-2 (стемы и настроение)
* `vocal_score` — скаляр 0…1 (вокальная энергия / полная).
* `vocal_activity [f32;64]` по тактам; lead/backing, если модель duality.
* `instrumental` — производное от `vocal_score` (порог), отдельным полем не хранить.
* `stem_balance [f32;6]`.
* `harmonic_ratio` — тональное/перкуссивное из стемов (заменяет HPSS-эвристику).
* `drum_onset_density` — чистая плотность по стему барабанов.
* `clean_intro` / `clean_outro` — флаги «вход/выход без вокала и без барабанов» для плавного сведения.
* `mood_tags` — CLAP zero-shot: скоры по фиксированному словарю настроений (аудиоэнкодер ONNX + предвычисленная матрица текстовых эмбеддингов).
* `valence` / `arousal` (уточнённые) — проекция словаря настроений на оси валентности/возбуждения; формула — на этапе 0.
* Уточнение `intro_end`/`outro_start` по входам барабанов/баса/вокала; опционально `drops`/`sections`.

### 2.4 Параметры для автосоздания плейлистов

Карта «критерий → параметр → откуда». `*` — считает генератор, не анализ.

| Критерий | Параметры | Откуда |
|---|---|---|
| Темп | `bpm`, `bpm_trend`, `tempo_confidence` | есть / Base |
| Гармония | `key`, `key_confidence`, Camelot-соседи* | есть / Base; *генератор |
| Энергия и дуга | `energy`, `energy_curve`, `loudness_db`, `lra` | deep-1 |
| Ритм и грув | `onset_density`, `bass_punch`, `danceability` | deep-1 |
| Вокал | `vocal_score`, `vocal_activity`, `instrumental`, lead/backing | deep-2 |
| Стиль и тембр | `timbre_vec`, `stem_balance`, `harmonic_ratio`, `band_balance`, `genre` | deep-1/2 + тег |
| Настроение | `mood_tags`, `valence`, `arousal`, `valence_proxy` | deep-1 (proxy) / deep-2 (CLAP) |
| Структура и тайминг | `duration_frames`, полезная длина (`stop`−`start`), `intro_end`, `outro_start`, `clean_intro/outro`, `drops` | есть + deep-1/2 |
| Метаданные и история | `rating`, `year`, `play_count`, `last_played`, artist/album | есть (индекс) |
| Уровень для бесшовного | `auto_gain_db` | есть |

Уже существующие параметры (`duration_frames`, `rating`, `year`, `play_count`, `last_played_ms`, `genre`, `start`/`stop`, `auto_gain_db`) план не добавляет — генератор берёт их как есть; здесь они перечислены, чтобы контракт был полным.

**Настроение/валентность — два уровня.**
Дешёвый (deep-1, всегда): `arousal` ≈ нормированная энергия, `valence_proxy` — эвристика от режима ключа, яркости и гармоничности. Это не детектор настроения, а прозрачный proxy; хранить и использовать можно, но в интерфейсе и в критериях называть proxy.
Качественный (deep-2, gated): **CLAP zero-shot** (`laion/larger_clap_music`, Apache-2.0; запасной ONNX — `Xenova/clap-htsat-unfused`). Текстовые эмбеддинги фиксированного словаря настроений считаются один раз офлайн и кладутся в репозиторий маленькой матрицей (N×512), поэтому текстовый энкодер в рантайме не нужен: аудиоэнкодер (ONNX) → эмбеддинг → косинус с матрицей → `mood_tags`. `valence`/`arousal` — проекция словаря на оси, а не регрессия; формула и словарь фиксируются на этапе 0.

## 3. Модели

| Назначение | Модель | Лицензия | Размер | Когда |
|---|---|---|---|---|
| Темп | `beat_this` (есть) | MIT | 10.6 / 81 МБ | Base |
| Ключ (base) | `openkeyscan3.pt` | MIT | 18.8 МБ | Base, по умолчанию |
| Ключ (base, fallback) | хрома-детектор `crates/dj-analysis/src/key.rs` | — | — | Base, если модели нет |
| Настроение (quality) | LAION CLAP `larger_clap_music` | Apache-2.0 | аудиоэнкодер + матрица текстовых эмбеддингов | Detailed deep-2, после замеров |
| Настроение (ONNX, запасной) | `Xenova/clap-htsat-unfused` | Apache-2.0 | ONNX-экспорт | Detailed deep-2 |
| Стемы (default) | `mel-band-roformer-duality-kara2-student` | Apache-2.0 | 235 МБ | Detailed deep-2 |
| Стемы (полные) | `htdemucs-6s-onnx` / `htdemucs-onnx` | MIT | 258 / 316 МБ | Detailed deep-2 |
| Стемы (только вокал) | `mel-band-roformer-vocals-onnx` / `mel-roformer-kim-onnx` | MIT | 707 / 464 МБ | Detailed deep-2 |
| Стемы (качество) | `bs-roformer-ep317` | MIT + оговорка MUSDB18-HQ | 644 МБ | экспорт, не default |

Манифест — `models/model.toml` по образцу `beat_this` (`license`, `license_url`, `source`, `checkpoint_sha256`, `attribution`, `[io]`); строки в `THIRD_PARTY.md` до merge (DJP-LIC-001). Для Apache — текст лицензии + NOTICE.

## 4. Хранение

* `.djmeta`: аддитивно, **без bump `SCHEMA`** (`djp-track-v1`, `crates/dj-library/src/meta.rs:14`); новые поля — `Option<...>` с `#[serde(default)]`, неизвестные переживают старый билд через `extra: BTreeMap` (`meta.rs:271`).
* В `TrackMeta` (`meta.rs:220`): `analysis_version: u32` и `detailed: Option<DetailedFeatures>` с `version` и `model: Option<ModelProvenance>` (id/variant/version/provider).
* Индекс: миграция уже есть — `PRAGMA user_version` (сейчас 7, `crates/dj-library/src/index.rs:200`) + `ALTER TABLE ... ADD COLUMN` (`index.rs:240-262`). Индексируемые скаляры: `tempo_confidence`, `key_confidence`, `energy`, `loudness_db`, `bass_punch`, `onset_density`, `danceability`, `vocal_score`, `harmonic_ratio`, `arousal`, `valence`, `valence_proxy`; вектора — BLOB (`energy_curve`, `timbre_vec`, `vocal_activity`, `mood_tags`); флаги — `clean_intro`/`clean_outro`. Уже есть и используются генератором: `duration_frames`, `rating`, `year`, `play_count`, `last_played_ms`, `auto_gain_db`. Заполнять в `row_of` (`apps/dj-engine/src/meta.rs:694`).
* Стемы в `.djmeta` не хранить (ГБ); только признаки.

## 5. Команды, состояние, настройки, UI

* `AnalyzeTracks` (`crates/dj-domain/src/lib.rs:644`) — Base, форма не меняется.
* `AnalyzeDetailed { paths, parallel }` — новая команда; стоп — `AnalyzeCancel`.
* `AnalyzeState` (`crates/dj-domain/src/lib.rs:2140`) — добавить `tier`/`phase` и счётчики `deep`, `stems`, `mood` (с `serde(default)`).
* Роутинг: `apps/dj-engine/src/lib.rs:2991` → `Routed::AnalyzeDetailedFiles`; обработка по образцу `apps/dj-engine/src/main.rs:3626`.
* Обёртки моделей: `apps/dj-engine/src/beatmodel.rs` — шаблон; новые `keymodel.rs` (openkeyscan3), `stemmodel.rs`, `moodmodel.rs` (CLAP).
* `AnalysisSettings` (`crates/dj-config/src/lib.rs:605`): `key_model` (openkeyscan3/chroma), `stem_model`, `stem_device`, `mood_model` (off/clap), `deep_parallel`.
* UI: «Analyze…» остаётся Base; «Detailed analyze» — рядом.

## 6. Этапы

### Этап 0 — замеры и решения (до кода)
Ключ измерен: `openkeyscan3.pt` — 71.03 / 76.87 на официальных 604. Решение: Base = `openkeyscan3`, Detailed наследует. Осталось: паритет CQT (Rust ↔ librosa) на фикстуре и подбор словаря/CLAP-скоров для настроения на известных треках (весёлый/грустный/агрессивный/спокойный).
Критерий приёмки: паритет CQT записан; **порог вердикта зафиксирован до прогона**; по нему дан ответ по CLAP.

### Этап 1 — хранилище
Аддитивные поля в `TrackMeta`, `analysis_version`, миграция индекса, пустые пока колонки.
Критерий приёмки: старый `.djmeta` и индекс v7 читаются без потерь; старый билд не стирает новые поля; новый читает старые.

### Этап 2 — Base Analyzer: openkeyscan3
CQT в Rust с паритет-тестом; ONNX-экспорт `openkeyscan3.pt`; запись в `model.toml`; замена детектора в `measure_key`; fallback на `key.rs` без модели; `key_confidence`/`key_model`.
Критерий приёмки: `--key-check` зелёный; на официальных 604 не ниже 71 % exact (замер этапа 0); повторный прогон даёт тот же ключ; без модели работает старый путь.

### Этап 3 — Base Analyzer: сохранение уже считаемого
`tempo_confidence`, `key_confidence` в `.djmeta` и индексе.
Критерий приёмки: значения на месте и совпадают с замером; фильтр по уверенности работает.

### Этап 4 — Detailed Analyzer: оболочка и deep-1
Команда, состояние, прогресс, cancel, lock; deep-1 признаки из одного декода, включая скаляры `energy`, `loudness_db`, `danceability`, `band_balance`, `arousal`, `valence_proxy`.
Критерий приёмки: Detailed на файле без записи даёт Base + все deep-1 поля; на locked не перемеряет; cancel между файлами.

### Этап 5 — Detailed Analyzer: deep-2 (стемы)
`stemmodel.rs`, загрузка/провайдер/чанки, признаки стемов (`vocal_score`, `vocal_activity`, `stem_balance`, `harmonic_ratio`, `clean_intro`/`clean_outro`), `ModelProvenance`.
Критерий приёмки: instrumental-фикстура даёт `vocal_activity≈0`, вокал — высокую; швы чанков не дают ложных онсетов.

### Этап 6 — Detailed Analyzer: настроение (CLAP), при условии
Аудиоэнкодер CLAP в ONNX; офлайн — матрица текстовых эмбеддингов словаря; рантайм — скоры `mood_tags` и проекция `valence`/`arousal`. Только после замера на своих треках.
Критерий приёмки: на известных треках CLAP различает настроения лучше `valence_proxy`; паритет ONNX↔PyTorch в допуске; иначе остаётся proxy, этап закрывается «не входит».

**Результат замера (12.12, до интеграции):** на тех же 25 треках CLAP2 large (`clap2_audio`) даёт **15/25 = 0.60**, `valence_proxy` — **4/25 = 0.16**; линейное смешивание с текущим proxy ухудшает результат. Решение владельца: CLAP2 входит **как отдельное мнение о метке**, а не как единственный источник правды. `valence_proxy`/`arousal` остаются независимыми осями; `mood_agreement` фиксирует расхождение, и при нём трек помечается `uncertain` до ручного решения. Замеры: `tmp/mood-bench/result.txt`, `clap2-sorted/classification.tsv`.

### Этап 7 — валидация и критерии
Замер на реальных треках до попадания признаков в генератор плейлистов. Пороги — до данных.

## 7. Проверки

* `--key-check` (существующий) переводится на `openkeyscan3`.
* Бенчмарк на официальных 604: exact не ниже 71.03 %, weighted не ниже 76.87 % (замер этапа 0).
* Паритет CQT (Rust ↔ librosa) на фикстуре.
* CLAP: паритет ONNX↔PyTorch; различение настроений на известных треках.
* Детерминизм: два прогона на CPU дают одинаковые значения.
* Миграция индекса v7 → новый без потери строк.
* Lock и cancel — как у текущего `run_analysis`.

## 8. Риски

* CQT-паритет — главный риск этапа 2. Ошибка здесь обесценивает модель.
* GiantSteps — в основном электроника; на своей коллекции цифры могут быть другими. Мерить, не переносить.
* CLAP: аудиоэнкодер тяжёлый, zero-shot точность средняя, словарь и пороги субъективны; текстовые эмбеддинги фиксируются офлайн; без валидации на своих треках в критерий не пускать.
* Стемы: цена (только on-demand), швы чанков (игнорировать границы), провайдер (писать `provider`, тесты на CPU).
* Лицензии: Apache NOTICE; `bs-roformer-ep317` — оговорка MUSDB18-HQ (вернуться перед коммерческой упаковкой).
* Не раздувать Base: `openkeyscan3` — CQT + 18.8 МБ, ~130 мс; остальное из deep — только в Detailed.

## 9. Вне рамок

Сам генератор плейлистов (сюда входит только контракт параметров, §2.4), экспорт стемов как продуктовая фича, жанр-из-аудио, пересчёт всей коллекции вслепую.

## 10. Бонус на будущее

`tmp/key-detect/openkeyscan-analyzer/BEAT_CLASSIFICATION.md` — CNN для first-beat/downbeat при известном BPM. Отдельная задача от ключа, но напрямую про слабую фазу сетки; вернуться, когда дойдём до downbeat.

## 11. Полный контракт генератора (этап 8)

Данные уже лежат в индексе; их нужно провести через `DetailedRow`/`DetailedQuery` и использовать в `plan()`.

* `DetailedRow`: `bpm_trend`, `tempo_confidence`, `key_confidence`, `lra`, `onset_density`, `bass_punch`, `danceability`, `timbre_vec`, `stem_balance`, `band_balance`, `genres`, `duration_frames`, `sample_rate`, `start_frame`, `stop_frame`, `rating`, `year`, `play_count`, `last_played_ms`, `auto_gain_db`, `energy_curve`, `vocal_activity`, `backing_score`.
* `detailed_page`: `LEFT JOIN track_analysis`; жанры — `EXISTS`/агрегат по `track_genres`; `start_frame`/`stop_frame` — новые колонки `tracks`, заполняются из `.djmeta` при refresh.
* `DetailedQuery`: диапазоны `lra`, `onset`, `bass`, `danceability`, `rating`, `year`, `play_count`, `duration`, `tempo_confidence`, `key_confidence`, `backing`; фильтр жанров.
* `bpm_trend` — не диапазон, а бонус/штраф к порядку (`↗/↘/~` против устойчивого темпа).
* `auto_gain_db` — из `tracks.gain` как `20·log10(gain)`, а не как отдельная колонка.
* Векторы (`energy_curve`, `timbre_vec`, `stem_balance`, `band_balance`, `vocal_activity`) — не SQL-фильтры: расстояние/корреляция/среднее в `plan()`.
* `PlanRequest` получает те же скалярные границы, жанры и опциональные целевые векторы; полезная длина — `stop−start` с fallback на `duration_frames/sample_rate`.
* Без новых моделей; `drops`/секции остаются опциональными и в этот этап не входят.
