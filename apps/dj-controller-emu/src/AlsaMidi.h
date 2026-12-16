#pragma once

#include <QByteArray>
#include <QObject>
#include <QString>

#include <alsa/asoundlib.h>

// A virtual ALSA sequencer port with both directions on one address.
//
// One bidirectional port is what makes the emulator look like a single controller to the
// platform: dj-midi pairs input and output by port name, and a single sequencer port appears
// in both lists with one exact name. Under the hood this is a plain ALSA client; when the
// kernel sequencer is unavailable (a container without /dev/snd/seq) open() fails with a clear
// message and the UI still works offline.
class AlsaMidi : public QObject
{
    Q_OBJECT
public:
    explicit AlsaMidi(QObject *parent = nullptr);
    ~AlsaMidi() override;

    bool open(const QString &clientName, const QString &portName, QString *error);
    void close();
    bool isOpen() const { return m_seq != nullptr; }
    QString portName() const { return m_portName; }

    bool send(const QByteArray &message, QString *error);
    // Short channel message, e.g. 90 0B 7F; keeps a readable call site for the model.
    bool sendShort(quint8 status, quint8 data1, quint8 data2, QString *error);
    bool sendSysex(const QByteArray &bytes, QString *error);

signals:
    // One complete incoming MIDI message (short or SysEx), canonicalised to the wire bytes.
    void received(const QByteArray &message);

private slots:
    void onReadable();

private:
    snd_seq_t *m_seq = nullptr;
    int m_port = -1;
    class QSocketNotifier *m_notifier = nullptr;
    QString m_portName;
};
