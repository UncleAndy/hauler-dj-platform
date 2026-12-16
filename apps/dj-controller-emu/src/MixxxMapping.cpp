#include "MixxxMapping.h"

#include <QFile>
#include <QXmlStreamReader>

namespace emu {

namespace {

int parseNumber(const QString &raw, bool *ok)
{
    const QString text = raw.trimmed();
    if (text.isEmpty()) {
        *ok = false;
        return 0;
    }
    if (text.startsWith(QLatin1String("0x"), Qt::CaseInsensitive)) {
        return text.mid(2).toInt(ok, 16);
    }
    return text.toInt(ok, 10);
}

void parseInfo(QXmlStreamReader &reader, ControllerMapping *mapping)
{
    while (reader.readNextStartElement()) {
        const QStringView name = reader.name();
        if (name == QLatin1String("name")) {
            mapping->name = reader.readElementText().trimmed();
        } else if (name == QLatin1String("author")) {
            mapping->author = reader.readElementText().trimmed();
        } else if (name == QLatin1String("description")) {
            mapping->description = reader.readElementText().trimmed();
        } else if (name == QLatin1String("manual")) {
            mapping->manual = reader.readElementText().trimmed();
        } else if (name == QLatin1String("wiki")) {
            mapping->wiki = reader.readElementText().trimmed();
        } else if (name == QLatin1String("forums")) {
            mapping->forums = reader.readElementText().trimmed();
        } else {
            reader.skipCurrentElement();
        }
    }
}

void parseScriptFiles(QXmlStreamReader &reader, ControllerMapping *mapping)
{
    while (reader.readNextStartElement()) {
        if (reader.name() == QLatin1String("file")) {
            const QString fileName = reader.attributes().value(QLatin1String("filename")).toString().trimmed();
            if (!fileName.isEmpty()) {
                mapping->scriptFiles.append(fileName);
            }
            reader.skipCurrentElement();
        } else {
            reader.skipCurrentElement();
        }
    }
}

void parseControls(QXmlStreamReader &reader, ControllerMapping *mapping, int *skipped)
{
    while (reader.readNextStartElement()) {
        if (reader.name() != QLatin1String("control")) {
            reader.skipCurrentElement();
            continue;
        }
        InputBinding binding;
        while (reader.readNextStartElement()) {
            const QStringView name = reader.name();
            if (name == QLatin1String("group")) {
                binding.group = reader.readElementText().trimmed();
            } else if (name == QLatin1String("key")) {
                binding.key = reader.readElementText().trimmed();
            } else if (name == QLatin1String("description")) {
                binding.description = reader.readElementText().trimmed();
            } else if (name == QLatin1String("status")) {
                bool ok = false;
                const int value = parseNumber(reader.readElementText(), &ok);
                if (ok && value >= 0 && value <= 255) {
                    binding.status = static_cast<quint8>(value);
                }
            } else if (name == QLatin1String("midino")) {
                bool ok = false;
                const int value = parseNumber(reader.readElementText(), &ok);
                if (ok && value >= 0 && value <= 127) {
                    binding.midino = static_cast<quint8>(value);
                }
            } else if (name == QLatin1String("options")) {
                while (reader.readNextStartElement()) {
                    const QStringView option = reader.name();
                    if (option.compare(QLatin1String("script-binding"), Qt::CaseInsensitive) == 0) {
                        binding.scriptBinding = true;
                    } else if (option.compare(QLatin1String("fourteen-bit-msb"), Qt::CaseInsensitive) == 0) {
                        binding.fourteenBitMsb = true;
                    } else if (option.compare(QLatin1String("fourteen-bit-lsb"), Qt::CaseInsensitive) == 0) {
                        binding.fourteenBitLsb = true;
                    }
                    reader.skipCurrentElement();
                }
            } else {
                reader.skipCurrentElement();
            }
        }
        if (!addressOf(binding.status, binding.midino).valid) {
            ++(*skipped);
            continue;
        }
        mapping->inputs.append(binding);
    }
}

// Some presets (Pioneer DDJ-200) combine a 14-bit MSB/LSB pair in their script instead of
// declaring <fourteen-bit-msb/> / <fourteen-bit-lsb/> on both controls. Their control keys
// carry the two halves as ...MSB / ...LSB with the same group and description; pair them so
// one drag still sends both bytes.
void pairScriptFourteenBit(ControllerMapping *mapping)
{
    const auto side = [](const QString &key, QString *base) -> int {
        const QString trimmed = key.trimmed();
        if (trimmed.endsWith(QLatin1String("msb"), Qt::CaseInsensitive)) {
            if (base != nullptr) {
                *base = trimmed.left(trimmed.size() - 3);
            }
            return 1;
        }
        if (trimmed.endsWith(QLatin1String("lsb"), Qt::CaseInsensitive)) {
            if (base != nullptr) {
                *base = trimmed.left(trimmed.size() - 3);
            }
            return 2;
        }
        return 0;
    };
    for (int i = 0; i < mapping->inputs.size(); ++i) {
        InputBinding &a = mapping->inputs[i];
        QString aBase;
        const int aSide = side(a.key, &aBase);
        if (aSide == 0 || a.status < 0xb0 || a.status > 0xbf) {
            continue;
        }
        const int aChannel = a.status & 0x0f;
        for (int j = i + 1; j < mapping->inputs.size(); ++j) {
            InputBinding &b = mapping->inputs[j];
            QString bBase;
            const int bSide = side(b.key, &bBase);
            if (bSide == 0 || bSide == aSide || aBase.compare(bBase, Qt::CaseInsensitive) != 0) {
                continue;
            }
            if (b.status < 0xb0 || b.status > 0xbf || (b.status & 0x0f) != aChannel) {
                continue;
            }
            if (a.group.trimmed() != b.group.trimmed()
                || a.description.trimmed() != b.description.trimmed()) {
                continue;
            }
            if (aSide == 1) {
                a.fourteenBitMsb = true;
                b.fourteenBitLsb = true;
            } else {
                a.fourteenBitLsb = true;
                b.fourteenBitMsb = true;
            }
        }
    }
}

void parseOutputs(QXmlStreamReader &reader, ControllerMapping *mapping, int *skipped)
{
    while (reader.readNextStartElement()) {
        if (reader.name() != QLatin1String("output")) {
            reader.skipCurrentElement();
            continue;
        }
        OutputBinding binding;
        while (reader.readNextStartElement()) {
            const QStringView name = reader.name();
            if (name == QLatin1String("group")) {
                binding.group = reader.readElementText().trimmed();
            } else if (name == QLatin1String("key")) {
                binding.key = reader.readElementText().trimmed();
            } else if (name == QLatin1String("description")) {
                binding.description = reader.readElementText().trimmed();
            } else if (name == QLatin1String("status")) {
                bool ok = false;
                const int value = parseNumber(reader.readElementText(), &ok);
                if (ok && value >= 0 && value <= 255) {
                    binding.status = static_cast<quint8>(value);
                }
            } else if (name == QLatin1String("midino")) {
                bool ok = false;
                const int value = parseNumber(reader.readElementText(), &ok);
                if (ok && value >= 0 && value <= 127) {
                    binding.midino = static_cast<quint8>(value);
                }
            } else if (name == QLatin1String("on")) {
                bool ok = false;
                const int value = parseNumber(reader.readElementText(), &ok);
                if (ok && value >= 0 && value <= 127) {
                    binding.onValue = value;
                }
            } else if (name == QLatin1String("off")) {
                bool ok = false;
                const int value = parseNumber(reader.readElementText(), &ok);
                if (ok && value >= 0 && value <= 127) {
                    binding.offValue = value;
                }
            } else if (name == QLatin1String("minimum")) {
                bool ok = false;
                const double value = reader.readElementText().trimmed().toDouble(&ok);
                if (ok && value >= 0.0 && value <= 1.0) {
                    binding.minimum = value;
                }
            } else {
                reader.skipCurrentElement();
            }
        }
        if (!addressOf(binding.status, binding.midino).valid) {
            ++(*skipped);
            continue;
        }
        mapping->outputs.append(binding);
    }
}

} // namespace

QString normalizedKey(const QString &text)
{
    QString out;
    bool lastUnderscore = true;
    for (const QChar ch : text.trimmed().toLower()) {
        if (ch.isLetterOrNumber()) {
            out.append(ch);
            lastUnderscore = false;
        } else if (!lastUnderscore) {
            out.append(QLatin1Char('_'));
            lastUnderscore = true;
        }
    }
    while (out.endsWith(QLatin1Char('_'))) {
        out.chop(1);
    }
    return out;
}

MidiAddress addressOf(quint8 status, quint8 midino)
{
    MidiAddress address;
    const quint8 high = status & 0xf0;
    const int channel = status & 0x0f;
    const int data = midino & 0x7f;
    switch (high) {
    case 0x80:
    case 0x90:
        address.kind = MidiKind::Note;
        address.channel = channel;
        address.number = data;
        address.valid = true;
        break;
    case 0xb0:
        address.kind = MidiKind::ControlChange;
        address.channel = channel;
        address.number = data;
        address.valid = true;
        break;
    case 0xc0:
        address.kind = MidiKind::ProgramChange;
        address.channel = channel;
        address.number = data;
        address.valid = true;
        break;
    case 0xe0:
        address.kind = MidiKind::PitchBend;
        address.channel = channel;
        address.number = 0;
        address.valid = true;
        break;
    default:
        break;
    }
    return address;
}

QString MidiAddress::spelling() const
{
    if (!valid) {
        return QStringLiteral("unknown");
    }
    const QString prefix = QStringLiteral("midi.ch%1.").arg(channel + 1);
    switch (kind) {
    case MidiKind::Note:
        return prefix + QStringLiteral("note.%1").arg(number);
    case MidiKind::ControlChange:
        return prefix + QStringLiteral("cc.%1").arg(number);
    case MidiKind::ProgramChange:
        return prefix + QStringLiteral("pc.%1").arg(number);
    case MidiKind::PitchBend:
        return prefix + QStringLiteral("pb");
    case MidiKind::Unknown:
        break;
    }
    return QStringLiteral("unknown");
}

QString MidiAddress::key() const
{
    if (!valid) {
        return QStringLiteral("invalid");
    }
    switch (kind) {
    case MidiKind::Note:
        return QStringLiteral("note:%1:%2").arg(channel).arg(number);
    case MidiKind::ControlChange:
        return QStringLiteral("cc:%1:%2").arg(channel).arg(number);
    case MidiKind::ProgramChange:
        return QStringLiteral("pc:%1:%2").arg(channel).arg(number);
    case MidiKind::PitchBend:
        return QStringLiteral("pb:%1:0").arg(channel);
    case MidiKind::Unknown:
        break;
    }
    return QStringLiteral("invalid");
}

bool parseXmlFile(const QString &path, ControllerMapping *mapping, QString *error)
{
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly)) {
        if (error != nullptr) {
            *error = QStringLiteral("cannot open %1: %2").arg(path, file.errorString());
        }
        return false;
    }

    QXmlStreamReader reader(&file);
    if (!reader.readNextStartElement()) {
        if (error != nullptr) {
            *error = QStringLiteral("%1 is not XML").arg(path);
        }
        return false;
    }
    const QStringView root = reader.name();
    if (root != QLatin1String("MixxxMIDIPreset") && root != QLatin1String("MixxxControllerPreset")) {
        if (error != nullptr) {
            *error = QStringLiteral("%1 is not a Mixxx controller preset (root <%2>)")
                         .arg(path, root.toString());
        }
        return false;
    }

    int skippedInputs = 0;
    int skippedOutputs = 0;
    while (reader.readNextStartElement()) {
        if (reader.name() == QLatin1String("info")) {
            parseInfo(reader, mapping);
        } else if (reader.name() == QLatin1String("controller")) {
            mapping->controllerId = reader.attributes().value(QLatin1String("id")).toString().trimmed();
            while (reader.readNextStartElement()) {
                const QStringView name = reader.name();
                if (name == QLatin1String("scriptfiles")) {
                    parseScriptFiles(reader, mapping);
                } else if (name == QLatin1String("controls")) {
                    parseControls(reader, mapping, &skippedInputs);
                } else if (name == QLatin1String("outputs")) {
                    parseOutputs(reader, mapping, &skippedOutputs);
                } else {
                    reader.skipCurrentElement();
                }
            }
        } else {
            reader.skipCurrentElement();
        }
    }

    pairScriptFourteenBit(mapping);

    if (reader.hasError()) {
        if (error != nullptr) {
            *error = QStringLiteral("%1: XML error at line %2: %3")
                         .arg(path)
                         .arg(reader.lineNumber())
                         .arg(reader.errorString());
        }
        return false;
    }
    if (skippedInputs > 0) {
        mapping->warnings.append(
            QStringLiteral("%1 control(s) had a MIDI status the emulator does not emulate").arg(skippedInputs));
    }
    if (skippedOutputs > 0) {
        mapping->warnings.append(
            QStringLiteral("%1 output(s) had a MIDI status the emulator does not emulate").arg(skippedOutputs));
    }
    if (mapping->name.isEmpty()) {
        mapping->name = mapping->controllerId.isEmpty() ? QStringLiteral("Unknown controller")
                                                        : mapping->controllerId;
    }
    return true;
}

QStringList candidateImageKeys(const ControllerMapping &mapping)
{
    QStringList keys;
    const auto add = [&keys](const QString &text) {
        const QString key = normalizedKey(text);
        if (!key.isEmpty() && !keys.contains(key)) {
            keys.append(key);
        }
    };
    add(mapping.manual);
    add(mapping.name);
    add(mapping.controllerId);
    return keys;
}

} // namespace emu
