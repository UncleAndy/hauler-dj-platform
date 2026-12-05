# Клавиатура как второе лицо словаря действий — полный план

> **Состояние на 05.12:** **закрыто** — словарь 124 имени, окно умеет все, `--keyboard-check` зелёная; ниже разбор
> решений и задач.

**Цель:** любое дискретное действие приложения вешается на клавишу (в том числе с Shift/Ctrl/Alt), настраивается в
окне с ловлей нажатия, и делает ровно то же, что делает пад контроллера с тем же именем действия.

**Архитектура:** словарь один — `Action` в `crates/dj-controller-core/src/actions.rs` (около тридцати вариантов,
`parse(&str)` и `name()` уже есть). Окно не перечисляет действия само: список приходит из словаря командой
`dj-controller --actions`. Исполнение в окне — таблица «имя действия → вызов `BridgeClient`», и проверка
`--keyboard-check` сверяет её с тем же списком из словаря, поэтому новое действие не может появиться без обработчика
в окне. Привязки — `keyboard.toml` рядом с `layout.json`, применяются без перезапуска.

**Почему не мост Rust↔C++:** окно линкует Rust только как vendor-заголовки (`crates/dj-signalsmith-sys/vendor`,
`apps/dj-ui/CMakeLists.txt:85-90`); настоящий `cxx`-мост — новая сборка на трёх ОС плюс дублирование всё равно
(в службе контроллера и в окне разный транспорт: `dj_bridge` против сокета окна). Поэтому единство держится не общим
кодом, а общим **списком имён** и проверкой, которая ловит расхождение. Цена названа прямо: логика переключателей
(play/cue/loop по состоянию деки) существует в двух местах, и её совпадение доказывается нажатием клавиши в
`--keyboard-check`, а не обещанием.

**Стек:** C++20/Qt 6.11 (окно), Rust (словарь и служба контроллера), TOML (файл привязок), offscreen-проверки
(`scripts/ui.sh`).

---

## Состояние на старте (проверено)

- `Action` — `crates/dj-controller-core/src/actions.rs:99` (`parse`) и `:191` (`name`); вариантов порядка тридцати:
  транспорт деки, кью, луп, битджамп, nudge, pitch, браузер, Rec, загрузка в деку, Sync/Master/Reverse/Slip.
- Исполнение действий — `apps/dj-controller/src/main.rs` (`f1_commands` :339, `load_into_stopped` :597, `f1_send` :611);
  служба собирает `dj_domain::DjCommand`.
- Флага `--actions` у службы **нет** — его надо добавить (Task 2).
- Транспорт в окне: `BridgeClient::play(const QString &deck, bool enabled)` (`apps/dj-ui/src/BridgeClient.h:492`),
  `BridgeClient::cue(const QString &deck, const QString &action, int slot)` (`:495`), `load(deck, path)`.
  Остальные (loop, beat jump, sync, master, reverse, slip, nudge, pitch, record, browser) ищутся по месту перед
  соответствующей задачей — в плане они названы «найти вызов», а не выдуманы.
- Жёстких сочетаний в QML три: `apps/dj-ui/qml/shell/ShellLayout.qml:106`,
  `apps/dj-ui/qml/browser/BrowserPanel.qml:141` и `:147`.
- Файл раскладки: `LayoutSettings::m_file` (`apps/dj-ui/src/LayoutSettings.cpp:612`) — `keyboard.toml` кладётся рядом.
- Страницы настроек перечислены моделью в `apps/dj-ui/qml/settings/SettingsWindow.qml` (14 секций); проверка секций
  в `apps/dj-ui/src/checks/SettingsChecks.cpp` сверяет их по имени и по списку самого окна — новая секция `keyboard`
  добавляется и туда.

## Принятые решения

1. Словарь — тот же, что у контроллеров (ответ владельца, 05.12).
2. Привязки живут в `keyboard.toml` рядом с `layout.json`, применяются без перезапуска.
3. Привязываются только дискретные действия; уровни (фейдеры, ручки, `pitch`) — нет.
4. Ловля нажатия — в окне настроек, по образцу Detect у контроллера.
5. Жёсткие `Shortcut` уходят, их сочетания становятся умолчаниями таблицы.
6. В списке действий показывается имя как есть (`deck_a.play`) плюс короткая подсказка (ответ владельца, 05.12:
   «все по умолчанию»). Таблицы человеческих подписей не заводим: она разошлась бы со словарём.
7. Список действий окно читает из `actions.txt` рядом с `keyboard.toml`, а обновляет его лаунчер при старте — не
   отдельный процесс на каждое открытие окна и не выдуманный список в C++.
8. `keyboard.toml` по умолчанию содержит нынешние жёсткие сочетания (`ctrl+end` и два из списка): обновление не
   отбирает у диджея то, что работало.

---

# Задачи

## Task 1: круговой тест имён словаря

**Цель:** каждое действие имеет имя, и имя разбирается обратно в то же действие; новое действие нельзя добавить без
имени.

**Файлы:** создать `crates/dj-controller-core/tests/action_names.rs`.

**Шаг 1.** Тест — перечислить все варианты руками (перечисление — данные, обхода по индексу у Rust нет):

```rust
use dj_controller_core::Action;

#[test]
fn every_action_names_itself_and_reads_its_name_back() {
    let all = vec![
        Action::DeckPlay { deck: 0 },
        Action::Hotcue { deck: 0, slot: 1 },
        Action::Record,
        Action::LoadStoppedLeft,
        Action::BrowserShow,
        // … по одному на каждый вариант, включая deck: 3 и slot: 8
    ];
    for action in all {
        let name = action.name();
        assert_eq!(Action::parse(&name), Some(action), "{name} did not read back");
        assert!(!name.is_empty() && !name.contains(' '), "a name with a space is a name nobody can type: {name}");
    }
}
```

**Шаг 2.** Прогон: `cargo test -p dj-controller-core --test action_names` — ожидается PASS (сейчас имена уже есть).
Если вариант без обработки в `name()` — тест падает на нём, и это первый найденный дефект словаря.

**Шаг 3.** Коммит: `git commit -m "test: каждое действие словаря читается обратно по своему имени"`.

## Task 2: признак «дискретное» и команда `--actions`

**Цель:** словарь сам говорит окну, какие действия можно повесить на клавишу.

**Файлы:** `crates/dj-controller-core/src/actions.rs`, `crates/dj-controller-core/tests/action_names.rs`,
`apps/dj-controller/src/main.rs`.

**Шаг 1.** В `actions.rs` — метод с явным правилом и комментарием:

```rust
/// Whether a key can stand for this action. A key has no position, so everything that is a level (a fader, a gain, a
/// pitch) is out: binding one would mean inventing a value the DJ never gave.
pub fn discrete(self) -> bool {
    !matches!(
        self,
        Action::ChannelFader { .. }
            | Action::CueGain
            | Action::CueMix
            | Action::MasterGain
            | Action::ChannelGain { .. }
            | Action::DeckPitch { .. }
    )
}
```

**Шаг 2.** Тест на классификацию (в том же файле тестов): два списка — уровни и дискретные — и утверждение, что
деление покрывает весь перечень из Task 1 без пересечений.

**Шаг 3.** В `apps/dj-controller/src/main.rs` — флаг, по образцу существующих (`--devices`, `--profile`):

```rust
if arguments.iter().any(|a| a == "--actions") {
    for name in dj_controller_core::Action::all_discrete_names() {
        println!("{name}");
    }
    return Ok(());
}
```

`Action::all_discrete_names()` — новый метод рядом с `discrete()`, возвращает `Vec<String>` в порядке объявления;
тест из Task 1 проверяет, что имён столько же, сколько вариантов минус уровни.

**Шаг 4.** Прогон: `cargo run -p dj-controller -- --actions | head` — ожидается список вида
`browser.show`, `deck_a.play`, …; `cargo run -p dj-controller -- --actions | wc -l` — число, которое потом сверит
проверка окна.

**Шаг 5.** Коммит: `git commit -m "controller: словарь говорит, какие действия дискретны, и отдаёт их списком"`.

## Task 3: разбор комбинации клавиш (C++)

**Цель:** одна функция читает и пишет `ctrl+shift+space` одинаково.

**Файлы:** создать `apps/dj-ui/src/KeyboardShortcut.h`, `apps/dj-ui/src/KeyboardShortcut.cpp`; подключить в
`apps/dj-ui/CMakeLists.txt` (рядом с `src/WaveformItem.cpp`).

**Шаг 1.** Тип:

```cpp
struct KeyboardShortcut
{
    Qt::KeyboardModifiers modifiers = Qt::NoModifier;  // только Ctrl/Shift/Alt/Meta
    int key = 0;                                        // Qt::Key_*
    bool valid() const { return key != 0; }
    QString toString() const;                           // "ctrl+shift+space", порядок ctrl, shift, alt, meta
    static KeyboardShortcut fromString(const QString &text);   // пустой, если строка не разбирается
    static KeyboardShortcut fromEvent(const QKeyEvent *event); // модификатор сам по себе — пустой
};
```

Правила: имена клавиш — строчные (`space`, `end`, `return`, `left`, односимвольные — как есть); неизвестное слово —
пустой результат, и вызывающая сторона говорит, где именно опечатка.

**Шаг 2.** Проверка разбора — в Task 9 (в проекте нет C++-юнит-тестов, проверки живут в `--*-check`); здесь только
сборка: `cargo run -p dj-engine --version >/dev/null` не нужен, достаточно `bash scripts/ui.sh --build-only`.

## Task 4: чтение и запись `keyboard.toml`

**Файлы:** создать `apps/dj-ui/src/KeyboardBindings.h`, `.cpp`; подключить в `CMakeLists.txt`.

**Шаг 1.** Загрузчик по образцу `LayoutSettings::load`: читает `[keys]`, для каждой строки разбирает комбинацию и
имя действия. Ошибка — объект с номером строки и текстом:

```cpp
struct BindingError { int line; QString text; };
bool load(const QString &path, QVector<BindingError> &errors);
bool save(const QString &path) const;
QString assignment(const QString &action) const;      // "" когда не назначено
QString holderOf(const KeyboardShortcut &key) const;  // имя действия, занявшего комбинацию
bool assign(const QString &action, const KeyboardShortcut &key, QString &refusal);
void clear(const QString &action);
```

`assign` отказывает, если комбинация занята другим действием (`refusal` = имя держателя), и не меняет файл.

**Шаг 2.** Умолчания, которые сегодня жёсткие:

```toml
[keys]
"ctrl+end" = "browser.last"
```

(остальные два `Shortcut` из `BrowserPanel.qml:141,147` переносятся туда же на Task 8, с их нынешними сочетаниями).

**Шаг 3.** Сборка: `bash scripts/ui.sh --build-only`.

## Task 5: таблица «действие → вызов окна»

**Файлы:** создать `apps/dj-ui/src/KeyboardActions.h`, `.cpp`.

**Шаг 1.** Одна точка исполнения:

```cpp
class KeyboardActions
{
public:
    KeyboardActions(BridgeClient &bridge, FileBrowser &browser, SettingsModel &settings);
    /// Empty when the name is not one this window can do — the caller turns that into an error at load time.
    std::function<void()> forName(const QString &name) const;
    QStringList names() const;   // имена, которые окно умеет: сверяется с `--actions`
};
```

Внутри — по одной ветке на имя: `deck_a.play` читает состояние деки A из снапшота и зовёт
`bridge.play("A", !playing)`; `deck_a.cue` — `bridge.cue("A", "trigger", 0)` (точный вид действия смотреть в
`BridgeClient::cue` перед правкой); `record` — тот вызов, которым пользуется кнопка Rec в верхней панели; и так далее.
Каждая ветка — три строки, комментарий не нужен: имя само говорит, что делает.

**Шаг 2.** Неизвестное имя — не ветка по умолчанию, а пустая функция: загрузка привязок с таким именем обязана
упасть с текстом «the window cannot do <имя>».

## Task 6: маршрутизация клавиш

**Файлы:** создать `apps/dj-ui/src/KeyboardRouter.h`, `.cpp`; правка `apps/dj-ui/src/main.cpp` (установка фильтра на
окно).

**Шаг 1.** Фильтр событий окна:

```cpp
bool KeyboardRouter::eventFilter(QObject *watched, QEvent *event)
{
    if (event->type() != QEvent::KeyPress) return QObject::eventFilter(watched, event);
    auto *key = static_cast<QKeyEvent *>(event);
    if (key->isAutoRepeat()) return false;              // привязка — нажатие, а не поток
    if (m_capture) { take(*key); return true; }         // захват съедает всё, включая Escape
    const QString action = m_bindings.assignment(KeyboardShortcut::fromEvent(key).toString());
    if (action.isEmpty()) return false;
    if (auto run = m_actions.forName(action)) { run(); return true; }
    return false;
}
```

**Шаг 2.** Сборка и дым: `bash scripts/ui.sh --smoke`.

## Task 7: страница Settings → Keyboard

**Файлы:** `apps/dj-ui/qml/settings/SettingsWindow.qml` (модель секций + страница), `apps/dj-ui/src/checks/
SettingsChecks.cpp` (список секций), `apps/dj-ui/src/SettingsModel.cpp` (если строки пишутся не через `layout:`).

**Шаг 1.** Секция `keyboard` → заголовок «Keyboard», страница со списком: строка на действие — имя, подпись,
текущая комбинация, кнопки **Detect** и **Clear**. Строки строятся из списка, пришедшего от `dj-controller --actions`
(файл читается при старте окна; если файла нет — страница показывает причину, а не пустоту).

**Шаг 2.** Detect: кнопка взводит `KeyboardRouter::beginCapture(action)`; захват показывает «press a combination…»,
Escape отменяет, занятая комбинация возвращает отказ с именем держателя, успешная запись пишет файл и обновляет строку.

**Шаг 3.** Проверка секций: в `SettingsChecks.cpp` добавить `{keyboard, "Keyboard"}` в таблицу и убедиться, что
`--settings-window-check` не считает секции по индексу (он уже переведён на имена).

## Task 8: жёсткие сочетания уходят в таблицу

**Файлы:** `apps/dj-ui/qml/shell/ShellLayout.qml:106`, `apps/dj-ui/qml/browser/BrowserPanel.qml:141,147`,
`apps/dj-ui/src/KeyboardBindings.cpp` (умолчания).

**Шаг 1.** Каждый `Shortcut` заменяется действием в таблице с тем же сочетанием и тем же поведением; в QML остаётся
только то, что не является действием (например, навигация внутри списка стрелками, если она контекстная).

**Шаг 2.** Прогон `bash scripts/ui.sh --ctrl-end-check` — список обязан уходить в конец по Ctrl+End уже через таблицу.

## Task 9: `--keyboard-check`

**Файлы:** новый `apps/dj-ui/src/checks/KeyboardChecks.cpp`, объявление в `Checks.h`, опция и диспетчеризация в
`main.cpp`, кейс в `scripts/ui.sh`.

**Шаг 1.** Отправка настоящего нажатия (как колесо в `DeckViewChecks.cpp:7348`):

```cpp
QKeyEvent press(QEvent::KeyPress, Qt::Key_Space, Qt::ControlModifier | Qt::ShiftModifier);
QCoreApplication::sendEvent(window, &press);
```

**Шаги проверки (каждый — отдельный пункт отчёта):**

1. `space` — дека A поехала (`playing` в снапшоте);
2. `ctrl+space` — поехала B, A не тронута;
3. `shift+alt+q` — кью деки A встал (сверить `cues` в снапшоте);
4. Detect: открыть Settings → Keyboard, нажать Detect у действия, нажать `ctrl+shift+r`, прочитать `keyboard.toml` —
   в файле ровно `ctrl+shift+r`;
5. Detect занятой комбинации — отказ, файл не изменился, в отказе имя держателя;
6. `browser.last` по `ctrl+end` — курсор в конце списка;
7. сверка словаря: строки `dj-controller --actions` (переданные как `--actions-file`) против `KeyboardActions::names()`
   — ни одного имени без обработчика и ни одного обработчика без имени.

**Шаг 2.** Кейс в `scripts/ui.sh`:

```bash
  --keyboard-check)
    # …движок на null-sink, фикстура, layout-file, как у --zoom-check…
    "$engine_bin" --actions >"$run_dir/actions.txt"
    QT_QPA_PLATFORM=offscreen "$build_dir/apps/dj-ui/dj-ui" --connect "$socket" \
        --keyboard-check --load "$fixture" --layout-file "$run_dir/layout.json" --actions-file "$run_dir/actions.txt"
    ;;
```

**Шаг 3.** Прогон: `bash scripts/ui.sh --keyboard-check` — ожидается семь строк `dj-ui: …` и код 0.

## Task 10: документация и гейт

**Файлы:** `docs/operations/settings.md` (новая секция «Клавиатура»), `docs/release-notes-0.3.0.md` (один абзац),
`scripts/check.sh` (если проверок стало больше — добавить кейс в общий прогон).

**Шаг 1.** В `settings.md` — таблица: файл, ключи (`[keys]`, форма комбинации, правила отказа), где переопределить.
**Шаг 2.** В заметках — что теперь клавиша делает то же, что пад, и что Detect настроен так же, как у контроллера.
**Шаг 3.** Полный прогон `bash scripts/check.sh` и отдельно `bash scripts/ui.sh --keyboard-check --zoom-check`.

---

## Проверки и что они доказывают

| Проверка | Что доказывает |
|---|---|
| `cargo test -p dj-controller-core --test action_names` | у каждого действия есть имя, и имя читается обратно |
| `cargo run -p dj-controller -- --actions` | список действий приходит из словаря, а не из окна |
| `--keyboard-check` п.1–3 | клавиша доходит до движка, и модификаторы различаются |
| `--keyboard-check` п.4–5 | Detect записывает именно нажатое и не перетирает чужое |
| `--keyboard-check` п.6 | умолчания заменили жёсткие `Shortcut`, а не легли рядом |
| `--keyboard-check` п.7 | окно знает ровно те действия, что знает словарь |
| `--ctrl-end-check`, `--settings-window-check` | старые проверки не сломаны новой страницей и новым путём |

## Риски

- **Две копии логики переключателей** (служба контроллера и окно). Лечится не общим кодом, а п.1–3 проверки; при
  расхождении падает не «код», а конкретное нажатие.
- **Фокус.** Если фокус в поле ввода (поиск, имя плейлиста), клавиша-действие не должна срабатывать: фильтр обязан
  пропускать нажатия, когда фокус в `TextInput`/`SpinBox`, иначе «пробел» в поиске начнёт играть деку.
- **Автоповтор** удерживаемой клавиши — игнорируется маршрутизатором.
- **AltGr** (правый Alt) в части раскладок приходит как `Ctrl+Alt`: комбинация нормализуется, и «ctrl+alt+q» не
  должен внезапно означать «altgr+q». Решение: если в событии есть `AltGr`, комбинация не привязывается, а Detect
  говорит об этом.
- **Порядок модификаторов** нормализуется при записи, иначе одна комбинация живёт в файле двумя строками.
- **Windows/macOS:** `Qt::Key_*` одинаковы, но текстовые имена клавиш (`space`, `return`) должны быть таблицей, а не
  `QKeySequence` — `QKeySequence::toString` переводит имена на язык системы, и файл перестаёт быть переносимым.

## Состояние (закрыто)

Резолвер landed, и звенья сшиты: имя идёт в движок, движок разрешает его по своим ячейкам, окно таблицы не держит.
--keyboard-check: 124 из 124, ни одного имени вне словаря; пробел поднимает деку A, ctrl+space — деку B.

Что добавилось после первой редакции и тоже закрыто:

- **Shift в привязке.** Qt отдаёт знак, который клавиша печатает (`Key_Exclam` вместо `Key_1`); знак возвращается к
  клавише под ним, поэтому `Shift+1` и читается, и пишется как `shift+1`. Комбинация без письменной формы не
  записывается вовсе.
- **Фильтр клавиш стоит на приложении** и переставляется в начало цепочки при захвате: попап настроек ставит свой
  фильтр и иначе съедает нажатие.
- **Загрузка по имени проходит маршрутизатор**: имя разворачивается до обычной раздачи, поэтому `Load` доходит до
  погрузчика с курсором окна (`browser_cursor`/`browser_open` в `DjCommand::Action`), а не мимо него.
- **Отказ называет нажатие**: `lastRefusal` и консольные `press sent` / `press taken` / `press refused`, плюс
  `dj-engine: press <имя> became N command(s)`. Строка состояния для этого не годится — её переписывает снимок.
Дискретных имён 124: поворот энкодера (BrowserPlaceStepByTurn) отнесён к недискретным — это поворот, а не нажатие.

## Резолвер: черновик (05.12, не в дереве)

Решение владельца: «имя должно разрешаться в команду один раз и в одном месте» — принято, реализуется на стороне
движка. Ниже то, что уже выяснено по коду, чтобы следующий сеанс не читал это заново.

- **Провод бесплатен.** Команды идут как serde-тегированный JSON: `{"Play": {"deck": "A", "enabled": true}}`
  (`apps/dj-ui/src/BridgeClient.cpp`, `BridgeClient::play`). Значит новое имя едет как `{"Action": {"name": "deck_a.sync"}}`
  без отдельного сообщения протокола — достаточно варианта в `DjCommand`.
- **Команды существуют все.** `crates/dj-domain/src/lib.rs`, `enum DjCommand`: `Play`, `Load`, `Cue{deck, action:
  CueAction, slot}`, `CueAction::{Set,Delete,Jump}(u8)`, `Sync{deck, mode: SyncMode}`, `Master{deck}`, `SetReverse{deck,
  enabled}`, `SetSlip{deck, enabled}`, `BeatJump{deck, beats: f64, quantize}`, `SetPadLoop{deck, slot}`, `Nudge{deck,
  amount: f32}`, `SetChannelCue{deck, on}`, `LoopBeats{deck, beats: u32}`, `RecordToggle`, `BrowserShow{open}`,
  `BrowserStep{delta}`, `BrowserPlaceStep{delta}`, `BrowserPlaceToggle`, `BrowserCursor{path}`.
- **Черновик резолвера** лежит вне дерева: `/home/hermes/djprobe/resolve.rs` — `ActionState` (playing/master/slip/
  reverse/channel_cue/recording/browser_open/browser_cursor/hotcues) и `resolve(action, &state) -> Vec<DjCommand>` с
  веткой на каждое дискретное действие; уровни возвращают пустой список.
- **Два неизвестных, из-за которых черновик не собран:** точные варианты `SyncMode` (черновик предполагает `On`) и
  есть ли у `Cue` поле `slot` рядом с `action`. Проверяются одним `grep` по `crates/dj-domain/src/lib.rs`.
- **Куда встаёт вызов:** вход команд в движке — `Submission` (`apps/dj-engine/src/lib.rs:2216`) и его отправка
  (`apps/dj-engine/src/main.rs:3616`). Там `DjCommand::Action { name }` разворачивается в список команд, каждая идёт
  обычным путём; для маршрутизации по деке (`deck_of`), ack и журнала (`log.rs:259`) вариант `Action` значит «деки
  нет» и `Accepted`.
- **Состояние для toggles** берётся из того, что движок уже держит: `is_playing()` есть в `apps/dj-engine/src/lib.rs:1194`,
  master/slip/reverse — из опубликованного состояния деки. Именно поэтому резолвер и переносится в движок: там эта
  истина уже лежит.

## Открытые вопросы

Открытых нет: все три решены 05.12 ответом «все по умолчанию» и записаны в «Принятые решения» (пп. 6–8).

~~1. Подпись действия в списке — как есть или человеческий текст?~~ → имя как есть плюс подсказка (п. 6).

~~2. Где живёт список действий для окна — файл от `scripts/ui.sh` или окно само зовёт службу?~~ → `actions.txt`
рядом с `keyboard.toml`, обновляет лаунчер (п. 7).

~~3. Что писать в `keyboard.toml` при его отсутствии — пусто или умолчания?~~ → умолчания (п. 8). Этот вопрос
блокировал Task 4 и снят.

## Состояние работ

> **05.12, Task 1 закрыт.** `crates/dj-controller-core/tests/action_names.rs`: один тест, зелёный. Словарь — 29
> вариантов; тест обходит их все (деки 0–3, слоты 1–8, каналы 0–3, полосы 0–2) и требует три вещи: имя не пустое и
> без пробелов, `parse(name)` возвращает тот же вариант, и два разных варианта не носят одно имя. Круг сошёлся с
> первого раза — дефектов в словаре не нашлось, и это записано как факт, а не как «должно работать».

> **05.12, Tasks 2–7 и 9 в работе/закрыты по коду.** `dj-controller --actions` печатает 125 имён (дискретная половина
> словаря, развёрнутая по декам и слотам). Окно получило `KeyboardShortcut` (разбор и запись комбинации, AltGr
> отказывается), `Keyboard` (файл `keyboard.toml`, ловля нажатия, отказ занятой комбинации с именем держателя,
> исполнение 17 имён), страницу **Settings → Keyboard** со строками и кнопками Detect/Clear.
> `--keyboard-check` зелёный и доказывает четыре вещи: в словаре 125 имён, окно умеет 17, ни одного имени вне словаря;
> Detect записал `space` и пробел поехал деку A; `ctrl+space` поехал деку B, а `space` остался за A; занятая
> комбинация отказана строкой «ctrl+space is already deck_b.play», и файл не переписан.
> **Открыто:** окно умеет 17 имён из 125 — остальные (sync, master, reverse, slip, beatjump, nudge, pad-loop, канал,
> плейсменты браузера) отказываются при загрузке с текстом «the window cannot do …», потому что у окна пока нет
> команд для них; закрывается это резолвером действий на стороне движка (см. §1). Task 8 (три жёстких `Shortcut`
> уходят в умолчания) и Task 10 (документация) не сделаны; кнопка Detect проверена через объект `Keyboard`, а не
> нажатием по кнопке страницы.
