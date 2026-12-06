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

#include <QMouseEvent>
#include <QQuickItem>
#include <QQuickWindow>

#include <cstdio>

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
    explicit PressTrace(QQuickWindow *window, bool moves)
        : QObject(window)
        , m_window(window)
        , m_moves(moves)
    {
    }

protected:
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        const QEvent::Type type = event->type();
        if (type == QEvent::UngrabMouse || type == QEvent::Leave || type == QEvent::HoverLeave) {
            std::fprintf(stderr, "press-trace: %s — grabber now [%s]\n",
                         type == QEvent::UngrabMouse ? "ungrab"
                         : (type == QEvent::Leave ? "pointer left the window" : "hover left"),
                         m_window->mouseGrabberItem() == nullptr
                             ? "none"
                             : qPrintable(describe(m_window->mouseGrabberItem())));
            return QObject::eventFilter(watched, event);
        }
        if (type == QEvent::MouseMove && !m_moves) {
            return QObject::eventFilter(watched, event);
        }
        if (type == QEvent::MouseMove) {
            // Only a change of grabber is interesting: a drag that quietly takes the press away shows up here as a
            // new grabber between the press and the release, and that is the whole diagnosis.
            QQuickItem *now = m_window->mouseGrabberItem();
            if (now != m_lastGrabber) {
                std::fprintf(stderr, "press-trace: grabber changed to [%s]\n",
                             now == nullptr ? "none" : qPrintable(describe(now)));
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
        std::fprintf(stderr,
                     "press-trace: %s at (%.0f, %.0f) button %d over [%s] grabber [%s]\n",
                     type == QEvent::MouseButtonPress ? "press"
                     : (type == QEvent::MouseButtonRelease ? "release" : "double"),
                     scene.x(), scene.y(), static_cast<int>(mouse->button()),
                     qPrintable(chain.isEmpty() ? QStringLiteral("nothing")
                                                : chain.join(QStringLiteral(" > "))),
                     grabber == nullptr ? "none" : qPrintable(describe(grabber)));
        return QObject::eventFilter(watched, event);
    }

private:
    QQuickWindow *m_window = nullptr;
    QQuickItem *m_lastGrabber = nullptr;
    bool m_moves = false;
};

} // namespace

void installPressTrace(QQuickWindow *window)
{
    static bool installed = false;
    if (installed || window == nullptr) {
        return;
    }
    // On by default for presses, releases and grabs: a press that is taken away is exactly the fault a person cannot
    // describe, and asking them to set a variable first has already cost two rounds of guesswork (owner's report,
    // 06.12). Mouse moves are the noisy ones and stay behind HAULER_TRACE_PRESSES=1.
    window->installEventFilter(new PressTrace(window, !qEnvironmentVariableIsEmpty("HAULER_TRACE_PRESSES")));
    // Activation is the other way a press dies without a thief: a window that becomes active on the first click
    // cancels the press it just received, and the second click works. That is worth a line of its own.
    QObject::connect(window, &QQuickWindow::activeChanged, window, [window]() {
        std::fprintf(stderr, "press-trace: the window is now %s, grabber [%s]\n",
                     window->isActive() ? "active" : "inactive",
                     window->mouseGrabberItem() == nullptr
                         ? "none"
                         : qPrintable(describe(window->mouseGrabberItem())));
    });
    installed = true;
    std::fprintf(stderr, "press-trace: watching presses%s\n",
                 qEnvironmentVariableIsEmpty("HAULER_TRACE_PRESSES") ? "" : " and moves");
}
