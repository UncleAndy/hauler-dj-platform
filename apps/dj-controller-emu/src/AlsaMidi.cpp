#include "AlsaMidi.h"

#include <QSocketNotifier>

#include <alsa/asoundlib.h>

#include <cstring>

AlsaMidi::AlsaMidi(QObject *parent)
    : QObject(parent)
{
}

AlsaMidi::~AlsaMidi()
{
    close();
}

bool AlsaMidi::open(const QString &clientName, const QString &portName, QString *error)
{
    close();

    int result = snd_seq_open(&m_seq, "default", SND_SEQ_OPEN_DUPLEX, SND_SEQ_NONBLOCK);
    if (result < 0) {
        if (error != nullptr) {
            *error = QStringLiteral("ALSA sequencer is not available: %1").arg(snd_strerror(result));
        }
        m_seq = nullptr;
        return false;
    }

    const QByteArray clientBytes = clientName.toUtf8();
    snd_seq_set_client_name(m_seq, clientBytes.constData());
    const QByteArray portBytes = portName.toUtf8();
    m_port = snd_seq_create_simple_port(
        m_seq,
        portBytes.constData(),
        SND_SEQ_PORT_CAP_READ | SND_SEQ_PORT_CAP_SUBS_READ | SND_SEQ_PORT_CAP_WRITE
            | SND_SEQ_PORT_CAP_SUBS_WRITE,
        SND_SEQ_PORT_TYPE_MIDI_GENERIC | SND_SEQ_PORT_TYPE_APPLICATION);
    if (m_port < 0) {
        if (error != nullptr) {
            *error = QStringLiteral("could not create the virtual MIDI port %1: %2")
                         .arg(portName, snd_strerror(m_port));
        }
        snd_seq_close(m_seq);
        m_seq = nullptr;
        return false;
    }

    // Drain anything older than this client, and start from a clean queue state.
    snd_seq_drain_output(m_seq);

    int fd = -1;
    struct pollfd descriptors[4];
    const int count = snd_seq_poll_descriptors(m_seq, descriptors, 4, POLLIN);
    if (count > 0) {
        fd = descriptors[0].fd;
    }
    if (fd >= 0) {
        m_notifier = new QSocketNotifier(fd, QSocketNotifier::Read, this);
        connect(m_notifier, &QSocketNotifier::activated, this, &AlsaMidi::onReadable);
    }

    m_portName = portName;
    return true;
}

void AlsaMidi::close()
{
    if (m_notifier != nullptr) {
        m_notifier->setEnabled(false);
        delete m_notifier;
        m_notifier = nullptr;
    }
    if (m_seq != nullptr) {
        snd_seq_close(m_seq);
        m_seq = nullptr;
    }
    m_port = -1;
    m_portName.clear();
}

bool AlsaMidi::sendShort(quint8 status, quint8 data1, quint8 data2, QString *error)
{
    QByteArray message;
    message.append(static_cast<char>((status & 0xf0) | (status & 0x0f)));
    message.append(static_cast<char>(data1 & 0x7f));
    const quint8 high = status & 0xf0;
    if (high != 0xc0 && high != 0xd0) {
        message.append(static_cast<char>(data2 & 0x7f));
    }
    return send(message, error);
}

bool AlsaMidi::sendSysex(const QByteArray &bytes, QString *error)
{
    QByteArray message = bytes;
    if (!message.startsWith(static_cast<char>(0xf0))) {
        message.prepend(static_cast<char>(0xf0));
    }
    if (!message.endsWith(static_cast<char>(0xf7))) {
        message.append(static_cast<char>(0xf7));
    }
    return send(message, error);
}

bool AlsaMidi::send(const QByteArray &message, QString *error)
{
    if (m_seq == nullptr || message.isEmpty()) {
        if (error != nullptr) {
            *error = QStringLiteral("MIDI port is not open");
        }
        return false;
    }

    const quint8 status = static_cast<quint8>(message.at(0));
    const quint8 high = status & 0xf0;
    const int channel = status & 0x0f;
    if (high == 0xf0 && message.size() >= 2 && message.startsWith(static_cast<char>(0xf0))) {
        snd_seq_event_t event;
        snd_seq_ev_clear(&event);
        snd_seq_ev_set_source(&event, m_port);
        snd_seq_ev_set_subs(&event);
        snd_seq_ev_set_direct(&event);
        QByteArray payload = message;
        if (!payload.endsWith(static_cast<char>(0xf7))) {
            payload.append(static_cast<char>(0xf7));
        }
        snd_seq_ev_set_sysex(&event, static_cast<unsigned>(payload.size()),
                             const_cast<char *>(payload.constData()));
        const int result = snd_seq_event_output_direct(m_seq, &event);
        if (result < 0) {
            if (error != nullptr) {
                *error = QStringLiteral("sending SysEx: %1").arg(snd_strerror(result));
            }
            return false;
        }
        return true;
    }

    snd_seq_event_t event;
    snd_seq_ev_clear(&event);
    snd_seq_ev_set_source(&event, m_port);
    snd_seq_ev_set_subs(&event);
    snd_seq_ev_set_direct(&event);
    const quint8 d1 = message.size() > 1 ? static_cast<quint8>(message.at(1)) & 0x7f : 0;
    const quint8 d2 = message.size() > 2 ? static_cast<quint8>(message.at(2)) & 0x7f : 0;
    switch (high) {
    case 0x80:
        snd_seq_ev_set_noteoff(&event, channel, d1, d2);
        break;
    case 0x90:
        snd_seq_ev_set_noteon(&event, channel, d1, d2);
        break;
    case 0xa0:
        snd_seq_ev_set_keypress(&event, channel, d1, d2);
        break;
    case 0xb0:
        snd_seq_ev_set_controller(&event, channel, d1, d2);
        break;
    case 0xc0:
        snd_seq_ev_set_pgmchange(&event, channel, d1);
        break;
    case 0xe0: {
        const int raw = (static_cast<int>(d2) << 7) | static_cast<int>(d1);
        snd_seq_ev_set_pitchbend(&event, channel, raw - 8192);
        break;
    }
    default:
        if (error != nullptr) {
            *error = QStringLiteral("unsupported MIDI status 0x%1").arg(status, 2, 16, QLatin1Char('0'));
        }
        return false;
    }
    const int result = snd_seq_event_output_direct(m_seq, &event);
    if (result < 0) {
        if (error != nullptr) {
            *error = QStringLiteral("sending MIDI: %1").arg(snd_strerror(result));
        }
        return false;
    }
    return true;
}

void AlsaMidi::onReadable()
{
    if (m_seq == nullptr) {
        return;
    }
    snd_seq_event_t *event = nullptr;
    while (snd_seq_event_input(m_seq, &event) >= 0 && event != nullptr) {
        QByteArray message;
        switch (event->type) {
        case SND_SEQ_EVENT_NOTEON:
            message.append(static_cast<char>(0x90 | (event->data.note.channel & 0x0f)));
            message.append(static_cast<char>(event->data.note.note & 0x7f));
            message.append(static_cast<char>(event->data.note.velocity & 0x7f));
            break;
        case SND_SEQ_EVENT_NOTEOFF:
            message.append(static_cast<char>(0x80 | (event->data.note.channel & 0x0f)));
            message.append(static_cast<char>(event->data.note.note & 0x7f));
            message.append(static_cast<char>(event->data.note.velocity & 0x7f));
            break;
        case SND_SEQ_EVENT_CONTROLLER:
            message.append(static_cast<char>(0xb0 | (event->data.control.channel & 0x0f)));
            message.append(static_cast<char>(event->data.control.param & 0x7f));
            message.append(static_cast<char>(event->data.control.value & 0x7f));
            break;
        case SND_SEQ_EVENT_PGMCHANGE:
            message.append(static_cast<char>(0xc0 | (event->data.control.channel & 0x0f)));
            message.append(static_cast<char>(event->data.control.value & 0x7f));
            break;
        case SND_SEQ_EVENT_PITCHBEND: {
            const int raw = event->data.control.value + 8192;
            message.append(static_cast<char>(0xe0 | (event->data.control.channel & 0x0f)));
            message.append(static_cast<char>(raw & 0x7f));
            message.append(static_cast<char>((raw >> 7) & 0x7f));
            break;
        }
        case SND_SEQ_EVENT_SYSEX:
            if (event->data.ext.ptr != nullptr && event->data.ext.len > 0) {
                message.append(static_cast<const char *>(event->data.ext.ptr),
                               static_cast<qsizetype>(event->data.ext.len));
            }
            break;
        default:
            break;
        }
        snd_seq_free_event(event);
        if (!message.isEmpty()) {
            emit received(message);
        }
    }
}
