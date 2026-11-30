#include "Presets.h"

#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QJsonDocument>
#include <QJsonObject>
#include <QSaveFile>
#include <QStandardPaths>

Presets::Presets(QString file, QObject *parent)
    : QObject(parent)
    , m_file(std::move(file))
{
    read();
}

QString Presets::file() const
{
    return resolvedFile();
}

QString Presets::resolvedFile() const
{
    if (!m_file.isEmpty()) {
        return m_file;
    }
    if (!m_resolved.isEmpty()) {
        return m_resolved;
    }
    // The same rule the engine's own settings follow, so both files sit in one folder the DJ already
    // knows; a preset beside the layout instead of the engine settings is a second place to look.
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
    m_resolved = base + QStringLiteral("/hauler-dj/master-presets.json");
    return m_resolved;
}

QString Presets::problem() const
{
    return m_problem;
}

QStringList Presets::names() const
{
    return m_presets.keys();
}

QVariantMap Presets::values(const QString &name) const
{
    return m_presets.value(name).toMap();
}

bool Presets::save(const QString &name, const QVariantMap &values)
{
    const QString trimmed = name.trimmed();
    if (trimmed.isEmpty()) {
        m_problem = QStringLiteral("a preset needs a name");
        return false;
    }
    if (trimmed.contains(QLatin1Char('/')) || trimmed.contains(QLatin1Char('\\'))
        || trimmed.contains(QLatin1Char('='))) {
        m_problem = QStringLiteral("a preset name cannot carry /, \\ or =");
        return false;
    }
    if (values.isEmpty()) {
        m_problem = QStringLiteral("a preset needs its values");
        return false;
    }
    m_presets.insert(trimmed, values);
    if (!write()) {
        m_presets.remove(trimmed);
        return false;
    }
    m_problem.clear();
    emit changed();
    return true;
}

bool Presets::remove(const QString &name)
{
    if (!m_presets.contains(name)) {
        m_problem = QStringLiteral("no preset is called %1").arg(name);
        return false;
    }
    const QVariant kept = m_presets.take(name);
    if (!write()) {
        m_presets.insert(name, kept);
        return false;
    }
    m_problem.clear();
    emit changed();
    return true;
}

bool Presets::read()
{
    m_problem.clear();
    const QString path = resolvedFile();
    QFile file(path);
    if (!file.exists()) {
        return true; // an empty list is not an error: nothing was saved yet
    }
    if (!file.open(QIODevice::ReadOnly)) {
        m_problem = QStringLiteral("cannot read %1").arg(path);
        return false;
    }
    QJsonParseError parse{};
    const QJsonDocument document = QJsonDocument::fromJson(file.readAll(), &parse);
    if (parse.error != QJsonParseError::NoError || !document.isObject()) {
        m_problem = QStringLiteral("%1 is not a presets document: %2").arg(path, parse.errorString());
        return false;
    }
    const QJsonObject presets = document.object().value(QStringLiteral("presets")).toObject();
    for (auto it = presets.constBegin(); it != presets.constEnd(); ++it) {
        m_presets.insert(it.key(), it.value().toObject().toVariantMap());
    }
    return true;
}

bool Presets::write() const
{
    const QString path = resolvedFile();
    const QDir folder = QFileInfo(path).dir();
    if (!folder.exists() && !folder.mkpath(QStringLiteral("."))) {
        const_cast<Presets *>(this)->m_problem = QStringLiteral("cannot create %1").arg(folder.path());
        return false;
    }
    QJsonObject presets;
    for (auto it = m_presets.constBegin(); it != m_presets.constEnd(); ++it) {
        presets.insert(it.key(), QJsonObject::fromVariantMap(it.value().toMap()));
    }
    QJsonObject root;
    root.insert(QStringLiteral("presets"), presets);
    // A save file, not a plain write: a preset file cut in half by a crash is a window that offers half
    // the presets and says nothing.
    QSaveFile file(path);
    if (!file.open(QIODevice::WriteOnly)) {
        const_cast<Presets *>(this)->m_problem = QStringLiteral("cannot write %1").arg(path);
        return false;
    }
    file.write(QJsonDocument(root).toJson(QJsonDocument::Indented));
    if (!file.commit()) {
        const_cast<Presets *>(this)->m_problem = QStringLiteral("cannot finish %1").arg(path);
        return false;
    }
    return true;
}
