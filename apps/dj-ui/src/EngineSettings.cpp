#include "EngineSettings.h"

#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QProcess>
#include <QProcessEnvironment>
#include <QStandardPaths>
#include <QStringList>

EngineSettings::EngineSettings(QString file, QString engine, QObject *parent)
    : QObject(parent)
    , m_file(std::move(file))
    , m_engine(std::move(engine))
{
}

QString EngineSettings::file() const
{
    return resolvedFile();
}

QString EngineSettings::resolvedFile() const
{
    if (!m_file.isEmpty()) {
        return m_file;
    }
    if (!m_resolved.isEmpty()) {
        return m_resolved;
    }
    // The same rule the engine follows (`dj_paths::config_dir` + `hauler-dj/config.toml`): a shell that guessed
    // differently would edit a file nobody reads.
    QString base;
#if defined(Q_OS_WIN)
    base = qEnvironmentVariable("APPDATA");
    if (base.isEmpty()) {
        base = QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation);
    }
#else
    const QString xdg = qEnvironmentVariable("XDG_CONFIG_HOME");
    base = xdg.startsWith(QLatin1Char('/')) ? xdg : qEnvironmentVariable("HOME") + QStringLiteral("/.config");
#endif
    m_resolved = base + QStringLiteral("/hauler-dj/config.toml");
    return m_resolved;
}

QString EngineSettings::engineBinary() const
{
    // The launcher's word first: it started the engine, so it knows the file.
    if (!m_engine.isEmpty()) {
        return m_engine;
    }
    const QString named = qEnvironmentVariable("HAULER_ENGINE");
    if (!named.isEmpty()) {
        return named;
    }
    const QString beside = QCoreApplication::applicationDirPath() + QStringLiteral("/dj-engine");
    if (QFileInfo::exists(beside)) {
        return beside;
    }
    const QString inPath = QStandardPaths::findExecutable(QStringLiteral("dj-engine"));
    return inPath;
}

namespace {

/// TOML text as the window uses it: a quoted string loses its quotes, `true`/`false` is a bool, a number a double,
/// anything else stays the text it was.
QVariant variantFromText(const QString &text)
{
    if (text.startsWith(QLatin1Char('"')) && text.endsWith(QLatin1Char('"')) && text.size() >= 2) {
        return text.mid(1, text.size() - 2);
    }
    if (text == QStringLiteral("true") || text == QStringLiteral("false")) {
        return text == QStringLiteral("true");
    }
    bool ok = false;
    const double number = text.toDouble(&ok);
    if (ok) {
        return number;
    }
    return text;
}

} // namespace

QVariant EngineSettings::value(const QString &key) const
{
    if (key.isEmpty() || engineBinary().isEmpty()) {
        return {};
    }
    refreshSnapshot();
    return lookup(key);
}

void EngineSettings::refreshSnapshot() const
{
    const QString path = resolvedFile();
    const QFileInfo info(path);
    const QString stamp = info.exists()
            ? QStringLiteral("%1:%2").arg(info.lastModified().toMSecsSinceEpoch()).arg(info.size())
            : QStringLiteral("missing");
    if (m_snapshotLoaded && m_snapshotFile == path && m_snapshotStamp == stamp) {
        return;
    }
    m_snapshot.clear();
    m_snapshotFile = path;
    m_snapshotStamp = stamp;
    m_snapshotLoaded = true;
    if (!info.exists()) {
        return;
    }
    const QString binary = engineBinary();
    if (binary.isEmpty()) {
        return;
    }
    QProcess process;
    process.start(binary, {QStringLiteral("--settings"), path, QStringLiteral("--dump-config")});
    if (!process.waitForStarted(3000) || !process.waitForFinished(5000)) {
        return;
    }
    if (process.exitStatus() != QProcess::NormalExit || process.exitCode() != 0) {
        return;
    }
    const QString answer = QString::fromUtf8(process.readAllStandardOutput());
    for (const QString &line : answer.split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const int tab = line.indexOf(QLatin1Char('\t'));
        if (tab <= 0) {
            continue;
        }
        m_snapshot.insert(line.left(tab), variantFromText(line.mid(tab + 1).trimmed()));
    }
}

QVariant EngineSettings::lookup(const QString &key) const
{
    const auto found = m_snapshot.constFind(key);
    if (found != m_snapshot.constEnd()) {
        return found.value();
    }
    // The S4's rows asked at the flat place before 01.12; `get_value` still answers there, and the snapshot has to
    // give the same answer as the single-key command it replaces.
    static const QString legacy = QStringLiteral("controller.s4mk3.");
    if (key.startsWith(legacy)) {
        const auto flat = m_snapshot.constFind(QStringLiteral("controller.") + key.mid(legacy.size()));
        if (flat != m_snapshot.constEnd()) {
            return flat.value();
        }
    }
    return {};
}

bool EngineSettings::store(const QString &key, const QVariant &value)
{
    const QString binary = engineBinary();
    if (binary.isEmpty()) {
        return false;
    }
    // A pair is an array, not the text of one: `pair = "[0, 1]"` made the engine refuse to start (owner's report, 21.11).
    // Anything that reads as a TOML collection goes through the raw flag, where it stays an array.
    if (value.typeId() == QMetaType::QString) {
        const QString text = value.toString().trimmed();
        if (text.startsWith(QLatin1Char('[')) && text.endsWith(QLatin1Char(']'))) {
            QProcess raw;
            raw.start(binary, {QStringLiteral("--settings"), resolvedFile(), QStringLiteral("--set-config"),
                               key + QStringLiteral("=") + text});
            if (raw.waitForStarted(3000) && raw.waitForFinished(5000) && raw.exitStatus() == QProcess::NormalExit
                && raw.exitCode() == 0) {
                m_snapshotLoaded = false;
                emit changed();
                return true;
            }
            return false;
        }
    }

    // Numbers and switches go as TOML text; everything else is a string and goes through the string flag, where the
    // engine quotes it. The shell has no business knowing how TOML escapes a quote in a device name.
    QString flag = QStringLiteral("--set-config");
    QString literal;
    switch (value.typeId()) {
    case QMetaType::Bool:
        literal = value.toBool() ? QStringLiteral("true") : QStringLiteral("false");
        break;
    case QMetaType::Int:
    case QMetaType::LongLong:
    case QMetaType::UInt:
    case QMetaType::ULongLong:
        literal = QString::number(value.toLongLong());
        break;
    case QMetaType::Double:
        literal = QString::number(value.toDouble(), 'g', 17);
        break;
    default:
        flag = QStringLiteral("--set-config-string");
        literal = value.toString();
        break;
    }

    QProcess process;
    process.start(binary, {QStringLiteral("--settings"), resolvedFile(), flag, key + QStringLiteral("=") + literal});
    if (!process.waitForStarted(3000) || !process.waitForFinished(5000)) {
        return false;
    }
    if (process.exitStatus() != QProcess::NormalExit || process.exitCode() != 0) {
        return false;
    }
    m_snapshotLoaded = false;
    emit changed();
    return true;
}


QString EngineSettings::ask(const QStringList &arguments) const
{
    const QString binary = engineBinary();
    if (binary.isEmpty()) {
        return {};
    }
    QProcess process;
    process.start(binary, arguments);
    if (!process.waitForStarted(3000) || !process.waitForFinished(5000)) {
        return {};
    }
    if (process.exitStatus() != QProcess::NormalExit || process.exitCode() != 0) {
        // The reason matters more than the code here: "no device matching" is the answer the DJ needs.
        return QString::fromUtf8(process.readAllStandardError()).trimmed();
    }
    return QString::fromUtf8(process.readAllStandardOutput());
}
