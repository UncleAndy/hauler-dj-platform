#include "KeyboardShortcut.h"

#include <QHash>

namespace {

// The names a person types in the file: lower case, no punctuation, and the same on every platform.
const QHash<int, QString> &keyNames()
{
    static const QHash<int, QString> names{
        {Qt::Key_Space, QStringLiteral("space")},      {Qt::Key_Return, QStringLiteral("return")},
        {Qt::Key_Enter, QStringLiteral("enter")},      {Qt::Key_Escape, QStringLiteral("escape")},
        {Qt::Key_Tab, QStringLiteral("tab")},          {Qt::Key_Backspace, QStringLiteral("backspace")},
        {Qt::Key_Delete, QStringLiteral("delete")},    {Qt::Key_Insert, QStringLiteral("insert")},
        {Qt::Key_Home, QStringLiteral("home")},        {Qt::Key_End, QStringLiteral("end")},
        {Qt::Key_PageUp, QStringLiteral("pageup")},    {Qt::Key_PageDown, QStringLiteral("pagedown")},
        {Qt::Key_Left, QStringLiteral("left")},        {Qt::Key_Right, QStringLiteral("right")},
        {Qt::Key_Up, QStringLiteral("up")},            {Qt::Key_Down, QStringLiteral("down")},
        {Qt::Key_Plus, QStringLiteral("+")},           {Qt::Key_Minus, QStringLiteral("-")},
        {Qt::Key_Comma, QStringLiteral(",")},          {Qt::Key_Period, QStringLiteral(".")},
        {Qt::Key_Slash, QStringLiteral("/")},          {Qt::Key_Backslash, QStringLiteral("\\") },
        {Qt::Key_BracketLeft, QStringLiteral("[")},    {Qt::Key_BracketRight, QStringLiteral("]")},
        {Qt::Key_Semicolon, QStringLiteral(";")},      {Qt::Key_Apostrophe, QStringLiteral("'")},
        {Qt::Key_Equal, QStringLiteral("=")},
    };
    return names;
}

QString keyNameOf(int key)
{
    const auto &names = keyNames();
    if (names.contains(key)) {
        return names.value(key);
    }
    if (key >= Qt::Key_F1 && key <= Qt::Key_F35) {
        return QStringLiteral("f%1").arg(key - Qt::Key_F1 + 1);
    }
    if (key >= Qt::Key_0 && key <= Qt::Key_9) {
        return QString(QChar(QLatin1Char('0' + (key - Qt::Key_0))));
    }
    if (key >= Qt::Key_A && key <= Qt::Key_Z) {
        return QString(QChar(QLatin1Char('a' + (key - Qt::Key_A))));
    }
    return {};
}

// With Shift held the platform reports the symbol the key now prints, not the key the DJ pressed: `!` instead of `1`,
// `_` instead of `-`. A binding has to name the key, not the symbol, or the same combination would read differently on
// the next press — and a symbol with no name of its own would be written to the file as an empty pair of quotes.
int baseKeyOfShiftedSymbol(int key)
{
    switch (key) {
    case Qt::Key_Exclam:
        return Qt::Key_1;
    case Qt::Key_At:
        return Qt::Key_2;
    case Qt::Key_NumberSign:
        return Qt::Key_3;
    case Qt::Key_Dollar:
        return Qt::Key_4;
    case Qt::Key_Percent:
        return Qt::Key_5;
    case Qt::Key_AsciiCircum:
        return Qt::Key_6;
    case Qt::Key_Ampersand:
        return Qt::Key_7;
    case Qt::Key_Asterisk:
        return Qt::Key_8;
    case Qt::Key_ParenLeft:
        return Qt::Key_9;
    case Qt::Key_ParenRight:
        return Qt::Key_0;
    case Qt::Key_Underscore:
        return Qt::Key_Minus;
    case Qt::Key_Plus:
        return Qt::Key_Equal;
    case Qt::Key_Colon:
        return Qt::Key_Semicolon;
    case Qt::Key_Question:
        return Qt::Key_Slash;
    case Qt::Key_QuoteDbl:
        return Qt::Key_Apostrophe;
    case Qt::Key_BraceLeft:
        return Qt::Key_BracketLeft;
    case Qt::Key_BraceRight:
        return Qt::Key_BracketRight;
    case Qt::Key_Less:
        return Qt::Key_Comma;
    case Qt::Key_Greater:
        return Qt::Key_Period;
    case Qt::Key_Bar:
        return Qt::Key_Backslash;
    default:
        return 0;
    }
}

int keyForName(const QString &name)
{
    const auto &names = keyNames();
    for (auto it = names.cbegin(); it != names.cend(); ++it) {
        if (it.value() == name) {
            return it.key();
        }
    }
    if (name.size() == 1) {
        const QChar letter = name.at(0);
        if (letter.isLetter()) {
            return Qt::Key_A + (letter.toLower().unicode() - 'a');
        }
        if (letter.isDigit()) {
            return Qt::Key_0 + (letter.unicode() - '0');
        }
    }
    if (name.startsWith(QLatin1Char('f'))) {
        bool ok = false;
        const int number = name.mid(1).toInt(&ok);
        if (ok && number >= 1 && number <= 35) {
            return Qt::Key_F1 + number - 1;
        }
    }
    return 0;
}

} // namespace

QString KeyboardShortcut::toString() const
{
    const QString name = keyNameOf(key);
    if (name.isEmpty()) {
        return {};
    }
    QStringList parts;
    if (modifiers & Qt::ControlModifier) {
        parts << QStringLiteral("ctrl");
    }
    if (modifiers & Qt::ShiftModifier) {
        parts << QStringLiteral("shift");
    }
    if (modifiers & Qt::AltModifier) {
        parts << QStringLiteral("alt");
    }
    if (modifiers & Qt::MetaModifier) {
        parts << QStringLiteral("meta");
    }
    parts << name;
    return parts.join(QLatin1Char('+'));
}

KeyboardShortcut KeyboardShortcut::fromString(const QString &text)
{
    KeyboardShortcut shortcut;
    const QStringList parts = text.trimmed().toLower().split(QLatin1Char('+'), Qt::SkipEmptyParts);
    for (const QString &part : parts) {
        const QString word = part.trimmed();
        if (word.isEmpty()) {
            continue;
        }
        if (word == QStringLiteral("ctrl") || word == QStringLiteral("control")) {
            shortcut.modifiers |= Qt::ControlModifier;
            continue;
        }
        if (word == QStringLiteral("shift")) {
            shortcut.modifiers |= Qt::ShiftModifier;
            continue;
        }
        if (word == QStringLiteral("alt")) {
            shortcut.modifiers |= Qt::AltModifier;
            continue;
        }
        if (word == QStringLiteral("meta") || word == QStringLiteral("super") || word == QStringLiteral("win")) {
            shortcut.modifiers |= Qt::MetaModifier;
            continue;
        }
        const int key = keyForName(word);
        if (key == 0 || shortcut.key != 0) {
            return {};
        }
        shortcut.key = key;
    }
    return shortcut;
}

KeyboardShortcut KeyboardShortcut::fromEvent(const QKeyEvent *event)
{
    KeyboardShortcut shortcut;
    if (event == nullptr) {
        return shortcut;
    }
    // A modifier on its own is not a binding: the DJ holds Ctrl before pressing the key that counts.
    switch (event->key()) {
    case Qt::Key_Control:
    case Qt::Key_Shift:
    case Qt::Key_Alt:
    case Qt::Key_Meta:
    case Qt::Key_AltGr:
        return shortcut;
    default:
        break;
    }
    shortcut.key = event->key();
    // The symbol Shift produces goes back to the key under it, so a combination names the same key on every press.
    if (keyNameOf(shortcut.key).isEmpty()) {
        shortcut.key = baseKeyOfShiftedSymbol(shortcut.key);
    }
    // AltGr arrives as Ctrl+Alt on the layouts that have it, and a combination the DJ cannot type twice is not a
    // binding: the check refuses it by name rather than inventing a meaning for it.
    if (event->modifiers() & Qt::GroupSwitchModifier) {
        return {};
    }
    shortcut.modifiers = event->modifiers() & (Qt::ControlModifier | Qt::ShiftModifier | Qt::AltModifier | Qt::MetaModifier);
    return shortcut;
}
