# Скрипты: персистентность и два вида (а) общие / (б) линкованные

> **Статус (2026-12-31): реализовано и закоммичено.** План записан; этапы выполнены одним
> коммитом, узкий прогон зелёный (`cargo test -p dj-automation`, `cargo test -p dj-engine --test scripts`,
> `cargo test -p dj-engine --test mcp_control` — 27/27). Push — только по команде владельца.
> Prompt для скриптов из вопроса 6 реализован отдельным продолжением: `.hermes/plans/2027-01-01_125843-mcp-script-workflow-prompt.md`.
> Не покрыто/отложено: финальное прочтение MCP-документа владельцем и отложенные по решениям 1–5 задачи;
> prompt больше не является открытым пунктом.

**Goal:** скрипты автоматизации переживают рестарт движка и могут быть двух видов —
**общие** («общие», исполняются для любой композиции) и **линкованные** (привязаны к конкретной
композиции).

**Architecture:**

- Один JSON на скрипт в `<XDG_DATA_HOME>/hauler-dj/scripts/<id>.json` (дефолт
  `~/.local/share/hauler-dj/scripts/<id>.json`). Атомарная запись (temp + rename). Запись —
  при `script.load` (и при replace по id) и при `script.remove` (удаление файла). Событийные
  переходы (`start`/`stop`/`fire`) диск не трогают.
- Схема JSON расширяется, v1-совместимо: отсутствие `kind` = v1-скрипт, привязанный к своему
  деку (текущее поведение). `kind: "global"` = без деков и без привязки; `kind: "linked"` =
  привязан к композиции через `binding`.
- При старте скрипт получает **anchor-деск**: для глобального — деск, указанный в `script.start`;
  для линкованного — деск, который держит привязанную композицию (проверяется на старте); для
  v1 — деск, который скрипт уже несёт. Стреляет по actions, переведённые на anchor (каркас
  `deck_a.…` переписывается в `deck_<anchor>.…`), — scheduler при этом остаётся единственным
  исполнителем.
- При старте движка — сканирование папки: каждый файл парсится и валидируется; валидные
  грузятся в реестр как `Loaded` (не как `Running` — см. решение 3); невалидные пропускаются с
  warning-логом (файл не удаляется, журнал не теряется). Ограничение MAX_SCRIPTS считается по
  файлам + реестру.

**Tech stack:** Rust, dj-automation (модель/валидация), dj-domain (типы), dj-engine
(registry/scheduler/persistence), MCP (script.*).

---

## Контекст: что есть сейчас (v1, зафиксировано по коду)

- `dj_domain::Script` — `{ id, name, deck: Option<DeckId>, events }`; `validate()` требует
  непустые `id` и `events` и **обязательный** `deck` (`ScriptError::MissingDeck`).
- `dj_domain::ScriptState` — отображение в снапшоте: `id, name, deck, phase, events_total, fired,
  skipped, next_event?, failure?`.
- `ScriptRegistry` в `apps/dj-engine/src/lib.rs` — in-memory `Vec<ScriptRun>`; `ScriptRun` —
  `{ script, phase, fired, skipped, next_event, failure, started_at }`.
- Планировщик `scheduler_wake` (apps/dj-engine/src/lib.rs) — для каждого Running-скрипта резолвит
  следующее событие относительно anchor-деке (`entry.script.deck`), печатает actions через
  обычный submission-путь. Actions везде исполняются как `deck_<letter>.<действие>`.
- MCP: `script.load { json }` (JSON → `parse` → `validate` → `registry.load`; при отказе — 400);
  `script.start { id }` / `stop` / `remove`; `hauler://scripts` / `hauler://scripts/{id}` отдают
  `Snapshot.scripts`.

**Композиция** — задача владельца (см. вопрос 1). Рекомендация: трек по содержательному
fingerprint (как в коллекции/индексе), путь — для людей в `binding`.

---

## Схема нового JSON

```json
{
  "id": "intro-roll",
  "name": "Intro roll",
  "kind": "global",                    // "global" | "linked" | (absent = v1 deck-bound)
  "binding": {                          // только для linked
    "fingerprint": "<64 hex>",
    "path": "/music/album/song.flac"    // для людей, опционально
  },
  "deck": "a",                          // только для v1 (deck-bound)
  "events": [ { "at": { "type": "now" }, "do": ["deck_a.play"] } ]
}
```

- `global`: `deck` и `binding` запрещены.
- `linked`: `binding` обязателен (`fingerprint` непуст), `deck` запрещён.
- v1 (нет `kind`): `deck` обязателен, `binding` запрещён. (Явный `kind: "deck"` — допустимый
  алиас, документируется.)
- Неизвестные поля отклоняются, как сейчас.

## Lifecycle

- **Старт движка**: сканировать папку; parse → validate → load как `Loaded`; невалидные файлы —
  skip + warn (файл не трогается); суммарно ≤ MAX_SCRIPTS (32) — иначе старые/лишние не грузятся
  (warn).
- **`script.load`**: `parse` + `validate` → атомарная запись файла (перезапись при replace по id)
  → `registry.load`. Ошибка записи = отказ команды (`InvalidValue` + лог), скрипт не грузится.
- **`script.start`**: требование к аргументам по виду (см. ниже) → `registry.start(id, anchor)`;
  переход в `Running`. Никакой резаписи файла.
- **`script.stop`**: `registry.stop(id)` — in-memory.
- **`script.remove`**: `registry.remove(id)` + удаление файла.
- **Рестарт**: сохраняемые состояния — только скрипты как `Loaded` (решение 3). Файлы не
  переписываются при переходах фаз — crash/restart не оставляет полу-записанные файлы.

## Старт: anchor и пере-базирование actions

`script.start` принимает `{ id, deck? }`:

- **global**: `deck` обязателен — любая декка валидна. Anchor = указанная декка. Actions,
  содержащие `deck_<letter>.…`, при вызове перебазируются на anchor (формат actions
  `deck_a.…` парсится в `dj_controller_core::Action`; имя декки в имени — переписывается).
- **linked**: `deck` обязателен; anchor = указанная декка, **но** — только если эта декка
  держит привязанную композицию (fingerprint ↔ трек в деке). Иначе — отказ `InvalidValue` с
  причиной «deck does not hold the bound track». Actions перебазируются на anchor.
- **v1 deck-bound**: `deck` опционален; если задан и не совпадает с деккой скрипта — отказ
  `InvalidValue`; иначе anchor = декка из скрипта (перебазирование no-op).

Как anchor передаётся в scheduler: `ScriptRun` получает поле `anchor: Option<DeckId>` (v1-скрипты
несут его всегда). `scheduler_wake` читает anchor из entry, а не `entry.script.deck`, и переписывает
префикс actions на anchor перед dispatch. Старые v1-тесты не должны менять поведение.

**Anchor-опора**: движок хранит per-deck трек (путь уже есть в `paths`). Функция fingerprint
(content: size+head+tail) вызывается один раз при загрузке трека и кэшируется рядом с деккой;
для linked-проверки сравнивается fingerprint привязки с кэшем, а не файл — не пересчитывать на
каждый старт.

## Snapshot / MCP

- `ScriptState` (и `hauler://scripts`, `hauler://scripts/{id}`): добавляются
  `kind: "global" | "linked" | "deck"` и, для linked, `binding: { fingerprint, path? }` — optional,
  `skip_serializing_if` — старые клиенты не ломаются.
- `script.load` — wire неизменен (JSON несёт kind/binding); обновляется описание схемы.
- `script.start` — аргумент `deck` (optional в схеме, обязателен для global/linked).
- `script.remove` — удаляет файл, как описано в lifecycle.
- `docs/operations/mcp.md` — раздел про скрипты: два вида, хранилище, lifecycle, start-семантика.

## Тесты

| Уровень | Тесты |
|---|---|
| dj-automation | parse/validate: глобальный (no deck/no binding), linked (binding required), v1 (deck required), неизвестные поля, зловредные deck/binding-комбинации, регистр/коллизия id |
| dj-engine (unit) | persistence module: atomic write, replace, remove, restore-скань (skip невалидных, cap), idempotent restore |
| scheduler | перебазирование actions (v1 no-op, global → anchor, linked → anchor); anchor None → fail `grid_or_marker_lost` не меняет поведение |
| MCP e2e (private store, temp XDG_DATA_HOME) | load → файл → remove → файл удалён; restart: load → рестарт движка → состояние `Loaded`; start глобального с deck (fixture в деке — события реально стреляют через обычный путь); start линкованного с неверным декком → 400; start линкованного с декком с привязанным трек → 200 |
| существующий набор | `cargo test -p dj-automation`, `-p dj-engine --test scripts`, `-p dj-engine --test mcp_control`, полный `scripts/check.sh` |

## Риски / решения

- **Restore-as-Loaded** — скрипт после рестарта не бежит; владелец/клиент запускает явно.
  Авто-resume требует восстановления фаз и потерянных событий — не рискуем в v1.
- **Re-basing actions** — рисуем слот в текущий код schedulera; тест написан ДО изменений.
- **Файлы сценариев** — одины, атомарны, не кэшируются; 32 файла — мизер для ФС.
- **Fingerprint ↔ трек в деке** — sidecar-file даст fingerprint само собой, но требовать его для
  linked-start — слишком строго; рекомендация — кэш при загрузке трека (per-deck).

## Открытые вопросы (владелец)

1. **Что такое «композиция» в v1?** — трек по content fingerprint (рекомендация: fingerprint +
   путь для людей) vs только путь (дешевле, ломко уходит при переименовании) vs плейлист.
   Блокирует старт.
2. **Старт линкованного: explicit `deck` vs engine-find-deck.** Рекомендация — explicit `deck`
   (единый аргумент, предсказуемо). Не блокирует.
3. **Рестарт: restore-as-Loaded + явный start (рекомендация) vs auto-resume.** Не блокирует, но
   влияет на UX.
4. **Запись файлов**: только на `load`/`remove` (рекомендация) vs при каждой смене фаз.
   Не блокирует.
5. **v1-совместимость**: v1-скрипты (deck-bound, нет kind) загружаются как есть — рекомендуется.
   Не блокирует.
6. **prompts** — закрыто отдельным продолжением по плану
   `.hermes/plans/2027-01-01_125843-mcp-script-workflow-prompt.md`: добавлен `hauler_scripts_workflow`
   через `prompts/list`/`prompts/get`, тесты MCP и полный проектный гейт зелёные. Выбран MCP prompt с подробным
   сценарием работы со скриптами, не авто-подхватываемый SKILL; scope персистентности/kinds не менялся.

## Estimate

7–9 задач, 3–5 рабочих дней, без `ui-v1`/`prompts`/OAuth/TLS/PCM (не входят).
