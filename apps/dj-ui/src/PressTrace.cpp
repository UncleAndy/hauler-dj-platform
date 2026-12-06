// Trace of the mouse, for the owner's report that presses answer «from the sixth try» (06.12).
//
// Every press and release is printed with the chain of items under the point — from the window's content item down to
// the deepest child that contains it — and with the item the scene would grab. A press that lands on a transparent
// overlay is invisible in any other log, and a press that lands on the button is a different fault altogether; this
// line tells them apart instead of leaving it to opinion.
//
// Switched on by the environment: HAULER_TRACE_PRESSES=1. Off by default, because a window that prints on every mouse
// move is a window that is slower than the one the DJ is judging.

#include "PressTrace.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QMouseEvent>
#include <QTimer>
#include <QQuickItem>
#include <QQuickWindow>

#include <cstdio>
#include <functional>

namespace {

QString describe(QQuickItem *item)
{
    QString text = QString::fromLatin1(item->metaObject()->className());
    if (!item->objectName().isEmpty()) {
        text += QLatin1Char('#') + item->objectName();
    }
    if (!item->isEnabled()) {
        text += QStringLiteral("(disabled)");
    }
    if (!item->isVisible()) {
        text += QStringLiteral("(hidden)");
    }
    const QVariant accepted = item->property("acceptedButtons");
    if (accepted.isValid()) {
        text += QStringLiteral("{buttons=%1}").arg(accepted.toInt());
    }
    const QVariant hovered = item->property("hovered");
    if (hovered.isValid() && hovered.toBool()) {
        text += QStringLiteral("{hovered}");
    }
    const QVariant down = item->property("down");
    if (down.isValid() && down.toBool()) {
        text += QStringLiteral("{down}");
    }
    return text;
}

/// A name for the events that can take a press away. Qt has no public name for its own types, and the number alone
/// sends the reader to a header file.
QString eventName(QEvent::Type type)
{
    switch (type) {
    case QEvent::TouchBegin: return QStringLiteral("TouchBegin");
    case QEvent::TouchUpdate: return QStringLiteral("TouchUpdate");
    case QEvent::TouchEnd: return QStringLiteral("TouchEnd");
    case QEvent::TouchCancel: return QStringLiteral("TouchCancel");
    case QEvent::Leave: return QStringLiteral("Leave");
    case QEvent::HoverLeave: return QStringLiteral("HoverLeave");
    case QEvent::Enter: return QStringLiteral("Enter");
    case QEvent::HoverEnter: return QStringLiteral("HoverEnter");
    case QEvent::FocusIn: return QStringLiteral("FocusIn");
    case QEvent::FocusOut: return QStringLiteral("FocusOut");
    case QEvent::WindowActivate: return QStringLiteral("WindowActivate");
    case QEvent::WindowDeactivate: return QStringLiteral("WindowDeactivate");
    case QEvent::UngrabMouse: return QStringLiteral("UngrabMouse");
    case QEvent::GrabMouse: return QStringLiteral("GrabMouse");
    case QEvent::LayoutRequest: return QStringLiteral("LayoutRequest");
    case QEvent::Timer: return QStringLiteral("Timer");
    case QEvent::ShortcutOverride: return QStringLiteral("ShortcutOverride");
    case QEvent::ApplicationDeactivate: return QStringLiteral("ApplicationDeactivate");
    case QEvent::Wheel: return QStringLiteral("Wheel");
    default: return QStringLiteral("type");
    }
}

/// The chain of items under a scene point: the deepest visible child wins, the way the scene hit-tests it.
QStringList chainAt(QQuickWindow *window, const QPointF &scene)
{
    QStringList chain;
    QQuickItem *item = window->contentItem();
    for (int depth = 0; depth < 12 && item != nullptr; ++depth) {
        QQuickItem *next = nullptr;
        const QList<QQuickItem *> children = item->childItems();
        for (auto it = children.crbegin(); it != children.crend(); ++it) {
            QQuickItem *child = *it;
            if (child == nullptr || !child->isVisible()) {
                continue;
            }
            const QPointF local = child->mapFromScene(scene);
            if (child->contains(local)) {
                next = child;
                break;
            }
        }
        if (next == nullptr) {
            break;
        }
        chain.append(describe(next));
        item = next;
    }
    return chain;
}

class PressTrace : public QObject
{
public:
    PressTrace(QQuickWindow *window, bool moves, std::function<void(const QString &)> sink)
        : QObject(window)
        , m_window(window)
        , m_moves(moves)
        , m_sink(std::move(sink))
    {
    }

    /// One line, through the shell's own log: stderr is not where a person looks, and the file is where the report
    /// is read from (owner's report, 06.12: the trace was printed into the terminal and read from the log file).
    void say(const QString &line) const
    {
        if (m_sink) {
            m_sink(line);
        } else {
            std::fprintf(stderr, "%s\n", qPrintable(line));
        }
    }

protected:
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        const QEvent::Type type = event->type();
        // Everything the window is handed in the few hundred milliseconds after a press: the press is cancelled by an
        // event we have not looked at yet — a touch that turns into a mouse, a focus change, a layout request — and the
        // only way to stop guessing is to name them all.
        if (m_pressClock.isValid() && m_pressClock.elapsed() < 400) {
            switch (type) {
            case QEvent::Paint:
            case QEvent::UpdateRequest:
            case QEvent::MetaCall:
            case QEvent::MouseMove:
                break;
            case QEvent::MouseButtonPress:
            case QEvent::MouseButtonRelease:
            case QEvent::MouseButtonDblClick:
                break; // уже печатаются ниже
            default:
                say(QStringLiteral("press-trace: after the press the window got %1 (%2)")
                        .arg(eventName(type))
                        .arg(static_cast<int>(type)));
                break;
            }
        }
        if (type == QEvent::UngrabMouse || type == QEvent::Leave || type == QEvent::HoverLeave) {
            say(QStringLiteral("press-trace: %1 — grabber now [%2]")
                    .arg(type == QEvent::UngrabMouse ? QStringLiteral("ungrab")
                         : (type == QEvent::Leave ? QStringLiteral("pointer left the window")
                                                  : QStringLiteral("hover left")),
                         m_window->mouseGrabberItem() == nullptr
                             ? QStringLiteral("none")
                             : describe(m_window->mouseGrabberItem())));
            return QObject::eventFilter(watched, event);
        }
        if (type == QEvent::MouseMove && !m_moves) {
            // A press is cancelled without any ungrab event when the pointer moves off the button: that is Qt Quick
            // Controls' own rule. So the move that follows a press is the interesting one, and it is printed with the
            // distance from where the press landed.
            if (m_pressClock.isValid() && m_pressClock.elapsed() < 400) {
                auto *move = static_cast<QMouseEvent *>(event);
                const QPointF now = move->position();
                say(QStringLiteral("press-trace: move to (%1, %2), %3 px from the press")
                        .arg(now.x(), 0, 'f', 1)
                        .arg(now.y(), 0, 'f', 1)
                        .arg(QLineF(m_pressAt, now).length(), 0, 'f', 1));
            }
            return QObject::eventFilter(watched, event);
        }
        if (type == QEvent::MouseMove) {
            // Only a change of grabber is interesting: a drag that quietly takes the press away shows up here as a
            // new grabber between the press and the release, and that is the whole diagnosis.
            QQuickItem *now = m_window->mouseGrabberItem();
            if (now != m_lastGrabber) {
                say(QStringLiteral("press-trace: grabber changed to [%1]")
                        .arg(now == nullptr ? QStringLiteral("none") : describe(now)));
                m_lastGrabber = now;
            }
            return QObject::eventFilter(watched, event);
        }
        if (type != QEvent::MouseButtonPress && type != QEvent::MouseButtonRelease
            && type != QEvent::MouseButtonDblClick) {
            return QObject::eventFilter(watched, event);
        }
        auto *mouse = static_cast<QMouseEvent *>(event);
        const QPointF scene = mouse->position();
        const QStringList chain = chainAt(m_window, scene);
        QQuickItem *grabber = m_window->mouseGrabberItem();
        m_lastGrabber = grabber;
        if (m_probeArmed) {
            // The first event after a press: by now the scene has delivered the press and something may have taken the
            // mouse. A timer was tried first and never fired in a check that ends in milliseconds; the next event is
            // always there, and it answers the same question.
            m_probeArmed = false;
            QQuickItem *now = m_window->mouseGrabberItem();
            say(QStringLiteral("press-trace: after the press the grabber is [%1]")
                    .arg(now == nullptr ? QStringLiteral("none") : describe(now)));
        }
        if (type == QEvent::MouseButtonPress) {
            // The grabber at press time is always «none»: the press is delivered before any item grabs. What matters is
            // who holds it once delivery is over.
            m_probeArmed = true;
            m_pressAt = mouse->position();
            m_pressClock.start();
        }
        say(QStringLiteral("press-trace: %1 at (%2, %3) button %4 over [%5] grabber [%6]")
                .arg(type == QEvent::MouseButtonPress
                         ? QStringLiteral("press")
                         : (type == QEvent::MouseButtonRelease ? QStringLiteral("release")
                                                               : QStringLiteral("double")))
                .arg(scene.x(), 0, 'f', 0)
                .arg(scene.y(), 0, 'f', 0)
                .arg(static_cast<int>(mouse->button()))
                .arg(chain.isEmpty() ? QStringLiteral("nothing") : chain.join(QStringLiteral(" > ")))
                .arg(grabber == nullptr ? QStringLiteral("none") : describe(grabber)));
        return QObject::eventFilter(watched, event);
    }

private:
    QQuickWindow *m_window = nullptr;
    QQuickItem *m_lastGrabber = nullptr;
    bool m_moves = false;
    bool m_probeArmed = false;
    QPointF m_pressAt;
    QElapsedTimer m_pressClock;
    std::function<void(const QString &)> m_sink;
};

} // namespace

void installPressTrace(QQuickWindow *window, std::function<void(const QString &)> sink)
{
    static bool installed = false;
    if (installed || window == nullptr) {
        return;
    }
    // On by default for presses, releases and grabs: a press that is taken away is exactly the fault a person cannot
    // describe, and asking them to set a variable first has already cost two rounds of guesswork (owner's report,
    // 06.12). Mouse moves are the noisy ones and stay behind HAULER_TRACE_PRESSES=1.
    // An ungrab that never reaches the window still reaches the item: the scene sends `QEvent::UngrabMouse` straight to
    // it. Watching the application's events names the receiver, and that is the item whose press was taken away.
    class UngrabWatch : public QObject
    {
    public:
        explicit UngrabWatch(std::function<void(const QString &)> sink)
            : m_sink(std::move(sink))
        {
        }

    protected:
        bool eventFilter(QObject *watched, QEvent *event) override
        {
            if (event->type() == QEvent::UngrabMouse && watched != nullptr && m_sink) {
                m_sink(QStringLiteral("press-trace: ungrab delivered to [%1#%2]")
                           .arg(QString::fromLatin1(watched->metaObject()->className()), watched->objectName()));
            }
            return QObject::eventFilter(watched, event);
        }

    private:
        std::function<void(const QString &)> m_sink;
    };

    const auto ungrabSink = sink;
    if (ungrabSink) {
        qApp->installEventFilter(new UngrabWatch(ungrabSink));
    }

    window->installEventFilter(
        new PressTrace(window, !qEnvironmentVariableIsEmpty("HAULER_TRACE_PRESSES"), std::move(sink)));
    // Activation is the other way a press dies without a thief: a window that becomes active on the first click
    // cancels the press it just received, and the second click works. That is worth a line of its own.
    const auto copy = sink;
    QObject::connect(window, &QWindow::activeChanged, window, [window, copy]() {
        if (copy) {
            copy(QStringLiteral("press-trace: the window is now %1, grabber [%2]")
                     .arg(window->isActive() ? QStringLiteral("active") : QStringLiteral("inactive"),
                          window->mouseGrabberItem() == nullptr
                              ? QStringLiteral("none")
                              : describe(window->mouseGrabberItem())));
        }
    });
    installed = true;
    if (sink) {
        sink(QStringLiteral("press-trace: watching presses%1")
                 .arg(qEnvironmentVariableIsEmpty("HAULER_TRACE_PRESSES") ? QString()
                                                                          : QStringLiteral(" and moves")));
    }
}
