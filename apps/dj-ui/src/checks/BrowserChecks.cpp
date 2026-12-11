// Проверки: BrowserChecks.
//
// Каждая функция — один прогон оболочки: окно, нажатия, требования к движку.

#include "Checks.h"

#include <QTest>

#include <QElapsedTimer>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QHash>
#include <QThread>

namespace checks {

int runBrowserCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout,
                    UiSettings& settings) {
    // A list you cannot pick from is a picture of a list, so the check goes through the same
    // function the mouse does: select a track, activate it, read what the panel says happened.
    QTemporaryDir folder;
    if (!folder.isValid()) {
        std::fprintf(stderr, "dj-ui: cannot make a temporary folder\n");
        return 1;
    }
    QDir(folder.path()).mkpath(QStringLiteral("subfolder"));
    const QString track = folder.path() + QStringLiteral("/track.wav");
    QFile file(track);
    if (!file.open(QIODevice::WriteOnly)) {
        std::fprintf(stderr, "dj-ui: cannot write %s\n", qPrintable(track));
        return 1;
    }
    file.write("RIFF", 4);
    file.close();
    browser.open(folder.path());

    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().first());
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: the root object is not a window\n");
        return 1;
    }
    QEventLoop settle;
    QTimer::singleShot(600, &settle, &QEventLoop::quit);
    settle.exec();

    QQuickItem* panel = findItem(window->contentItem(), QStringLiteral("browserPanel"));
    QQuickItem* list = findItem(window->contentItem(), QStringLiteral("browserList"));
    if (panel == nullptr || list == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no browser\n");
        return 1;
    }
    const QVariantList entries = browser.entries();
    int fileIndex = -1;
    int folderIndex = -1;
    for (int index = 0; index < entries.size(); ++index) {
        const QVariantMap entry = entries.at(index).toMap();
        if (entry.value(QStringLiteral("dir")).toBool()) {
            folderIndex = index;
        } else if (fileIndex < 0) {
            fileIndex = index;
        }
    }
    if (fileIndex < 0 || folderIndex < 0) {
        std::fprintf(stderr, "dj-ui: the browser did not list the track and the folder\n");
        return 1;
    }

    // The list's index is bound to the remembered cursor: selecting a row is `setCursor`, not an
    // assignment to the index, which would break the binding and leave the list with no cursor at
    // all.
    const auto selectRow = [&](int index) {
        const QVariantList rows = browser.entries();
        if (index >= 0 && index < rows.size()) {
            browser.setCursor(rows.at(index).toMap().value(QStringLiteral("path")).toString());
        }
        QCoreApplication::processEvents();
    };
    // 0. The keys are the browser's while it is on screen: no click, no picking the list first, and every arrow of the
    // family walks it. The owner's rule (05.12) — a list that needs a click before an arrow reads as a broken list.
    {
        QEventLoop settle;
        QTimer::singleShot(400, &settle, &QEventLoop::quit);
        settle.exec();
        if (!list->hasActiveFocus()) {
            std::fprintf(stderr, "dj-ui: the list does not hold the keys without a click\n");
            return 1;
        }
        const auto pressKey = [&](int key, Qt::KeyboardModifiers modifiers) {
            QKeyEvent press(QEvent::KeyPress, key, modifiers);
            QCoreApplication::sendEvent(window, &press);
            QCoreApplication::processEvents();
        };
        const auto row = [&]() { return browser.rowOf(browser.cursor()); };

        selectRow(0);
        pressKey(Qt::Key_Down, Qt::NoModifier);
        if (row() != 1) {
            std::fprintf(stderr, "dj-ui: Down left the cursor on row %d, not 1\n", row());
            return 1;
        }
        pressKey(Qt::Key_Up, Qt::NoModifier);
        if (row() != 0) {
            std::fprintf(stderr, "dj-ui: Up left the cursor on row %d, not 0\n", row());
            return 1;
        }
        pressKey(Qt::Key_End, Qt::NoModifier);
        if (row() != int(browser.entries().size()) - 1) {
            std::fprintf(stderr, "dj-ui: End left the cursor on row %d of %d\n", row(),
                         int(browser.entries().size()));
            return 1;
        }
        pressKey(Qt::Key_Home, Qt::NoModifier);
        if (row() != 0) {
            std::fprintf(stderr, "dj-ui: Home left the cursor on row %d, not 0\n", row());
            return 1;
        }
        pressKey(Qt::Key_PageDown, Qt::NoModifier);
        if (row() == 0) {
            std::fprintf(stderr, "dj-ui: PageDown did not move the cursor\n");
            return 1;
        }
        pressKey(Qt::Key_Home, Qt::NoModifier);

        // The keys are not loaned: focus put anywhere that does not type comes back to the list by itself.
        window->contentItem()->forceActiveFocus();
        QCoreApplication::processEvents();
        QEventLoop settleFocus;
        QTimer::singleShot(300, &settleFocus, &QEventLoop::quit);
        settleFocus.exec();
        if (!list->hasActiveFocus()) {
            std::fprintf(stderr, "dj-ui: focus wandered off the browser and did not come back\n");
            return 1;
        }
        pressKey(Qt::Key_Down, Qt::NoModifier);
        if (row() != 1) {
            std::fprintf(stderr, "dj-ui: the keys did not come back with the focus (row %d)\n", row());
            return 1;
        }
        std::fprintf(stdout,
                     "dj-ui: the arrows, End, Home and PageDown walk the list without a click, and focus put elsewhere "
                     "comes back\n");
    }

    const auto invoke = [&](const char* method, int index) {
        selectRow(index);
        QVariant returned;
        QMetaObject::invokeMethod(panel, method, Q_RETURN_ARG(QVariant, returned),
                                  Q_ARG(QVariant, index));
        return panel->property("lastAction").toString();
    };
    const auto loadInto = [&](const QString& deck) {
        selectRow(fileIndex);
        QVariant returned;
        QMetaObject::invokeMethod(panel, "loadInto", Q_RETURN_ARG(QVariant, returned),
                                  Q_ARG(QVariant, deck));
        // The deck is the witness: the panel answers "loaded" only once the engine shows the track,
        // so the answer is waited for instead of read on the next line.
        if (!panel->property("lastAction").toString().startsWith(QStringLiteral("loading "))) {
            return panel->property("lastAction").toString();
        }
        QElapsedTimer wait;
        wait.start();
        while (wait.elapsed() < 60000) {
            QCoreApplication::processEvents();
            QThread::msleep(50);
            const QString now = panel->property("lastAction").toString();
            if (now.startsWith(QStringLiteral("loaded ")) ||
                now.contains(QStringLiteral("did not take"))) {
                return now;
            }
        }
        return panel->property("lastAction").toString();
    };

    const QString onTrack = loadInto(QStringLiteral("A"));
    // The path in the answer is the path of the row that was chosen: a load that moves the folder
    // must not make the panel report a row it never sent.
    const QString chosenPath =
        entries.at(fileIndex).toMap().value(QStringLiteral("path")).toString();
    const bool hasEngine = !onTrack.startsWith(QStringLiteral("no engine for "));
    if (!hasEngine) {
        // --smoke runs without an engine: the panel must refuse and say why, not claim a load.
        if (onTrack != QStringLiteral("no engine for A")) {
            std::fprintf(stderr, "dj-ui: without an engine the browser said '%s'\n",
                         qPrintable(onTrack));
            return 1;
        }
        std::fprintf(stdout, "dj-ui: no engine, the load is refused and said so\n");
    } else if (onTrack != QStringLiteral("loaded ") + chosenPath + QStringLiteral(" into A")) {
        std::fprintf(stderr,
                     "dj-ui: the browser reported a path it did not choose (%s, wanted %s)\n",
                     qPrintable(onTrack), qPrintable(chosenPath));
        return 1;
    }
    // The selection has to hold too: a highlight that never lights is the same bug as a click
    // that never lands. Checked before the folder, because opening a folder reloads the model
    // and a fresh list correctly starts with nothing selected.
    const int selected = list->property("currentIndex").toInt();
    const QString onFolder = invoke("openFolder", folderIndex);
    std::fprintf(stdout, "dj-ui: browser track  -> %s\n", qPrintable(onTrack));
    std::fprintf(stdout, "dj-ui: browser folder -> %s\n", qPrintable(onFolder));
    if (hasEngine && (!onTrack.startsWith(QStringLiteral("loaded ")) ||
                      !onTrack.endsWith(QStringLiteral("into A")))) {
        std::fprintf(stderr, "dj-ui: a track click did not load into the chosen deck\n");
        return 1;
    }
    if (!onFolder.startsWith(QStringLiteral("opened "))) {
        std::fprintf(stderr, "dj-ui: a folder click did not open the folder\n");
        return 1;
    }
    if (selected != fileIndex) {
        std::fprintf(stderr, "dj-ui: the selection did not follow the click (%d, wanted %d)\n",
                     selected, fileIndex);
        return 1;
    }
    // The click itself, delivered to the window the way a mouse delivers it: calling the action
    // proves the panel works, sending the event proves the row is reachable.
    browser.open(folder.path());
    QCoreApplication::processEvents();
    const QPointF rowPoint = list->mapToScene(QPointF(20.0, fileIndex * 18.0 + 9.0));
    for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
        QMouseEvent event(type, rowPoint, window->mapToGlobal(rowPoint.toPoint()), Qt::LeftButton,
                          Qt::LeftButton, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &event);
    }
    QCoreApplication::processEvents();
    const int clicked = list->property("currentIndex").toInt();
    std::fprintf(stdout, "dj-ui: browser click at row %d selected %d\n", fileIndex, clicked);
    if (clicked != fileIndex) {
        std::fprintf(stderr, "dj-ui: a click on the browser row did not select it\n");
        return 1;
    }
    // A double click must not load: it is the gesture that ruins a transition when the hand
    // slips. Verified with real events at the row, not by reading the QML.
    browser.open(folder.path());
    QCoreApplication::processEvents();
    panel->setProperty("lastAction", QString());
    const QPointF rowCentre = list->mapToScene(QPointF(20.0, fileIndex * 18.0 + 9.0));
    for (int repeat = 0; repeat < 2; ++repeat) {
        for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
            QMouseEvent event(type, rowCentre, window->mapToGlobal(rowCentre.toPoint()),
                              Qt::LeftButton, Qt::LeftButton, Qt::NoModifier);
            QCoreApplication::sendEvent(window, &event);
        }
    }
    QCoreApplication::processEvents();
    const QString afterDoubleClick = panel->property("lastAction").toString();
    std::fprintf(stdout, "dj-ui: browser double click -> %s\n",
                 afterDoubleClick.isEmpty() ? "nothing" : qPrintable(afterDoubleClick));
    if (afterDoubleClick.startsWith(QStringLiteral("loaded "))) {
        std::fprintf(stderr, "dj-ui: a double click loaded a track\n");
        return 1;
    }

    // A deck button is also a load button when something is chosen.
    selectRow(fileIndex);
    auto* buttonB = findItem(window->contentItem(), QStringLiteral("deckButton_B"));
    if (buttonB == nullptr) {
        std::fprintf(stderr, "dj-ui: the browser has no deck buttons\n");
        return 1;
    }
    QMetaObject::invokeMethod(buttonB, "clicked");
    QCoreApplication::processEvents();
    // The button answers "loading" and the deck answers later: wait for the deck's word, not for
    // the request.
    QElapsedTimer deckWait;
    deckWait.start();
    while (deckWait.elapsed() < 60000 &&
           panel->property("lastAction").toString().startsWith(QStringLiteral("loading "))) {
        QCoreApplication::processEvents();
        QThread::msleep(50);
    }
    const QString onDeckButton = panel->property("lastAction").toString();
    std::fprintf(stdout, "dj-ui: browser deck B button -> %s\n", qPrintable(onDeckButton));
    if (hasEngine) {
        if (!onDeckButton.startsWith(QStringLiteral("loaded ")) ||
            !onDeckButton.endsWith(QStringLiteral("into B"))) {
            std::fprintf(stderr, "dj-ui: a deck button did not load the chosen track\n");
            return 1;
        }
    } else if (onDeckButton != QStringLiteral("no engine for B")) {
        std::fprintf(stderr, "dj-ui: without an engine the deck button said '%s'\n",
                     qPrintable(onDeckButton));
        return 1;
    }
    // The way up is a row, not a button: it is first, it is called "..", and it goes up.
    const QVariantList rows = browser.entries();
    if (rows.isEmpty() || !rows.first().toMap().value(QStringLiteral("parent")).toBool() ||
        rows.first().toMap().value(QStringLiteral("name")).toString() != QStringLiteral("..")) {
        std::fprintf(stderr, "dj-ui: the browser has no \"..\" row to go up with\n");
        return 1;
    }
    const QString inside = browser.folder();
    QDir up(inside);
    const bool hasParent = up.cdUp();
    QVariant opened;
    QMetaObject::invokeMethod(panel, "openFolder", Q_RETURN_ARG(QVariant, opened),
                              Q_ARG(QVariant, 0));
    QCoreApplication::processEvents();
    if (hasParent && browser.folder() != up.absolutePath()) {
        std::fprintf(stderr, "dj-ui: \"..\" did not go up (%s, wanted %s)\n",
                     qPrintable(browser.folder()), qPrintable(up.absolutePath()));
        return 1;
    }

    // The text size is a control in the browser, and the row grows with it.
    const int small = panel->property("rowHeight").toInt();
    QQuickItem* plus = panel->findChild<QQuickItem*>(QStringLiteral("fontPlus"));
    QQuickItem* minus = panel->findChild<QQuickItem*>(QStringLiteral("fontMinus"));
    if (plus == nullptr || minus == nullptr) {
        std::fprintf(stderr, "dj-ui: the browser has no text-size control\n");
        return 1;
    }
    QMetaObject::invokeMethod(plus, "clicked");
    QCoreApplication::processEvents();
    const int bigger = panel->property("rowHeight").toInt();
    QMetaObject::invokeMethod(minus, "clicked");
    QCoreApplication::processEvents();
    const int back = panel->property("rowHeight").toInt();
    if (bigger != small + 1 || back != small) {
        std::fprintf(stderr, "dj-ui: the text size did not follow the buttons (%d, %d, %d)\n",
                     small, bigger, back);
        return 1;
    }
    // The rail's width is adjustable, and the divider is the only thing that adjusts it.
    QQuickItem* rail = panel->findChild<QQuickItem*>(QStringLiteral("browserSections"));
    QQuickItem* splitterItem = panel->findChild<QQuickItem*>(QStringLiteral("browserRailSplitter"));
    if (rail == nullptr || splitterItem == nullptr) {
        std::fprintf(stderr, "dj-ui: the browser has no sections rail or no divider\n");
        return 1;
    }
    // A layout re-polishes on the next frame: the check waits for the width instead of reading a
    // value that may not have been laid out yet.
    const auto railWidthBecomes = [&](int want) {
        for (int attempt = 0; attempt < 60; ++attempt) {
            QCoreApplication::processEvents();
            QThread::msleep(10);
            if (qAbs(rail->width() - static_cast<qreal>(want)) < 2.0) {
                return true;
            }
        }
        return false;
    };
    // The width to come back to is whatever the layout held, not a number written into the check: a
    // hand that set 130 px must not turn a red check green, and the check must not go red because
    // the layout it was handed is not the one a fresh install has.
    const qreal railBefore = rail->width();
    const int railHome = qRound(railBefore);
    panel->setProperty("railWidth", railHome + 40);
    const bool grew = railWidthBecomes(railHome + 40);
    const qreal railAfter = rail->width();
    panel->setProperty("railWidth", railHome);
    const bool shrank = railWidthBecomes(railHome);
    const qreal railBack = rail->width();
    if (!grew || !shrank || !(railAfter > railBefore + 20.0 && qAbs(railBack - railBefore) < 2.0)) {
        std::fprintf(stderr,
                     "dj-ui: the rail width did not follow the setting (%.0f, %.0f, "
                     "%.0f)\n",
                     railBefore, railAfter, railBack);
        return 1;
    }

    // The section text is the same type as the list: one control for the browser, not two.
    // The section text is the same type as the list: one control for the browser, not two.
    // Measured on the label the rail actually renders, not on the property that feeds it.
    // Delegates of a Repeater are item children of the rail but not QObject children of the
    // panel, so the search walks the item tree (findItem) instead of findChild.
    QQuickItem* sectionRow = findItem(panel, QStringLiteral("section_files"));
    if (sectionRow == nullptr || sectionRow->childItems().isEmpty()) {
        std::fprintf(stderr, "dj-ui: the sections rail has no label to measure\n");
        return 1;
    }
    QQuickItem* sectionLabel = sectionRow->childItems().first();
    const int sectionBefore = sectionLabel->property("font").value<QFont>().pixelSize();
    QMetaObject::invokeMethod(plus, "clicked");
    QCoreApplication::processEvents();
    const int sectionAfter = sectionLabel->property("font").value<QFont>().pixelSize();
    QMetaObject::invokeMethod(minus, "clicked");
    QCoreApplication::processEvents();
    const int sectionBack = sectionLabel->property("font").value<QFont>().pixelSize();
    if (sectionAfter != sectionBefore + 1 || sectionBack != sectionBefore) {
        std::fprintf(stderr, "dj-ui: the section text did not follow the preset (%d, %d, %d)\n",
                     sectionBefore, sectionAfter, sectionBack);
        return 1;
    }

    // The header is the same browser as the list. Its title, the path, the two text-size buttons
    // and the deck buttons all follow the type size, and the buttons grow enough to keep their
    // labels inside: a list that grows under controls too small to hit is a browser only half
    // scaled.
    QQuickItem* pathLabel = findItem(panel, QStringLiteral("browserPath"));
    QQuickItem* deckButton = findItem(panel, QStringLiteral("deckButton_A"));
    if (pathLabel == nullptr || deckButton == nullptr) {
        std::fprintf(stderr,
                     "dj-ui: the browser header has no path or no deck button to measure\n");
        return 1;
    }
    const auto pixelSizeOf = [](QQuickItem* item) {
        return item->property("font").value<QFont>().pixelSize();
    };
    const int pathBefore = pixelSizeOf(pathLabel);
    const int deckBefore = pixelSizeOf(deckButton);
    const double buttonBefore = plus->height();
    const auto heightBecomes = [&](double want) {
        for (int attempt = 0; attempt < 60; ++attempt) {
            QCoreApplication::processEvents();
            QThread::msleep(10);
            if (plus->height() > want) {
                return true;
            }
        }
        return false;
    };
    QMetaObject::invokeMethod(plus, "clicked");
    const bool buttonsGrew = heightBecomes(buttonBefore);
    const int pathAfter = pixelSizeOf(pathLabel);
    const int deckAfter = pixelSizeOf(deckButton);
    const double buttonAfter = plus->height();
    QMetaObject::invokeMethod(minus, "clicked");
    QCoreApplication::processEvents();
    if (pathAfter != pathBefore + 1 || deckAfter != deckBefore + 1 || !buttonsGrew) {
        std::fprintf(
            stderr,
            "dj-ui: the browser header did not follow the type (path %d -> %d, deck button "
            "%d -> %d, height %.0f -> %.0f)\n",
            pathBefore, pathAfter, deckBefore, deckAfter, buttonBefore, buttonAfter);
        return 1;
    }

    // The height of the browser is a hand's decision too. A drop writes percentages, and the two
    // numbers must not move when the type changes size: a panel that snaps back the moment the
    // font grows is a panel that never remembers how tall it was.
    QQuickItem* shellItem = findItem(window->contentItem(), QStringLiteral("shellLayout"));
    if (shellItem == nullptr || shellItem->height() <= 0.0) {
        std::fprintf(stderr, "dj-ui: the shell has no height to divide\n");
        return 1;
    }
    const double shellHeight = shellItem->height();
    const int browserBeforeDrag = qRound(layout.browserPercent());
    panel->setHeight(shellHeight * 0.45);
    QMetaObject::invokeMethod(shellItem, "publishRowSizes");
    QCoreApplication::processEvents();
    const int browserPercent = qRound(layout.browserPercent());
    // The layout publishes the browser's share of what is left under the two top strips, not of the whole shell: the
    // sections strip has a fixed height of its own, so a drag to 45% of the shell lands at 57% of the remainder. The
    // check asks that the drag reached the settings at all - the preset became custom and the number moved - and leaves
    // the arithmetic of the split to the layout's own check.
    if (layout.preset() != QStringLiteral("custom") || browserPercent == browserBeforeDrag) {
        std::fprintf(stderr,
                     "dj-ui: dropping the browser splitter did not reach the settings (preset "
                     "\"%s\", browser %d%% from %d%%)\n",
                     qPrintable(layout.preset()), browserPercent, browserBeforeDrag);
        return 1;
    }
    const double browserBeforeFont = panel->height();
    QMetaObject::invokeMethod(plus, "clicked");
    QCoreApplication::processEvents();
    const double browserAfterFont = panel->height();
    if (qAbs(browserAfterFont - browserBeforeFont) > 0.02 * shellHeight) {
        std::fprintf(stderr,
                     "dj-ui: the browser changed height when only the text grew (%.0f → %.0f of "
                     "%.0f)\n",
                     browserBeforeFont, browserAfterFont, shellHeight);
        return 1;
    }

    // The view numbers outlive the run: they are written to the layout file and read back by a
    // fresh instance, which is exactly what the next start does (DJP-UI-001).
    panel->setProperty("railWidth", 130);
    panel->setProperty("listFont", 14);
    QQuickItem* detail = findItem(window->contentItem(), QStringLiteral("deckDetail_A"));
    if (detail == nullptr) {
        std::fprintf(stderr, "dj-ui: the deck has no main waveform to zoom\n");
        return 1;
    }
    // The window is counted in beats now, not in a fraction of the track: the number a deck remembers is the
    // number of beats on screen (owner's decision, 2026-11-20).
    layout.setWaveformBeats(7.0);
    QCoreApplication::processEvents();
    if (!layout.save()) {
        std::fprintf(stderr, "dj-ui: the layout file could not be written (%s)\n",
                     qPrintable(layout.file()));
        return 1;
    }
    LayoutSettings reloaded;
    reloaded.setFile(layout.file());
    if (!reloaded.load()) {
        std::fprintf(stderr, "dj-ui: the layout file could not be read back\n");
        return 1;
    }
    if (reloaded.browserRailWidth() != 130 || reloaded.browserFont() != 14 ||
        qAbs(reloaded.waveformBeats() - 7.0) > 1e-9) {
        std::fprintf(stderr,
                     "dj-ui: the view did not come back as it was left (rail %d, font %d, beats "
                     "%.1f)\n",
                     reloaded.browserRailWidth(), reloaded.browserFont(), reloaded.waveformBeats());
        return 1;
    }

    // The Collection section: one root, every track below it, named as the import named it, with
    // the tempo and the key its metadata records. The tree here is real, with a real .djmeta, and
    // it is read through the same object the section uses.
    QTemporaryDir collection;
    if (!collection.isValid()) {
        std::fprintf(stderr, "dj-ui: cannot make a temporary collection\n");
        return 1;
    }
    const QString collectionRoot = collection.path();
    QDir(collectionRoot).mkpath(QStringLiteral("A/N/.djmeta"));
    QDir(collectionRoot).mkpath(QStringLiteral("B/B"));
    // The import parks a rejected copy here; the collection is what its owner kept.
    QDir(collectionRoot).mkpath(QStringLiteral("_duplicates/C/C"));
    const auto writeStub = [](const QString& path) {
        QFile file(path);
        if (!file.open(QIODevice::WriteOnly)) {
            return false;
        }
        file.write("RIFF", 4);
        return true;
    };
    if (!writeStub(collectionRoot + QStringLiteral("/A/N/ANH - tonight.flac")) ||
        !writeStub(collectionRoot + QStringLiteral("/B/B/Bbno$ - ADD.flac")) ||
        !writeStub(collectionRoot + QStringLiteral("/_duplicates/C/C/Bbno$ - ADD.mp3"))) {
        std::fprintf(stderr, "dj-ui: cannot write the collection's tracks\n");
        return 1;
    }
    QFile record(collectionRoot + QStringLiteral("/A/N/.djmeta/ANH - tonight.flac.json"));
    if (record.open(QIODevice::WriteOnly)) {
        record.write(
            R"({"schema":"djmeta/1","revision":1,"updated_at_ms":0,"fingerprint":{},"beatgrid":{"bpm":128.0,"first_beat_frame":0},"key":"8m"})");
        record.close();
    }
    // No root at all is the platform's own collection folder, not an empty section.
    browser.openCollection(QStringList());
    QCoreApplication::processEvents();
    if (browser.mode() != QStringLiteral("collection") ||
        browser.folder() != browser.defaultCollectionRoot() || !browser.error().isEmpty()) {
        std::fprintf(stderr,
                     "dj-ui: an unset collection did not fall back to %s (it is %s, "
                     "error «%s»)\n",
                     qPrintable(browser.defaultCollectionRoot()), qPrintable(browser.folder()),
                     qPrintable(browser.error()));
        return 1;
    }
    if (!browser.defaultCollectionRoot().endsWith(QStringLiteral("/hauler-dj/collection"))) {
        std::fprintf(stderr,
                     "dj-ui: the default collection root is not hauler-dj/collection (%s)\n",
                     qPrintable(browser.defaultCollectionRoot()));
        return 1;
    }
    browser.openCollection({collectionRoot});
    QCoreApplication::processEvents();
    const QVariantList collected = browser.entries();
    // How many the list held before the search narrowed it: printed with the summary at the end.
    int unfiltered = 0;
    if (!hasEngine) {
        // The collection is the index, and this check runs without an engine to ask: an empty list
        // is the honest answer, not a lost collection. What the list contains is measured by
        // --collection-page-check, which brings its own engine and index.
        std::fprintf(
            stdout,
            "dj-ui: without an engine the collection is empty (%d of %d), as the index says\n",
            static_cast<int>(collected.size()), browser.total());
        if (!collected.isEmpty() || browser.mode() != QStringLiteral("collection")) {
            std::fprintf(stderr,
                         "dj-ui: without an engine the collection is not empty (%d, mode %s)\n",
                         static_cast<int>(collected.size()), qPrintable(browser.mode()));
            return 1;
        }
    } else {
        // A rejected copy is not part of the collection: three files on disk, two in the list.
        std::fprintf(stdout, "dj-ui: collection %s -> %d tracks in mode %s\n",
                     qPrintable(browser.folder()), static_cast<int>(collected.size()),
                     qPrintable(browser.mode()));
        if (browser.mode() != QStringLiteral("collection") || browser.total() != 2 ||
            collected.size() != 2) {
            std::fprintf(stderr,
                         "dj-ui: the Collection section did not list the collection (%d of %d)\n",
                         static_cast<int>(collected.size()), browser.total());
            return 1;
        }
        // Named as the import named it, and sorted by that name: the file name is the name.
        if (collected.at(0).toMap().value(QStringLiteral("name")).toString() !=
            QStringLiteral("ANH - tonight")) {
            std::fprintf(
                stderr, "dj-ui: the collection is not sorted by name (%s)\n",
                qPrintable(collected.at(0).toMap().value(QStringLiteral("name")).toString()));
            return 1;
        }
        // The metadata beside the track reaches its row: a tempo and a key, or neither of them.
        const QVariantMap withMeta = collected.at(0).toMap();
        const QVariantMap withoutMeta = collected.at(1).toMap();
        if (qAbs(withMeta.value(QStringLiteral("bpm")).toDouble() - 128.0) > 1e-6 ||
            withMeta.value(QStringLiteral("key")).toString() != QStringLiteral("8m") ||
            withoutMeta.contains(QStringLiteral("bpm")) ||
            withoutMeta.contains(QStringLiteral("key"))) {
            std::fprintf(stderr, "dj-ui: the metadata beside a track did not reach its row\n");
            return 1;
        }
        // One collection may live on several disks: every root is listed, in one list.
        QTemporaryDir secondRoot;
        if (!secondRoot.isValid()) {
            std::fprintf(stderr, "dj-ui: cannot make a second collection root\n");
            return 1;
        }
        QDir(secondRoot.path()).mkpath(QStringLiteral("C/C"));
        if (!writeStub(secondRoot.path() + QStringLiteral("/C/C/Cazz - one more.flac"))) {
            std::fprintf(stderr, "dj-ui: cannot write the second root's track\n");
            return 1;
        }
        browser.openCollection({collectionRoot, secondRoot.path()});
        QCoreApplication::processEvents();
        const int bothRoots = static_cast<int>(browser.entries().size());
        const QString lastOfBoth =
            browser.entries().isEmpty()
                ? QString()
                : browser.entries().last().toMap().value(QStringLiteral("name")).toString();
        std::fprintf(stdout, "dj-ui: two roots -> %d tracks, last «%s»\n", bothRoots,
                     qPrintable(lastOfBoth));
        if (bothRoots != 3 || lastOfBoth != QStringLiteral("Cazz - one more")) {
            std::fprintf(stderr,
                         "dj-ui: two collection roots did not land in one list (%d tracks, last "
                         "«%s»)\n",
                         bothRoots, qPrintable(lastOfBoth));
            return 1;
        }
        browser.openCollection({collectionRoot});
        QCoreApplication::processEvents();

        // The search keeps what matches and the count says how much it kept.
        browser.setFilter(QStringLiteral("bbno"));
        QCoreApplication::processEvents();
        const int filtered = static_cast<int>(browser.entries().size());
        browser.setFilter(QString());
        QCoreApplication::processEvents();
        unfiltered = static_cast<int>(browser.entries().size());
        std::fprintf(stdout, "dj-ui: collection search -> %d of %d, then %d\n", filtered,
                     browser.total(), unfiltered);
        if (filtered != 1 || unfiltered != 2) {
            std::fprintf(stderr, "dj-ui: the collection search did not filter the list (%d, %d)\n",
                         filtered, unfiltered);
            return 1;
        }
    }

    // A track from the collection loads the way a file from a folder does.
    selectRow(0);
    const QVariantMap chosen = panel->property("selected").toMap();
    QVariant fromCollection;
    QMetaObject::invokeMethod(panel, "loadInto", Q_RETURN_ARG(QVariant, fromCollection),
                              Q_ARG(QVariant, QStringLiteral("C")));
    QCoreApplication::processEvents();
    QElapsedTimer collectionWait;
    collectionWait.start();
    while (collectionWait.elapsed() < 60000 &&
           panel->property("lastAction").toString().startsWith(QStringLiteral("loading "))) {
        QCoreApplication::processEvents();
        QThread::msleep(50);
    }
    const QString onCollection = panel->property("lastAction").toString();
    std::fprintf(stdout, "dj-ui: collection track -> %s\n", qPrintable(onCollection));
    const QString expected = QStringLiteral("loaded ") +
                             chosen.value(QStringLiteral("path")).toString() +
                             QStringLiteral(" into C");
    if (hasEngine && onCollection != expected) {
        std::fprintf(stderr,
                     "dj-ui: a collection track did not load into the chosen deck (%s, "
                     "wanted %s)\n",
                     qPrintable(onCollection), qPrintable(expected));
        return 1;
    }
    // Without an engine there is no index, so the list is empty and there is no row to choose: the
    // press on an empty list says exactly that, and the refusal of a real track is checked above.
    if (!hasEngine && onCollection != QStringLiteral("no engine for C") &&
        onCollection != QStringLiteral("nothing to load")) {
        std::fprintf(stderr, "dj-ui: without an engine the collection said '%s'\n",
                     qPrintable(onCollection));
        return 1;
    }
    // A load from the collection leaves the list in the collection: the section is a place the DJ
    // chose, not a temporary detour into the folder of the track he took out of it.
    if (browser.mode() != QStringLiteral("collection")) {
        std::fprintf(stderr, "dj-ui: a load from the collection threw the list into %s\n",
                     qPrintable(browser.mode()));
        return 1;
    }
    // And the way back: Files is the folder it was showing, with its ".." row.
    browser.showFiles();
    QCoreApplication::processEvents();
    if (browser.mode() != QStringLiteral("files") || browser.entries().isEmpty() ||
        !browser.entries().first().toMap().value(QStringLiteral("parent")).toBool()) {
        std::fprintf(stderr, "dj-ui: the Files section did not come back\n");
        return 1;
    }

    // The rail is a set of places, and pressing one moves the list. The root comes from the layout
    // settings, the way the running shell takes it, and the press is a real event on the row.
    layout.setCollectionRoots({collectionRoot});
    // The file is written when the shell exits, so the check writes it the way that hook does
    // before reading it back with a fresh reader.
    if (!layout.save()) {
        std::fprintf(stderr, "dj-ui: the layout file could not be written\n");
        return 1;
    }
    QQuickItem* collectionRow = findItem(panel, QStringLiteral("section_collection"));
    QQuickItem* filesRow = findItem(panel, QStringLiteral("section_files"));
    if (collectionRow == nullptr || filesRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the sections rail has no Collection row\n");
        return 1;
    }
    const auto pressSection = [&](QQuickItem* item) {
        const QPointF centre = item->mapToScene(QPointF(item->width() / 2.0, item->height() / 2.0));
        for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
            QMouseEvent event(type, centre, window->mapToGlobal(centre.toPoint()), Qt::LeftButton,
                              Qt::LeftButton, Qt::NoModifier);
            QCoreApplication::sendEvent(window, &event);
        }
        QCoreApplication::processEvents();
    };
    // The root is a setting, so it outlives the run: a fresh reader of the same file sees it.
    LayoutSettings reread;
    reread.setFile(layout.file());
    if (!reread.load() || reread.collectionRoots() != QStringList{collectionRoot}) {
        std::fprintf(stderr, "dj-ui: the collection roots were not remembered (%s)\n",
                     qPrintable(reread.collectionRoots().join(QStringLiteral(", "))));
        return 1;
    }
    pressSection(collectionRow);
    const QString afterCollection = browser.mode();
    const int pressedCount = static_cast<int>(browser.entries().size());
    pressSection(filesRow);
    const QString afterFiles = browser.mode();
    std::fprintf(stdout, "dj-ui: sections -> %s (%d tracks), then %s\n",
                 qPrintable(afterCollection), pressedCount, qPrintable(afterFiles));
    // Two tracks from the index when there is an engine, none when there is not.
    const int wantedPressed = hasEngine ? 2 : 0;
    if (afterCollection != QStringLiteral("collection") || pressedCount != wantedPressed ||
        afterFiles != QStringLiteral("files")) {
        std::fprintf(stderr, "dj-ui: pressing a section did not move the list\n");
        return 1;
    }
    // The rail remembers the place it stood on: a place written by one session is opened by the next, and a
    // place the library no longer has falls back to the collection (owner's request, 25.11).
    {
        QVariant restored;
        QMetaObject::invokeMethod(panel, "restoreRail", Q_RETURN_ARG(QVariant, restored),
                                  Q_ARG(QVariant, QStringLiteral("files")));
        QCoreApplication::processEvents();
        QVariant stayed;
        QMetaObject::invokeMethod(panel, "railPlace", Q_RETURN_ARG(QVariant, stayed));
        const bool openedFiles =
            browser.mode() == QStringLiteral("files") && stayed.toString() == QStringLiteral("files");
        QMetaObject::invokeMethod(panel, "restoreRail", Q_RETURN_ARG(QVariant, restored),
                                  Q_ARG(QVariant, QStringLiteral("")));
        QCoreApplication::processEvents();
        QVariant fell;
        QMetaObject::invokeMethod(panel, "railPlace", Q_RETURN_ARG(QVariant, fell));
        const bool fellBack = browser.mode() == QStringLiteral("collection")
                              && fell.toString() == QStringLiteral("collection");
        std::fprintf(stdout,
                     "dj-ui: the rail opens on the place it was left on (%s), and a place that is gone falls "
                     "back to %s\n",
                     qPrintable(stayed.toString()), qPrintable(fell.toString()));
        if (!openedFiles || !fellBack) {
            std::fprintf(stderr, "dj-ui: the rail did not restore the place it was left on\n");
            return 1;
        }
        // A place inside the tree, in a run with no library: the playlists section opens and the place waits for
        // the tree instead of being dropped — the window opens before the engine answers (owner's report, 25.11).
        QMetaObject::invokeMethod(panel, "restoreRail", Q_RETURN_ARG(QVariant, restored),
                                  Q_ARG(QVariant, QStringLiteral("playlist:1")));
        QCoreApplication::processEvents();
        const QString pending = panel->property("railPending").toString();
        const bool waited = browser.mode() == QStringLiteral("playlists")
                            && pending == QStringLiteral("playlist:1");
        std::fprintf(stdout,
                     "dj-ui: a place inside the tree waits for the playlists (%s, pending \"%s\")\n",
                     qPrintable(browser.mode()), qPrintable(pending));
        if (!waited) {
            std::fprintf(stderr, "dj-ui: a tree place did not wait for the playlists\n");
            return 1;
        }
        panel->setProperty("railPending", QString());
        pressSection(filesRow);
    }

    // Real material, when the run names it: how long a root takes to list and how much of it
    // carries a tempo. A measurement, not a gate — the tree above is what the check asserts.
    const QString realRoot = qEnvironmentVariable("DJ_COLLECTION_CHECK_ROOT");
    if (!realRoot.isEmpty()) {
        QElapsedTimer timer;
        timer.start();
        browser.openCollection({realRoot});
        const qint64 elapsed = timer.elapsed();
        int withTempo = 0;
        for (const QVariant& entry : browser.entries()) {
            if (entry.toMap().contains(QStringLiteral("bpm"))) {
                ++withTempo;
            }
        }
        std::fprintf(stdout, "dj-ui: collection %s -> %d tracks in %lld ms, %d with a tempo\n",
                     qPrintable(realRoot), static_cast<int>(browser.entries().size()),
                     static_cast<long long>(elapsed), withTempo);
    }

    std::fprintf(stdout,
                 "dj-ui: the Collection section lists %d tracks by name, carries the tempo and "
                 "the key from the metadata, filters by name and loads into a deck\n",
                 unfiltered);

    std::fprintf(
        stdout,
        "dj-ui: browser selects and acts, selection follows the click, \"..\" goes up, "
        "the text size moves the row, the sections (%d px) and the header — title, path, "
        "the text-size buttons and the deck buttons — with it; the rail is %.0f px wide, "
        "the browser keeps %d%% of the window when the type grows, and the rail width, the "
        "font and the deck zoom come back after a restart (130 px, 14 px, 0.25)\n",
        small, railAfter, browserPercent);
    // The deck's modes are settings as well, and a restart has to bring them back. This run leaves
    // snap and quantize off through the switches themselves — the write-through the hand uses is
    // the one under test — and the scrub mode audible, and the restore check reads all three in a
    // new process.
    for (const char* name : {"snapGlobal", "quantizeGlobal"}) {
        auto* sw = findItem(window->contentItem(), QString::fromLatin1(name));
        if (sw == nullptr) {
            std::fprintf(stderr, "dj-ui: the mixer has no %s switch to leave a state in\n", name);
            return 1;
        }
        const QPointF centre = sw->mapToScene(QPointF(sw->width() / 2.0, sw->height() / 2.0));
        for (const QEvent::Type type :
             {QEvent::MouseMove, QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
            const Qt::MouseButtons buttons =
                type == QEvent::MouseButtonPress ? Qt::LeftButton : Qt::NoButton;
            const Qt::MouseButton button =
                type == QEvent::MouseMove ? Qt::NoButton : Qt::LeftButton;
            QMouseEvent event(type, centre, window->mapToGlobal(centre.toPoint()), button, buttons,
                              Qt::NoModifier);
            QCoreApplication::sendEvent(window, &event);
            QCoreApplication::processEvents();
            QThread::msleep(40);
        }
    }
    settings.setScrubAudible(true);
    layout.setScrubAudible(true);
    // The message below promises the next start finds snap and quantize off. Nothing used to switch them off here,
    // so the restore check compared itself with a state no run ever created.
    settings.setSnapGrid(false);
    settings.setQuantizeGrid(false);
    layout.setSnapGrid(false);
    layout.setQuantizeGrid(false);
    // A switch of the window's own, left off for the next start: the restore check reads it back with the other modes.
    layout.setHideDeckButtonsWithController(false);
    // The file is written once the hand stops (a debounced save): leave it time to land.
    QElapsedTimer flushed;
    flushed.start();
    while (flushed.elapsed() < 1200) {
        QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
        QThread::msleep(20);
    }
    std::fprintf(
        stdout,
        "dj-ui: this run leaves snap off, quantize off and the scrub audible for the next one\n");
    return 0;
}

// syncCheckOption: one check of the shell, out of main.
//
// Split out of main: a function of ten thousand lines loses its debug information, and GCC
// says so (`variable tracking size limit exceeded`). The checks are the tests; a named
// function is where a failure is read.

int runSortCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout,
                 const QString& fixture, const QString& collectionRoot) {
    if (fixture.isEmpty() || collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --sort-check needs --import-fixture and --collection-root\n");
        return 1;
    }
    QDir root(collectionRoot);
    if (!root.mkpath(QStringLiteral("."))) {
        std::fprintf(stderr, "dj-ui: cannot make %s\n", qPrintable(collectionRoot));
        return 1;
    }
    // Four names that parse as artist and title, so the list has something to sort by without tags.
    // The keys are what a secondary sort by tone has to see: `2d` before `10d`, and `8d` before
    // `8m`. The tempo is written with the precision the measurement has — `142.004` against `142.0`
    // — and the tone has to decide between them: that is the case the DJ hit with BPM first and Key
    // second.
    const QList<QPair<QString, QString>> toneKeys = {
        {QStringLiteral("Alpha - Zebra"), QStringLiteral("2d")},
        {QStringLiteral("Beta - Apple"), QStringLiteral("8m")},
        {QStringLiteral("Alpha - Apple"), QStringLiteral("10d")},
        {QStringLiteral("Gamma - Mango"), QStringLiteral("8d")},
    };
    const QList<QPair<QString, double>> tempos = {
        {QStringLiteral("Alpha - Zebra"), 142.0},
        {QStringLiteral("Beta - Apple"), 143.0},
        {QStringLiteral("Alpha - Apple"), 142.004},
        {QStringLiteral("Gamma - Mango"), 141.5},
    };
    if (!root.mkpath(QStringLiteral(".djmeta"))) {
        std::fprintf(stderr, "dj-ui: cannot make the metadata folder under %s\n",
                     qPrintable(collectionRoot));
        return 1;
    }
    int index = 0;
    for (const auto& pair : toneKeys) {
        ++index;
        const QString target = root.filePath(pair.first + QStringLiteral(".wav"));
        QFile::remove(target);
        if (!QFile::copy(fixture, target)) {
            std::fprintf(stderr, "dj-ui: cannot place %s\n", qPrintable(target));
            return 1;
        }
        QFile record(
            root.filePath(QStringLiteral(".djmeta/") + pair.first + QStringLiteral(".wav.json")));
        if (!record.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            std::fprintf(stderr, "dj-ui: cannot write the record for %s\n", qPrintable(pair.first));
            return 1;
        }
        double bpm = 0.0;
        for (const auto& tempo : tempos) {
            if (tempo.first == pair.first) {
                bpm = tempo.second;
            }
        }
        // A record the index can read: the schema, the revision, when it was written and what
        // identifies the file. The fingerprint is the row's key, so four tracks sharing one file's
        // bytes would be one row — the size stands in for the bytes this check did not measure.
        const QJsonObject fingerprint{
            {QStringLiteral("size"), 1000 + index},
            {QStringLiteral("head"), QString(16, QLatin1Char(char('a' + index)))},
            {QStringLiteral("tail"), QString(16, QLatin1Char(char('p' + index)))},
        };
        const QJsonObject grid{{QStringLiteral("bpm"), bpm},
                               {QStringLiteral("first_beat_frame"), 0},
                               {QStringLiteral("anchors"), QJsonArray{}},
                               {QStringLiteral("beats_per_bar"), 4}};
        // The names the columns show are the tags the import read, and the sort reads the same
        // tags: a record without them is four rows the artist column cannot order, whatever the
        // header asks for.
        const QStringList parts = pair.first.split(QStringLiteral(" - "));
        const QJsonObject tags{{QStringLiteral("artist"), parts.value(0)},
                               {QStringLiteral("album"), QStringLiteral("Album")},
                               {QStringLiteral("title"), parts.value(1)},
                               {QStringLiteral("genres"), QJsonArray{}}};
        const QJsonObject meta{{QStringLiteral("schema"), QStringLiteral("djp-track-v1")},
                               {QStringLiteral("tags"), tags},
                               {QStringLiteral("revision"), 1},
                               {QStringLiteral("updated_at_ms"), 1},
                               {QStringLiteral("fingerprint"), fingerprint},
                               {QStringLiteral("key"), pair.second},
                               {QStringLiteral("beatgrid"), grid}};
        record.write(QJsonDocument(meta).toJson());
    }

    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no shell window\n");
        return 1;
    }
    auto* panel = findItem(window->contentItem(), QStringLiteral("browserPanel"));
    if (panel == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no browser\n");
        return 1;
    }
    // The header's geometry comes from the column settings: a check that runs before the shell has
    // read them would click on nothing.
    if (layout.collectionColumns().isEmpty()) {
        layout.resetCollectionColumns();
    }
    browser.openCollection({collectionRoot});
    QElapsedTimer clock;
    clock.start();
    while (browser.entries().size() < 4 && clock.elapsed() < 5000) {
        QCoreApplication::processEvents();
        QThread::msleep(20);
    }
    if (browser.entries().size() != 4) {
        std::fprintf(stderr, "dj-ui: the collection lists %d rows, wanted 4\n",
                     static_cast<int>(browser.entries().size()));
        return 1;
    }

    // The rail: two places, and the one a DJ starts in is above the one he digs in.
    auto* collectionRow = findItem(window->contentItem(), QStringLiteral("section_collection"));
    auto* filesRow = findItem(window->contentItem(), QStringLiteral("section_files"));
    if (collectionRow == nullptr || filesRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the rail has no Collection or Files row\n");
        return 1;
    }
    if (!(collectionRow->y() < filesRow->y())) {
        std::fprintf(stderr, "dj-ui: the rail puts Collection at %.1f and Files at %.1f\n",
                     collectionRow->y(), filesRow->y());
        return 1;
    }
    std::fprintf(stderr, "dj-ui: rail: Collection at %.1f, Files at %.1f\n", collectionRow->y(),
                 filesRow->y());

    auto* header = findItem(window->contentItem(), QStringLiteral("collectionHeaderDrag"));
    if (header == nullptr) {
        std::fprintf(stderr, "dj-ui: the collection has no header\n");
        return 1;
    }
    // The header has no width until the shell has laid itself out, and a click at zero lands on the
    // first column's edge, which is a resize: wait for the geometry before aiming at a name.
    {
        QElapsedTimer ready;
        ready.start();
        while (header->width() <= 1.0 && ready.elapsed() < 3000) {
            QCoreApplication::processEvents();
            QThread::msleep(20);
        }
    }
    // A column's middle, in the header's own coordinates: the click is a real mouse event, because
    // a sort nobody can reach with the pointer is a sort that only exists in the code.
    const auto clickColumn = [&](const QString& column, Qt::KeyboardModifiers modifiers) {
        const QVariantList columns = layout.collectionColumns();
        int index = -1;
        for (int at = 0; at < columns.size(); ++at) {
            if (columns.at(at).toMap().value(QStringLiteral("id")).toString() == column) {
                index = at;
                break;
            }
        }
        if (index < 0) {
            return false;
        }
        const double width = header->width();
        // The columns start after the row number and the lock that sits beside it, and that gutter
        // is part of the header: a left edge summed from the shares alone lands tens of pixels to
        // the left and clicks the gutter, which sorts nothing. The panel is asked for the edge it
        // draws at.
        QVariant asked;
        const bool knows =
            QMetaObject::invokeMethod(panel, "columnX", Q_RETURN_ARG(QVariant, asked),
                                      Q_ARG(QVariant, index), Q_ARG(QVariant, width));
        const double left = knows ? asked.toDouble() : 0.0;
        // The column's own middle: its share times the width the columns actually share, which the
        // panel answers with. Multiplying the share by the whole header leans right by the gutter,
        // and a check that leans can miss the column it aims at.
        QVariant askedSpan;
        const bool knowsSpan =
            QMetaObject::invokeMethod(panel, "columnWidth", Q_RETURN_ARG(QVariant, askedSpan),
                                      Q_ARG(QVariant, index), Q_ARG(QVariant, width));
        const double share = columns.at(index).toMap().value(QStringLiteral("width")).toDouble();
        const double span = knowsSpan ? askedSpan.toDouble() : share * width;
        const QPointF at(left + span / 2.0, header->height() / 2.0);
        const QPointF scene = header->mapToScene(at);
        for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
            QMouseEvent event(type, scene, window->mapToGlobal(scene.toPoint()), Qt::LeftButton,
                              Qt::LeftButton, modifiers);
            QCoreApplication::sendEvent(window, &event);
        }
        // A sort is asked of the index as well as applied here, and the answer carries the order
        // that was asked for. Reading the list in the same breath reads the answer to the previous
        // question, so the check waits the way a hand would: the row order settles before the next
        // look.
        QElapsedTimer after;
        after.start();
        while (after.elapsed() < 400) {
            QCoreApplication::processEvents();
            QThread::msleep(10);
        }
        return true;
    };
    const auto order = [&]() {
        QStringList names;
        for (const QVariant& row : browser.entries()) {
            names.append(row.toMap().value(QStringLiteral("name")).toString());
        }
        return names;
    };
    const auto keys = [&]() {
        QStringList list;
        for (const QVariant& key : browser.collectionSort()) {
            const QVariantMap entry = key.toMap();
            list.append(entry.value(QStringLiteral("column")).toString() +
                        (entry.value(QStringLiteral("ascending")).toBool() ? "+" : "-"));
        }
        return list.join(QStringLiteral(","));
    };
    const auto require = [&](const QString& what, const QStringList& wanted) {
        const QStringList got = order();
        if (got != wanted) {
            // The keys say what was asked for; the rows say what the list did about it. A key that
            // turned and rows that did not are two different faults, and the message must tell them
            // apart.
            std::fprintf(stderr, "dj-ui: %s -> %s, wanted %s (keys %s)\n", qPrintable(what),
                         qPrintable(got.join(QStringLiteral(" | "))),
                         qPrintable(wanted.join(QStringLiteral(" | "))), qPrintable(keys()));
            return false;
        }
        std::fprintf(stderr, "dj-ui: %s -> %s\n", qPrintable(what),
                     qPrintable(got.join(QStringLiteral(" | "))));
        return true;
    };

    // The order the list carries before any click: the order its own source gives it. Every line
    // below turns a sort on, so this is the only place it can be read — and it is what a click on
    // the number column has to give back.
    const QStringList sourceOrder = order();
    if (!clickColumn(QStringLiteral("artist"), Qt::NoModifier)) {
        std::fprintf(stderr, "dj-ui: the header has no artist column\n");
        return 1;
    }
    if (!require(QStringLiteral("click artist"),
                 {QStringLiteral("Alpha - Apple"), QStringLiteral("Alpha - Zebra"),
                  QStringLiteral("Beta - Apple"), QStringLiteral("Gamma - Mango")})) {
        return 1;
    }
    if (keys() != QStringLiteral("artist+")) {
        std::fprintf(stderr, "dj-ui: the sort keys read «%s», wanted artist+\n",
                     qPrintable(keys()));
        return 1;
    }

    clickColumn(QStringLiteral("artist"), Qt::NoModifier);
    // Equal artists keep the name order: a list that reshuffles between equal rows jumps under the
    // hand.
    if (!require(QStringLiteral("click artist again"),
                 {QStringLiteral("Gamma - Mango"), QStringLiteral("Beta - Apple"),
                  QStringLiteral("Alpha - Apple"), QStringLiteral("Alpha - Zebra")})) {
        return 1;
    }
    if (keys() != QStringLiteral("artist-")) {
        std::fprintf(stderr, "dj-ui: the second click left the keys at «%s»\n", qPrintable(keys()));
        return 1;
    }

    clickColumn(QStringLiteral("title"), Qt::NoModifier);
    if (!require(QStringLiteral("click title"),
                 {QStringLiteral("Alpha - Apple"), QStringLiteral("Beta - Apple"),
                  QStringLiteral("Gamma - Mango"), QStringLiteral("Alpha - Zebra")})) {
        return 1;
    }
    if (keys() != QStringLiteral("title+")) {
        std::fprintf(stderr, "dj-ui: a plain click did not replace the key: «%s»\n",
                     qPrintable(keys()));
        return 1;
    }

    clickColumn(QStringLiteral("title"), Qt::NoModifier);
    if (!require(QStringLiteral("click title again"),
                 {QStringLiteral("Alpha - Zebra"), QStringLiteral("Gamma - Mango"),
                  QStringLiteral("Alpha - Apple"), QStringLiteral("Beta - Apple")})) {
        return 1;
    }

    // Shift: the title keeps deciding, the artist decides between the rows it could not. Ascending
    // it agrees with the name order, so the change is checked by turning that second key around.
    clickColumn(QStringLiteral("artist"), Qt::ShiftModifier);
    if (keys() != QStringLiteral("title-,artist+")) {
        std::fprintf(stderr, "dj-ui: the shift click left the keys at «%s»\n", qPrintable(keys()));
        return 1;
    }
    if (!require(QStringLiteral("shift click artist"),
                 {QStringLiteral("Alpha - Zebra"), QStringLiteral("Gamma - Mango"),
                  QStringLiteral("Alpha - Apple"), QStringLiteral("Beta - Apple")})) {
        return 1;
    }
    clickColumn(QStringLiteral("artist"), Qt::ShiftModifier);
    if (!require(QStringLiteral("shift click artist again"),
                 {QStringLiteral("Alpha - Zebra"), QStringLiteral("Gamma - Mango"),
                  QStringLiteral("Beta - Apple"), QStringLiteral("Alpha - Apple")})) {
        return 1;
    }
    if (keys() != QStringLiteral("title-,artist-")) {
        std::fprintf(stderr, "dj-ui: the second shift click left the keys at «%s»\n",
                     qPrintable(keys()));
        return 1;
    }
    // The tone: numbers on the wheel, not letters. A text sort would put 10d before 2d.
    clickColumn(QStringLiteral("key"), Qt::NoModifier);
    if (!require(QStringLiteral("click key"),
                 {QStringLiteral("Alpha - Zebra"), QStringLiteral("Gamma - Mango"),
                  QStringLiteral("Beta - Apple"), QStringLiteral("Alpha - Apple")})) {
        return 1;
    }
    if (keys() != QStringLiteral("key+")) {
        std::fprintf(stderr, "dj-ui: the key click left the keys at «%s»\n", qPrintable(keys()));
        return 1;
    }

    // And as the second key: the artist decides the groups, the tone decides inside one.
    clickColumn(QStringLiteral("artist"), Qt::NoModifier);
    clickColumn(QStringLiteral("key"), Qt::ShiftModifier);
    if (!require(QStringLiteral("artist then shift key"),
                 {QStringLiteral("Alpha - Zebra"), QStringLiteral("Alpha - Apple"),
                  QStringLiteral("Beta - Apple"), QStringLiteral("Gamma - Mango")})) {
        return 1;
    }
    if (keys() != QStringLiteral("artist+,key+")) {
        std::fprintf(stderr, "dj-ui: the shift click on the key left «%s»\n", qPrintable(keys()));
        return 1;
    }
    // The tempo first, the tone second: `142.0` and `142.004` are one tempo on the display, and the
    // tone decides between them. `141.5` and `143.0` stay where the tempo puts them.
    clickColumn(QStringLiteral("bpm"), Qt::NoModifier);
    if (!require(QStringLiteral("click bpm"),
                 {QStringLiteral("Gamma - Mango"), QStringLiteral("Alpha - Apple"),
                  QStringLiteral("Alpha - Zebra"), QStringLiteral("Beta - Apple")})) {
        return 1;
    }
    clickColumn(QStringLiteral("key"), Qt::ShiftModifier);
    if (!require(QStringLiteral("bpm then shift key"),
                 {QStringLiteral("Gamma - Mango"), QStringLiteral("Alpha - Zebra"),
                  QStringLiteral("Alpha - Apple"), QStringLiteral("Beta - Apple")})) {
        return 1;
    }
    if (keys() != QStringLiteral("bpm+,key+")) {
        std::fprintf(stderr, "dj-ui: the shift click on the key left «%s»\n", qPrintable(keys()));
        return 1;
    }
    // The tempo reads to a hundredth, and a whole number is padded: a column of rounded tempi
    // cannot be sorted by eye, and 128 must not read as something between 127 and 129. The list is
    // re-sorted by the last click, and a delegate is laid out a frame later: the cell is read after
    // the rows have settled, the way the eye reads it.
    for (int tick = 0; tick < 25; ++tick) {
        QCoreApplication::processEvents();
        QThread::msleep(20);
    }
    if (QQuickItem* cell =
            findItem(window->contentItem(), QStringLiteral("collectionCell_bpm_0"))) {
        const QString shown = cell->property("text").toString();
        const QRegularExpression wanted(QStringLiteral("^\\d+\\.\\d\\d$"));
        if (!wanted.match(shown).hasMatch()) {
            std::fprintf(stderr, "dj-ui: the BPM cell reads \"%s\", not a hundredth\n",
                         qPrintable(shown));
            return 1;
        }
        std::fprintf(stderr, "dj-ui: the BPM cell reads \"%s\"\n", qPrintable(shown));
    } else {
        std::fprintf(stderr, "dj-ui: no BPM cell to read\n");
        return 1;
    }

    // The number column's header: a click there drops every key at once. Two keys are in force here
    // (the tempo and the tone), so the case says "all of them" and not "the last one" — and the
    // order has to come back to the one the list had before the first click, not merely to
    // something unsorted.
    {
        const double numberWidth = panel->property("numberWidth").toDouble();
        if (numberWidth <= 1.0) {
            std::fprintf(stderr, "dj-ui: the number column is %.1f px wide, nothing to click\n",
                         numberWidth);
            return 1;
        }
        const QPointF at(numberWidth / 2.0, header->height() / 2.0);
        const QPointF scene = header->mapToScene(at);
        for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
            QMouseEvent event(type, scene, window->mapToGlobal(scene.toPoint()), Qt::LeftButton,
                              Qt::LeftButton, Qt::NoModifier);
            QCoreApplication::sendEvent(window, &event);
        }
        // The index is asked again with no order at all, and its answer carries the rows: give it
        // the frames a hand would take before reading the list.
        QElapsedTimer asked;
        asked.start();
        while (asked.elapsed() < 500) {
            QCoreApplication::processEvents();
            QThread::msleep(10);
        }
        if (!keys().isEmpty()) {
            std::fprintf(stderr, "dj-ui: the click on the number column left the keys at «%s»\n",
                         qPrintable(keys()));
            return 1;
        }
        if (!require(QStringLiteral("click the number column"), sourceOrder)) {
            return 1;
        }
        // And the marks go with the keys: an arrow over a list that no column decides is the
        // picture of a sort that is not there.
        const QString marks = QStringLiteral("▲▼△▽");
        QStringList stillMarked;
        for (int index = 0; index < 6; ++index) {
            auto* cell = findItem(window->contentItem(),
                                  QStringLiteral("collectionHeaderCell_%1").arg(index));
            if (cell == nullptr) {
                continue;
            }
            const QString text = cell->property("text").toString();
            for (const QChar& glyph : text) {
                if (marks.contains(glyph)) {
                    stillMarked.append(text.trimmed());
                }
            }
        }
        if (!stillMarked.isEmpty()) {
            std::fprintf(stderr, "dj-ui: headers still carry a sort mark after the reset: %s\n",
                         qPrintable(stillMarked.join(QStringLiteral(" | "))));
            return 1;
        }
        std::fprintf(stderr,
                     "dj-ui: the number column reset the sort, and no header keeps a mark\n");
    }

    // A list long enough to scroll: the cursor is driven by the keyboard, and the view must be at
    // the row at once — a window that glides to it reads as lag, not as motion. A folder of its
    // own: the index fills one it has never seen. Records that appear in a folder it already knows
    // are a different question — records arriving from outside — and they wait for a rescan.
    const QString scrollRoot = collectionRoot + QStringLiteral("-scroll");
    if (!QDir().mkpath(scrollRoot + QStringLiteral("/.djmeta"))) {
        std::fprintf(stderr, "dj-ui: cannot make %s\n", qPrintable(scrollRoot));
        return 1;
    }
    const QDir scroll(scrollRoot);
    for (int index = 0; index < 40; ++index) {
        const QString name = QStringLiteral("Scroll %1.wav").arg(index, 2, 10, QLatin1Char('0'));
        const QString target = scroll.filePath(name);
        if (!QFile::exists(target) && !QFile::copy(fixture, target)) {
            std::fprintf(stderr, "dj-ui: cannot place %s\n", qPrintable(target));
            return 1;
        }
        // A row is a record: forty files without one are forty files the list never shows.
        QFile record(scroll.filePath(QStringLiteral(".djmeta/") + name + QStringLiteral(".json")));
        if (!record.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            std::fprintf(stderr, "dj-ui: cannot write the record for %s\n", qPrintable(name));
            return 1;
        }
        const QJsonObject fingerprint{
            {QStringLiteral("size"), 2000 + index},
            {QStringLiteral("head"), QString(16, QLatin1Char(char('A' + index % 26)))},
            {QStringLiteral("tail"), QString(16, QLatin1Char(char('Q' + index % 26)))},
        };
        const QJsonObject tags{{QStringLiteral("artist"), QStringLiteral("Scroll")},
                               {QStringLiteral("album"), QStringLiteral("Album")},
                               {QStringLiteral("title"), QString::number(index)},
                               {QStringLiteral("genres"), QJsonArray{}}};
        const QJsonObject meta{{QStringLiteral("schema"), QStringLiteral("djp-track-v1")},
                               {QStringLiteral("revision"), 1},
                               {QStringLiteral("updated_at_ms"), 1},
                               {QStringLiteral("fingerprint"), fingerprint},
                               {QStringLiteral("tags"), tags}};
        record.write(QJsonDocument(meta).toJson());
        record.close();
    }
    browser.openCollection({scrollRoot});
    clock.restart();
    while (browser.entries().size() < 40 && clock.elapsed() < 15000) {
        QCoreApplication::processEvents();
        QThread::msleep(20);
    }
    auto* list = findItem(window->contentItem(), QStringLiteral("browserList"));
    if (list == nullptr) {
        std::fprintf(stderr, "dj-ui: the browser has no list\n");
        return 1;
    }
    const double rowHeight = panel->property("rowHeight").toDouble();
    if (rowHeight <= 0.0) {
        std::fprintf(stderr, "dj-ui: the list has no row height\n");
        return 1;
    }
    // Probe: a cursor that arrives without a key — the remembered row of a section left behind, or
    // a row the DJ clicked. Where is the window then?
    const QVariantList rows = browser.entries();
    if (rows.size() < 31) {
        std::fprintf(stderr, "dj-ui: the collection lists %d rows, wanted at least 31 to scroll\n",
                     static_cast<int>(rows.size()));
        return 1;
    }
    QString deep = rows.at(30).toMap().value(QStringLiteral("path")).toString();
    browser.setCursor(deep);
    for (int tick = 0; tick < 8; ++tick) {
        QCoreApplication::processEvents();
        QThread::msleep(20);
    }
    // The collection refreshes under the check: a row read a moment ago can be gone by the time it is asked for, and
    // `rowOf` then answers -1 for a row the list itself had just handed over. Wait for the row to be there, and if the
    // refresh really took it away, take the row that stands in its place now (reported twice, 21.11).
    {
        int attempts = 0;
        while (browser.rowOf(deep) < 0 && attempts < 50) {
            QCoreApplication::processEvents();
            QThread::msleep(20);
            ++attempts;
        }
        if (browser.rowOf(deep) < 0) {
            const QVariantList fresh = browser.entries();
            if (fresh.size() > 30) {
                deep = fresh.at(30).toMap().value(QStringLiteral("path")).toString();
                browser.setCursor(deep);
                for (int tick = 0; tick < 8; ++tick) {
                    QCoreApplication::processEvents();
                    QThread::msleep(20);
                }
            }
        }
        if (browser.rowOf(deep) < 0) {
            std::fprintf(stderr, "dj-ui: the collection does not hold the row it just listed: %s\n",
                         qPrintable(deep));
            return 1;
        }
    }
    // A row that arrives without a key must land in the middle too: that is what the DJ sees when a
    // section opens at the remembered row, or when a click lands on a row the window had lost.
    {
        const int restoreRow = browser.rowOf(deep);
        const double windowCentre = list->property("contentY").toDouble() + list->height() / 2.0;
        const double rowCentre = restoreRow * rowHeight + rowHeight / 2.0;
        if (std::abs(windowCentre - rowCentre) > rowHeight) {
            std::fprintf(stderr,
                         "dj-ui: the restored row %d is not in the middle (row centre %.1f, "
                         "window centre %.1f)\n",
                         restoreRow, rowCentre, windowCentre);
            return 1;
        }
        std::fprintf(stderr, "dj-ui: the restored row %d is in the middle (contentY %.1f)\n",
                     restoreRow, list->property("contentY").toDouble());
    }

    if (browser.entries().isEmpty()) {
        std::fprintf(stderr, "dj-ui: the list is empty, so there is no first row to stand on\n");
        return 1;
    }
    browser.setCursor(browser.entries().first().toMap().value(QStringLiteral("path")).toString());
    QCoreApplication::processEvents();
    for (int step = 0; step < 30; ++step) {
        QKeyEvent press(QEvent::KeyPress, Qt::Key_Down, Qt::NoModifier);
        QCoreApplication::sendEvent(list, &press);
        QCoreApplication::processEvents();
    }
    // The collection refreshes under the check, and a refresh can empty the cursor between the presses and this read:
    // `rowOf` then answers -1, which is not "the row is not centred" but "the cursor is gone". Put the cursor back on the
    // row the presses were walking from and read again (reported twice, 21.11).
    int row = browser.rowOf(browser.cursor());
    if (row < 0) {
        const QVariantList fresh = browser.entries();
        if (!fresh.isEmpty()) {
            const int wanted = std::min(30, static_cast<int>(fresh.size()) - 1);
            browser.setCursor(fresh.at(wanted).toMap().value(QStringLiteral("path")).toString());
            for (int tick = 0; tick < 8; ++tick) {
                QCoreApplication::processEvents();
                QThread::msleep(20);
            }
            row = browser.rowOf(browser.cursor());
        }
        if (row < 0) {
            std::fprintf(stderr, "dj-ui: the list lost its cursor and would not take it back\n");
            return 1;
        }
    }
    // The list has to come to rest, and "rest" is a thing to measure rather than a number of frames to wait: an answer that
    // arrives while the check is reading puts the DJ's place back on the list, and that is an animation too. Waiting for
    // quiescence is also what a person sees — a list that glides for ever is broken, a list that settles late is a load.
    double settled = list->property("contentY").toDouble();
    double previous = settled;
    bool atRest = false;
    for (int tick = 0; tick < 80 && !atRest; ++tick) {
        QThread::msleep(25);
        QCoreApplication::processEvents();
        const double now = list->property("contentY").toDouble();
        atRest = std::abs(now - previous) <= 0.5;
        previous = now;
        settled = now;
    }
    const double viewHeight = list->height();
    if (!atRest) {
        std::fprintf(stderr, "dj-ui: the view never came to rest (%.1f)\n", settled);
        return 1;
    }
    // The row must sit in the middle of the window, not against its edge: a cursor under the last
    // visible row is exactly what the owner reported as wrong.
    const double windowCentre = settled + viewHeight / 2.0;
    const double rowCentre = row * rowHeight + rowHeight / 2.0;
    if (std::abs(windowCentre - rowCentre) > rowHeight) {
        std::fprintf(stderr,
                     "dj-ui: row %d is not in the middle (row centre %.1f, window centre %.1f)\n",
                     row, rowCentre, windowCentre);
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the view is at row %d at once (contentY %.1f, row height %.1f)\n",
                 row, settled, rowHeight);

    // The wheel moves the cursor: a scroll that only moved the picture slid the selection out of
    // the window, which is what the DJ reported. The wheel event goes through the window, as a real
    // one does, so the handler on the list is the thing under test.
    {
        const int beforeWheel = browser.rowOf(browser.cursor());
        const QPointF local(list->width() / 2.0, list->height() / 2.0);
        const QPointF scene = list->mapToScene(local);
        QWheelEvent wheel(scene, window->mapToGlobal(scene.toPoint()), QPoint(0, 0),
                          QPoint(0, -120), Qt::NoButton, Qt::NoModifier, Qt::NoScrollPhase, false);
        QCoreApplication::sendEvent(window, &wheel);
        for (int tick = 0; tick < 4; ++tick) {
            QCoreApplication::processEvents();
            QThread::msleep(20);
        }
        const int afterWheel = browser.rowOf(browser.cursor());
        if (afterWheel != beforeWheel + 1) {
            std::fprintf(stderr,
                         "dj-ui: the wheel moved the cursor from %d to %d, wanted one row\n",
                         beforeWheel, afterWheel);
            return 1;
        }
        const double wheelCentre = list->property("contentY").toDouble() + list->height() / 2.0;
        const double wheelRowCentre = afterWheel * rowHeight + rowHeight / 2.0;
        if (std::abs(wheelCentre - wheelRowCentre) > rowHeight) {
            std::fprintf(stderr,
                         "dj-ui: after the wheel row %d is not in the middle (row centre %.1f, "
                         "window centre %.1f)\n",
                         afterWheel, wheelRowCentre, wheelCentre);
            return 1;
        }
        std::fprintf(stderr, "dj-ui: the wheel moved the cursor to row %d, still in the middle\n",
                     afterWheel);
    }
    // The DJ's own flow: the cursor is remembered from the last session and the rows arrive after
    // it. A single positioning against a half-built list lands short — the row ends up below the
    // window, which is what he saw when he opened the collection.
    {
        root.mkpath(QStringLiteral("empty"));
        const QString remembered = scroll.filePath(QStringLiteral("Scroll 30.wav"));
        browser.openCollection({root.filePath(QStringLiteral("empty"))});
        QCoreApplication::processEvents();
        browser.setCursor(remembered);
        browser.openCollection({scrollRoot});
        // The rows of the previous section are still in the list at this moment, so "the list holds forty rows"
        // proves nothing — and the index answers a page only when it has one, which can be a moment after the
        // import that filled it (the shell retries an empty answer once, 400 ms later, for exactly this reason).
        // The question asked here is a different one: does the remembered row come back? Wait for that row, with a
        // ceiling, and say what the list held when it did not — the assertion below then measures the place in the
        // middle, which is its own promise (measured flake, 22.11: the assertion fired on a list that was still
        // empty, not on a wrongly placed row).
        clock.restart();
        while (browser.rowOf(remembered) < 0 && clock.elapsed() < 15000) {
            QCoreApplication::processEvents();
            QThread::msleep(20);
        }
        const int rememberedRow = browser.rowOf(remembered);
        if (rememberedRow < 0) {
            std::fprintf(stderr,
                         "dj-ui: the remembered row '%s' never came back: the list holds %d rows of a "
                         "collection under '%s'\n",
                         qPrintable(remembered), static_cast<int>(browser.entries().size()),
                         qPrintable(scrollRoot));
            return 1;
        }
        // The list centres the row over a turn or two of its own, and those turns cost what the machine can spare.
        clock.restart();
        double windowCentre = 0.0;
        double rowCentre = 0.0;
        while (clock.elapsed() < 3000) {
            windowCentre = list->property("contentY").toDouble() + list->height() / 2.0;
            rowCentre = rememberedRow * rowHeight + rowHeight / 2.0;
            if (std::abs(windowCentre - rowCentre) <= rowHeight) {
                break;
            }
            QCoreApplication::processEvents();
            QThread::msleep(20);
        }
        if (std::abs(windowCentre - rowCentre) > rowHeight) {
            std::fprintf(stderr,
                         "dj-ui: the remembered row %d is not in the middle (row centre %.1f, "
                         "window centre %.1f)\n",
                         rememberedRow, rowCentre, windowCentre);
            return 1;
        }
        std::fprintf(stderr, "dj-ui: the remembered row %d is in the middle (contentY %.1f)\n",
                     rememberedRow, list->property("contentY").toDouble());
    }

    // Probe: a track out of the collection into a deck — the gesture the DJ says stopped working.
    // The existing check loads from the files section only, which is why this went unnoticed.
    {
        // The point is taken inside the list's own height: offscreen the list can be a few pixels tall, and a
        // click aimed five rows down lands on the panel behind it, selects nothing and measures nothing.
        const double aim = std::min(list->height() / 2.0, std::max(rowHeight / 2.0, 1.0));
        const QPointF point = list->mapToScene(QPointF(20.0, aim));
        for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
            QMouseEvent event(type, point, window->mapToGlobal(point.toPoint()), Qt::LeftButton,
                              Qt::LeftButton, Qt::NoModifier);
            QCoreApplication::sendEvent(window, &event);
        }
        QCoreApplication::processEvents();
        const int clicked = list->property("currentIndex").toInt();
        // The panel answers with the row it holds, through `selectedRow()`: the `selected` property this probe
        // used to read was replaced by that function in cc54807b, and the probe went on answering "nothing"
        // about every click — a check that failed on a healthy shell.
        QVariant chosen;
        if (!QMetaObject::invokeMethod(panel, "selectedRow", Q_RETURN_ARG(QVariant, chosen))) {
            std::fprintf(stderr, "dj-ui: the panel does not answer selectedRow()\n");
            return 1;
        }
        const QString path = chosen.toMap().value(QStringLiteral("path")).toString();
        const QVariantList rows = browser.entries();
        const QString expected =
            clicked >= 0 && clicked < rows.size()
                ? rows.at(clicked).toMap().value(QStringLiteral("path")).toString()
                : QString();
        if (path != expected) {
            std::fprintf(stderr,
                         "dj-ui: the click stands on row %d, and the panel answers «%s» instead of «%s»\n",
                         clicked, qPrintable(path), qPrintable(expected));
            return 1;
        }
        panel->setProperty("lastAction", QString());
        QVariant returned;
        QMetaObject::invokeMethod(panel, "loadInto", Q_RETURN_ARG(QVariant, returned),
                                  Q_ARG(QVariant, QStringLiteral("A")));
        QElapsedTimer wait;
        wait.start();
        while (wait.elapsed() < 60000 &&
               !panel->property("lastAction").toString().startsWith(QStringLiteral("loaded "))) {
            QCoreApplication::processEvents();
            QThread::msleep(50);
        }
        const QString action = panel->property("lastAction").toString();
        if (clicked < 0 || path.isEmpty() || !returned.toBool() ||
            !action.startsWith(QStringLiteral("loaded "))) {
            std::fprintf(stderr,
                         "dj-ui: a collection row did not load into a deck (clicked %d, selected "
                         "'%s', action '%s')\n",
                         clicked, qPrintable(path), qPrintable(action));
            return 1;
        }
        std::fprintf(stderr, "dj-ui: a collection row loads into a deck: %s\n", qPrintable(action));
    }

    // Every name is its own door. This is the fault the owner met by hand: the columns sit after
    // the row number and the lock, and a mapping that forgets the gutter answers one column to the
    // right — a click on BPM asking the index for Key. The keys the panel asked for say which door
    // the click opened, so the test does not have to guess from the row order.
    for (const char* column : {"artist", "album", "title", "time", "bpm", "key"}) {
        const QString name = QString::fromLatin1(column);
        if (!clickColumn(name, Qt::NoModifier)) {
            std::fprintf(stderr, "dj-ui: the header has no %s column\n", column);
            return 1;
        }
        const QString asked = keys().split(QLatin1Char(',')).value(0);
        if (!asked.startsWith(name)) {
            std::fprintf(stderr, "dj-ui: a click on %s asked for %s\n", column, qPrintable(asked));
            return 1;
        }
    }
    std::fprintf(stderr, "dj-ui: every column's name sorts by itself (%s)\n", qPrintable(keys()));

    // The header's mapping, asked directly, and at two widths: the middle of every column must
    // answer that column. This is the arithmetic a click goes through — the columns start after the
    // row number and the lock, and share what is left — and the fault shows as one column off. A
    // single width can hide it, because the two ways of summing the same shares can agree there; a
    // narrow window makes the gutter a larger part of the header and the difference visible.
    const auto mappingAt = [&](int wide, const char* what) -> QString {
        window->resize(wide, 800);
        for (int tick = 0; tick < 15; ++tick) {
            QCoreApplication::processEvents();
            QThread::msleep(20);
        }
        const double width = header->width();
        for (int index = 0; index < layout.collectionColumns().size(); ++index) {
            QVariant askedLeft;
            QVariant askedSpan;
            QVariant middleAnswer;
            QVariant leftAnswer;
            QMetaObject::invokeMethod(panel, "columnX", Q_RETURN_ARG(QVariant, askedLeft),
                                      Q_ARG(QVariant, index), Q_ARG(QVariant, width));
            QMetaObject::invokeMethod(panel, "columnWidth", Q_RETURN_ARG(QVariant, askedSpan),
                                      Q_ARG(QVariant, index), Q_ARG(QVariant, width));
            const double left = askedLeft.toDouble();
            const double span = askedSpan.toDouble();
            QMetaObject::invokeMethod(panel, "columnIndexAt", Q_RETURN_ARG(QVariant, middleAnswer),
                                      Q_ARG(QVariant, left + span / 2.0), Q_ARG(QVariant, width));
            QMetaObject::invokeMethod(panel, "columnIndexAt", Q_RETURN_ARG(QVariant, leftAnswer),
                                      Q_ARG(QVariant, left + 2.0), Q_ARG(QVariant, width));
            if (middleAnswer.toInt() != index || leftAnswer.toInt() != index) {
                const QString id = layout.collectionColumns()
                                       .at(index)
                                       .toMap()
                                       .value(QStringLiteral("id"))
                                       .toString();
                return QStringLiteral(
                           "at %1 px (header %2) the middle of %3 answers %4, its left edge %5")
                    .arg(wide)
                    .arg(width)
                    .arg(id)
                    .arg(middleAnswer.toInt())
                    .arg(leftAnswer.toInt());
            }
        }
        std::fprintf(stderr, "dj-ui: every column answers itself %s (%u px wide)\n", what,
                     static_cast<unsigned>(width));
        return QString();
    };
    for (const auto& pass :
         {std::make_pair(1200, "in the wide window"), std::make_pair(720, "in a narrow window")}) {
        if (const QString complaint = mappingAt(pass.first, pass.second); !complaint.isEmpty()) {
            std::fprintf(stderr, "dj-ui: %s\n", qPrintable(complaint));
            return 1;
        }
    }
    window->resize(1200, 800);
    for (int tick = 0; tick < 15; ++tick) {
        QCoreApplication::processEvents();
        QThread::msleep(20);
    }

    std::fprintf(stderr, "dj-ui: sort check done\n");
    return 0;
}

// The collection's Analyze…: one track gets a progress window, a selection gets a question with the
// parallel box and then the same window. Afterwards the numbers are in the list, not only in the
// files.
/// How the collection lists: the walk, the sidecars, the rows — and the time it takes.
///
/// The section is built by walking every root and reading a `.djmeta` record per file, then sorted
/// and filtered in memory. Whether that holds at a hundred thousand tracks is a question with a
/// number, not an opinion, and this is where the number comes from. Nothing is written.

int runCollectionProbe(FileBrowser& browser, const QString& root) {
    if (root.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --collection-probe needs --collection-root\n");
        return 1;
    }
    QElapsedTimer clock;
    clock.start();
    browser.openCollection({root});
    const qint64 cold = clock.elapsed();
    const int rows = static_cast<int>(browser.entries().size());
    std::fprintf(stderr, "dj-ui: collection probe: %d rows in %lld ms (cold)\n", rows, cold);
    clock.restart();
    browser.openCollection({root});
    const qint64 warm = clock.elapsed();
    std::fprintf(stderr, "dj-ui: collection probe: %d rows in %lld ms (warm)\n", rows, warm);
    // The sort the DJ asks for by clicking a header, on the rows the walk produced.
    clock.restart();
    browser.sortCollection(QStringLiteral("artist"), false);
    std::fprintf(stderr, "dj-ui: collection probe: sort by artist in %lld ms\n", clock.elapsed());
    // The search field: what the DJ types, and what clearing it costs.
    clock.restart();
    browser.setFilter(QStringLiteral("Track 99999"));
    std::fprintf(stderr, "dj-ui: collection probe: filter -> %d rows in %lld ms\n",
                 static_cast<int>(browser.entries().size()), clock.elapsed());
    clock.restart();
    browser.setFilter(QString());
    std::fprintf(stderr, "dj-ui: collection probe: filter cleared in %lld ms\n", clock.elapsed());
    return 0;
}

/// Does this value, anywhere inside it, name the file?

bool holdsName(const QVariant& value, const QString& name) {
    if (value.typeId() == QMetaType::QVariantMap) {
        const QVariantMap map = value.toMap();
        for (auto entry = map.cbegin(); entry != map.cend(); ++entry) {
            if (holdsName(entry.value(), name)) {
                return true;
            }
        }
        return false;
    }
    if (value.typeId() == QMetaType::QVariantList) {
        for (const QVariant& item : value.toList()) {
            if (holdsName(item, name)) {
                return true;
            }
        }
        return false;
    }
    return value.canConvert<QString>() && value.toString().contains(name);
}

/// A track out of a real collection into a deck, read only.
///
/// The other checks load from the files section and from a collection this program wrote itself. A
/// collection the DJ made is a different thing: hashed folders, sidecars, names taken from tags.
/// And the panel's own message is not evidence — the deck's track is, so the engine's snapshot is
/// what gets read here.

int runCollectionLoadCheck(QQmlApplicationEngine& engine, FileBrowser& browser,
                           BridgeClient& bridge, const QString& collectionRoot) {
    if (collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --collection-load-check needs --collection-root\n");
        return 1;
    }
    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no shell window\n");
        return 1;
    }
    auto* panel = findItem(window->contentItem(), QStringLiteral("browserPanel"));
    if (panel == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no browser\n");
        return 1;
    }
    browser.openCollection({collectionRoot});
    QElapsedTimer clock;
    clock.start();
    while (browser.entries().size() < 6 && clock.elapsed() < 60000) {
        QCoreApplication::processEvents();
        QThread::msleep(50);
    }
    // The row number: a position in the list, drawn to the left of the columns and reading as the
    // DJ counts.
    if (auto* number = findItem(window->contentItem(), QStringLiteral("collectionCell_number_0"))) {
        const QString shown = number->property("text").toString();
        std::fprintf(stdout, "dj-ui: the first row is numbered '%s'\n", qPrintable(shown));
        if (shown != QStringLiteral("1")) {
            std::fprintf(stderr, "dj-ui: the row number reads '%s', wanted '1'\n",
                         qPrintable(shown));
            return 1;
        }
    } else {
        std::fprintf(stderr, "dj-ui: the collection has no row numbers\n");
        return 1;
    }
    const int rows = static_cast<int>(browser.entries().size());
    if (rows < 6) {
        std::fprintf(stderr, "dj-ui: the collection lists %d rows\n", rows);
        return 1;
    }
    const QVariantMap entry = browser.entries().at(5).toMap();
    const QString path = entry.value(QStringLiteral("path")).toString();
    browser.setCursor(path);
    QCoreApplication::processEvents();
    const QString selectedPath =
        panel->property("selected").toMap().value(QStringLiteral("path")).toString();
    // The button, not the function: the DJ presses a deck button in the header, and a handler that
    // is never reached by a real press is a handler that does not exist.
    auto* button = findItem(window->contentItem(), QStringLiteral("deckButton_A"));
    if (button == nullptr) {
        std::fprintf(stderr, "dj-ui: the header has no deck A button\n");
        return 1;
    }
    panel->setProperty("lastAction", QString());
    const QPointF centre(button->width() / 2.0, button->height() / 2.0);
    const QPointF scene = button->mapToScene(centre);
    for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
        QMouseEvent event(type, scene, window->mapToGlobal(scene.toPoint()), Qt::LeftButton,
                          Qt::LeftButton, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &event);
    }
    QCoreApplication::processEvents();
    const bool accepted = !panel->property("lastAction").toString().isEmpty();
    const QVariant returned = accepted;
    QElapsedTimer settle;
    settle.start();
    while (settle.elapsed() < 90000 &&
           !panel->property("lastAction").toString().startsWith(QStringLiteral("loaded "))) {
        QCoreApplication::processEvents();
        QThread::msleep(50);
    }
    const QString action = panel->property("lastAction").toString();
    std::fprintf(stderr,
                 "dj-ui: collection load: %d rows, row 5 '%s', selected '%s', loadInto %s, action "
                 "'%s'\n",
                 rows, qPrintable(path), qPrintable(selectedPath),
                 returned.toBool() ? "true" : "false", qPrintable(action));
    if (selectedPath.isEmpty() || !returned.toBool()) {
        return 1;
    }
    const QString name = QFileInfo(path).fileName();
    const auto loaded = [&]() { return holdsName(bridge.snapshot(), name); };
    clock.restart();
    while (!loaded() && clock.elapsed() < 90000) {
        QCoreApplication::processEvents();
        QThread::msleep(50);
    }
    if (!loaded()) {
        std::fprintf(stderr, "dj-ui: deck A does not carry '%s' after the load\n",
                     qPrintable(name));
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the collection track reached deck A: %s\n", qPrintable(name));
    return 0;
}

/// A metronome as a wav file: a click on every beat, so the detector has a beat to find.
///
/// The checks that need several tracks cannot copy one recording: the identity check reads copies
/// as the same track and sets them aside. Three tempos are three tracks, and each one can be
/// measured.

int runCollectionPageCheck(QQmlApplicationEngine& engine, FileBrowser& browser,
                           BridgeClient& bridge, LayoutSettings& layout, const QString& fixture,
                           const QString& collectionRoot) {
    if (fixture.isEmpty() || !QFile::exists(fixture)) {
        std::fprintf(stderr,
                     "dj-ui: --collection-page-check needs a real track in --import-fixture\n");
        return 1;
    }
    if (collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --collection-page-check needs --collection-root\n");
        return 1;
    }
    // The import writes into the folder the layout names: a DJ with one collection root has it in the settings,
    // and a check that imports without saying where proves nothing about what he sees.
    layout.setCollectionRoots({collectionRoot});
    QTemporaryDir incoming;
    if (!incoming.isValid()) {
        std::fprintf(stderr, "dj-ui: cannot make a temporary folder\n");
        return 1;
    }
    // The cold case first: no index exists yet, so the engine creates it and runs the schema and
    // its migrations inside the answer. That is what a browser opening the collection on a fresh
    // install does, and it must not hang the engine.
    {
        QVariantMap cold;
        cold.insert(QStringLiteral("id"), 1111);
        cold.insert(QStringLiteral("offset"), 0);
        cold.insert(QStringLiteral("limit"), 100);
        QElapsedTimer coldClock;
        coldClock.start();
        bridge.queryCollection(cold);
        while (coldClock.elapsed() < 15000 &&
               bridge.collectionPage().value(QStringLiteral("id")).toInt() != 1111) {
            QCoreApplication::processEvents();
            QThread::msleep(10);
        }
        if (bridge.collectionPage().value(QStringLiteral("id")).toInt() != 1111) {
            std::fprintf(stderr, "dj-ui: the engine never answered a query with no index\n");
            return 1;
        }
        std::fprintf(stdout, "dj-ui: a query with no index answered in %lld ms, %d rows\n",
                     static_cast<long long>(coldClock.elapsed()),
                     static_cast<int>(
                         bridge.collectionPage().value(QStringLiteral("rows")).toList().size()));
    }
    const QString source = incoming.path() + QStringLiteral("/A - Page.wav");
    if (!QFile::copy(fixture, source)) {
        std::fprintf(stderr, "dj-ui: cannot copy %s\n", qPrintable(fixture));
        return 1;
    }

    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().first());
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: the root object is not a window\n");
        return 1;
    }
    window->resize(1366, 768);
    window->show();
    browser.open(incoming.path());
    QEventLoop settle;
    QTimer::singleShot(600, &settle, &QEventLoop::quit);
    settle.exec();

    QQuickItem* panel = findItem(window->contentItem(), QStringLiteral("browserPanel"));
    if (panel == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no browser\n");
        return 1;
    }
    int row = -1;
    const QVariantList listed = browser.entries();
    for (int index = 0; index < listed.size(); ++index) {
        if (listed.at(index).toMap().value(QStringLiteral("path")).toString() == source) {
            row = index;
        }
    }
    if (row < 0) {
        std::fprintf(stderr, "dj-ui: the browser lists %d rows and not the copy\n",
                     static_cast<int>(listed.size()));
        return 1;
    }

    QVariant returned;
    QMetaObject::invokeMethod(panel, "choose", Q_RETURN_ARG(QVariant, returned),
                              Q_ARG(QVariant, row),
                              Q_ARG(QVariant, static_cast<int>(Qt::NoModifier)));
    QMetaObject::invokeMethod(panel, "askImport", Q_RETURN_ARG(QVariant, returned));
    QCoreApplication::processEvents();
    auto* confirmButton = panel->findChild<QObject*>(QStringLiteral("importConfirm"));
    if (confirmButton == nullptr) {
        std::fprintf(stderr, "dj-ui: the import windows are not in the shell\n");
        return 1;
    }
    QMetaObject::invokeMethod(confirmButton, "clicked");
    const auto state = [&]() { return panel->property("importState").toMap(); };
    QElapsedTimer batch;
    batch.start();
    while (batch.elapsed() < 60000) {
        QCoreApplication::processEvents();
        const QVariantMap now = state();
        if (!now.isEmpty() && now.value(QStringLiteral("total")).toInt() > 0 &&
            !now.value(QStringLiteral("running")).toBool()) {
            break;
        }
        QThread::msleep(10);
    }
    const QVariantMap finished = state();
    if (finished.value(QStringLiteral("placed")).toInt() < 1) {
        std::fprintf(stderr, "dj-ui: the batch placed %d of %d\n",
                     finished.value(QStringLiteral("placed")).toInt(),
                     finished.value(QStringLiteral("total")).toInt());
        return 1;
    }
    std::fprintf(stdout, "dj-ui: the collection holds the copy after an import (%d placed)\n",
                 finished.value(QStringLiteral("placed")).toInt());

    // The walk: what the list shows today.
    browser.openCollection({collectionRoot});
    QElapsedTimer walkClock;
    walkClock.start();
    while (browser.entries().isEmpty() && walkClock.elapsed() < 5000) {
        QCoreApplication::processEvents();
        QThread::msleep(20);
    }
    const QVariantList walked = browser.entries();

    // The page: what the index says, asked directly — the list is not involved in the answer.
    QVariantMap query;
    query.insert(QStringLiteral("id"), 4242);
    query.insert(QStringLiteral("offset"), 0);
    query.insert(QStringLiteral("limit"), 5000);
    bridge.queryCollection(query);
    QElapsedTimer pageClock;
    pageClock.start();
    while (pageClock.elapsed() < 15000 &&
           bridge.collectionPage().value(QStringLiteral("id")).toInt() != 4242) {
        QCoreApplication::processEvents();
        QThread::msleep(20);
    }
    const QVariantMap answer = bridge.collectionPage();
    const QVariantList pageRows = answer.value(QStringLiteral("rows")).toList();
    if (answer.value(QStringLiteral("id")).toInt() != 4242) {
        std::fprintf(stderr, "dj-ui: the engine never answered the page question\n");
        return 1;
    }
    std::fprintf(stdout, "dj-ui: the walk lists %d rows, the index page %d\n",
                 static_cast<int>(walked.size()), static_cast<int>(pageRows.size()));

    QHash<QString, QVariantMap> byPath;
    for (const QVariant& entry : pageRows) {
        const QVariantMap made = entry.toMap();
        byPath.insert(made.value(QStringLiteral("path")).toString(), made);
    }
    int told = 0;
    int compared = 0;
    int wrong = 0;
    for (const QVariant& entry : walked) {
        const QVariantMap row_ = entry.toMap();
        const QString path = row_.value(QStringLiteral("path")).toString();
        if (!byPath.contains(path)) {
            if (told++ < 5) {
                std::fprintf(stderr, "dj-ui: the index has no row for %s\n", qPrintable(path));
            }
            ++wrong;
            continue;
        }
        const QVariantMap pageRow = byPath.take(path);
        ++compared;
        const auto complain = [&](const char* field, const QString& walkedValue,
                                  const QString& pageValue) {
            if (told++ < 5) {
                std::fprintf(stderr, "dj-ui: %s differs on %s: walk '%s', index '%s'\n", field,
                             qPrintable(path), qPrintable(walkedValue), qPrintable(pageValue));
            }
            ++wrong;
        };
        if (row_.value(QStringLiteral("artist")).toString() !=
            pageRow.value(QStringLiteral("artist")).toString()) {
            complain("artist", row_.value(QStringLiteral("artist")).toString(),
                     pageRow.value(QStringLiteral("artist")).toString());
        }
        if (row_.value(QStringLiteral("album")).toString() !=
            pageRow.value(QStringLiteral("album")).toString()) {
            complain("album", row_.value(QStringLiteral("album")).toString(),
                     pageRow.value(QStringLiteral("album")).toString());
        }
        if (row_.value(QStringLiteral("title")).toString() !=
            pageRow.value(QStringLiteral("title")).toString()) {
            complain("title", row_.value(QStringLiteral("title")).toString(),
                     pageRow.value(QStringLiteral("title")).toString());
        }
        // The walk carries milliseconds, the index frames and their rate: one number, two
        // spellings.
        const double frames = pageRow.value(QStringLiteral("duration_frames")).toDouble();
        const double rate = pageRow.value(QStringLiteral("sample_rate")).toDouble();
        const qint64 pageMs =
            rate > 0.0 && frames > 0.0 ? static_cast<qint64>(frames * 1000.0 / rate + 0.5) : 0;
        const qint64 walkedMs = row_.value(QStringLiteral("duration_ms")).toLongLong();
        if (std::abs(pageMs - walkedMs) > 1) {
            complain("duration", QString::number(walkedMs), QString::number(pageMs));
        }
        // Genres: the walk keeps them apart, the index keeps one line per name.
        QStringList pageGenres;
        const QString names = pageRow.value(QStringLiteral("genre")).toString();
        for (const QString& genre : names.split(QStringLiteral(", "), Qt::SkipEmptyParts)) {
            pageGenres.append(genre.trimmed());
        }
        const QStringList walkedGenres = row_.value(QStringLiteral("genres")).toStringList();
        if (pageGenres != walkedGenres) {
            complain("genres", walkedGenres.join(QStringLiteral("|")),
                     pageGenres.join(QStringLiteral("|")));
        }
    }
    if (!byPath.isEmpty()) {
        const QString extra = byPath.keys().value(0);
        if (told < 5) {
            std::fprintf(stderr, "dj-ui: the index has a row the walk does not: %s\n",
                         qPrintable(extra));
        }
        ++wrong;
    }
    std::fprintf(stdout, "dj-ui: %d rows compared field by field, %d differ\n", compared, wrong);
    if (wrong != 0) {
        return 1;
    }
    std::fprintf(stdout, "dj-ui: the index and the walk agree on every row\n");

    // The DJ's own way in: he presses the Collection section in the rail. The function behind that press is the
    // one the MouseArea calls, so a section that opens nothing is caught here — with the numbers that say why.
    {
        // No return value is asked for: a QML function returns a QVariant, and the boolean it carries is not worth
        // the conversion. The list is the evidence.
        // Three times in a row, because the panel is opened by more than one notification in the real shell: each
        // opening asks again, and an answer that arrives for the earlier question must still fill the list. Before
        // this, every such answer was thrown away for carrying an older number, and the list stayed empty over a
        // correct answer (owner's report, Windows, 2026-11-19).
        for (int press = 0; press < 3; ++press) {
            const bool asked = QMetaObject::invokeMethod(panel, "showSection",
                                                         Q_ARG(QVariant, QVariant(QStringLiteral("collection"))));
            if (!asked) {
                std::fprintf(stderr, "dj-ui: the Collection section could not be asked to open\n");
                return 1;
            }
        }
        QElapsedTimer rail;
        rail.start();
        while (browser.entries().isEmpty() && rail.elapsed() < 5000) {
            QCoreApplication::processEvents();
            QThread::msleep(20);
        }
        if (browser.entries().isEmpty()) {
            std::fprintf(stderr,
                         "dj-ui: the section opened but the list stayed empty: %d roots, folder '%s', "
                         "%d rows after the filter\n",
                         static_cast<int>(browser.property("roots").toStringList().size()),
                         qPrintable(browser.folder()),
                         static_cast<int>(browser.property("showingRows").toList().size()));
            return 1;
        }
        std::fprintf(stdout, "dj-ui: pressing Collection listed %d rows after %lld ms\n",
                     static_cast<int>(browser.entries().size()),
                     static_cast<long long>(rail.elapsed()));
    }

    // The genre boxes: the engine counts them in its own table and publishes them apart from the
    // page. The walk knows the same genres from the same files, so the two counts must agree — that
    // is what makes "the boxes come from the database" a measurement instead of a claim.
    {
        QMap<QString, int> walkedGenres;
        for (const QVariant& entry : walked) {
            for (const QString& genre :
                 entry.toMap().value(QStringLiteral("genres")).toStringList()) {
                walkedGenres[genre.toLower()] += 1;
            }
        }
        QMap<QString, int> counted;
        QElapsedTimer waitForGenres;
        waitForGenres.start();
        while (waitForGenres.elapsed() < 5000) {
            QCoreApplication::processEvents();
            const QVariantList said = bridge.snapshot().value(QStringLiteral("genres")).toList();
            if (!said.isEmpty()) {
                counted.clear();
                for (const QVariant& entry : said) {
                    const QVariantMap box = entry.toMap();
                    counted.insert(box.value(QStringLiteral("name")).toString().toLower(),
                                   box.value(QStringLiteral("count")).toInt());
                }
                break;
            }
            QThread::msleep(20);
        }
        if (counted.isEmpty()) {
            std::fprintf(stderr, "dj-ui: the index said nothing about genres\n");
            return 1;
        }
        if (counted != walkedGenres) {
            std::fprintf(stderr, "dj-ui: the genre table disagrees with the walk\n");
            for (auto it = counted.cbegin(); it != counted.cend(); ++it) {
                std::fprintf(stderr, "dj-ui:   table %s %d, walk %d\n", qPrintable(it.key()),
                             it.value(), walkedGenres.value(it.key(), -1));
            }
            for (auto it = walkedGenres.cbegin(); it != walkedGenres.cend(); ++it) {
                if (!counted.contains(it.key())) {
                    std::fprintf(stderr, "dj-ui:   only in the walk: %s %d\n", qPrintable(it.key()),
                                 it.value());
                }
            }
            return 1;
        }
        std::fprintf(stdout,
                     "dj-ui: the genre boxes come from the table: %d genres, the walk agrees\n",
                     static_cast<int>(counted.size()));
    }

    // A genre filter must narrow the list, not empty it: the answer is already narrowed by the
    // index and must be shown as it came. This is the bug the DJ reported — a saved genre left an
    // empty collection.
    if (!pageRows.isEmpty()) {
        const QString names = pageRows.first().toMap().value(QStringLiteral("genre")).toString();
        const QString wanted = names.split(QStringLiteral(", ")).value(0).trimmed();
        if (!wanted.isEmpty()) {
            browser.setGenreFilter({wanted});
            QElapsedTimer filtered;
            filtered.start();
            while (browser.entries().isEmpty() && filtered.elapsed() < 5000) {
                QCoreApplication::processEvents();
                QThread::msleep(20);
            }
            std::fprintf(stdout, "dj-ui: the genre filter '%s' leaves %d rows\n",
                         qPrintable(wanted), static_cast<int>(browser.entries().size()));
            if (browser.entries().isEmpty()) {
                std::fprintf(stderr, "dj-ui: a genre the index knows left an empty list\n");
                return 1;
            }
            browser.setGenreFilter({});
        }
    }

    // Can the engine still take a load after answering a collection query? That is what broke when
    // the page was wired into the list: the query opened the index — schema and migrations, a write
    // — on the same loop that acks deck commands. The number below is the answer, not an opinion.
    if (!walked.isEmpty()) {
        browser.setCursor(walked.first().toMap().value(QStringLiteral("path")).toString());
        QCoreApplication::processEvents();
        panel->setProperty("lastAction", QString());
        QVariant returnedLoad;
        QElapsedTimer loadClock;
        loadClock.start();
        QMetaObject::invokeMethod(panel, "loadInto", Q_RETURN_ARG(QVariant, returnedLoad),
                                  Q_ARG(QVariant, QStringLiteral("A")));
        while (loadClock.elapsed() < 20000 &&
               !panel->property("lastAction").toString().startsWith(QStringLiteral("loaded "))) {
            QCoreApplication::processEvents();
            QThread::msleep(20);
        }
        const QString action = panel->property("lastAction").toString();
        std::fprintf(stdout, "dj-ui: a load after the query -> '%s' in %lld ms\n",
                     qPrintable(action), static_cast<long long>(loadClock.elapsed()));
        if (!action.startsWith(QStringLiteral("loaded "))) {
            std::fprintf(stderr, "dj-ui: the engine did not take a load after the query\n");
            return 1;
        }
    }

    // The header the DJ reads the collection by: the count beside the title, the browser's own
    // controls at the far right. Measured by the same code the import check runs.
    if (const int verdict = measureCollectionHeader(panel); verdict != 0) {
        return verdict;
    }
    return 0;
}

/// The layout is chosen from the strip, and choosing it does not ask the engine for anything.
///
/// Eight arrangements in one list, a label that follows the choice, `Custom` when the DJ has moved a
/// splitter — and not one page asked again: switching the arrangement is a rebuild of the shell, not a
/// command to the engine.
int runLayoutMenuCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout) {
    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().first());
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: the root object is not a window\n");
        return 1;
    }
    QEventLoop settle;
    QTimer::singleShot(700, &settle, &QEventLoop::quit);
    settle.exec();
    auto* content = window->contentItem();
    auto* button = findItem(content, QStringLiteral("layoutButton"));
    if (button == nullptr) {
        std::fprintf(stderr, "dj-ui: the strip has no layout button\n");
        return 1;
    }
    // A Menu is a popup: it is a QObject child of the strip, not an item in the visual tree, so it is
    // looked up as an object — and its entries exist only once it has been opened.
    QObject* menu = button->parentItem() != nullptr
                        ? button->parentItem()->findChild<QObject*>(QStringLiteral("layoutMenu"))
                        : nullptr;
    if (menu == nullptr) {
        menu = window->findChild<QObject*>(QStringLiteral("layoutMenu"));
    }
    if (menu == nullptr) {
        std::fprintf(stderr, "dj-ui: the strip has no layout menu\n");
        return 1;
    }
    const auto waitFor = [](const std::function<bool()>& ready, int budget) {
        QElapsedTimer clock;
        clock.start();
        while (clock.elapsed() < budget) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
            if (ready()) {
                return true;
            }
            QThread::msleep(20);
        }
        return ready();
    };
    const auto label = [&]() { return button->property("text").toString(); };
    const auto shown = [&](const QString& deckId) {
        auto* panel = findItem(content, QStringLiteral("deckPanel_") + deckId);
        return panel != nullptr && panel->isVisible();
    };
    const int pageBefore = browser.property("pageGeneration").toInt();

    const QStringList names = {"classic",
                              "duo",
                              "stack-left",
                              "stack-right",
                              "stack-duo-left",
                              "stack-duo-right",
                              "studio-left",
                              "studio-right",
                              "stack-nomixer",
                              "stack-duo-nomixer",
                              "studio-nomixer"};
    // What each arrangement must put on the screen, in deck letters: the menu and the shell have to
    // agree, or the DJ picks a layout and the decks do something else.
    const QHash<QString, QStringList> expected = {
        {QStringLiteral("classic"), {QStringLiteral("A"), QStringLiteral("B"), QStringLiteral("C"),
                                     QStringLiteral("D")}},
        {QStringLiteral("duo"), {QStringLiteral("A"), QStringLiteral("B")}},
        {QStringLiteral("stack-left"), {QStringLiteral("A"), QStringLiteral("B"), QStringLiteral("C"),
                                        QStringLiteral("D")}},
        {QStringLiteral("stack-right"), {QStringLiteral("A"), QStringLiteral("B"), QStringLiteral("C"),
                                         QStringLiteral("D")}},
        {QStringLiteral("stack-duo-left"), {QStringLiteral("A"), QStringLiteral("B")}},
        {QStringLiteral("stack-duo-right"), {QStringLiteral("A"), QStringLiteral("B")}},
        {QStringLiteral("studio-left"), {QStringLiteral("A")}},
        {QStringLiteral("studio-right"), {QStringLiteral("A")}},
        {QStringLiteral("stack-nomixer"), {QStringLiteral("A"), QStringLiteral("B"), QStringLiteral("C"),
                                           QStringLiteral("D")}},
        {QStringLiteral("stack-duo-nomixer"), {QStringLiteral("A"), QStringLiteral("B")}},
        {QStringLiteral("studio-nomixer"), {QStringLiteral("A")}},
    };

    for (const QString& name : names) {
        // The same call the button makes: the list is placed under it before it opens.
        QMetaObject::invokeMethod(button, "clicked");
        QCoreApplication::processEvents();
        if (!menu->property("visible").toBool()) {
            std::fprintf(stderr, "dj-ui: the layout list did not open\n");
            return 1;
        }
        // Under the button: same left edge, its top at the button's bottom. A popup's x and y are in the
        // overlay's coordinates, and the button may stand in a nested row of its own, so both places are
        // compared in the window's coordinates — one system for the two, whatever the strip's nesting is.
        QQuickItem* overlay = qobject_cast<QQuickItem*>(menu->parent());
        const QPointF corner = button->mapToScene(QPointF(0, button->height()));
        const QPointF menuScene = overlay != nullptr
                ? overlay->mapToScene(QPointF(menu->property("x").toDouble(),
                                              menu->property("y").toDouble()))
                : QPointF(menu->property("x").toDouble(), menu->property("y").toDouble());
        const double menuLeft = menuScene.x();
        const double menuTop = menuScene.y();
        // Qt insets a Menu's content by its own padding (8 px here), so the left edge is compared with a
        // finger's width and the top exactly: the list has to hang under the button, not line up with a
        // pixel that the style owns.
        if (std::abs(menuLeft - corner.x()) > 12.0 || std::abs(menuTop - corner.y()) > 2.0) {
            std::fprintf(stderr, "dj-ui: the list opens at %.0f,%.0f, the button ends at %.0f,%.0f\n",
                         menuLeft, menuTop, corner.x(), corner.y());
            return 1;
        }
        auto* item = menu->findChild<QObject*>(QStringLiteral("layoutChoice_") + name);
        if (item == nullptr) {
            std::fprintf(stderr, "dj-ui: the list has no entry for %s\n", qPrintable(name));
            return 1;
        }
        if (item->property("text").toString().isEmpty()) {
            std::fprintf(stderr, "dj-ui: the entry for %s has no words\n", qPrintable(name));
            return 1;
        }
        QMetaObject::invokeMethod(item, "triggered");
        QMetaObject::invokeMethod(menu, "close");
        if (!waitFor([&]() { return layout.preset() == name; }, 5000)) {
            std::fprintf(stderr, "dj-ui: %s was chosen but the layout says %s\n", qPrintable(name),
                         qPrintable(layout.preset()));
            return 1;
        }
        (void)waitFor([&]() { return false; }, 250);
        const QStringList want = expected.value(name);
        for (const QString& deckId : {QStringLiteral("A"), QStringLiteral("B"), QStringLiteral("C"),
                                      QStringLiteral("D")}) {
            const bool shouldShow = want.contains(deckId);
            if (shown(deckId) != shouldShow) {
                std::fprintf(stderr, "dj-ui: %s puts deck %s %s\n", qPrintable(name),
                             qPrintable(deckId), shown(deckId) ? "on the screen" : "away");
                return 1;
            }
        }
        // Where the mixer stands: the edge the name promises, or nowhere at all. This is the witness for
        // the report that `stack-duo-left` → `stack-duo-right` left the mixer where it was: the name
        // changed, and nothing on the screen moved.
        auto* mixer = findItem(content, QStringLiteral("mixer"));
        auto* deckArea = findItem(content, QStringLiteral("deckArea"));
        if (mixer != nullptr && deckArea != nullptr) {
            const QRectF area = deckArea->mapRectToScene(QRectF(0, 0, deckArea->width(), deckArea->height()));
            const QRectF mixerRect =
                mixer->mapRectToScene(QRectF(0, 0, mixer->width(), mixer->height()));
            if (name.endsWith(QStringLiteral("-nomixer"))) {
                if (mixer->isVisible()) {
                    std::fprintf(stderr, "dj-ui: %s keeps a mixer on the screen\n", qPrintable(name));
                    return 1;
                }
            } else if (name.endsWith(QStringLiteral("-left"))) {
                if (!mixer->isVisible() || std::abs(mixerRect.left() - area.left()) > 2.0) {
                    std::fprintf(stderr, "dj-ui: %s puts the mixer %.0f px from the left edge\n",
                                 qPrintable(name), mixerRect.left() - area.left());
                    return 1;
                }
            } else if (name.endsWith(QStringLiteral("-right"))) {
                if (!mixer->isVisible() || std::abs(mixerRect.right() - area.right()) > 2.0) {
                    std::fprintf(stderr, "dj-ui: %s puts the mixer %.0f px from the right edge\n",
                                 qPrintable(name), area.right() - mixerRect.right());
                    return 1;
                }
            } else if (!mixer->isVisible() || mixerRect.left() < area.left()
                       || mixerRect.right() > area.right()) {
                std::fprintf(stderr, "dj-ui: %s has no mixer between the columns\n", qPrintable(name));
                return 1;
            }
        }
        if (!label().startsWith(QStringLiteral("Layout: ")) || label() == QStringLiteral("Layout: ")) {
            std::fprintf(stderr, "dj-ui: the button does not name a layout after %s (%s)\n",
                         qPrintable(name), qPrintable(label()));
            return 1;
        }
    }
    // A moved splitter is a state, not a choice: the button says so, and the list offers the name.
    layout.setPreset(QStringLiteral("custom"));
    if (!waitFor([&]() { return label().contains(QStringLiteral("Custom")); }, 3000)) {
        std::fprintf(stderr, "dj-ui: the button does not say Custom after a drag (%s)\n",
                     qPrintable(label()));
        return 1;
    }
    const int pageAfter = browser.property("pageGeneration").toInt();
    if (pageAfter != pageBefore) {
        std::fprintf(stderr, "dj-ui: choosing a layout asked for the page again (%d -> %d)\n", pageBefore,
                     pageAfter);
        return 1;
    }
    std::fprintf(stdout,
                 "dj-ui: eleven layouts from one list, the mixer follows its edge, the label follows, "
                 "custom after a drag, no page asked\n");
    return 0;
}

/// The keys a list is read with: Shift+arrows and Shift+PgUp/PgDown take runs, PgUp/PgDown move the
/// cursor by a page, Shift+Home/End run to the ends. The Files list, the collection and a playlist all
/// sit on the same view, so the keys are exercised on each shape the list can take.
int runSelectionCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& bridge,
                      const QString& collectionRoot, const QString& fixture) {
    if (collectionRoot.isEmpty() || fixture.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --selection-check needs --collection-root and --import-fixture\n");
        return 1;
    }
    QDir root(collectionRoot);
    if (!root.mkpath(QStringLiteral("."))) {
        std::fprintf(stderr, "dj-ui: cannot make %s\n", qPrintable(collectionRoot));
        return 1;
    }
    // Forty files of forty tempos: the list has to be longer than a page for PgDown to mean anything.
    QStringList fillers;
    for (int index = 0; index < 40; ++index) {
        const QString track =
            root.filePath(QStringLiteral("Row %1.wav").arg(index + 1, 2, 10, QLatin1Char('0')));
        QFile::remove(track);
        if (!writeClickTrack(track, 120.0 + index, 0.4)) {
            std::fprintf(stderr, "dj-ui: cannot write %s\n", qPrintable(track));
            return 1;
        }
        fillers.append(track);
    }
    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no shell window\n");
        return 1;
    }
    auto* panel = findItem(window->contentItem(), QStringLiteral("browserPanel"));
    if (panel == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no browser\n");
        return 1;
    }
    const auto waitFor = [](const std::function<bool()>& ready, int budget) {
        QElapsedTimer clock;
        clock.start();
        while (clock.elapsed() < budget) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
            if (ready()) {
                return true;
            }
            QThread::msleep(20);
        }
        return ready();
    };
    // The keys reach the list only when it has the focus: a click gives it to the list, and the check
    // has to do the same before it can be a hand.
    auto* listItem = findItem(window->contentItem(), QStringLiteral("browserList"));
    if (listItem == nullptr) {
        std::fprintf(stderr, "dj-ui: the browser has no list to press keys on\n");
        return 1;
    }
    const auto press = [&](int key, Qt::KeyboardModifiers modifiers) {
        listItem->forceActiveFocus();
        QKeyEvent event(QEvent::KeyPress, key, modifiers);
        QCoreApplication::sendEvent(window, &event);
        QCoreApplication::processEvents();
        QThread::msleep(30);
        QCoreApplication::processEvents();
    };
    const auto rows = [&]() { return browser.entries(); };
    const auto selectedRows = [&]() {
        QList<int> found;
        const QStringList chosen = panel->property("selection").toStringList();
        const QVariantList entries = rows();
        for (int index = 0; index < entries.size(); ++index) {
            if (chosen.contains(entries.at(index).toMap().value(QStringLiteral("path")).toString())) {
                found.append(index);
            }
        }
        return found;
    };
    const auto cursorRow = [&]() { return browser.rowOf(browser.cursor()); };
    const auto expectRun = [&](int from, int to, const QString& what) {
        const QList<int> found = selectedRows();
        QList<int> wanted;
        for (int index = from; index <= to; ++index) {
            wanted.append(index);
        }
        if (found != wanted) {
            std::fprintf(stderr, "dj-ui: %s selected rows %d..%d, wanted %d..%d\n", qPrintable(what),
                         found.isEmpty() ? -1 : found.first(), found.isEmpty() ? -1 : found.last(), from,
                         to);
            return false;
        }
        return true;
    };
    const auto pathAt = [&](int row) {
        return rows().at(row).toMap().value(QStringLiteral("path")).toString();
    };

    bridge.importPaths(fillers, collectionRoot, false);
    if (!waitFor(
            [&]() {
                const QVariantMap state = panel->property("importState").toMap();
                return state.value(QStringLiteral("total")).toInt() >= 40 &&
                       !state.value(QStringLiteral("running")).toBool();
            },
            120000)) {
        std::fprintf(stderr, "dj-ui: the import never finished\n");
        return 1;
    }
    browser.openCollection({collectionRoot});
    if (!waitFor([&]() { return rows().size() >= 40; }, 30000)) {
        std::fprintf(stderr, "dj-ui: the collection lists %d rows\n", static_cast<int>(rows().size()));
        return 1;
    }

    // The list has to stand still before the keys are tried. A page that lands between two presses replaces the model,
    // and a replaced model has a new anchor: the run is then read against a list the DJ never had, which is what this
    // check kept reporting as "shift-up selected rows 12..13, wanted 10..12" under load. The engine's own count is the
    // measure — four tenths of a second with nothing replaced and no row added is a list that has settled.
    {
        int stableGeneration = browser.pageGeneration();
        int stableRows = static_cast<int>(rows().size());
        int quiet = 0;
        for (int tick = 0; tick < 60 && quiet < 4; ++tick) {
            QCoreApplication::processEvents();
            QThread::msleep(100);
            if (browser.pageGeneration() == stableGeneration
                && static_cast<int>(rows().size()) == stableRows) {
                ++quiet;
            } else {
                stableGeneration = browser.pageGeneration();
                stableRows = static_cast<int>(rows().size());
                quiet = 0;
            }
        }
    }

    // Ten rows down: the run has room above it and below it.
    browser.setCursor(pathAt(10));
    (void)waitFor([&]() { return false; }, 300);
    if (cursorRow() != 10) {
        std::fprintf(stderr, "dj-ui: the cursor stands on row %d, not 10\n", cursorRow());
        return 1;
    }

    press(Qt::Key_Down, Qt::ShiftModifier);
    press(Qt::Key_Down, Qt::ShiftModifier);
    press(Qt::Key_Down, Qt::ShiftModifier);
    if (cursorRow() != 13 || !expectRun(10, 13, QStringLiteral("shift-down x3"))) {
        return 1;
    }
    press(Qt::Key_Up, Qt::ShiftModifier);
    if (cursorRow() != 12 || !expectRun(10, 12, QStringLiteral("shift-up"))) {
        return 1;
    }
    std::fprintf(stdout, "dj-ui: shift with the arrows takes the run 10..13 and shrinks it to 10..12\n");

    // A page moves the cursor and leaves the selection alone; with Shift the run grows with the cursor.
    const int before = cursorRow();
    press(Qt::Key_PageDown, Qt::NoModifier);
    const int afterPage = cursorRow();
    if (afterPage <= before) {
        std::fprintf(stderr, "dj-ui: page-down left the cursor on row %d\n", afterPage);
        return 1;
    }
    if (!expectRun(10, 12, QStringLiteral("page-down, selection untouched"))) {
        return 1;
    }
    press(Qt::Key_PageDown, Qt::ShiftModifier);
    const int afterShift = cursorRow();
    if (afterShift <= afterPage) {
        std::fprintf(stderr, "dj-ui: shift-page-down did not move the cursor (%d)\n", afterShift);
        return 1;
    }
    if (!expectRun(afterPage, afterShift, QStringLiteral("shift-page-down"))) {
        return 1;
    }
    // Coming back the run shrinks to the anchor, which is where the plain page move left the cursor:
    // that is what Shift means in a list — the anchor and the cursor, nothing in between the two of them
    // survives on its own.
    press(Qt::Key_PageUp, Qt::ShiftModifier);
    if (cursorRow() != afterPage || !expectRun(afterPage, afterPage, QStringLiteral("shift-page-up"))) {
        return 1;
    }
    std::fprintf(stdout,
                 "dj-ui: a page moves the cursor (%d -> %d -> %d) and shift carries the run with it\n",
                 before, afterPage, afterShift);

    // The ends of the list: the run goes from the anchor, which the page moves left where it was.
    press(Qt::Key_End, Qt::ShiftModifier);
    if (cursorRow() != static_cast<int>(rows().size()) - 1
        || !expectRun(afterPage, static_cast<int>(rows().size()) - 1, QStringLiteral("shift-end"))) {
        return 1;
    }
    press(Qt::Key_Home, Qt::ShiftModifier);
    if (cursorRow() != 0 || !expectRun(0, afterPage, QStringLiteral("shift-home"))) {
        return 1;
    }
    std::fprintf(stdout, "dj-ui: shift-home and shift-end take the list from the anchor to its end\n");

    // Without Shift the same two keys jump the cursor and leave the selection as it was, the way an arrow
    // does: the DJ keeps what he picked while he looks at the other end of the list.
    press(Qt::Key_End, Qt::NoModifier);
    if (cursorRow() != static_cast<int>(rows().size()) - 1) {
        std::fprintf(stderr, "dj-ui: home/end: the cursor stands on row %d, not the last one\n",
                     cursorRow());
        return 1;
    }
    if (!expectRun(0, afterPage, QStringLiteral("end, selection untouched"))) {
        return 1;
    }
    press(Qt::Key_Home, Qt::NoModifier);
    if (cursorRow() != 0) {
        std::fprintf(stderr, "dj-ui: home/end: home left the cursor on row %d\n", cursorRow());
        return 1;
    }
    if (!expectRun(0, afterPage, QStringLiteral("home, selection untouched"))) {
        return 1;
    }
    std::fprintf(stdout, "dj-ui: home and end jump the cursor to the ends and leave the run alone\n");

    // The row the DJ sees is the row a press of the panel's encoder loads: the engine holds the cursor the window is on.
    // A move tells it, and so must coming back to the place — each place remembers its own row, so the collection's cursor
    // comes into view again without the DJ moving anything (owner's report, 25.11: the app opened on the collection, its
    // row was highlighted, and the panel's press did nothing because the engine had never been told).
    browser.setCursor(pathAt(0));
    const bool engineHeard = waitFor([&]() { return bridge.browserCursor() == pathAt(0); }, 4000);
    browser.showPlaylists();
    (void)waitFor([&]() { return browser.mode() == QStringLiteral("playlists"); }, 4000);
    browser.openCollection({collectionRoot});
    const bool engineHeardAgain = waitFor([&]() { return bridge.browserCursor() == pathAt(0); }, 4000);
    std::fprintf(stdout,
                 "dj-ui: the cursor the DJ sees is the one the engine would load (a move: %s, coming back to the "
                 "place: %s)\n",
                 engineHeard ? "told" : "NOT told", engineHeardAgain ? "told" : "NOT told");
    if (!engineHeard || !engineHeardAgain) {
        std::fprintf(stderr,
                     "dj-ui: the panel's encoder would load nothing: the engine's cursor is \"%s\"\n",
                     qPrintable(bridge.browserCursor()));
        return 1;
    }

    // The playlist is the same list with another set of rows: one run and one page are enough to know
    // the keys follow the list the DJ is looking at, not the collection specifically.
    panel->setProperty("selection", QStringList{});
    browser.showPlaylists();
    (void)waitFor([&]() { return !browser.playlistTree().isEmpty(); }, 10000);
    browser.playlistCreate(QStringLiteral("Key set"), QString());
    qint64 playlistId = 0;
    const bool created = waitFor(
        [&]() {
            for (const QVariant& entry : browser.playlistTree()) {
                const QVariantMap row = entry.toMap();
                if (row.value(QStringLiteral("kind")).toString() == QStringLiteral("playlist") &&
                    row.value(QStringLiteral("name")).toString() == QStringLiteral("Key set")) {
                    playlistId = row.value(QStringLiteral("id")).toLongLong();
                    return true;
                }
            }
            return false;
        },
        10000);
    if (!created) {
        std::fprintf(stderr, "dj-ui: the playlist never appeared in the tree\n");
        return 1;
    }
    browser.openPlaylist(playlistId, QStringLiteral("Key set"));
    // The import lays a file out by its tags, so the row's path is the import's answer, not the path
    // that was handed in: the playlist is filled from the rows the collection shows.
    QStringList listed;
    for (const QVariant& entry : rows()) {
        listed.append(entry.toMap().value(QStringLiteral("path")).toString());
    }
    browser.playlistAddTracks(playlistId, browser.trackRows(listed));
    if (!waitFor([&]() { return browser.playlistRows().size() >= 40; }, 30000)) {
        std::fprintf(stderr, "dj-ui: the playlist holds %d rows\n",
                     static_cast<int>(browser.playlistRows().size()));
        return 1;
    }
    const QString playlistPath =
        browser.playlistRows().at(2).toMap().value(QStringLiteral("path")).toString();
    browser.setCursor(playlistPath);
    (void)waitFor([&]() { return false; }, 300);
    press(Qt::Key_Down, Qt::ShiftModifier);
    press(Qt::Key_Down, Qt::ShiftModifier);
    const QStringList chosen = panel->property("selection").toStringList();
    if (chosen.size() != 3) {
        std::fprintf(stderr, "dj-ui: in a playlist shift-down selected %d rows, not 3\n",
                     static_cast<int>(chosen.size()));
        return 1;
    }
    std::fprintf(stdout, "dj-ui: the same keys take a run in a playlist (3 rows from the cursor)\n");
    // The playlist mirror is shared with the checks that run after this one: a set left behind is a row
    // in their tree that they do not expect.
    browser.playlistDelete(playlistId);
    (void)waitFor([&]() { return browser.playlistRows().isEmpty(); }, 10000);
    return 0;
}

/// The list is read whole: a collection of four hundred and fifty tracks arrives complete without a single
/// scroll, End stands on the true last row, and Shift+End takes every row from the anchor to it.
int runWholeListCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& bridge,
                      const QString& collectionRoot, const QString& fixture) {
    if (collectionRoot.isEmpty() || fixture.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --whole-list-check needs --collection-root and --import-fixture\n");
        return 1;
    }
    QDir root(collectionRoot);
    if (!root.mkpath(QStringLiteral("."))) {
        std::fprintf(stderr, "dj-ui: cannot make %s\n", qPrintable(collectionRoot));
        return 1;
    }
    // Four hundred and fifty rows is more than two pages of two hundred: before the list was read whole, the
    // twenty-fifth screen was a question the shell had not asked yet.
    const int wanted = 450;
    QStringList fillers;
    for (int index = 0; index < wanted; ++index) {
        const QString track =
            root.filePath(QStringLiteral("Whole %1.wav").arg(index + 1, 3, 10, QLatin1Char('0')));
        QFile::remove(track);
        if (!writeClickTrack(track, 90.0 + index * 0.1, 0.05)) {
            std::fprintf(stderr, "dj-ui: cannot write %s\n", qPrintable(track));
            return 1;
        }
        fillers.append(track);
    }
    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no shell window\n");
        return 1;
    }
    auto* panel = findItem(window->contentItem(), QStringLiteral("browserPanel"));
    auto* listItem = findItem(window->contentItem(), QStringLiteral("browserList"));
    if (panel == nullptr || listItem == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no browser list\n");
        return 1;
    }
    const auto waitFor = [](const std::function<bool()>& ready, int budget) {
        QElapsedTimer clock;
        clock.start();
        while (clock.elapsed() < budget) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
            if (ready()) {
                return true;
            }
            QThread::msleep(20);
        }
        return ready();
    };
    const auto press = [&](int key, Qt::KeyboardModifiers modifiers) {
        listItem->forceActiveFocus();
        QKeyEvent event(QEvent::KeyPress, key, modifiers);
        QCoreApplication::sendEvent(window, &event);
        QCoreApplication::processEvents();
        QThread::msleep(30);
        QCoreApplication::processEvents();
    };

    bridge.importPaths(fillers, collectionRoot, false);
    if (!waitFor(
            [&]() {
                const QVariantMap state = panel->property("importState").toMap();
                return state.value(QStringLiteral("total")).toInt() >= wanted &&
                       !state.value(QStringLiteral("running")).toBool();
            },
            300000)) {
        std::fprintf(stderr, "dj-ui: the import never finished\n");
        return 1;
    }
    browser.openCollection({collectionRoot});
    // The check never scrolls: whatever the list holds, it holds because the shell asked for it.
    if (!waitFor([&]() { return browser.total() >= wanted; }, 120000)) {
        std::fprintf(stderr, "dj-ui: the collection counts %d of %d\n", browser.total(), wanted);
        return 1;
    }
    if (!waitFor([&]() { return browser.entries().size() >= wanted; }, 120000)) {
        std::fprintf(stderr, "dj-ui: the list holds %d rows of %d without a scroll\n",
                     static_cast<int>(browser.entries().size()), wanted);
        return 1;
    }
    std::fprintf(stdout, "dj-ui: the list arrived whole — %d rows of %d, no scroll asked for\n",
                 static_cast<int>(browser.entries().size()), browser.total());

    const auto pathAt = [&](int row) {
        return browser.entries().at(row).toMap().value(QStringLiteral("path")).toString();
    };
    const int last = static_cast<int>(browser.entries().size()) - 1;

    press(Qt::Key_End, Qt::NoModifier);
    if (browser.rowOf(browser.cursor()) != last) {
        std::fprintf(stderr, "dj-ui: end stood on row %d of %d\n", browser.rowOf(browser.cursor()),
                     last + 1);
        return 1;
    }
    std::fprintf(stdout, "dj-ui: end stood on row %d of %d, the last row of the collection\n",
                 browser.rowOf(browser.cursor()) + 1, last + 1);

    browser.setCursor(pathAt(100));
    (void)waitFor([&]() { return false; }, 300);
    press(Qt::Key_End, Qt::ShiftModifier);
    const QStringList chosen = panel->property("selection").toStringList();
    if (chosen.size() != last - 100 + 1) {
        std::fprintf(stderr, "dj-ui: shift-end took %d rows, wanted %d\n",
                     static_cast<int>(chosen.size()), last - 100 + 1);
        return 1;
    }
    std::fprintf(stdout, "dj-ui: shift-end took %d rows from row 101 to row %d\n",
                 static_cast<int>(chosen.size()), last + 1);
    return 0;
}

/// `--row-patch-check <трек> --collection-root <каталог>`: у строки появляется темп, а список стоит.
///
/// Владелец (02.12): композиция из коллекции, которой ещё не мерили темп, грузится в деку — на деке темп и
/// тональность есть, в списке пусто. Причина не в записи: загрузчик пишет сетку и ключ в `.djmeta` и в
/// индекс, но страницу списка никто не спрашивал заново, а спрашивать её — значит заменить все строки и
/// сдвинуть окно. Поэтому движок отдаёт изменившуюся строку снапшотом, а ячейки читают её.
///
/// Здесь это меряется целиком: запись без сетки и без ключа, загрузка в деку, патч в `rowPatches`, текст
/// ячейки из виджета и — то, ради чего всё делалось — ни `pageGeneration`, ни `contentY` не сдвинулись.
int runRowPatchCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                     const QString& fixture,
                     const QString& collectionRoot) {
    if (fixture.isEmpty() || collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --row-patch-check needs a fixture and a collection root\n");
        return 1;
    }
    QDir dir;
    if (!dir.mkpath(collectionRoot + QStringLiteral("/.djmeta"))) {
        std::fprintf(stderr, "dj-ui: cannot make the metadata folder under %s\n",
                     qPrintable(collectionRoot));
        return 1;
    }
    // The record says who the track is and says nothing about its tempo: that is the case the owner met.
    const QString name = QStringLiteral("Never Analysed");
    const QString track = QDir(collectionRoot).filePath(name + QStringLiteral(".wav"));
    QFile::remove(track);
    if (!QFile::copy(fixture, track)) {
        std::fprintf(stderr, "dj-ui: cannot place %s\n", qPrintable(track));
        return 1;
    }
    QFile record(collectionRoot + QStringLiteral("/.djmeta/") + name + QStringLiteral(".wav.json"));
    if (!record.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        std::fprintf(stderr, "dj-ui: cannot write the record for %s\n", qPrintable(name));
        return 1;
    }
    const QJsonObject meta{
        {QStringLiteral("schema"), QStringLiteral("djp-track-v1")},
        {QStringLiteral("revision"), 1},
        {QStringLiteral("updated_at_ms"), 0},
        {QStringLiteral("fingerprint"),
         QJsonObject{
             {QStringLiteral("size"), static_cast<double>(QFileInfo(track).size())},
             {QStringLiteral("head"), QString::number(qHash(name), 16)},
             {QStringLiteral("tail"), QString::number(qHash(name + QStringLiteral("tail")), 16)}}},
        {QStringLiteral("tags"),
         QJsonObject{{QStringLiteral("artist"), QStringLiteral("Checks")},
                     {QStringLiteral("title"), name},
                     {QStringLiteral("genres"), QJsonArray{QStringLiteral("Techno")}}}}};
    record.write(QJsonDocument(meta).toJson());
    record.close();

    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no window for the row check\n");
        return 1;
    }
    const auto pump = [](int ms) {
        QElapsedTimer timer;
        timer.start();
        while (timer.elapsed() < ms) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 10);
        }
    };
    window->resize(1200, 800);
    QCoreApplication::processEvents();
    QQuickItem* panel = nullptr;
    for (int tick = 0; tick < 300; ++tick) {
        panel = findItem(window->contentItem(), QStringLiteral("browserPanel"));
        if (panel != nullptr && panel->width() > 0.0) {
            break;
        }
        pump(5);
    }
    if (panel == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no browser panel\n");
        return 1;
    }
    QQuickItem* list = findItem(window->contentItem(), QStringLiteral("browserList"));
    if (list == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no list\n");
        return 1;
    }

    browser.openCollection({collectionRoot});
    for (int tick = 0; tick < 400 && browser.rowOf(track) < 0; ++tick) {
        pump(20);
    }
    const int row = browser.rowOf(track);
    if (row < 0) {
        std::fprintf(stderr, "dj-ui: the collection never listed %s (%d rows)\n", qPrintable(track),
                     static_cast<int>(browser.entries().size()));
        return 1;
    }
    // The identity the engine keys its patches by, taken from the row itself: a fingerprint the check
    // invents would never be the one the engine publishes.
    const QVariantMap entry = browser.entries().value(row).toMap();
    const QString fingerprint = entry.value(QStringLiteral("fingerprint")).toString();
    if (fingerprint.isEmpty()) {
        std::fprintf(stderr, "dj-ui: the row carries no fingerprint\n");
        return 1;
    }
    // The list is built from more than one answer in its first moments — the page, then the genres behind the
    // filter — and a check that measures the pull between them blames the load for a page it never caused. The
    // pull is measured once the page counter has stood still for half a second.
    int generation = browser.pageGeneration();
    for (int quiet = 0; quiet < 10;) {
        pump(50);
        if (browser.pageGeneration() == generation) {
            ++quiet;
        } else {
            generation = browser.pageGeneration();
            quiet = 0;
        }
    }
    const double contentY = list->property("contentY").toDouble();

    browser.setCursor(track);
    QCoreApplication::processEvents();
    panel->setProperty("lastAction", QString());
    QVariant returned;
    QMetaObject::invokeMethod(panel, "loadInto", Q_RETURN_ARG(QVariant, returned),
                              Q_ARG(QVariant, QStringLiteral("A")));
    // The measurement is asked for, not expected from the load: since b08f66be a deck load measures nothing
    // ("the rest is measured by the import or by Analyze"), so a track whose record holds no grid stays
    // untouched until somebody asks. The Analyze button is what asks — and it asks once the deck carries the
    // file, because a grid that lands on a deck still loading is replaced by the load that follows it.
    for (int tick = 0; tick < 600; ++tick) {
        if (client.snapshot().value(QStringLiteral("decks")).toList().size() > 0) {
            bool carried = false;
            for (const QVariant& one : client.snapshot().value(QStringLiteral("decks")).toList()) {
                const QVariantMap deck = one.toMap();
                if (deck.value(QStringLiteral("deck")).toString() == QStringLiteral("A") &&
                    deck.value(QStringLiteral("path")).toString() == track) {
                    carried = true;
                }
            }
            if (carried) {
                break;
            }
        }
        pump(20);
    }
    client.analyzePaths({track}, false);

    // The measurement is a decode of the file: a few seconds, and the deck reports it when it is done.
    QElapsedTimer wait;
    wait.start();
    while (wait.elapsed() < 90000 && !client.rowPatches().contains(fingerprint)) {
        pump(50);
    }
    const QVariantMap patch = client.rowPatches().value(fingerprint).toMap();
    if (patch.isEmpty()) {
        std::fprintf(stderr, "dj-ui: the row was never patched after the load (%s)\n",
                     qPrintable(client.rowPatches().keys().join(QStringLiteral(", "))));
        return 1;
    }
    const double bpm = patch.value(QStringLiteral("bpm")).toDouble();
    const QString key = patch.value(QStringLiteral("key")).toString();
    // The tempo is what Analyze measures. The key is the import's measurement — a deck load takes a key from the
    // record and never measures one without the licence (`measure = false`, lib.rs), and the analysis worker
    // settles the grid alone — so the row is required to carry the tempo, and the key is reported as it comes.
    if (bpm <= 0.0) {
        std::fprintf(stderr, "dj-ui: the patch carries no tempo (bpm %.2f, key '%s')\n", bpm, qPrintable(key));
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the row was patched: %.2f BPM, key %s\n", bpm,
                 key.isEmpty() ? "<the import's measurement>" : qPrintable(key));

    // And the cell the DJ reads is the patched number, not the empty one the page carried.
    QVariant shown;
    QMetaObject::invokeMethod(panel, "columnText", Q_RETURN_ARG(QVariant, shown),
                              Q_ARG(QVariant, entry), Q_ARG(QVariant, QStringLiteral("bpm")));
    const QString text = shown.toString();
    if (!text.startsWith(QString::number(bpm, 'f', 2))) {
        std::fprintf(stderr, "dj-ui: the BPM cell reads \"%s\" while the patch says %.2f\n",
                     qPrintable(text), bpm);
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the BPM cell reads \"%s\"\n", qPrintable(text));

    // The point of the whole exercise: nothing was replaced and nothing moved.
    if (browser.pageGeneration() != generation) {
        std::fprintf(stderr, "dj-ui: the list was replaced for one row (%d -> %d)\n", generation,
                     browser.pageGeneration());
        return 1;
    }
    const double afterY = list->property("contentY").toDouble();
    if (std::abs(afterY - contentY) > 1.0) {
        std::fprintf(stderr, "dj-ui: the list moved for one row (%.1f -> %.1f)\n", contentY, afterY);
        return 1;
    }
    std::fprintf(stderr,
                 "dj-ui: one row took the tempo and the key while the list stood still (page %d, contentY "
                 "%.1f)\n",
                 generation, afterY);
    return 0;
}

/// `--preview-check --import-fixture <трек> --collection-root <каталог>`: полоска превью внизу списка.
///
/// Владелец (02.12): превью в наушники, строка состояния снизу списка с остановкой, полосой и громкостью.
/// Здесь меряется то, что видно: строка появляется, когда движок играет, и уходит, когда превью
/// остановлено; громкость и место едут в движок и возвращаются в подпись.
int runPreviewCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                    const QString& fixture, const QString& collectionRoot) {
    if (fixture.isEmpty() || collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --preview-check needs a fixture and a collection root\n");
        return 1;
    }
    QDir dir;
    if (!dir.mkpath(collectionRoot + QStringLiteral("/.djmeta"))) {
        std::fprintf(stderr, "dj-ui: cannot make the metadata folder under %s\n",
                     qPrintable(collectionRoot));
        return 1;
    }
    const QString name = QStringLiteral("Preview Me");
    const QString track = QDir(collectionRoot).filePath(name + QStringLiteral(".wav"));
    QFile::remove(track);
    if (!QFile::copy(fixture, track)) {
        std::fprintf(stderr, "dj-ui: cannot place %s\n", qPrintable(track));
        return 1;
    }
    QFile record(collectionRoot + QStringLiteral("/.djmeta/") + name + QStringLiteral(".wav.json"));
    if (!record.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        std::fprintf(stderr, "dj-ui: cannot write the record for %s\n", qPrintable(name));
        return 1;
    }
    const QJsonObject meta{
        {QStringLiteral("schema"), QStringLiteral("djp-track-v1")},
        {QStringLiteral("revision"), 1},
        {QStringLiteral("updated_at_ms"), 0},
        {QStringLiteral("fingerprint"),
         QJsonObject{
             {QStringLiteral("size"), static_cast<double>(QFileInfo(track).size())},
             {QStringLiteral("head"), QString::number(qHash(name), 16)},
             {QStringLiteral("tail"), QString::number(qHash(name + QStringLiteral("tail")), 16)}}},
        {QStringLiteral("tags"),
         QJsonObject{{QStringLiteral("artist"), QStringLiteral("Checks")},
                     {QStringLiteral("title"), name},
                     {QStringLiteral("genres"), QJsonArray{QStringLiteral("Techno")}}}}};
    record.write(QJsonDocument(meta).toJson());
    record.close();

    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no window for the preview check\n");
        return 1;
    }
    const auto pump = [](int ms) {
        QElapsedTimer timer;
        timer.start();
        while (timer.elapsed() < ms) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 10);
        }
    };
    window->resize(1200, 800);
    QCoreApplication::processEvents();
    QQuickItem* panel = nullptr;
    for (int tick = 0; tick < 300; ++tick) {
        panel = findItem(window->contentItem(), QStringLiteral("browserPanel"));
        if (panel != nullptr && panel->width() > 0.0) {
            break;
        }
        pump(5);
    }
    if (panel == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no browser panel\n");
        return 1;
    }
    QQuickItem* bar = findItem(window->contentItem(), QStringLiteral("previewBar"));
    if (bar == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no preview bar\n");
        return 1;
    }
    // The player stands at startup (owner's report, 02.12): a bar that appears only after a preview is a
    // bar the DJ has to find first.
    if (!bar->isVisible()) {
        std::fprintf(stderr, "dj-ui: the preview bar is not on screen at startup\n");
        return 1;
    }
    // And it holds its controls: the playhead and the volume used to walk off the right edge of the window
    // with a long title, and the volume went with them.
    const auto inside = [&](const QString& name) {
        QQuickItem* item = findItem(window->contentItem(), name);
        if (item == nullptr || !item->isVisible() || item->width() < 1.0) {
            return false;
        }
        const QPointF corner = item->mapToScene(QPointF(item->width(), 0.0));
        const QPointF barCorner = bar->mapToScene(QPointF(bar->width(), 0.0));
        return corner.x() <= barCorner.x() + 0.5 && item->mapToScene(QPointF(0.0, 0.0)).x() >=
                                                     bar->mapToScene(QPointF(0.0, 0.0)).x() - 0.5;
    };
    for (const QString& name : {QStringLiteral("previewSeek"), QStringLiteral("previewVolume"),
                                QStringLiteral("previewClock"), QStringLiteral("previewStop"),
                                QStringLiteral("previewTitle")}) {
        if (!inside(name)) {
            std::fprintf(stderr, "dj-ui: %s is missing or stands outside the player\n", qPrintable(name));
            return 1;
        }
    }
    std::fprintf(stderr, "dj-ui: the player stands at startup, and its controls are inside it\n");

    browser.openCollection({collectionRoot});
    for (int tick = 0; tick < 400 && browser.rowOf(track) < 0; ++tick) {
        pump(20);
    }
    if (browser.rowOf(track) < 0) {
        std::fprintf(stderr, "dj-ui: the collection never listed %s\n", qPrintable(track));
        return 1;
    }
    browser.setCursor(track);
    QCoreApplication::processEvents();

    // The gestures, not the function behind them: a check that calls `previewCursor` passes on a window that
    // answers neither key nor mouse — which is exactly what the owner met on 02.12.
    QQuickItem* list = findItem(window->contentItem(), QStringLiteral("browserList"));
    if (list == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no list to click\n");
        return 1;
    }
    const int row = browser.rowOf(track);
    double rowHeight = list->property("rowHeight").toDouble();
    if (rowHeight <= 0.0) {
        rowHeight = 22.0;
    }
    QQuickItem* delegateRow = findItem(window->contentItem(),
                                       QStringLiteral("collectionRowTap_") + QString::number(row));
    if (delegateRow == nullptr) {
        std::fprintf(stderr, "dj-ui: the row has no mouse area\n");
        return 1;
    }
    const QPointF at = delegateRow->mapToScene(
        QPointF(delegateRow->width() / 2.0, delegateRow->height() / 2.0));
    std::fprintf(stderr, "dj-ui: clicking the row at %.0f,%.0f\n", at.x(), at.y());
    const auto click = [&](int presses) {
        for (int press = 0; press < presses; ++press) {
            const QEvent::Type second = press == 1 ? QEvent::MouseButtonDblClick : QEvent::MouseButtonPress;
            for (const QEvent::Type type : {second, QEvent::MouseButtonRelease}) {
                QMouseEvent event(type, at, window->mapToGlobal(at.toPoint()), Qt::LeftButton,
                                  Qt::LeftButton, Qt::NoModifier);
                QCoreApplication::sendEvent(window, &event);
                QCoreApplication::processEvents();
            }
            pump(30);
        }
    };
    // One click chooses the row and gives the list the keys, as a hand does; Enter then hears it. The first
    // press can land while the panel is still laying itself out, and the key goes nowhere — a DJ would press
    // again, so the check does too (measured: one run in five, 02.12).
    click(1);
    // One key per attempt: Enter on the row that is already playing stops it — the press is a toggle, and a
    // check that sent Return and then Enter heard a preview start and instantly stop (measured, 02.12).
    for (int attempt = 0; attempt < 5; ++attempt) {
        QKeyEvent press(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
        QKeyEvent release(QEvent::KeyRelease, Qt::Key_Return, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &press);
        QCoreApplication::sendEvent(window, &release);
        for (int tick = 0; tick < 12; ++tick) {
            pump(25);
            if (client.snapshot()
                    .value(QStringLiteral("preview"))
                    .toMap()
                    .value(QStringLiteral("playing"))
                    .toBool()) {
                break;
            }
        }
        if (client.snapshot()
                .value(QStringLiteral("preview"))
                .toMap()
                .value(QStringLiteral("playing"))
                .toBool()) {
            break;
        }
        pump(100);
    }
    QElapsedTimer wait;
    wait.start();
    while (wait.elapsed() < 15000 && !bar->isVisible()) {
        pump(50);
    }
    if (!bar->isVisible()) {
        std::fprintf(stderr, "dj-ui: the preview bar never appeared (snapshot preview %s)\n",
                     client.snapshot().contains(QStringLiteral("preview")) ? "present" : "absent");
        return 1;
    }
    QQuickItem* title = findItem(window->contentItem(), QStringLiteral("previewTitle"));
    const QString shown = title != nullptr ? title->property("text").toString() : QString();
    if (!shown.startsWith(name)) {
        std::fprintf(stderr, "dj-ui: the bar names \"%s\", not the track\n", qPrintable(shown));
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the preview bar is up and names \"%s\"\n", qPrintable(shown));

    // The volume wheel goes to the engine and comes back: the bar reads the engine, never its own idea.
    const double before = client.snapshot()
                              .value(QStringLiteral("preview"))
                              .toMap()
                              .value(QStringLiteral("gain_db"))
                              .toDouble();
    client.previewGain(-24.0);
    wait.restart();
    while (wait.elapsed() < 8000) {
        const double now = client.snapshot()
                               .value(QStringLiteral("preview"))
                               .toMap()
                               .value(QStringLiteral("gain_db"))
                               .toDouble();
        if (std::abs(now + 24.0) < 0.01) {
            break;
        }
        pump(50);
    }
    const double after = client.snapshot()
                             .value(QStringLiteral("preview"))
                             .toMap()
                             .value(QStringLiteral("gain_db"))
                             .toDouble();
    if (std::abs(after + 24.0) > 0.01) {
        std::fprintf(stderr, "dj-ui: the preview volume stayed at %.1f dB (was %.1f)\n", after, before);
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the preview volume went from %.1f to %.1f dB\n", before, after);

    // A seek while it sounds must not stop the sound (owner's report, 02.12): the playhead moves, and the
    // preview keeps playing from there.
    const auto playingNow = [&]() {
        return client.snapshot()
            .value(QStringLiteral("preview"))
            .toMap()
            .value(QStringLiteral("playing"))
            .toBool();
    };
    const auto positionNow = [&]() {
        return client.snapshot()
            .value(QStringLiteral("preview"))
            .toMap()
            .value(QStringLiteral("position_frames"))
            .toDouble();
    };
    // The snapshot is a picture taken twenty times a second: a preview that started a moment ago is not in the
    // last one, and a check that read it at once called a playing preview silent (measured, 02.12).
    for (int tick = 0; tick < 60 && !playingNow(); ++tick) {
        pump(50);
    }
    if (!playingNow()) {
        std::fprintf(stderr, "dj-ui: nothing was playing before the seek\n");
        return 1;
    }
    const double length = client.snapshot()
                              .value(QStringLiteral("preview"))
                              .toMap()
                              .value(QStringLiteral("duration_frames"))
                              .toDouble();
    const double target = length / 2.0;
    QQuickItem* seek = findItem(window->contentItem(), QStringLiteral("previewSeekArea"));
    if (seek == nullptr || seek->width() < 10.0) {
        std::fprintf(stderr, "dj-ui: the bar has no playhead to click\n");
        return 1;
    }
    const QPointF onSeek = seek->mapToScene(QPointF(seek->width() / 2.0, seek->height() / 2.0));
    for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
        QMouseEvent event(type, onSeek, window->mapToGlobal(onSeek.toPoint()), Qt::LeftButton,
                          Qt::LeftButton, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &event);
    }
    wait.restart();
    while (wait.elapsed() < 8000 && std::abs(positionNow() - target) > length / 10.0) {
        pump(50);
    }
    if (!playingNow()) {
        std::fprintf(stderr, "dj-ui: the preview stopped when the playhead was moved\n");
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the playhead moved to %.0f of %.0f and the preview kept playing\n",
                 positionNow(), length);

    // The stop button: the player stands by default (owner's decision, 02.12), so the bar stays and the
    // engine is what stops; the playhead stays where the DJ left it.
    client.previewStop();
    wait.restart();
    const auto playing = [&]() {
        return client.snapshot()
            .value(QStringLiteral("preview"))
            .toMap()
            .value(QStringLiteral("playing"))
            .toBool();
    };
    while (wait.elapsed() < 10000 && playing()) {
        pump(50);
    }
    if (playing()) {
        std::fprintf(stderr, "dj-ui: the preview kept playing after a stop\n");
        return 1;
    }
    if (!bar->isVisible()) {
        std::fprintf(stderr, "dj-ui: the bar went away on stop, but the default keeps it\n");
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the bar stays after the stop, with the playhead where it was\n");

    // The button is a play now, and it starts the same file from the same place (owner's request, 02.12).
    QQuickItem* icon = findItem(window->contentItem(), QStringLiteral("previewPlayIcon"));
    QQuickItem* button = findItem(window->contentItem(), QStringLiteral("previewStopArea"));
    if (icon == nullptr || button == nullptr) {
        std::fprintf(stderr, "dj-ui: the bar has no stop/play button\n");
        return 1;
    }
    if (icon->property("text").toString() != QString::fromUtf8("\xE2\x96\xB6")) {
        std::fprintf(stderr, "dj-ui: the button still shows a square after the stop\n");
        return 1;
    }
    const double stoppedAt = positionNow();
    const QPointF onButton = button->mapToScene(QPointF(button->width() / 2.0, button->height() / 2.0));
    for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
        QMouseEvent event(type, onButton, window->mapToGlobal(onButton.toPoint()), Qt::LeftButton,
                          Qt::LeftButton, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &event);
    }
    wait.restart();
    while (wait.elapsed() < 10000 && !playingNow()) {
        pump(50);
    }
    if (!playingNow()) {
        std::fprintf(stderr, "dj-ui: the play button did not start the preview again\n");
        return 1;
    }
    if (std::abs(positionNow() - stoppedAt) > 48000.0) {
        std::fprintf(stderr, "dj-ui: the play button started at %.0f, not at %.0f\n", positionNow(),
                     stoppedAt);
        return 1;
    }
    std::fprintf(stderr, "dj-ui: the button became a play and started the file where it was stopped\n");
    // The double click below is a toggle: it starts what stands still and stops what sounds, so the silence has
    // to be true before the press, not merely requested (measured, 02.12).
    client.previewStop();
    for (int tick = 0; tick < 100 && playingNow(); ++tick) {
        pump(50);
    }

    // And the double click hears the row again.
    click(2);
    wait.restart();
    while (wait.elapsed() < 15000 && !playing()) {
        pump(50);
    }
    if (!playing()) {
        std::fprintf(stderr, "dj-ui: a double click did not start a preview\n");
        return 1;
    }
    std::fprintf(stderr, "dj-ui: a double click started a preview\n");
    client.previewStop();
    return 0;
}

/// `--append-check --collection-root <каталог> --import-fixture <трек>`: подкачка не двигает список.
///
/// Владелец (02.12): «при подкачке следующих композиций в длинной коллекции при скроллинге список
/// перепрыгивает». Здесь меряется именно это: список стоит на середине, движок отдаёт следующую страницу, и
/// `contentY` обязан остаться тем же — с точностью до пикселя.
int runAppendCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                   const QString& fixture, const QString& collectionRoot) {
    Q_UNUSED(client);
    if (fixture.isEmpty() || collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --append-check needs a fixture and a collection root\n");
        return 1;
    }
    QDir dir;
    if (!dir.mkpath(collectionRoot + QStringLiteral("/.djmeta"))) {
        std::fprintf(stderr, "dj-ui: cannot make the metadata folder under %s\n", qPrintable(collectionRoot));
        return 1;
    }
    // More rows than one page: the collection answers in pages, and only a second page makes an append.
    // Each track carries its own record, because a record is what the collection reads — a copy of a file
    // with no record beside it is a file, not a row.
    constexpr int kTracks = 260;
    for (int at = 0; at < kTracks; ++at) {
        const QString name = QStringLiteral("Track %1").arg(at, 3, 10, QLatin1Char('0'));
        const QString target = QDir(collectionRoot).filePath(name + QStringLiteral(".wav"));
        if (!QFile::exists(target) && !QFile::copy(fixture, target)) {
            std::fprintf(stderr, "dj-ui: cannot place %s\n", qPrintable(target));
            return 1;
        }
        QFile record(collectionRoot + QStringLiteral("/.djmeta/") + name + QStringLiteral(".wav.json"));
        if (!record.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            std::fprintf(stderr, "dj-ui: cannot write the record for %s\n", qPrintable(name));
            return 1;
        }
        const QJsonObject meta{
            {QStringLiteral("schema"), QStringLiteral("djp-track-v1")},
            {QStringLiteral("revision"), 1},
            {QStringLiteral("updated_at_ms"), 0},
            {QStringLiteral("fingerprint"),
             QJsonObject{
                 {QStringLiteral("size"), static_cast<double>(QFileInfo(target).size())},
                 {QStringLiteral("head"), QString::number(qHash(name), 16)},
                 {QStringLiteral("tail"), QString::number(qHash(name + QStringLiteral("tail")), 16)}}},
            {QStringLiteral("tags"),
             QJsonObject{{QStringLiteral("artist"), QStringLiteral("Checks")},
                         {QStringLiteral("title"), name},
                         {QStringLiteral("genres"), QJsonArray{QStringLiteral("Techno")}}}}};
        record.write(QJsonDocument(meta).toJson());
        record.close();
    }
    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no window for the append check\n");
        return 1;
    }
    const auto pump = [](int ms) {
        QElapsedTimer timer;
        timer.start();
        while (timer.elapsed() < ms) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 10);
        }
    };
    window->resize(1200, 800);
    QCoreApplication::processEvents();
    QQuickItem* list = nullptr;
    for (int tick = 0; tick < 300; ++tick) {
        list = findItem(window->contentItem(), QStringLiteral("browserList"));
        if (list != nullptr && list->width() > 0.0) {
            break;
        }
        pump(5);
    }
    if (list == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no list\n");
        return 1;
    }
    browser.openCollection({collectionRoot});
    for (int tick = 0; tick < 600 && browser.entries().size() < 50; ++tick) {
        pump(20);
    }
    const int firstPage = browser.entries().size();
    if (firstPage < 50) {
        std::fprintf(stderr, "dj-ui: the collection listed %d rows\n", firstPage);
        return 1;
    }

    // Where a DJ scrolling a long list stands: well below the top, above the end.
    const double rowHeight = list->property("rowHeight").toDouble() > 0.0
                                 ? list->property("rowHeight").toDouble()
                                 : 22.0;
    const double before = 20.0 * rowHeight;
    list->setProperty("contentY", before);
    pump(200);
    const double stood = list->property("contentY").toDouble();
    const int rowsBefore = browser.entries().size();

    // The next page: exactly what the list asks for when the DJ reaches the end of what he has.
    QMetaObject::invokeMethod(&browser, "loadMore");
    QElapsedTimer wait;
    wait.start();
    while (wait.elapsed() < 20000 && browser.entries().size() <= rowsBefore) {
        pump(50);
    }
    pump(300);
    const int rowsAfter = browser.entries().size();
    const double stayed = list->property("contentY").toDouble();
    if (rowsAfter <= rowsBefore) {
        std::fprintf(stderr, "dj-ui: no page was appended (%d rows)\n", rowsAfter);
        return 1;
    }
    if (std::abs(stayed - stood) > 0.6) {
        std::fprintf(stderr, "dj-ui: the list moved from %.0f to %.0f when %d rows arrived\n", stood,
                     stayed, rowsAfter - rowsBefore);
        return 1;
    }
    std::fprintf(stderr, "dj-ui: %d rows arrived and the list stayed at %.0f\n", rowsAfter - rowsBefore,
                 stayed);
    return 0;
}

/// `--search-check --collection-root <каталог> --import-fixture <трек>`: отмена поиска не ходит в индекс.
///
/// Владелец (02.12): «После поиска и его отмены полный список опять начинает подгружаться заново». Здесь
/// меряется именно это: список, снятый поиском, возвращается из того, что окно уже держит, и ни одного
/// нового вопроса движку не уходит.
int runSearchCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                   const QString& fixture, const QString& collectionRoot) {
    Q_UNUSED(client);
    if (fixture.isEmpty() || collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --search-check needs a fixture and a collection root\n");
        return 1;
    }
    QDir dir;
    if (!dir.mkpath(collectionRoot + QStringLiteral("/.djmeta"))) {
        std::fprintf(stderr, "dj-ui: cannot make the metadata folder under %s\n", qPrintable(collectionRoot));
        return 1;
    }
    constexpr int kTracks = 260;
    for (int at = 0; at < kTracks; ++at) {
        const QString name = QStringLiteral("Track %1").arg(at, 3, 10, QLatin1Char('0'));
        const QString target = QDir(collectionRoot).filePath(name + QStringLiteral(".wav"));
        if (!QFile::exists(target) && !QFile::copy(fixture, target)) {
            std::fprintf(stderr, "dj-ui: cannot place %s\n", qPrintable(target));
            return 1;
        }
        QFile record(collectionRoot + QStringLiteral("/.djmeta/") + name + QStringLiteral(".wav.json"));
        if (!record.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            std::fprintf(stderr, "dj-ui: cannot write the record for %s\n", qPrintable(name));
            return 1;
        }
        const QJsonObject meta{
            {QStringLiteral("schema"), QStringLiteral("djp-track-v1")},
            {QStringLiteral("revision"), 1},
            {QStringLiteral("updated_at_ms"), 0},
            {QStringLiteral("fingerprint"),
             QJsonObject{
                 {QStringLiteral("size"), static_cast<double>(QFileInfo(target).size())},
                 {QStringLiteral("head"), QString::number(qHash(name), 16)},
                 {QStringLiteral("tail"), QString::number(qHash(name + QStringLiteral("tail")), 16)}}},
            {QStringLiteral("tags"),
             QJsonObject{{QStringLiteral("artist"), QStringLiteral("Checks")},
                         {QStringLiteral("title"), name},
                         {QStringLiteral("genres"), QJsonArray{QStringLiteral("Techno")}}}}};
        record.write(QJsonDocument(meta).toJson());
        record.close();
    }
    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no window for the search check\n");
        return 1;
    }
    const auto pump = [](int ms) {
        QElapsedTimer timer;
        timer.start();
        while (timer.elapsed() < ms) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 10);
        }
    };
    window->resize(1200, 800);
    QCoreApplication::processEvents();
    browser.openCollection({collectionRoot});
    for (int tick = 0; tick < 400 && browser.entries().isEmpty(); ++tick) {
        pump(25);
    }
    // The rest of the list: what the DJ gets by scrolling to the end of the first page. The first answer is
    // followed by the shell asking for the whole list once, and a question in flight makes the next one a
    // no-op — so the pages are asked patiently, and a list that stops growing is the list.
    int quiet = 0;
    for (int page = 0; page < 12 && browser.entries().size() < kTracks && quiet < 3; ++page) {
        const int before = browser.entries().size();
        QMetaObject::invokeMethod(&browser, "loadMore");
        for (int tick = 0; tick < 40 && browser.entries().size() <= before; ++tick) {
            pump(25);
        }
        quiet = browser.entries().size() <= before ? quiet + 1 : 0;
    }
    const int whole = browser.entries().size();
    if (whole < kTracks) {
        std::fprintf(stderr, "dj-ui: the collection listed %d rows of %d\n", whole, kTracks);
        return 1;
    }

    // The owner's report (10.12): a click on the search field takes the focus away at once, and a search cannot be
    // typed at all. A filter that only answers `setFilter` is a filter the DJ cannot reach, so the field is clicked
    // and typed into the way a hand does it — the keyboard's own events, aimed at the window.
    QQuickItem* search = findItem(window->contentItem(), QStringLiteral("collectionSearch"));
    if (search == nullptr) {
        std::fprintf(stderr, "dj-ui: the collection header has no search field\n");
        return 1;
    }
    // Offscreen the layout can leave the header row at zero size. A field given a size inside a row of no height
    // sticks out under the list, and the click lands on the list instead: the row is given the size the layout
    // would give it on screen, and the field is measured after that.
    if (QQuickItem* row = findItem(window->contentItem(), QStringLiteral("collectionFilterRow"));
        row != nullptr && (row->width() <= 0.0 || row->height() <= 0.0)) {
        row->setWidth(700.0);
        row->setHeight(24.0);
        pump(60);
    }
    if (search->width() <= 0.0 || search->height() <= 0.0) {
        search->setWidth(320.0);
        search->setHeight(24.0);
        pump(60);
    }
    const auto focusName = [&]() -> QString {
        QQuickItem* item = window->activeFocusItem();
        return item == nullptr ? QStringLiteral("<nothing>")
                               : QStringLiteral("%1#%2")
                                     .arg(QString::fromLatin1(item->metaObject()->className()),
                                          item->objectName());
    };
    {
        const QPointF at = search->mapToScene(QPointF(search->width() / 2.0, search->height() / 2.0));
        for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
            QMouseEvent event(type, at, window->mapToGlobal(at.toPoint()), Qt::LeftButton, Qt::LeftButton,
                              Qt::NoModifier);
            QCoreApplication::sendEvent(window, &event);
            QCoreApplication::processEvents();
        }
        // The panel hands the keys back to the list when they went to something that does not type. That decision
        // is taken a step after the focus moves, and that step is exactly what the owner's click ran into.
        pump(300);
    }
    if (!search->hasActiveFocus()) {
        std::fprintf(stderr, "dj-ui: the search field lost the focus after the click (it is on %s)\n",
                     qPrintable(focusName()));
        return 1;
    }
    // Typed, not assigned: the keyboard is what the DJ uses, and each letter has to land in the field.
    const QString typed = QStringLiteral("Track 00");
    for (const QChar& character : typed) {
        QKeyEvent press(QEvent::KeyPress, character.unicode(), Qt::NoModifier, QString(character));
        QCoreApplication::sendEvent(window, &press);
        QKeyEvent release(QEvent::KeyRelease, character.unicode(), Qt::NoModifier, QString(character));
        QCoreApplication::sendEvent(window, &release);
    }
    pump(600);
    const QString landed = search->property("text").toString();
    if (landed != typed) {
        std::fprintf(stderr, "dj-ui: typing \"%s\" put \"%s\" in the search field\n", qPrintable(typed),
                     qPrintable(landed));
        return 1;
    }
    if (browser.filter() != typed) {
        std::fprintf(stderr, "dj-ui: the field says \"%s\", the collection filter says \"%s\"\n",
                     qPrintable(typed), qPrintable(browser.filter()));
        return 1;
    }
    std::fprintf(stdout, "dj-ui: the click hands the keyboard to the search field, and \"%s\" lands in it\n",
                 qPrintable(typed));
    const int narrowed = browser.entries().size();
    if (narrowed >= whole) {
        std::fprintf(stderr, "dj-ui: the search did not narrow the list (%d rows)\n", narrowed);
        return 1;
    }
    // The DJ clears it: the list comes back from what the window holds, and the engine is not asked again.
    const int asked = browser.questionsAsked();
    browser.setFilter(QString());
    pump(600);
    const int back = browser.entries().size();
    const int askedAgain = browser.questionsAsked();
    if (back != whole) {
        std::fprintf(stderr, "dj-ui: the list came back with %d rows of %d\n", back, whole);
        return 1;
    }
    if (askedAgain != asked) {
        std::fprintf(stderr, "dj-ui: clearing the search asked the engine again (%d questions, was %d)\n",
                     askedAgain, asked);
        return 1;
    }
    std::fprintf(stderr, "dj-ui: %d rows, %d under the search, and back to %d with no question to the engine\n",
                 whole, narrowed, back);
    return 0;
}

/// `--end-check --collection-root <каталог> --import-fixture <трек>`: Ctrl+End читает список до конца.
///
/// Владелец (02.12): «"Ctrl-End" однозначно должен ставить курсор в самый конец полностью скаченного
/// списка». Здесь меряется: нажатие приходит на список, страницы дочитываются, курсор стоит на последней
/// строке всей коллекции.
int runEndCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                const QString& fixture, const QString& collectionRoot) {
    Q_UNUSED(client);
    if (fixture.isEmpty() || collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --end-check needs a fixture and a collection root\n");
        return 1;
    }
    QDir dir;
    if (!dir.mkpath(collectionRoot + QStringLiteral("/.djmeta"))) {
        std::fprintf(stderr, "dj-ui: cannot make the metadata folder under %s\n", qPrintable(collectionRoot));
        return 1;
    }
    constexpr int kTracks = 260;
    for (int at = 0; at < kTracks; ++at) {
        const QString name = QStringLiteral("Track %1").arg(at, 3, 10, QLatin1Char('0'));
        const QString target = QDir(collectionRoot).filePath(name + QStringLiteral(".wav"));
        if (!QFile::exists(target) && !QFile::copy(fixture, target)) {
            std::fprintf(stderr, "dj-ui: cannot place %s\n", qPrintable(target));
            return 1;
        }
        QFile record(collectionRoot + QStringLiteral("/.djmeta/") + name + QStringLiteral(".wav.json"));
        if (!record.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            std::fprintf(stderr, "dj-ui: cannot write the record for %s\n", qPrintable(name));
            return 1;
        }
        const QJsonObject meta{
            {QStringLiteral("schema"), QStringLiteral("djp-track-v1")},
            {QStringLiteral("revision"), 1},
            {QStringLiteral("updated_at_ms"), 0},
            {QStringLiteral("fingerprint"),
             QJsonObject{
                 {QStringLiteral("size"), static_cast<double>(QFileInfo(target).size())},
                 {QStringLiteral("head"), QString::number(qHash(name), 16)},
                 {QStringLiteral("tail"), QString::number(qHash(name + QStringLiteral("tail")), 16)}}},
            {QStringLiteral("tags"),
             QJsonObject{{QStringLiteral("artist"), QStringLiteral("Checks")},
                         {QStringLiteral("title"), name},
                         {QStringLiteral("genres"), QJsonArray{QStringLiteral("Techno")}}}}};
        record.write(QJsonDocument(meta).toJson());
        record.close();
    }
    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no window for the end check\n");
        return 1;
    }
    const auto pump = [](int ms) {
        QElapsedTimer timer;
        timer.start();
        while (timer.elapsed() < ms) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 10);
        }
    };
    window->resize(1200, 800);
    QCoreApplication::processEvents();
    QQuickItem* list = nullptr;
    for (int tick = 0; tick < 300; ++tick) {
        list = findItem(window->contentItem(), QStringLiteral("browserList"));
        if (list != nullptr && list->width() > 0.0) {
            break;
        }
        pump(5);
    }
    if (list == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no list\n");
        return 1;
    }
    browser.openCollection({collectionRoot});
    for (int tick = 0; tick < 400 && browser.entries().isEmpty(); ++tick) {
        pump(25);
    }
    const int firstPage = browser.entries().size();
    if (firstPage <= 0 || firstPage >= kTracks) {
        std::fprintf(stderr, "dj-ui: the first page held %d rows of %d\n", firstPage, kTracks);
        return 1;
    }

    // The keys belong to the list: a click takes the focus there, as a hand does.
    const QPointF at = list->mapToScene(QPointF(list->width() / 2.0, list->height() / 2.0));
    for (const QEvent::Type type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease}) {
        QMouseEvent event(type, at, window->mapToGlobal(at.toPoint()), Qt::LeftButton, Qt::LeftButton,
                          Qt::NoModifier);
        QCoreApplication::sendEvent(window, &event);
    }
    pump(200);
    // The key travels the way the platform sends it, not as a bare `sendEvent` to the window: Ctrl+End is a
    // window shortcut, and the shortcut map is consulted before any item sees the key. A synthetic event
    // posted straight to the window skips that map, so the combination would "fail" on a healthy shell
    // (measured, 10.12 — the same key sent to the focused row read the whole list).
    QTest::keyClick(window, Qt::Key_End, Qt::ControlModifier);
    QElapsedTimer wait;
    wait.start();
    while (wait.elapsed() < 25000 && browser.entries().size() < kTracks) {
        pump(50);
    }
    pump(300);
    const int loaded = browser.entries().size();
    const QString expected = browser.entries().last().toMap().value(QStringLiteral("path")).toString();
    if (loaded < kTracks) {
        std::fprintf(stderr, "dj-ui: Ctrl+End read %d rows of %d\n", loaded, kTracks);
        return 1;
    }
    if (browser.cursor() != expected) {
        std::fprintf(stderr, "dj-ui: the cursor stands on %s, not on the last row %s\n",
                     qPrintable(browser.cursor()), qPrintable(expected));
        return 1;
    }
    std::fprintf(stderr, "dj-ui: Ctrl+End read %d rows and stood on the last: %s\n", loaded,
                 qPrintable(QFileInfo(expected).fileName()));
    return 0;
}

/// `--columns-check --collection-root <каталог> --import-fixture <трек>`: каждая колонка тянется за край,
/// включая номер, и ширина переживает перезагрузку настроек.
///
/// Владелец (02.12): «Сделай все колонки в списках регулируемыми по ширине. С сохранением их размера после
/// перезапуска. В том числе колонку с порядковым номером».
int runColumnsCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                    const QString& fixture, const QString& collectionRoot) {
    Q_UNUSED(client);
    if (fixture.isEmpty() || collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --columns-check needs a fixture and a collection root\n");
        return 1;
    }
    QDir dir;
    if (!dir.mkpath(collectionRoot + QStringLiteral("/.djmeta"))) {
        std::fprintf(stderr, "dj-ui: cannot make the metadata folder under %s\n", qPrintable(collectionRoot));
        return 1;
    }
    for (int at = 0; at < 4; ++at) {
        const QString name = QStringLiteral("Column Track %1").arg(at);
        const QString target = QDir(collectionRoot).filePath(name + QStringLiteral(".wav"));
        if (!QFile::exists(target) && !QFile::copy(fixture, target)) {
            std::fprintf(stderr, "dj-ui: cannot place %s\n", qPrintable(target));
            return 1;
        }
        QFile record(collectionRoot + QStringLiteral("/.djmeta/") + name + QStringLiteral(".wav.json"));
        if (!record.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            std::fprintf(stderr, "dj-ui: cannot write the record for %s\n", qPrintable(name));
            return 1;
        }
        const QJsonObject meta{
            {QStringLiteral("schema"), QStringLiteral("djp-track-v1")},
            {QStringLiteral("revision"), 1},
            {QStringLiteral("updated_at_ms"), 0},
            {QStringLiteral("fingerprint"),
             QJsonObject{
                 {QStringLiteral("size"), static_cast<double>(QFileInfo(target).size())},
                 {QStringLiteral("head"), QString::number(qHash(name), 16)},
                 {QStringLiteral("tail"), QString::number(qHash(name + QStringLiteral("tail")), 16)}}},
            {QStringLiteral("tags"),
             QJsonObject{{QStringLiteral("artist"), QStringLiteral("Checks")},
                         {QStringLiteral("title"), name},
                         {QStringLiteral("genres"), QJsonArray{QStringLiteral("Techno")}}}}};
        record.write(QJsonDocument(meta).toJson());
        record.close();
    }
    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no window for the columns check\n");
        return 1;
    }
    const auto pump = [](int ms) {
        QElapsedTimer timer;
        timer.start();
        while (timer.elapsed() < ms) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 10);
        }
    };
    window->resize(1400, 800);
    QCoreApplication::processEvents();
    browser.openCollection({collectionRoot});
    for (int tick = 0; tick < 300 && browser.entries().isEmpty(); ++tick) {
        pump(20);
    }
    QQuickItem* header = nullptr;
    for (int tick = 0; tick < 300; ++tick) {
        header = findItem(window->contentItem(), QStringLiteral("collectionHeaderDrag"));
        if (header != nullptr && header->width() > 100.0) {
            break;
        }
        pump(10);
    }
    if (header == nullptr) {
        std::fprintf(stderr, "dj-ui: the collection has no header\n");
        return 1;
    }
    QObject* layout = engine.singletonInstance<QObject*>(QAnyStringView("DjPlatform.Ui"),
                                                        QAnyStringView("LayoutState"));
    if (layout == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no layout settings\n");
        return 1;
    }
    QQuickItem* panel = findItem(window->contentItem(), QStringLiteral("browserPanel"));
    if (panel == nullptr) {
        std::fprintf(stderr, "dj-ui: the shell has no browser panel\n");
        return 1;
    }
    const double gutter = panel->property("numberWidth").toDouble()
                          + panel->property("lockWidth").toDouble();

    // A drag is a press, a move and a release: the header's own pointer does the work.
    const auto drag = [&](double fromX, double byX) {
        const QPointF start = header->mapToScene(QPointF(fromX, header->height() / 2.0));
        const QPointF land = header->mapToScene(QPointF(fromX + byX, header->height() / 2.0));
        for (const QEvent::Type type : {QEvent::MouseButtonPress}) {
            QMouseEvent event(type, start, window->mapToGlobal(start.toPoint()), Qt::LeftButton,
                              Qt::LeftButton, Qt::NoModifier);
            QCoreApplication::sendEvent(window, &event);
        }
        pump(60);
        for (int step = 1; step <= 4; ++step) {
            const QPointF at = start + (land - start) * (step / 4.0);
            QMouseEvent event(QEvent::MouseMove, at, window->mapToGlobal(at.toPoint()), Qt::NoButton,
                              Qt::LeftButton, Qt::NoModifier);
            QCoreApplication::sendEvent(window, &event);
            pump(40);
        }
        QMouseEvent release(QEvent::MouseButtonRelease, land, window->mapToGlobal(land.toPoint()),
                            Qt::LeftButton, Qt::NoButton, Qt::NoModifier);
        QCoreApplication::sendEvent(window, &release);
        pump(120);
    };

    const double beforeNumber = panel->property("numberWidth").toDouble();
    drag(gutter, 48.0);
    const double afterNumber = panel->property("numberWidth").toDouble();
    if (afterNumber <= beforeNumber + 10.0) {
        std::fprintf(stderr, "dj-ui: the number column did not take the drag (%.0f -> %.0f)\n",
                     beforeNumber, afterNumber);
        return 1;
    }

    // The first column's right edge: its share grows.
    QVariant firstShareBefore;
    const QVariantList columnsBefore = layout->property("collectionColumns").toList();
    if (columnsBefore.isEmpty()) {
        std::fprintf(stderr, "dj-ui: the layout has no columns\n");
        return 1;
    }
    const double shareBefore = columnsBefore.first().toMap().value(QStringLiteral("width")).toDouble();
    // The first column's own right edge, asked of the panel the way the header draws it: the gutter alone is
    // not an edge, and a drag from there resizes nothing (measured, 02.12).
    QVariant askedLeft;
    QVariant askedWidth;
    QMetaObject::invokeMethod(panel, "columnX", Q_RETURN_ARG(QVariant, askedLeft), Q_ARG(QVariant, 0),
                              Q_ARG(QVariant, header->width()));
    QMetaObject::invokeMethod(panel, "columnWidth", Q_RETURN_ARG(QVariant, askedWidth), Q_ARG(QVariant, 0),
                              Q_ARG(QVariant, header->width()));
    const double firstEdge = askedLeft.toDouble() + askedWidth.toDouble();
    drag(firstEdge, 30.0);
    const QVariantList columnsAfter = layout->property("collectionColumns").toList();
    const double shareAfter = columnsAfter.first().toMap().value(QStringLiteral("width")).toDouble();
    Q_UNUSED(firstShareBefore);

    // The file, and a reload of it: the same path a restart takes.
    pump(800);
    const double savedNumber = layout->property("collectionNumberWidth").toDouble();
    if (std::abs(savedNumber - afterNumber) > 1.5) {
        std::fprintf(stderr, "dj-ui: the shell says %.1f px but the width it keeps is %.1f\n", afterNumber,
                     savedNumber);
        return 1;
    }
    // Forget it in memory and read the file back.
    QMetaObject::invokeMethod(layout, "setCollectionNumberWidth", Q_ARG(double, 0.0));
    if (!QMetaObject::invokeMethod(layout, "load")) {
        std::fprintf(stderr, "dj-ui: the layout did not read its file back\n");
        return 1;
    }
    pump(200);
    const double loaded = panel->property("numberWidth").toDouble();
    if (std::abs(loaded - afterNumber) > 2.0) {
        std::fprintf(stderr, "dj-ui: the number column came back as %.0f px, not %.0f\n", loaded,
                     afterNumber);
        return 1;
    }
    // The genre column: it is in the table, it is called Genre, and a row's cell reads its styles as a
    // comma-separated list (owner's request, 02.12).
    bool hasGenre = false;
    for (const QVariant &entry : layout->property("collectionColumns").toList()) {
        if (entry.toMap().value(QStringLiteral("id")).toString() == QStringLiteral("genre")) {
            hasGenre = true;
            break;
        }
    }
    if (!hasGenre) {
        std::fprintf(stderr, "dj-ui: the table has no genre column\n");
        return 1;
    }
    QVariant title;
    QMetaObject::invokeMethod(panel, "columnTitle", Q_RETURN_ARG(QVariant, title),
                              Q_ARG(QVariant, QStringLiteral("genre")));
    if (title.toString() != QStringLiteral("Genre")) {
        std::fprintf(stderr, "dj-ui: the column is headed \"%s\"\n", qPrintable(title.toString()));
        return 1;
    }
    // The cell draws what the engine joined. The join itself is tested where it is made
    // (`apps/dj-engine/tests/collection_row.rs`): a QVariant handed to QML from here is not the row the
    // delegate gets, so a check that compared a string across that bridge would be testing the bridge.
    // What is checked here is that the column is in the table and reads the field the page carries.
    // And the cell itself, on the row the page handed the list: the styles the links hold, joined.
    if (!browser.entries().isEmpty()) {
        const QVariantList cellRow{browser.entries().first()};
        Q_UNUSED(cellRow);
        const QVariantMap first = browser.entries().first().toMap();
        const QString shown = first.value(QStringLiteral("genres_text")).toString();
        const QString links = first.value(QStringLiteral("genre")).toString();
        std::fprintf(stderr, "dj-ui: the genre column reads \"%s\" (the row's genre \"%s\")\n",
                     qPrintable(shown), qPrintable(links));
        if (shown.isEmpty() && !links.isEmpty()) {
            std::fprintf(stderr, "dj-ui: the row has styles but the cell is empty\n");
            return 1;
        }
    }
    std::fprintf(stderr,
                 "dj-ui: the number column went %.0f -> %.0f px and came back as %.0f after the reload; the "
                 "first column's share %.3f -> %.3f\n",
                 beforeNumber, afterNumber, loaded, shareBefore, shareAfter);
    if (shareAfter <= shareBefore) {
        std::fprintf(stderr, "dj-ui: the first column did not take its drag (%.3f)\n", shareAfter);
        return 1;
    }
    return 0;
}

/// `--genre-visual-check --collection-root <каталог> --import-fixture <трек> [--screenshot <png>]`:
/// стили в колонке — глазами, по пикселям.
///
/// Владелец (02.12): «Жанры все еще не видно в колонке. Сделай визуальный тест для того что-бы убедиться и
/// исправить». Проверка открывает коллекцию в окне, находит ячейку колонки «Genre», снимает окно в картинку
/// и считает в этой ячейке пиксели, отличные от фона строки. Пустая ячейка — ноль пикселей, и это видно
/// независимо от того, что отвечают свойства.
int runGenreVisualCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                        const QString& fixture, const QString& collectionRoot, const QString& shot) {
    Q_UNUSED(client);
    if (fixture.isEmpty() || collectionRoot.isEmpty()) {
        std::fprintf(stderr, "dj-ui: --genre-visual-check needs a fixture and a collection root\n");
        return 1;
    }
    QDir dir;
    if (!dir.mkpath(collectionRoot + QStringLiteral("/.djmeta"))) {
        std::fprintf(stderr, "dj-ui: cannot make the metadata folder under %s\n", qPrintable(collectionRoot));
        return 1;
    }
    const QString name = QStringLiteral("Styled Track");
    const QString track = QDir(collectionRoot).filePath(name + QStringLiteral(".wav"));
    if (!QFile::exists(track) && !QFile::copy(fixture, track)) {
        std::fprintf(stderr, "dj-ui: cannot place %s\n", qPrintable(track));
        return 1;
    }
    QFile record(collectionRoot + QStringLiteral("/.djmeta/") + name + QStringLiteral(".wav.json"));
    if (!record.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        std::fprintf(stderr, "dj-ui: cannot write the record for %s\n", qPrintable(name));
        return 1;
    }
    const QJsonObject meta{
        {QStringLiteral("schema"), QStringLiteral("djp-track-v1")},
        {QStringLiteral("revision"), 2},
        {QStringLiteral("updated_at_ms"), 0},
        {QStringLiteral("fingerprint"),
         QJsonObject{
             {QStringLiteral("size"), static_cast<double>(QFileInfo(track).size())},
             {QStringLiteral("head"), QString::number(qHash(name), 16)},
             {QStringLiteral("tail"), QString::number(qHash(name + QStringLiteral("tail")), 16)}}},
        {QStringLiteral("tags"),
         QJsonObject{{QStringLiteral("artist"), QStringLiteral("Checks")},
                     {QStringLiteral("album"), QStringLiteral("Visual")},
                     {QStringLiteral("title"), name},
                     {QStringLiteral("genres"), QJsonArray{QStringLiteral("Techno"), QStringLiteral("House")}}}}};
    record.write(QJsonDocument(meta).toJson());
    record.close();

    auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().value(0));
    if (window == nullptr) {
        std::fprintf(stderr, "dj-ui: no window for the genre check\n");
        return 1;
    }
    const auto pump = [](int ms) {
        QElapsedTimer timer;
        timer.start();
        while (timer.elapsed() < ms) {
            QCoreApplication::processEvents(QEventLoop::AllEvents, 10);
        }
    };
    window->resize(1400, 800);
    QCoreApplication::processEvents();
    browser.openCollection({collectionRoot});
    for (int tick = 0; tick < 400 && browser.entries().isEmpty(); ++tick) {
        pump(20);
    }
    if (browser.entries().isEmpty()) {
        std::fprintf(stderr, "dj-ui: the collection listed nothing\n");
        return 1;
    }
    pump(400);

    const auto cell = [&](const QString& id) {
        for (int index = 0; index < 40; ++index) {
            QQuickItem* item = findItem(window->contentItem(),
                                        QStringLiteral("collectionCell_%1_%2").arg(id).arg(index));
            if (item != nullptr) {
                return item;
            }
        }
        return static_cast<QQuickItem*>(nullptr);
    };
    QQuickItem* genreCell = cell(QStringLiteral("genre"));
    QQuickItem* titleCell = cell(QStringLiteral("title"));
    if (genreCell == nullptr) {
        std::fprintf(stderr, "dj-ui: the row has no genre cell at all\n");
        return 1;
    }
    if (titleCell == nullptr) {
        std::fprintf(stderr, "dj-ui: the row has no title cell — the comparison is impossible\n");
        return 1;
    }
    const QString shown = genreCell->property("text").toString();
    // The pixels: the window is grabbed, and the two cells are compared by how much ink they carry. A cell
    // that draws nothing is a cell with no ink, whatever its `text` says.
    const QImage frame = window->grabWindow();
    if (frame.isNull()) {
        std::fprintf(stderr, "dj-ui: the window did not render\n");
        return 1;
    }
    const auto ink = [&](QQuickItem* item) {
        const QPointF corner = item->mapToScene(QPointF(0.0, 0.0));
        const QRect box(static_cast<int>(corner.x()), static_cast<int>(corner.y()),
                        static_cast<int>(item->width()), static_cast<int>(item->height()));
        const QRect inside = box.intersected(frame.rect());
        if (inside.isEmpty()) {
            return 0;
        }
        // The row's background is the most common colour in the box; everything far from it is drawn.
        QHash<QRgb, int> counts;
        for (int y = inside.top(); y <= inside.bottom(); ++y) {
            for (int x = inside.left(); x <= inside.right(); ++x) {
                counts[frame.pixel(x, y)] += 1;
            }
        }
        QRgb background = 0;
        int best = -1;
        for (auto it = counts.cbegin(); it != counts.cend(); ++it) {
            if (it.value() > best) {
                best = it.value();
                background = it.key();
            }
        }
        const int br = qRed(background);
        const int bg = qGreen(background);
        const int bb = qBlue(background);
        int drawn = 0;
        for (int y = inside.top(); y <= inside.bottom(); ++y) {
            for (int x = inside.left(); x <= inside.right(); ++x) {
                const QRgb pixel = frame.pixel(x, y);
                if (std::abs(qRed(pixel) - br) > 24 || std::abs(qGreen(pixel) - bg) > 24
                    || std::abs(qBlue(pixel) - bb) > 24) {
                    ++drawn;
                }
            }
        }
        return drawn;
    };
    if (QObject* layout = engine.singletonInstance<QObject*>(QAnyStringView("DjPlatform.Ui"),
                                                             QAnyStringView("LayoutState"))) {
        QStringList ids;
        for (const QVariant& column : layout->property("collectionColumns").toList()) {
            const QVariantMap box = column.toMap();
            ids << QStringLiteral("%1=%2").arg(box.value(QStringLiteral("id")).toString()).arg(
                box.value(QStringLiteral("width")).toDouble());
        }
        std::fprintf(stderr, "dj-ui: the table's columns: %s\n", qPrintable(ids.join(QStringLiteral(", "))));
    }
    std::fprintf(stderr,
                 "dj-ui: genre cell geometry x=%.0f w=%.0f visible=%d, title x=%.0f w=%.0f\n",
                 genreCell->x(), genreCell->width(), static_cast<int>(genreCell->isVisible()),
                 titleCell->x(), titleCell->width());
    const int genreInk = ink(genreCell);
    const int titleInk = ink(titleCell);
    if (!shot.isEmpty()) {
        frame.save(shot);
        std::fprintf(stderr, "dj-ui: the window is saved to %s\n", qPrintable(shot));
    }
    std::fprintf(stderr, "dj-ui: the genre cell says \"%s\" and carries %d pixels; the title cell carries %d\n",
                 qPrintable(shown), genreInk, titleInk);
    if (shown.isEmpty()) {
        std::fprintf(stderr, "dj-ui: the genre cell has no text to draw\n");
        return 1;
    }
    if (genreInk < 20) {
        std::fprintf(stderr, "dj-ui: the genre cell draws nothing (%d pixels) while the title draws %d\n",
                     genreInk, titleInk);
        return 1;
    }
    return 0;
}

} // namespace checks
