// A key combination, and only that: no Qt key sequences, because their text follows the system language and a
// keyboard file has to read the same on every machine.
#pragma once

#include <QKeyEvent>
#include <QString>

struct KeyboardShortcut
{
    Qt::KeyboardModifiers modifiers = Qt::NoModifier;
    int key = 0;

    bool valid() const { return key != 0; }
    QString toString() const;
    static KeyboardShortcut fromString(const QString &text);
    static KeyboardShortcut fromEvent(const QKeyEvent *event);
};
