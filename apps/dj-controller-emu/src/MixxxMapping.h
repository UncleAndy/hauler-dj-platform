#pragma once

#include <QList>
#include <QString>
#include <QStringList>
#include <QtGlobal>

namespace emu {

enum class MidiKind {
    Note,
    ControlChange,
    ProgramChange,
    PitchBend,
    Unknown,
};

// A MIDI address with the channel already separated from the status byte. Note Off and Note On
// share one address: a physical pad sends both edges of the same key, and the emulator draws one
// control for it.
struct MidiAddress {
    MidiKind kind = MidiKind::Unknown;
    int channel = 0;
    int number = 0;
    bool valid = false;

    QString spelling() const;
    QString key() const;
};

struct InputBinding {
    QString group;
    QString key;
    QString description;
    quint8 status = 0;
    quint8 midino = 0;
    bool scriptBinding = false;
    bool fourteenBitMsb = false;
    bool fourteenBitLsb = false;
};

struct OutputBinding {
    QString group;
    QString key;
    QString description;
    quint8 status = 0;
    quint8 midino = 0;
    int onValue = -1;
    int offValue = -1;
    double minimum = -1.0; // XML <minimum>: threshold for value outputs such as vu_meter
};

struct ControllerMapping {
    QString name;
    QString author;
    QString description;
    QString manual;
    QString wiki;
    QString forums;
    QString controllerId;
    QStringList scriptFiles;
    QList<InputBinding> inputs;
    QList<OutputBinding> outputs;
    QStringList warnings;
};

// Turns a Mixxx status byte plus data byte into an address. Note On/Off collapse to Note,
// Control Change keeps the controller number, Program Change the program number and Pitch Bend
// is a single wheel per channel.
MidiAddress addressOf(quint8 status, quint8 midino);

// Parses a Mixxx MIDI preset XML file. Returns false and fills `error` when the file cannot be
// read or is not a Mixxx controller preset. Non-fatal oddities (a control with a status that is
// not a channel message, for example) are listed in `mapping.warnings`.
bool parseXmlFile(const QString &path, ControllerMapping *mapping, QString *error);

// The keys under which the build-time picture manifest may carry this controller: the manual
// slug first, then the display name and the controller id, each normalised to lower-case words
// joined by underscores.
QStringList candidateImageKeys(const ControllerMapping &mapping);

QString normalizedKey(const QString &text);

} // namespace emu
