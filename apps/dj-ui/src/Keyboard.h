// Key bindings: the second face of the controller's action vocabulary.
//
// The names come from the vocabulary itself (`dj-controller --actions`), the window keeps a table of the ones it can
// already do, and every name it cannot do is refused when the file is read — a key that silently does nothing is worse
// than a key that says why it cannot be bound.
#pragma once

#include <QHash>
#include <QObject>
#include <QString>
#include <QStringList>
#include <QVariantList>

#include "KeyboardShortcut.h"

class BridgeClient;
class FileBrowser;
class QQmlApplicationEngine;
class QQuickWindow;

class Keyboard : public QObject
{
    Q_OBJECT
    Q_PROPERTY(QVariantList actions READ actions NOTIFY changed)
    Q_PROPERTY(QString message READ message NOTIFY messageChanged)
    Q_PROPERTY(QString capturingFor READ capturingFor NOTIFY capturingChanged)
    Q_PROPERTY(QString file READ file CONSTANT)
public:
    Keyboard(const QString &file, BridgeClient *bridge, FileBrowser *browser, QObject *parent = nullptr);

    QVariantList actions() const;
    QString message() const { return m_message; }
    QString capturingFor() const { return m_capturingFor; }
    QString file() const { return m_file; }

    Q_INVOKABLE void detect(const QString &action);
    Q_INVOKABLE void clear(const QString &action);
    Q_INVOKABLE void cancel();
    /// The names this window can do today, so the check can compare them with the vocabulary.
    /// The names a key may be bound to: the vocabulary the service prints, read once when the file is loaded.
    Q_INVOKABLE QStringList supported() const;
    /// The list the service prints, handed in by the window: the check knows the path, the keyboard does not.
    void setVocabulary(const QString &text);
    /// The browser the keys load from, for the check: the cursor a press carries is the browser's, and a check that
    /// cannot move it cannot measure a press.
    FileBrowser *browserInUse() const { return m_browser; }

    /// Reads the vocabulary: the list beside the settings first, then the service, then nothing.
    QStringList readVocabulary() const;
    Q_INVOKABLE QString keysOf(const QString &action) const;

    void listenOn(QQuickWindow *window);
    bool eventFilter(QObject *watched, QEvent *event) override;

signals:
    void changed();
    void messageChanged();
    void capturingChanged();

private:
    void load();
    bool save();
    void tell(const QString &text);
    void run(const QString &action);
    QString firstStopped(bool left) const;

    QString m_file;
    QStringList m_supported;
    BridgeClient *m_bridge = nullptr;
    FileBrowser *m_browser = nullptr;
    QHash<QString, KeyboardShortcut> m_byAction;
    QString m_message;
    QString m_capturingFor;
};

/// `--keyboard-check`: real key presses, a real file, and the vocabulary compared with what the window can do.
int runKeyboardCheck(QQmlApplicationEngine &engine, Keyboard &keyboard, BridgeClient &bridge,
                     const QString &socketPath, const QString &actionsFile, const QString &loadPath, int timeoutMs);
