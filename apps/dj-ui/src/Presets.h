#pragma once

#include <QObject>
#include <QString>
#include <QStringList>
#include <QVariantMap>

// The presets the DJ saved for the master processing.
//
// The engine has no use for names: a preset is six numbers that were already written into the engine's
// settings file, and the name is only what the window calls that combination. So the names live here, in
// a file of the shell's own, next to the layout and the session the shell already remembers
// (`~/.config/hauler-dj/master-presets.json`). The built-in presets are not stored anywhere: they are a
// fixed table in `qml/settings/PresetBar.qml`, because a preset that ships with the program cannot be
// edited by editing a file the program owns.
class Presets : public QObject
{
    Q_OBJECT
    // Where the presets are written, for the check and for the window's own diagnostics.
    Q_PROPERTY(QString file READ file CONSTANT)

public:
    explicit Presets(QString file = QString(), QObject *parent = nullptr);

    /// The names the DJ saved, in the order they were added.
    Q_INVOKABLE QStringList names() const;

    /// One preset's six values; empty when there is no such preset.
    Q_INVOKABLE QVariantMap values(const QString &name) const;

    /// Save (or replace) a preset. A name is a label: it may carry spaces, but not a path separator, and
    /// not the name of a built-in preset — replacing a built-in behind the DJ's back is a lie about what
    /// the window offers.
    Q_INVOKABLE bool save(const QString &name, const QVariantMap &values);

    /// Delete a saved preset. Built-ins are not stored here, so this can only remove the DJ's own.
    Q_INVOKABLE bool remove(const QString &name);

    /// What went wrong the last time an operation refused, in words for the window.
    Q_INVOKABLE QString problem() const;

    QString file() const;

signals:
    void changed();

private:
    QString resolvedFile() const;
    bool read();
    bool write() const;

    QString m_file;
    mutable QString m_resolved;
    QString m_problem;
    QVariantMap m_presets;
};
