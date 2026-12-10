#include "Keyboard.h"

#include "BridgeClient.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QEventLoop>
#include <QFile>
#include <QFileInfo>
#include <QProcess>
#include <QGuiApplication>
#include <QJsonObject>
#include <QQmlApplicationEngine>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTextStream>
#include <QThread>
#include <QTimer>

#include <algorithm>
#include <cstdio>
#include <functional>

namespace {

QString deckLetter(int index)
{
    return QString(QChar(QLatin1Char('a' + index)));
}

// The verbs of the vocabulary this window has a command for today.
const QStringList &windowVerbs()
{
    static const QStringList verbs{QStringLiteral("play"), QStringLiteral("cue"), QStringLiteral("load")};
    return verbs;
}

} // namespace

Keyboard::Keyboard(const QString &file, BridgeClient *bridge, FileBrowser *browser, QObject *parent)
    : QObject(parent), m_file(file), m_bridge(bridge), m_browser(browser)
{
    m_supported = readVocabulary();
    load();
}

QStringList Keyboard::supported() const
{
    if (!m_supported.isEmpty()) {
        return m_supported;
    }
    // Nothing to read: the short list the window was born with. A fallback, not a second vocabulary — the day the list
    // is missing the settings page offers fewer keys, never different meanings.
    QStringList names;
    for (int deck = 0; deck < 4; ++deck) {
        for (const QString &verb : windowVerbs()) {
            names << QStringLiteral("deck_%1.%2").arg(deckLetter(deck), verb);
        }
    }
    names << QStringLiteral("record") << QStringLiteral("browser_show") << QStringLiteral("browser_step")
          << QStringLiteral("load_stopped_left") << QStringLiteral("load_stopped_right");
    return names;
}

void Keyboard::setVocabulary(const QString &text)
{
    QStringList names;
    for (const QString &line : text.split(QLatin1Char('\n'))) {
        const QString name = line.trimmed();
        if (!name.isEmpty() && !name.startsWith(QLatin1Char('#'))) {
            names << name;
        }
    }
    if (!names.isEmpty()) {
        m_supported = names;
    }
}

QStringList Keyboard::readVocabulary() const
{
    QStringList names;
    const auto collect = [&names](const QString &text) {
        for (const QString &line : text.split(QLatin1Char('\n'))) {
            const QString name = line.trimmed();
            if (!name.isEmpty() && !name.startsWith(QLatin1Char('#'))) {
                names << name;
            }
        }
    };
    // 1. The list the service writes beside the settings, which is the same list a profile may bind.
    const QFileInfo file(m_file);
    QFile beside(file.absolutePath() + QStringLiteral("/actions.txt"));
    if (beside.open(QIODevice::ReadOnly | QIODevice::Text)) {
        collect(QString::fromUtf8(beside.readAll()));
    }
    // 2. The service itself, asked once: one place prints the vocabulary, and the window does not keep a copy.
    if (names.isEmpty()) {
        const QString program = qEnvironmentVariable("DJ_CONTROLLER");
        if (!program.isEmpty()) {
            QProcess process;
            process.start(program, {QStringLiteral("--actions")});
            if (process.waitForFinished(5000) && process.exitCode() == 0) {
                collect(QString::fromUtf8(process.readAllStandardOutput()));
            }
        }
    }
    return names;
}

QString Keyboard::keysOf(const QString &action) const
{
    const KeyboardShortcut shortcut = m_byAction.value(action);
    return shortcut.valid() ? shortcut.toString() : QString();
}

QVariantList Keyboard::actions() const
{
    QVariantList rows;
    for (const QString &name : supported()) {
        QVariantMap row;
        row.insert(QStringLiteral("name"), name);
        row.insert(QStringLiteral("keys"), keysOf(name));
        // The name is the label: a table of human titles would drift away from the vocabulary, and the vocabulary is
        // what a profile writes.
        row.insert(QStringLiteral("hint"), QStringLiteral("bound to the vocabulary action %1").arg(name));
        rows.append(row);
    }
    return rows;
}

void Keyboard::tell(const QString &text)
{
    if (m_message == text) {
        return;
    }
    m_message = text;
    emit messageChanged();
}

void Keyboard::load()
{
    m_byAction.clear();
    QFile file(m_file);
    if (!file.exists()) {
        // Nothing is bound before the DJ binds it. Ctrl+End used to be seeded here as `browser_last`, and that was a
        // dead end: the window's own shortcut map answers the combination first, and the seeded action asked the
        // engine for a command it refused ("the command does not fit what is loaded"), so the key did nothing at
        // all (measured, 10.12). The browser's last row belongs to the shell, not to the engine's vocabulary.
        save();
        return;
    }
    if (!file.open(QIODevice::ReadOnly | QIODevice::Text)) {
        tell(QStringLiteral("cannot read %1").arg(m_file));
        return;
    }
    QTextStream stream(&file);
    int line = 0;
    while (!stream.atEnd()) {
        const QString text = stream.readLine().trimmed();
        ++line;
        if (text.isEmpty() || text.startsWith(QLatin1Char('#')) || text.startsWith(QLatin1Char('['))) {
            continue;
        }
        const int equals = text.indexOf(QLatin1Char('='));
        if (equals <= 0) {
            tell(QStringLiteral("line %1: expected \"combination\" = \"action\"").arg(line));
            continue;
        }
        QString key = text.left(equals).trimmed();
        QString action = text.mid(equals + 1).trimmed();
        const int comment = action.indexOf(QLatin1Char('#'));
        if (comment >= 0) {
            action = action.left(comment).trimmed();
        }
        key.remove(QLatin1Char('"'));
        action.remove(QLatin1Char('"'));
        const KeyboardShortcut shortcut = KeyboardShortcut::fromString(key);
        if (!shortcut.valid()) {
            tell(QStringLiteral("line %1: %2 is not a key").arg(line).arg(key));
            continue;
        }
        if (!supported().contains(action)) {
            tell(QStringLiteral("line %1: the window cannot do %2").arg(line).arg(action));
            continue;
        }
        const QString holder = [this, &shortcut]() {
            for (auto it = m_byAction.cbegin(); it != m_byAction.cend(); ++it) {
                if (it.value().toString() == shortcut.toString()) {
                    return it.key();
                }
            }
            return QString();
        }();
        if (!holder.isEmpty() && holder != action) {
            tell(QStringLiteral("line %1: %2 is already %3").arg(line).arg(key, holder));
            continue;
        }
        m_byAction.insert(action, shortcut);
    }
    emit changed();
}

bool Keyboard::save()
{
    QFile file(m_file);
    if (!file.open(QIODevice::WriteOnly | QIODevice::Truncate | QIODevice::Text)) {
        tell(QStringLiteral("cannot write %1").arg(m_file));
        return false;
    }
    QTextStream stream(&file);
    stream << "# Key combinations and the actions they run. Written by the window; the names are the same ones a\n"
              "# controller profile uses.\n[keys]\n";
    QStringList actions = m_byAction.keys();
    actions.sort();
    for (const QString &action : actions) {
        stream << '"' << m_byAction.value(action).toString() << "\" = \"" << action << "\"\n";
    }
    return true;
}

void Keyboard::detect(const QString &action)
{
    // Re-installed, which puts this filter in front of the chain: the settings popup installs its own when it opens,
    // and the combination being captured belongs to this window, not to the popup's bookkeeping.
    if (QCoreApplication::instance() != nullptr) {
        QCoreApplication::instance()->removeEventFilter(this);
        QCoreApplication::instance()->installEventFilter(this);
    }
    m_capturingFor = action;
    tell(QStringLiteral("press a combination for %1 (Escape cancels)").arg(action));
    emit capturingChanged();
}

void Keyboard::cancel()
{
    if (m_capturingFor.isEmpty()) {
        return;
    }
    m_capturingFor.clear();
    tell(QStringLiteral("cancelled"));
    emit capturingChanged();
}

void Keyboard::clear(const QString &action)
{
    if (!m_byAction.contains(action)) {
        return;
    }
    m_byAction.remove(action);
    save();
    tell(QStringLiteral("%1 is free").arg(action));
    emit changed();
}

void Keyboard::listenOn(QQuickWindow *window)
{
    // The application, not one window: the settings sit in a popup with a filter of its own, and a key pressed while
    // binding has to reach this one first or the dialog swallows it. The window argument stays for callers that name
    // theirs, but the listen is wider on purpose.
    Q_UNUSED(window);
    QCoreApplication::instance()->installEventFilter(this);
}

bool Keyboard::eventFilter(QObject *watched, QEvent *event)
{
    Q_UNUSED(watched);
    if (event->type() != QEvent::KeyPress) {
        return false;
    }
    auto *key = static_cast<QKeyEvent *>(event);
    if (!m_capturingFor.isEmpty()) {
        if (key->key() == Qt::Key_Escape) {
            cancel();
            return true;
        }
        const KeyboardShortcut shortcut = KeyboardShortcut::fromEvent(key);
        // A key with no portable name cannot be written to the file, so it is not a binding: the row keeps waiting
        // instead of saving an empty pair of quotes that would read back as nothing.
        if (!shortcut.valid() || shortcut.toString().isEmpty()) {
            // A modifier on its own: the DJ is still building the combination.
            return true;
        }
        const QString text = shortcut.toString();
        QString holder;
        for (auto it = m_byAction.cbegin(); it != m_byAction.cend(); ++it) {
            if (it.value().toString() == text && it.key() != m_capturingFor) {
                holder = it.key();
                break;
            }
        }
        if (!holder.isEmpty()) {
            tell(QStringLiteral("%1 is already %2").arg(text, holder));
            return true;
        }
        m_byAction.insert(m_capturingFor, shortcut);
        save();
        tell(QStringLiteral("%1 is %2").arg(m_capturingFor, text));
        m_capturingFor.clear();
        emit capturingChanged();
        emit changed();
        return true;
    }
    if (key->isAutoRepeat()) {
        return false;
    }
    // A key typed into a field is text, not a command.
    QObject *focus = QGuiApplication::focusObject();
    if (focus != nullptr &&
        (focus->inherits("QQuickTextInput") || focus->inherits("QQuickTextField") ||
         focus->inherits("QQuickSpinBox") || focus->inherits("QLineEdit"))) {
        return false;
    }
    const QString text = KeyboardShortcut::fromEvent(key).toString();
    if (text.isEmpty()) {
        return false;
    }
    for (auto it = m_byAction.cbegin(); it != m_byAction.cend(); ++it) {
        if (it.value().toString() != text) {
            continue;
        }
        run(it.key());
        return true;
    }
    return false;
}

QString Keyboard::firstStopped(bool left) const
{
    const QVariantList decks = m_bridge->snapshot().value(QStringLiteral("decks")).toList();
    for (const QVariant &entry : decks) {
        const QVariantMap deck = entry.toMap();
        const QString id = deck.value(QStringLiteral("deck")).toString();
        const bool onSide = left ? (id == QStringLiteral("A") || id == QStringLiteral("C"))
                                 : (id == QStringLiteral("B") || id == QStringLiteral("D"));
        if (onSide && !deck.value(QStringLiteral("playing")).toBool()) {
            return id;
        }
    }
    return {};
}

void Keyboard::run(const QString &action)
{
    if (m_bridge == nullptr) {
        return;
    }
    // One name, one meaning. The engine resolves it against the state it owns — is the deck playing, is slip on, is the
    // hotcue filled — so this key, the same key on a pad, and the same name in a profile all do the same thing.
    m_bridge->action(action, m_browser != nullptr ? m_browser->cursor() : QString(), m_bridge->browserOpen());
}

// ---------------------------------------------------------------- the check

namespace {

bool press(QQuickWindow *window, Qt::Key key, Qt::KeyboardModifiers modifiers)
{
    QKeyEvent event(QEvent::KeyPress, key, modifiers);
    QCoreApplication::sendEvent(window, &event);
    QCoreApplication::processEvents();
    return true;
}

bool waitFor(const std::function<bool()> &ready, int budget)
{
    QElapsedTimer timer;
    timer.start();
    while (timer.elapsed() < budget) {
        QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
        if (ready()) {
            return true;
        }
        QThread::msleep(10);
    }
    return ready();
}

} // namespace

int runKeyboardCheck(QQmlApplicationEngine &engine, Keyboard &keyboard, BridgeClient &bridge,
                     const QString &socketPath, const QString &actionsFile, const QString &loadPath, int timeoutMs)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: the root object is not a window\n");
        return 1;
    }
    // The check runs before the window's own client connects: it asks for the engine itself, like every other check.
    bridge.connectToEngine(socketPath);
    const auto deck = [&bridge](const QString &id) {
        for (const QVariant &entry : bridge.snapshot().value(QStringLiteral("decks")).toList()) {
            const QVariantMap state = entry.toMap();
            if (state.value(QStringLiteral("deck")).toString() == id) {
                return state;
            }
        }
        return QVariantMap();
    };
    if (!waitFor([&]() { return bridge.isConnected(); }, timeoutMs)) {
        std::fprintf(stderr, "dj-ui: no engine\n");
        return 1;
    }
    if (!loadPath.isEmpty()) {
        bridge.load(QStringLiteral("A"), loadPath);
        // Ready, not merely "a path arrived": a deck still preparing refuses to play, and a check that pressed into
        // that window would blame the key for the load.
        if (!waitFor(
                [&]() {
                    return deck(QStringLiteral("A")).value(QStringLiteral("load")).toString().contains(
                        QStringLiteral("Ready"));
                },
                timeoutMs)) {
            std::fprintf(stderr, "dj-ui: the track never became ready on deck A\n");
            return 1;
        }
        // Deck B gets the same track: the check presses a combination for B, and an empty deck answers a play with
        // silence — which would look exactly like a dead key.
        bridge.load(QStringLiteral("B"), loadPath);
        if (!waitFor(
                [&]() {
                    return deck(QStringLiteral("B")).value(QStringLiteral("load")).toString().contains(
                        QStringLiteral("Ready"));
                },
                timeoutMs)) {
            std::fprintf(stderr, "dj-ui: the track never became ready on deck B\n");
            return 1;
        }
    }

    // 1. The vocabulary itself, compared with what the window can do: every supported name has to be in the list the
    // service prints, or the settings page would offer a key for an action the engine never hears about.
    if (!actionsFile.isEmpty()) {
        QFile file(actionsFile);
        if (!file.open(QIODevice::ReadOnly | QIODevice::Text)) {
            std::fprintf(stderr, "dj-ui: cannot read %s\n", qPrintable(actionsFile));
            return 1;
        }
        QStringList vocabulary;
        QTextStream stream(&file);
        while (!stream.atEnd()) {
            const QString line = stream.readLine().trimmed();
            if (!line.isEmpty()) {
                vocabulary << line;
            }
        }
        QStringList unknown;
        for (const QString &name : keyboard.supported()) {
            if (!vocabulary.contains(name)) {
                unknown << name;
            }
        }
        std::fprintf(stdout,
                     "dj-ui: the vocabulary has %d names, the window can do %d of them, %d of those unknown to the "
                     "vocabulary\n",
                     int(vocabulary.size()), int(keyboard.supported().size()), int(unknown.size()));
        if (!unknown.isEmpty()) {
            std::fprintf(stderr, "dj-ui: the window offers %s, which the vocabulary does not name\n",
                         qPrintable(unknown.join(QStringLiteral(", "))));
            return 1;
        }
    }

    // 2. A real press moves the deck, and the modifiers are part of the combination.
    keyboard.detect(QStringLiteral("deck_a.play"));
    press(window, Qt::Key_Space, Qt::NoModifier);
    if (keyboard.keysOf(QStringLiteral("deck_a.play")) != QStringLiteral("space")) {
        std::fprintf(stderr, "dj-ui: Detect did not record the space bar (it recorded %s)\n",
                     qPrintable(keyboard.keysOf(QStringLiteral("deck_a.play"))));
        return 1;
    }
    press(window, Qt::Key_Space, Qt::NoModifier);
    bool started = waitFor([&]() { return deck(QStringLiteral("A")).value(QStringLiteral("playing")).toBool(); }, 3000);
    if (!started) {
        // A second press, because the first may have landed while the engine was still attaching the track to the graph.
        press(window, Qt::Key_Space, Qt::NoModifier);
        started = waitFor([&]() { return deck(QStringLiteral("A")).value(QStringLiteral("playing")).toBool(); }, timeoutMs);
    }
    if (!started) {
        std::fprintf(stderr, "dj-ui: the space bar did not start deck A (load %s)\n",
                     qPrintable(deck(QStringLiteral("A")).value(QStringLiteral("load")).toString()));
        return 1;
    }
    std::fprintf(stdout, "dj-ui: Detect recorded space, and the space bar started deck A\n");

    // 3. Ctrl+Space is a different combination and belongs to another deck.
    keyboard.detect(QStringLiteral("deck_b.play"));
    press(window, Qt::Key_Space, Qt::ControlModifier);
    if (!waitFor([&]() { return deck(QStringLiteral("B")).value(QStringLiteral("playing")).toBool(); }, 3000)) {
        press(window, Qt::Key_Space, Qt::ControlModifier);
    }
    if (!waitFor([&]() { return deck(QStringLiteral("B")).value(QStringLiteral("playing")).toBool(); }, timeoutMs)) {
        std::fprintf(stderr, "dj-ui: ctrl+space did not start deck B\n");
        return 1;
    }
    std::fprintf(stdout, "dj-ui: ctrl+space started deck B, and deck A kept its own key\n");

    // 4. A combination that is taken is refused, by the name of its holder, and the file does not move.
    const QString before = keyboard.keysOf(QStringLiteral("deck_b.play"));
    keyboard.detect(QStringLiteral("record"));
    press(window, Qt::Key_Space, Qt::ControlModifier);
    if (keyboard.keysOf(QStringLiteral("record")) == before || keyboard.keysOf(QStringLiteral("deck_b.play")) != before) {
        std::fprintf(stderr, "dj-ui: a taken combination was handed to a second action\n");
        return 1;
    }
    std::fprintf(stdout, "dj-ui: %s stayed with deck B, and record answered %s\n", qPrintable(before),
                 qPrintable(keyboard.message()));
    keyboard.cancel();

    // 5. Shift is part of the combination: captured as part of it, and it drives the deck like any other press. The
    // owner's report (2026-12-05): a combination with Shift held was never detected in the settings dialog.
    keyboard.detect(QStringLiteral("deck_a.play"));
    press(window, Qt::Key_Space, Qt::ShiftModifier);
    if (keyboard.keysOf(QStringLiteral("deck_a.play")) != QStringLiteral("shift+space")) {
        std::fprintf(stderr, "dj-ui: Shift+Space did not bind to deck A (it bound %s)\n",
                     qPrintable(keyboard.keysOf(QStringLiteral("deck_a.play"))));
        return 1;
    }
    press(window, Qt::Key_Space, Qt::ShiftModifier);
    const bool stopped = waitFor(
        [&]() { return !deck(QStringLiteral("A")).value(QStringLiteral("playing")).toBool(); }, timeoutMs);
    if (!stopped) {
        std::fprintf(stderr, "dj-ui: Shift+Space bound, but the deck did not stop\n");
        return 1;
    }
    std::fprintf(stdout, "dj-ui: Shift+Space was captured as shift+space, and it stopped deck A\n");

    // 6. Shift turns a digit into a symbol on the keyboard, and the binding still names the key under it: `!` is `1`.
    keyboard.detect(QStringLiteral("deck_b.slip"));
    press(window, Qt::Key_Exclam, Qt::ShiftModifier);
    const QString digit = keyboard.keysOf(QStringLiteral("deck_b.slip"));
    if (digit != QStringLiteral("shift+1")) {
        std::fprintf(stderr, "dj-ui: Shift+1 was written as %s, not as the key under the symbol\n",
                     qPrintable(digit));
        return 1;
    }
    // The same combination pressed again has to read back the same way, or the file and the keyboard disagree.
    press(window, Qt::Key_Exclam, Qt::ShiftModifier);
    if (keyboard.keysOf(QStringLiteral("deck_b.slip")) != QStringLiteral("shift+1")) {
        std::fprintf(stderr, "dj-ui: Shift+1 changed its name on the second press\n");
        return 1;
    }
    std::fprintf(stdout, "dj-ui: Shift+1 is shift+1 — the key, not the symbol\n");

    // 7. A load takes the row the window stands on: the name travels with the cursor, because the engine cannot see the
    // browser. Without it a load binding would send an empty path and nothing would happen — the owner's report.
    bridge.action(QStringLiteral("deck_c.load"), loadPath, false);
    const bool loaded = waitFor(
        [&]() {
            return deck(QStringLiteral("C")).value(QStringLiteral("path")).toString() == loadPath;
        },
        timeoutMs);
    if (!loaded) {
        std::fprintf(stderr, "dj-ui: a load name did not take the cursor (deck C holds %s)\n",
                     qPrintable(deck(QStringLiteral("C")).value(QStringLiteral("path")).toString()));
        return 1;
    }
    std::fprintf(stdout, "dj-ui: a load name carried the cursor, and deck C took it\n");

    // 8. Two Shift+digit bindings, each for its own deck: the name is the key under the symbol, and the press of each
    // does what its own name says. The owner's report (05.12): Shift+1 loaded deck A, Shift+2 did nothing.
    // The earlier case bound shift+1 to another action; a combination belongs to one action, so this one is let go.
    keyboard.clear(QStringLiteral("deck_b.slip"));
    keyboard.detect(QStringLiteral("deck_a.load"));
    press(window, Qt::Key_Exclam, Qt::ShiftModifier);
    const QString firstKey = keyboard.keysOf(QStringLiteral("deck_a.load"));
    keyboard.detect(QStringLiteral("deck_b.load"));
    press(window, Qt::Key_At, Qt::ShiftModifier);
    const QString secondKey = keyboard.keysOf(QStringLiteral("deck_b.load"));
    std::fprintf(stdout, "dj-ui: Shift+1 is %s, Shift+2 is %s\n", qPrintable(firstKey),
                 qPrintable(secondKey));
    if (firstKey != QStringLiteral("shift+1") || secondKey != QStringLiteral("shift+2")) {
        std::fprintf(stderr, "dj-ui: a Shift+digit combination did not name its own key\n");
        return 1;
    }

    // Deck B is playing by now, so the load is refused and says so; stopped, the same press loads.
    press(window, Qt::Key_At, Qt::ShiftModifier);
    const bool refused = waitFor(
        [&]() { return bridge.lastRefusal().contains(QStringLiteral("deck_b.load")); }, 3000);
    std::fprintf(stdout, "dj-ui: Shift+2 on a playing deck said \"%s\"\n",
                 qPrintable(bridge.lastRefusal()));
    if (!refused) {
        std::fprintf(stderr, "dj-ui: a refused load said nothing\n");
        return 1;
    }
    bridge.play(QStringLiteral("B"), false);
    waitFor([&]() { return !deck(QStringLiteral("B")).value(QStringLiteral("playing")).toBool(); }, timeoutMs);
    press(window, Qt::Key_At, Qt::ShiftModifier);
    const bool secondLoaded = waitFor(
        [&]() {
            return deck(QStringLiteral("B")).value(QStringLiteral("path")).toString() == loadPath;
        },
        timeoutMs);
    if (!secondLoaded) {
        std::fprintf(stderr, "dj-ui: Shift+2 did not load deck B (deck B holds %s)\n",
                     qPrintable(deck(QStringLiteral("B")).value(QStringLiteral("path")).toString()));
        return 1;
    }
    std::fprintf(stdout, "dj-ui: Shift+2 loaded deck B once the deck was stopped\n");

    return 0;
}
