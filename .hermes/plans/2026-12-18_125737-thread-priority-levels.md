# Уровни приоритета потоков: аудио, остальной движок, UI

## Задача

Дать DJ-ю три настройки приоритета (аудиопоток движка, остальные потоки движка,
процесс UI), которые читаются из `config.toml`, показываются в окне настроек с
рекомендованными значениями и применяются на Linux, Windows и macOS.

## Модель

| Часть | Ключ настройки | Значение | По умолчанию | Рекомендуется |
|---|---|---|---|---|
| Аудиопоток движка | `realtime.priority` (существующий) | 1–95, real-time приоритет | 20 | 20–30 |
| Остальные потоки движка | `realtime.engine_priority` | `idle`, `below_normal`, `normal`, `above_normal`, `high` | `below_normal` | `below_normal` (на загруженной машине `idle`) |
| UI | `realtime.ui_priority` | те же уровни | `normal` | `normal` (на загруженной машине `below_normal`) |

`realtime.require` остаётся только про аудиопоток: `true` — движок отказывается
запускаться, если аудиопоток не получил запрошенный RT; `false` — пишет
предупреждение и продолжает. Остальные потоки и UI на `require` не влияют.

## Реализация

1. **Новый crate `dj-priority`** — безопасная обёртка над ОС-вызовами с
   документированными `SAFETY`-комментариями:
   - Linux: `setpriority` (nice) для текущего потока; `sched_setscheduler`
     (`SCHED_FIFO`, `sched_priority`) для аудиопотока.
   - macOS: `setpriority` для процесса; `thread_policy_set`
     (`THREAD_TIME_CONSTRAINT_POLICY`) для аудиопотока.
   - Windows: `SetPriorityClass` (класс процесса) для остальных потоков и UI;
     `AvSetMmThreadCharacteristics("Pro Audio")` + `AvSetMmThreadPriority` по
     порогам 1–19 normal, 20–49 high, 50+ critical для аудиопотока.
   - Уровни `Level` с serde `snake_case`, nice-соответствие 19/10/0/-5/-10 и
     маппингом на Windows priority class.
   - Ошибки без аллокаций (`RealtimeError`), чтобы их можно было сохранить из
     аудиопотока в атомик и разобрать в управляющем потоке.
2. **Конфиг `dj-config::RealtimeSettings`** — новые поля `engine_priority` и
   `ui_priority` типа `dj_priority::Level`, defaults `below_normal`/`normal`;
   существующие `priority`/`require` сохраняют имена и диапазоны. Валидация и
   тесты дефолтов/парсинга/отказа неизвестного уровня.
3. **Движок `dj-engine`** — сразу после чтения конфига (до создания потоков)
   выставить приоритет остальных потоков на основном потоке; все будущие потоки
   наследуют его. В `LiveConfig`/`LiveOutput` передать `realtime_priority`;
   колбэк один раз при первом блоке поднимает свой поток в RT
   (`apply_realtime`), при отказе — возвращает nice 0 (`normal`). После первых
   колбэков `run_device` проверяет результат: `require=true` и отказ — вернуть
   ошибку запуска; иначе `log::warn`. Второй аудиопоток (cue) получает тот же
   приоритет. `realtime.require` больше не мёртвый ключ.
4. **UI `dj-ui`** — лаунчер читает `Config` и передаёт дочернему процессу
   `HAULER_UI_PRIORITY_LEVEL`; `main()` до создания `QGuiApplication` (пока
   процесс однопоточный) применяет уровень: Linux/macOS `setpriority`, Windows
   `SetPriorityClass`. Ошибка — предупреждение в stderr, работа продолжается.
5. **Настройки и документация** — строки в `SettingsWindow.qml` (число 1–95 для
   аудио, выбор уровней для движка и UI, fallback, hints с рекомендациями);
   убрать `realtime.require` из `isUnsupportedPath`, добавить все `realtime.*`
   в restart-ключи; обновить `docs/operations/settings.md`,
   `docs/operations/realtime-audio.md`, ADR-0010/новый ADR при необходимости.
   В комментариях к настройкам указать рекомендации.

## Проверка

- `cargo test -p dj-priority -p dj-config`; тесты маппинга уровней и ошибок.
- `cargo test -p dj-audio-io -p dj-engine`; тест `apply_realtime`/fallback или
  проверка состояния приоритета после первого колбэка (без реального RT-права —
  ожидаемый отказ и предупреждение).
- Сборка и прогон `scripts/ui.sh --build-only`, offscreen smoke/SettingsWindow
  проверка новых строк; проверить, что UI-процесс получает nice по env
  (через `/proc/<pid>/stat` на Linux).
- Гейты: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  -- -D warnings`, `scripts/check-docs.sh`, `cargo test --workspace
  --no-fail-fast`.
- Для Windows/macOS: проверить `cargo check --target` доступных целей (если
  установлены) и компиляцию C++-веток; функционально на Linux проверить nice
  и отказ RT без привилегии.

## Риски

- Linux: уровень выше `normal` требует `RLIMIT_NICE`/`CAP_SYS_NICE`, RT —
  `rtprio`; без прав настройка честно предупреждает и не блокирует запуск,
  кроме `realtime.require=true`.
- Изменение `engine_priority`/`ui_priority`/`priority` требует перезапуска
  соответствующего процесса (помечены restart).
- На macOS RT задаётся time-constraint (числовой `priority` там не имеет
  FIFO-шкалы; применяется сам факт RT-политики).


## Статус выполнения

- Реализованы `dj-priority`, `realtime.engine_priority`/`ui_priority`, применение
  приоритетов в `dj-engine`/`dj-audio-io`/`dj-launcher`/`dj-ui`.
- Проверено на Linux: `dj-engine` с `engine_priority=idle/normal/high` даёт nice
  19/0/0 (high без прав предупреждает и оставляет inherited); `dj-ui` с env
  `normal`/`below_normal` даёт nice 0/10; `cargo test -p dj-priority -p dj-config
  -p dj-audio-io` зелёные; `clippy` и `check-docs.sh` зелёные; `ui.sh --smoke`
  exit 0; `ui.sh --build-only` зелёный.
- Windows/macOS: код под cfg-ветками написан, но кросс-цели в этом окружении
  не установлены (`core` для target отсутствует); проверка ограничена Linux.
