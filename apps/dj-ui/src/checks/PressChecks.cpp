// Press check: does a press of a real button reach the button, and how long does the window take to show it?
//
// The owner's report (06.12): buttons answer «vaguely» — not only the new FX one, also a load into a deck. «Vague»
// can be two different faults, and they have different cures: a target that is smaller than it looks (a press near
// the edge lands on nothing), or a window that shows its answer late (the press is taken, but the face changes after
// a wait). This check measures both, with real mouse events at real coordinates, and prints numbers instead of an
// opinion.
//
// The FX button and its block are used because they need no engine to answer: the popup's visibility is the window's
// own state, so the measurement is about the window and nothing else.

#include "Checks.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QQuickItem>
#include <QMouseEvent>
#include <QQuickWindow>

#include <cstdio>
#include <functional>
#include <thread>

namespace checks {

namespace {

QQuickItem *item(QQuickWindow *window, const QString &name)
{
    // The controls of Qt Quick Controls are found as plain objects and then measured as items: looking for
    // `QQuickItem *` directly misses them in some builds, and a check that reports "no button" about a button that is
    // on the screen is worse than no check.
    QObject *found = window->findChild<QObject *>(name);
    if (found == nullptr) {
        // The controls of a panel hang under the panel's own content item, and a search from the window does not
        // always walk there: the other checks look inside the panel for the same reason.
        if (QObject *panel = window->findChild<QObject *>(QStringLiteral("mixer"))) {
            found = panel->findChild<QObject *>(name);
        }
    }
    return qobject_cast<QQuickItem *>(found);
}

/// A popup is not an item: it is a plain object with a `visible` property, and asking it for a width the way one
/// asks an item produced a check that reported «no block» about a block that was on the screen.
bool visibleOf(QObject *object)
{
    return object != nullptr && object->property("visible").toBool();
}

/// Wait until `ready`, processing events as a window would, and say how long it took. `-1` means it never became true.
qint64 waitFor(const std::function<bool()> &ready, int budgetMs)
{
    QElapsedTimer timer;
    timer.start();
    while (timer.elapsed() < budgetMs) {
        QCoreApplication::processEvents(QEventLoop::AllEvents, 5);
        if (ready()) {
            return timer.elapsed();
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(2));
    }
    return -1;
}

/// A press at a scene point, the way the window's own checks do it: the event carries the scene position and the
/// global one, and goes to the window — the scene then hit-tests it exactly as it does for a hand.
///
/// QTest's helpers were tried first and never opened the block: they post an event without an active window, and a
/// check that presses into the void reports the button as dead.
void pressAt(QQuickWindow *window, const QPointF &scene)
{
    for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
        QMouseEvent event(type, scene, window->mapToGlobal(scene.toPoint()), Qt::LeftButton, Qt::LeftButton,
                          Qt::NoModifier);
        QCoreApplication::sendEvent(window, &event);
    }
}

/// A press in the middle of the item, as a hand would put it.
qint64 pressCentre(QQuickWindow *window, QQuickItem *target, const std::function<bool()> &became)
{
    pressAt(window, target->mapToScene(QPointF(target->width() / 2.0, target->height() / 2.0)));
    return waitFor(became, 2000);
}

} // namespace

int runPressCheck(QQmlApplicationEngine &engine, BridgeClient *bridge, QCommandLineParser &parser,
                  const QCommandLineOption &connectOption)
{
    Q_UNUSED(bridge);
    Q_UNUSED(parser);
    Q_UNUSED(connectOption);

    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().first());
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: the root object is not a window\n");
        return 1;
    }
    // The window has to be up before anything can be measured: the first frame lays the buttons out.
    window->show();
    QCoreApplication::processEvents(QEventLoop::AllEvents, 50);

    QQuickItem *button = item(window, QStringLiteral("fxUnitsButton"));
    QObject *panel = window->findChild<QObject *>(QStringLiteral("fxUnitsPanel"));
    if (panel == nullptr) {
        if (QObject *mixer = window->findChild<QObject *>(QStringLiteral("mixer"))) {
            panel = mixer->findChild<QObject *>(QStringLiteral("fxUnitsPanel"));
        }
    }
    if (button == nullptr || panel == nullptr) {
        // Say what the window does have: a check that only says "no" leaves the next reader guessing whether the
        // button is missing or the search is wrong.
        QObject *mixer = window->findChild<QObject *>(QStringLiteral("mixer"));
        if (mixer != nullptr) {
            QStringList named;
            for (QObject *child : mixer->findChildren<QObject *>()) {
                const QString name = child->objectName();
                if (!name.isEmpty()) {
                    named.append(name);
                }
            }
            std::fprintf(stderr, "dj-ui: the mixer holds %d named objects: %s\n", static_cast<int>(named.size()),
                         qPrintable(named.mid(0, 24).join(QStringLiteral(", "))));
        }
        std::fprintf(stderr, "dj-ui: no FX button or block in this window (mixer %s, %s items, window %.0f x %.0f)\n",
                     mixer == nullptr ? "missing" : "present",
                     qPrintable(QString::number(window->findChildren<QObject *>().size())),
                     static_cast<double>(window->width()), static_cast<double>(window->height()));
        return 1;
    }
    std::printf("press: the FX button is %.0f x %.0f px, the block is %s\n", button->width(),
                button->height(), visibleOf(panel) ? "open" : "shut");

    int failures = 0;

    // 1. Five presses in the middle. What is measured is the window's own answer, so a slow number here is the
    // window's slowness, not the engine's.
    QList<qint64> openMs;
    for (int round = 0; round < 5; ++round) {
        // Put the block away between rounds. Closing is not what this check measures, and it cannot press the way a
        // hand does while the popup holds the grab: an offscreen window is never the active window, so the popup
        // never has the focus Escape needs. What is measured below is the opening, which needs no focus.
        if (visibleOf(panel)) {
            panel->setProperty("visible", false);
            QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
        }
        const qint64 opened = pressCentre(window, button, [&] { return visibleOf(panel); });
        if (opened < 0) {
            std::fprintf(stderr, "dj-ui: the block did not open on press %d\n", round + 1);
            ++failures;
            break;
        }
        openMs.append(opened);
    }
    if (!openMs.isEmpty()) {
        QList<qint64> sorted = openMs;
        std::sort(sorted.begin(), sorted.end());
        std::printf("press: the block opened in %lld ms (fastest %lld, slowest %lld, median %lld, %d of 5)\n",
                    static_cast<long long>(sorted.at(sorted.size() / 2)), static_cast<long long>(sorted.first()),
                    static_cast<long long>(sorted.last()),
                    static_cast<long long>(sorted.at(sorted.size() / 2)), static_cast<int>(openMs.size()));
        if (sorted.at(sorted.size() / 2) > 120) {
            std::printf("press: a press takes longer than two frames to show — the window, not the engine, is the "
                        "wait\n");
            ++failures;
        }
    }

    // 2. The target as it is in the file: a press two pixels inside the corner. A button that only answers in its
    // middle is a button the hand has to aim at, and that is what «vague» feels like.
    pressAt(window, button->mapToScene(QPointF(button->width() - 2.0, button->height() - 2.0)));
    const qint64 edge = waitFor([&] { return visibleOf(panel); }, 1000);
    std::printf("press: a press 2 px inside the corner %s\n",
                edge >= 0 ? "opened the block" : "landed on nothing");
    if (edge < 0) {
        ++failures;
    }
    if (visibleOf(panel)) {
        panel->setProperty("visible", false);
    }

    // 3. A press outside the button must not open it: a target that answers everywhere is as vague as one that
    // answers nowhere.
    pressAt(window, button->mapToScene(QPointF(-20.0, -20.0)));
    QCoreApplication::processEvents(QEventLoop::AllEvents, 100);
    std::printf("press: a press 20 px outside the button %s\n",
                visibleOf(panel) ? "opened the block — the target is too wide" : "did nothing, as it should");
    if (visibleOf(panel)) {
        ++failures;
    }

    std::printf("PRESS=%d\n", failures == 0 ? 0 : 1);
    return failures == 0 ? 0 : 1;
}

} // namespace checks
