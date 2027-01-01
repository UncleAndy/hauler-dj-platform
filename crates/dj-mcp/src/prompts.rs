//! Static MCP prompt that teaches clients the engine-owned script workflow.

use serde_json::{Value, json};

pub const SCRIPT_WORKFLOW_NAME: &str = "hauler_scripts_workflow";

const TITLE: &str = "Hauler DJ script workflow";
const DESCRIPTION: &str = "Prepare, load, start, and monitor a declarative Hauler DJ script so the engine can execute a complete event schedule without depending on slow AI round trips.";

const GUIDE: &str = r#"# Управление Hauler DJ через скрипты MCP

## Назначение

Скрипт — конечная декларативная таблица `триггер → действия`, которую агент готовит заранее, а движок исполняет по позиции playhead выбранной деки. Это убирает зависимость точного музыкального тайминга от задержек ИИ-агента: не отправляй MCP-вызов на каждое событие. После `script.start` движок исполняет расписание автономно; отключение MCP-клиента его не останавливает.

Скрипт не является Lua/Python-кодом, циклом или произвольной программой. События проходят через штатные действия контроллера и очередь команд движка, а не аудиопоток.

## Рабочий процесс

1. **Проверь доступ и состояние.** Прочитай `tools/list`, `state.get` и нужные ресурсы (`hauler://state`, `hauler://decks`, `hauler://scripts`). `script.*` — управляющие инструменты: в `read_only` загрузить или запустить скрипт нельзя; не обходи отказ.
2. **Разбери композицию до построения расписания.** Найди трек через `library.query_collection`, проверь доступные метаданные, состояние деки и fingerprint. MCP не отдаёт сырой звук: строй план только по реально опубликованным данным. Если нужны BPM/key, `library.analyze_track` виден в `tools/list` и разрешена группа `analysis`, запроси измерение и перечитай метаданные; этот инструмент измеряет только темп и тональность. Не выводи из них cue, loop или range и не выдумывай сетку/метки: отсутствующая предпосылка триггера даст `skipped`.
3. **Выбери вид.** `kind: "global"` — общий сценарий без привязки к треку; `kind: "linked"` — только для композиции с точным `binding.fingerprint` из коллекции. `binding.path` необязателен и служит людям, identity задаёт fingerprint. Старый deck-bound формат без `kind` требует поле `deck` прямо в JSON.
4. **Спланируй конечную последовательность.** `events` перечисляй в порядке исполнения. У каждого события есть `at` и массив `do`. Используй музыкальные/исходные позиции, не секунды round-trip агента. `beat`/`bar` привязаны к сетке композиции; `at_frame` — исходный кадр с нумерацией от 1; cue slot — 1–8. `now` срабатывает сразу при старте. Уже пройденная цель срабатывает сразу, будущая ждёт движения playhead.
5. **Действия — только из закрытого словаря, без параметров.** `tools/list` перечисляет MCP-инструменты, а не имена действий внутри `events[].do`; не пытайся найти там action vocabulary. Для деки доступны точные формы `deck_<a|b|c|d>.play`, `.cue`, `.sync`, `.master`, `.reverse`, `.slip`, `.loop`, `.beatjump_forward`, `.beatjump_back`, `.nudge_forward`, `.nudge_back`, `.stem_voice`, `.stem_drum`, `.stem_bass`, `.stem_other`, `.hotcue_1`…`.hotcue_8` и `.pad_loop_1`…`.pad_loop_8`; отдельно доступны `channel_cue_a`…`channel_cue_d`. Скрипт передаёт только имя — числового значения или направления для ручки он не передаёт. Поэтому не включай уровневые/относительные действия, которые в этом пути не создают команд: `channel_fader_*`, `channel_gain_*`, `channel_eq_{low,mid,high}_*`, `crossfader`, `cue_gain`, `cue_mix`, `master_gain`, `deck_*.pitch`, `deck_*.jog`, `deck_*.jog_touch` и `browser_place_step`. Не полагайся на загрузку/навигацию браузера: событие не несёт путь/курсор, а scheduler очищает browser context при разрешении actions. Семантика важна: `play`, `reverse`, `slip`, `stem_*` и `channel_cue_*` — переключатели состояния; повторный запуск может переключить обратно. `stem_*` действует только при наличии соответствующей дорожки stem на деке. `cue`/`hotcue_N` ставят пустую метку, но прыгают на уже установленную. `loop` запрашивает фиксированную 4-дольную петлю; `beatjump_*` двигает на ±4 доли, `nudge_*` — на ±0.02. `pad_loop_N` пишет петлю в метаданные и требует destructive-группу `deck_metadata`. Для `global`/`linked` имена `deck_*.…` перебазируются на anchor-деку, выбранную при `script.start`.
6. **Загрузи и проверь.** Вызови `script.load` с `{ "json": "<полная JSON-сериализация скрипта>" }`. Загрузка валидирует и сохраняет определение, но не исполняет его. Затем вызови `script.get` по `id` и проверь точное возвращённое определение. Загрузка уже занятого `id` заменяет прежний скрипт — только если это намеренно.
7. **Явно запусти.** Вызови `script.start` по `id`. Для `global` и `linked` обязательно укажи `deck: "a"|"b"|"c"|"d"`; для linked движок проверит совпадение fingerprint композиции на этой деке. До старта проверь деку и загруженный трек: `now` может послать действие немедленно. Не считай `script.load` согласием на выполнение, если пользователь не просил запуска.
8. **Следи за движком, не исполняй расписание сам.** Читай `hauler://scripts` или `hauler://scripts/{id}`; при поддержке клиентом `subscriptions/listen` подпишись на `hauler://scripts`, иначе перечитывай ресурс. Следи за `phase`, `events_total`, `fired`, `skipped`, `next_event`, `failure`. `fired` означает, что событие прошло через scheduler в очередь команд; это не подтверждение слышимого результата. При необходимости проверь конечное состояние через `hauler://state`.
9. **Разбери исход.** `done` — события сработали или были пропущены; при `skipped > 0` найди, какая предпосылка триггера отсутствовала, и не называй всё расписание успешным. `failed` содержит причину; обычно пропали дека/источник. `stopped` означает явную остановку. `script.stop` отменяет будущие события; `script.reset` возвращает в `loaded` и сбрасывает счётчики; `script.remove` удаляет скрипт и его файл.

## Формат

```json
{
  "id": "track-intro-v1",
  "name": "Track intro",
  "kind": "linked",
  "binding": { "fingerprint": "<точный fingerprint из коллекции>" },
  "events": [
    { "at": { "type": "beat", "beat": 1.0 }, "do": ["deck_a.play"] }
  ]
}
```

- `global`: `deck` и `binding` отсутствуют; при `script.start` выбранная дека становится anchor.
- `linked`: `binding.fingerprint` обязателен, `deck` в JSON отсутствует; старт только на деке с этой композицией.
- Без `kind` (v1 deck-bound): в JSON есть `deck`; стартовая `deck` опциональна и, если задана, должна совпадать.

Триггеры: `now`; `at_frame` с `frame`; `beat` с `beat`; `bar` с `bar`; `cue` с `slot`; `loop_start`; `loop_end`; `range_start`; `range_stop`. Beat/bar — 1-based позиции (допустимы дробные значения). `cue` требует сохранённую метку, loop triggers — активную петлю, range triggers — сохранённые границы.

Позиционные события ждут, пока деку можно двигать: при паузе будущие цели не считаются провалом. Отсутствующая сетка/cue/loop/range пропускает только соответствующее событие и скрипт продолжает. Потеря деки или источника переводит скрипт в `failed`. После рестарта все сохранённые определения возвращаются как `loaded`, не как `running`.

## Ограничения и безопасность

- Не более 256 событий на скрипт, 64 KiB JSON и 32 скриптов в движке.
- Для `script.*` нужен режим MCP `control`. Он сам не включает destructive-группы.
- Действия записи метаданных, например `deck_*.pad_loop_*`, требуют `[mcp.destructive].deck_metadata`; если гейт закрыт, загрузка будет отклонена. Не подменяй действие в обход гейта.
- `Quit` в скриптовом словаре отсутствует.
- Scheduler привязан к playhead/часам движка, не к стенному времени; после `fired` команда всё ещё проходит обычный путь движка.
"#;

pub fn list_result() -> Value {
    json!({
        "cacheScope": "private",
        "resultType": "complete",
        "ttlMs": 0,
        "prompts": [{
            "name": SCRIPT_WORKFLOW_NAME,
            "title": TITLE,
            "description": DESCRIPTION,
        }],
    })
}

pub fn get_result(name: &str) -> Option<Value> {
    (name == SCRIPT_WORKFLOW_NAME).then(|| {
        json!({
            "description": DESCRIPTION,
            "messages": [{
                "role": "user",
                "content": { "type": "text", "text": GUIDE },
            }],
            "resultType": "complete",
        })
    })
}
