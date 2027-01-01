# MCP prompt: работа со скриптами Hauler DJ

> **Для Hermes:** реализовать этапы по порядку. Тесты сначала должны показать отсутствующее поведение. Не менять runtime скриптов, набор команд, настройки MCP или UI; после каждого этапа проверить его названной командой. Коммит — после полного проектного гейта; push не делать.

**Цель:** дать MCP-клиенту выбираемый prompt с точными инструкциями, как агенту подготовить декларативный скрипт Hauler DJ по анализу композиции, передать его движку и следить за выполнением без серии задерживаемых round-trip команд.

**Архитектура:** добавить один статический prompt `hauler_scripts_workflow` через стандартные `prompts/list` и `prompts/get` MCP 2026-07-28. Prompt содержит полный англоязычный сценарий в отдельном Markdown-файле, который встраивается через `include_str!`, и объясняет ограничения реального движка; инструментом исполнения остаются существующие `script.*`, событие исполняет scheduler движка независимо от MCP-клиента. Не вводить отдельную сущность SKILL и не менять контракт действий.

**Стек:** Rust, serde_json, текущий MCP Streamable HTTP сервер.

**Исходники:** `crates/dj-mcp/src/{lib,protocol,transport}.rs`, фактические контракты в `crates/dj-mcp/src/tools.rs`, `crates/dj-domain/src/lib.rs`, `docs/operations/mcp.md`.

## Собранные факты

- Маршрутизация методов MCP находится в `crates/dj-mcp/src/transport.rs`; сейчас `prompts/list` и `prompts/get` не поддержаны.
- `server/discover` строится в `crates/dj-mcp/src/protocol.rs` и должен объявить `capabilities.prompts`.
- Текущая версия — `2026-07-28`: `prompts/list` требует `cacheScope`, `prompts`, `resultType`, `ttlMs`; `prompts/get` — `messages` и `resultType`.
- Инструменты скриптов и их аргументы описаны в `crates/dj-mcp/src/tools.rs`; доменные trigger/kind/state — в `crates/dj-domain/src/lib.rs`; эксплуатационная семантика — в `docs/operations/mcp.md`.
- Все методы `script.*` — control-инструменты. Prompt не обходит `mcp.mode` или destructive-гейты.

## Принятые решения

- Имя prompt: `hauler_scripts_workflow`; title: `Hauler DJ script workflow`; без аргументов — инструкции одинаковы для задач по разным композициям. Текст prompt пишется по-английски, хранится в `crates/dj-mcp/prompts/hauler_scripts_workflow.md` и эмбеддится через `include_str!`.
- `prompts/list` выдаёт ровно этот prompt; список статический, capability: `{ "listChanged": false }`.
- Результат `prompts/list`: `cacheScope = "private"`, `resultType = "complete"`, `ttlMs = 0`.
- Результат `prompts/get`: `description` и одно текстовое сообщение `role = "user"`, `resultType = "complete"`.
- Неизвестное имя prompt получает корректную JSON-RPC ошибку invalid params; неизвестный MCP-метод остаётся существующим `-32601`.

## Этапы

### 1. Тесты контракта MCP

**Файлы:** `crates/dj-mcp/tests/protocol.rs`, `crates/dj-mcp/src/protocol.rs`, `crates/dj-mcp/src/transport.rs`.

- [x] Добавить тесты: discovery содержит `capabilities.prompts.listChanged = false`; `prompts/list` содержит ровно prompt с принятым name/title/description и полный envelope; `prompts/get` возвращает английский текст скриптового руководства и `resultType = complete`; неизвестный prompt даёт JSON-RPC invalid params.
- [x] RED-прогон до реализации упал на отсутствующем prompt/capability; после реализации focused protocol tests прошли.

### 2. Реализация prompt и маршрутов

**Файлы:** создать `crates/dj-mcp/prompts/hauler_scripts_workflow.md` и `crates/dj-mcp/src/prompts.rs`; изменить `crates/dj-mcp/src/lib.rs`, `crates/dj-mcp/src/protocol.rs`, `crates/dj-mcp/src/transport.rs`.

- [x] Вынести описание и metadata в `prompts.rs`; текст хранить в Markdown и встраивать через `include_str!`, не дублировать содержимое.
- [x] Добавить `prompts` capability в discovery и маршруты `prompts/list`/`prompts/get`; валидировать имя, поддержать MCP `_meta` согласно текущему transport helper, вернуть version-2026-07-28 envelopes.
- [x] Текст prompt объясняет назначение scheduler, ограничения анализа MCP, `global`/`linked` и fingerprint, anchor-deck, триггеры и координаты, полезные действия и их семантику, действия без параметров/браузерный контекст, проверку JSON, явный старт, мониторинг, статусы, ограничения и destructive gate.
- [x] `cargo test -p dj-mcp --test protocol -- --test-threads=1` прошёл после реализации.

### 3. Документация и итоговая проверка

**Файлы:** `docs/operations/mcp.md`, этот план, `.hermes/plans/2026-12-30_234500-mcp-server.md`, `.hermes/plans/2026-12-31_225914-scripts-persistence-and-kinds.md`.

- [x] В `docs/operations/mcp.md` объяснены `prompts/list`/`prompts/get`, клиентская поддержка prompts и отсутствие автоустановки SKILL.
- [x] Этот план связан с планами MCP и persistence/kinds; пункт prompts закрыт, статусная таблица обновлена по результатам прогонов.
- [x] После перевода prompt в отдельный английский Markdown-файл прошли форматирование, `cargo test -p dj-mcp` (52/52), `cargo clippy -p dj-mcp --all-targets -- -D warnings`, `bash scripts/check-docs.sh` и полный `bash scripts/check.sh` (13/13).
- [x] Живой запрос к запущенному `dj-engine` вернул `prompts/list` HTTP 200 с `hauler_scripts_workflow` и envelope `complete/private/0`; `prompts/get` вернул текстовое user-сообщение с ожидаемыми скриптовыми инструкциями.

## Карта проверок

| Контракт | Проверка | Ожидаемый признак |
|---|---|---|
| Discovery | `discover` test | `capabilities.prompts.listChanged == false` |
| Каталог prompt | protocol test + живой запрос | ровно `hauler_scripts_workflow`; envelope включает `cacheScope/private`, `resultType/complete`, `ttlMs/0` |
| Содержимое prompt | protocol test + живой запрос | `messages[0].role == user`, текст подробно описывает загрузку/старт/наблюдение и ограничения скриптов, `resultType == complete` |
| Неизвестный prompt | protocol test | JSON-RPC invalid params, не маскируется как пустой prompt |
| Регресс MCP | cargo test/clippy/project gate | зелёные тесты, предупреждений clippy нет, полный scripts/check.sh завершён с положительным вердиктом |
| Документация | `bash scripts/check-docs.sh` | exit 0 |

## Состояние этапов

| Этап | Состояние | Свидетель |
|---|---|---|
| 1. Тесты контракта MCP | сделан | `prompts_*` 3/3; весь `dj-mcp` 52/52 |
| 2. Реализация prompt и маршрутов | сделан | живой `dj-engine`: оба метода HTTP 200, имя и envelope проверены |
| 3. Документация и итоговая проверка | сделан | `check-docs.sh` exit 0; `check.sh` all gates passed (13 steps) |

## Открытые вопросы

Нет. Scope подтверждён владельцем: один подробный prompt для сценария управления скриптами через MCP; автоматическая регистрация его как агентского SKILL не входит в задачу.
