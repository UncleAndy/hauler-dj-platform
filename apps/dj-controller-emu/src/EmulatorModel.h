#pragma once

#include <QAbstractListModel>
#include <QByteArray>
#include <QHash>
#include <QList>
#include <QObject>
#include <QString>
#include <QStringList>

#include "MixxxMapping.h"

class AlsaMidi;
class QTimer;

// The interactive surface derived from a Mixxx MIDI preset.
//
// One row per MIDI address: a header row for every group and a control row for every unique
// input or output. A Note On/Off pair is one button; a Control Change is a knob or a fader; a
// Pitch Bend is a wheel; an output that has no matching input is an indicator cell. Incoming
// host messages light indicators (including ones the mapping did not know about) and are
// decoded for common RGB SysEx formats.
class EmulatorModel : public QAbstractListModel
{
    Q_OBJECT
    Q_PROPERTY(QString controllerName READ controllerName CONSTANT)
    Q_PROPERTY(QString controllerId READ controllerId CONSTANT)
    Q_PROPERTY(QString controllerAuthor READ controllerAuthor CONSTANT)
    Q_PROPERTY(QString controllerDescription READ controllerDescription CONSTANT)
    Q_PROPERTY(QString manual READ manual CONSTANT)
    Q_PROPERTY(QString sourceFiles READ sourceFiles CONSTANT)
    Q_PROPERTY(QString imageSource READ imageSource NOTIFY imageSourceChanged)
    Q_PROPERTY(QString imageHint READ imageHint NOTIFY imageSourceChanged)
    Q_PROPERTY(QString layoutSource READ layoutSource NOTIFY mappingChanged)
    Q_PROPERTY(QString portStatus READ portStatus NOTIFY portStatusChanged)
    Q_PROPERTY(QString portName READ portName NOTIFY portStatusChanged)
    Q_PROPERTY(QString lastMessage READ lastMessage NOTIFY lastMessageChanged)
    Q_PROPERTY(QString lastDirection READ lastDirection NOTIFY lastMessageChanged)
    Q_PROPERTY(int sentCount READ sentCount NOTIFY countersChanged)
    Q_PROPERTY(int receivedCount READ receivedCount NOTIFY countersChanged)
    Q_PROPERTY(int elementCount READ elementCount NOTIFY mappingChanged)
    Q_PROPERTY(int inputCount READ inputCount NOTIFY mappingChanged)
    Q_PROPERTY(int outputCount READ outputCount NOTIFY mappingChanged)
    Q_PROPERTY(QStringList warnings READ warnings NOTIFY mappingChanged)

public:
    // How long a button with a long-press alternate must be held before the alternate MIDI note is sent.
    static constexpr int LongPressMs = 500;

    enum Role {
        IdRole = Qt::UserRole + 1,
        GroupRole,
        LabelRole,
        DetailRole,
        AddressRole,
        KindRole,
        ValueRole,
        PressedRole,
        LitRole,
        ColourRole,
        HasInputRole,
        HasOutputRole,
        ChannelRole,
        MidiKindRole,
        NumberRole,
        OutputOnRole,
        OutputOffRole,
        LastOutputRole,
        PosXRole,
        PosYRole,
        PosWRole,
        PosHRole,
        ZRole,
        HorizontalRole,
        LocalRole,
        ShadowedRole,
    };

    explicit EmulatorModel(QObject *parent = nullptr);

    bool load(const emu::ControllerMapping &mapping,
              const QString &xmlPath,
              const QStringList &inputFiles,
              const QString &imageOverride,
              const QString &layoutOverride,
              QString *error);

    // Opens a virtual ALSA port named `portOverride`, or the controller's own name when empty.
    // A missing sequencer is not fatal: the surface stays usable and says why it is offline.
    bool startMidi(bool enabled, const QString &portOverride, QString *error);

    QString controllerName() const { return m_controllerName; }
    QString controllerId() const { return m_controllerId; }
    QString controllerAuthor() const { return m_controllerAuthor; }
    QString controllerDescription() const { return m_controllerDescription; }
    QString manual() const { return m_manual; }
    QString sourceFiles() const { return m_sourceFiles; }
    QString imageSource() const { return m_imageSource; }
    QString imageHint() const { return m_imageHint; }
    QString layoutSource() const { return m_layoutSource; }
    QString portStatus() const { return m_portStatus; }
    QString portName() const { return m_portName; }
    QString lastMessage() const { return m_lastMessage; }
    QString lastDirection() const { return m_lastDirection; }
    int sentCount() const { return m_sentCount; }
    int receivedCount() const { return m_receivedCount; }
    int elementCount() const;
    int inputCount() const { return m_inputCount; }
    int outputCount() const { return m_outputCount; }
    QStringList warnings() const { return m_warnings; }

    int rowCount(const QModelIndex &parent = QModelIndex()) const override;
    QVariant data(const QModelIndex &index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    Q_INVOKABLE void press(const QString &id, bool down);
    Q_INVOKABLE void setValue(const QString &id, double value);
    Q_INVOKABLE void rotate(const QString &id, double delta);
    Q_INVOKABLE void touch(const QString &id, bool down);
    Q_INVOKABLE void receiveMidi(const QByteArray &message);

    // JSON summary for `--dump` and self-checks.
    QByteArray dumpJson() const;

signals:
    void imageSourceChanged();
    void portStatusChanged();
    void lastMessageChanged();
    void countersChanged();
    void mappingChanged();
    // Every message the surface emits, even when no ALSA port is open; the check hears it.
    void outgoing(const QByteArray &message);

private:
    struct Row {
        bool header = false;
        QString id;
        QString group;
        QString label;
        QString detail;
        QString address;
        QStringList inputProfile;  // exact profile <controls> entries bound to this address
        QStringList outputProfile; // exact profile <outputs> entries bound to this address
        QString kind; // header, button, knob, fader, wheel, indicator
        emu::MidiKind midiKind = emu::MidiKind::Unknown;
        int channel = 0;
        int number = 0;
        bool hasInput = false;
        bool hasOutput = false;
        int outputOn = 127;
        int outputOff = 0;
        double value = 0.0;
        bool pressed = false;
        double lit = 0.0;
        QString colour = QStringLiteral("#262626");
        int lastOutput = -1;
        double posX = 0.0;
        double posY = 0.0;
        double posW = 0.0;
        double posH = 0.0;
        bool horizontal = false;
        bool local = false; // UI-only hardware control with no MIDI address in the preset
        bool fourteenBitMsb = false;
        bool fourteenBitLsb = false;
        QString pairAddress; // the other half of a 14-bit CC pair
        double outputMinimum = -1.0;
        bool levelMeter = false;
        bool peakMeter = false;
        bool shadowed = false; // an earlier row draws the same physical hotspot
        QString longPressId;   // alternate MIDI address sent while this button is held
        QString touchId;       // platter touch sensor note sent on press/release of a rotary
        bool buttonHeld = false;
        bool longPressFired = false;
    };

    static QString cleanGroup(const QString &group);
    static QString profileEntry(const QString &group, const QString &key, const QString &description);
    static QString widgetKindFor(emu::MidiKind kind, const emu::InputBinding &binding);
    static bool horizontalControl(const emu::InputBinding &binding);
    static bool channelLevelFader(const emu::InputBinding &binding, const QString &kind);
    static QString labelFor(const QString &description, const QString &key, const QString &fallback);
    static QString hexBytes(const QByteArray &bytes);
    static QString addressLabel(const emu::MidiAddress &address);

    // The colour a host note/CC should light on this controller's real LEDs: the DDJ-200/400 use
    // red pads, the FLX4 uses amber pads, and all three use green Play/Pause and orange CUE buttons.
    QString hardwareDefaultColour(const emu::MidiAddress &address) const;

    void buildRows(const emu::ControllerMapping &mapping);
    void assignLayout(QList<Row> &rows);
    void markShadowedRows(bool notify);
    void sendButtonState(int index, bool down);
    bool applyLayoutData(const QByteArray &data, const QString &source);
    void logMidi(const char *direction, const QByteArray &message) const;
    void sendBytes(const QByteArray &message);
    void noteOutgoing(const QByteArray &message);
    void updateRow(int index, const QList<int> &roles);
    int ensureIndicator(const emu::MidiAddress &address, const QString &label);
    void applyOutput(const emu::MidiAddress &address, double lit, const QString &colour, int raw);
    void applySysex(const QByteArray &message);
    void setPortStatus(const QString &status);

    QList<Row> m_rows;
    QHash<QString, int> m_indexById;
    QHash<QString, QList<int>> m_rowsByAddress;
    QHash<int, bool> m_dynamicGroups;
    QHash<int, QTimer *> m_longPressTimers;

    QString m_controllerName;
    QString m_controllerId;
    QString m_controllerAuthor;
    QString m_controllerDescription;
    QString m_manual;
    QString m_sourceFiles;
    QString m_imageSource;
    QString m_imageHint;
    QString m_layoutSource;
    int m_layoutApplied = 0;
    QString m_portStatus;
    QString m_portName;
    QString m_lastMessage;
    QString m_lastDirection;
    QStringList m_warnings;
    int m_sentCount = 0;
    int m_receivedCount = 0;
    int m_inputCount = 0;
    int m_outputCount = 0;
    int m_dynamicOutputCount = 0;

    AlsaMidi *m_midi = nullptr;
};
