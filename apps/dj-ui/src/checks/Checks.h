// Проверки оболочки, вынесенные из main.cpp.
//
// Каждая проверка — отдельный прогон: она поднимает окно, жмёт то, что жмёт DJ, и требует от
// движка ответа. Живут они здесь, а не в main.cpp, потому что main вырос до размера, при котором
// компилятор отказывается от отладочной информации, а читать файл на пятнадцать тысяч строк —
// работа на полдня вместо минуты.

#pragma once

#include "BridgeClient.h"
#include "Scenarios.h"
#include "UiSettings.h"
#include "LayoutSettings.h"
#include "SessionState.h"
#include "SettingsModel.h"
#include "Waveform.h"
#include "WaveformItem.h"
#include "WaveformPainter.h"

#include <QCommandLineOption>
#include <QCommandLineParser>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QKeyEvent>
#include <QWheelEvent>
#include <QEventLoop>
#include <QGuiApplication>
#include <QPalette>
#include <QDir>
#include <QDirIterator>
#include <QThread>
#include <QMap>
#include <QTemporaryDir>
#include <QImage>
#include <algorithm>
#include <QQuickWindow>
#include <QLinearGradient>
#include <QPainter>
#include <QQmlApplicationEngine>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQmlContext>
#include <QString>
#include <QQuickItemGrabResult>
#include <QSharedPointer>
#include <QTimer>

#include <cstdio>
#include <functional>
#include <memory>

namespace checks {

/// QML items created by a Repeater are not always in the window's QObject tree, so a search by name
/// has to walk the visual tree — the one the user actually sees.
QQuickItem* findItem(QQuickItem* root, const QString& name);

int measureDeckRows(QQuickWindow* window, const QString& deck);
/// A check that needs a grid makes one the way a DJ does on a fresh track: the tempo is typed in.
bool typeTheTempoInto(BridgeClient& bridge, const QString& deck, const QString& track_path, double bpm,
                      int budget_ms);
bool writeClickTrack(const QString& path, double bpm, double seconds);
int measureCollectionHeader(QQuickItem* panel);

QVariantMap deckById(const QVariantMap& snapshot, const QString& deck);
bool deckHasHotcue(const QVariantMap& snapshot, const QString& deck, int slot);
bool deckIsPlaying(const QVariantMap& snapshot, const QString& deck);

int runBusyCheck(BridgeClient& bridge, const QString& socketPath, const QString& track,
                 const QString& other, int timeoutMs);
int runHistoryCheck(BridgeClient& bridge, const QString& socketPath, const QString& track,
                    int timeoutMs);
int runGainCheck(BridgeClient& bridge, const QString& socketPath, int timeoutMs);
int runSelfCheck(BridgeClient& bridge, Waveform& waveform, const QString& socketPath, int timeoutMs,
                 const QString& loadPath, const QString& loadSecondPath, bool expectSpread);
int runBrowserCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout,
                    UiSettings& settings);
int runSyncCheck(QQmlApplicationEngine& engine, std::unique_ptr<BridgeClient>& bridge,
                 QCommandLineParser& parser, const QCommandLineOption& connectOption,
                 const QCommandLineOption& loadOption, const QCommandLineOption& loadSecondOption);
int runSyncSoak(QQmlApplicationEngine& engine, std::unique_ptr<BridgeClient>& bridge,
                QCommandLineParser& parser, const QCommandLineOption& connectOption,
                const QCommandLineOption& soakSecondsOption);
int runLoop(QQmlApplicationEngine& engine, std::unique_ptr<BridgeClient>& bridge,
            QCommandLineParser& parser, const QCommandLineOption& connectOption,
            const QCommandLineOption& loadOption);
int runEqCheck(QQmlApplicationEngine& engine, std::unique_ptr<BridgeClient>& bridge,
               QCommandLineParser& parser, const QCommandLineOption& connectOption);
int runGridLines(QQmlApplicationEngine& engine, std::unique_ptr<BridgeClient>& bridge,
                 QCommandLineParser& parser, const QCommandLineOption& connectOption,
                 const QCommandLineOption& loadOption);
int runLayoutCheck(QQmlApplicationEngine& engine, LayoutSettings& layout, UiSettings& settings);

/// Press a real button with real mouse events and say how long the window takes to show it, and whether a press near
/// the edge of the target lands on the button at all (owner's report, 06.12: buttons answer vaguely).
int runPressCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                  const QCommandLineOption& connectOption);

/// Monitoring: the headphone switch under each deck's meter, and the engine answering it.
int runCueCheck(QQmlApplicationEngine& engine, std::unique_ptr<BridgeClient>& bridge);
int runSortCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout,
                 const QString& fixture, const QString& collectionRoot);
int runCollectionProbe(FileBrowser& browser, const QString& root);
bool holdsName(const QVariant& value, const QString& name);
/// A track loaded out of the collection takes its tempo and key into the row it came from, and the list
/// is not replaced for it (owner's report, 02.12).
/// Two sessions: a filled playlist, then one more track added to it from the collection.
int runPlaylistAddCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& bridge,
                        const QString& fixture, const QString& collectionRoot);

/// The Model button lives in Settings → AI and opens the panel it always opened.
int runAiSectionCheck(QQmlApplicationEngine &engine);
/// The auto-mix overlap field offers 1…30 seconds and writes what it is turned to.
int runAutomixRangeCheck(QQmlApplicationEngine &engine, SettingsModel &settings);

/// The genre cell, by its own pixels: the window is grabbed and the cell is counted.
int runGenreVisualCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                        const QString& fixture, const QString& collectionRoot, const QString& shot);

/// Every column takes a drag, the number column included, and the width survives a reload.
int runColumnsCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                    const QString& fixture, const QString& collectionRoot);

/// Ctrl+End reads the collection to its end and stands on the last row.
int runEndCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                const QString& fixture, const QString& collectionRoot);

/// A cancelled search comes back from the kept list, with no question to the engine.
int runSearchCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                   const QString& fixture, const QString& collectionRoot);

/// A page appended under the DJ's scroll must not move the list.
int runAppendCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                   const QString& fixture, const QString& collectionRoot);

/// The preview bar: it appears when the engine plays a preview, follows the volume and goes on a stop.
int runPreviewCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                    const QString& fixture, const QString& collectionRoot);
int runRowPatchCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& client,
                     const QString& fixture, const QString& collectionRoot);
int runCollectionLoadCheck(QQmlApplicationEngine& engine, FileBrowser& browser,
                           BridgeClient& bridge, const QString& collectionRoot);
int runAnalyzeCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout,
                    BridgeClient& bridge, const QString& fixture, const QString& collectionRoot);
int runCollectionPageCheck(QQmlApplicationEngine& engine, FileBrowser& browser,
                           BridgeClient& bridge, LayoutSettings& layout, const QString& fixture,
                           const QString& collectionRoot);
int runImportCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout,
                   BridgeClient& bridge, const QString& fixture, const QString& collectionRoot);
int runPlaylistCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& bridge,
                     const QString& fixture, const QString& secondFixture,
                     const QString& collectionRoot);
bool writeShortWav(const QString& path, double seconds);
int runScrollCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& bridge,
                   const QString& collectionRoot);
int runLockCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& bridge,
                 const QString& socketPath,
                 const QString& fixture, const QString& collectionRoot);
int runEndCheck(QQmlApplicationEngine& engine, BridgeClient& bridge, const QString& fixture);
/// A playlist played by itself: the second track comes in, the row moves, and a stop ends the mode.
int runAutoMixCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& bridge,
                    SettingsModel& settings,
                    const QString& fixture, const QString& collectionRoot);
int runGenreCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout,
                  const QString& fixture, const QString& collectionRoot);

int runTransportCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, UiSettings& settings,
                      QCommandLineParser& parser, const QCommandLineOption& loadOption,
                      const QCommandLineOption& connectOption);
;

int runPitchCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                  const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
;

int runZoomCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                 const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
int runWaveSmoothCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                       const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
int runGridCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                 const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
;

int runLoopBeatsCheck(QQmlApplicationEngine& engine, BridgeClient* bridge,
                      QCommandLineParser& parser, const QCommandLineOption& loadOption,
                      const QCommandLineOption& connectOption);
;

int runGridCreateCheck(QQmlApplicationEngine& engine, BridgeClient* bridge,
                       QCommandLineParser& parser, const QCommandLineOption& loadOption,
                       const QCommandLineOption& loadSecondOption,
                       const QCommandLineOption& connectOption);
;

int runFourDeckCheck(QQmlApplicationEngine& engine, BridgeClient* bridge,
                     QCommandLineParser& parser, const QCommandLineOption& loadOption,
                     const QCommandLineOption& connectOption);
;

int runMasterCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, UiSettings& settings,
                   QCommandLineParser& parser, const QCommandLineOption& loadOption,
                   const QCommandLineOption& connectOption);
;

int runTransportExtrasCheck(QQmlApplicationEngine& engine, BridgeClient* bridge,
                            QCommandLineParser& parser, const QCommandLineOption& loadOption,
                            const QCommandLineOption& connectOption);
;

int runPadsCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                 const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
;

int runMetronomeCheck(QQmlApplicationEngine& engine, BridgeClient* bridge,
                      QCommandLineParser& parser, const QCommandLineOption& loadOption,
                      const QCommandLineOption& connectOption);
;

int runScratchCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, UiSettings& settings,
                    QCommandLineParser& parser, const QCommandLineOption& loadOption,
                    const QCommandLineOption& connectOption);
;

int runTempoRecheckCheck(QQmlApplicationEngine& engine, BridgeClient* bridge,
                         QCommandLineParser& parser, const QCommandLineOption& loadOption,
                         const QCommandLineOption& connectOption);
;

int runGridHereCheck(QQmlApplicationEngine& engine, BridgeClient* bridge,
                     QCommandLineParser& parser, const QCommandLineOption& loadOption,
                     const QCommandLineOption& connectOption);
;

int runRefusalCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient* bridge,
                    UiSettings& settings, QCommandLineParser& parser,
                    const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
;

int runGainCurveCheck(QQmlApplicationEngine& engine, UiSettings& settings);
;

int runCurveCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                  const QCommandLineOption& connectOption);
;

int runWheelCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                  const QCommandLineOption& connectOption);
;

int runSpaceCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                  const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
;

int runNeutralCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                    const QCommandLineOption& connectOption);
;

int runGridReconnectCheck(QQmlApplicationEngine& engine, BridgeClient* bridge,
                          QCommandLineParser& parser, const QCommandLineOption& connectOption);
;

int runTempoCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                  const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
;

int runBrowserRestoreCheck(QQmlApplicationEngine& engine, LayoutSettings& layout,
                           UiSettings& settings);
;

int runStripCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                  const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
;

int runScenario(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                const QCommandLineOption& loadOption, const QCommandLineOption& connectOption);
;

int runLayoutNumbersCheck(LayoutSettings& layout, const QString& file);

int runLayoutMenuCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout);

int runSelectionCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& bridge,
                      const QString& collectionRoot, const QString& fixture);

int runWholeListCheck(QQmlApplicationEngine& engine, FileBrowser& browser, BridgeClient& bridge,
                      const QString& collectionRoot, const QString& fixture);

int runAnalyzeBatchCheck(QQmlApplicationEngine& engine, FileBrowser& browser, LayoutSettings& layout,
                         BridgeClient& bridge, const QString& fixture, const QString& collectionRoot);

/// The deck's effect from the hand to the engine and back: the block's place in the strip, the knob's amount, the
/// switch and the chooser, each confirmed by the snapshot the engine publishes (owner's decision, 21.11).
int runFxCheck(QQmlApplicationEngine& engine, std::unique_ptr<BridgeClient>& bridge);

/// `--settings-window-check`: the window, its sections and its geometry.
int runSettingsWindowCheck(QQmlApplicationEngine& engine, std::unique_ptr<BridgeClient>& bridge,
                             const QString& settingsFile);

/// The master page's preset bar: the list, and a preset saved through the real button.
/// The Use switch of a controller: the window toggles it, the controller writes the file, and the row
/// reads back what was written — the whole loop the DJ sees across a restart.
int runDeviceUseCheck(QQmlApplicationEngine& engine, const QString& settingsFile);
/// The profile manager of a chosen controller: a new profile and a copy become that controller's own at once, the
/// cursor stays on it, and coming back to the row shows the profile it runs (owner's report, 01.12).
int runProfileUseCheck(QQmlApplicationEngine& engine, const QString& settingsFile);

int runMasterPageCheck(QQmlApplicationEngine& engine, const QString& presetsFile,
                       const QString& settingsFile);

/// The shell meets an engine that starts after it: one attempt at startup used to be the whole story.
int runReconnectCheck(BridgeClient& bridge, const QString& endpoint);
int runPathsCheck();

/// Press a real button with real mouse events and say how long the window takes to show it, and whether a press near
/// the edge of the target lands on the button at all (owner's report, 06.12: buttons answer vaguely).
int runPressCheck(QQmlApplicationEngine& engine, BridgeClient* bridge, QCommandLineParser& parser,
                  const QCommandLineOption& connectOption);

} // namespace checks
