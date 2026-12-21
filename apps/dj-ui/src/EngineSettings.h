#pragma once

#include <QHash>
#include <QObject>
#include <QString>
#include <QVariant>

// The engine's settings file, edited one value at a time (stage 0 of the settings window, 21.11).
//
// The file is written by hand as much as by the shell: comments explain why a number is what it is and a newer build
// may have added keys this build knows nothing about. So the editing is not done here — it is asked of the engine,
// which owns the TOML document (`dj_config::set_value`), and this class only carries the answer back. Two writers of
// one file with two ideas of it is how settings disappear.
class EngineSettings : public QObject
{
    Q_OBJECT
    // Where the values live. Empty means "the engine's own default", resolved when the file is first touched.
    Q_PROPERTY(QString file READ file NOTIFY changed)

public:
    explicit EngineSettings(QString file = QString(), QString engine = QString(), QObject *parent = nullptr);

    QString file() const;

    /// What the engine will read for this dotted key (`audio.block_frames`), as TOML gives it back.
    ///
    /// `None` when the file does not name it: the caller decides whether that means "the built-in default".
    QVariant value(const QString &key) const;

    /// Write one value, keeping everything else in the file — comments, order, unknown keys.
    bool store(const QString &key, const QVariant &value);

    /// Ask the engine something and take its words: the same binary answers `--list-devices` and `--check-device`.
    ///
    /// Empty when the engine could not be started or refused the question; the caller shows that as "no answer"
    /// rather than inventing one.
    QString ask(const QStringList &arguments) const;

signals:
    void changed();

private:
    QString engineBinary() const;
    QString resolvedFile() const;
    /// Read the whole file into memory in one process, rebuilt when its mtime or size changes and after `store()`.
    ///
    /// A page asks for forty keys and every row re-reads itself on each change; a process per key froze the shell
    /// for two seconds on the first open (measured 21.12: 220 children, the app's own stall watchdog said 2270 ms).
    void refreshSnapshot() const;
    /// One key out of the snapshot, with the flat-place fallback `dj-engine --get-config` keeps for S4 rows.
    QVariant lookup(const QString &key) const;

    QString m_file;
    // Named by the launcher, which is the one process that knows where the engine sits: guessing the path from the
    // shell's own folder is how the device list came back empty on a source-tree build (owner's report, 21.11).
    QString m_engine;
    mutable QString m_resolved;
    mutable QHash<QString, QVariant> m_snapshot;
    mutable QString m_snapshotFile;
    mutable QString m_snapshotStamp;
    mutable bool m_snapshotLoaded = false;
};

