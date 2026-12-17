#include "EmulatorModel.h"
#include "MixxxMapping.h"

#include <QCommandLineOption>
#include <QCommandLineParser>
#include <QCoreApplication>
#include <QDir>
#include <QEventLoop>
#include <QFile>
#include <QFileInfo>
#include <QGuiApplication>
#include <QPalette>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QTemporaryDir>
#include <QTimer>
#include <QUrl>

#include <cstdio>
#include <vector>

namespace {

struct Options {
    QStringList files;
    QString xmlPath;
    bool dump = false;
    bool check = false;
    bool noMidi = false;
    bool help = false;
    QString port;
    QString image;
    QString layout;
    QString error;
};

Options parseArgs(int argc, char *argv[])
{
    Options options;
    for (int i = 1; i < argc; ++i) {
        const QString arg = QString::fromLocal8Bit(argv[i]);
        if (arg == QLatin1String("-h") || arg == QLatin1String("--help")) {
            options.help = true;
        } else if (arg == QLatin1String("--dump")) {
            options.dump = true;
        } else if (arg == QLatin1String("--check")) {
            options.check = true;
        } else if (arg == QLatin1String("--no-midi")) {
            options.noMidi = true;
        } else if (arg == QLatin1String("--port")) {
            if (i + 1 >= argc) {
                options.error = QStringLiteral("--port needs a value");
                return options;
            }
            options.port = QString::fromLocal8Bit(argv[++i]);
        } else if (arg == QLatin1String("--image")) {
            if (i + 1 >= argc) {
                options.error = QStringLiteral("--image needs a value");
                return options;
            }
            options.image = QString::fromLocal8Bit(argv[++i]);
        } else if (arg == QLatin1String("--layout")) {
            if (i + 1 >= argc) {
                options.error = QStringLiteral("--layout needs a value");
                return options;
            }
            options.layout = QString::fromLocal8Bit(argv[++i]);
        } else if (arg.startsWith(QLatin1Char('-'))) {
            options.error = QStringLiteral("unknown option %1 (try --help)").arg(arg);
            return options;
        } else {
            options.files.append(arg);
        }
    }
    if (!options.check) {
        for (const QString &file : options.files) {
            if (file.endsWith(QLatin1String(".xml"), Qt::CaseInsensitive)) {
                options.xmlPath = file;
                break;
            }
        }
        if (options.xmlPath.isEmpty() && !options.help) {
            options.error = QStringLiteral("no Mixxx controller XML file was given");
        }
    }
    return options;
}

void printUsage()
{
    std::printf(
        "dj-controller-emu — emulate a Mixxx MIDI controller for the Hauler DJ platform\n"
        "\n"
        "Usage:\n"
        "  dj-controller-emu [options] <Controller.midi.xml> [<Controller-scripts.js> ...]\n"
        "\n"
        "The mapping files are read at run time and never stored in the repository. The controller\n"
        "picture is downloaded at build time from the Mixxx user manual and embedded in the binary.\n"
        "\n"
        "Options:\n"
        "  --port <name>    name of the virtual ALSA MIDI port (default: controller name)\n"
        "  --image <file>   use this picture instead of the build-time picture\n"
        "  --layout <file>  use this hotspot layout JSON instead of the built-in one\n"
        "  --no-midi        do not open a virtual MIDI port (offline UI)\n"
        "  --dump           print the parsed controller and control surface as JSON, then exit\n"
        "  --check          run the built-in self-check under the offscreen platform, then exit\n"
        "\n"
        "All sent and received MIDI messages are printed to stderr as 'MIDI TX/RX <hex>'\n"
        "with decoded type/channel/data and the matching profile group/key/description.\n"
        "  -h, --help       this text\n");
}

QByteArray fixtureXml()
{
    return QByteArrayLiteral(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n"
        "<MixxxMIDIPreset mixxxVersion=\"2.3\" schemaVersion=\"1\">\n"
        "  <info>\n"
        "    <name>Check Controller</name>\n"
        "    <author>self-check</author>\n"
        "    <description>synthetic fixture</description>\n"
        "    <manual>pioneer_ddj_sb3</manual>\n"
        "  </info>\n"
        "  <controller id=\"CHECK-1\">\n"
        "    <scriptfiles>\n"
        "      <file functionprefix=\"CHECK\" filename=\"check-scripts.js\"/>\n"
        "    </scriptfiles>\n"
        "    <controls>\n"
        "      <control><group>[Channel1]</group><key>CHECK.play</key><status>0x90</status>"
        "<midino>0x0B</midino><description>Play</description></control>\n"
        "      <control><group>[Channel1]</group><key>CHECK.play</key><status>0x80</status>"
        "<midino>0x0B</midino></control>\n"
        "      <control><group>[Channel1]</group><key>CHECK.volume</key><status>0xB0</status>"
        "<midino>0x07</midino><description>Volume</description></control>\n"
        "      <control><group>[Channel1]</group><key>CHECK.wheel</key><status>0xE0</status>"
        "<midino>0x00</midino><description>Wheel</description></control>\n"
        "      <control><group>[Channel1]</group><key>CHECK.sync</key><status>0x90</status>"
        "<midino>0x58</midino><description>BEAT SYNC</description></control>\n"
        "      <control><group>[Channel1]</group><key>CHECK.sync</key><status>0x90</status>"
        "<midino>0x5C</midino><description>BEAT SYNC LONG PRESS</description></control>\n"
        "      <control><group>[Channel1]</group><key>CHECK.fader</key><status>0xB0</status>"
        "<midino>0x33</midino><description>Fader</description><options><fourteen-bit-lsb/></options></control>\n"
        "      <control><group>[Channel1]</group><key>CHECK.fader</key><status>0xB0</status>"
        "<midino>0x13</midino><description>Fader</description><options><fourteen-bit-msb/></options></control>\n"
        "    </controls>\n"
        "    <outputs>\n"
        "      <output><group>[Channel1]</group><key>play_indicator</key><status>0x90</status>"
        "<midino>0x0B</midino><on>0x7F</on><off>0x00</off></output>\n"
        "      <output><group>[Channel1]</group><key>vu_meter</key><status>0x90</status>"
        "<midino>0x20</midino><on>0x7F</on><off>0x00</off><minimum>0.5</minimum></output>\n"
        "    </outputs>\n"
        "  </controller>\n"
        "</MixxxMIDIPreset>\n");
}

int findRow(const EmulatorModel &model, const QString &id)
{
    for (int row = 0; row < model.rowCount(); ++row) {
        if (model.data(model.index(row, 0), EmulatorModel::IdRole).toString() == id) {
            return row;
        }
    }
    return -1;
}

bool runCheck()
{
    int passed = 0;
    const auto check = [&passed](bool condition, const char *name) {
        if (condition) {
            ++passed;
            std::printf("check ok: %s\n", name);
            return true;
        }
        std::fprintf(stderr, "check RED: %s\n", name);
        return false;
    };

    QTemporaryDir temp;
    if (!check(temp.isValid(), "temp dir")) {
        return 1;
    }
    const QString xmlPath = temp.filePath(QStringLiteral("Check.midi.xml"));
    {
        QFile file(xmlPath);
        if (!check(file.open(QIODevice::WriteOnly), "fixture file")) {
            return 1;
        }
        file.write(fixtureXml());
    }
    const QString layoutPath = temp.filePath(QStringLiteral("check-layout.json"));
    {
        QFile file(layoutPath);
        if (!check(file.open(QIODevice::WriteOnly), "layout fixture file")) {
            return 1;
        }
        file.write("{\"positions\":{\"note:0:11\":{\"x\":0.2,\"y\":0.3,\"w\":0.05,\"h\":0.05},"
                   "\"cc:0:7\":{\"x\":0.5,\"y\":0.5,\"w\":0.05,\"h\":0.05},"
                   "\"cc:0:51\":{\"x\":0.5,\"y\":0.5,\"w\":0.05,\"h\":0.05},"
                   "\"note:0:88\":{\"x\":0.7,\"y\":0.2,\"w\":0.05,\"h\":0.05},"
                   "\"note:0:92\":{\"x\":0.7,\"y\":0.2,\"w\":0.05,\"h\":0.05}}}");
    }
    const QString jsPath = temp.filePath(QStringLiteral("check-scripts.js"));
    {
        QFile file(jsPath);
        if (!check(file.open(QIODevice::WriteOnly), "script fixture file")) {
            return 1;
        }
        file.write("// placeholder\n");
    }

    emu::ControllerMapping mapping;
    QString error;
    if (!check(emu::parseXmlFile(xmlPath, &mapping, &error), "parse Mixxx XML")) {
        return 1;
    }
    if (!check(mapping.name == QLatin1String("Check Controller") && mapping.controllerId == QLatin1String("CHECK-1")
                   && mapping.manual == QLatin1String("pioneer_ddj_sb3")
                   && mapping.inputs.size() == 8 && mapping.outputs.size() == 2
                   && mapping.scriptFiles.contains(QStringLiteral("check-scripts.js")),
               "identify controller and collect controls")) {
        return 1;
    }

    EmulatorModel model;
    if (!check(model.load(mapping, xmlPath, {xmlPath, jsPath}, QString(), layoutPath, &error), "load model")) {
        return 1;
    }
    if (!check(model.elementCount() == 8 && model.controllerName() == QLatin1String("Check Controller"),
               "one element per MIDI address")) {
        return 1;
    }
    bool layoutOk = model.rowCount() > 0;
    for (int row = 0; row < model.rowCount(); ++row) {
        const QModelIndex index = model.index(row, 0);
        const double x = model.data(index, EmulatorModel::PosXRole).toDouble();
        const double y = model.data(index, EmulatorModel::PosYRole).toDouble();
        const double w = model.data(index, EmulatorModel::PosWRole).toDouble();
        const double h = model.data(index, EmulatorModel::PosHRole).toDouble();
        if (!(x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0 && x + w <= 1.001 && y + h <= 1.001)) {
            layoutOk = false;
        }
    }
    if (!check(layoutOk, "controls are laid out over the picture")) {
        return 1;
    }
    const int layoutRow = findRow(model, QStringLiteral("note:0:11"));
    if (!check(layoutRow >= 0
                   && model.data(model.index(layoutRow, 0), EmulatorModel::PosXRole).toDouble() == 0.2
                   && model.data(model.index(layoutRow, 0), EmulatorModel::PosYRole).toDouble() == 0.3
                   && model.layoutSource() == layoutPath,
               "layout file overrides hotspots")) {
        return 1;
    }
    const int primaryStackRow = findRow(model, QStringLiteral("cc:0:7"));
    const int shadowedStackRow = findRow(model, QStringLiteral("cc:0:51"));
    if (!check(primaryStackRow >= 0 && shadowedStackRow >= 0
                   && !model.data(model.index(primaryStackRow, 0), EmulatorModel::ShadowedRole).toBool()
                   && model.data(model.index(shadowedStackRow, 0), EmulatorModel::ShadowedRole).toBool(),
               "a second control on the same hotspot is shadowed")) {
        return 1;
    }

    std::vector<QByteArray> outgoing;
    QObject::connect(&model, &EmulatorModel::outgoing, [&outgoing](const QByteArray &message) {
        outgoing.push_back(message);
    });

    model.press(QStringLiteral("note:0:11"), true);
    if (!check(!outgoing.empty() && outgoing.back() == QByteArray::fromHex("900b7f"), "note-on on press")) {
        return 1;
    }
    model.press(QStringLiteral("note:0:11"), false);
    if (!check(outgoing.back() == QByteArray::fromHex("800b00"), "note-off on release")) {
        return 1;
    }
    const int ccRow = findRow(model, QStringLiteral("cc:0:7"));
    if (!check(ccRow >= 0
                   && model.data(model.index(ccRow, 0), EmulatorModel::ValueRole).toDouble() == 0.0,
               "channel level faders default to the bottom")) {
        return 1;
    }
    const int neutralRow = findRow(model, QStringLiteral("cc:0:51"));
    if (!check(neutralRow >= 0
                   && model.data(model.index(neutralRow, 0), EmulatorModel::ValueRole).toDouble() == 64.0,
               "non-channel CC controls default to the centre")) {
        return 1;
    }
    model.setValue(QStringLiteral("cc:0:7"), 64);
    if (!check(outgoing.back() == QByteArray::fromHex("b00740"), "CC value on move")) {
        return 1;
    }
    model.rotate(QStringLiteral("cc:0:7"), 5);
    if (!check(outgoing.back() == QByteArray::fromHex("b00705"), "rotary encoder sends relative CC")) {
        return 1;
    }
    model.rotate(QStringLiteral("cc:0:7"), -1);
    if (!check(outgoing.back() == QByteArray::fromHex("b0077f"), "rotary encoder sends backward CC")) {
        return 1;
    }
    const size_t beforePair = outgoing.size();
    model.setValue(QStringLiteral("cc:0:51"), 127);
    if (!check(outgoing.size() == beforePair + 2
                   && outgoing[beforePair] == QByteArray::fromHex("b0137f")
                   && outgoing[beforePair + 1] == QByteArray::fromHex("b0337f"),
               "14-bit pair sends MSB and LSB")) {
        return 1;
    }
    model.setValue(QStringLiteral("pb:0:0"), -8192);
    if (!check(outgoing.back() == QByteArray::fromHex("e00000"), "pitch bend low edge")) {
        return 1;
    }
    model.setValue(QStringLiteral("pb:0:0"), 8191);
    if (!check(outgoing.back() == QByteArray::fromHex("e07f7f"), "pitch bend high edge")) {
        return 1;
    }

    const int playRow = findRow(model, QStringLiteral("note:0:11"));
    model.receiveMidi(QByteArray::fromHex("900b7f"));
    if (!check(playRow >= 0
                   && model.data(model.index(playRow, 0), EmulatorModel::LitRole).toDouble() == 1.0
                   && model.data(model.index(playRow, 0), EmulatorModel::ColourRole).toString()
                          == QLatin1String("#FFCC44"),
               "output lights the matching control")) {
        return 1;
    }
    const int vuRow = findRow(model, QStringLiteral("note:0:32"));
    model.receiveMidi(QByteArray::fromHex("902020"));
    if (!check(vuRow >= 0
                   && model.data(model.index(vuRow, 0), EmulatorModel::LitRole).toDouble() == 0.0,
               "level meter segment stays dark below its threshold")) {
        return 1;
    }
    model.receiveMidi(QByteArray::fromHex("90207F"));
    if (!check(model.data(model.index(vuRow, 0), EmulatorModel::LitRole).toDouble() == 1.0,
               "level meter segment lights at its threshold")) {
        return 1;
    }

    const size_t beforeShort = outgoing.size();
    model.press(QStringLiteral("note:0:88"), true);
    if (!check(outgoing.size() == beforeShort,
               "long-press button waits for release before sending a short press")) {
        return 1;
    }
    model.press(QStringLiteral("note:0:88"), false);
    if (!check(outgoing.size() == beforeShort + 2
                   && outgoing[beforeShort] == QByteArray::fromHex("90587F")
                   && outgoing[beforeShort + 1] == QByteArray::fromHex("805800"),
               "short press sends the normal note")) {
        return 1;
    }
    const size_t beforeLong = outgoing.size();
    model.press(QStringLiteral("note:0:88"), true);
    {
        QEventLoop wait;
        QTimer::singleShot(EmulatorModel::LongPressMs + 80, &wait, &QEventLoop::quit);
        wait.exec();
    }
    if (!check(outgoing.size() == beforeLong + 1
                   && outgoing.back() == QByteArray::fromHex("905C7F"),
               "long press sends the alternate MIDI note while held")) {
        return 1;
    }
    model.press(QStringLiteral("note:0:88"), false);
    if (!check(outgoing.size() == beforeLong + 2
                   && outgoing.back() == QByteArray::fromHex("805C00"),
               "long press releases the alternate MIDI note")) {
        return 1;
    }

    model.receiveMidi(QByteArray::fromHex("F000202902180B0B102030F7"));
    int padRow = -1;
    for (int row = 0; row < model.rowCount(); ++row) {
        if (model.data(model.index(row, 0), EmulatorModel::ColourRole).toString() == QLatin1String("#204060")) {
            padRow = row;
            break;
        }
    }
    if (!check(padRow >= 0, "Launchpad RGB SysEx lights a pad")) {
        return 1;
    }
    model.receiveMidi(QByteArray::fromHex("900B00"));
    if (!check(model.data(model.index(playRow, 0), EmulatorModel::LitRole).toDouble() == 0.0,
               "note-off extinguishes the control")) {
        return 1;
    }

    struct ColourSkin {
        const char *name;
        const char *id;
        const char *manual;
        const char *playLabel;
        const char *cueLabel;
        const char *padLabel;
        const char *padColour;
    };
    const ColourSkin skins[] = {
        {"Pioneer DDJ-200", "DDJ-200", "pioneer_ddj_200", "Deck 1: Play button", "Deck 1: Cue button",
         "Hotcue 1, Deck 1: Set, preview, jump to", "#FF3B30"},
        {"Pioneer DDJ-400", "DDJ-400", "pioneer_ddj_400", "PLAY/PAUSE (DECK1) - press - Play/Pause",
         "CUE (DECK1) - press - Set/Call Cue, Back Cue",
         "PAD 1 (DECK1) HOT CUE MODE - press - set hotcue", "#FF3B30"},
        {"Pioneer DDJ-FLX4", "DDJ-FLX4", "pioneer_ddj_flx4", "PLAY/PAUSE (DECK1) - press - Play/Pause",
         "CUE (DECK1) - press - Set/Call Cue, Back Cue",
         "PAD 1 (DECK1) HOT CUE MODE - press - set hotcue", "#FFB000"},
    };
    for (const ColourSkin &skin : skins) {
        emu::ControllerMapping colourMapping;
        colourMapping.name = QString::fromLatin1(skin.name);
        colourMapping.controllerId = QString::fromLatin1(skin.id);
        colourMapping.manual = QString::fromLatin1(skin.manual);
        const auto addButton = [&colourMapping](const char *key, const char *label, quint8 note) {
            emu::InputBinding binding;
            binding.group = QStringLiteral("[Channel1]");
            binding.key = QString::fromLatin1(key);
            binding.description = QString::fromLatin1(label);
            binding.status = 0x90;
            binding.midino = note;
            colourMapping.inputs.append(binding);
        };
        addButton("CHECK.play", skin.playLabel, 11);
        addButton("CHECK.cue", skin.cueLabel, 12);
        addButton("CHECK.pad", skin.padLabel, 0);
        EmulatorModel colourModel;
        QString colourError;
        if (!check(colourModel.load(colourMapping, xmlPath, {xmlPath}, QString(), layoutPath, &colourError),
                   "colour skin model loads")) {
            return 1;
        }
        const int colourPlay = findRow(colourModel, QStringLiteral("note:0:11"));
        const int colourCue = findRow(colourModel, QStringLiteral("note:0:12"));
        const int colourPad = findRow(colourModel, QStringLiteral("note:0:0"));
        colourModel.receiveMidi(QByteArray::fromHex("900B7F"));
        colourModel.receiveMidi(QByteArray::fromHex("900C7F"));
        colourModel.receiveMidi(QByteArray::fromHex("90007F"));
        if (!check(colourPlay >= 0 && colourCue >= 0 && colourPad >= 0
                       && colourModel.data(colourModel.index(colourPlay, 0), EmulatorModel::ColourRole)
                                  .toString()
                              == QLatin1String("#3DDC5A")
                       && colourModel.data(colourModel.index(colourCue, 0), EmulatorModel::ColourRole)
                                  .toString()
                              == QLatin1String("#FFB000")
                       && colourModel.data(colourModel.index(colourPad, 0), EmulatorModel::ColourRole)
                                  .toString()
                              == QLatin1String(skin.padColour),
                   "hardware colours for Play/Pause, CUE and pads")) {
            return 1;
        }
    }

    if (!check(!model.imageSource().isEmpty()
                   && model.imageSource().contains(QStringLiteral("pioneer_ddj_sb3"))
                   && QFile::exists(QStringLiteral(":/controller-images/pioneer_ddj_sb3.svg")),
               "build-time picture resource exists")) {
        return 1;
    }

    QQmlApplicationEngine engine;
    QObject::connect(&engine, &QQmlApplicationEngine::warnings, [](const QList<QQmlError> &warnings) {
        for (const QQmlError &warning : warnings) {
            std::fprintf(stderr, "qml: %s\n", qPrintable(warning.toString()));
        }
    });
    engine.rootContext()->setContextProperty(QStringLiteral("Emu"), &model);
    engine.loadFromModule(QStringLiteral("HaulerDj.ControllerEmu"), QStringLiteral("Main"));
    QCoreApplication::processEvents();
    if (!check(!engine.rootObjects().isEmpty() && engine.rootObjects().first() != nullptr,
               "QML surface loads")) {
        return 1;
    }
    engine.rootObjects().clear();
    QCoreApplication::processEvents();

    std::printf("emu-check: passed %d checks\n", passed);
    return 0;
}

} // namespace

int main(int argc, char *argv[])
{
    const Options options = parseArgs(argc, argv);
    if (!options.error.isEmpty()) {
        std::fprintf(stderr, "dj-controller-emu: %s\n", qPrintable(options.error));
        return 2;
    }
    if (options.help) {
        printUsage();
        return 0;
    }

    if (options.check) {
        if (qEnvironmentVariableIsEmpty("QT_QPA_PLATFORM")) {
            qputenv("QT_QPA_PLATFORM", "offscreen");
        }
        QGuiApplication app(argc, argv);
        return runCheck();
    }

    emu::ControllerMapping mapping;
    QString parseError;
    if (!emu::parseXmlFile(options.xmlPath, &mapping, &parseError)) {
        std::fprintf(stderr, "dj-controller-emu: %s\n", qPrintable(parseError));
        return 1;
    }
    for (const QString &warning : mapping.warnings) {
        std::fprintf(stderr, "dj-controller-emu: warning: %s\n", qPrintable(warning));
    }

    if (options.dump) {
        QCoreApplication app(argc, argv);
        EmulatorModel model;
        QString loadError;
        if (!model.load(mapping, options.xmlPath, options.files, options.image, options.layout, &loadError)) {
            std::fprintf(stderr, "dj-controller-emu: %s\n", qPrintable(loadError));
            return 1;
        }
        const QByteArray json = model.dumpJson();
        std::fwrite(json.constData(), 1, static_cast<size_t>(json.size()), stdout);
        std::fputc('\n', stdout);
        return 0;
    }

    QGuiApplication app(argc, argv);
    qputenv("QT_QUICK_CONTROLS_STYLE", "Fusion");
    QPalette palette;
    palette.setColor(QPalette::Window, QColor(QStringLiteral("#181818")));
    palette.setColor(QPalette::WindowText, QColor(QStringLiteral("#c8c8c8")));
    palette.setColor(QPalette::Base, QColor(QStringLiteral("#101010")));
    palette.setColor(QPalette::AlternateBase, QColor(QStringLiteral("#202020")));
    palette.setColor(QPalette::Text, QColor(QStringLiteral("#c8c8c8")));
    palette.setColor(QPalette::Button, QColor(QStringLiteral("#282828")));
    palette.setColor(QPalette::ButtonText, QColor(QStringLiteral("#c8c8c8")));
    palette.setColor(QPalette::BrightText, QColor(QStringLiteral("#f0f3f6")));
    palette.setColor(QPalette::Highlight, QColor(QStringLiteral("#5090f0")));
    palette.setColor(QPalette::HighlightedText, QColor(QStringLiteral("#f0f3f6")));
    app.setPalette(palette);

    EmulatorModel model;
    QString loadError;
    if (!model.load(mapping, options.xmlPath, options.files, options.image, options.layout, &loadError)) {
        std::fprintf(stderr, "dj-controller-emu: %s\n", qPrintable(loadError));
        return 1;
    }
    if (!model.startMidi(!options.noMidi, options.port, &loadError)) {
        std::fprintf(stderr, "dj-controller-emu: MIDI offline: %s\n", qPrintable(loadError));
    }

    QQmlApplicationEngine engine;
    engine.rootContext()->setContextProperty(QStringLiteral("Emu"), &model);
    engine.loadFromModule(QStringLiteral("HaulerDj.ControllerEmu"), QStringLiteral("Main"));
    if (engine.rootObjects().isEmpty()) {
        std::fprintf(stderr, "dj-controller-emu: the QML surface did not load\n");
        return 1;
    }
    return app.exec();
}
