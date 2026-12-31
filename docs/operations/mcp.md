# MCP: состояние и управление приложением

MCP-сервер (Model Context Protocol 2026-07-28) живёт внутри `dj-engine` и выдаёт внешним ИИ-клиентам
полное состояние приложения и полный контроль над всеми командами `command-v1`. Аудио-контур не
затрагивается: MCP — отдельный поток, шлёт те же `DjCommand` в ту же очередь, что и оболочка.

## Как включить

В `config.toml` (после перезапуска; live-переключение не делается, как `[controller]`):

```toml
[mcp]
mode = "control"          # "off" (по умолчанию) | "read_only" | "control"
bind = "127.0.0.1"        # любой валидный адрес; 0.0.0.0 и :: принимаются, предупреждаются в недорогой логе
port = 8765
```

`off` (по умолчанию) — порт не открывается, поведение приложения побайтно прежнее.
`read_only` — только ресурсы и read-only инструменты. `control` — все инструменты; разрушения
запрещены по умолчанию (см. ниже).

## Как подключить клиент

```
POST http://<bind>:<port>/mcp
Content-Type: application/json
MCP-Protocol-Version: 2026-07-28

{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}
```

- Заголовок `MCP-Protocol-Version` обязан совпадать с `_meta.io.modelcontextprotocol/protocolVersion`
  в теле — иначе `400 HeaderMismatch`.
- `server/discover` обязателен; транспорт отвечает на него свежим снимком.
- Пагинация — курсорами (`nextCursor`), тела ресурсов — JSON. Подписки `subscriptions/listen` отдают
  `text/event-stream` с `notifications/resources/updated` — см. ниже.
- `Authorization: Bearer <token>` — только при `require_token = true`; `Origin` — только при
  `check_origin = true`; оба выключены по умолчанию.

Пример вызова инструмента:

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call",
 "params":{"name":"mixer.crossfader","arguments":{"position":0.5}}}
```

## Ресурсы

Read-only; читаются через один разбор аргументов и один запрос к движку:

| URI | Содержимое |
|---|---|
| `hauler://engine` | имя сборки, epoch, state_protocol, аудио-часы |
| `hauler://state` | последний снимок |
| `hauler://decks`, `hauler://decks/{a\|b\|c\|d}` | деки |
| `hauler://mixer` | микшер: crossfader, hamster, master, cue, headphones |
| `hauler://history` | история передач + окно recent |
| `hauler://models` | статус модели |
| `hauler://audit` | журнал вызовов инструментов |
| `hauler://settings` | настройки с редактированными секретами |
| `hauler://scripts` | состояние скриптов (id, имя, дек, фаза, счётчики) |
| `hauler://scripts/{id}` | один скрипт |
| `hauler://library/tracks` | коллекция, полный контракт: `order`, `search`, `roots`, `genres`, `bpm_min`/`bpm_max`, `keys`, `offset`/`limit` |
| `hauler://library/genres` | гистограмма жанров |
| `hauler://library/playlists` | дерево папок и плейлистов |
| `hauler://library/playlists/{id}` | строки одного плейлиста (`search`, `offset`, `limit`) |

## Инструменты

- `state.get`, `state.audit`, `engine.get`, `library.query_collection`,
  `library.query_playlist` — read-only, есть в обоих режимах.
- Все инструменты управления (транспорт деки, кью/петли/рука, загрузка/анализ, коллекция/плейлисты,
  микшер, оболочка, скрипты) — в `control`.
- Разрушительные инструменты появляются в `tools/list` с `destructiveHint: true`, но отклоняются
  на `tools/call` пока группа отключена.

## Скрипты

`script.load` загружает декларативный скрипт (дерево `{"id","name","deck","events":[…]}` в JSON),
`script.start` / `script.stop` / `script.remove` управляют его жизненным циклом: движок держит скрипт в
реестре и публикует состояние через `hauler://scripts`. События срабатывают сами через планировщик
движка в момент достижения их триггера деки (`now`, `at_frame`, `beat`, `bar`, `cue`, `loop_start`, `loop_end`, `range_start`, `range_stop`) —
без отдельного потока и без отправки событий в аудиоконтур.

- Лимиты: JSON не больше 64 КБ, не больше 256 событий в скрипте, не больше 32 скриптов в движке.
  Перегрузка — `400` и явное сообщение.
- Скрипт, который ссылается на дек, которого нет или нет источника, — честно падает (`failed`), а не ждёт.
- Разрушительное действие среди событий (`deck_a.pad_loop_{slot}`, `deck_b.pad_loop_{slot}` — запись петли в метаданные)
  отклоняется на `script.load` гейтом `deck_metadata`, как и любой другой инструмент группы.
- Траектории событий не ограничивают; скрипт — таблица триггеров, не программа.

## Разрушительные группы

Все группы выключены по умолчанию. Включение — только правкой конфига и перезапуском:

```toml
[mcp.destructive]
import = false
analysis = false
playlists = false
deck_metadata = false
models = false
```

| Группа | Что закрывает |
|---|---|
| `import` | `library.import`, `library.import_answer`, `library.rescan` |
| `analysis` | `library.analyze_*`, `library.create_stems`, `library.auto_cues`, `library.set_analysis_lock`, `library.edit_grid` |
| `playlists` | `library.playlists` с `delete`, `remove_rows`, `remove_duplicates`, `folder_delete` |
| `deck_metadata` | `deck.cue_meta`, `deck.range_point`, `deck.pad_loop` |
| `models` | `library.model` целиком |

Группы не иерархичны; ошибка всегда называет группу. Каждый вызов инструмента пишется в `audit`.

## Журнал вызовов

`state.audit` и `hauler://audit` — последние 50 вызовов с результатом (`applied`, `error: …`,
`refused: …`). Секреты в аргументах редактируются до `[redacted]` до записи.

## Подписки

`subscriptions/listen` открывает SSE-поток (`text/event-stream`) и отдаёт `notifications/resources/updated`
после каждого изменения снимка — то же, что движок публикует оболочке. Поток закрывается при отключении клиента;
`notifications/resources/updated` не гарантирован потерянным кадром, а посланным=«снимок мог измениться».

## Токен

При `require_token = true` и отсутствии токена в файле движок генерирует новый при старте (32 случайных байта,
hex-строка) и сохраняет его в тот же файл настроек — токен читается как обычный engine-ключ и переживает рестарт.
Токен никогда не печатается в лог, не отдаётся ресурсам и не пишется в аудит; в ресурсе `hauler://settings`
редактируется до `***`. В оболочке секция «MCP» (Настройки → MCP) показывает токен с кнопками «Copy» и
«Regenerate»; «Regenerate» вызывает `dj-engine --settings <file> --mcp-token` — свежие байты, запись через тот
же файл, одна команда для файла.

## Настройки оболочки

Секция «MCP» в Настройках (после «Diagnostics»): режим, bind/port, `require_token` (с токеном, «Copy» и
«Regenerate»), `check_origin` (со списком `allowed_origins`, один origin на строку), пять групп
`[mcp.destructive]` и предупреждение при не-loopback привязке. Все правки — после рестарта движка.
