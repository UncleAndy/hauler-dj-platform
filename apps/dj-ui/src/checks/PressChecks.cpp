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
#include <QHoverEvent>
#include <QImage>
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

    // 4. The highlight on hover: a light but visible change of the face, measured on pixels rather than promised.
    {
        const QPointF centre = button->mapToScene(QPointF(button->width() / 2.0, button->height() / 2.0));
        const QImage before = window->grabWindow();
        // Hover is not a press: the scene learns it from a hover event, and a bare mouse move is only read as one by
        // the platform. Both are sent, so the check measures the highlight and not the event plumbing.
        QHoverEvent enter(QEvent::HoverEnter, centre, window->mapToGlobal(centre.toPoint()), QPointF(-1, -1));
        QCoreApplication::sendEvent(window, &enter);
        QHoverEvent moved(QEvent::HoverMove, centre, window->mapToGlobal(centre.toPoint()), QPointF(-1, -1));
        QCoreApplication::sendEvent(window, &moved);
        QMouseEvent move(QEvent::MouseMove, centre, window->mapToGlobal(centre.toPoint()), Qt::NoButton, Qt::NoButton,
                         Qt::NoModifier);
        QCoreApplication::sendEvent(window, &move);
        QCoreApplication::processEvents(QEventLoop::AllEvents, 60);
        const bool hovered = button->property("hovered").toBool();
        const QImage after = window->grabWindow();
        if (before.isNull() || after.isNull() || before.size() != after.size()) {
            std::printf("press: the window could not be photographed, so the highlight is not measured\n");
        } else {
            const QRectF sceneRect(button->mapToScene(QPointF(0.0, 0.0)), button->size());
            int changed = 0;
            int strongest = 0;
            for (int y = qMax(0, int(sceneRect.top())); y < qMin(after.height(), int(sceneRect.bottom())); ++y) {
                for (int x = qMax(0, int(sceneRect.left())); x < qMin(after.width(), int(sceneRect.right())); ++x) {
                    const QColor was = before.pixelColor(x, y);
                    const QColor is = after.pixelColor(x, y);
                    const int delta = qAbs(was.red() - is.red()) + qAbs(was.green() - is.green())
                                    + qAbs(was.blue() - is.blue());
                    if (delta > 6) {
                        ++changed;
                    }
                    strongest = qMax(strongest, delta);
                }
            }
            std::printf("press: hovering the button changed %d pixels (strongest channel sum %d, hovered %s) — %s\n",
                        changed, strongest, hovered ? "yes" : "no",
                        changed > 0 && strongest >= 12 ? "the highlight is visible" : "no highlight seen");
            if (!hovered) {
                // The offscreen platform never gives a window the pointer, so a button here is never hovered: the
                // highlight cannot be measured in this environment and this line must not pretend otherwise. On a
                // display the same check measures it, and a hover that stops painting turns this line red.
                std::printf("press: this window is not hovered at all — the highlight is only measurable on a display\n");
            } else if (changed == 0 || strongest < 12) {
                std::printf("press: the button is hovered but its face did not change — the highlight is broken\n");
                ++failures;
            }
        }
    }

    // 5. The target against the picture: every button of the shell whose face is smaller or larger than the item the
    // hand hits is a button that lies about where it can be pressed.
    {
        int buttons = 0;
        int mismatched = 0;
        int small = 0;
        for (QObject *object : window->findChildren<QObject *>()) {
            if (!object->inherits("QQuickAbstractButton")) {
                continue;
            }
            auto *item = qobject_cast<QQuickItem *>(object);
            if (item == nullptr || !item->isVisible() || item->width() < 1.0) {
                continue;
            }
            ++buttons;
            if (item->height() < 24.0) {
                ++small;
            }
            const QVariant backgroundValue = object->property("background");
            auto *face = qobject_cast<QQuickItem *>(backgroundValue.value<QObject *>());
            if (face == nullptr) {
                continue;
            }
            if (qAbs(face->width() - item->width()) > 2.0 || qAbs(face->height() - item->height()) > 2.0) {
                ++mismatched;
                if (mismatched <= 5) {
                    std::printf("press: %s is %.0f x %.0f but its face is %.0f x %.0f\n",
                                qPrintable(object->objectName().isEmpty() ? QStringLiteral("(unnamed)")
                                                                         : object->objectName()),
                                item->width(), item->height(), face->width(), face->height());
                }
            }
        }
        std::printf("press: %d buttons on screen, %d with a face that does not match the target, %d shorter than "
                    "24 px\n", buttons, mismatched, small);
        if (mismatched > 0) {
            ++failures;
        }
    }

    // 6. What a sloppy hand does: press on the button, wander a few pixels, release. Qt Quick Controls cancels the
    // press the moment the pointer leaves the item, so this measures the size of the target the hand must not leave —
    // and it is the case the owner's clicks fall into (owner's report, 06.12: a press taken away with no ungrab).
    {
        if (visibleOf(panel)) {
            panel->setProperty("visible", false);
            QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
        }
        const QPointF centre = button->mapToScene(QPointF(button->width() / 2.0, button->height() / 2.0));
        QMouseEvent press(QEvent::MouseButtonPress, centre, window->mapToGlobal(centre.toPoint()), Qt::LeftButton,
                          Qt::LeftButton, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &press);
        // Six pixels sideways: inside a 34 px button, outside a 27 px one.
        const QPointF wandered = centre + QPointF(6.0, 0.0);
        QMouseEvent move(QEvent::MouseMove, wandered, window->mapToGlobal(wandered.toPoint()), Qt::NoButton,
                         Qt::LeftButton, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &move);
        QMouseEvent release(QEvent::MouseButtonRelease, wandered, window->mapToGlobal(wandered.toPoint()),
                            Qt::LeftButton, Qt::NoButton, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &release);
        QCoreApplication::processEvents(QEventLoop::AllEvents, 60);
        std::printf("press: a press that wandered 6 px %s\n",
                    visibleOf(panel) ? "still opened the block" : "was cancelled — the target is that tight");
        if (visibleOf(panel)) {
            panel->setProperty("visible", false);
        }
    }

    std::printf("PRESS=%d\n", failures == 0 ? 0 : 1);
    return failures == 0 ? 0 : 1;
}

} // namespace checks
