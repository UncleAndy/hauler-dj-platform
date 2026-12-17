#include "EmulatorModel.h"

#include "AlsaMidi.h"

#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QTimer>
#include <QUrl>

#include <algorithm>
#include <cmath>
#include <cstdio>

namespace {

const char *kindName(emu::MidiKind kind)
{
    switch (kind) {
    case emu::MidiKind::Note:
        return "note";
    case emu::MidiKind::ControlChange:
        return "cc";
    case emu::MidiKind::ProgramChange:
        return "pc";
    case emu::MidiKind::PitchBend:
        return "pb";
    case emu::MidiKind::Unknown:
        return "unknown";
    }
    return "unknown";
}

bool hasWord(const QString &haystack, const QStringList &words)
{
    for (const QString &word : words) {
        if (haystack.contains(word)) {
            return true;
        }
    }
    return false;
}

} // namespace

EmulatorModel::EmulatorModel(QObject *parent)
    : QAbstractListModel(parent)
{
    m_portStatus = QStringLiteral("offline (MIDI not started)");
}

int EmulatorModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : static_cast<int>(m_rows.size());
}

QVariant EmulatorModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid() || index.row() < 0 || index.row() >= m_rows.size()) {
        return {};
    }
    const Row &row = m_rows.at(index.row());
    switch (role) {
    case IdRole:
        return row.id;
    case GroupRole:
        return row.group;
    case LabelRole:
        return row.label;
    case DetailRole:
        return row.detail;
    case AddressRole:
        return row.address;
    case KindRole:
        return row.kind;
    case ValueRole:
        return row.value;
    case PressedRole:
        return row.pressed;
    case LitRole:
        return row.lit;
    case ColourRole:
        return row.colour;
    case HasInputRole:
        return row.hasInput;
    case HasOutputRole:
        return row.hasOutput;
    case ChannelRole:
        return row.channel + 1;
    case MidiKindRole:
        return QString::fromLatin1(kindName(row.midiKind));
    case NumberRole:
        return row.number;
    case OutputOnRole:
        return row.outputOn;
    case OutputOffRole:
        return row.outputOff;
    case LastOutputRole:
        return row.lastOutput;
    case PosXRole:
        return row.posX;
    case PosYRole:
        return row.posY;
    case PosWRole:
        return row.posW;
    case PosHRole:
        return row.posH;
    case ZRole:
        if (row.fourteenBitLsb && !row.pairAddress.isEmpty()) {
            return -100000 - index.row();
        }
        return -index.row();
    case HorizontalRole:
        return row.horizontal;
    case LocalRole:
        return row.local;
    case ShadowedRole:
        return row.shadowed;
    default:
        return {};
    }
}

QHash<int, QByteArray> EmulatorModel::roleNames() const
{
    return {
        {IdRole, "id"},
        {GroupRole, "group"},
        {LabelRole, "label"},
        {DetailRole, "detail"},
        {AddressRole, "address"},
        {KindRole, "kind"},
        {ValueRole, "value"},
        {PressedRole, "pressed"},
        {LitRole, "lit"},
        {ColourRole, "colour"},
        {HasInputRole, "hasInput"},
        {HasOutputRole, "hasOutput"},
        {ChannelRole, "channel"},
        {MidiKindRole, "midiKind"},
        {NumberRole, "number"},
        {OutputOnRole, "outputOn"},
        {OutputOffRole, "outputOff"},
        {LastOutputRole, "lastOutput"},
        {PosXRole, "px"},
        {PosYRole, "py"},
        {PosWRole, "pw"},
        {PosHRole, "ph"},
        {ZRole, "z"},
        {HorizontalRole, "horizontal"},
        {LocalRole, "localControl"},
        {ShadowedRole, "shadowed"},
    };
}

int EmulatorModel::elementCount() const
{
    int count = 0;
    for (const Row &row : m_rows) {
        if (!row.header) {
            ++count;
        }
    }
    return count;
}

QString EmulatorModel::cleanGroup(const QString &group)
{
    QString out = group.trimmed();
    if (out.startsWith(QLatin1Char('[')) && out.endsWith(QLatin1Char(']'))) {
        out = out.mid(1, out.size() - 2);
    }
    return out.isEmpty() ? QStringLiteral("Ungrouped") : out;
}

QString EmulatorModel::profileEntry(const QString &group, const QString &key, const QString &description)
{
    QStringList parts;
    if (!group.trimmed().isEmpty()) {
        parts.append(group.trimmed());
    }
    if (!key.trimmed().isEmpty()) {
        parts.append(QStringLiteral("key=%1").arg(key.trimmed()));
    }
    if (!description.simplified().isEmpty()) {
        parts.append(QStringLiteral("\"%1\"").arg(description.simplified()));
    }
    return parts.join(QLatin1Char(' '));
}

QString EmulatorModel::labelFor(const QString &description, const QString &key, const QString &fallback)
{
    if (!description.trimmed().isEmpty()) {
        return description.trimmed();
    }
    QString out = key.trimmed();
    const int dot = out.lastIndexOf(QLatin1Char('.'));
    if (dot >= 0 && dot + 1 < out.size()) {
        out = out.mid(dot + 1);
    }
    out.replace(QLatin1Char('_'), QLatin1Char(' '));
    if (out.trimmed().isEmpty()) {
        return fallback;
    }
    return out.trimmed();
}

QString EmulatorModel::widgetKindFor(emu::MidiKind kind, const emu::InputBinding &binding)
{
    if (kind == emu::MidiKind::Note || kind == emu::MidiKind::ProgramChange) {
        return QStringLiteral("button");
    }
    if (kind == emu::MidiKind::PitchBend) {
        return QStringLiteral("wheel");
    }
    if (kind == emu::MidiKind::ControlChange) {
        const QString haystack = (binding.key + QLatin1Char(' ') + binding.description).toLower();
        // Endless relative encoders: jog wheels and the browse selector rotate without limits.
        if (haystack.contains(QStringLiteral("jog"))
            || haystack.contains(QStringLiteral("scratch"))
            || haystack.contains(QStringLiteral("platter"))
            || haystack.contains(QStringLiteral("seek"))
            || (haystack.contains(QStringLiteral("browse")) && haystack.contains(QStringLiteral("rotate")))) {
            return QStringLiteral("rotary");
        }
        // An explicit fader/slider type wins over the "rotate" word used for knobs.
        if (haystack.contains(QStringLiteral("fader")) || haystack.contains(QStringLiteral("slider"))
            || haystack.contains(QStringLiteral("crossfader"))) {
            return QStringLiteral("fader");
        }
        // Which presets describe their pitch fader as a playback-speed controller and carry the
        // real 14-bit positions in rateMSB/rateLSB controls.
        if (binding.key.contains(QStringLiteral("rate"), Qt::CaseInsensitive)
            && haystack.contains(QStringLiteral("playback speed"))) {
            return QStringLiteral("fader");
        }
        if (haystack.contains(QStringLiteral("rotate")) || haystack.contains(QStringLiteral("knob"))
            || haystack.contains(QStringLiteral("rotary")) || haystack.contains(QStringLiteral("dial"))) {
            return QStringLiteral("knob");
        }
        const QStringList buttonWords = {
            QStringLiteral("button"), QStringLiteral("trigger"), QStringLiteral("toggle"),
            QStringLiteral("switch"), QStringLiteral("mute"), QStringLiteral("sync"),
            QStringLiteral("play"), QStringLiteral("pause"), QStringLiteral("cue"),
            QStringLiteral("pad"), QStringLiteral("load"), QStringLiteral("loop"),
        };
        if (hasWord(haystack, buttonWords)) {
            return QStringLiteral("button");
        }
        const QStringList faderWords = {
            QStringLiteral("volume"), QStringLiteral("level"), QStringLiteral("tempo"),
            QStringLiteral("pitch"), QStringLiteral("trim"),
        };
        if (hasWord(haystack, faderWords)) {
            return QStringLiteral("fader");
        }
        return QStringLiteral("knob");
    }
    return QStringLiteral("indicator");
}

bool EmulatorModel::horizontalControl(const emu::InputBinding &binding)
{
    const QString haystack = (binding.key + QLatin1Char(' ') + binding.description).toLower();
    return haystack.contains(QStringLiteral("crossfader"))
           || haystack.contains(QStringLiteral("cross-fader"))
           || haystack.contains(QStringLiteral("x-fader"));
}

bool EmulatorModel::channelLevelFader(const emu::InputBinding &binding, const QString &kind)
{
    if (kind != QLatin1String("fader")) {
        return false;
    }
    const QString group = binding.group.trimmed();
    if (!group.startsWith(QLatin1String("[Channel"), Qt::CaseInsensitive)
        || !group.endsWith(QLatin1Char(']'))) {
        return false;
    }
    const QString key = binding.key.trimmed().toLower();
    const QString label = binding.description.trimmed().toLower();
    const QString haystack = key + QLatin1Char(' ') + label;
    if (haystack.contains(QStringLiteral("pitch")) || haystack.contains(QStringLiteral("tempo"))
        || haystack.contains(QStringLiteral("rate")) || haystack.contains(QStringLiteral("pregain"))
        || haystack.contains(QStringLiteral("gain")) || haystack.contains(QStringLiteral("trim"))
        || haystack.contains(QStringLiteral("filter")) || haystack.contains(QStringLiteral("sampler"))) {
        return false;
    }
    return key.contains(QStringLiteral("volume")) || key.contains(QStringLiteral("deckfader"))
           || key.contains(QStringLiteral("channelfader")) || key.contains(QStringLiteral("channellevel"))
           || label.contains(QStringLiteral("channel fader")) || label.contains(QStringLiteral("channelfader"))
           || label.contains(QStringLiteral("channel level")) || label.contains(QStringLiteral("volume fader"))
           || label.contains(QStringLiteral("level fader"));
}

QString EmulatorModel::hexBytes(const QByteArray &bytes)
{
    QStringList parts;
    parts.reserve(bytes.size());
    for (const char byte : bytes) {
        parts.append(QStringLiteral("%1").arg(static_cast<quint8>(byte), 2, 16, QLatin1Char('0')).toUpper());
    }
    return parts.join(QLatin1Char(' '));
}

QString EmulatorModel::addressLabel(const emu::MidiAddress &address)
{
    return address.spelling();
}

bool EmulatorModel::load(const emu::ControllerMapping &mapping,
                         const QString &xmlPath,
                         const QStringList &inputFiles,
                         const QString &imageOverride,
                         const QString &layoutOverride,
                         QString *error)
{
    Q_UNUSED(error);
    m_controllerName = mapping.name;
    m_controllerId = mapping.controllerId;
    m_controllerAuthor = mapping.author;
    m_controllerDescription = mapping.description;
    m_manual = mapping.manual;
    m_sourceFiles = inputFiles.join(QStringLiteral(", "));
    if (m_sourceFiles.isEmpty()) {
        m_sourceFiles = xmlPath;
    }
    m_warnings = mapping.warnings;
    m_inputCount = static_cast<int>(mapping.inputs.size());
    m_outputCount = static_cast<int>(mapping.outputs.size());

    m_imageSource.clear();
    if (!imageOverride.isEmpty()) {
        const QFileInfo info(imageOverride);
        if (info.exists() && info.isFile()) {
            m_imageSource = QUrl::fromLocalFile(info.absoluteFilePath()).toString();
            m_imageHint = QStringLiteral("picture supplied with --image");
        } else {
            m_imageHint = QStringLiteral("image file not found: %1").arg(imageOverride);
        }
    } else {
        const QStringList extensions = {
            QStringLiteral("svg"), QStringLiteral("png"), QStringLiteral("jpg"), QStringLiteral("jpeg"),
        };
        const QStringList candidates = emu::candidateImageKeys(mapping);
        for (const QString &key : candidates) {
            for (const QString &extension : extensions) {
                const QString resource = QStringLiteral(":/controller-images/%1.%2").arg(key, extension);
                if (QFile::exists(resource)) {
                    m_imageSource = QStringLiteral("qrc:/controller-images/%1.%2").arg(key, extension);
                    m_imageHint = QStringLiteral("Mixxx manual picture, fetched at build time");
                    break;
                }
            }
            if (!m_imageSource.isEmpty()) {
                break;
            }
        }
        if (m_imageSource.isEmpty()) {
            m_imageHint = QStringLiteral("no picture for %1 in the build-time manifest")
                              .arg(m_controllerName);
        }
    }

    buildRows(mapping);
    m_layoutSource.clear();
    m_layoutApplied = 0;
    if (!layoutOverride.isEmpty()) {
        QFile layoutFile(layoutOverride);
        if (layoutFile.open(QIODevice::ReadOnly)) {
            if (!applyLayoutData(layoutFile.readAll(), layoutOverride)) {
                m_warnings.append(QStringLiteral("layout file %1 is not valid JSON with positions").arg(layoutOverride));
            }
        } else {
            m_warnings.append(QStringLiteral("layout file %1 could not be opened").arg(layoutOverride));
        }
    } else {
        const QStringList keys = emu::candidateImageKeys(mapping);
        for (const QString &key : keys) {
            const QString resource = QStringLiteral(":/layouts/%1.json").arg(key);
            if (QFile::exists(resource)) {
                QFile layoutFile(resource);
                if (layoutFile.open(QIODevice::ReadOnly)) {
                    applyLayoutData(layoutFile.readAll(), resource);
                    break;
                }
            }
        }
    }
    emit imageSourceChanged();
    emit mappingChanged();
    return true;
}

bool EmulatorModel::applyLayoutData(const QByteArray &data, const QString &source)
{
    const QJsonDocument document = QJsonDocument::fromJson(data);
    if (!document.isObject()) {
        return false;
    }
    const QJsonObject positions = document.object().value(QStringLiteral("positions")).toObject();
    if (positions.isEmpty()) {
        return false;
    }
    int applied = 0;
    for (auto it = positions.constBegin(); it != positions.constEnd(); ++it) {
        const auto found = m_indexById.constFind(it.key());
        if (found == m_indexById.constEnd()) {
            continue;
        }
        const QJsonObject box = it.value().toObject();
        Row &row = m_rows[found.value()];
        const double x = box.value(QStringLiteral("x")).toDouble(row.posX);
        const double y = box.value(QStringLiteral("y")).toDouble(row.posY);
        const double w = box.value(QStringLiteral("w")).toDouble(row.posW);
        const double h = box.value(QStringLiteral("h")).toDouble(row.posH);
        row.posW = std::clamp(w, 0.005, 0.5);
        row.posH = std::clamp(h, 0.005, 0.5);
        row.posX = std::clamp(x, 0.0, 1.0 - row.posW);
        row.posY = std::clamp(y, 0.0, 1.0 - row.posH);
        ++applied;
    }
    m_layoutApplied = applied;
    m_layoutSource = source;

    const QJsonArray virtuals = document.object().value(QStringLiteral("virtualControls")).toArray();
    if (!virtuals.isEmpty()) {
        QList<Row> extraRows;
        for (const QJsonValue &value : virtuals) {
            const QJsonObject entry = value.toObject();
            const QString id = entry.value(QStringLiteral("id")).toString();
            if (id.isEmpty() || m_indexById.contains(id)) {
                continue;
            }
            Row row;
            row.id = id;
            row.group = entry.value(QStringLiteral("group")).toString(QStringLiteral("Hardware controls"));
            row.label = entry.value(QStringLiteral("label")).toString(id);
            row.detail = entry.value(QStringLiteral("detail")).toString(QStringLiteral("local control (no MIDI address)"));
            row.address = entry.value(QStringLiteral("address")).toString(QStringLiteral("local"));
            row.kind = entry.value(QStringLiteral("kind")).toString(QStringLiteral("knob"));
            row.local = true;
            row.hasInput = false;
            row.hasOutput = false;
            row.value = 64.0;
            const double x = entry.value(QStringLiteral("x")).toDouble(0.0);
            const double y = entry.value(QStringLiteral("y")).toDouble(0.0);
            const double w = entry.value(QStringLiteral("w")).toDouble(0.03);
            const double h = entry.value(QStringLiteral("h")).toDouble(0.05);
            row.posW = std::clamp(w, 0.005, 0.5);
            row.posH = std::clamp(h, 0.005, 0.5);
            row.posX = std::clamp(x, 0.0, 1.0 - row.posW);
            row.posY = std::clamp(y, 0.0, 1.0 - row.posH);
            row.horizontal = entry.value(QStringLiteral("horizontal")).toBool(false);
            extraRows.append(row);
        }
        if (!extraRows.isEmpty()) {
            const int first = static_cast<int>(m_rows.size());
            beginInsertRows(QModelIndex(), first, first + static_cast<int>(extraRows.size()) - 1);
            for (const Row &row : extraRows) {
                const int index = static_cast<int>(m_rows.size());
                m_indexById.insert(row.id, index);
                m_rows.append(row);
            }
            endInsertRows();
        }
    }
    markShadowedRows(true);
    return applied > 0;
}

void EmulatorModel::buildRows(const emu::ControllerMapping &mapping)
{
    beginResetModel();
    m_rows.clear();
    m_indexById.clear();
    m_rowsByAddress.clear();
    m_dynamicOutputCount = 0;

    QList<Row> elements;
    QHash<QString, int> elementIndex;
    QHash<QString, int> outputOnlyIndex;

    // Pair 14-bit MSB/LSB controls that share the same profile group+key. Script-combined pairs
    // carry the half in the key suffix (...MSB/...LSB), so strip it before comparing.
    const auto pairKeyFor = [](const emu::InputBinding &binding) {
        QString key = binding.key.trimmed();
        if (key.endsWith(QLatin1String("msb"), Qt::CaseInsensitive)
            || key.endsWith(QLatin1String("lsb"), Qt::CaseInsensitive)) {
            key.chop(3);
        }
        return binding.group.trimmed() + QLatin1Char('\n') + key;
    };
    QHash<QString, QString> msbByKey;
    QHash<QString, QString> lsbByKey;
    for (const emu::InputBinding &binding : mapping.inputs) {
        const emu::MidiAddress addr = emu::addressOf(binding.status, binding.midino);
        if (!addr.valid) {
            continue;
        }
        const QString pairKey = pairKeyFor(binding);
        if (binding.fourteenBitMsb) {
            msbByKey.insert(pairKey, addr.key());
        }
        if (binding.fourteenBitLsb) {
            lsbByKey.insert(pairKey, addr.key());
        }
    }

    for (const emu::InputBinding &binding : mapping.inputs) {
        const emu::MidiAddress address = emu::addressOf(binding.status, binding.midino);
        if (!address.valid) {
            continue;
        }
        const QString key = address.key();
        const auto existing = elementIndex.constFind(key);
        const QString entry = profileEntry(binding.group, binding.key, binding.description);
        if (existing != elementIndex.constEnd()) {
            Row &row = elements[*existing];
            const QString extra = binding.key + QStringLiteral(" ") + cleanGroup(binding.group);
            if (!row.detail.contains(extra)) {
                row.detail += QStringLiteral(" · ") + extra;
            }
            if (!entry.isEmpty() && !row.inputProfile.contains(entry)) {
                row.inputProfile.append(entry);
            }
            row.fourteenBitMsb = row.fourteenBitMsb || binding.fourteenBitMsb;
            row.fourteenBitLsb = row.fourteenBitLsb || binding.fourteenBitLsb;
            continue;
        }
        Row row;
        row.id = key;
        row.group = cleanGroup(binding.group);
        row.address = addressLabel(address);
        row.midiKind = address.kind;
        row.channel = address.channel;
        row.number = address.number;
        row.hasInput = true;
        row.kind = widgetKindFor(address.kind, binding);
        row.horizontal = horizontalControl(binding);
        row.fourteenBitMsb = binding.fourteenBitMsb;
        row.fourteenBitLsb = binding.fourteenBitLsb;
        const QString pairKey = pairKeyFor(binding);
        if (binding.fourteenBitLsb) {
            row.pairAddress = msbByKey.value(pairKey);
        } else if (binding.fourteenBitMsb) {
            row.pairAddress = lsbByKey.value(pairKey);
        }
        if (row.pairAddress == row.id) {
            row.pairAddress.clear();
        }
        row.label = labelFor(binding.description, binding.key, row.address);
        row.detail = binding.key.isEmpty()
                         ? row.address
                         : QStringLiteral("%1 · %2").arg(binding.key, row.address);
        if (!entry.isEmpty()) {
            row.inputProfile.append(entry);
        }
        if (address.kind == emu::MidiKind::ControlChange) {
            // Channel level faders start closed at the bottom; neutral pots/pitch/crossfader start centred.
            row.value = channelLevelFader(binding, row.kind) ? 0.0 : 64.0;
        } else if (address.kind == emu::MidiKind::PitchBend) {
            row.value = 0.0;
        }
        elementIndex.insert(key, static_cast<int>(elements.size()));
        elements.append(row);
    }

    const auto applyOutputMeta = [](const emu::OutputBinding &binding, Row &row) {
        if (binding.onValue >= 0) {
            row.outputOn = binding.onValue;
        }
        if (binding.offValue >= 0) {
            row.outputOff = binding.offValue;
        }
        if (binding.minimum >= 0.0) {
            row.outputMinimum = binding.minimum;
        }
        const QString outputKey = binding.key.trimmed().toLower();
        if (outputKey == QLatin1String("vu_meter") || outputKey == QLatin1String("peak_indicator")) {
            row.levelMeter = true;
        }
        if (outputKey == QLatin1String("peak_indicator")) {
            row.peakMeter = true;
        }
    };

    for (const emu::OutputBinding &binding : mapping.outputs) {
        const emu::MidiAddress address = emu::addressOf(binding.status, binding.midino);
        if (!address.valid) {
            continue;
        }
        const QString key = address.key();
        const QString entry = profileEntry(binding.group, binding.key, binding.description);
        const auto input = elementIndex.constFind(key);
        if (input != elementIndex.constEnd()) {
            Row &row = elements[*input];
            if (!entry.isEmpty() && !row.outputProfile.contains(entry)) {
                row.outputProfile.append(entry);
            }
            row.hasOutput = true;
            applyOutputMeta(binding, row);
            continue;
        }
        if (outputOnlyIndex.contains(key)) {
            Row &row = elements[outputOnlyIndex.value(key)];
            if (!entry.isEmpty() && !row.outputProfile.contains(entry)) {
                row.outputProfile.append(entry);
            }
            applyOutputMeta(binding, row);
            continue;
        }
        Row row;
        row.id = key;
        row.group = cleanGroup(binding.group);
        row.address = addressLabel(address);
        row.midiKind = address.kind;
        row.channel = address.channel;
        row.number = address.number;
        row.hasOutput = true;
        row.kind = QStringLiteral("indicator");
        row.label = labelFor(binding.description, binding.key, row.address);
        row.detail = binding.key.isEmpty()
                         ? row.address
                         : QStringLiteral("%1 · %2").arg(binding.key, row.address);
        if (!entry.isEmpty()) {
            row.outputProfile.append(entry);
        }
        applyOutputMeta(binding, row);
        outputOnlyIndex.insert(key, static_cast<int>(elements.size()));
        elements.append(row);
    }

    QStringList groupOrder;
    for (const Row &row : elements) {
        if (!groupOrder.contains(row.group)) {
            groupOrder.append(row.group);
        }
    }

    QList<Row> ordered;
    for (const QString &group : groupOrder) {
        for (const Row &row : elements) {
            if (row.group == group) {
                ordered.append(row);
            }
        }
    }
    assignLayout(ordered);

    m_rows = ordered;
    for (int index = 0; index < m_rows.size(); ++index) {
        const Row &row = m_rows.at(index);
        if (!row.header) {
            m_indexById.insert(row.id, index);
            m_rowsByAddress[row.id].append(index);
        }
    }
    markShadowedRows(false);
    endResetModel();
}

void EmulatorModel::assignLayout(QList<Row> &rows)
{
    if (rows.isEmpty()) {
        return;
    }
    QStringList groups;
    for (const Row &row : rows) {
        if (!groups.contains(row.group)) {
            groups.append(row.group);
        }
    }
    const int groupCount = groups.size();
    int columns = 1;
    int groupRows = 1;
    if (groupCount == 2) {
        columns = 2;
    } else if (groupCount == 3) {
        columns = 3;
    } else if (groupCount == 4) {
        columns = 2;
        groupRows = 2;
    } else if (groupCount > 4) {
        columns = 3;
        groupRows = (groupCount + 2) / 3;
    }

    QHash<QString, QList<int>> indicesByGroup;
    for (int index = 0; index < rows.size(); ++index) {
        indicesByGroup[rows.at(index).group].append(index);
    }

    for (int groupIndex = 0; groupIndex < groupCount; ++groupIndex) {
        const QString group = groups.at(groupIndex);
        const QList<int> indices = indicesByGroup.value(group);
        const int count = static_cast<int>(indices.size());
        if (count == 0) {
            continue;
        }
        const double cellX = static_cast<double>(groupIndex % columns) / columns;
        const double cellY = static_cast<double>(groupIndex / columns) / groupRows;
        const double cellW = 1.0 / columns;
        const double cellH = 1.0 / groupRows;
        const int elementColumns = count <= 1
            ? 1
            : std::max(1, static_cast<int>(std::ceil(std::sqrt(count * 1.35))));
        const int elementRows = (count + elementColumns - 1) / elementColumns;
        for (int element = 0; element < count; ++element) {
            const int column = element % elementColumns;
            const int rowIndex = element / elementColumns;
            const double w = cellW / elementColumns;
            const double h = cellH / elementRows;
            Row &row = rows[indices.at(element)];
            row.posX = cellX + column * w + w * 0.06;
            row.posY = cellY + rowIndex * h + h * 0.08;
            row.posW = w * 0.88;
            row.posH = h * 0.84;
        }
    }
}

void EmulatorModel::markShadowedRows(bool notify)
{
    const double epsilon = 1e-4;
    const auto sameBox = [epsilon](const Row &a, const Row &b) {
        return std::abs(a.posX - b.posX) < epsilon && std::abs(a.posY - b.posY) < epsilon
               && std::abs(a.posW - b.posW) < epsilon && std::abs(a.posH - b.posH) < epsilon;
    };
    const auto paired = [](const Row &a, const Row &b) {
        return (!a.pairAddress.isEmpty() && (a.pairAddress == b.id || b.pairAddress == a.id));
    };
    for (Row &row : m_rows) {
        row.shadowed = false;
        row.longPressId.clear();
        row.touchId.clear();
    }

    // Rows sharing a hotspot are alternate layers of one physical control (Shift notes, hotcue
    // clear notes, the jog's jog/scratch/touch messages). Pick one primary per box: a relative
    // rotary wins over wrapper buttons, because the jog wheel carries several CC/note messages
    // and the wheel itself must stay draggable.
    QList<QList<int>> groups;
    for (int i = 0; i < m_rows.size(); ++i) {
        if (m_rows.at(i).header) {
            continue;
        }
        bool placed = false;
        for (QList<int> &group : groups) {
            if (sameBox(m_rows.at(i), m_rows.at(group.first()))) {
                group.append(i);
                placed = true;
                break;
            }
        }
        if (!placed) {
            groups.append(QList<int>{i});
        }
    }

    for (const QList<int> &group : groups) {
        if (group.size() < 2) {
            continue;
        }
        int primaryIndex = group.first();
        bool foundRotary = false;
        for (const int index : group) {
            const Row &candidate = m_rows.at(index);
            if (candidate.hasInput && candidate.kind == QLatin1String("rotary")) {
                primaryIndex = index;
                foundRotary = true;
                break;
            }
        }
        if (!foundRotary) {
            for (const int index : group) {
                if (m_rows.at(index).hasInput) {
                    primaryIndex = index;
                    break;
                }
            }
        }
        Row &primary = m_rows[primaryIndex];
        const QString primaryText = (primary.label + QLatin1Char(' ') + primary.detail).toLower();
        for (const int index : group) {
            if (index == primaryIndex) {
                continue;
            }
            Row &row = m_rows[index];
            if (paired(row, primary)) {
                continue;
            }
            row.shadowed = true;
            const QString haystack = (row.label + QLatin1Char(' ') + row.detail).toLower();
            const bool longPress = haystack.contains(QStringLiteral("long press"))
                                   || haystack.contains(QStringLiteral("longpress"))
                                   || haystack.contains(QStringLiteral("long-press"));
            if (longPress && primary.hasInput && primary.kind == QLatin1String("button")
                && primary.longPressId.isEmpty()) {
                primary.longPressId = row.id;
            }
            const bool touchWord = haystack.contains(QStringLiteral("touch"));
            const bool platterWord = haystack.contains(QStringLiteral("jog"))
                                     || haystack.contains(QStringLiteral("platter"))
                                     || haystack.contains(QStringLiteral("scratch"))
                                     || primaryText.contains(QStringLiteral("jog"))
                                     || primaryText.contains(QStringLiteral("platter"))
                                     || primaryText.contains(QStringLiteral("scratch"));
            if (touchWord && platterWord && primary.hasInput
                && primary.kind == QLatin1String("rotary") && row.hasInput
                && row.kind == QLatin1String("button") && primary.touchId.isEmpty()) {
                primary.touchId = row.id;
            }
        }
    }

    if (notify && !m_rows.isEmpty()) {
        emit dataChanged(index(0), index(static_cast<int>(m_rows.size()) - 1), {ShadowedRole});
    }
}

void EmulatorModel::setPortStatus(const QString &status)
{
    if (m_portStatus == status) {
        return;
    }
    m_portStatus = status;
    emit portStatusChanged();
}

bool EmulatorModel::startMidi(bool enabled, const QString &portOverride, QString *error)
{
    if (m_midi == nullptr) {
        m_midi = new AlsaMidi(this);
        connect(m_midi, &AlsaMidi::received, this, [this](const QByteArray &message) {
            receiveMidi(message);
        });
    }
    if (!enabled) {
        m_portName.clear();
        setPortStatus(QStringLiteral("offline (MIDI disabled)"));
        return true;
    }

    const QString clientName = m_controllerName.isEmpty() ? QStringLiteral("Hauler DJ Emu") : m_controllerName;
    const QString portName = portOverride.trimmed().isEmpty() ? clientName : portOverride.trimmed();
    QString openError;
    if (!m_midi->open(clientName, portName, &openError)) {
        m_portName.clear();
        setPortStatus(QStringLiteral("offline: %1").arg(openError));
        if (error != nullptr) {
            *error = openError;
        }
        return false;
    }
    m_portName = portName;
    setPortStatus(QStringLiteral("ready: %1").arg(portName));
    return true;
}

void EmulatorModel::updateRow(int index, const QList<int> &roles)
{
    if (index < 0 || index >= m_rows.size()) {
        return;
    }
    const QModelIndex modelIndex = this->index(index, 0);
    emit dataChanged(modelIndex, modelIndex, roles);
}

void EmulatorModel::logMidi(const char *direction, const QByteArray &message) const
{
    if (message.isEmpty()) {
        return;
    }
    const quint8 status = static_cast<quint8>(message.at(0));
    const quint8 high = status & 0xf0;
    const int channel = (status & 0x0f) + 1;
    const quint8 d1 = message.size() > 1 ? static_cast<quint8>(message.at(1)) & 0x7f : 0;
    const quint8 d2 = message.size() > 2 ? static_cast<quint8>(message.at(2)) & 0x7f : 0;

    QString decoded;
    QString profile;
    const bool incoming = qstrcmp(direction, "RX") == 0;
    if (status == 0xf0) {
        decoded = QStringLiteral("SysEx (%1 bytes)").arg(message.size());
    } else if (high == 0x80) {
        decoded = QStringLiteral("Note Off  ch%1  note %2 (0x%3)  vel %4")
                      .arg(channel).arg(d1).arg(d1, 2, 16, QLatin1Char('0')).arg(d2);
    } else if (high == 0x90) {
        decoded = QStringLiteral("Note On   ch%1  note %2 (0x%3)  vel %4")
                      .arg(channel).arg(d1).arg(d1, 2, 16, QLatin1Char('0')).arg(d2);
    } else if (high == 0xa0) {
        decoded = QStringLiteral("Poly AT   ch%1  note %2  pressure %3").arg(channel).arg(d1).arg(d2);
    } else if (high == 0xb0) {
        decoded = QStringLiteral("CC        ch%1  cc %2 (0x%3)  value %4")
                      .arg(channel).arg(d1).arg(d1, 2, 16, QLatin1Char('0')).arg(d2);
    } else if (high == 0xc0) {
        decoded = QStringLiteral("Program   ch%1  program %2").arg(channel).arg(d1);
    } else if (high == 0xe0) {
        const int raw = (static_cast<int>(d2) << 7) | static_cast<int>(d1);
        decoded = QStringLiteral("PitchBend ch%1  value %2 (raw %3)")
                      .arg(channel).arg(raw - 8192).arg(raw);
    } else if (high == 0xd0) {
        decoded = QStringLiteral("Chan AT   ch%1  pressure %2").arg(channel).arg(d1);
    } else {
        decoded = QStringLiteral("status 0x%1").arg(status, 2, 16, QLatin1Char('0'));
    }

    if (status != 0xf0) {
        const emu::MidiAddress address = emu::addressOf(status, d1);
        if (address.valid) {
            const auto found = m_indexById.constFind(address.key());
            if (found != m_indexById.constEnd()) {
                const Row &row = m_rows.at(found.value());
                QStringList entries = incoming ? row.outputProfile : row.inputProfile;
                if (entries.isEmpty()) {
                    entries = incoming ? row.inputProfile : row.outputProfile;
                }
                if (!entries.isEmpty()) {
                    profile = entries.join(QStringLiteral("  ;  "));
                } else if (!row.local) {
                    profile = QStringLiteral("[%1] %2").arg(row.group, row.label);
                }
                if (!row.pairAddress.isEmpty()) {
                    const auto partnerIt = m_indexById.constFind(row.pairAddress);
                    if (partnerIt != m_indexById.constEnd()) {
                        const Row &partner = m_rows.at(partnerIt.value());
                        profile += QStringLiteral("  [14-bit pair: ch%1.cc.%2 <-> ch%1.cc.%3]")
                                       .arg(row.channel + 1)
                                       .arg(row.number)
                                       .arg(partner.number);
                    }
                }
            }
            if (profile.isEmpty()) {
                profile = incoming ? QStringLiteral("no matching <output> in profile")
                                   : QStringLiteral("no matching <control> in profile");
            }
        }
    } else {
        profile = QStringLiteral("SysEx (shared/broadcast address, see profile outputs)");
    }

    std::fprintf(stderr, "MIDI %s %s  %s", direction, qPrintable(hexBytes(message)), qPrintable(decoded));
    if (!profile.isEmpty()) {
        std::fprintf(stderr, "  =>  %s", qPrintable(profile));
    }
    std::fprintf(stderr, "\n");
    std::fflush(stderr);
}

void EmulatorModel::noteOutgoing(const QByteArray &message)
{
    ++m_sentCount;
    m_lastMessage = QStringLiteral("sent: %1").arg(hexBytes(message));
    m_lastDirection = QStringLiteral("sent");
    logMidi("TX", message);
    emit lastMessageChanged();
    emit countersChanged();
    emit outgoing(message);
}

void EmulatorModel::sendBytes(const QByteArray &message)
{
    if (message.isEmpty()) {
        return;
    }
    noteOutgoing(message);
    if (m_midi != nullptr && m_midi->isOpen()) {
        QString sendError;
        if (!m_midi->send(message, &sendError)) {
            setPortStatus(QStringLiteral("error: %1").arg(sendError));
        }
    }
}

void EmulatorModel::sendButtonState(int index, bool down)
{
    Row &row = m_rows[index];
    const quint8 channel = static_cast<quint8>(row.channel & 0x0f);
    const quint8 number = static_cast<quint8>(row.number & 0x7f);
    if (row.midiKind == emu::MidiKind::Note) {
        QByteArray message;
        if (down) {
            message.append(static_cast<char>(0x90 | channel));
            message.append(static_cast<char>(number));
            message.append(static_cast<char>(127));
        } else {
            message.append(static_cast<char>(0x80 | channel));
            message.append(static_cast<char>(number));
            message.append(static_cast<char>(0));
        }
        sendBytes(message);
    } else if (row.midiKind == emu::MidiKind::ProgramChange) {
        if (down) {
            QByteArray message;
            message.append(static_cast<char>(0xc0 | channel));
            message.append(static_cast<char>(number));
            sendBytes(message);
        }
    } else if (row.midiKind == emu::MidiKind::ControlChange) {
        QByteArray message;
        message.append(static_cast<char>(0xb0 | channel));
        message.append(static_cast<char>(number));
        message.append(static_cast<char>(down ? 127 : 0));
        sendBytes(message);
    }

    row.pressed = down;
    row.value = down ? 1.0 : 0.0;
    updateRow(index, {PressedRole, ValueRole});
}

void EmulatorModel::press(const QString &id, bool down)
{
    const auto found = m_indexById.constFind(id);
    if (found == m_indexById.constEnd()) {
        return;
    }
    const int index = found.value();
    Row &row = m_rows[index];
    if (row.header || !row.hasInput || row.kind != QLatin1String("button")) {
        return;
    }

    // A button with a long-press alternate waits for the hold threshold. A short click emits the
    // normal note on release; holding past the threshold emits the alternate note and suppresses
    // the short one, the way the DDJ-400/FLX4 MASTER/BEAT SYNC button sends different notes.
    if (!row.longPressId.isEmpty()) {
        if (down) {
            if (row.buttonHeld) {
                return;
            }
            row.buttonHeld = true;
            row.longPressFired = false;
            row.pressed = true;
            row.value = 1.0;
            updateRow(index, {PressedRole, ValueRole});
            if (QTimer *old = m_longPressTimers.take(index)) {
                old->stop();
                old->deleteLater();
            }
            auto *timer = new QTimer(this);
            timer->setSingleShot(true);
            connect(timer, &QTimer::timeout, this, [this, index]() {
                if (index < 0 || index >= m_rows.size()) {
                    return;
                }
                Row &held = m_rows[index];
                if (!held.buttonHeld || held.longPressFired || held.longPressId.isEmpty()) {
                    return;
                }
                const auto target = m_indexById.constFind(held.longPressId);
                if (target == m_indexById.constEnd()) {
                    return;
                }
                held.longPressFired = true;
                sendButtonState(target.value(), true);
            });
            m_longPressTimers.insert(index, timer);
            timer->start(LongPressMs);
        } else {
            if (!row.buttonHeld) {
                return;
            }
            if (QTimer *timer = m_longPressTimers.take(index)) {
                timer->stop();
                timer->deleteLater();
            }
            const bool fired = row.longPressFired;
            const QString alternate = row.longPressId;
            row.buttonHeld = false;
            row.longPressFired = false;
            if (fired) {
                const auto target = m_indexById.constFind(alternate);
                if (target != m_indexById.constEnd()) {
                    sendButtonState(target.value(), false);
                }
                row.pressed = false;
                row.value = 0.0;
                updateRow(index, {PressedRole, ValueRole});
            } else {
                sendButtonState(index, true);
                sendButtonState(index, false);
            }
        }
        return;
    }

    sendButtonState(index, down);
}

void EmulatorModel::setValue(const QString &id, double value)
{
    const auto found = m_indexById.constFind(id);
    if (found == m_indexById.constEnd()) {
        return;
    }
    const int index = found.value();
    Row &row = m_rows[index];
    if (row.header) {
        return;
    }
    if (row.local) {
        row.value = std::clamp(value, 0.0, 127.0);
        updateRow(index, {ValueRole});
        return;
    }
    if (!row.hasInput) {
        return;
    }
    const quint8 channel = static_cast<quint8>(row.channel & 0x0f);
    if (row.midiKind == emu::MidiKind::ControlChange) {
        const int clamped = std::clamp(static_cast<int>(std::lround(value)), 0, 127);
        const auto partnerIt = row.pairAddress.isEmpty() ? m_indexById.constEnd()
                                                         : m_indexById.constFind(row.pairAddress);
        const int partnerIndex = partnerIt == m_indexById.constEnd() ? -1 : partnerIt.value();
        if (!row.pairAddress.isEmpty() && partnerIndex >= 0) {
            Row &partner = m_rows[partnerIndex];
            const int scaled = std::clamp(static_cast<int>(std::lround((clamped / 127.0) * 16383.0)), 0, 16383);
            const int msb = (scaled >> 7) & 0x7f;
            const int lsb = scaled & 0x7f;
            const int msbNumber = row.fourteenBitMsb ? row.number : partner.number;
            const int lsbNumber = row.fourteenBitLsb ? row.number : partner.number;
            row.value = static_cast<double>(clamped);
            partner.value = static_cast<double>(clamped);
            for (const int number : {msbNumber, lsbNumber}) {
                const int data = number == msbNumber ? msb : lsb;
                QByteArray message;
                message.append(static_cast<char>(0xb0 | channel));
                message.append(static_cast<char>(number & 0x7f));
                message.append(static_cast<char>(data));
                sendBytes(message);
            }
            updateRow(index, {ValueRole});
            updateRow(partnerIndex, {ValueRole});
        } else {
            row.value = static_cast<double>(clamped);
            QByteArray message;
            message.append(static_cast<char>(0xb0 | channel));
            message.append(static_cast<char>(row.number & 0x7f));
            message.append(static_cast<char>(clamped));
            sendBytes(message);
            updateRow(index, {ValueRole});
        }
    } else if (row.midiKind == emu::MidiKind::PitchBend) {
        const int clamped = std::clamp(static_cast<int>(std::lround(value)), -8192, 8191);
        row.value = static_cast<double>(clamped);
        const int raw = clamped + 8192;
        QByteArray message;
        message.append(static_cast<char>(0xe0 | channel));
        message.append(static_cast<char>(raw & 0x7f));
        message.append(static_cast<char>((raw >> 7) & 0x7f));
        sendBytes(message);
        updateRow(index, {ValueRole});
    }
}

void EmulatorModel::touch(const QString &id, bool down)
{
    const auto found = m_indexById.constFind(id);
    if (found == m_indexById.constEnd()) {
        return;
    }
    const Row &row = m_rows.at(found.value());
    if (row.touchId.isEmpty()) {
        return;
    }
    const auto target = m_indexById.constFind(row.touchId);
    if (target == m_indexById.constEnd()) {
        return;
    }
    const int touchIndex = target.value();
    if (touchIndex < 0 || touchIndex >= m_rows.size()) {
        return;
    }
    const Row &touchRow = m_rows.at(touchIndex);
    if (!touchRow.hasInput || touchRow.kind != QLatin1String("button")) {
        return;
    }
    sendButtonState(touchIndex, down);
}

void EmulatorModel::rotate(const QString &id, double delta)
{
    const auto found = m_indexById.constFind(id);
    if (found == m_indexById.constEnd()) {
        return;
    }
    const int index = found.value();
    const Row &row = m_rows.at(index);
    if (row.header || !row.hasInput || row.midiKind != emu::MidiKind::ControlChange) {
        return;
    }
    const quint8 channel = static_cast<quint8>(row.channel & 0x0f);
    const int ticks = static_cast<int>(std::lround(delta));
    int raw = 64;
    if (ticks > 0) {
        raw = std::clamp(ticks, 1, 63);
    } else if (ticks < 0) {
        raw = std::clamp(128 + ticks, 65, 127);
    }
    QByteArray message;
    message.append(static_cast<char>(0xb0 | channel));
    message.append(static_cast<char>(row.number & 0x7f));
    message.append(static_cast<char>(raw));
    sendBytes(message);
}

int EmulatorModel::ensureIndicator(const emu::MidiAddress &address, const QString &label)
{
    const QString key = address.key();
    const auto existing = m_indexById.constFind(key);
    if (existing != m_indexById.constEnd()) {
        return existing.value();
    }

    Row row;
    row.id = key;
    row.group = QStringLiteral("Live MIDI output");
    row.address = addressLabel(address);
    row.midiKind = address.kind;
    row.channel = address.channel;
    row.number = address.number;
    row.hasOutput = true;
    row.kind = QStringLiteral("indicator");
    row.label = label.isEmpty() ? row.address : label;
    row.detail = QStringLiteral("dynamic · %1").arg(row.address);
    const int slot = m_dynamicOutputCount++;
    row.posX = 0.02 + (slot % 12) * 0.079;
    row.posY = 0.90;
    row.posW = 0.07;
    row.posH = 0.08;
    const int index = static_cast<int>(m_rows.size());
    beginInsertRows(QModelIndex(), index, index);
    m_rows.append(row);
    endInsertRows();
    m_indexById.insert(key, index);
    m_rowsByAddress[key].append(index);
    return index;
}

QString EmulatorModel::hardwareDefaultColour(const emu::MidiAddress &address) const
{
    const QString identity = (m_controllerName + QLatin1Char(' ') + m_controllerId + QLatin1Char(' ')
                              + m_manual)
                                 .toLower();
    const bool ddj200 = identity.contains(QStringLiteral("ddj-200"))
                        || identity.contains(QStringLiteral("ddj 200"))
                        || identity.contains(QStringLiteral("ddj200"));
    const bool ddj400 = identity.contains(QStringLiteral("ddj-400"))
                        || identity.contains(QStringLiteral("ddj 400"))
                        || identity.contains(QStringLiteral("ddj400"));
    const bool flx4 = identity.contains(QStringLiteral("flx4"));
    if (!ddj200 && !ddj400 && !flx4) {
        return QStringLiteral("#FFCC44");
    }

    const QString padColour = flx4 ? QStringLiteral("#FFB000") : QStringLiteral("#FF3B30");
    const QString playColour = QStringLiteral("#3DDC5A");
    const QString cueColour = QStringLiteral("#FFB000");
    const auto found = m_rowsByAddress.constFind(address.key());
    if (found == m_rowsByAddress.constEnd()) {
        return QStringLiteral("#FFCC44");
    }
    for (const int index : found.value()) {
        if (index < 0 || index >= m_rows.size()) {
            continue;
        }
        const Row &row = m_rows.at(index);
        const QString label = row.label.trimmed().toLower();
        if (label.startsWith(QStringLiteral("pad ")) || label.startsWith(QStringLiteral("hotcue "))) {
            return padColour;
        }
        if (label.contains(QStringLiteral("play/pause"))
            || label.contains(QStringLiteral("play button"))) {
            return playColour;
        }
        if (label.startsWith(QStringLiteral("cue ")) || label.contains(QStringLiteral("cue button"))
            || label.contains(QStringLiteral("headphone cue"))
            || label.contains(QStringLiteral("headphone listen"))) {
            return cueColour;
        }
    }
    return QStringLiteral("#FFCC44");
}

void EmulatorModel::applyOutput(const emu::MidiAddress &address, double lit, const QString &colour, int raw)
{
    if (!address.valid) {
        return;
    }
    const QString key = address.key();
    QList<int> indices = m_rowsByAddress.value(key);
    if (indices.isEmpty()) {
        indices.append(ensureIndicator(address, addressLabel(address)));
    }
    for (const int index : indices) {
        Row &row = m_rows[index];
        double shownLit = std::clamp(lit, 0.0, 1.0);
        QString shownColour = colour;
        if (row.levelMeter) {
            // Numeric level lamps (midi.lights...vu_*) send 0..127 on every segment; the XML
            // <minimum> thresholds turn them back into a bar: each LED is on once its step is reached.
            const double threshold = row.outputMinimum >= 0.0 ? row.outputMinimum : 0.0;
            const bool on = shownLit > 0.0 && shownLit + 1e-6 >= threshold;
            shownLit = on ? 1.0 : 0.0;
            if (!on) {
                shownColour = QStringLiteral("#262626");
            } else if (row.peakMeter || threshold >= 0.85) {
                shownColour = QStringLiteral("#ff5544");
            } else if (threshold >= 0.5) {
                shownColour = QStringLiteral("#ffcc44");
            } else {
                shownColour = QStringLiteral("#5fd36b");
            }
        }
        row.lit = shownLit;
        row.colour = shownColour;
        row.lastOutput = raw;
        if (row.kind == QLatin1String("indicator")) {
            row.value = row.lit;
        }
        updateRow(index, {LitRole, ColourRole, LastOutputRole, ValueRole});
    }
}

void EmulatorModel::applySysex(const QByteArray &message)
{
    const auto byte = [&message](int index) -> int {
        return index < message.size() ? static_cast<quint8>(message.at(index)) : -1;
    };
    int note = -1;
    int r = 0;
    int g = 0;
    int b = 0;
    if (message.size() >= 12 && byte(0) == 0xf0 && byte(1) == 0x00 && byte(2) == 0x20
        && byte(3) == 0x29 && byte(4) == 0x02 && byte(5) == 0x18 && byte(6) == 0x0b
        && byte(11) == 0xf7) {
        // Novation Launchpad MK2 / Pro: F0 00 20 29 02 18 0B <note> <r> <g> <b> F7
        note = byte(7);
        r = byte(8);
        g = byte(9);
        b = byte(10);
    } else if (message.size() >= 13 && byte(0) == 0xf0 && byte(1) == 0x00 && byte(2) == 0x20
               && byte(3) == 0x29 && byte(4) == 0x02 && byte(5) == 0x0d && byte(6) == 0x03
               && byte(7) == 0x03 && byte(12) == 0xf7) {
        // Novation Launchpad Mini MK3: F0 00 20 29 02 0D 03 03 <note> <r> <g> <b> F7
        note = byte(8);
        r = byte(9);
        g = byte(10);
        b = byte(11);
    }
    if (note < 0) {
        return;
    }

    const auto expand = [](int value) { return (value * 255 + 63) / 127; };
    const int red = expand(r);
    const int green = expand(g);
    const int blue = expand(b);
    const bool on = r != 0 || g != 0 || b != 0;
    const QString colour = on
        ? QStringLiteral("#%1%2%3")
              .arg(red, 2, 16, QLatin1Char('0'))
              .arg(green, 2, 16, QLatin1Char('0'))
              .arg(blue, 2, 16, QLatin1Char('0'))
              .toUpper()
        : QStringLiteral("#262626");
    const int brightness = std::max({red, green, blue});

    QList<int> indices;
    for (int index = 0; index < m_rows.size(); ++index) {
        const Row &row = m_rows.at(index);
        if (!row.header && row.midiKind == emu::MidiKind::Note && row.number == note) {
            indices.append(index);
        }
    }
    if (indices.isEmpty()) {
        emu::MidiAddress address;
        address.kind = emu::MidiKind::Note;
        address.channel = 0;
        address.number = note;
        address.valid = true;
        indices.append(ensureIndicator(address, QStringLiteral("Pad %1").arg(note)));
    }
    for (const int index : indices) {
        Row &row = m_rows[index];
        row.lit = on ? static_cast<double>(brightness) / 255.0 : 0.0;
        row.colour = colour;
        row.lastOutput = brightness;
        if (row.kind == QLatin1String("indicator")) {
            row.value = row.lit;
        }
        updateRow(index, {LitRole, ColourRole, LastOutputRole, ValueRole});
    }
}

void EmulatorModel::receiveMidi(const QByteArray &message)
{
    if (message.isEmpty()) {
        return;
    }
    ++m_receivedCount;
    m_lastMessage = QStringLiteral("recv: %1").arg(hexBytes(message));
    m_lastDirection = QStringLiteral("recv");
    logMidi("RX", message);
    emit lastMessageChanged();
    emit countersChanged();

    const quint8 status = static_cast<quint8>(message.at(0));
    if (status == 0xf0) {
        applySysex(message);
        return;
    }
    if (message.size() < 2) {
        return;
    }
    const quint8 high = status & 0xf0;
    const int channel = status & 0x0f;
    const quint8 data1 = static_cast<quint8>(message.at(1)) & 0x7f;
    const double value = message.size() > 2 ? static_cast<double>(static_cast<quint8>(message.at(2)) & 0x7f)
                                            : 0.0;
    if (high == 0x80 || high == 0x90) {
        const bool on = high == 0x90 && value > 0.0;
        const double lit = on ? value / 127.0 : 0.0;
        emu::MidiAddress address;
        address.kind = emu::MidiKind::Note;
        address.channel = channel;
        address.number = data1;
        address.valid = true;
        applyOutput(address, lit,
                    on ? hardwareDefaultColour(address) : QStringLiteral("#262626"),
                    on ? static_cast<int>(value) : 0);
    } else if (high == 0xb0) {
        emu::MidiAddress address;
        address.kind = emu::MidiKind::ControlChange;
        address.channel = channel;
        address.number = data1;
        address.valid = true;
        const bool on = value > 0.0;
        applyOutput(address, on ? value / 127.0 : 0.0,
                    on ? hardwareDefaultColour(address) : QStringLiteral("#262626"),
                    static_cast<int>(value));
    } else if (high == 0xc0) {
        emu::MidiAddress address;
        address.kind = emu::MidiKind::ProgramChange;
        address.channel = channel;
        address.number = data1;
        address.valid = true;
        applyOutput(address, 1.0, QStringLiteral("#66aaff"), data1);
    } else if (high == 0xe0 && message.size() > 2) {
        const quint8 low = static_cast<quint8>(message.at(1)) & 0x7f;
        const quint8 highByte = static_cast<quint8>(message.at(2)) & 0x7f;
        const int raw = ((static_cast<int>(highByte) << 7) | static_cast<int>(low)) - 8192;
        const double lit = static_cast<double>(raw + 8192) / 16383.0;
        emu::MidiAddress address;
        address.kind = emu::MidiKind::PitchBend;
        address.channel = channel;
        address.number = 0;
        address.valid = true;
        applyOutput(address, lit, QStringLiteral("#FFCC44"), raw);
    }
}

QByteArray EmulatorModel::dumpJson() const
{
    QJsonObject root;
    root.insert(QStringLiteral("controller"), m_controllerName);
    root.insert(QStringLiteral("id"), m_controllerId);
    root.insert(QStringLiteral("manual"), m_manual);
    root.insert(QStringLiteral("image"), m_imageSource);
    root.insert(QStringLiteral("imageHint"), m_imageHint);
    root.insert(QStringLiteral("layout"), m_layoutSource);
    root.insert(QStringLiteral("layoutApplied"), m_layoutApplied);
    root.insert(QStringLiteral("sourceFiles"), m_sourceFiles);
    root.insert(QStringLiteral("warnings"), QJsonArray::fromStringList(m_warnings));
    root.insert(QStringLiteral("inputBindings"), m_inputCount);
    root.insert(QStringLiteral("outputBindings"), m_outputCount);
    QJsonArray rows;
    for (const Row &row : m_rows) {
        if (row.header) {
            continue;
        }
        QJsonObject item;
        item.insert(QStringLiteral("id"), row.id);
        item.insert(QStringLiteral("group"), row.group);
        item.insert(QStringLiteral("label"), row.label);
        item.insert(QStringLiteral("kind"), row.kind);
        item.insert(QStringLiteral("address"), row.address);
        item.insert(QStringLiteral("hasInput"), row.hasInput);
        item.insert(QStringLiteral("hasOutput"), row.hasOutput);
        item.insert(QStringLiteral("horizontal"), row.horizontal);
        item.insert(QStringLiteral("localControl"), row.local);
        item.insert(QStringLiteral("value"), row.value);
        item.insert(QStringLiteral("outputOn"), row.outputOn);
        item.insert(QStringLiteral("outputOff"), row.outputOff);
        item.insert(QStringLiteral("shadowed"), row.shadowed);
        item.insert(QStringLiteral("levelMeter"), row.levelMeter);
        item.insert(QStringLiteral("longPress"), row.longPressId);
        item.insert(QStringLiteral("touch"), row.touchId);
        rows.append(item);
    }
    root.insert(QStringLiteral("elements"), rows);
    return QJsonDocument(root).toJson(QJsonDocument::Compact);
}
