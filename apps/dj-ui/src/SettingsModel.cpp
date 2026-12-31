#include "BridgeClient.h"
#include "SettingsModel.h"

#include "EngineSettings.h"
#include "LayoutSettings.h"
#include "SessionState.h"
#include "UiSettings.h"

#include <QClipboard>
#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QGuiApplication>
#include <QMetaObject>
#include <QProcess>

#include <cstdio>
#include <QPixmap>
#include <QStandardPaths>
#include <QUrl>
#include <QStringList>

SettingsModel::SettingsModel(LayoutSettings &layout, UiSettings &ui, SessionState &session,
                             EngineSettings &engine, QObject *parent)
    : QObject(parent)
    , m_layout(layout)
    , m_ui(ui)
    , m_session(session)
    , m_engine(engine)
{
}

QObject *SettingsModel::ownerOf(const QString &path, QString *name) const
{
    const int colon = path.indexOf(QLatin1Char(':'));
    if (colon <= 0) {
        return nullptr;
    }
    const QString prefix = path.left(colon);
    const QString rest = path.mid(colon + 1);
    *name = rest;
    if (prefix == QStringLiteral("layout")) {
        return &m_layout;
    }
    if (prefix == QStringLiteral("ui")) {
        return &m_ui;
    }
    if (prefix == QStringLiteral("session")) {
        return &m_session;
    }
    return nullptr;
}

namespace {

/// `[0, 1]` as TOML writes a pair, and nothing at all for anything else.
QList<int> parsePair(const QVariant &value)
{
    const QString text = value.toString().trimmed();
    if (!text.startsWith(QLatin1Char('[')) || !text.endsWith(QLatin1Char(']'))) {
        return {};
    }
    QList<int> numbers;
    const QStringList parts = text.mid(1, text.size() - 2).split(QLatin1Char(','));
    for (const QString &part : parts) {
        bool ok = false;
        const int number = part.trimmed().toInt(&ok);
        if (!ok) {
            return {};
        }
        numbers << number;
    }
    return numbers;
}

} // namespace

int SettingsModel::channelAt(const QString &path, int side) const
{
    // A switched-off cue has no channels, whatever the pair still says: the window shows "None" because that is what
    // the engine will do.
    if (path.startsWith(QStringLiteral("engine:audio.headphones."))) {
        const QVariant enabled = value(QStringLiteral("engine:audio.headphones.enabled"));
        if (enabled.isValid() && !enabled.toBool()) {
            return -1;
        }
    }
    const QList<int> pair = parsePair(value(path));
    if (pair.isEmpty() && path == QStringLiteral("engine:audio.master")) {
        // Nothing in the file yet: the main output is on 0/1, which is the route plan's own default, and the window has
        // to show that rather than "None" (which the main output can never be).
        return side;
    }
    return side >= 0 && side < pair.size() ? pair.at(side) : -1;
}

bool SettingsModel::applyHeadphoneMode(const QString &mode)
{
    // The mode itself is part of the decision: a caller that asks for a mode and does not store it leaves the window
    // reading the old one (found by the check, 21.11).
    bool stored = set(QStringLiteral("engine:audio.headphones.mode"), mode);
    if (mode == QStringLiteral("device")) {
        // A device of its own: the engine opens a second stream there, so the channels it can take are that device's, and
        // the mode is the DJ's — his device is kept, and its own channels follow.
        const QVariantMap answer = resolveCue(mode);
        const QString wanted = answer.value(QStringLiteral("device")).toString();
        if (wanted.isEmpty()) {
            return stored;
        }
        const int left = answer.value(QStringLiteral("left")).toInt();
        const int right = answer.value(QStringLiteral("right")).toInt();
        if (left < 0 || right < 0) {
            return set(QStringLiteral("engine:audio.headphones.enabled"), false) && stored;
        }
        bool ok = stored;
        ok = set(QStringLiteral("engine:audio.headphones.pair"), QStringLiteral("[%1, %2]").arg(left).arg(right)) && ok;
        return set(QStringLiteral("engine:audio.headphones.enabled"), true) && ok;
    }
    const QVariantMap answer = resolveCue(mode);
    if (answer.isEmpty()) {
        return false;
    }
    const QString device = answer.value(QStringLiteral("device")).toString();
    const int left = answer.value(QStringLiteral("left")).toInt();
    const int right = answer.value(QStringLiteral("right")).toInt();
    bool ok = stored;
    if (!device.isEmpty()) {
        ok = set(QStringLiteral("engine:audio.headphones.device"), device) && ok;
    }
    if (left < 0 || right < 0) {
        // No spare pair: the cue is off, and the channels keep their numbers so that turning the mode back on does not
        // have to be re-entered by hand.
        return set(QStringLiteral("engine:audio.headphones.enabled"), false) && ok;
    }
    ok = set(QStringLiteral("engine:audio.headphones.pair"), QStringLiteral("[%1, %2]").arg(left).arg(right)) && ok;
    ok = set(QStringLiteral("engine:audio.headphones.enabled"), true) && ok;
    return ok;
}

bool SettingsModel::setChannelAt(const QString &path, int side, int channel)
{
    if (side < 0 || side > 1) {
        return false;
    }
    QList<int> pair = parsePair(value(path));
    while (pair.size() < 2) {
        pair << pair.size();
    }
    if (channel < 0) {
        // No channel means no route: for the cue that is the "None" the window shows when the interface has no spare
        // pair, and a pair with a missing side is not something the engine could open.
        if (path.startsWith(QStringLiteral("engine:audio.headphones."))) {
            return set(QStringLiteral("engine:audio.headphones.enabled"), false);
        }
        return false;
    }
    pair[side] = channel;
    const QString text = QStringLiteral("[%1, %2]").arg(pair.at(0)).arg(pair.at(1));
    if (!set(path, text)) {
        return false;
    }
    // Writing a channel means the cue is wanted: the switch that turned it off has to come back on, or the value would
    // sit in the file doing nothing.
    if (path.startsWith(QStringLiteral("engine:audio.headphones."))) {
        set(QStringLiteral("engine:audio.headphones.enabled"), true);
    }
    return true;
}

QVariantMap SettingsModel::deviceShape(const QString &device) const
{
    const QString key = QStringLiteral("shape:") + device.trimmed();
    const QVariant cached = cachedFact(key);
    if (cached.isValid()) {
        return cached.toMap();
    }
    QVariantMap shape;
    const QString answer = m_engine.ask({QStringLiteral("--check-device"), device});
    const QStringList fields = answer.trimmed().split(QLatin1Char('\t'));
    if (fields.size() >= 4) {
        shape.insert(QStringLiteral("rate"), fields.at(0).toInt());
        shape.insert(QStringLiteral("bits"), fields.at(1).toInt());
        shape.insert(QStringLiteral("channels"), fields.at(2).toInt());
        shape.insert(QStringLiteral("format"), fields.at(3));
    }
    rememberFact(key, shape);
    return shape;
}

int SettingsModel::deviceChannels(const QString &device) const
{
    const QString wanted = device.trimmed();
    int first = -1;
    for (const QString &line : deviceLines()) {
        const QStringList fields = line.split(QLatin1Char('\t'));
        if (fields.size() < 4) {
            continue;
        }
        const int channels = fields.at(1).toInt();
        if (fields.at(0).trimmed() == wanted) {
            return channels;
        }
        if (first < 0) {
            first = channels;
        }
        if (wanted.isEmpty() && fields.size() >= 5 && fields.at(4).trimmed() == QStringLiteral("*")) {
            return channels;
        }
    }
    if (wanted.isEmpty() && first > 0) {
        // No line marks a default: the first output is what the engine opens for an empty name.
        return first;
    }
    // A name the list does not carry (typed by hand, or a list that could not be read): the full shape
    // is asked of the engine, which is what the channel rows did before.
    return deviceShape(device).value(QStringLiteral("channels")).toInt();
}

QVariantMap SettingsModel::resolveCue(const QString &mode) const
{
    QVariantMap answer;
    const QString text = m_engine.ask({QStringLiteral("--resolve-cue"), mode, QStringLiteral("--settings"),
                                       m_engine.file()});
    const QStringList fields = text.trimmed().split(QLatin1Char('\t'));
    if (fields.size() < 3) {
        return answer;
    }
    answer.insert(QStringLiteral("device"), fields.at(0));
    answer.insert(QStringLiteral("left"), fields.at(1) == QStringLiteral("none") ? -1 : fields.at(1).toInt());
    answer.insert(QStringLiteral("right"), fields.at(2) == QStringLiteral("none") ? -1 : fields.at(2).toInt());
    return answer;
}

QStringList SettingsModel::deviceLines() const
{
    const QVariant cached = cachedFact(QStringLiteral("engineDevices"));
    if (cached.isValid()) {
        return cached.toStringList();
    }
    QStringList lines;
    const QString answer = m_engine.ask({QStringLiteral("--list-devices")});
    for (const QString &line : answer.split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QString trimmed = line.trimmed();
        if (!trimmed.isEmpty()) {
            lines << trimmed;
        }
    }
    rememberFact(QStringLiteral("engineDevices"), lines);
    return lines;
}

QStringList SettingsModel::devices() const
{
    QStringList names;
    for (const QString &line : deviceLines()) {
        // name, channels, native channels, rate, and a star for the default one.
        const QString name = line.section(QLatin1Char('\t'), 0, 0).trimmed();
        if (!name.isEmpty()) {
            names << name;
        }
    }
    return names;
}

bool SettingsModel::hardwareOwnsCue() const
{
    const QVariant cached = cachedFact(QStringLiteral("cueOwner"));
    if (cached.isValid()) {
        return cached.toBool();
    }
    bool owns = false;
    // The engine owns the rule: it reads the settings file and it knows which driver is in use. Asking costs one short
    // process that answers and leaves before it touches the logger or the audio device.
    if (m_engine.ask(QStringList{QStringLiteral("--cue-hardware")}).trimmed() == QStringLiteral("hardware")) {
        // "In use" is a setting; being here is a fact. A configured S4 that is unplugged owns no knob, and a window that
        // locked the headphone volume for it left the DJ with no way to set the volume at all (owner's report, 02.12).
        // The rows come from the controller's own scan — the same ones the device page draws.
        for (const QString &row : controllerStatus()) {
            const QStringList parts = row.split(QLatin1Char('|'));
            if (parts.size() < 6) {
                continue;
            }
            if (parts.at(2) != QStringLiteral("s4mk3")) {
                continue;
            }
            if (parts.at(4) == QStringLiteral("Absent") || parts.at(5) != QStringLiteral("on")) {
                continue;
            }
            owns = true;
            break;
        }
    }
    rememberFact(QStringLiteral("cueOwner"), owns);
    return owns;
}

bool SettingsModel::headphoneDeviceDiffers() const
{
    const QString main = value(QStringLiteral("engine:audio.device")).toString().trimmed();
    const QString phones = value(QStringLiteral("engine:audio.headphones.device")).toString().trimmed();
    // An empty main name means "the system's choice", which is not a name to compare against: only two named interfaces
    // can be told apart, and anything else is "not distinct" — the main check already covers that device.
    if (main.isEmpty() || phones.isEmpty()) {
        return false;
    }
    return main.compare(phones, Qt::CaseInsensitive) != 0;
}

QStringList SettingsModel::devicePairs(const QString &device) const
{
    const QString key = QStringLiteral("pairs:") + device.trimmed();
    const QVariant cached = cachedFact(key);
    if (cached.isValid()) {
        return cached.toStringList();
    }
    QStringList pairs;
    // Routes, not pairs: the swapped order is a real choice, and a list without it would send the DJ back to a text
    // field for the one thing a setting is for.
    const QString answer = m_engine.ask({QStringLiteral("--device-routes"), device});
    const QStringList lines = answer.split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    for (const QString &line : lines) {
        const QString pair = line.trimmed();
        // `[0, 1]` is what the settings file wants; anything else would be the engine's complaint, not a pair.
        if (pair.startsWith(QLatin1Char('[')) && pair.endsWith(QLatin1Char(']'))) {
            pairs << pair;
        }
    }
    rememberFact(key, pairs);
    return pairs;
}

QString SettingsModel::homeFolder() const
{
    // The same answer the engine gives for an empty setting: the folder a person opens, on every platform
    // (`$HOME` there, `%USERPROFILE%` here — QStandardPaths knows both).
    return QStandardPaths::writableLocation(QStandardPaths::HomeLocation);
}

QString SettingsModel::localPath(const QUrl &url) const
{
    // The dialog speaks URLs, the settings file and the engine speak paths: `file:///home/x` in a TOML value
    // is a folder the engine would create under that literal name.
    if (url.isLocalFile()) {
        return url.toLocalFile();
    }
    return url.toString();
}

QStringList SettingsModel::collectionRoots() const
{
    return m_layout.collectionRoots();
}

QString SettingsModel::folderPathFrom(const QString &text) const
{
    const QString trimmed = text.trimmed();
    if (trimmed.isEmpty()) {
        return QString();
    }
    // Both spellings arrive here: a person types a path, the dialog hands over a URL. `file:///home/x` written into the
    // settings became a folder called `file:` under the shell's own working directory, and the collection scanned
    // nothing (owner's report, 02.12).
    QString path = trimmed;
    if (trimmed.startsWith(QStringLiteral("file:"), Qt::CaseInsensitive)) {
        const QUrl url(trimmed);
        if (!url.isLocalFile()) {
            return QString();
        }
        path = url.toLocalFile();
    }
    const QFileInfo info(path);
    if (!info.isAbsolute()) {
        // A relative folder means a different folder after every start: refused, with the reason in the log, instead of
        // silently joined to wherever the shell happened to run.
        qWarning("dj-ui: %s is not an absolute folder, so it cannot be a collection root", qPrintable(path));
        return QString();
    }
    return info.absoluteFilePath();
}

bool SettingsModel::addCollectionRoot(const QString &path)
{
    const QString folder = folderPathFrom(path);
    if (folder.isEmpty()) {
        return false;
    }
    QStringList roots = m_layout.collectionRoots();
    if (roots.contains(folder)) {
        return false;
    }
    roots.append(folder);
    m_layout.setCollectionRoots(roots);
    return true;
}

bool SettingsModel::removeCollectionRoot(const QString &path)
{
    QStringList roots = m_layout.collectionRoots();
    if (roots.removeOne(path) == false) {
        return false;
    }
    m_layout.setCollectionRoots(roots);
    return true;
}

bool SettingsModel::collectionRootExists(const QString &path) const
{
    return QFileInfo(path).isDir();
}

QString SettingsModel::describeDevice(const QString &name) const
{
    const QString answer = m_engine.ask({QStringLiteral("--check-device"), name});
    if (answer.isEmpty()) {
        return QStringLiteral("no answer");
    }
    const QStringList fields = answer.trimmed().split(QLatin1Char('\t'));
    if (fields.size() < 4) {
        // The engine answers a refusal on stderr, and that text is the explanation.
        return answer.trimmed();
    }
    // Characteristics, not the name: the DJ already sees which device he asked about, and what he needs to know is what
    // the interface will give him (owner's decision, 21.11).
    return QStringLiteral("%1 Hz, %2-bit %3, %4 channels")
        .arg(fields.at(0), fields.at(1), fields.at(3), fields.at(2));
}

QVariant SettingsModel::value(const QString &path) const
{
    if (path.startsWith(QStringLiteral("engine:"))) {
        return m_engine.value(path.mid(7));
    }
    if (path == QStringLiteral("ui:themeSet")) {
        return m_ui.themeSet();
    }
    if (path == QStringLiteral("session:deckFx")) {
        return m_session.deckFx();
    }
    QString name;
    QObject *owner = ownerOf(path, &name);
    if (owner == nullptr) {
        return {};
    }
    return owner->property(name.toUtf8().constData());
}

bool SettingsModel::set(const QString &path, const QVariant &value)
{
    if (path.startsWith(QStringLiteral("engine:"))) {
        const bool stored = m_engine.store(path.mid(7), value);
        if (stored) {
            if (path.startsWith(QStringLiteral("engine:controller"))) {
                forgetFacts();
            }
            emit changed(path);
        }
        return stored;
    }
    if (path == QStringLiteral("ui:themeSet")) {
        const bool applied = m_ui.applyThemeSet(value.toString());
        if (applied) {
            emit changed(path);
        }
        return applied;
    }
    // The deck's effect is remembered by name, not as a property: the session stores a map.
    if (path.startsWith(QStringLiteral("session:deckFx."))) {
        const bool stored = m_session.rememberDeckFx(path.mid(16), value.toString());
        if (stored) {
            emit changed(path);
        }
        return stored;
    }
    QString name;
    QObject *owner = ownerOf(path, &name);
    if (owner == nullptr) {
        return false;
    }
    const QMetaObject *meta = owner->metaObject();
    const int index = meta->indexOfProperty(name.toUtf8().constData());
    if (index < 0) {
        return false;
    }
    const bool written = owner->setProperty(name.toUtf8().constData(), value);
    if (written) {
        emit changed(path);
    }
    return written;
}

QString SettingsModel::deckFx(const QString &deck) const
{
    return m_session.deckFx().value(deck).toString();
}

namespace {

/// Lines the engine reads once, when it opens the device. The launcher's "Restart engine" button exists for these:
/// restarting the engine alone keeps the shell and its arrangement, at the price of the decks' memory state.
bool isRestartPath(const QString &path)
{
    static const QStringList restart = {
        QStringLiteral("engine:audio.device"),
        QStringLiteral("engine:audio.master"),
        QStringLiteral("engine:audio.sample_rate"),
        QStringLiteral("engine:audio.block_frames"),
        QStringLiteral("engine:audio.headphones.mode"),
        QStringLiteral("engine:audio.headphones.device"),
        QStringLiteral("engine:audio.headphones.pair"),
        QStringLiteral("engine:realtime.priority"),
        QStringLiteral("engine:realtime.require"),
        QStringLiteral("engine:realtime.engine_priority"),
        QStringLiteral("engine:realtime.ui_priority"),
    };
    return restart.contains(path);
}

/// Lines the window stores in `config.toml` but the engine does not read at all yet. They are locked and labelled so
/// a DJ does not take silence for a setting that is in force.
bool isUnsupportedPath(const QString &path)
{
    static const QStringList unsupported = {
        QStringLiteral("engine:audio.prefetch_seconds"),
        QStringLiteral("engine:audio.headphones.gain"),
        QStringLiteral("engine:audio.headphones.mix"),
        QStringLiteral("engine:pcm_cache.enabled"),
        QStringLiteral("engine:pcm_cache.max_size_gb"),
        QStringLiteral("engine:pcm_cache.long_file_minutes"),
        QStringLiteral("engine:diagnostics.stall_threshold_us"),
        QStringLiteral("engine:record.sample_rate"),
    };
    return unsupported.contains(path);
}

QString launcherRequestFile()
{
    return qEnvironmentVariable("HAULER_LAUNCHER_REQUEST");
}

bool writeLauncherRequest(const QString &kind)
{
    const QString path = launcherRequestFile();
    if (path.isEmpty()) {
        return false;
    }
    QDir directory = QFileInfo(path).absoluteDir();
    if (!directory.exists() && !directory.mkpath(QStringLiteral("."))) {
        return false;
    }
    const QString temporary = path + QStringLiteral(".tmp");
    QFile file(temporary);
    if (!file.open(QIODevice::WriteOnly | QIODevice::Truncate | QIODevice::Text)) {
        return false;
    }
    const QByteArray bytes = kind.toUtf8() + '\n';
    const bool written = file.write(bytes) == bytes.size();
    file.close();
    if (!written) {
        QFile::remove(temporary);
        return false;
    }
    QFile::remove(path);
    return QFile::rename(temporary, path);
}

} // namespace

bool SettingsModel::needsRestart(const QString &path) const
{
    if (isUnsupportedPath(path)) {
        return false;
    }
    // Controller settings are read by the controller service when it starts; the service is the process the launcher
    // restarts for them.
    if (path.startsWith(QStringLiteral("engine:controller."))) {
        return true;
    }
    return isRestartPath(path);
}

bool SettingsModel::isUnsupported(const QString &path) const
{
    return isUnsupportedPath(path);
}

bool SettingsModel::canRestartEngine() const
{
    return !launcherRequestFile().isEmpty();
}

bool SettingsModel::canRestartController() const
{
    return !launcherRequestFile().isEmpty();
}

bool SettingsModel::restartEngine()
{
    return writeLauncherRequest(QStringLiteral("restart-engine"));
}

bool SettingsModel::restartController()
{
    return writeLauncherRequest(QStringLiteral("restart-controller"));
}

QString SettingsModel::fileOf(const QString &path) const
{
    if (path.startsWith(QStringLiteral("engine:"))) {
        return m_engine.file();
    }
    if (path.startsWith(QStringLiteral("layout:")) || path.startsWith(QStringLiteral("ui:"))) {
        return m_layout.file();
    }
    if (path.startsWith(QStringLiteral("session:"))) {
        return m_session.file();
    }
    return {};
}

QString SettingsModel::report() const
{
    QStringList lines;
    lines << QStringLiteral("hauler-dj %1").arg(QCoreApplication::applicationVersion());
    lines << QStringLiteral("protocol bridge-v1 / state-v1");
    lines << QStringLiteral("qt %1").arg(QString::fromLatin1(qVersion()));
    lines << QStringLiteral("settings (engine): %1").arg(m_engine.file());
    lines << QStringLiteral("layout: %1").arg(m_layout.file());
    lines << QStringLiteral("session: %1").arg(m_session.file());
    lines << QStringLiteral("sample rate: %1").arg(m_engine.value(QStringLiteral("audio.sample_rate")).toString());
    lines << QStringLiteral("block frames: %1").arg(m_engine.value(QStringLiteral("audio.block_frames")).toString());
    lines << QStringLiteral("device: %1").arg(m_engine.value(QStringLiteral("audio.device")).toString());
    return lines.join(QLatin1Char('\n'));
}

void SettingsModel::copyReport() const
{
    if (QClipboard *clipboard = QGuiApplication::clipboard()) {
        clipboard->setText(report());
    }
}

QString SettingsModel::regenerateMcpToken()
{
    const QString file = m_engine.file();
    if (file.isEmpty()) {
        return {};
    }
    const QString token = m_engine.ask({QStringLiteral("--settings"), file, QStringLiteral("--mcp-token")}).trimmed();
    if (token.isEmpty()) {
        return {};
    }
    emit changed(QStringLiteral("engine:mcp.token"));
    return token;
}

void SettingsModel::copyText(const QString &text) const
{
    if (QClipboard *clipboard = QGuiApplication::clipboard()) {
        clipboard->setText(text);
    }
}
namespace {
// The controller's own command line is the one writer of the devices list and the profile files: the window sends
// the same words a person types, so a command-line edit and a window edit can never disagree about the same file.
QString controllerBinary()
{
    // The launcher knows which controller program belongs to this build and says so; the path is only a fallback,
    // where an older copy installed on the machine may stand first (owner's report: the window read nothing).
    const QString hinted = QString::fromLocal8Bit(qgetenv("DJ_CONTROLLER"));
    if (!hinted.isEmpty() && QFileInfo::exists(hinted)) {
        return hinted;
    }
    const QString found = QStandardPaths::findExecutable(QStringLiteral("dj-controller"));
    uiLogAt(3, QStringLiteral("controller binary: hinted \"%1\", on the path \"%2\"").arg(hinted, found));
    return found;
}

bool runController(const QStringList &arguments, QString *output = nullptr)
{
    const QString binary = controllerBinary();
    if (binary.isEmpty()) {
        uiLogAt(1, QStringLiteral("no dj-controller to ask: nothing will show the devices or their keys"));
        return false;
    }
    uiLogAt(2, QStringLiteral("controller: %1 %2").arg(binary, arguments.join(QLatin1Char(' '))));
    QProcess process;
    process.start(binary, arguments);
    if (!process.waitForStarted(3000) || !process.waitForFinished(5000)) {
        return false;
    }
    if (process.exitStatus() != QProcess::NormalExit || process.exitCode() != 0) {
        uiLogAt(1, QStringLiteral("controller exited %1: %2")
                       .arg(process.exitCode())
                       .arg(QString::fromUtf8(process.readAllStandardError()).trimmed()));
        return false;
    }
    uiLogAt(3, QStringLiteral("controller answered %1 bytes").arg(process.bytesAvailable()));
    if (output) {
        *output = QString::fromUtf8(process.readAllStandardOutput());
    }
    return true;
}
} // namespace

QStringList SettingsModel::deviceNames() const
{
    QString out;
    if (!runController(withSettings({QStringLiteral("--device"), QStringLiteral("list")}), &out)) {
        return {};
    }
    QStringList names;
    const QStringList lines = out.split(QLatin1Char('\n'));
    for (const QString &line : lines) {
        const QString trimmed = line.trimmed();
        if (!trimmed.startsWith(QStringLiteral("dj-controller: "))) {
            continue;
        }
        const QString body = trimmed.mid(15);
        const int open = body.indexOf(QLatin1Char('('));
        if (open > 0) {
            names << body.left(open).trimmed();
        }
    }
    return names;
}

QStringList SettingsModel::organs(const QString &family, const QString &kind) const
{
    // The same short memory as the profile rows: switching families in the list asks this a few times in a row, and
    // every answer is a process.
    const QString key = family + QLatin1Char('/') + kind;
    if (m_organsAt.isValid() && m_organsAt.elapsed() < 2000 && m_organs.contains(key)) {
        return m_organs.value(key);
    }
    QString out;
    QStringList list;
    if (!family.isEmpty() && runController({QStringLiteral("--organs"), QStringLiteral("--family"), family}, &out)) {
        for (const QString &line : out.split(QLatin1Char('\n'))) {
            const QString trimmed = line.trimmed();
            if (!trimmed.startsWith(QStringLiteral("dj-controller: "))) {
                continue;
            }
            // A control is "organ<TAB>kind"; anything else is the service talking (a family with no map says so).
            const QStringList parts = trimmed.mid(15).split(QLatin1Char('\t'));
            if (parts.size() == 2 && parts.at(1) == kind) {
                list << parts.at(0);
            }
        }
    }
    m_organs.insert(key, list);
    m_organsAt.restart();
    return list;
}

QStringList SettingsModel::profilesOf(const QString &family) const
{
    QString out;
    if (!runController({QStringLiteral("--profile"), QStringLiteral("list"), QStringLiteral("--family"), family},
                       &out)) {
        return {};
    }
    QStringList names;
    const QStringList lines = out.split(QLatin1Char('\n'));
    for (const QString &line : lines) {
        const QStringList words = line.trimmed().split(QLatin1Char(' '));
        if (words.size() >= 2 && words[0] == QStringLiteral("dj-controller:")) {
            names << words[1];
        }
    }
    return names;
}

QStringList SettingsModel::midiPorts(const QString &direction) const
{
    const QString want = direction.trimmed().toLower();
    if (want != QStringLiteral("in") && want != QStringLiteral("out")) {
        return {};
    }
    const QString key = QStringLiteral("midi:") + want;
    const QVariant cached = cachedFact(key);
    if (cached.isValid()) {
        return cached.toStringList();
    }
    QStringList incoming;
    QStringList outgoing;
    QString out;
    if (runController({QStringLiteral("--midi-ports")}, &out)) {
        // Lines look like `dj-controller: in=<name> out=<name>`; a name may contain spaces, so the
        // boundary is the last " out=" in the line.
        const QString prefix = QStringLiteral("dj-controller: in=");
        for (const QString &line : out.split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
            const QString text = line.trimmed();
            if (!text.startsWith(prefix)) {
                continue;
            }
            const QString rest = text.mid(prefix.size());
            const int split = rest.lastIndexOf(QStringLiteral(" out="));
            if (split < 0) {
                continue;
            }
            const QString inName = rest.left(split).trimmed();
            const QString outName = rest.mid(split + 5).trimmed();
            if (!inName.isEmpty() && inName != QStringLiteral("-")) {
                incoming << inName;
            }
            if (!outName.isEmpty() && outName != QStringLiteral("-")) {
                outgoing << outName;
            }
        }
    }
    incoming.removeDuplicates();
    outgoing.removeDuplicates();
    rememberFact(QStringLiteral("midi:in"), incoming);
    rememberFact(QStringLiteral("midi:out"), outgoing);
    return want == QStringLiteral("in") ? incoming : outgoing;
}

QVariant SettingsModel::cachedFact(const QString &key) const
{
    if (m_factsAt.isValid() && m_factsAt.elapsed() < 2000 && m_facts.contains(key)) {
        return m_facts.value(key);
    }
    return {};
}

void SettingsModel::rememberFact(const QString &key, const QVariant &value) const
{
    m_facts.insert(key, value);
    m_factsAt.restart();
}

void SettingsModel::forgetFacts()
{
    m_facts.clear();
    m_factsAt.invalidate();
}

QStringList SettingsModel::controllerStatus() const
{
    QString out;
    if (!runController(withSettings({QStringLiteral("--devices")}), &out)) {
        return {};
    }
    QStringList rows;
    const QStringList lines = out.split(QLatin1Char('\n'));
    for (const QString &line : lines) {
        const QString trimmed = line.trimmed();
        if (!trimmed.startsWith(QStringLiteral("dj-controller: "))) {
            continue;
        }
        // The service also talks while it walks ("palette hotcue Green, …"); a device row is the one shaped
        // "name|model|family|phys|status|enabled|profile" — it carries a pipe. Everything else is talk, not rows.
        const QString body = trimmed.mid(15);
        if (!body.contains(QLatin1Char('|'))) {
            continue;
        }
        rows << body;
    }
    return rows;
}

bool SettingsModel::anyUsedControllerHidesDeckButtons()
{
    for (const QString &row : controllerStatus()) {
        const QStringList parts = row.split(QLatin1Char('|'));
        if (parts.size() < 7) {
            continue;
        }
        const QString status = parts.at(4);
        const QString enabled = parts.at(5);
        // Off or not here: this controller asks for nothing, whatever its profile says.
        if (enabled != QStringLiteral("on") || status == QStringLiteral("Absent")) {
            continue;
        }
        const QString family = parts.at(2);
        const QString profile = parts.at(6).isEmpty() ? QStringLiteral("default") : parts.at(6);
        if (family == QStringLiteral("s4mk3")) {
            // The S4 has no profile of its own: its wish is the layout's setting, which the table writes.
            if (m_layout.hideDeckButtonsWithController()) {
                return true;
            }
            continue;
        }
        const QStringList rows = profileRows(family, profile);
        if (rows.contains(QStringLiteral("f1.modes.hide_deck_buttons = on"))
            || rows.contains(QStringLiteral("f1.modes.hide_deck_buttons=on"))) {
            return true;
        }
    }
    return false;
}

QStringList SettingsModel::profileRows(const QString &family, const QString &profile)
{
    const QString key = family + QLatin1Char('/') + profile;
    if (m_profileRowsAt.isValid() && m_profileRowsAt.elapsed() < 2000 && m_profileRows.contains(key)) {
        return m_profileRows.value(key);
    }
    const QStringList rows = bindingRows(family, profile);
    m_profileRows.insert(key, rows);
    m_profileRowsAt.restart();
    return rows;
}

QStringList SettingsModel::withSettings(QStringList arguments) const
{
    const QString file = m_engine.file();
    if (!file.isEmpty()) {
        arguments << QStringLiteral("--settings") << file;
    }
    return arguments;
}

bool SettingsModel::setDeviceEnabled(const QString &name, bool enabled)
{
    const bool ok = runController(withSettings({QStringLiteral("--device"), QStringLiteral("set-enabled"), QStringLiteral("--name"),
                                   name, QStringLiteral("--enabled"), enabled ? QStringLiteral("true")
                                                                              : QStringLiteral("false")}));
    if (ok) {
        forgetFacts();
        emit changed(QStringLiteral("engine:controller"));
    }
    return ok;
}

QStringList SettingsModel::deviceDetails() const
{
    QString out;
    if (!runController(withSettings({QStringLiteral("--device"), QStringLiteral("list")}), &out)) {
        return {};
    }
    QStringList rows;
    const QStringList lines = out.split(QLatin1Char('\n'));
    for (const QString &line : lines) {
        const QString trimmed = line.trimmed();
        if (!trimmed.startsWith(QStringLiteral("dj-controller: "))) {
            continue;
        }
        // "name (family) phys=… profile=…" — the fields never contain spaces (names are [A-Za-z0-9_-]).
        const QString body = trimmed.mid(15);
        const int open = body.indexOf(QLatin1Char('('));
        const int close = body.indexOf(QLatin1Char(')'));
        const QString profile = body.contains(QStringLiteral("profile="))
                ? body.section(QStringLiteral("profile="), 1, 1).section(QLatin1Char(' '), 0, 0)
                : QStringLiteral("default");
        if (open > 0 && close > open) {
            rows << body.left(open).trimmed() + QLatin1Char('|') + body.mid(open + 1, close - open - 1)
                    + QLatin1Char('|') + profile;
        }
    }
    return rows;
}

bool SettingsModel::addDevice(const QString &name, const QString &family, const QString &profile,
                                const QString &physical)
{
    QStringList arguments = {QStringLiteral("--device"), QStringLiteral("add"), QStringLiteral("--name"), name,
                             QStringLiteral("--family"), family};
    if (!physical.isEmpty()) {
        arguments << QStringLiteral("--physical") << physical;
    }
    if (!profile.isEmpty()) {
        arguments << QStringLiteral("--with-profile") << profile;
    }
    const bool ok = runController(withSettings(arguments));
    if (ok) {
        forgetFacts();
        emit changed(QStringLiteral("engine:controller"));
    }
    return ok;
}

bool SettingsModel::removeDevice(const QString &name)
{
    const bool ok = runController(withSettings({QStringLiteral("--device"), QStringLiteral("remove"), QStringLiteral("--name"),
                                   name}));
    if (ok) {
        forgetFacts();
        emit changed(QStringLiteral("engine:controller"));
    }
    return ok;
}

bool SettingsModel::setDeviceProfile(const QString &name, const QString &profile)
{
    QStringList arguments = {QStringLiteral("--device"), QStringLiteral("set-profile"), QStringLiteral("--name"),
                             name};
    if (!profile.isEmpty()) {
        arguments << QStringLiteral("--with-profile") << profile;
    }
    const bool ok = runController(withSettings(arguments));
    if (ok) {
        forgetFacts();
        emit changed(QStringLiteral("engine:controller"));
    }
    return ok;
}

bool SettingsModel::createProfile(const QString &family, const QString &name)
{
    const bool ok = runController({QStringLiteral("--profile"), QStringLiteral("new"), QStringLiteral("--family"),
                                   family, QStringLiteral("--name"), name});
    if (ok) {
        forgetFacts();
        emit changed(QStringLiteral("engine:controller"));
    }
    return ok;
}

bool SettingsModel::saveProfile(const QString &family, const QString &name, const QStringList &rows)
{
    // The editor hands "organ = action" lines; the profile file stores "organ=action", one per line. The command
    // line takes them as one organ=action|organ=action string — normalized here, once.
    QStringList pairs;
    pairs.reserve(rows.size());
    for (const QString &row : rows) {
        QString organ = row.section(QLatin1Char('='), 0, 0).trimmed();
        QString action = row.section(QLatin1Char('='), 1).trimmed();
        if (!organ.isEmpty() && !action.isEmpty()) {
            pairs << organ + QLatin1Char('=') + action;
        }
    }
    const bool ok = runController({QStringLiteral("--profile"), QStringLiteral("save"), QStringLiteral("--family"),
                                   family, QStringLiteral("--name"), name,
                                   QStringLiteral("--bindings"), pairs.join(QLatin1Char('|'))});
    if (ok) {
        forgetFacts();
        emit changed(QStringLiteral("engine:controller"));
    }
    return ok;
}

bool SettingsModel::copyProfile(const QString &family, const QString &from, const QString &to)
{
    const bool ok = runController({QStringLiteral("--profile"), QStringLiteral("copy"), QStringLiteral("--family"),
                                   family, QStringLiteral("--name"), from, QStringLiteral("--new-name"), to});
    if (ok) {
        forgetFacts();
        emit changed(QStringLiteral("engine:controller"));
    }
    return ok;
}

bool SettingsModel::removeProfile(const QString &family, const QString &name)
{
    const bool ok = runController({QStringLiteral("--profile"), QStringLiteral("remove"), QStringLiteral("--family"),
                                   family, QStringLiteral("--name"), name});
    if (ok) {
        forgetFacts();
        m_profileRows.clear();
        emit changed(QStringLiteral("engine:controller"));
    }
    return ok;
}
QString SettingsModel::chosenDeviceFamily() const
{
    return m_chosenDeviceFamily;
}

void SettingsModel::detectOrgan(const QString &family, const QString &device, const QString &port)
{
    // A Detect press is a person ready at the controller: eight seconds is long enough to touch an organ. The listener
    // runs as a process of its own and the window returns at once — waiting for it froze the whole shell for those
    // eight seconds, and the press arrived to a window that looked dead (owner's report, 02.12). The family is the
    // row's, not the F1's: with only an S4 on the desk the listener used to look for an F1 and find nothing.
    if (m_detect != nullptr) {
        return;
    }
    const QString binary = controllerBinary();
    if (binary.isEmpty()) {
        emit organDetected(QString());
        return;
    }
    QStringList arguments {QStringLiteral("--organ-detect"), QStringLiteral("--seconds"), QStringLiteral("8")};
    if (!family.isEmpty()) {
        arguments << QStringLiteral("--family") << family;
    }
    if (!device.isEmpty()) {
        arguments << QStringLiteral("--device") << device;
    }
    if (!port.isEmpty()) {
        arguments << QStringLiteral("--port") << port;
    }
    m_detect = new QProcess(this);
    QProcess *running = m_detect;
    connect(running, QOverload<int, QProcess::ExitStatus>::of(&QProcess::finished), this,
            [this, running](int code, QProcess::ExitStatus status) {
                QString organ;
                const QString err = QString::fromUtf8(running->readAllStandardError()).trimmed();
                if (status == QProcess::NormalExit) {
                    const QString out = QString::fromUtf8(running->readAllStandardOutput());
                    for (const QString &line : out.split(QLatin1Char('\n'))) {
                        const QString trimmed = line.trimmed();
                        if (trimmed.startsWith(QStringLiteral("detected="))) {
                            organ = trimmed.mid(9).trimmed();
                        }
                    }
                    if (code != 0 || (organ.isEmpty() && !err.isEmpty())) {
                        uiLogAt(1, QStringLiteral("detect: exit %1: %2").arg(code).arg(err));
                    }
                } else {
                    uiLogAt(1, QStringLiteral("detect: the listener was stopped: %1").arg(err));
                }
                running->deleteLater();
                if (m_detect == running) {
                    m_detect = nullptr;
                }
                emit organDetected(organ);
            });
    running->start(binary, arguments);
}

void SettingsModel::chooseDevice(const QString &family)
{
    if (m_chosenDeviceFamily == family) {
        return;
    }
    m_chosenDeviceFamily = family;
    emit chosenDeviceChanged();
}

QStringList SettingsModel::bindingRows(const QString &family, const QString &profile)
{
    QString out;
    if (profile.isEmpty()
        || !runController({QStringLiteral("--profile"), QStringLiteral("show"), QStringLiteral("--family"), family,
                           QStringLiteral("--name"), profile},
                          &out)) {
        return {};
    }
    QStringList rows;
    const QStringList lines = out.split(QLatin1Char('\n'));
    for (const QString &line : lines) {
        const QString trimmed = line.trimmed();
        // The bindings are the rows that start with an organ name, not the header and not the title.
        if (trimmed.startsWith(QStringLiteral("dj-controller:")) || trimmed.isEmpty()) {
            continue;
        }
        rows << trimmed;
    }
    return rows;
}
