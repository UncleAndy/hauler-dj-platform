// The settings window, checked the way a DJ would meet it: the button opens it, the sections are all there, choosing
// one turns the page, the panel stays inside the window, and the close button closes it.
//
// Geometry is part of the check: this shell is made for 1366×768, and a panel that reaches past the edge would be
// unusable on the screen the program is built for.

#include "Checks.h"

#include <QDir>
#include <QEventLoop>
#include <QFile>
#include <QJsonDocument>
#include <QJsonObject>
#include <QFileInfo>
#include <QUrl>
#include <QStandardPaths>
#include <QVariantMap>
#include <QQmlApplicationEngine>
#include <QSet>
#include <QTimer>
#include <QRectF>
#include <QPointF>
#include <QQuickWindow>

#include <cmath>
#include <functional>
#include <cstdio>

namespace {

/// Find an item by the name the QML gave it, in the tree the eye sees.
///
/// `findChild` walks the QObject parents, and an item created by a layout or a repeater is not always a QObject child
/// of the item that shows it — the buttons of the section list were in the window and invisible to it.
QQuickItem *named(QQuickItem *root, const QString &name)
{
    if (root == nullptr) {
        return nullptr;
    }
    if (root->objectName() == name) {
        return root;
    }
    for (QQuickItem *child : root->childItems()) {
        if (QQuickItem *found = named(child, name)) {
            return found;
        }
    }
    return nullptr;
}

/// Let the layouts run: a page that has just been turned has no geometry until the event loop has been through once.
void settle(int milliseconds)
{
    QEventLoop loop;
    QTimer::singleShot(milliseconds, &loop, &QEventLoop::quit);
    loop.exec();
}

/// The value the window would show for a path, asked the way the window asks.
double Settings_value(QQmlApplicationEngine &engine, const QString &path)
{
    auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"), QAnyStringView("Settings"));
    if (model == nullptr) {
        return 0.0;
    }
    QVariant answer;
    if (!QMetaObject::invokeMethod(model, "value", Q_RETURN_ARG(QVariant, answer), Q_ARG(QString, path))) {
        return 0.0;
    }
    return answer.toDouble();
}

/// The value as the file holds it, type and all: a number written as text is a different setting.
QVariant Settings_raw(QQmlApplicationEngine &engine, const QString &path)
{
    auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"), QAnyStringView("Settings"));
    if (model == nullptr) {
        return {};
    }
    QVariant answer;
    if (!QMetaObject::invokeMethod(model, "value", Q_RETURN_ARG(QVariant, answer), Q_ARG(QString, path))) {
        return {};
    }
    return answer;
}

/// One device's shape, asked the way the window asks.
QVariantMap Settings_shape(QQmlApplicationEngine &engine, const QString &device)
{
    auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"), QAnyStringView("Settings"));
    if (model == nullptr) {
        return {};
    }
    QVariantMap shape;
    if (!QMetaObject::invokeMethod(model, "deviceShape", Q_RETURN_ARG(QVariantMap, shape), Q_ARG(QString, device))) {
        return {};
    }
    return shape;
}

/// What the engine says about one device, the way the window's Check button asks.
QString Settings_describe(QQmlApplicationEngine &engine, const QString &device)
{
    auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"), QAnyStringView("Settings"));
    if (model == nullptr) {
        return {};
    }
    QString answer;
    if (!QMetaObject::invokeMethod(model, "describeDevice", Q_RETURN_ARG(QString, answer), Q_ARG(QString, device))) {
        return {};
    }
    return answer;
}

/// What the engine says its outputs are, asked the way the window asks.
QStringList Settings_devices(QQmlApplicationEngine &engine)
{
    auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"), QAnyStringView("Settings"));
    if (model == nullptr) {
        return {};
    }
    QStringList names;
    if (!QMetaObject::invokeMethod(model, "devices", Q_RETURN_ARG(QStringList, names))) {
        return {};
    }
    return names;
}

/// Press a button the way a click does: through the signal its handler is on.
bool press(QObject *button)
{
    return button != nullptr && QMetaObject::invokeMethod(button, "clicked");
}

} // namespace

namespace checks {

/// The master page: the preset bar is there, its list is the built-ins plus custom, and a preset saved
/// through the real button reaches the presets file and the list.
int runMasterPageCheck(QQmlApplicationEngine &engine, const QString &presetsFile,
                       const QString &settingsFile)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no window to put settings in\n");
        return 1;
    }
    auto *root = window->contentItem();
    QObject *settingsWindow = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindow == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings window in the shell\n");
        return 1;
    }
    auto *content = qobject_cast<QQuickItem *>(settingsWindow->property("contentItem").value<QObject *>());
    if (content == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no content\n");
        return 1;
    }
    QQuickItem *gear = named(root, QStringLiteral("settingsButton"));
    if (gear == nullptr || !press(gear) || !settingsWindow->property("visible").toBool()) {
        std::fprintf(stderr, "dj-ui: the settings button did not open the window\n");
        return 1;
    }
    settle(80);
    QQuickItem *button = named(content, QStringLiteral("settingsSection_master"));
    if (button == nullptr || !press(button)) {
        std::fprintf(stderr, "dj-ui: there is no master section to open\n");
        return 1;
    }
    settle(60);

    QQuickItem *bar = named(content, QStringLiteral("masterPresetBar"));
    QQuickItem *chooser = named(content, QStringLiteral("masterPresetChooser"));
    QQuickItem *nameField = named(content, QStringLiteral("masterPresetName"));
    QQuickItem *save = named(content, QStringLiteral("masterPresetSave"));
    QQuickItem *status = named(content, QStringLiteral("masterPresetStatus"));
    if (bar == nullptr || chooser == nullptr || nameField == nullptr || save == nullptr || status == nullptr) {
        std::fprintf(stderr, "dj-ui: the master page has no preset bar\n");
        return 1;
    }
    const QVariant model = chooser->property("model");
    const int listed = model.canConvert<QVariantList>() ? model.toList().size() : 0;
    if (listed < 6) {
        std::fprintf(stderr, "dj-ui: the preset list holds %d entries, wanted the five built-ins and custom\n",
                     listed);
        return 1;
    }
    const QString chosen = QStringLiteral("check-preset");
    nameField->setProperty("text", chosen);
    if (!press(save)) {
        std::fprintf(stderr, "dj-ui: the Save button does not answer a click\n");
        return 1;
    }
    settle(60);
    QFile file(presetsFile);
    if (!file.open(QIODevice::ReadOnly)) {
        std::fprintf(stderr, "dj-ui: the presets file was not written at %s\n", qPrintable(presetsFile));
        return 1;
    }
    const QJsonDocument document = QJsonDocument::fromJson(file.readAll());
    const QJsonObject saved = document.object().value(QStringLiteral("presets")).toObject();
    if (!saved.contains(chosen)) {
        std::fprintf(stderr, "dj-ui: the preset %s did not reach the file\n", qPrintable(chosen));
        return 1;
    }
    const QJsonObject values = saved.value(chosen).toObject();
    const double boost = values.value(QStringLiteral("boost_db")).toDouble(-1.0);
    const int bands = values.value(QStringLiteral("bands")).toInt(0);
    const QString limiter = values.value(QStringLiteral("limiter")).toString();
    if (limiter.isEmpty() || bands <= 0) {
        std::fprintf(stderr, "dj-ui: the saved preset has no values (limiter \"%s\", bands %d)\n",
                     qPrintable(limiter), bands);
        return 1;
    }
    const QVariant after = chooser->property("model");
    bool listed_after = false;
    for (const QVariant &entry : after.toList()) {
        if (entry.toString() == chosen) {
            listed_after = true;
        }
    }
    if (!listed_after) {
        std::fprintf(stderr, "dj-ui: the saved preset is not in the list\n");
        return 1;
    }
    // Choosing a built-in has to write its numbers into the engine's file — that is the whole promise of
    // the list. The combo box's own `activated` handler is what the hand triggers; here the same two
    // functions it calls are invoked, so the values go through the same path.
    QVariant club;
    if (!QMetaObject::invokeMethod(bar, "presetByName", Q_RETURN_ARG(QVariant, club),
                                   Q_ARG(QVariant, QStringLiteral("club")))
        || !club.isValid()) {
        std::fprintf(stderr, "dj-ui: the preset list does not know \"club\"\n");
        return 1;
    }
    QMetaObject::invokeMethod(bar, "apply", Q_ARG(QVariant, club));
    settle(80);
    // And the engine's file is where the choice lands: the preset is a label, the numbers are the truth.
    QFile settingsDocument(settingsFile);
    if (!settingsDocument.open(QIODevice::ReadOnly)) {
        std::fprintf(stderr, "dj-ui: the engine settings file was not written at %s\n",
                     qPrintable(settingsFile));
        return 1;
    }
    const QString written = QString::fromUtf8(settingsDocument.readAll());
    if (!written.contains(QStringLiteral("boost_db = 3"))
        || !written.contains(QStringLiteral("bands = 3"))) {
        std::fprintf(stderr, "dj-ui: choosing \"club\" did not write its numbers into %s\n",
                     qPrintable(settingsFile));
        return 1;
    }
    // The row above has to show what the preset chose, not what it showed before: the list and the
    // rows are two views of one file.
    QQuickItem *limiterChoice = named(content, QStringLiteral("settingChoice_engine_master_limiter"));
    QQuickItem *boostRow = named(content, QStringLiteral("settingRow_engine_master_boost_db"));
    if (limiterChoice == nullptr || boostRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the master page has no processing row to watch\n");
        return 1;
    }
    const QString shown = limiterChoice->property("currentText").toString();
    if (shown != QStringLiteral("adaptive")) {
        std::fprintf(stderr, "dj-ui: the processing row still shows \"%s\" after choosing club\n",
                     qPrintable(shown));
        return 1;
    }
    if (!boostRow->isVisible()) {
        std::fprintf(stderr, "dj-ui: the maximizer's rows are hidden while the maximizer is in force\n");
        return 1;
    }
    // A hand on the processing row makes the combination nobody's preset: the list has to say custom
    // even though a preset's label is still in the file (owner's report, 30.11).
    QQuickItem *limiterRow = named(content, QStringLiteral("settingRow_engine_master_limiter"));
    if (limiterRow == nullptr
        || !QMetaObject::invokeMethod(limiterRow, "write", Q_ARG(QVariant, QStringLiteral("off")))) {
        std::fprintf(stderr, "dj-ui: the processing row did not take a hand-written value\n");
        return 1;
    }
    settle(80);
    const QString presetAfterHand = chooser->property("currentText").toString();
    if (presetAfterHand != QStringLiteral("custom")) {
        std::fprintf(stderr, "dj-ui: after changing the processing by hand the preset list says \"%s\"\n",
                     qPrintable(presetAfterHand));
        return 1;
    }
    // And back to the limiter that needs none of them: the row follows, the five rows go away.
    QVariant peak;
    if (!QMetaObject::invokeMethod(bar, "presetByName", Q_RETURN_ARG(QVariant, peak),
                                   Q_ARG(QVariant, QStringLiteral("peak (current)")))
        || !peak.isValid()) {
        std::fprintf(stderr, "dj-ui: the preset list does not know \"peak (current)\"\n");
        return 1;
    }
    QMetaObject::invokeMethod(bar, "apply", Q_ARG(QVariant, peak));
    settle(80);
    const QString back = limiterChoice->property("currentText").toString();
    if (back != QStringLiteral("peak")) {
        std::fprintf(stderr, "dj-ui: the processing row did not follow \"peak (current)\" (shows \"%s\")\n",
                     qPrintable(back));
        return 1;
    }
    if (boostRow->isVisible()) {
        std::fprintf(stderr, "dj-ui: the maximizer's rows stayed on screen with the peak limiter\n");
        return 1;
    }
    std::fprintf(stdout,
                 "dj-ui: the master page lists %d presets, and Save wrote \"%s\" (limiter %s, boost %.1f, "
                 "bands %d) into %s\n",
                 listed, qPrintable(chosen), qPrintable(limiter), boost, bands,
                 qPrintable(presetsFile));
    std::fprintf(stdout, "dj-ui: choosing \"club\" wrote boost 3 dB and three bands into %s\n",
                 qPrintable(settingsFile));
    QQuickItem *monoRow = named(content, QStringLiteral("settingRow_engine_master_output_mono"));
    if (monoRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the master page has no Output to mono row\n");
        return 1;
    }
    if (monoRow->property("label").toString() != QStringLiteral("Output to mono")) {
        std::fprintf(stderr, "dj-ui: the mono row is labelled \"%s\"\n",
                     qPrintable(monoRow->property("label").toString()));
        return 1;
    }
    if (monoRow->property("hint").toString().trimmed().isEmpty()) {
        std::fprintf(stderr, "dj-ui: the Output to mono row has no hint\n");
        return 1;
    }
    if (!QMetaObject::invokeMethod(monoRow, "write", Q_ARG(QVariant, true))) {
        std::fprintf(stderr, "dj-ui: the Output to mono row did not take a switch\n");
        return 1;
    }
    settle(80);
    QFile monoDocument(settingsFile);
    if (!monoDocument.open(QIODevice::ReadOnly)) {
        std::fprintf(stderr, "dj-ui: the engine settings file was not readable after mono\n");
        return 1;
    }
    if (!QString::fromUtf8(monoDocument.readAll()).contains(QStringLiteral("output_mono = true"))) {
        std::fprintf(stderr, "dj-ui: switching Output to mono did not reach %s\n",
                     qPrintable(settingsFile));
        return 1;
    }
    if (!monoRow->property("current").toBool()) {
        std::fprintf(stderr, "dj-ui: the Output to mono row does not show the stored switch\n");
        return 1;
    }
    std::fprintf(stdout,
                 "dj-ui: the processing row follows a preset (club → adaptive, peak → peak), the "
                 "maximizer's rows appear with it and hide again, and a hand on the row says custom\n");
    std::fprintf(stdout,
                 "dj-ui: Output to mono is on the master page and writes output_mono = true\n");
    return 0;
}

int runDeviceUseCheck(QQmlApplicationEngine &engine, const QString &settingsFile)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no window to put settings in\n");
        return 1;
    }
    auto *content = window->contentItem();
    // The caller seeds the file with a registered, switched-off controller before the window starts: the table
    // is built once, when the shell loads, and reads the devices from the file as it stands then.

    QQuickItem *gear = named(content, QStringLiteral("settingsButton"));
    if (gear == nullptr || !press(gear)) {
        std::fprintf(stderr, "dj-ui: the settings button does not answer a click\n");
        return 1;
    }
    settle(80);
    QObject *settingsWindow = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindow == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings window in the shell\n");
        return 1;
    }
    auto *inside = qobject_cast<QQuickItem *>(settingsWindow->property("contentItem").value<QObject *>());
    if (inside == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no content\n");
        return 1;
    }
    if (!press(named(inside, QStringLiteral("settingsSection_controller")))) {
        std::fprintf(stderr, "dj-ui: the controller section does not answer a click\n");
        return 1;
    }
    auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                    QAnyStringView("Settings"));
    QStringList rows;
    if (model == nullptr
        || !QMetaObject::invokeMethod(model, "controllerStatus", Q_RETURN_ARG(QStringList, rows))
        || rows.isEmpty()) {
        std::fprintf(stderr, "dj-ui: the table has no controller rows to switch on\n");
        return 1;
    }
    // The table asks the controller service, which is a process: the rows exist only after it has answered.
    QQuickItem *use = nullptr;
    for (int attempt = 0; attempt < 40 && use == nullptr; ++attempt) {
        settle(100);
        use = named(inside, QStringLiteral("deviceUse"));
    }
    if (use == nullptr) {
        QQuickItem *devicesRow = named(inside, QStringLiteral("settingRow_devices"));
        QString tree;
        if (devicesRow != nullptr) {
            tree = QStringLiteral("%1x%2: ").arg(devicesRow->width()).arg(devicesRow->height());
            const std::function<void(QQuickItem *, int)> dump = [&](QQuickItem *node, int depth) {
                if (depth > 6 || tree.size() > 600) {
                    return;
                }
                for (QQuickItem *child : node->childItems()) {
                    const QString name = child->objectName();
                    tree += (name.isEmpty() ? QStringLiteral("·") : name) + QLatin1Char(' ');
                    dump(child, depth + 1);
                }
            };
            dump(devicesRow, 0);
        } else {
            tree = QStringLiteral("no row");
        }
        std::fprintf(stderr,
                     "dj-ui: the controllers table has no Use switch — seed the settings file with a "
                     "switched-off controller first (rows: %s; tree: %s)\n",
                     qPrintable(rows.join(QStringLiteral(" ; "))), qPrintable(tree));
        return 1;
    }
    if (use->property("checked").toBool()) {
        std::fprintf(stderr, "dj-ui: the switch of a switched-off device reads on\n");
        return 1;
    }
    // The press the DJ makes, through the very function the switch's `onToggled` calls: a Switch in an
    // offscreen window does not emit `toggled` for a programmatic `checked`, and poking the signal instead of
    // the handler would test the test.
    QQuickItem *block = named(inside, QStringLiteral("devicesBlock"));
    if (block == nullptr) {
        std::fprintf(stderr, "dj-ui: the controllers block is not there\n");
        return 1;
    }
    QVariantList parts;
    for (const QString &piece : rows.first().split(QLatin1Char('|'))) {
        parts << piece;
    }
    if (!QMetaObject::invokeMethod(block, "useToggled", Q_ARG(QVariant, true),
                                   Q_ARG(QVariant, parts))) {
        std::fprintf(stderr, "dj-ui: the block refused the Use press\n");
        return 1;
    }
    settle(900);

    QFile written(settingsFile);
    if (!written.open(QIODevice::ReadOnly | QIODevice::Text)) {
        std::fprintf(stderr, "dj-ui: the settings file vanished at %s\n", qPrintable(settingsFile));
        return 1;
    }
    const QString text = QString::fromUtf8(written.readAll());
    // The device's own line, not the global switch: `[controller] enabled = true` was already there.
    if (text.contains(QStringLiteral("enabled = false"))) {
        std::fprintf(stderr, "dj-ui: pressing Use wrote nothing into %s\n", qPrintable(settingsFile));
        return 1;
    }
    // And what a restart would read: the same question the window asks for its table.
    rows.clear();
    if (!QMetaObject::invokeMethod(model, "controllerStatus", Q_RETURN_ARG(QStringList, rows))) {
        std::fprintf(stderr, "dj-ui: the model does not answer controllerStatus\n");
        return 1;
    }
    bool seen_on = false;
    for (const QString &row : rows) {
        const QStringList parts = row.split(QLatin1Char('|'));
        if (parts.size() >= 6 && parts.at(5) == QStringLiteral("on")) {
            seen_on = true;
        }
    }
    if (!seen_on) {
        std::fprintf(stderr, "dj-ui: the table still reads the device as off after Use: %s\n",
                     qPrintable(rows.join(QStringLiteral(" ; "))));
        return 1;
    }
    // The other switch the DJ meets: a node nobody claimed yet. The scan prints it with an empty name, and
    // Use has to register it under the family's name (owner's case: the row says s4mk3 and nothing is saved).
    QVariantList fresh;
    for (const QString &piece : QStringLiteral("||z1|usb-0000:00:14.0-3|Present|off|")
                                     .split(QLatin1Char('|'))) {
        fresh << piece;
    }
    // A direct call: a QML function that returns nothing needs the connection type spelled out, otherwise
    // `invokeMethod` finds the name, reports success and dispatches to nobody.
    if (!QMetaObject::invokeMethod(block, "useToggled", Qt::DirectConnection, Q_ARG(QVariant, true),
                                   Q_ARG(QVariant, fresh))) {
        std::fprintf(stderr, "dj-ui: the block refused the Use press on a fresh node\n");
        return 1;
    }
    settle(900);
    {
        QFile after(settingsFile);
        if (!after.open(QIODevice::ReadOnly | QIODevice::Text)) {
            std::fprintf(stderr, "dj-ui: the settings file vanished at %s\n", qPrintable(settingsFile));
            return 1;
        }
        const QString text = QString::fromUtf8(after.readAll());
        if (!text.contains(QStringLiteral("name = \"z1\""))) {
            std::fprintf(stderr, "dj-ui: Use on a fresh node registered nothing: %s\n",
                         qPrintable(text));
            return 1;
        }
    }
    std::fprintf(stdout,
                 "dj-ui: Use writes enabled into %s and the row reads it back as on\n",
                 qPrintable(settingsFile));
    return 0;
}

/// The profile manager of the controller the DJ is working on.
///
/// Two reports, one cause: the table is re-read after every write, and a list handed a new model forgets where the
/// cursor was — so a New or a Copy threw the cursor to the top. And a click on a row did not ask the picker what that
/// row runs, so coming back to a controller showed the profile of the row visited before it, usually "default".
int runProfileUseCheck(QQmlApplicationEngine &engine, const QString &settingsFile)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no window to put settings in\n");
        return 1;
    }
    auto *content = window->contentItem();
    // The caller seeds the file with two registered controllers before the window starts, and a data folder of its
    // own: the check makes real profile files, and they must not land in the DJ's collection of them.

    QQuickItem *gear = named(content, QStringLiteral("settingsButton"));
    if (gear == nullptr || !press(gear)) {
        std::fprintf(stderr, "dj-ui: the settings button does not answer a click\n");
        return 1;
    }
    settle(80);
    QObject *settingsWindow = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindow == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings window in the shell\n");
        return 1;
    }
    auto *inside = qobject_cast<QQuickItem *>(settingsWindow->property("contentItem").value<QObject *>());
    if (inside == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no content\n");
        return 1;
    }
    if (!press(named(inside, QStringLiteral("settingsSection_controller")))) {
        std::fprintf(stderr, "dj-ui: the controller section does not answer a click\n");
        return 1;
    }
    auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                     QAnyStringView("Settings"));
    if (model == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings model to ask\n");
        return 1;
    }
    // The rows are a process's answer: they appear once the controller service has spoken.
    QQuickItem *block = nullptr;
    QQuickItem *pick = nullptr;
    for (int attempt = 0; attempt < 40 && (block == nullptr || pick == nullptr); ++attempt) {
        settle(100);
        block = named(inside, QStringLiteral("devicesBlock"));
        pick = named(inside, QStringLiteral("deviceProfilePick"));
    }
    if (block == nullptr || pick == nullptr) {
        std::fprintf(stderr, "dj-ui: the controllers table has no profile picker\n");
        return 1;
    }

    const auto picker = [pick]() { return pick->property("currentText").toString(); };
    const auto chosenName = [](const QStringList &rows, int index) {
        return index >= 0 && index < rows.size() ? rows.at(index).section(QLatin1Char('|'), 0, 0) : QString();
    };
    QStringList rows;
    const auto readRows = [&]() {
        rows.clear();
        return QMetaObject::invokeMethod(model, "controllerStatus", Q_RETURN_ARG(QStringList, rows));
    };
    const auto chooseRow = [block](const QString &name) {
        // The click on a row, through the function behind it.
        // A QML function takes and returns QVariant: `selectByName(QString)` is not a method the engine has.
        return QMetaObject::invokeMethod(block, "selectByName", Qt::DirectConnection, Q_ARG(QVariant, name))
            && QMetaObject::invokeMethod(block, "syncProfilePick", Qt::DirectConnection);
    };
    if (!readRows()) {
        std::fprintf(stderr, "dj-ui: the model does not answer controllerStatus\n");
        return 1;
    }
    if (!chooseRow(QStringLiteral("s4mk3"))) {
        std::fprintf(stderr, "dj-ui: the table will not choose the S4's row\n");
        return 1;
    }
    settle(120);
    if (chosenName(rows, block->property("chosen").toInt()) != QStringLiteral("s4mk3")) {
        std::fprintf(stderr, "dj-ui: the table chose %s instead of the S4\n",
                     qPrintable(chosenName(rows, block->property("chosen").toInt())));
        return 1;
    }
    if (picker() != QStringLiteral("default")) {
        std::fprintf(stderr, "dj-ui: a controller with no profile of its own shows %s\n", qPrintable(picker()));
        return 1;
    }

    // New: the profile is made the controller's own at once, and the picker shows it (owner's request, 01.12).
    QVariant created;
    if (!QMetaObject::invokeMethod(block, "newProfile", Qt::DirectConnection, Q_RETURN_ARG(QVariant, created),
                                   Q_ARG(QVariant, QStringLiteral("club")))) {
        std::fprintf(stderr, "dj-ui: the block refused to make a profile\n");
        return 1;
    }
    if (!created.toBool()) {
        std::fprintf(stderr, "dj-ui: the controller service made no profile\n");
        return 1;
    }
    settle(200);
    if (picker() != QStringLiteral("club")) {
        std::fprintf(stderr, "dj-ui: after New the picker shows %s\n", qPrintable(picker()));
        return 1;
    }
    if (!readRows()) {
        std::fprintf(stderr, "dj-ui: the model does not answer controllerStatus\n");
        return 1;
    }
    int s4 = -1;
    int f1 = -1;
    for (int index = 0; index < rows.size(); ++index) {
        if (chosenName(rows, index) == QStringLiteral("s4mk3")) {
            s4 = index;
        } else if (chosenName(rows, index) == QStringLiteral("f1")) {
            f1 = index;
        }
    }
    if (s4 < 0 || f1 < 0) {
        std::fprintf(stderr, "dj-ui: the seeded controllers are not in the table: %s\n",
                     qPrintable(rows.join(QStringLiteral(" ; "))));
        return 1;
    }
    // The cursor stayed on the controller the profile was made for, not at the top of the list.
    if (block->property("chosen").toInt() != s4) {
        std::fprintf(stderr, "dj-ui: after New the cursor stands on %s, not on the S4\n",
                     qPrintable(chosenName(rows, block->property("chosen").toInt())));
        return 1;
    }

    // Away to the other controller and back: the picker must show what the S4 runs, not what f1 runs.
    if (!chooseRow(QStringLiteral("f1"))) {
        std::fprintf(stderr, "dj-ui: the table will not choose the f1's row\n");
        return 1;
    }
    settle(120);
    if (!chooseRow(QStringLiteral("s4mk3"))) {
        std::fprintf(stderr, "dj-ui: the table will not choose the S4's row again\n");
        return 1;
    }
    settle(120);
    if (picker() != QStringLiteral("club")) {
        std::fprintf(stderr,
                     "dj-ui: coming back to the controller shows %s instead of the profile it runs\n",
                     qPrintable(picker()));
        return 1;
    }

    // Copy: the copy becomes the controller's own, and the picker switches to it.
    QVariant copied;
    if (!QMetaObject::invokeMethod(block, "copyProfile", Qt::DirectConnection, Q_RETURN_ARG(QVariant, copied),
                                   Q_ARG(QVariant, QStringLiteral("club2")))) {
        std::fprintf(stderr, "dj-ui: the block refused to copy a profile\n");
        return 1;
    }
    if (!copied.toBool()) {
        std::fprintf(stderr, "dj-ui: the controller service copied nothing\n");
        return 1;
    }
    settle(200);
    if (picker() != QStringLiteral("club2")) {
        std::fprintf(stderr, "dj-ui: after Copy the picker shows %s\n", qPrintable(picker()));
        return 1;
    }
    if (block->property("chosen").toInt() != s4) {
        std::fprintf(stderr, "dj-ui: after Copy the cursor left the controller\n");
        return 1;
    }

    // And what the next start reads: the file holds the profile the DJ set.
    QFile file(settingsFile);
    if (!file.open(QIODevice::ReadOnly | QIODevice::Text)) {
        std::fprintf(stderr, "dj-ui: the settings file vanished at %s\n", qPrintable(settingsFile));
        return 1;
    }
    const QString text = QString::fromUtf8(file.readAll());
    if (!text.contains(QStringLiteral("profile = \"club2\""))) {
        std::fprintf(stderr, "dj-ui: the file does not keep the controller's profile: %s\n",
                     qPrintable(text));
        return 1;
    }
    std::fprintf(stderr,
                 "dj-ui: a new and a copied profile become the controller's own, the cursor stays on it, and coming "
                 "back to the row shows the profile it runs\n");
    return 0;
}

int runSettingsWindowCheck(
    QQmlApplicationEngine &engine,
    std::unique_ptr<BridgeClient> &bridge,
    const QString &settingsFile
)
{
    Q_UNUSED(bridge);
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no window to put settings in\n");
        return 1;
    }
    auto *root = window->contentItem();

    // The settings window is a modal popup, so it is not an item in the window's tree: the popup object holds the
    // visibility and the methods, and its content item holds the rows.
    QObject *settingsWindow = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindow == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings window in the shell\n");
        return 1;
    }
    auto *content = qobject_cast<QQuickItem *>(settingsWindow->property("contentItem").value<QObject *>());
    if (content == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no content\n");
        return 1;
    }
    const auto isOpen = [&settingsWindow] { return settingsWindow->property("visible").toBool(); };
    const auto findInWindow = [&content](const QString &name) { return named(content, name); };

    QQuickItem *gear = named(root, QStringLiteral("settingsButton"));
    if (gear == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no button that opens the settings window\n");
        return 1;
    }
    if (!press(gear) || !isOpen()) {
        std::fprintf(stderr, "dj-ui: the settings button did not open the window\n");
        return 1;
    }

    // A popup lays its content out on the next turn of the loop, and a panel measured before that is a panel of no size.
    settle(80);

    // Rec belongs on the window's own centre line, level with the buttons at the ends of the strip
    // (owner's request, 30.11). Two numbers: half the window, and the vertical centre of the gear.
    {
        QQuickItem *record = named(root, QStringLiteral("recordButton"));
        QQuickItem *gearButton = named(root, QStringLiteral("settingsButton"));
        if (record == nullptr || gearButton == nullptr) {
            std::fprintf(stderr, "dj-ui: the strip has no record or settings button\n");
            return 1;
        }
        const QRectF recordRect(record->mapToScene(QPointF(0, 0)), record->size());
        const QRectF gearRect(gearButton->mapToScene(QPointF(0, 0)), gearButton->size());
        const double centre = root->width() / 2.0;
        if (std::abs(recordRect.center().x() - centre) > 2.0) {
            std::fprintf(stderr,
                         "dj-ui: the record button stands at %.0f, not on the window's centre %.0f "
                         "(content %.0f, parent %s %.0f at %.0f)\n",
                         recordRect.center().x(), centre, window->contentItem()->width(),
                         record->parentItem() == nullptr
                             ? "none"
                             : record->parentItem()->metaObject()->className(),
                         record->parentItem() == nullptr ? 0.0 : record->parentItem()->width(),
                         record->parentItem() == nullptr
                             ? 0.0
                             : record->parentItem()->mapToScene(QPointF(0, 0)).x());
            return 1;
        }
        if (std::abs(recordRect.center().y() - gearRect.center().y()) > 2.0) {
            std::fprintf(stderr,
                         "dj-ui: the record button is not on the strip's line (%.0f and %.0f)\n",
                         recordRect.center().y(), gearRect.center().y());
            return 1;
        }
        std::fprintf(stdout,
                     "dj-ui: the record button stands on the window's centre (%.0f of %.0f) and level "
                     "with the strip\n",
                     recordRect.center().x(), centre);
    }


    // The order here is the order of the buttons in the window: the page a section turns to is its
    // index in this list, so a section added to the window is added here too.
    // The pages in the order the window shows them: a page added between two others must not move this
    // list's meaning, so it is the window's own order that is read, and the names only name the buttons.
    // A section and the page it opens, by name on both sides. The list used to be an order — the button at index i had
    // to raise page i — and every section added afterwards broke the whole gate: Preview and Auto-mix arrived, AI moved
    // from page 5 to page 6, and the check failed with "page 6, wanted 4" about a window that was right. A name cannot
    // go stale.
    const QVector<QPair<QString, QString>> sections = {
        {QStringLiteral("sound"), QStringLiteral("Sound")},
        {QStringLiteral("analysis"), QStringLiteral("Analysis")},
        {QStringLiteral("master"), QStringLiteral("Master")},
        {QStringLiteral("osc"), QStringLiteral("OSC")},
        {QStringLiteral("midi_clock"), QStringLiteral("MIDI clock")},
        {QStringLiteral("link"), QStringLiteral("Ableton Link")},
        {QStringLiteral("record"), QStringLiteral("Recording")},
        {QStringLiteral("preview"), QStringLiteral("Preview")},
        {QStringLiteral("automix"), QStringLiteral("Auto-mix")},
        {QStringLiteral("ai"), QStringLiteral("AI")},
        {QStringLiteral("library"), QStringLiteral("Library")},
        {QStringLiteral("mixer"), QStringLiteral("Mixer")},
        {QStringLiteral("effects"), QStringLiteral("Effects")},
        {QStringLiteral("interface"), QStringLiteral("Interface")},
        {QStringLiteral("controller"), QStringLiteral("Controller")},
        {QStringLiteral("diagnostics"), QStringLiteral("Diagnostics")},
        {QStringLiteral("mcp"), QStringLiteral("MCP")},
        {QStringLiteral("keyboard"), QStringLiteral("Keyboard")},
        {QStringLiteral("about"), QStringLiteral("About")},
    };
    for (const auto &section : sections) {
        if (findInWindow(QStringLiteral("settingsSection_") + section.first) == nullptr) {
            std::fprintf(stderr, "dj-ui: the settings window has no %s section\n", qPrintable(section.first));
            return 1;
        }
    }

    QQuickItem *panel = findInWindow(QStringLiteral("settingsPanel"));
    if (panel == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no panel to measure\n");
        return 1;
    }
    const QRectF inside = panel->mapRectToScene(QRectF(0, 0, panel->width(), panel->height()));
    const QRectF bounds(0, 0, window->width(), window->height());
    if (inside.width() < 320.0 || inside.height() < 240.0) {
        std::fprintf(stderr, "dj-ui: the settings panel has no size: %.0fx%.0f\n", inside.width(), inside.height());
        return 1;
    }
    if (!bounds.contains(inside)) {
        std::fprintf(stderr, "dj-ui: the settings panel leaves the window: %.0f,%.0f %.0fx%.0f in %.0fx%.0f\n",
                     inside.x(), inside.y(), inside.width(), inside.height(), bounds.width(), bounds.height());
        return 1;
    }

    // The list of sections is a margin, not a page: the parameters the DJ came for need the room (owner's report,
    // 21.11 — the buttons took the whole window and nothing could be set).
    QQuickItem *nav = findInWindow(QStringLiteral("settingsNav"));
    QQuickItem *pageArea = findInWindow(QStringLiteral("settingsContent"));
    if (nav == nullptr || pageArea == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no list and no page to measure\n");
        return 1;
    }
    settle(60);
    const double navWidth = nav->width();
    const double contentWidth = pageArea->width();
    if (navWidth > 220.0 || contentWidth < panel->width() * 0.55) {
        std::fprintf(stderr,
                     "dj-ui: the sections take %.0f px of a %.0f px panel, leaving %.0f px for the settings\n",
                     navWidth, panel->width(), contentWidth);
        return 1;
    }

    // The device is chosen from the outputs the engine names, not typed: a text field where a list belongs is what the
    // owner saw on his own machine (report, 21.11).
    {
        QQuickItem *deviceRow = findInWindow(QStringLiteral("settingRow_engine_audio_device"));
        if (deviceRow == nullptr) {
            std::fprintf(stderr, "dj-ui: the sound page has no device line\n");
            return 1;
        }
        const QStringList devices = Settings_devices(engine);
        if (!devices.isEmpty()) {
            // The row offers what the engine listed: the same names, in the same order, plus the stored one if it is
            // no longer plugged in.
            const QVariantList offered = deviceRow->property("offered").toList();
            if (offered.size() < devices.size()) {
                std::fprintf(stderr, "dj-ui: the device line offers %lld names and the engine named %lld\n",
                             static_cast<long long>(offered.size()), static_cast<long long>(devices.size()));
                return 1;
            }
            for (const QString &name : devices) {
                bool found = false;
                for (const QVariant &one : offered) {
                    if (one.toString() == name) {
                        found = true;
                        break;
                    }
                }
                if (!found) {
                    std::fprintf(stderr, "dj-ui: the device line does not offer %s\n", qPrintable(name));
                    return 1;
                }
            }
            if (!deviceRow->property("asList").toBool()) {
                std::fprintf(stderr, "dj-ui: the device line is not a list, though the engine named %lld outputs\n",
                             static_cast<long long>(devices.size()));
                return 1;
            }
            std::fprintf(stderr, "dj-ui: the device line offers the engine's %lld outputs, the default first\n",
                         static_cast<long long>(devices.size()));
        } else {
            std::fprintf(stderr, "dj-ui: the engine named no outputs here; the device line says so and takes a name\n");
        }
    }

    // The headphones: three modes, and the engine decides what each of them means (owner's decision, 21.11).
    // `auto` takes the main interface and its spare channels; `same_device` keeps that interface and lets the DJ pick;
    // `device` names another interface. Where the interface has no spare pair the cue is off and both channels read
    // "None".
    {
        QQuickItem *modeRow = findInWindow(QStringLiteral("settingRow_engine_audio_headphones_mode"));
        QQuickItem *deviceRow = findInWindow(QStringLiteral("settingRow_engine_audio_headphones_device"));
        QQuickItem *leftRow = findInWindow(QStringLiteral("settingRow_engine_audio_headphones_pair"));
        if (modeRow == nullptr || deviceRow == nullptr || leftRow == nullptr) {
            std::fprintf(stderr, "dj-ui: the sound page has no headphone lines\n");
            return 1;
        }
        QQuickItem *mainRow = findInWindow(QStringLiteral("settingRow_engine_audio_master"));
        if (mainRow == nullptr) {
            std::fprintf(stderr, "dj-ui: the sound page has no main channel line\n");
            return 1;
        }
        auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                          QAnyStringView("Settings"));
        if (model == nullptr) {
            std::fprintf(stderr, "dj-ui: the settings model is not reachable from the check\n");
            return 1;
        }
        const QString mainDevice = QString::fromUtf8(qgetenv("HAULER_CHECK_DEVICE"));
        const QVariantMap shape = Settings_shape(engine, mainDevice);
        const int channels = shape.value(QStringLiteral("channels")).toInt();

        // The main output is one channel per row, and the list is the device's own numbering — never "None", because a
        // main output with a hole is not a route.
        if (!mainRow->property("open").toBool()) {
            std::fprintf(stderr, "dj-ui: the main channel line is locked\n");
            return 1;
        }
        const QVariantList mainOffered = mainRow->property("offered").toList();
        if (channels > 0 && mainOffered.size() < channels) {
            std::fprintf(stderr, "dj-ui: the main channel line offers %lld of %d channels\n",
                         static_cast<long long>(mainOffered.size()), channels);
            return 1;
        }
        for (const QVariant &one : mainOffered) {
            if (one.toString() == QStringLiteral("None")) {
                std::fprintf(stderr, "dj-ui: the main channel line offers None\n");
                return 1;
            }
        }

        // `auto`: the interface picks for itself, so nothing here is the DJ's to change.
        for (const char *mode : { "auto", "same_device", "device" }) {
            bool applied = false;
            if (!QMetaObject::invokeMethod(model, "applyHeadphoneMode", Q_RETURN_ARG(bool, applied),
                                           Q_ARG(QString, QString::fromLatin1(mode)))) {
                std::fprintf(stderr, "dj-ui: the engine refused to resolve the %s mode\n", mode);
                return 1;
            }
            settle(60);
            const bool deviceOpen = deviceRow->property("open").toBool();
            const bool leftOpen = leftRow->property("open").toBool();
            const bool wantedDeviceOpen = QString::fromLatin1(mode) == QStringLiteral("device");
            if (deviceOpen != wantedDeviceOpen) {
                std::fprintf(stderr, "dj-ui: in the %s mode the headphone device is %s\n", mode,
                             deviceOpen ? "open" : "locked");
                return 1;
            }
            if (wantedDeviceOpen) {
                // Choosing a device has to give channels: the rows were greyed out and empty after the device was picked,
                // which is the owner's report of 21.11.
                const QStringList devices = Settings_devices(engine);
                QString cueDevice;
                for (const QString &name : devices) {
                    if (name != mainDevice) {
                        cueDevice = name;
                        break;
                    }
                }
                if (cueDevice.isEmpty() && !devices.isEmpty()) {
                    cueDevice = devices.first();
                }
                if (!cueDevice.isEmpty()
                    && QMetaObject::invokeMethod(deviceRow, "write", Q_ARG(QVariant, QVariant(cueDevice)))) {
                    settle(80);
                    if (!leftRow->property("open").toBool()) {
                        std::fprintf(stderr,
                                     "dj-ui: after choosing the device %s the cue channels stayed locked\n",
                                     qPrintable(cueDevice));
                        return 1;
                    }
                    const QVariantMap cueShape = Settings_shape(engine, cueDevice);
                    const int cueChannels = cueShape.value(QStringLiteral("channels")).toInt();
                    const int offered = leftRow->property("offered").toList().size();
                    // Every channel of the chosen device plus "None": a cue interface has all of them free.
                    if (cueChannels > 0 && offered < cueChannels) {
                        std::fprintf(stderr, "dj-ui: the cue line offers %d channels of %s, which has %d\n", offered,
                                     qPrintable(cueDevice), cueChannels);
                        return 1;
                    }
                    if (leftRow->property("currentText").toString() == QStringLiteral("None")) {
                        std::fprintf(stderr, "dj-ui: the cue channels read None right after a device with channels\n");
                        return 1;
                    }
                    std::fprintf(stderr,
                                 "dj-ui: choosing %s gave %d cue channels, and the line reads channel %s\n",
                                 qPrintable(cueDevice), offered,
                                 qPrintable(leftRow->property("currentText").toString()));
                }
                std::fprintf(stderr, "dj-ui: the %s mode leaves the device and the channels to the DJ\n", mode);
                continue;
            }
            // The spare-pair question is the engine's: a stereo interface has none, and then the channels read "None".
            const bool spare = leftOpen;
            if (channels >= 4 && !spare) {
                std::fprintf(stderr, "dj-ui: in the %s mode %d channels were left without a cue\n", mode, channels);
                return 1;
            }
            if (channels < 4) {
                if (spare) {
                    std::fprintf(stderr, "dj-ui: in the %s mode a stereo interface offered cue channels\n", mode);
                    return 1;
                }
                for (QQuickItem *row : { leftRow }) {
                    if (row->property("currentText").toString() != QStringLiteral("None")) {
                        std::fprintf(stderr, "dj-ui: in the %s mode the cue channel reads %s, not None\n", mode,
                                     qPrintable(row->property("currentText").toString()));
                        return 1;
                    }
                }
            }
            std::fprintf(stderr, "dj-ui: the %s mode keeps the main device, %s\n", mode,
                         spare ? "the spare pair for the cue" : "and has no spare pair, so the cue is None");
        }

        // The interface that carries the cue has its own check, and it answers about that device: the point of the line is
        // the second card, not a repeat of the first (owner's decision, 21.11).
        QQuickItem *checkRow = findInWindow(QStringLiteral("settingRow_headphoneDeviceCheck"));
        if (checkRow == nullptr) {
            std::fprintf(stderr, "dj-ui: the sound page has no check for the headphone device\n");
            return 1;
        }
        const QString asked = checkRow->property("currentText").toString();
        const QString report = Settings_describe(engine, asked);
        if (report.isEmpty() || report.contains(asked, Qt::CaseInsensitive)) {
            std::fprintf(stderr, "dj-ui: the headphone check answered \"%s\" about %s\n", qPrintable(report),
                         qPrintable(asked));
            return 1;
        }
        std::fprintf(stderr, "dj-ui: the headphone check answers characteristics only: %s\n", qPrintable(report));

        std::fprintf(stderr, "dj-ui: the headphones follow their mode: device %s, channels %s\n",
                     "locked outside device mode", "None when nothing is spare");
    }

    // A page that exists but shows nothing is the same complaint as a list that takes the window: the rows have to be
    // wide enough to read a name and reach a control (owner's report, 21.11).
    if (press(findInWindow(QStringLiteral("settingsSection_interface")))) {
        settle(60);
        QQuickItem *row = findInWindow(QStringLiteral("settingRow_layout_waveformBeats"));
        if (row == nullptr) {
            std::fprintf(stderr, "dj-ui: the interface page has no rows\n");
            return 1;
        }
        if (row->width() < 300.0 || row->height() < 20.0) {
            std::fprintf(stderr, "dj-ui: a row of the interface page is %.0fx%.0f\n", row->width(), row->height());
            return 1;
        }
        std::fprintf(stderr, "dj-ui: a row of the interface page is %.0f px wide and %.0f px tall\n", row->width(),
                     row->height());
    }

    // Choosing a section has to move the page: a list that does nothing is a picture of a list.
    QQuickItem *pages = findInWindow(QStringLiteral("settingsPages"));
    if (pages == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no pages\n");
        return 1;
    }
    int turned = 0;
    // Every line of the window has to say what it is for: the hint is what the DJ reads when the pointer rests on the
    // label, and a line without one is a word nobody can look up. Collected while the pages turn, because a page's rows
    // exist only while that page is on screen.
    QSet<QString> seenRows;
    QStringList withoutHint;
    const auto collectHints = [&]() {
        const std::function<void(QQuickItem *)> walk = [&](QQuickItem *node) {
            const QString name = node->objectName();
            if (name.startsWith(QStringLiteral("settingRow_")) && !seenRows.contains(name)) {
                seenRows.insert(name);
                if (node->property("hint").toString().trimmed().isEmpty()) {
                    withoutHint << name;
                }
            }
            for (QQuickItem *child : node->childItems()) {
                walk(child);
            }
        };
        walk(content);
    };
    collectHints();
    // The window's own list of sections is the truth: the button named after a section has to raise the page whose model
    // entry is that section. Index arithmetic went stale twice — Preview and Auto-mix arrived and moved AI — and a check
    // written as "page i for the i-th button of my own list" fails the moment the window grows a section.
    const QVariantList sectionModel = settingsWindow->property("sections").toList();
    QStringList modelKeys;
    QStringList modelTitles;
    for (const QVariant &entry : sectionModel) {
        modelKeys.append(entry.toMap().value(QStringLiteral("key")).toString());
        modelTitles.append(entry.toMap().value(QStringLiteral("title")).toString());
    }
    if (modelKeys.size() != sections.size()) {
        std::fprintf(stderr, "dj-ui: the window lists %lld sections and the check knows %lld\n",
                     static_cast<long long>(modelKeys.size()), static_cast<long long>(sections.size()));
        return 1;
    }
    for (const auto &section : sections) {
        QQuickItem *button = findInWindow(QStringLiteral("settingsSection_") + section.first);
        if (!press(button)) {
            std::fprintf(stderr, "dj-ui: the %s section button does not answer a click\n",
                         qPrintable(section.first));
            return 1;
        }
        settle(40);
        const int wanted = int(modelKeys.indexOf(section.first));
        const int shown = pages->property("currentIndex").toInt();
        if (wanted < 0 || shown != wanted) {
            std::fprintf(stderr, "dj-ui: the %s section opened page %d instead of page %d\n", qPrintable(section.first),
                         shown, wanted);
            return 1;
        }
        ++turned;
        collectHints();
    }
    // The record page: a depth to choose, and a rate that stays locked with the reason written on it
    // (owner's decision, 30.11: no resampler yet, and a field that pretends to work is worse than one
    // that says it does not).
    if (!press(findInWindow(QStringLiteral("settingsSection_record")))) {
        std::fprintf(stderr, "dj-ui: there is no record section\n");
        return 1;
    }
    settle(60);
    {
        QQuickItem *depth = findInWindow(QStringLiteral("settingRow_engine_record_bit_depth"));
        QQuickItem *rate = findInWindow(QStringLiteral("settingRow_engine_record_sample_rate"));
        if (depth == nullptr || rate == nullptr) {
            std::fprintf(stderr, "dj-ui: the record page has no depth or rate row\n");
            return 1;
        }
        if (!rate->property("locked").toBool()) {
            std::fprintf(stderr, "dj-ui: the record rate is free to choose while nothing resamples it\n");
            return 1;
        }
        if (!rate->property("hint").toString().contains(QStringLiteral("resampl"))) {
            std::fprintf(stderr, "dj-ui: the locked record rate does not say why it is locked\n");
            return 1;
        }
        // The folder is never an empty box: an empty setting means the home folder, and the row says which
        // one that is (owner's report, 30.11). The picker is looked for inside this row, not anywhere in the
        // window: a page that has been turned away keeps its delegate, and a recycled one wears the same name.
        QQuickItem *folder = findInWindow(QStringLiteral("settingRow_engine_record_directory"));
        if (folder == nullptr) {
            std::fprintf(stderr, "dj-ui: the record page has no folder row\n");
            return 1;
        }
        QQuickItem *field = named(folder, QStringLiteral("settingField_engine_record_directory"));
        QQuickItem *picker = named(folder, QStringLiteral("recordFolderPick"));
        if (field == nullptr || picker == nullptr) {
            std::fprintf(stderr, "dj-ui: the record folder has no field or no picker\n");
            return 1;
        }
        const QString shown = field->property("text").toString();
        if (shown.trimmed().isEmpty()) {
            std::fprintf(stderr, "dj-ui: the record folder shows an empty path\n");
            return 1;
        }
        if (!shown.contains(QLatin1Char('/')) && !shown.contains(QLatin1Char('\\'))) {
            std::fprintf(stderr, "dj-ui: the record folder shows \"%s\", which is not a path\n",
                         qPrintable(shown));
            return 1;
        }
        if (!picker->property("visible").toBool()) {
            std::fprintf(stderr, "dj-ui: there is no picker beside the record folder\n");
            return 1;
        }
        // A list of numbers writes a number. `bit_depth = "16"` is what stopped the engine from starting
        // on 01.12, so the check reads the file, not the control.
        if (!QMetaObject::invokeMethod(depth, "write",
                                       Q_ARG(QVariant, QVariant(QStringLiteral("16"))))) {
            std::fprintf(stderr, "dj-ui: the record depth refused 16\n");
            return 1;
        }
        settle(80);
        {
            const QVariant stored = Settings_raw(engine, QStringLiteral("engine:record.bit_depth"));
            if (stored.typeId() == QMetaType::QString) {
                std::fprintf(stderr, "dj-ui: a chosen depth was written as text (\"%s\")\n",
                             qPrintable(stored.toString()));
                return 1;
            }
            if (stored.toInt() != 16) {
                std::fprintf(stderr, "dj-ui: a chosen depth was stored as %d, not 16\n", stored.toInt());
                return 1;
            }
        }
        std::fprintf(stdout,
                     "dj-ui: the record page shows its folder (%s) with a picker, offers a depth "
                     "(written as a number: 16) and keeps the rate locked, saying why\n",
                     qPrintable(shown));
    }
    if (!withoutHint.isEmpty()) {
        std::fprintf(stderr, "dj-ui: %lld lines of the window have no description: %s\n",
                     static_cast<long long>(withoutHint.size()),
                     qPrintable(withoutHint.join(QStringLiteral(", "))));
        return 1;
    }
    // A slider whose ends do not match its value is a slider that writes the wrong number: the percent rows were 0..1
    // while the layout stores 3..100, so dragging changed the interface to one clamped value (owner's report, 22.11).
    // Writing a quarter of the travel and reading it back catches the whole class, not just those three.
    QStringList slides;
    const std::function<void(QQuickItem *)> walkSliders = [&](QQuickItem *node) {
        if (node->property("kind").toString() == QStringLiteral("slider")) {
            slides << node->objectName();
        }
        for (QQuickItem *child : node->childItems()) {
            walkSliders(child);
        }
    };
    walkSliders(content);
    for (const QString &name : slides) {
        QQuickItem *sliderRow = findInWindow(name);
        if (sliderRow == nullptr) {
            continue;
        }
        const QString path = sliderRow->property("path").toString();
        const double low = sliderRow->property("from").toDouble();
        const double high = sliderRow->property("to").toDouble();
        const double wanted = low + (high - low) * 0.25;
        const double before = Settings_value(engine, path);
        if (!QMetaObject::invokeMethod(sliderRow, "write", Q_ARG(QVariant, QVariant(wanted)))) {
            std::fprintf(stderr, "dj-ui: the %s slider refused its own value\n", qPrintable(name));
            return 1;
        }
        const double stored = Settings_value(engine, path);
        if (std::abs(stored - wanted) > 0.6) {
            std::fprintf(stderr, "dj-ui: the %s slider spans %.2f..%.2f, wrote %.2f and the file holds %.2f\n",
                         qPrintable(name), low, high, wanted, stored);
            return 1;
        }
        // Put back what the file had: a check must not leave the window changed.
        QMetaObject::invokeMethod(sliderRow, "write", Q_ARG(QVariant, QVariant(before)));
    }
    std::fprintf(stderr, "dj-ui: %lld sliders reach the values they write\n", static_cast<long long>(slides.size()));

    // The 28.11 layout: a controller is switched PER controller, in its own row, off by default; the global
    // "Use a DJ controller" switch is gone. The table of discovered controllers is how the DJ sees who is there:
    // statuses Absent / Present / In use come from the controller's own `--devices` scan (the window never reads HID).
    if (findInWindow(QStringLiteral("settingRow_engine_controller_enabled")) != nullptr) {
        std::fprintf(stderr, "dj-ui: the global controller switch is back — the 28.11 layout has one switch per controller\n");
        return 1;
    }
    // The controllers block is built only for its own line, so its section is opened the way the DJ opens it before
    // anything of the block can be looked at.
    if (!press(findInWindow(QStringLiteral("settingsSection_controller")))) {
        std::fprintf(stderr, "dj-ui: the controller section does not answer a click\n");
        return 1;
    }
    settle(60);
    if (findInWindow(QStringLiteral("deviceRows")) == nullptr) {
        std::fprintf(stderr, "dj-ui: the controllers table (deviceRows) is missing\n");
        return 1;
    }
    if (findInWindow(QStringLiteral("deviceRowsHint")) == nullptr) {
        std::fprintf(stderr, "dj-ui: an empty controllers table has no hint telling how to add one\n");
        return 1;
    }
    std::fprintf(stderr,
                 "dj-ui: the global controller switch is gone, and the discovered-controllers table stands in its place\n");
    // The controllers block is a row of its own kind: the discovered-controllers table (Name | Status | Use) with no
    // add / remove buttons — the 28.11 layout — plus the profile picker and the read-only layout table below it.
    QQuickItem *devicesRow = findInWindow(QStringLiteral("settingRow_devices"));
    if (devicesRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the window has no row for the controllers\n");
        return 1;
    }
    if (devicesRow->property("kind").toString() != QStringLiteral("devices")) {
        std::fprintf(stderr, "dj-ui: the controllers row is a %s, not a devices block\n",
                     qPrintable(devicesRow->property("kind").toString()));
        return 1;
    }
    if (findInWindow(QStringLiteral("deviceAddButton")) != nullptr
        || findInWindow(QStringLiteral("deviceRemoveButton")) != nullptr) {
        std::fprintf(stderr, "dj-ui: the controllers list still has an add/remove button — the 28.11 layout has none\n");
        return 1;
    }
    for (const char *name : {"devicesBlock", "deviceRows", "deviceRowsHint", "deviceProfilePick", "profileNewName",
                             "profileNewButton", "profileCopyButton", "profileSaveButton", "profileDeleteButton",
                             "editorButtons", "editorSliders", "editorLighting", "editorModes",
                             "editOrgan", "editAdd", "editDetect", "editClear"})
    {
        if (findInWindow(QString(name)) == nullptr) {
            std::fprintf(stderr, "dj-ui: the controllers block has no %s\n", name);
            return 1;
        }
    }
    std::fprintf(stderr, "dj-ui: the controllers block is the discovered table (Name | Status | Use), the profile manager (New / Copy / Save / Delete), and the editable bindings editor (Buttons / Sliders)\n");

    // The profile's own preferences are edited in tables of their own (Lighting, Modes), and they travel in the same
    // file: what a table writes has to be among the lines Save sends, or the setting would live only until the window
    // closes (owner's design, 29.11).
    if (QQuickItem *block = findInWindow(QStringLiteral("devicesBlock"))) {
        for (const auto &pair : { std::make_pair("lights.hotcue", "red"),
                                  std::make_pair("lights.brightness", "40"),
                                  std::make_pair("modes.shift_lock", "on") }) {
            if (!QMetaObject::invokeMethod(block, "setSetting", Q_ARG(QVariant, QVariant(QString::fromLatin1(pair.first))),
                                           Q_ARG(QVariant, QVariant(QString::fromLatin1(pair.second))))) {
                std::fprintf(stderr, "dj-ui: the editor does not take the preference %s\n", pair.first);
                return 1;
            }
            const QVariantMap written = block->property("editorBindings").toMap();
            const QString key = QStringLiteral("f1.") + QString::fromLatin1(pair.first);
            if (written.value(key).toString() != QString::fromLatin1(pair.second)) {
                std::fprintf(stderr, "dj-ui: the preference %s did not reach the editor\n", pair.first);
                return 1;
            }
        }
        QVariant rows;
        if (!QMetaObject::invokeMethod(block, "bindingsFromEditor", Q_RETURN_ARG(QVariant, rows))) {
            std::fprintf(stderr, "dj-ui: the editor does not say what it would save\n");
            return 1;
        }
        QStringList lines;
        for (const QVariant &row : rows.toList()) {
            lines.append(row.toString());
        }
        for (const char *wanted : { "f1.lights.hotcue = red", "f1.lights.brightness = 40",
                                    "f1.modes.shift_lock = on" }) {
            if (!lines.contains(QString::fromLatin1(wanted))) {
                std::fprintf(stderr, "dj-ui: Save would not write \"%s\"\n", wanted);
                return 1;
            }
        }
        std::fprintf(stderr, "dj-ui: the Lighting and Modes tables write profile lines like the bindings do\n");
        // The lamp table reads as the list of everything that can happen: a row for every state, and the lamps that
        // answer a state are added inside its row (owner's design, 29.11).
        const int stateCount = block->property("lampEvents").toList().size();
        if (stateCount <= 0) {
            std::fprintf(stderr, "dj-ui: the editor does not list the states\n");
            return 1;
        }
        QQuickItem *lampView = findInWindow(QStringLiteral("editorLampRules"));
        if (lampView == nullptr) {
            std::fprintf(stderr, "dj-ui: the page has no lamp rules table\n");
            return 1;
        }
        if (block->property("lampEventRows").toInt() != stateCount) {
            std::fprintf(stderr, "dj-ui: the lamp table shows %d row(s) for %d state(s)\n",
                         block->property("lampEventRows").toInt(), stateCount);
            return 1;
        }
        std::fprintf(stderr, "dj-ui: the lamp table lists all %d states of the program\n", stateCount);
        // Recording is a button a DJ binds to a free key: the action must be in the list, and it must read as
        // something other than its spelling (owner's report, 30.11: no such action in the list).
        {
            const QVariantList actions = block->property("pushActions").toList();
            bool offered = false;
            for (const QVariant &action : actions) {
                if (action.toString() == QStringLiteral("record")) {
                    offered = true;
                    break;
                }
            }
            if (!offered) {
                std::fprintf(stderr, "dj-ui: the button list offers no recording action\n");
                return 1;
            }
            QVariant label;
            if (!QMetaObject::invokeMethod(block, "actionLabel", Q_RETURN_ARG(QVariant, label),
                                           Q_ARG(QVariant, QVariant(QStringLiteral("record"))))
                || label.toString().isEmpty()
                || label.toString() == QStringLiteral("record")) {
                std::fprintf(stderr, "dj-ui: the recording action has no name\n");
                return 1;
            }
            std::fprintf(stdout, "dj-ui: the button list offers \"%s\" for a key\n",
                         qPrintable(label.toString()));
        }
        // The headphones of every channel are rows of their own, named the way the mixer names them — a DJ looking for
        // «Headphone Monitor A» must find it, not «PFL A» (owner's report, 29.11).
        for (const char *action : { "channel_cue_a", "channel_cue_b", "channel_cue_c", "channel_cue_d" }) {
            QVariant label;
            if (!QMetaObject::invokeMethod(block, "actionLabel", Q_RETURN_ARG(QVariant, label),
                                           Q_ARG(QVariant, QVariant(QString::fromLatin1(action))))) {
                std::fprintf(stderr, "dj-ui: the editor does not name %s\n", action);
                return 1;
            }
            const QString wanted = QString::fromLatin1(action + 12).toUpper()
                                   + QStringLiteral(" · Headphone monitor");
            if (label.toString() != wanted) {
                std::fprintf(stderr, "dj-ui: %s is called \"%s\", not \"%s\"\n", action,
                             qPrintable(label.toString()), qPrintable(wanted));
                return 1;
            }
        }
        QStringList buttons;
        for (const QVariant &row : block->property("pushActions").toList()) {
            buttons.append(row.toString());
        }
        for (const char *action : { "channel_cue_a", "channel_cue_b", "channel_cue_c", "channel_cue_d" }) {
            if (!buttons.contains(QString::fromLatin1(action))) {
                std::fprintf(stderr, "dj-ui: the Buttons table has no row for %s\n", action);
                return 1;
            }
        }
        // The table is searched: typing «headphone» has to leave the four headphone rows and nothing else.
        block->setProperty("actionFilter", QStringLiteral("headphone"));
        if (!QMetaObject::invokeMethod(block, "refreshButtons")) {
            std::fprintf(stderr, "dj-ui: the Buttons table does not take a search\n");
            return 1;
        }
        QVariant found;
        if (!QMetaObject::invokeMethod(block, "visibleActions", Q_RETURN_ARG(QVariant, found))) {
            std::fprintf(stderr, "dj-ui: the Buttons table does not say what it shows\n");
            return 1;
        }
        QStringList headphoneRows;
        for (const QVariant &row : found.toList()) {
            headphoneRows.append(row.toString());
        }
        for (const char *action : { "channel_cue_a", "channel_cue_b", "channel_cue_c", "channel_cue_d" }) {
            if (!headphoneRows.contains(QString::fromLatin1(action))) {
                std::fprintf(stderr, "dj-ui: the search for «headphone» hides %s\n", action);
                return 1;
            }
        }
        for (const QString &row : headphoneRows) {
            if (!row.startsWith(QStringLiteral("channel_cue_"))) {
                std::fprintf(stderr, "dj-ui: the search for «headphone» kept %s\n", qPrintable(row));
                return 1;
            }
        }
        block->setProperty("actionFilter", QString());
        QMetaObject::invokeMethod(block, "refreshButtons");
        std::fprintf(stderr,
                     "dj-ui: the headphones of A to D are rows of Buttons, named «A · Headphone monitor», and the search finds them\n");
        // The lamp table grew with the new state (the headphones), and it has to grow as a table, not hang below the
        // frame: its own height, and the block's, follow the rows (owner's request, 29.11).
        const int lampRows = block->property("lampEventRows").toInt();
        const qreal lampHeight = lampView->height();
        if (lampHeight < 40.0 * lampRows) {
            std::fprintf(stderr,
                         "dj-ui: the lamp table is %.0f px tall for %d state(s), so rows are cut off\n",
                         lampHeight, lampRows);
            return 1;
        }
        const qreal lampBottom = lampView->mapToItem(block, QPointF(0, lampView->height())).y();
        if (block->height() + 1.0 < lampBottom) {
            std::fprintf(stderr, "dj-ui: the lamp table ends at %.0f px in a %.0f px block\n",
                         lampBottom, block->height());
            return 1;
        }
        QStringList states;
        for (const QVariant &state : block->property("lampEvents").toList()) {
            states.append(state.toString());
        }
        for (const char *wanted : { "monitoring_a", "monitoring_b", "monitoring_c", "monitoring_d" }) {
            if (!states.contains(QString::fromLatin1(wanted))) {
                std::fprintf(stderr, "dj-ui: the lamp table has no row for %s\n", wanted);
                return 1;
            }
        }
        std::fprintf(stderr,
                     "dj-ui: the lamp table carries %d states (the headphones among them) in %.0f px, inside %.0f px\n",
                     lampRows, lampHeight, block->height());

        // And the table is as tall as its rows: a table cut at the frame cannot be scrolled to the last action
        // (owner's report, 29.11: «не могу прокрутить до нужных пунктов»).
        QQuickItem *buttonsTable = findInWindow(QStringLiteral("editorButtons"));
        if (buttonsTable == nullptr) {
            std::fprintf(stderr, "dj-ui: the page has no Buttons table\n");
            return 1;
        }
        const int buttonRows = block->property("buttonRows").toInt();
        const qreal buttonHeight = buttonsTable->property("height").toReal();
        if (buttonRows <= 0) {
            std::fprintf(stderr, "dj-ui: the Buttons table has no rows\n");
            return 1;
        }
        if (buttonHeight < 40.0 * buttonRows) {
            std::fprintf(stderr,
                         "dj-ui: the Buttons table is %.0f px tall for %d row(s), so the last rows are cut off\n",
                         buttonHeight, buttonRows);
            return 1;
        }
        const qreal blockNeeded = buttonsTable->property("y").toReal() + buttonHeight;
        if (block->height() + 1.0 < blockNeeded) {
            std::fprintf(stderr,
                         "dj-ui: the block ends at %.0f px while its Buttons table reaches %.0f\n",
                         block->height(), blockNeeded);
            return 1;
        }
        std::fprintf(stderr,
                     "dj-ui: the Buttons table holds all %d rows in %.0f px, inside a %.0f px block\n",
                     buttonRows, buttonHeight, block->height());
        // The page has to scroll as far as the block reaches: a table inside a taller block than the page can scroll is
        // still out of reach (owner's report, 29.11: «не могу прокрутить до нужных пунктов»).
        // The page that holds this block, not the first Flickable of that name: every section has one.
        QQuickItem *page = block->parentItem();
        while (page != nullptr && page->property("contentHeight").isValid() == false) {
            page = page->parentItem();
        }
        if (page == nullptr) {
            std::fprintf(stderr, "dj-ui: the controllers block is not on a scrolling page\n");
            return 1;
        }
        const qreal pageContent = page->property("contentHeight").toReal();
        const qreal blockBottom = block->mapToItem(page, QPointF(0, block->height())).y();
        if (pageContent + 1.0 < blockBottom) {
            std::fprintf(stderr,
                         "dj-ui: the page scrolls to %.0f px while the block ends at %.0f\n",
                         pageContent, blockBottom);
            return 1;
        }
        std::fprintf(stderr, "dj-ui: the page scrolls to %.0f px, past the block's %.0f px\n",
                     pageContent, blockBottom);

        // Two lamps on one state: the row's plus adds another lamp, not another state.
        QQuickItem *addA = findInWindow(QStringLiteral("lampAdd_playing_a"));
        if (addA == nullptr) {
            std::fprintf(stderr, "dj-ui: the row of playing_a offers no way to add a lamp\n");
            return 1;
        }
        for (int round = 0; round < 2; round += 1) {
            // The row is rebuilt after every change, so the button of the previous round is gone by now.
            QQuickItem *plus = findInWindow(QStringLiteral("lampAdd_playing_a"));
            if (plus == nullptr || !press(plus)) {
                std::fprintf(stderr, "dj-ui: the row's plus does not answer a click\n");
                return 1;
            }
            settle(120);
        }
        QVariant rules;
        QMetaObject::invokeMethod(block, "rulesOf", Q_RETURN_ARG(QVariant, rules),
                                  Q_ARG(QVariant, QVariant(QStringLiteral("playing_a"))));
        if (rules.toList().size() != 2) {
            std::fprintf(stderr, "dj-ui: playing_a answers with %d lamp(s), expected 2\n",
                         static_cast<int>(rules.toList().size()));
            return 1;
        }
        QStringList lamps;
        for (const QVariant &row : rules.toList()) {
            lamps.append(row.toMap().value(QStringLiteral("organ")).toString());
        }
        if (QSet<QString>(lamps.begin(), lamps.end()).size() != 2) {
            std::fprintf(stderr, "dj-ui: both lamps of playing_a are the same one: %s\n",
                         qPrintable(lamps.join(QStringLiteral(", "))));
            return 1;
        }
        const QVariantMap lamps0 = block->property("editorBindings").toMap();
        for (const QString &lamp : lamps) {
            if (!lamps0.contains(QStringLiteral("f1.lights.") + lamp
                                 + QStringLiteral(".playing_a"))) {
                std::fprintf(stderr, "dj-ui: the lamp %s did not reach the profile\n",
                             qPrintable(lamp));
                return 1;
            }
        }
        std::fprintf(stderr, "dj-ui: one state carries several lamps (%s), each a profile line\n",
                     qPrintable(lamps.join(QStringLiteral(", "))));

        // And the row shows them: the table's own row grew.
        QQuickItem *row = lampView->property("contentItem").value<QQuickItem *>();
        Q_UNUSED(row);
        if (lampView->height() < lampView->property("contentHeight").toReal()) {
            std::fprintf(stderr, "dj-ui: the lamp table is shorter than its rows\n");
            return 1;
        }

        // Clear: the state forgets every lamp it answered.
        QQuickItem *clearA = findInWindow(QStringLiteral("lampClear_playing_a"));
        if (clearA == nullptr || !press(clearA)) {
            std::fprintf(stderr, "dj-ui: the row of playing_a has no Clear that answers\n");
            return 1;
        }
        settle(120);
        QVariant left;
        QMetaObject::invokeMethod(block, "rulesOf", Q_RETURN_ARG(QVariant, left),
                                  Q_ARG(QVariant, QVariant(QStringLiteral("playing_a"))));
        if (!left.toList().isEmpty()) {
            std::fprintf(stderr, "dj-ui: Clear left %d lamp(s) on playing_a\n",
                         static_cast<int>(left.toList().size()));
            return 1;
        }
        for (const QString &lamp : lamps) {
            if (block->property("editorBindings").toMap().contains(
                    QStringLiteral("f1.lights.") + lamp + QStringLiteral(".playing_a"))) {
                std::fprintf(stderr, "dj-ui: Clear kept %s in the profile\n", qPrintable(lamp));
                return 1;
            }
        }
        std::fprintf(stderr, "dj-ui: Clear empties a state and takes its lamps off the profile\n");
    }

    // Every family with a driver carries profiles, not only the F1: the same list, the same editor, the same files
    // (owner's instruction, 29.11).
    if (auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                          QAnyStringView("Settings"))) {
        for (const char *family : { "f1", "s4mk3" }) {
            QStringList profiles;
            if (!QMetaObject::invokeMethod(model, "profilesOf", Q_RETURN_ARG(QStringList, profiles),
                                           Q_ARG(QString, QString::fromLatin1(family)))) {
                std::fprintf(stderr, "dj-ui: %s offers no profile list\n", family);
                return 1;
            }
            if (!profiles.contains(QStringLiteral("default"))) {
                std::fprintf(stderr, "dj-ui: %s has no default profile\n", family);
                return 1;
            }
        }
        std::fprintf(stderr, "dj-ui: both the F1 and the S4 MK3 carry profiles, the same way\n");
    }

    // A preference that lives in the profile is written the moment it changes and reads back from the file: the
    // owner's report is that the switches returned to their old positions after a restart (29.11). The check keeps its
    // profiles in a folder of its own (`XDG_DATA_HOME`), so a real controller's file is never touched.
    if (auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                          QAnyStringView("Settings"))) {
        if (!qEnvironmentVariableIsEmpty("XDG_DATA_HOME")
            && qEnvironmentVariableIsEmpty("DJ_UI_SETTINGS_CHECK_NO_PROFILE_WRITE")) {
            QMetaObject::invokeMethod(model, "createProfile", Q_ARG(QString, QStringLiteral("f1")),
                                      Q_ARG(QString, QStringLiteral("lamp-check")));
            const QStringList rows { QStringLiteral("f1.grid1 = deck_a.hotcue_1"),
                                     QStringLiteral("f1.lights.hotcue = red"),
                                     QStringLiteral("f1.lights.brightness = 40"),
                                     QStringLiteral("f1.modes.shift_lock = on") };
            bool saved = false;
            if (!QMetaObject::invokeMethod(model, "saveProfile", Q_RETURN_ARG(bool, saved),
                                           Q_ARG(QString, QStringLiteral("f1")),
                                           Q_ARG(QString, QStringLiteral("lamp-check")),
                                           Q_ARG(QStringList, rows))
                || !saved) {
                std::fprintf(stderr, "dj-ui: the profile would not take a lighting line\n");
                return 1;
            }
            QStringList back;
            if (!QMetaObject::invokeMethod(model, "bindingRows", Q_RETURN_ARG(QStringList, back),
                                           Q_ARG(QString, QStringLiteral("f1")),
                                           Q_ARG(QString, QStringLiteral("lamp-check")))) {
                std::fprintf(stderr, "dj-ui: the saved profile cannot be read back\n");
                return 1;
            }
            for (const char *wanted : { "f1.lights.hotcue = red", "f1.lights.brightness = 40",
                                        "f1.modes.shift_lock = on" }) {
                if (!back.contains(QString::fromLatin1(wanted))) {
                    std::fprintf(stderr, "dj-ui: the profile lost \"%s\"\n", wanted);
                    return 1;
                }
            }
            std::fprintf(stderr,
                         "dj-ui: a lighting line written to a profile is in the file and reads back after a reload\n");
        }
    }

    // The F1's Modes carries the same behaviours the S4's does — the headphone button, the panel-wide light, the deck
    // buttons — plus its own Shift lock; and the night light stands in one table only, because one switch in two tables
    // is one thing with two places to set it (owner's instruction, 29.11).
    if (QQuickItem *block = findInWindow(QStringLiteral("devicesBlock"))) {
        // The S4's own rows live in its section now: the panel reads `[controller.s4mk3.*]`, and a window that
        // writes the flat place only pretends to work (owner's report, 01.12).
        QStringList wanted { QStringLiteral("engine:controller.s4mk3.pfl"),
                             QStringLiteral("lights.night"),
                             QStringLiteral("modes.hide_deck_buttons"),
                             QStringLiteral("modes.shift_lock") };
        QStringList have;
        for (const QVariant &row : block->property("modeSettings").toList()) {
            const QVariantMap map = row.toMap();
            have.append(map.value(QStringLiteral("path")).toString().isEmpty()
                            ? map.value(QStringLiteral("key")).toString()
                            : map.value(QStringLiteral("path")).toString());
        }
        for (const QString &want : wanted) {
            if (!have.contains(want)) {
                std::fprintf(stderr, "dj-ui: the F1's Modes has no row for %s\n", qPrintable(want));
                return 1;
            }
        }
        // The S4's colours: every row names the section the panel reads, and the places between stored cues have a
        // colour of their own, dark by default (owner's request, 01.12).
        const QVariantList s4rows = block->property("s4Lighting").toList();
        bool emptyRow = false;
        for (const QVariant &row : s4rows) {
            const QVariantMap map = row.toMap();
            const QString path = map.value(QStringLiteral("path")).toString();
            if (!path.startsWith(QStringLiteral("engine:controller.s4mk3."))) {
                std::fprintf(stderr, "dj-ui: %s is not read from the S4's own section\n", qPrintable(path));
                return 1;
            }
            if (path.endsWith(QStringLiteral("lights.hotcue_empty"))) {
                emptyRow = true;
                if (map.value(QStringLiteral("fallback")).toString() != QStringLiteral("off")) {
                    std::fprintf(stderr, "dj-ui: an empty hotcue slot starts lit\n");
                    return 1;
                }
            }
        }
        if (!emptyRow) {
            std::fprintf(stderr, "dj-ui: the lighting table has no row for an empty hotcue slot\n");
            return 1;
        }
        std::fprintf(stderr,
                     "dj-ui: the S4's rows read their own section, and an empty hotcue slot has a colour of its own, off\n");

        // The editor's controls are the driver's own, per family. The S4 was offered the F1's pads and command keys, and
        // a profile written on them asked for controls no driver has (owner's report, 02.12).
        const auto organsFor = [block](const QString &row, const char *what) {
            block->setProperty("rows", QVariantList { row });
            block->setProperty("chosen", 0);
            QCoreApplication::processEvents();
            QVariant answer;
            if (!QMetaObject::invokeMethod(block, what, Qt::DirectConnection, Q_RETURN_ARG(QVariant, answer))) {
                return QStringList {};
            }
            QStringList names;
            for (const QVariant &name : answer.toList()) {
                names << name.toString();
            }
            return names;
        };
        const QString s4Row = QStringLiteral("s4mk3|Traktor Kontrol S4 MK3|s4mk3|-|In use|on|");
        const QString f1Row = QStringLiteral("f1|Traktor Kontrol F1|f1|-|Absent|on|");
        const QStringList s4Keys = organsFor(s4Row, "pushOrgansFor");
        const QStringList s4Sliders = organsFor(s4Row, "slideOrgansFor");
        if (!s4Keys.contains(QStringLiteral("deck_a.play_pause"))) {
            std::fprintf(stderr,
                         "dj-ui: the S4's keys are not the S4's: %s\n",
                         qPrintable(s4Keys.join(QStringLiteral(", ")).left(300)));
            return 1;
        }
        if (s4Keys.contains(QStringLiteral("grid1")) || s4Sliders.contains(QStringLiteral("fader1"))) {
            std::fprintf(stderr, "dj-ui: the S4 is offered the F1's pads\n");
            return 1;
        }
        if (!s4Sliders.contains(QStringLiteral("mixer.crossfader"))
            || !s4Sliders.contains(QStringLiteral("deck_a.tempo"))) {
            std::fprintf(stderr,
                         "dj-ui: the S4's sliders are not its own: %s\n",
                         qPrintable(s4Sliders.join(QStringLiteral(", ")).left(300)));
            return 1;
        }
        const QStringList f1Keys = organsFor(f1Row, "pushOrgansFor");
        if (!f1Keys.contains(QStringLiteral("grid1")) || f1Keys.contains(QStringLiteral("deck_a.play_pause"))) {
            std::fprintf(stderr,
                         "dj-ui: the F1's keys are not its own: %s\n",
                         qPrintable(f1Keys.join(QStringLiteral(", ")).left(300)));
            return 1;
        }

        // The compiled list is generated from the driver's map; the gate compares it with what the service says today,
        // so a control added to the driver cannot leave the window's editor behind without a red run.
        if (auto *settings = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                                QAnyStringView("Settings"))) {
            QStringList servedPush;
            QStringList servedSlide;
            QMetaObject::invokeMethod(settings, "organs", Q_RETURN_ARG(QStringList, servedPush),
                                      Q_ARG(QString, QStringLiteral("s4mk3")), Q_ARG(QString, QStringLiteral("push")));
            QMetaObject::invokeMethod(settings, "organs", Q_RETURN_ARG(QStringList, servedSlide),
                                      Q_ARG(QString, QStringLiteral("s4mk3")), Q_ARG(QString, QStringLiteral("slide")));
            if (!servedPush.isEmpty()) {
                QStringList want = servedPush;
                QStringList have = s4Keys;
                want.sort();
                have.sort();
                if (want != have) {
                    std::fprintf(stderr,
                                 "dj-ui: the S4's key list has drifted from the driver: the service names %lld, the "
                                 "editor offers %lld\n",
                                 static_cast<long long>(want.size()), static_cast<long long>(have.size()));
                    return 1;
                }
                QStringList wantSlide = servedSlide;
                QStringList haveSlide = s4Sliders;
                wantSlide.sort();
                haveSlide.sort();
                if (wantSlide != haveSlide) {
                    std::fprintf(stderr,
                                 "dj-ui: the S4's slider list has drifted from the driver: the service names %lld, the "
                                 "editor offers %lld\n",
                                 static_cast<long long>(wantSlide.size()),
                                 static_cast<long long>(haveSlide.size()));
                    return 1;
                }
            }
        }
        // The lamp table follows the family as well: the S4 has lamps of its own now (owner's instruction, 02.12), and a
        // rule written in the window lands in the S4's profile and reads back through the service.
        organsFor(s4Row, "pushOrgansFor");
        if (QQuickItem *lamps = findInWindow(QStringLiteral("editorLampRules"))) {
            if (!lamps->isVisible()) {
                std::fprintf(stderr, "dj-ui: the S4 has no lamp rules table at all\n");
                return 1;
            }
        } else {
            std::fprintf(stderr, "dj-ui: the lamp rules table is missing\n");
            return 1;
        }
        QVariant servedLamps;
        if (!QMetaObject::invokeMethod(block, "lampOrgansFor", Qt::DirectConnection,
                                       Q_RETURN_ARG(QVariant, servedLamps))) {
            std::fprintf(stderr, "dj-ui: the block will not name its lamps\n");
            return 1;
        }
        QStringList s4Lamps;
        for (const QVariant &name : servedLamps.toList()) {
            s4Lamps << name.toString();
        }
        // The whole panel: 94 lights, the C and D columns among them (owner's report, 02.12: no lamps for C and D).
        bool wholePanel = s4Lamps.size() == 94;
        for (const char *organ : {"deck_a.play_pause", "deck_a.cue", "deck_c.pfl", "deck_c.fx_unit1",
                                  "deck_c.fx_unit2", "deck_c.gain_push", "deck_d.pfl", "deck_d.fx_unit1",
                                  "deck_d.fx_unit2", "deck_d.gain_push", "panel.quant"}) {
            if (!s4Lamps.contains(QString::fromLatin1(organ))) {
                std::fprintf(stderr, "dj-ui: the S4's lamp list has no %s\n", organ);
                wholePanel = false;
            }
        }
        if (!wholePanel || !s4Lamps.contains(QStringLiteral("deck_a.play_pause"))
            || s4Lamps.contains(QStringLiteral("grid1"))) {
            std::fprintf(stderr,
                         "dj-ui: the S4's lamp list is not its own: %s\n",
                         qPrintable(s4Lamps.join(QStringLiteral(", ")).left(300)));
            return 1;
        }
        // And the list is the driver's: a lamp the service names but the table forgets (or the other way round) is a
        // rule that writes nowhere, so the gate compares the two.
        if (auto *settings = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                                QAnyStringView("Settings"))) {
            QStringList served;
            QMetaObject::invokeMethod(settings, "organs", Q_RETURN_ARG(QStringList, served),
                                      Q_ARG(QString, QStringLiteral("s4mk3")),
                                      Q_ARG(QString, QStringLiteral("lamp")));
            if (!served.isEmpty()) {
                QStringList want = served;
                QStringList have = s4Lamps;
                want.sort();
                have.sort();
                if (want != have) {
                    std::fprintf(stderr,
                                 "dj-ui: the S4's lamp list has drifted from the driver: the service names %lld, the "
                                 "editor offers %lld\n",
                                 static_cast<long long>(want.size()),
                                 static_cast<long long>(have.size()));
                    return 1;
                }
            }
        }

        // A rule written through the window reaches the profile the service loads: a real device in the file, a profile
        // of its own, one lamp, and the same question a restart asks. The file is seeded here, at the end, so the table
        // above could still be checked empty.
        {
            // A registered controller, through the very call the Use switch makes: the file may already exist (the
            // engine writes its audio settings into it), so it is amended rather than replaced.
            // The C++ side returns a real `bool`: a QVariant in `Q_RETURN_ARG` would find no such method and call
            // nobody, which is how a check passes without doing anything (the same trap as `Qt::DirectConnection`).
            bool registered = false;
            if (auto *settings = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                                    QAnyStringView("Settings"))) {
                QMetaObject::invokeMethod(settings, "addDevice", Q_RETURN_ARG(bool, registered),
                                          Q_ARG(QString, QStringLiteral("s4mk3")),
                                          Q_ARG(QString, QStringLiteral("s4mk3")),
                                          Q_ARG(QString, QStringLiteral("default")),
                                          Q_ARG(QString, QString()));
            }
            Q_UNUSED(settingsFile);
        }
        block->setProperty("rows", QVariantList {});
        QMetaObject::invokeMethod(block, "refresh", Qt::DirectConnection);
        settle(300);
        if (!QMetaObject::invokeMethod(block, "selectByName", Qt::DirectConnection,
                                       Q_ARG(QVariant, QStringLiteral("s4mk3")))) {
            std::fprintf(stderr, "dj-ui: the seeded S4 is not in the table\n");
            return 1;
        }
        settle(150);
        QVariant madeProfile;
        if (!QMetaObject::invokeMethod(block, "newProfile", Qt::DirectConnection,
                                       Q_RETURN_ARG(QVariant, madeProfile),
                                       Q_ARG(QVariant, QStringLiteral("lampcheck")))
            || !madeProfile.toBool()) {
            std::fprintf(stderr, "dj-ui: the S4's profile could not be made\n");
            return 1;
        }
        settle(300);
        QMetaObject::invokeMethod(block, "refresh", Qt::DirectConnection);
        settle(150);
        QVariant ruled;
        if (!QMetaObject::invokeMethod(block, "addLampFor", Qt::DirectConnection, Q_RETURN_ARG(QVariant, ruled),
                                       Q_ARG(QVariant, QStringLiteral("playing_a")),
                                       Q_ARG(QVariant, QStringLiteral("deck_a.play_pause")),
                                       Q_ARG(QVariant, QStringLiteral("azalea")),
                                       Q_ARG(QVariant, QStringLiteral("steady")))) {
            std::fprintf(stderr, "dj-ui: the lamp row refused its own plus\n");
            return 1;
        }
        settle(200);
        QStringList written;
        if (auto *settings = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                                QAnyStringView("Settings"))) {
            QMetaObject::invokeMethod(settings, "bindingRows", Q_RETURN_ARG(QStringList, written),
                                      Q_ARG(QString, QStringLiteral("s4mk3")),
                                      Q_ARG(QString, QStringLiteral("lampcheck")));
        }
        bool landed = false;
        for (const QString &line : written) {
            if (line.contains(QStringLiteral("deck_a.play_pause.playing_a"))
                && line.contains(QStringLiteral("azalea"))) {
                landed = true;
            }
        }
        if (!landed) {
            const QString folder = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation)
                                   + QStringLiteral("/hauler-dj/profiles/s4mk3/lampcheck.toml");
            QFile leak(folder);
            QString text = QStringLiteral("(no file at %1)").arg(folder);
            if (leak.open(QIODevice::ReadOnly)) {
                text = QString::fromUtf8(leak.readAll());
            }
            std::fprintf(stderr,
                         "dj-ui: the S4's lamp rule did not reach the profile (rule added: %s): %s | %s\n",
                         ruled.toBool() ? "yes" : "no",
                         qPrintable(written.join(QStringLiteral(" ; ")).left(300)), qPrintable(text.left(300)));
            return 1;
        }
        std::fprintf(stderr,
                     "dj-ui: each family's editor offers its own controls — %lld keys, %lld sliders and %lld lamps for "
                     "the S4, and a lamp rule written there lands in its profile\n",
                     static_cast<long long>(s4Keys.size()), static_cast<long long>(s4Sliders.size()),
                     static_cast<long long>(s4Lamps.size()));
        block->setProperty("rows", QVariantList {});
        block->setProperty("chosen", -1);
        QCoreApplication::processEvents();
        for (const QVariant &row : block->property("lightingSettings").toList()) {
            const QVariantMap map = row.toMap();
            if (map.value(QStringLiteral("key")).toString() == QStringLiteral("lights.night")) {
                std::fprintf(stderr,
                             "dj-ui: the night light stands in Lighting as well as Modes\n");
                return 1;
            }
        }
        std::fprintf(stderr,
                     "dj-ui: the F1's Modes is the headphone button, the panel light, the deck buttons and Shift lock, with no second night switch in Lighting\n");
    }

    // The deck's buttons follow a controller that is switched on and here: with no controller in use, nothing is hidden,
    // whatever a profile on disk may ask for (owner's instruction, 29.11).
    if (auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                          QAnyStringView("Settings"))) {
        bool hides = true;
        if (!QMetaObject::invokeMethod(model, "anyUsedControllerHidesDeckButtons", Q_RETURN_ARG(bool, hides))) {
            std::fprintf(stderr, "dj-ui: the window cannot ask whether a controller wants its buttons hidden\n");
            return 1;
        }
        if (hides) {
            std::fprintf(stderr,
                         "dj-ui: the deck buttons are folded away with no controller in use\n");
            return 1;
        }
        std::fprintf(stderr,
                     "dj-ui: with no controller in use the deck buttons stay on screen\n");
    }

    // A row's Clear takes that row's keys out of the editor (owner's report: the button is pressed and nothing
    // happens). The editor is filled by hand: the button edits the store its own row reads, so no controller has to
    // be on the bus to prove it. Everything else on the row — its action, its own keys — must stay untouched.
    QQuickItem *bindingsRoot = findInWindow(QStringLiteral("devicesBlock"));
    if (bindingsRoot == nullptr) {
        std::fprintf(stderr, "dj-ui: the controllers block itself is missing\n");
        return 1;
    }
    QVariantMap seeded;
    seeded.insert(QStringLiteral("f1.grid1"), QStringLiteral("deck_a.hotcue_1"));
    seeded.insert(QStringLiteral("f1.play1"), QStringLiteral("deck_a.play"));
    bindingsRoot->setProperty("editorBindings", seeded);
    QQuickItem *clearRow = nullptr;
    for (const char *view : { "editorButtons", "editorSliders" }) {
        QQuickItem *list = findInWindow(QString::fromLatin1(view));
        if (list == nullptr) {
            continue;
        }
        for (QQuickItem *child : list->childItems()) {
            if (child != nullptr && child->property("action").toString() == QStringLiteral("deck_a.hotcue_1")) {
                clearRow = child;
                break;
            }
        }
        if (clearRow != nullptr) {
            break;
        }
    }
    if (clearRow == nullptr) {
        std::fprintf(stderr, "dj-ui: no row in the bindings editor stands for deck_a.hotcue_1\n");
        return 1;
    }
    auto *clearButton = qobject_cast<QQuickItem *>(clearRow->findChild<QObject *>(QStringLiteral("editClear")));
    if (clearButton == nullptr) {
        std::fprintf(stderr, "dj-ui: the row for deck_a.hotcue_1 has no Clear button\n");
        return 1;
    }
    if (!press(clearButton)) {
        std::fprintf(stderr, "dj-ui: the Clear button of a bindings row does not answer a click\n");
        return 1;
    }
    settle(40);
    const QVariantMap afterClear = bindingsRoot->property("editorBindings").toMap();
    if (afterClear.contains(QStringLiteral("f1.grid1"))) {
        std::fprintf(stderr, "dj-ui: Clear left the key f1.grid1 in the editor\n");
        return 1;
    }
    if (!afterClear.contains(QStringLiteral("f1.play1"))) {
        std::fprintf(stderr, "dj-ui: Clear took a key of another action (f1.play1) along\n");
        return 1;
    }
    auto *shownAssigned = qobject_cast<QQuickItem *>(clearRow->findChild<QObject *>(QStringLiteral("editorOrganList")));
    if (shownAssigned == nullptr || !shownAssigned->property("text").toString().isEmpty()) {
        std::fprintf(stderr, "dj-ui: Clear emptied the key but the row still shows \"%s\"\n",
                     shownAssigned == nullptr ? "(no column)" : qPrintable(shownAssigned->property("text").toString()));
        return 1;
    }
    std::fprintf(stderr, "dj-ui: Clear takes only its own action's keys off the row, and the row shows it\n");

    // Detect asks the controller service, which is a command-line program: a stand-in on the path answers the press
    // with a known organ, so the check proves the picker receives it and Add binds it — no hardware on the bus.
    const QString fakeDir = QDir::tempPath() + QStringLiteral("/hauler-fake-controller");
    QDir().mkpath(fakeDir);
    const QString fakeCli = fakeDir + QStringLiteral("/dj-controller");
    {
        QFile script(fakeCli);
        if (!script.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            std::fprintf(stderr, "dj-ui: the stand-in controller could not be written\n");
            return 1;
        }
        // The shebang must name a shell that exists here: a machine without /bin/sh (the stand has none) would make
        // this stand-in un-runnable and the check would pass by measuring nothing.
        const QString shellPath = QStandardPaths::findExecutable(QStringLiteral("sh"));
        if (shellPath.isEmpty()) {
            std::fprintf(stderr, "dj-ui: no shell to run the stand-in controller with\n");
            return 1;
        }
        // The stand-in writes down the words it was given: the window has to name the family it is working on, or the
        // listener looks at another panel and finds nothing (owner's report, 02.12: Detect stopped working).
        script.write(("#!" + shellPath + "\n"
                      "case \"$1\" in\n"
                      "  --organ-detect) echo \"$@\" > \"$(dirname \"$0\")/argv.txt\"; "
                      "echo \"detected=deck_a.record\" ;;\n"
                      "  *) exit 0 ;;\n"
                      "esac\n")
                         .toUtf8());
        script.close();
        QFile::setPermissions(fakeCli, QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner
                                           | QFileDevice::ReadGroup | QFileDevice::ExeGroup
                                           | QFileDevice::ReadOther | QFileDevice::ExeOther);
    }
    // The window prefers `DJ_CONTROLLER` (the launcher names the copy of this build), so the stand-in has to be
    // named there too: PATH alone is not enough once the gate pins the real program (owner's reports of 01.12).
    const QByteArray pathBefore = qgetenv("PATH");
    const QByteArray controllerBefore = qgetenv("DJ_CONTROLLER");
    qputenv("PATH", (fakeDir + QLatin1Char(':') + QString::fromLocal8Bit(pathBefore)).toLocal8Bit());
    qputenv("DJ_CONTROLLER", fakeCli.toLocal8Bit());
    auto *detectButton = qobject_cast<QQuickItem *>(clearRow->findChild<QObject *>(QStringLiteral("editDetect")));
    if (detectButton == nullptr) {
        qputenv("PATH", pathBefore);
        if (controllerBefore.isEmpty()) {
            qunsetenv("DJ_CONTROLLER");
        } else {
            qputenv("DJ_CONTROLLER", controllerBefore);
        }
        std::fprintf(stderr, "dj-ui: the row for deck_a.hotcue_1 has no Detect button\n");
        return 1;
    }
    if (!press(detectButton)) {
        qputenv("PATH", pathBefore);
        if (controllerBefore.isEmpty()) {
            qunsetenv("DJ_CONTROLLER");
        } else {
            qputenv("DJ_CONTROLLER", controllerBefore);
        }
        std::fprintf(stderr, "dj-ui: the Detect button of a bindings row does not answer a click\n");
        return 1;
    }
    // The listener answers when a press arrives, and the window does not wait for it: the check waits instead. A
    // synchronous Detect froze the whole shell for eight seconds and the press landed on a dead window (owner's
    // report, 02.12).
    auto *organPicker = qobject_cast<QQuickItem *>(clearRow->findChild<QObject *>(QStringLiteral("editOrgan")));
    if (organPicker == nullptr) {
        qputenv("PATH", pathBefore);
        std::fprintf(stderr, "dj-ui: the row for deck_a.hotcue_1 has no organ picker\n");
        return 1;
    }
    QString picked;
    for (int attempt = 0; attempt < 40; ++attempt) {
        settle(100);
        picked = organPicker->property("editText").toString();
        if (picked == QStringLiteral("deck_a.record")) {
            break;
        }
    }
    qputenv("PATH", pathBefore);
    if (controllerBefore.isEmpty()) {
        qunsetenv("DJ_CONTROLLER");
    } else {
        qputenv("DJ_CONTROLLER", controllerBefore);
    }
    {
        QFile argv(fakeDir + QStringLiteral("/argv.txt"));
        if (!argv.open(QIODevice::ReadOnly)) {
            std::fprintf(stderr, "dj-ui: Detect asked the controller service nothing at all\n");
            return 1;
        }
        const QString words = QString::fromUtf8(argv.readAll());
        if (!words.contains(QStringLiteral("--family"))) {
            std::fprintf(stderr, "dj-ui: Detect did not say which family it is on: %s\n", qPrintable(words));
            return 1;
        }
    }

    if (picked != QStringLiteral("deck_a.record")) {
        // A deck carrying its own name is the whole point: a bare "record" is a key that exists nowhere, and the DJ
        // binds it and gets nothing (owner's report, 02.12).
        std::fprintf(stderr, "dj-ui: Detect found deck_a.record and the picker shows \"%s\"\n", qPrintable(picked));
        return 1;
    }
    std::fprintf(stderr, "dj-ui: Detect puts the organ into the picker of its own row\n");
    // And Add binds what the picker holds, to the action of that row.
    auto *bindAddButton = qobject_cast<QQuickItem *>(clearRow->findChild<QObject *>(QStringLiteral("editAdd")));
    if (bindAddButton == nullptr || !press(bindAddButton)) {
        std::fprintf(stderr, "dj-ui: the Add button of a bindings row does not answer a click\n");
        return 1;
    }
    settle(40);
    const QVariantMap afterAdd = bindingsRoot->property("editorBindings").toMap();
    if (afterAdd.value(QStringLiteral("f1.deck_a.record")).toString()
        != QStringLiteral("deck_a.hotcue_1")) {
        std::fprintf(stderr,
                     "dj-ui: Add did not bind the detected organ to deck_a.hotcue_1: the editor holds %lld keys\n",
                     static_cast<long long>(afterAdd.size()));
        return 1;
    }
    std::fprintf(stderr, "dj-ui: Detect then Add binds the picked organ to the row's action\n");

    // A blank profile column is the compiled-in default, not "no profile": the command line leaves it blank for the
    // default. Read as empty, the editor loaded nothing and the owner saw a default with no keys (7d.11).
    bindingsRoot->setProperty("rows", QVariantList{ QStringLiteral("f1|Traktor Kontrol F1|f1|-|Absent|on|") });
    bindingsRoot->setProperty("chosen", 0);
    QCoreApplication::processEvents();
    const QString blankProfile = bindingsRoot->property("profileInUse").toString();
    if (blankProfile != QStringLiteral("default")) {
        std::fprintf(stderr, "dj-ui: a blank profile column reads as \"%s\" instead of default\n",
                     qPrintable(blankProfile));
        return 1;
    }
    bindingsRoot->setProperty("rows", QVariantList{ QStringLiteral("f1|Traktor Kontrol F1|f1|-|Absent|on|def2") });
    QCoreApplication::processEvents();
    const QString namedProfile = bindingsRoot->property("profileInUse").toString();
    if (namedProfile != QStringLiteral("def2")) {
        std::fprintf(stderr, "dj-ui: a named profile column reads as \"%s\"\n", qPrintable(namedProfile));
        return 1;
    }
    std::fprintf(stderr, "dj-ui: a blank profile column is the default, a named one is itself\n");

    // A boolean row is a switch, not a "Check" button: the kind is what the row shows, and a boolean wearing the device
    // probe's kind offers a button that answers `no output device matching "true"` (owner's report, 25.11). The row is
    // also written both ways, so the switch is not a picture of one.
    //
    // The switch itself is a row of the S4's Modes table now (owner's instruction, 29.11): the table has to carry it as a
    // switch, and the value has to travel to the engine's settings and back, or the row would only be a picture.
    if (QQuickItem *block = findInWindow(QStringLiteral("devicesBlock"))) {
        QVariantMap deckButtons;
        for (const QVariant &row : block->property("s4Modes").toList()) {
            const QVariantMap map = row.toMap();
            if (map.value(QStringLiteral("path")).toString()
                == QStringLiteral("layout:hideDeckButtonsWithController")) {
                deckButtons = map;
            }
        }
        if (deckButtons.isEmpty()) {
            std::fprintf(stderr,
                         "dj-ui: the S4's Modes table has no row for hiding the deck buttons with a controller\n");
            return 1;
        }
        if (deckButtons.value(QStringLiteral("kind")).toString() != QStringLiteral("switch")) {
            std::fprintf(stderr, "dj-ui: the deck buttons row of Modes is a %s, not a switch\n",
                         qPrintable(deckButtons.value(QStringLiteral("kind")).toString()));
            return 1;
        }
        QVariant before;
        if (!QMetaObject::invokeMethod(block, "rowValue", Q_RETURN_ARG(QVariant, before),
                                       Q_ARG(QVariant, QVariant(deckButtons)))) {
            std::fprintf(stderr, "dj-ui: the Modes table does not read the deck buttons setting\n");
            return 1;
        }
        const bool wasOn = before.toString() == QStringLiteral("true")
                           || before.toString() == QStringLiteral("on");
        if (!QMetaObject::invokeMethod(block, "writeRow", Q_ARG(QVariant, QVariant(deckButtons)),
                                       Q_ARG(QVariant, QVariant(!wasOn)))
            || !QMetaObject::invokeMethod(block, "writeRow", Q_ARG(QVariant, QVariant(deckButtons)),
                                          Q_ARG(QVariant, QVariant(wasOn)))) {
            std::fprintf(stderr, "dj-ui: the Modes table does not write the deck buttons setting\n");
            return 1;
        }
        settle(60);
        std::fprintf(stderr,
                     "dj-ui: hiding the deck buttons is a switch of the S4's Modes table and both ways of it answer: %s, then back\n",
                     wasOn ? "on" : "off");
    }


    if (seenRows.size() < 30) {
        std::fprintf(stderr, "dj-ui: only %lld lines were seen while the pages turned — the hint check proves little\n",
                     static_cast<long long>(seenRows.size()));
        return 1;
    }
    std::fprintf(stderr, "dj-ui: all %lld lines of the window describe themselves in a tooltip\n",
                 static_cast<long long>(seenRows.size()));


    // A line of the window writes as the hand would: the engine's file and the layout's file both have to carry the
    // value afterwards. This is what separates a window from a picture of one.
    struct Written {
        const char *row;
        QVariant value;
    };
    const QList<Written> written = {
        { "settingRow_engine_audio_block_frames", QVariant(256) },
        { "settingRow_layout_waveformBeats", QVariant(48.0) },
    };
    for (const Written &one : written) {
        QQuickItem *row = named(root, one.row);
        if (row == nullptr) {
            std::fprintf(stderr, "dj-ui: the window has no %s line\n", one.row);
            return 1;
        }
        if (!QMetaObject::invokeMethod(row, "write", Q_ARG(QVariant, one.value))) {
            std::fprintf(stderr, "dj-ui: the %s line refused the value\n", one.row);
            return 1;
        }
        // The line reloads from its owner after writing, and the engine's owner reads the file back through the
        // engine: a value that did not reach the file cannot show up here.
        const double shown = row->property("current").toDouble();
        const double wanted = one.value.toDouble();
        if (std::abs(shown - wanted) > 1e-6) {
            std::fprintf(stderr, "dj-ui: the %s line shows %.3f after writing %.3f\n", one.row, shown, wanted);
            return 1;
        }
    }

    // The collection folders are a list the DJ edits in this window — added and taken away with buttons, not typed into
    // a JSON file by hand (owner's request, 22.11). The proof is the same as for the other lines: what the row shows, what
    // the model holds and what the file carries have to be one answer.
    // The rows of a page exist while that page is the one on screen, so the library is opened the way the DJ opens it.
    if (!press(findInWindow(QStringLiteral("settingsSection_library")))) {
        std::fprintf(stderr, "dj-ui: the library section does not answer a click\n");
        return 1;
    }
    settle(60);
    // Rows live inside the popup's own content, not in the window's item tree: that is where the eye sees them.
    QQuickItem *foldersRow = findInWindow(QStringLiteral("settingRow_layout_collectionRoots"));
    if (foldersRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the library section has no list of collection folders\n");
        return 1;
    }
    auto *settings = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                         QAnyStringView("Settings"));
    auto *layoutState = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                           QAnyStringView("LayoutState"));
    if (settings == nullptr || layoutState == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings model or the arrangement is not reachable from the check\n");
        return 1;
    }
    const QString firstRoot = QDir::tempPath() + QStringLiteral("/hauler-collection-one");
    const QString secondRoot = QDir::tempPath() + QStringLiteral("/hauler-collection-two");
    QDir().mkpath(firstRoot);
    QDir().mkpath(secondRoot);
    for (const QString &root : {firstRoot, secondRoot}) {
        if (!QMetaObject::invokeMethod(foldersRow, "addFolder", Q_ARG(QVariant, QVariant(root)))) {
            std::fprintf(stderr, "dj-ui: the collection row refused to add %s\n", qPrintable(root));
            return 1;
        }
    }
    settle(40);
    const auto shownFolders = foldersRow->property("folders").toList();
    if (!shownFolders.contains(QVariant(firstRoot)) || !shownFolders.contains(QVariant(secondRoot))) {
        std::fprintf(stderr, "dj-ui: the collection list shows %lld folders instead of the two just added\n",
                     static_cast<long long>(shownFolders.size()));
        return 1;
    }
    QStringList inModel;
    if (!QMetaObject::invokeMethod(settings, "collectionRoots", Q_RETURN_ARG(QStringList, inModel))) {
        std::fprintf(stderr, "dj-ui: the model would not name the collection folders\n");
        return 1;
    }
    if (!inModel.contains(firstRoot) || !inModel.contains(secondRoot)) {
        std::fprintf(stderr, "dj-ui: the model holds %s instead of the folders the row shows\n",
                     qPrintable(inModel.join(QStringLiteral(", "))));
        return 1;
    }
    if (!QMetaObject::invokeMethod(layoutState, "save")) {
        std::fprintf(stderr, "dj-ui: the arrangement refused to be saved with the new collection folders\n");
        return 1;
    }
    if (!QMetaObject::invokeMethod(layoutState, "load")) {
        std::fprintf(stderr, "dj-ui: the arrangement refused to be read back\n");
        return 1;
    }
    const QStringList afterRestart = layoutState->property("collectionRoots").toStringList();
    if (!afterRestart.contains(firstRoot) || !afterRestart.contains(secondRoot)) {
        std::fprintf(stderr, "dj-ui: the folders did not survive being read back: %s\n",
                     qPrintable(afterRestart.join(QStringLiteral(", "))));
        return 1;
    }
    // Taking one away is an edit too: it must leave both the list on screen and the file.
    if (!QMetaObject::invokeMethod(foldersRow, "removeFolder", Q_ARG(QVariant, QVariant(firstRoot)))) {
        std::fprintf(stderr, "dj-ui: the collection row refused to remove %s\n", qPrintable(firstRoot));
        return 1;
    }
    settle(40);
    if (foldersRow->property("folders").toList().contains(QVariant(firstRoot))) {
        std::fprintf(stderr, "dj-ui: the removed folder is still in the list on screen\n");
        return 1;
    }
    QStringList afterRemove;
    if (!QMetaObject::invokeMethod(settings, "collectionRoots", Q_RETURN_ARG(QStringList, afterRemove))
        || afterRemove.contains(firstRoot)) {
        std::fprintf(stderr, "dj-ui: the removed folder is still in the model\n");
        return 1;
    }
    // A folder picked in the dialog arrives as a URL, because a Qt dialog speaks URLs. Written into the list as it
    // comes, it became the shell's own working folder with the URL glued to it — `…/file:/home/…` — and the collection
    // then scanned nothing (owner's report, 02.12: «странный путь относительно текущего пути с конкатенацией… с
    // префиксом file:»). The row, the model and the file must all hold the folder the DJ chose.
    const QString pickedRoot = QDir::tempPath() + QStringLiteral("/hauler-collection-picked");
    QDir().mkpath(pickedRoot);
    const QString pickedUrl = QUrl::fromLocalFile(pickedRoot).toString();
    if (!pickedUrl.startsWith(QStringLiteral("file://"))) {
        std::fprintf(stderr, "dj-ui: the check could not build a file URL out of %s\n", qPrintable(pickedRoot));
        return 1;
    }
    // The gesture the owner made: the dialog answers with a URL, and the Add button puts what the field holds into the
    // list. Calling the row's function directly would skip the dialog's answer — the one line that was wrong.
    // Inside this row, not merely on screen: the page holds more than one framed block, and a name found elsewhere would
    // test somebody else's Add (the row's own children are the ones the DJ's eye is on).
    auto *folderDialog = foldersRow->findChild<QObject *>(QStringLiteral("folderDialog"));
    auto *folderField = foldersRow->findChild<QQuickItem *>(QStringLiteral("folderAddField"));
    auto *addFolderButton = foldersRow->findChild<QQuickItem *>(QStringLiteral("folderAdd"));
    if (folderDialog == nullptr || folderField == nullptr || addFolderButton == nullptr) {
        std::fprintf(stderr, "dj-ui: the folder dialog, its field or its Add button is missing\n");
        return 1;
    }
    // What the dialog's answer means in the field: the same conversion the handler runs, with a URL as the dialog hands
    // it over. A dialog cannot be driven offscreen, and this is the expression its answer passes through — so this is
    // where a URL written into a list of paths is caught (owner's report, 02.12).
    QVariant fromAnswer;
    if (!QMetaObject::invokeMethod(foldersRow, "folderFromAnswer",
                                   Q_RETURN_ARG(QVariant, fromAnswer),
                                   Q_ARG(QVariant, QVariant(QUrl(pickedUrl))))) {
        std::fprintf(stderr, "dj-ui: the collection row cannot read a dialog's answer\n");
        return 1;
    }
    const QString typed = fromAnswer.toString();
    if (typed != pickedRoot) {
        std::fprintf(stderr, "dj-ui: the dialog answered %s and the field would hold \"%s\"\n",
                     qPrintable(pickedUrl), qPrintable(typed));
        return 1;
    }
    folderField->setProperty("text", typed);
    if (!press(addFolderButton)) {
        std::fprintf(stderr, "dj-ui: the Add button under the path field does not answer a click\n");
        return 1;
    }
    settle(60);
    QStringList afterUrl;
    if (!QMetaObject::invokeMethod(settings, "collectionRoots", Q_RETURN_ARG(QStringList, afterUrl))
        || !afterUrl.contains(pickedRoot)) {
        std::fprintf(stderr,
                     "dj-ui: the folder picked in the dialog did not reach the list as a path: %s\n",
                     qPrintable(afterUrl.join(QStringLiteral(", "))));
        return 1;
    }
    for (const QString &root : afterUrl) {
        if (root.contains(QStringLiteral("file:")) || !QFileInfo(root).isAbsolute()) {
            std::fprintf(stderr, "dj-ui: the list holds %s, which is not the folder that was chosen\n",
                         qPrintable(root));
            return 1;
        }
    }
    // A relative folder is refused, and it is refused out loud: joining it to the shell's own working folder is what
    // produced the strange path in the first place. Nothing new may appear in the list.
    QMetaObject::invokeMethod(foldersRow, "addFolder", Q_ARG(QVariant, QStringLiteral("music/sub")));
    settle(40);
    QStringList afterRelative;
    if (!QMetaObject::invokeMethod(settings, "collectionRoots", Q_RETURN_ARG(QStringList, afterRelative))
        || afterRelative.size() != afterUrl.size()) {
        std::fprintf(stderr, "dj-ui: a relative folder was taken into the collection: %s\n",
                     qPrintable(afterRelative.join(QStringLiteral(", "))));
        return 1;
    }
    for (const QString &root : afterRelative) {
        if (root.endsWith(QStringLiteral("/music/sub")) || root.endsWith(QStringLiteral("music/sub"))) {
            std::fprintf(stderr, "dj-ui: a relative folder was taken into the collection as %s\n",
                         qPrintable(root));
            return 1;
        }
    }
    // The second line of the same defence: whatever writes a root, a URL that reaches the model must still become a
    // path — a caller other than this dialog is one refactor away.
    const QString otherRoot = QDir::tempPath() + QStringLiteral("/hauler-collection-from-url");
    QDir().mkpath(otherRoot);
    bool added = false;
    if (!QMetaObject::invokeMethod(settings, "addCollectionRoot", Q_RETURN_ARG(bool, added),
                                   Q_ARG(QString, QUrl::fromLocalFile(otherRoot).toString()))
        || !added) {
        std::fprintf(stderr, "dj-ui: the model refused a folder handed over as a URL\n");
        return 1;
    }
    QStringList afterDirect;
    if (!QMetaObject::invokeMethod(settings, "collectionRoots", Q_RETURN_ARG(QStringList, afterDirect))
        || !afterDirect.contains(otherRoot)) {
        std::fprintf(stderr, "dj-ui: a URL reached the collection list instead of a path: %s\n",
                     qPrintable(afterDirect.join(QStringLiteral(", "))));
        return 1;
    }
    QMetaObject::invokeMethod(settings, "removeCollectionRoot", Q_RETURN_ARG(bool, added),
                              Q_ARG(QString, otherRoot));
    // The rows on screen agree with the model, which is the promise of every settings row on this page.
    if (!foldersRow->property("folders").toList().contains(QVariant(pickedRoot))) {
        std::fprintf(stderr, "dj-ui: the collection row does not show the folder it added\n");
        return 1;
    }

    // The table has to be a table the eye can use: tall enough for four rows even when the collection is empty, and
    // nothing drawn over it (owner's report, 22.11: the list was too low and the lines below sat on top of it).
    QQuickItem *table = findInWindow(QStringLiteral("folderTable"));
    QQuickItem *addButton = findInWindow(QStringLiteral("folderAdd"));
    QQuickItem *removeButton = findInWindow(QStringLiteral("folderRemove"));
    if (table == nullptr || addButton == nullptr || removeButton == nullptr) {
        std::fprintf(stderr, "dj-ui: the collection row has no table or no buttons\n");
        return 1;
    }
    // Four rows of 20 px and the frame's own border: the frame must end under the fourth row, not hang below it
    // (owner's report, 22.11).
    const double tableHeight = table->height();
    if (tableHeight < 4 * 20.0 || tableHeight > 4 * 20.0 + 4) {
        std::fprintf(stderr, "dj-ui: the collection table is %.0f px tall, where four rows and their border are 82\n",
                     tableHeight);
        return 1;
    }
    // The block itself is one framed thing: its frame has to hold the label, the table, the field and the buttons.
    QQuickItem *block = findInWindow(QStringLiteral("folderBlock"));
    if (block == nullptr) {
        std::fprintf(stderr, "dj-ui: the collection folders have no block of their own\n");
        return 1;
    }
    const QRectF blockRect(block->mapToScene(QPointF(0, 0)), block->size());
    for (QQuickItem *part : {table, addButton, removeButton}) {
        const QRectF partRect(part->mapToScene(QPointF(0, 0)), part->size());
        if (!blockRect.contains(partRect)) {
            std::fprintf(stderr,
                         "dj-ui: %s at x %.0f..%.0f y %.0f..%.0f is outside the collection block "
                         "x %.0f..%.0f y %.0f..%.0f\n",
                         qPrintable(part->objectName()), partRect.left(), partRect.right(), partRect.top(),
                         partRect.bottom(), blockRect.left(), blockRect.right(), blockRect.top(), blockRect.bottom());
            return 1;
        }
    }
    // The buttons live in one row under the path field: Add first, Remove to its right (owner's order, 22.11).
    const QRectF addRect(addButton->mapToScene(QPointF(0, 0)), addButton->size());
    const QRectF removeRect(removeButton->mapToScene(QPointF(0, 0)), removeButton->size());
    QQuickItem *fieldForButtons = findInWindow(QStringLiteral("folderAddField"));
    if (fieldForButtons == nullptr) {
        std::fprintf(stderr, "dj-ui: the collection row has no path field\n");
        return 1;
    }
    const QRectF fieldAbove(fieldForButtons->mapToScene(QPointF(0, 0)), fieldForButtons->size());
    if (addRect.top() < fieldAbove.bottom()) {
        std::fprintf(stderr, "dj-ui: Add at y %.0f is not under the path field, which ends at %.0f\n", addRect.top(),
                     fieldAbove.bottom());
        return 1;
    }
    if (std::abs(addRect.top() - removeRect.top()) > 2.0) {
        std::fprintf(stderr, "dj-ui: Add and Remove are not on one line: y %.0f and %.0f\n", addRect.top(),
                     removeRect.top());
        return 1;
    }
    if (addRect.left() >= removeRect.left()) {
        std::fprintf(stderr, "dj-ui: Add at x %.0f is not first (Remove at %.0f)\n", addRect.left(),
                     removeRect.left());
        return 1;
    }
    const QRectF rowRect(foldersRow->mapToScene(QPointF(0, 0)), foldersRow->size());
    const QRectF tableRect(table->mapToScene(QPointF(0, 0)), table->size());
    if (!rowRect.contains(tableRect)) {
        std::fprintf(stderr, "dj-ui: the collection table sticks out of its own line (%.0f x %.0f in %.0f x %.0f)\n",
                     tableRect.width(), tableRect.height(), rowRect.width(), rowRect.height());
        return 1;
    }
    // A button the DJ cannot reach is not a button: both have to lie inside the panel, not past its right edge
    // (owner's report, 22.11: Add and Remove were outside the window).
    const QRectF panelRect(panel->mapToScene(QPointF(0, 0)), panel->size());
    for (QQuickItem *button : {addButton, removeButton}) {
        const QRectF buttonRect(button->mapToScene(QPointF(0, 0)), button->size());
        if (!panelRect.contains(buttonRect)) {
            std::fprintf(stderr,
                         "dj-ui: the %s button is outside the panel: x %.0f..%.0f where the panel ends at %.0f\n",
                         button == addButton ? "Add" : "Remove", buttonRect.left(), buttonRect.right(),
                         panelRect.right());
            return 1;
        }
    }
    // The page's own width, not the panel's: the sections on the left take a share of the panel, and a block sized
    // against the panel fits the panel and still leaves the page (owner's report, 22.11).
    QQuickItem *pageFlick = nullptr;
    for (QQuickItem *pageParent = foldersRow->parentItem(); pageParent != nullptr; pageParent = pageParent->parentItem()) {
        if (pageParent->inherits("QQuickFlickable")) {
            pageFlick = pageParent;
            break;
        }
    }
    const QRectF pageRect(pageFlick != nullptr ? pageFlick->mapToScene(QPointF(0, 0)) : QPointF(0, 0),
                          pageFlick != nullptr ? pageFlick->size() : panel->size());
    for (QQuickItem *inside : {table, addButton, removeButton, findInWindow(QStringLiteral("folderAddField")),
                               findInWindow(QStringLiteral("folderBrowse"))}) {
        if (inside == nullptr) {
            std::fprintf(stderr, "dj-ui: a part of the collection row is missing\n");
            return 1;
        }
        const QRectF rect(inside->mapToScene(QPointF(0, 0)), inside->size());
        // Inside the page, and no further: the block spans the row, so its right edge sits a margin away from the
        // page's edge — the same margin it keeps on the left.
        if (rect.right() > pageRect.right() - 8 || rect.left() < pageRect.left() - 0.5) {
            std::fprintf(stderr,
                         "dj-ui: %s spans x %.0f..%.0f where the page ends at %.0f (page %.0f wide)\n",
                         qPrintable(inside->objectName()), rect.left(), rect.right(), pageRect.right(),
                         pageRect.width());
            return 1;
        }
    }
    // The path field carries a button for picking a folder, and it sits to the right of the field. The dialog itself is
    // not opened here: a native dialog in a headless run waits for a hand that is not there. What is checked is that the
    // button is where it belongs and that the field still only fills — the list changes when Add is pressed, not before.
    QQuickItem *pathField = findInWindow(QStringLiteral("folderAddField"));
    QQuickItem *browseButton = findInWindow(QStringLiteral("folderBrowse"));
    if (pathField == nullptr || browseButton == nullptr) {
        std::fprintf(stderr, "dj-ui: the collection row has no path field or no browse button\n");
        return 1;
    }
    const QRectF fieldRect(pathField->mapToScene(QPointF(0, 0)), pathField->size());
    const QRectF browseRect(browseButton->mapToScene(QPointF(0, 0)), browseButton->size());
    if (browseRect.left() < fieldRect.right() - 1) {
        std::fprintf(stderr, "dj-ui: the browse button sits at x %.0f inside the field (field ends at %.0f)\n",
                     browseRect.left(), fieldRect.right());
        return 1;
    }
    const auto beforeBrowse = foldersRow->property("folders").toList().size();
    if (!press(browseButton)) {
        std::fprintf(stderr, "dj-ui: the browse button does not answer a click\n");
        return 1;
    }
    settle(40);
    if (foldersRow->property("folders").toList().size() != beforeBrowse) {
        std::fprintf(stderr, "dj-ui: pressing the browse button added a folder without Add\n");
        return 1;
    }
    QQuickItem *nextRow = findInWindow(QStringLiteral("settingRow_engine_library_history_min_seconds"));
    if (nextRow != nullptr) {
        const QRectF nextRect(nextRow->mapToScene(QPointF(0, 0)), nextRow->size());
        if (rowRect.intersects(nextRect)) {
            std::fprintf(stderr, "dj-ui: the collection line (bottom %.0f) runs into the next one (top %.0f)\n",
                         rowRect.bottom(), nextRect.top());
            return 1;
        }
    }
    std::fprintf(stderr,
                 "dj-ui: the collection folders are a table %.0f px tall, with the path field and a row of Add/Remove "
                 "under it, nothing drawn over anything: %lld shown, one removed, the rest kept in the file "
                 "(page %.0f px, table x %.0f..%.0f, panel right %.0f)\n",
                 tableHeight, static_cast<long long>(shownFolders.size()), pageRect.width(),
                 tableRect.left(), tableRect.right(), panelRect.right());

    // The theme is a whole palette at a time, and the promise is that it outlives the window: it is written through
    // its own line, saved into layout.json with the arrangement, and read back by the loader that starts the shell.
    QQuickItem *themeRow = findInWindow(QStringLiteral("settingRow_ui_themeSet"));
    if (themeRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the window has no theme line\n");
        return 1;
    }
    auto *ui = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"), QAnyStringView("UiSettings"));
    auto *layout = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"), QAnyStringView("LayoutState"));
    if (ui == nullptr || layout == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell's settings are not reachable from the check\n");
        return 1;
    }
    const QString before = ui->property("themeBackground").toString();
    if (!QMetaObject::invokeMethod(themeRow, "write", Q_ARG(QVariant, QVariant(QStringLiteral("graphite"))))) {
        std::fprintf(stderr, "dj-ui: the theme line refused to change the set\n");
        return 1;
    }
    const QString after = ui->property("themeBackground").toString();
    if (after == before) {
        std::fprintf(stderr, "dj-ui: choosing a theme set changed nothing (still %s)\n", qPrintable(before));
        return 1;
    }
    if (!QMetaObject::invokeMethod(layout, "save")) {
        std::fprintf(stderr, "dj-ui: the arrangement refused to be saved\n");
        return 1;
    }
    // A restart in the same process: read the file back through the loader, then look at the colours again.
    if (!QMetaObject::invokeMethod(layout, "load")) {
        std::fprintf(stderr, "dj-ui: the arrangement refused to be read back\n");
        return 1;
    }
    const QString reloaded = ui->property("themeBackground").toString();
    if (reloaded != after) {
        std::fprintf(stderr, "dj-ui: the theme did not survive being read back: %s became %s\n", qPrintable(after),
                     qPrintable(reloaded));
        return 1;
    }
    const double beats = layout->property("waveformBeats").toDouble();
    if (std::abs(beats - 48.0) > 1e-6) {
        std::fprintf(stderr, "dj-ui: the layout value did not survive being read back: %.0f\n", beats);
        return 1;
    }

    // The wheel over the window belongs to the window: a modal popup must not let it through to the waveform behind, which
    // zoomed the deck under the DJ's hand (owner's report, 21.11).
    {
        auto *layoutState = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                               QAnyStringView("LayoutState"));
        // Any deck's strip will do: the question is whether the wheel reaches a waveform at all, not which one.
        QQuickItem *hand = nullptr;
        std::function<void(QQuickItem *)> findHand = [&](QQuickItem *node) {
            if (hand == nullptr && node->objectName().startsWith(QStringLiteral("waveformHand_"))) {
                hand = node;
                return;
            }
            for (QQuickItem *child : node->childItems()) {
                findHand(child);
                if (hand != nullptr) {
                    return;
                }
            }
        };
        findHand(root);
        if (layoutState == nullptr || hand == nullptr) {
            std::fprintf(stderr, "dj-ui: no waveform strip to send the wheel to\n");
            return 1;
        }        {
            const double before = layoutState->property("waveformBeats").toDouble();
            const QPointF centre = hand->mapToScene(QPointF(hand->width() / 2.0, hand->height() / 2.0));
            const auto wheel = [&centre](QQuickWindow *target) {
                QWheelEvent event(centre, target->mapToGlobal(centre.toPoint()), QPoint(0, 0), QPoint(0, 120),
                                  Qt::NoButton, Qt::NoModifier, Qt::NoScrollPhase, false);
                QCoreApplication::sendEvent(target, &event);
            };
            wheel(window);
            settle(40);
            const double during = layoutState->property("waveformBeats").toDouble();
            if (std::abs(during - before) > 1e-6) {
                std::fprintf(stderr, "dj-ui: the wheel over the settings window zoomed the waveform: %.1f to %.1f\n",
                             before, during);
                return 1;
            }
            // And the probe is not vacuous: with the window closed the same event does zoom.
            if (!press(named(root, QStringLiteral("settingsClose")))) {
                std::fprintf(stderr, "dj-ui: the close button does not answer before the wheel probe\n");
                return 1;
            }
            settle(60);
            wheel(window);
            settle(40);
            const double after = layoutState->property("waveformBeats").toDouble();
            if (std::abs(after - before) < 1e-6) {
                std::fprintf(stderr, "dj-ui: the wheel did not reach the waveform at all, so the probe proves nothing\n");
                return 1;
            }
            // Leave the layout as it was found, and open the window again for the rest of the check.
            layoutState->setProperty("waveformBeats", before);
            settle(20);
            std::fprintf(stderr, "dj-ui: the wheel is blocked by the window (%.1f stayed) and reaches the strip without it\n",
                         before);
            if (!press(gear) || !isOpen()) {
                std::fprintf(stderr, "dj-ui: the window did not reopen after the wheel probe\n");
                return 1;
            }
            settle(40);
        }
    }

    // The file has to hold what the reader can read: a pair written as text stopped the engine from starting (owner's
    // report, 21.11), so the check looks at the bytes the window left behind.
    if (auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"), QAnyStringView("Settings"))) {
        QString filePath;
        if (QMetaObject::invokeMethod(model, "fileOf", Q_RETURN_ARG(QString, filePath),
                                      Q_ARG(QString, QStringLiteral("engine:audio.headphones.pair")))) {
            QFile config(filePath);
            if (config.open(QIODevice::ReadOnly)) {
                const QString text = QString::fromUtf8(config.readAll());
                if (text.contains(QStringLiteral("pair = \""))) {
                    std::fprintf(stderr, "dj-ui: the settings file holds a channel pair as text: %s\n",
                                 qPrintable(text));
                    return 1;
                }
                if (text.contains(QStringLiteral("pair = ["))) {
                    std::fprintf(stderr, "dj-ui: the channel pair was written as an array, which is what the engine reads\n");
                }
            }
        }
    }

    if (!press(named(root, QStringLiteral("settingsClose"))) || isOpen()) {
        std::fprintf(stderr, "dj-ui: the settings window did not close\n");
        return 1;
    }

    std::fprintf(stderr,
                 "dj-ui: the settings window opens from its button, holds %lld sections, turned %d pages and closed\n",
                 static_cast<long long>(sections.size()), turned);
    std::fprintf(stderr, "dj-ui: the sections take %.0f px and the settings %.0f px of a %.0f px panel\n", navWidth,
                 contentWidth, panel->width());
    std::fprintf(stderr, "dj-ui: the panel stays inside the window: %.0fx%.0f in %.0fx%.0f\n", inside.width(),
                 inside.height(), bounds.width(), bounds.height());
    std::fprintf(stderr, "dj-ui: two lines of the window wrote their value: block frames and waveform beats\n");
    std::fprintf(stderr, "dj-ui: the theme set outlived a reload: %s to %s, and %s to %s\n", qPrintable(before),
                 qPrintable(after), "graphite", qPrintable(reloaded));
    std::fprintf(stderr, "dj-ui: all cases passed\n");
    return 0;
}

/// `--automix-range-check`: the overlap field offers one to thirty seconds, and a plain number reaches the file.
///
/// Owner's report (03.12): «значение Overlap… можно поставить только либо 0 либо 1». The row took its range from
/// `SettingRow`'s defaults (0…1) because the row definition named no range — the field was right and its limits
/// were never set. This check reads the spin box the DJ actually turns, so a row that loses its range again
/// fails here instead of in his hands.
int runAutomixRangeCheck(QQmlApplicationEngine &engine, SettingsModel &settings)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no window to put settings in\n");
        return 1;
    }
    auto *root = window->contentItem();
    QObject *settingsWindow = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindow == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings window in the shell\n");
        return 1;
    }
    auto *content = qobject_cast<QQuickItem *>(settingsWindow->property("contentItem").value<QObject *>());
    if (content == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no content\n");
        return 1;
    }
    QQuickItem *gear = named(root, QStringLiteral("settingsButton"));
    if (gear == nullptr || !press(gear) || !settingsWindow->property("visible").toBool()) {
        std::fprintf(stderr, "dj-ui: the settings button did not open the window\n");
        return 1;
    }
    settle(120);
    QQuickItem *section = named(content, QStringLiteral("settingsSection_automix"));
    if (section == nullptr || !press(section)) {
        std::fprintf(stderr, "dj-ui: the settings window has no auto-mix section to open\n");
        return 1;
    }
    settle(120);

    QQuickItem *row = named(content, QStringLiteral("settingRow_engine_automix_fade_seconds"));
    if (row == nullptr) {
        std::fprintf(stderr, "dj-ui: the auto-mix section has no overlap row\n");
        return 1;
    }
    // The spin box is the control the DJ turns; nothing else in the row carries a range.
    QObject *spin = nullptr;
    for (QObject *child : row->findChildren<QObject *>()) {
        if (child->inherits("QQuickSpinBox")) {
            spin = child;
            break;
        }
    }
    if (spin == nullptr) {
        std::fprintf(stderr, "dj-ui: the overlap row has no field to turn\n");
        return 1;
    }
    const double from = spin->property("from").toDouble();
    const double to = spin->property("to").toDouble();
    if (from > 1.0 || to < 30.0) {
        std::fprintf(stderr, "dj-ui: the overlap field offers %g to %g, not 1 to 30\n", from, to);
        return 1;
    }
    // The key itself, through the same door the row writes with: a field whose value never reaches the file is
    // a field that does nothing, whatever it shows.
    if (!settings.set(QStringLiteral("engine:automix.fade_seconds"), 8.0)) {
        std::fprintf(stderr, "dj-ui: the settings model refused to write the overlap\n");
        return 1;
    }
    const QVariant stored = settings.value(QStringLiteral("engine:automix.fade_seconds"));
    if (stored.toDouble() != 8.0) {
        std::fprintf(stderr, "dj-ui: the overlap was written as 8 but reads back as \"%s\"\n",
                     qPrintable(stored.toString()));
        return 1;
    }
    // And the field shows what the file holds.
    if (!spin->setProperty("value", 8)) {
        std::fprintf(stderr, "dj-ui: the overlap field would not take 8\n");
        return 1;
    }

    // The switch beside it: beat-matched joints can be turned off, and turning it off reaches the file.
    QQuickItem *matchRow = named(content, QStringLiteral("settingRow_engine_automix_beat_match"));
    if (matchRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the auto-mix section has no beat-match switch\n");
        return 1;
    }
    if (!matchRow->isVisible()) {
        std::fprintf(stderr, "dj-ui: the beat-match switch is in the section but not visible\n");
        return 1;
    }
    QObject *toggle = nullptr;
    for (QObject *child : matchRow->findChildren<QObject *>()) {
        if (child->inherits("QQuickSwitch")) {
            toggle = child;
            break;
        }
    }
    if (toggle == nullptr) {
        std::fprintf(stderr, "dj-ui: the beat-match row has no switch to flip\n");
        return 1;
    }
    if (!toggle->property("checked").toBool()) {
        std::fprintf(stderr, "dj-ui: the beat-match switch starts off, and joints are matched by default\n");
        return 1;
    }
    if (!settings.set(QStringLiteral("engine:automix.beat_match"), false)) {
        std::fprintf(stderr, "dj-ui: the settings model refused to turn the beat match off\n");
        return 1;
    }
    const QVariant off = settings.value(QStringLiteral("engine:automix.beat_match"));
    if (off.toBool()) {
        std::fprintf(stderr, "dj-ui: the beat match was turned off but reads back as \"%s\"\n",
                     qPrintable(off.toString()));
        return 1;
    }
    // And back, so the check leaves the file the way it found it.
    settings.set(QStringLiteral("engine:automix.beat_match"), true);

    // The limit in percent, under the switch: a number the DJ turns, in the range the engine accepts.
    QQuickItem *limitRow = named(content, QStringLiteral("settingRow_engine_automix_beat_match_percent"));
    if (limitRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the auto-mix section has no limit between tempos\n");
        return 1;
    }
    QObject *limitSpin = nullptr;
    for (QObject *child : limitRow->findChildren<QObject *>()) {
        if (child->inherits("QQuickSpinBox")) {
            limitSpin = child;
            break;
        }
    }
    if (limitSpin == nullptr) {
        std::fprintf(stderr, "dj-ui: the limit row has no field to turn\n");
        return 1;
    }
    const double limitFrom = limitSpin->property("from").toDouble();
    const double limitTo = limitSpin->property("to").toDouble();
    if (limitFrom > 1.0 || limitTo < 50.0) {
        std::fprintf(stderr, "dj-ui: the limit field offers %g to %g percent, not 1 to 50\n", limitFrom,
                     limitTo);
        return 1;
    }
    if (!settings.set(QStringLiteral("engine:automix.beat_match_percent"), 25.0)) {
        std::fprintf(stderr, "dj-ui: the settings model refused to write the limit\n");
        return 1;
    }
    const QVariant limitStored = settings.value(QStringLiteral("engine:automix.beat_match_percent"));
    if (limitStored.toDouble() != 25.0) {
        std::fprintf(stderr, "dj-ui: the limit was written as 25 but reads back as \"%s\"\n",
                     qPrintable(limitStored.toString()));
        return 1;
    }
    settings.set(QStringLiteral("engine:automix.beat_match_percent"), 10.0);
    std::printf("dj-ui: the overlap field offers %g to %g seconds and wrote 8 to the settings file; the beat "
                "match switch sits beside it and turns off; the limit offers %g to %g percent and wrote 25\n",
                from, to, limitFrom, limitTo);
    return 0;
}

/// A key the settings file does not carry shows the engine's own default in the window, not the bottom of the
/// counter: OSC port 7700 (the engine sends there when the key is absent), the address and the message paths as
/// placeholders, and the preview volume in decibels inside its real range. Looking at the page must not write
/// those defaults into the file — only a hand that moves a field does.
int runSettingsDefaultsCheck(QQmlApplicationEngine &engine, SettingsModel &settings)
{
    for (const char *key : {"engine:osc.port", "engine:osc.address", "engine:osc.paths.low",
                            "engine:preview.gain_db"}) {
        if (settings.value(QString::fromLatin1(key)).isValid()) {
            std::fprintf(stderr, "dj-ui: the settings file already carries %s; this check needs a file without it\n",
                         key);
            return 1;
        }
    }
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no window to put settings in\n");
        return 1;
    }
    auto *root = window->contentItem();
    QObject *settingsWindow = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindow == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings window in the shell\n");
        return 1;
    }
    auto *content = qobject_cast<QQuickItem *>(settingsWindow->property("contentItem").value<QObject *>());
    if (content == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no content\n");
        return 1;
    }
    QQuickItem *gear = named(root, QStringLiteral("settingsButton"));
    if (gear == nullptr || !press(gear) || !settingsWindow->property("visible").toBool()) {
        std::fprintf(stderr, "dj-ui: the settings button did not open the window\n");
        return 1;
    }
    settle(120);
    const auto openSection = [&](const char *key) -> bool {
        QQuickItem *button = named(content, QStringLiteral("settingsSection_") + QString::fromLatin1(key));
        if (button == nullptr || !press(button)) {
            return false;
        }
        settle(120);
        return true;
    };
    const auto spinBoxIn = [](QQuickItem *row) -> QObject * {
        if (row == nullptr) {
            return nullptr;
        }
        for (QObject *child : row->findChildren<QObject *>()) {
            if (child->inherits("QQuickSpinBox")) {
                return child;
            }
        }
        return nullptr;
    };

    if (!openSection("osc")) {
        std::fprintf(stderr, "dj-ui: the settings window has no OSC section to open\n");
        return 1;
    }
    QQuickItem *portRow = named(content, QStringLiteral("settingRow_engine_osc_port"));
    QObject *portSpin = spinBoxIn(portRow);
    if (portSpin == nullptr) {
        std::fprintf(stderr, "dj-ui: the OSC section has no port field\n");
        return 1;
    }
    if (portSpin->property("from").toInt() != 1 || portSpin->property("to").toInt() != 65535) {
        std::fprintf(stderr, "dj-ui: the port field offers %d to %d, not 1 to 65535\n",
                     portSpin->property("from").toInt(), portSpin->property("to").toInt());
        return 1;
    }
    if (portSpin->property("value").toInt() != 7700) {
        std::fprintf(stderr, "dj-ui: the port field shows %d where the engine sends to 7700\n",
                     portSpin->property("value").toInt());
        return 1;
    }
    QQuickItem *addressRow = named(content, QStringLiteral("settingRow_engine_osc_address"));
    QQuickItem *addressField = named(addressRow, QStringLiteral("settingField_engine_osc_address"));
    if (addressField == nullptr) {
        std::fprintf(stderr, "dj-ui: the OSC section has no address field\n");
        return 1;
    }
    if (!addressField->property("text").toString().isEmpty()) {
        std::fprintf(stderr, "dj-ui: the address field shows \"%s\" for a key the file does not carry\n",
                     qPrintable(addressField->property("text").toString()));
        return 1;
    }
    if (addressField->property("placeholderText").toString() != QStringLiteral("127.0.0.1")) {
        std::fprintf(stderr, "dj-ui: the address field's placeholder says \"%s\", not 127.0.0.1\n",
                     qPrintable(addressField->property("placeholderText").toString()));
        return 1;
    }
    QQuickItem *lowRow = named(content, QStringLiteral("settingRow_engine_osc_paths_low"));
    QQuickItem *lowField = named(lowRow, QStringLiteral("settingField_engine_osc_paths_low"));
    if (lowField == nullptr || lowField->property("placeholderText").toString() != QStringLiteral("/audio/low")) {
        std::fprintf(stderr, "dj-ui: the low path field does not name /audio/low\n");
        return 1;
    }

    if (!openSection("preview")) {
        std::fprintf(stderr, "dj-ui: the settings window has no Preview section to open\n");
        return 1;
    }
    QQuickItem *gainRow = named(content, QStringLiteral("settingRow_engine_preview_gain_db"));
    QObject *gainSpin = spinBoxIn(gainRow);
    if (gainSpin == nullptr) {
        std::fprintf(stderr, "dj-ui: the Preview section has no volume field\n");
        return 1;
    }
    if (gainSpin->property("from").toInt() != -60 || gainSpin->property("to").toInt() != 12) {
        std::fprintf(stderr, "dj-ui: the preview volume field offers %d to %d dB, not -60 to 12\n",
                     gainSpin->property("from").toInt(), gainSpin->property("to").toInt());
        return 1;
    }
    if (gainSpin->property("value").toInt() != -12) {
        std::fprintf(stderr, "dj-ui: the preview volume field shows %d dB where the engine plays at -12\n",
                     gainSpin->property("value").toInt());
        return 1;
    }

    // Showing a default is reading: a value the page never wrote must not appear in the file.
    for (const char *key : {"engine:osc.port", "engine:osc.address", "engine:osc.paths.low",
                            "engine:preview.gain_db"}) {
        if (settings.value(QString::fromLatin1(key)).isValid()) {
            std::fprintf(stderr, "dj-ui: showing the defaults wrote %s into the settings file\n", key);
            return 1;
        }
    }
    std::fprintf(stderr,
                 "dj-ui: unset keys show the engine's own defaults: OSC port 7700, address 127.0.0.1, low path "
                 "/audio/low, preview -12 dB; nothing written\n");
    return 0;
}

/// `--midi-clock-check`: with the feature enabled, the strip between the effect sections shows the
/// MIDI block; its two buttons switch the mode through the settings file, the engine reports the
/// new mode in the snapshot, and in sync mode the decks' MASTER button is locked (DJP-SYNC-006).
int runMidiClockCheck(QQmlApplicationEngine &engine, SettingsModel &settings, BridgeClient &bridge)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no window to read the MIDI clock block in\n");
        return 1;
    }
    auto *root = window->contentItem();
    settle(600);

    const auto status = [&bridge]() {
        return bridge.snapshot().value(QStringLiteral("midi_clock")).toMap();
    };
    const auto waitEnabled = [&]() {
        for (int attempt = 0; attempt < 40; ++attempt) {
            if (status().value(QStringLiteral("enabled")).toBool()) {
                return true;
            }
            settle(100);
        }
        return false;
    };
    const auto waitMode = [&](const QString &wanted) {
        for (int attempt = 0; attempt < 50; ++attempt) {
            if (status().value(QStringLiteral("mode")).toString() == wanted) {
                return true;
            }
            settle(100);
        }
        return false;
    };

    if (!waitEnabled()) {
        std::fprintf(stderr, "dj-ui: the snapshot carries no enabled MIDI clock status\n");
        return 1;
    }
    if (status().value(QStringLiteral("mode")).toString() != QStringLiteral("off")) {
        std::fprintf(stderr, "dj-ui: the MIDI clock check needs mode off to start, not \"%s\"\n",
                     qPrintable(status().value(QStringLiteral("mode")).toString()));
        return 1;
    }

    auto *bar = named(root, QStringLiteral("midiClockBar"));
    auto *master = named(root, QStringLiteral("midiClockMaster"));
    auto *sync = named(root, QStringLiteral("midiClockSync"));
    if (bar == nullptr || master == nullptr || sync == nullptr) {
        std::fprintf(stderr, "dj-ui: the MIDI clock block is not in the strip between the effect sections\n");
        return 1;
    }
    if (!bar->property("visible").toBool()) {
        std::fprintf(stderr, "dj-ui: the MIDI clock block is hidden while the feature is enabled\n");
        return 1;
    }
    if (master->property("lit").toBool() || sync->property("lit").toBool()) {
        std::fprintf(stderr, "dj-ui: a MIDI clock button is lit in mode off\n");
        return 1;
    }
    auto *midiState = named(root, QStringLiteral("midiClockState"));
    if (midiState == nullptr) {
        std::fprintf(stderr, "dj-ui: the MIDI clock block has no state line\n");
        return 1;
    }
    if (!bar->inherits("QQuickRectangle")) {
        std::fprintf(stderr, "dj-ui: the MIDI clock block is not drawn as a bordered rectangle\n");
        return 1;
    }
    const auto topIn = [](QQuickItem *item, QQuickItem *ancestor) {
        return item->mapToItem(ancestor, QPointF(0.0, 0.0)).y();
    };
    const auto centerIn = [](QQuickItem *item, QQuickItem *ancestor) {
        return item->mapToItem(ancestor, QPointF(0.0, 0.0)).y() + item->height() / 2.0;
    };
    auto *midiBadge = named(root, QStringLiteral("midiSyncButton"));
    if (midiBadge == nullptr) {
        std::fprintf(stderr, "dj-ui: the MIDI Sync block has no picture in its header\n");
        return 1;
    }
    if (!(topIn(midiBadge, bar) < topIn(master, bar) && topIn(master, bar) < topIn(midiState, bar))
        || std::abs(topIn(master, bar) - topIn(sync, bar)) > 1.0) {
        std::fprintf(stderr, "dj-ui: the MIDI clock block is not stacked picture / buttons / state\n");
        return 1;
    }
    QQuickItem *midiImage = nullptr;
    for (QObject *child : midiBadge->findChildren<QObject *>()) {
        if (child->inherits("QQuickImage")) {
            midiImage = qobject_cast<QQuickItem *>(child);
            break;
        }
    }
    if (midiImage == nullptr || midiImage->property("status").toInt() != 1) {
        std::fprintf(stderr, "dj-ui: the MIDI Sync picture (assets/midi_sync.svg) did not load\n");
        return 1;
    }
    const auto spanCenter = [](QQuickItem *first, QQuickItem *second, QQuickItem *ancestor) {
        const double left = first->mapToItem(ancestor, QPointF(0.0, 0.0)).x();
        const double right = second->mapToItem(ancestor, QPointF(0.0, 0.0)).x() + second->width();
        return (left + right) / 2.0;
    };
    if (std::abs(spanCenter(midiBadge, midiBadge, bar) - bar->width() / 2.0) > 1.5) {
        std::fprintf(stderr, "dj-ui: the MIDI Sync picture is not centred horizontally\n");
        return 1;
    }
    if (std::abs(spanCenter(master, sync, bar) - bar->width() / 2.0) > 1.5) {
        std::fprintf(stderr, "dj-ui: the MIDI clock buttons are not centred horizontally\n");
        return 1;
    }
    if (midiState->property("horizontalAlignment").toInt() != int(Qt::AlignHCenter)) {
        std::fprintf(stderr, "dj-ui: the MIDI clock state is not centred horizontally\n");
        return 1;
    }
    QObject *settingsWindowProbe = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindowProbe == nullptr
        || !QMetaObject::invokeMethod(bar, "settingsAsked")) {
        std::fprintf(stderr, "dj-ui: the MIDI Sync picture cannot ask for its settings section\n");
        return 1;
    }
    settle(200);
    if (!settingsWindowProbe->property("visible").toBool()
        || settingsWindowProbe->property("requestedSection").toString() != QStringLiteral("midi_clock")) {
        std::fprintf(stderr, "dj-ui: the MIDI Sync picture does not open Settings -> MIDI clock\n");
        return 1;
    }
    QMetaObject::invokeMethod(settingsWindowProbe, "close");
    settle(120);
    const auto linkSnapshot = bridge.snapshot().value(QStringLiteral("link")).toMap();
    if (linkSnapshot.value(QStringLiteral("enabled")).toBool()) {
        auto *linkBar = named(root, QStringLiteral("abletonLinkBar"));
        auto *linkTitle = named(root, QStringLiteral("abletonLinkTitle"));
        auto *linkButton = named(root, QStringLiteral("abletonLinkButton"));
        auto *linkMaster = named(root, QStringLiteral("abletonLinkMaster"));
        auto *linkSync = named(root, QStringLiteral("abletonLinkSync"));
        auto *linkState = named(root, QStringLiteral("abletonLinkState"));
        if (linkBar == nullptr || linkTitle == nullptr || linkButton == nullptr
            || linkMaster == nullptr || linkSync == nullptr || linkState == nullptr
            || linkTitle->property("text").toString() != QStringLiteral("Ableton")) {
            std::fprintf(stderr, "dj-ui: the Ableton Link block is missing its header or controls\n");
            return 1;
        }
        if (!linkBar->inherits("QQuickRectangle") || !linkBar->property("visible").toBool()) {
            std::fprintf(stderr, "dj-ui: the Ableton Link block is not drawn as a visible rectangle\n");
            return 1;
        }
        if (!(topIn(linkTitle, linkBar) < topIn(linkMaster, linkBar)
              && topIn(linkMaster, linkBar) < topIn(linkState, linkBar))
            || std::abs(topIn(linkMaster, linkBar) - topIn(linkSync, linkBar)) > 1.0
            || std::abs(centerIn(linkTitle, linkBar) - centerIn(linkButton, linkBar)) > 2.0) {
            std::fprintf(stderr, "dj-ui: the Ableton Link block is not stacked title / buttons / state\n");
            return 1;
        }
        if (std::abs(spanCenter(linkTitle, linkButton, linkBar) - linkBar->width() / 2.0) > 1.5) {
            std::fprintf(stderr, "dj-ui: the Ableton Link header is not centred horizontally\n");
            return 1;
        }
        if (std::abs(spanCenter(linkMaster, linkSync, linkBar) - linkBar->width() / 2.0) > 1.5) {
            std::fprintf(stderr, "dj-ui: the Ableton Link buttons are not centred horizontally\n");
            return 1;
        }
        if (linkState->property("horizontalAlignment").toInt() != int(Qt::AlignHCenter)) {
            std::fprintf(stderr, "dj-ui: the Ableton Link state is not centred horizontally\n");
            return 1;
        }
    }

    // SYNC: the app follows the incoming clock.
    if (!press(sync)) {
        std::fprintf(stderr, "dj-ui: the MIDI clock SYNC button did not answer\n");
        return 1;
    }
    if (!waitMode(QStringLiteral("slave"))) {
        std::fprintf(stderr, "dj-ui: pressing SYNC did not put the engine in slave mode (status \"%s\")\n",
                     qPrintable(status().value(QStringLiteral("mode")).toString()));
        return 1;
    }
    settle(150);
    if (!sync->property("lit").toBool() || master->property("lit").toBool()) {
        std::fprintf(stderr, "dj-ui: in slave mode SYNC must be lit and MASTER not\n");
        return 1;
    }
    auto *deck = named(root, QStringLiteral("deckPanel_A"));
    if (deck == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no deck panel to read the MASTER lock from\n");
        return 1;
    }
    if (!deck->property("externalClockLeads").toBool()) {
        std::fprintf(stderr, "dj-ui: the deck does not know that the MIDI clock leads\n");
        return 1;
    }
    auto *deckMaster = named(root, QStringLiteral("syncMaster_A"));
    if (deckMaster == nullptr) {
        std::fprintf(stderr, "dj-ui: the deck has no MASTER button\n");
        return 1;
    }
    if (deckMaster->property("enabled").toBool()) {
        std::fprintf(stderr, "dj-ui: the deck MASTER button is still available while SYNC leads\n");
        return 1;
    }

    // SYNC again: off, the block stays and the deck MASTER button is free again.
    if (!press(sync) || !waitMode(QStringLiteral("off"))) {
        std::fprintf(stderr, "dj-ui: pressing SYNC again did not switch the MIDI clock off\n");
        return 1;
    }
    settle(150);
    if (sync->property("lit").toBool() || deck->property("externalClockLeads").toBool()) {
        std::fprintf(stderr, "dj-ui: mode off still reads as slave in the window\n");
        return 1;
    }

    // MASTER: the app is the clock source; deck sync works as before.
    if (!press(master) || !waitMode(QStringLiteral("master"))) {
        std::fprintf(stderr, "dj-ui: pressing MASTER did not put the engine in master mode\n");
        return 1;
    }
    settle(150);
    if (!master->property("lit").toBool() || sync->property("lit").toBool()) {
        std::fprintf(stderr, "dj-ui: in master mode MASTER must be lit and SYNC not\n");
        return 1;
    }
    if (deck->property("externalClockLeads").toBool()) {
        std::fprintf(stderr, "dj-ui: the deck thinks the clock leads while the app is master\n");
        return 1;
    }

    // Leave the file as it was.
    if (!press(master) || !waitMode(QStringLiteral("off"))) {
        std::fprintf(stderr, "dj-ui: pressing MASTER again did not switch the MIDI clock off\n");
        return 1;
    }
    // The incoming-only switch is in the MIDI clock settings section and writes through the model.
    QObject *settingsWindow = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindow == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings window to check the clock-only switch in\n");
        return 1;
    }
    auto *settingsContent =
        qobject_cast<QQuickItem *>(settingsWindow->property("contentItem").value<QObject *>());
    if (settingsContent == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no content for the clock-only switch\n");
        return 1;
    }
    QQuickItem *gear = named(root, QStringLiteral("settingsButton"));
    if (gear == nullptr || !press(gear) || !settingsWindow->property("visible").toBool()) {
        std::fprintf(stderr, "dj-ui: the settings button did not open the window for the clock-only switch\n");
        return 1;
    }
    settle(120);
    QQuickItem *section = named(settingsContent, QStringLiteral("settingsSection_midi_clock"));
    if (section == nullptr || !press(section)) {
        std::fprintf(stderr, "dj-ui: the settings window has no MIDI clock section for the clock-only switch\n");
        return 1;
    }
    settle(120);
    QQuickItem *clockOnlyRow = named(settingsContent,
                                     QStringLiteral("settingRow_engine_midi_clock_input_clock_only"));
    if (clockOnlyRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the MIDI clock section has no clock-only switch\n");
        return 1;
    }
    QQuickItem *clockOnlySwitch = nullptr;
    for (QObject *child : clockOnlyRow->findChildren<QObject *>()) {
        if (child->inherits("QQuickSwitch")) {
            clockOnlySwitch = qobject_cast<QQuickItem *>(child);
            break;
        }
    }
    if (clockOnlySwitch == nullptr || clockOnlySwitch->property("checked").toBool()) {
        std::fprintf(stderr, "dj-ui: the clock-only switch is missing or starts on\n");
        return 1;
    }
    if (!settings.set(QStringLiteral("engine:midi_clock.input_clock_only"), true)
        || !settings.value(QStringLiteral("engine:midi_clock.input_clock_only")).toBool()) {
        std::fprintf(stderr, "dj-ui: the clock-only switch does not reach the settings file\n");
        return 1;
    }
    if (!settings.set(QStringLiteral("engine:midi_clock.input_clock_only"), false)
        || settings.value(QStringLiteral("engine:midi_clock.input_clock_only")).toBool()) {
        std::fprintf(stderr, "dj-ui: the clock-only switch does not return to off\n");
        return 1;
    }

    QQuickItem *linkSection = named(settingsContent, QStringLiteral("settingsSection_link"));
    if (linkSection == nullptr || !press(linkSection)) {
        std::fprintf(stderr, "dj-ui: the settings window has no Ableton Link section\n");
        return 1;
    }
    settle(120);
    QQuickItem *linkRow = named(settingsContent, QStringLiteral("settingRow_engine_link_enabled"));
    if (linkRow == nullptr || linkRow->property("label").toString() != QStringLiteral("Ableton Link")
        || !linkRow->property("showStateWord").toBool()) {
        std::fprintf(stderr, "dj-ui: the Ableton Link row is missing or has no Enabled/Disabled state word\n");
        return 1;
    }

    // Ableton Link SYNC is the other external leader (D15): while it leads, a deck has no MASTER
    // button, the same rule the MIDI clock path above holds to.
    const auto linkStatus = [&bridge]() {
        return bridge.snapshot().value(QStringLiteral("link")).toMap();
    };
    if (linkStatus().value(QStringLiteral("enabled")).toBool()) {
        const auto waitLinkMode = [&](const QString &wanted) {
            for (int attempt = 0; attempt < 50; ++attempt) {
                if (linkStatus().value(QStringLiteral("mode")).toString() == wanted) {
                    return true;
                }
                settle(100);
            }
            return false;
        };
        if (settingsWindow->property("visible").toBool()) {
            QMetaObject::invokeMethod(settingsWindow, "close");
            settle(120);
        }
        auto *linkSyncButton = named(root, QStringLiteral("abletonLinkSync"));
        if (linkSyncButton == nullptr || !press(linkSyncButton)
            || !waitLinkMode(QStringLiteral("sync"))) {
            std::fprintf(stderr, "dj-ui: Ableton Link SYNC did not put Link in sync mode (mode \"%s\")\n",
                         qPrintable(linkStatus().value(QStringLiteral("mode")).toString()));
            return 1;
        }
        settle(150);
        if (!deck->property("externalClockLeads").toBool()) {
            std::fprintf(stderr, "dj-ui: the deck does not know that Ableton Link sync leads\n");
            return 1;
        }
        if (deckMaster->property("enabled").toBool()) {
            std::fprintf(stderr,
                         "dj-ui: the deck MASTER button is still available while Ableton Link SYNC leads\n");
            return 1;
        }
        if (!press(linkSyncButton) || !waitLinkMode(QStringLiteral("off"))) {
            std::fprintf(stderr, "dj-ui: pressing Ableton Link SYNC again did not switch Link off\n");
            return 1;
        }
        settle(150);
        if (deck->property("externalClockLeads").toBool()) {
            std::fprintf(stderr, "dj-ui: the deck still reads Link sync leading after Link was switched off\n");
            return 1;
        }
    }

    std::fprintf(stderr,
                 "dj-ui: MIDI clock block between the effect sections: shows when enabled, SYNC leads and "
                 "locks deck MASTER, MASTER sends and leaves deck sync alone; input-only clock switch round-trips; "
                 "Ableton Link SYNC also locks deck MASTER, and its settings label and state word are present; "
                 "both sync blocks are titled, bordered and stacked title / buttons / state\n");
    return 0;
}

/// `--ai-section-check`: the Model button lives in Settings → AI, opens the same window, and is gone from the top
/// bar.
///
/// Owner's request (02.12): «кнопку Model перенесем в новую секцию AI в Settings, оставив её функционал таким
/// как он был». The check presses the section, the button and reads the dialog's title: a move, not a rewrite.
int runAiSectionCheck(QQmlApplicationEngine &engine)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no window to put settings in\n");
        return 1;
    }
    auto *root = window->contentItem();
    QObject *settingsWindow = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindow == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings window in the shell\n");
        return 1;
    }
    auto *content = qobject_cast<QQuickItem *>(settingsWindow->property("contentItem").value<QObject *>());
    if (content == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no content\n");
        return 1;
    }
    QQuickItem *gear = named(root, QStringLiteral("settingsButton"));
    if (gear == nullptr || !press(gear) || !settingsWindow->property("visible").toBool()) {
        std::fprintf(stderr, "dj-ui: the settings button did not open the window\n");
        return 1;
    }
    settle(120);

    QQuickItem *section = named(content, QStringLiteral("settingsSection_ai"));
    if (section == nullptr || !press(section)) {
        std::fprintf(stderr, "dj-ui: the settings window has no AI section to open\n");
        return 1;
    }
    settle(120);

    // The top bar has it no more: the button is not a transport control.
    // "In the top bar" is a question of where the button stands, not of what the search finds: the settings
    // window's items are part of the same tree, so the answer is the chain of parents above the button. It
    // must run through the settings page's AI section and through nothing else.
    QQuickItem *inBar = named(root, QStringLiteral("modelButton"));
    if (inBar != nullptr) {
        bool inSection = false;
        bool inSettings = false;
        for (QQuickItem *item = inBar; item != nullptr; item = item->parentItem()) {
            const QString name = item->objectName();
            if (name == QStringLiteral("aiModelBlock")) {
                inSection = true;
            }
            if (name == QStringLiteral("settingsContent")) {
                inSettings = true;
            }
        }
        if (!inSection || !inSettings) {
            std::fprintf(stderr, "dj-ui: the model button stands outside Settings → AI\n");
            return 1;
        }
    }
    QQuickItem *button = named(content, QStringLiteral("modelButton"));
    if (button == nullptr) {
        std::fprintf(stderr, "dj-ui: the AI section has no model button\n");
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the AI section holds the model button: %s\n",
                 qPrintable(button->property("text").toString()));

    // The panel is a popup, and a popup is not a child of the item that declared it: the block says whether
    // its window is open, and that is what the press has to change.
    QQuickItem *block = named(content, QStringLiteral("aiModelBlock"));
    if (block == nullptr) {
        std::fprintf(stderr, "dj-ui: the AI section has no model block\n");
        return 1;
    }
    if (block->property("panelOpen").toBool()) {
        std::fprintf(stderr, "dj-ui: the model window was open before the press\n");
        return 1;
    }
    if (!press(button)) {
        std::fprintf(stderr, "dj-ui: the model button does not answer\n");
        return 1;
    }
    settle(250);
    if (!block->property("panelOpen").toBool()) {
        std::fprintf(stderr, "dj-ui: the button did not open the model window\n");
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the button opens the model window, as it did in the top bar\n");
    QMetaObject::invokeMethod(block, "closePanel");
    settle(120);
    if (block->property("panelOpen").toBool()) {
        std::fprintf(stderr, "dj-ui: the model window does not close\n");
        return 1;
    }
    return 0;
}

/// `--mcp-section-check`: the MCP section exists, opens, and its controls answer.
///
/// The window is the one writer of the file, so the check verifies the surface the DJ sees: the mode,
/// the bind and port, the token controls, the origin control and the five groups — and that a switch
/// never disagrees with what the file holds. It writes nothing.
int runMcpSectionCheck(QQmlApplicationEngine &engine)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no window to put settings in\n");
        return 1;
    }
    auto *root = window->contentItem();
    QObject *settingsWindow = window->findChild<QObject *>(QStringLiteral("settingsWindow"));
    if (settingsWindow == nullptr) {
        std::fprintf(stderr, "dj-ui: there is no settings window in the shell\n");
        return 1;
    }
    auto *content = qobject_cast<QQuickItem *>(settingsWindow->property("contentItem").value<QObject *>());
    if (content == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings window has no content\n");
        return 1;
    }
    auto *gear = named(root, QStringLiteral("settingsButton"));
    if (gear == nullptr || !press(gear)) {
        std::fprintf(stderr, "dj-ui: the settings button did not open the window\n");
        return 1;
    }
    settle(120);

    QQuickItem *section = named(content, QStringLiteral("settingsSection_mcp"));
    if (section == nullptr || !press(section)) {
        std::fprintf(stderr, "dj-ui: the settings window has no MCP section to open\n");
        return 1;
    }
    settle(250);

    const QVariantList sectionModel = settingsWindow->property("sections").toList();
    int wanted = -1;
    for (int i = 0; i < sectionModel.size(); ++i) {
        if (sectionModel.at(i).toMap().value(QStringLiteral("key")).toString() == QStringLiteral("mcp")) {
            wanted = i;
            break;
        }
    }
    QQuickItem *pages = named(content, QStringLiteral("settingsPages"));
    if (wanted < 0 || pages == nullptr) {
        std::fprintf(stderr, "dj-ui: the window has no MCP page to open\n");
        return 1;
    }
    if (pages->property("currentIndex").toInt() != wanted) {
        std::fprintf(stderr, "dj-ui: the MCP section opened page %d instead of page %d\n",
                     pages->property("currentIndex").toInt(), wanted);
        return 1;
    }

    const QStringList controlNames = {
        QStringLiteral("mcpMode"),
        QStringLiteral("mcpBind"),
        QStringLiteral("mcpPort"),
        QStringLiteral("mcpTls"),
        QStringLiteral("mcpTlsCertPath"),
        QStringLiteral("mcpTlsKeyPath"),
        QStringLiteral("mcpRequireToken"),
        QStringLiteral("mcpTokenCopy"),
        QStringLiteral("mcpTokenRegenerate"),
        QStringLiteral("mcpCheckOrigin"),
        QStringLiteral("mcpAllowedOrigins"),
        QStringLiteral("mcpGroup_import"),
        QStringLiteral("mcpGroup_analysis"),
        QStringLiteral("mcpGroup_playlists"),
        QStringLiteral("mcpGroup_deck_metadata"),
        QStringLiteral("mcpGroup_models"),
    };
    for (const QString &name : controlNames) {
        if (named(content, name) == nullptr) {
            std::fprintf(stderr, "dj-ui: the MCP section has no %s\n", qPrintable(name));
            return 1;
        }
    }

    // A group switch is a view of the file: it answers what the file says, never what a stale binding
    // remembered. The file is the record, so the check reads the settings model, not the switch.
    auto *model = engine.singletonInstance<QObject *>(QAnyStringView("DjPlatform.Ui"),
                                                      QAnyStringView("Settings"));
    if (model == nullptr) {
        std::fprintf(stderr, "dj-ui: the settings model is not reachable from the check\n");
        return 1;
    }
    const QStringList groupKeys = {
        QStringLiteral("import"), QStringLiteral("analysis"), QStringLiteral("playlists"),
        QStringLiteral("deck_metadata"), QStringLiteral("models"),
    };
    for (const QString &key : groupKeys) {
        QQuickItem *group = named(content, QStringLiteral("mcpGroup_") + key);
        if (group == nullptr) {
            std::fprintf(stderr, "dj-ui: the MCP section has no %s switch\n", qPrintable(key));
            return 1;
        }
        const QString path = QStringLiteral("engine:mcp.destructive.") + key;
        QVariant stored;
        if (!QMetaObject::invokeMethod(model, "value", Q_RETURN_ARG(QVariant, stored), Q_ARG(QString, path))) {
            std::fprintf(stderr, "dj-ui: the model refused to answer %s\n", qPrintable(path));
            return 1;
        }
        const bool storedBool = stored.toBool();
        const bool shown = group->property("checked").toBool();
        if (shown != storedBool) {
            std::fprintf(stderr, "dj-ui: the %s switch shows %s but the file says %s\n",
                         qPrintable(key), shown ? "on" : "off", storedBool ? "on" : "off");
            return 1;
        }
    }
    // The TLS switch is a view of the file too: it answers what the file says.
    {
        QQuickItem *tls = named(content, QStringLiteral("mcpTls"));
        if (tls == nullptr) {
            std::fprintf(stderr, "dj-ui: the MCP section has no TLS switch\n");
            return 1;
        }
        QVariant storedTls;
        if (!QMetaObject::invokeMethod(model, "value", Q_RETURN_ARG(QVariant, storedTls),
                                       Q_ARG(QString, QStringLiteral("engine:mcp.tls")))) {
            std::fprintf(stderr, "dj-ui: the model refused to answer engine:mcp.tls\n");
            return 1;
        }
        const bool shown = tls->property("checked").toBool();
        const bool stored = storedTls.toBool();
        if (shown != stored) {
            std::fprintf(stderr, "dj-ui: the TLS switch shows %s but the file says %s\n",
                         shown ? "on" : "off", stored ? "on" : "off");
            return 1;
        }
    }
    std::fprintf(stderr, "dj-ui: the MCP section holds mode, bind, port, TLS controls, token controls, origins and all five groups, "
                         "every switch in step with the file\n");

    if (!press(named(content, QStringLiteral("settingsClose")))) {
        std::fprintf(stderr, "dj-ui: the settings window did not close\n");
        return 1;
    }
    return 0;
}

} // namespace checks
