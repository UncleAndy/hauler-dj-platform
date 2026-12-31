#pragma once

#include <QElapsedTimer>
#include <QHash>
#include <QObject>
#include <QVariant>
#include <QVariantMap>

class QProcess;

class EngineSettings;
class LayoutSettings;
class SessionState;
class UiSettings;

// One place that knows which file a setting lives in (stage 0 of the settings window, 21.11).
//
// The window must not write anything itself: three owners already exist (layout.json, session.json, the shell's own
// UiSettings) and the engine's config.toml gets a fourth writer only through the engine. This class routes by the
// prefix of a path — `engine:audio.block_frames`, `layout:deckRows`, `session:crossfaderCurve`, `ui:frameHz` — and
// nothing else. A setting the owner does not have is refused, not invented: a control nobody reads is a lie.
class SettingsModel : public QObject
{
    Q_OBJECT

public:
    SettingsModel(LayoutSettings &layout, UiSettings &ui, SessionState &session, EngineSettings &engine,
                  QObject *parent = nullptr);

    /// The value as the owner has it; an invalid answer means "this setting does not exist".
    Q_INVOKABLE QVariant value(const QString &path) const;

    /// Write one value through its owner. `false` when the path is unknown or the owner refused it.
    Q_INVOKABLE bool set(const QString &path, const QVariant &value);

    /// True when the engine has to restart before the value is in force.
    Q_INVOKABLE bool needsRestart(const QString &path) const;

    /// True for a line this build stores but does not apply anywhere yet. Such a line is locked and says so instead
    /// of looking like a control that works.
    Q_INVOKABLE bool isUnsupported(const QString &path) const;

    /// Whether the launcher that started this shell can restart only the engine or only the controller. False when
    /// the shell was started without the launcher (a check, or `dj-ui --connect`).
    Q_INVOKABLE bool canRestartEngine() const;
    Q_INVOKABLE bool canRestartController() const;

    /// Ask the launcher to restart one process and keep this window open. True when the request reached the file the
    /// launcher watches; the engine reconnects by itself.
    Q_INVOKABLE bool restartEngine();
    Q_INVOKABLE bool restartController();

    /// Which file the value lands in, for the window's hint under a control.
    Q_INVOKABLE QString fileOf(const QString &path) const;

    /// The controller's words with the settings file this window is looking at.
    ///
    /// The service edits the file it is told about: a session started with another `--settings` used to write
    /// the Use switch into the default file, where nobody read it (owner's report, 01.12).
    QStringList withSettings(QStringList arguments) const;

    /// The user's own folder: what an empty recording folder means, and where the picker starts.
    Q_INVOKABLE QString homeFolder() const;

    /// A folder the dialog handed over as a URL, as the path the engine will write into.
    Q_INVOKABLE QString localPath(const QUrl &url) const;

    /// The deck's effect, as `session:deckFx.A` names it.
    Q_INVOKABLE QString deckFx(const QString &deck) const;

    /// One channel of a pair setting (`audio.master`, `audio.headphones.pair`): the number, or -1 for "none".
    Q_INVOKABLE int channelAt(const QString &path, int side) const;

    /// Write one channel of a pair setting. A negative value means "no channel": the pair loses that side and the cue is
    /// switched off, because a pair with a hole in it is not a route.
    Q_INVOKABLE bool setChannelAt(const QString &path, int side, int channel);

    /// What the device is like — rate, bits, channels, sample format — as the engine sees it.
    Q_INVOKABLE QVariantMap deviceShape(const QString &device) const;

    /// Put the headphones into this mode: ask the engine what the mode means and store the answer.
    ///
    /// `auto` takes the main device and its spare channels, `same_device` keeps the main device and the DJ's choice where
    /// it is free, `device` leaves both to the DJ. When the interface has no spare pair the cue is switched off and the
    /// window shows "None" — the mixing still happens, it just has nowhere to go.
    Q_INVOKABLE bool applyHeadphoneMode(const QString &mode);

    /// What the headphones would get in this mode, decided by the engine: device, left, right (-1 for none).
    Q_INVOKABLE QVariantMap resolveCue(const QString &mode) const;

    /// The outputs the engine can open, as names to choose from rather than a string to guess.
    Q_INVOKABLE QStringList devices() const;

    /// MIDI port names for `direction` ("in" or "out") as the system lists them, for the MIDI clock rows.
    ///
    /// Read through `dj-controller --midi-ports`, which answers while controller support is off: a port is a
    /// fact about the machine, not about the controller switch.
    Q_INVOKABLE QStringList midiPorts(const QString &direction) const;

    /// Who turns the headphone volume and the cue/master proportion: the window, or the controller's own knobs.
    /// The rule lives in `dj-config` and the engine answers for it, so the shell does not learn one controller's knobs
    /// at a time (owner's instruction, 23.11).
    Q_INVOKABLE bool hardwareOwnsCue() const;

    /// Whether the headphones are on an interface of their own, rather than on the main one.
    Q_INVOKABLE bool headphoneDeviceDiffers() const;

    /// The stereo pairs the device offers — the headphones are a pair or nothing.
    Q_INVOKABLE QStringList devicePairs(const QString &device) const;

    /// Ask the engine about one device: what it opens, or why it cannot.
    Q_INVOKABLE QString describeDevice(const QString &name) const;

    /// The number of channels a device has, read from the list the window already asks for.
    ///
    /// The channel rows used to open the device with `--check-device` to learn one number; the list
    /// carries it already, and it is nothing for a device the list does not name.
    Q_INVOKABLE int deviceChannels(const QString &device) const;

    /// The collection folders, as the layout file has them.
    ///
    /// The list is owned by LayoutSettings — the window only routes the edit, so there is still one writer per file.
    Q_INVOKABLE QStringList collectionRoots() const;
    /// Add a folder to the collection. False when the path is empty or already there: a duplicate is not an edit.
    Q_INVOKABLE bool addCollectionRoot(const QString &path);
    /// The folder a typed text or a dialog's URL means: an absolute path, or nothing when it is neither.
    Q_INVOKABLE QString folderPathFrom(const QString &text) const;
    /// Take a folder out of the collection. False when it was not there.
    Q_INVOKABLE bool removeCollectionRoot(const QString &path);
    /// Whether the folder still exists: a root whose disk went away is shown as missing, not silently kept.
    Q_INVOKABLE bool collectionRootExists(const QString &path) const;

    /// The registered controllers: `f1`, `s4mk3`, … — what the service will serve when it starts.
    ///
    /// The list is config and the controller's own command line is the one writer for it (the same rule as the
    /// profile files): the window only routes the edit, so no second writer touches the same list.
    Q_INVOKABLE QStringList deviceNames() const;
    /// The same list with its facts: one `"name|family|profile"` row per controller, for the window's own table.
    Q_INVOKABLE QStringList deviceDetails() const;

    /// What the DJ sees when he looks at the controllers: one `"name|family|phys|status|enabled|profile"` row per
    /// configured controller, then one per freshly plugged node nobody claimed. Status is Absent / Present / In use
    /// (owner's instruction, 28.11): the statuses are all in English and the window never reads HID itself — the
    /// controller's command line is its eyes.
    Q_INVOKABLE QStringList controllerStatus() const;
    /// Whether a controller that is switched on and actually here asks for the deck's buttons to be folded away.
    ///
    /// The wish belongs to the controller, not to the window: two controllers on one desk can disagree, and the one
    /// that wants the screen's buttons gone says so in its own profile; a controller that is off or unplugged asks for
    /// nothing and the buttons come back (owner's instruction, 29.11).
    Q_INVOKABLE bool anyUsedControllerHidesDeckButtons();
    /// The Use switch of one registered controller, off until its hand turns it on. The device stays in the list
    /// either way (a controller configured before is visible even while it is unplugged or off).
    Q_INVOKABLE bool setDeviceEnabled(const QString &name, bool enabled);

    /// The family of the controller the window is looking at. The Controller section's rows belong to it: a section
    /// that shows one family's settings under another's name is a section that lies (owner's instruction, 28.11).
    Q_PROPERTY(QString chosenDeviceFamily READ chosenDeviceFamily NOTIFY chosenDeviceChanged)
    /// The family the window is looking at now; empty when no controller is picked.
    QString chosenDeviceFamily() const;
    /// Look at a controller of this family: the section's rows below the list switch to that family's profile group.
    Q_INVOKABLE void chooseDevice(const QString &family);
    /// The bindings of one profile as `"organ = action"` rows, from `dj-controller --profile show`.
    Q_INVOKABLE QStringList bindingRows(const QString &family, const QString &profile);

    /// Listen to the controller and name the first organ a hand touches (`f1.grid5`, …), or "" on a timeout.
    /// The Detect button of the binding editor lives on this: the window never reads HID, it asks the command line.
    /// Starts listening for a press and returns at once; `organDetected` names the organ when it arrives (an empty
    /// name when nobody touched the panel). The window must not freeze for the eight seconds the service listens.
    Q_INVOKABLE void detectOrgan(const QString &family = QString(), const QString &device = QString(),
                                 const QString &port = QString());


    /// The profiles a family has, `default` first: what a registered controller can use.
    Q_INVOKABLE QStringList profilesOf(const QString &family) const;

    /// The controls of a family as its driver names them, split by how a profile reaches them: `push` for a key,
    /// `slide` for anything with a range. The editor offers these and nothing else, so a profile cannot be written for
    /// a control the device does not have (owner's report, 02.12: the S4 was offered the F1's pads).
    Q_INVOKABLE QStringList organs(const QString &family, const QString &kind) const;

    /// Register a controller. False when the controller's command line refused — a duplicate or a bad family.
    Q_INVOKABLE bool addDevice(const QString &name, const QString &family, const QString &profile,
                               const QString &physical = QString());

    /// Drop a registered controller. False when the controller's command line did not find it.
    Q_INVOKABLE bool removeDevice(const QString &name);

    /// Point a registered controller at another profile (empty = the family's default). False on refusal.
    Q_INVOKABLE bool setDeviceProfile(const QString &name, const QString &profile);

    /// Create an empty profile under a family: the New button of the profile manager. False on refusal.
    Q_INVOKABLE bool createProfile(const QString &family, const QString &name);

    /// Copy a profile to a new name under a family: the "save a copy" of the profile manager. False on refusal.
    Q_INVOKABLE bool copyProfile(const QString &family, const QString &from, const QString &to);

    /// Rewrite one profile's bindings from the editor: rows are "organ = action" as the layout table shows them
    /// (never `default` — the built-in one is not writable). False on refusal.
    Q_INVOKABLE bool saveProfile(const QString &family, const QString &name, const QStringList &rows);

    /// Drop a profile file (never `default`). False when it was not there or the command line refused.
    Q_INVOKABLE bool removeProfile(const QString &family, const QString &name);

    /// Generate a fresh MCP token and save it to the file the window edits. The engine owns generation, so the
    /// file keeps one writer; the window only routes the command. Returns the token, or nothing on failure.
    /// The change is signalled on the token's own path.
    Q_INVOKABLE QString regenerateMcpToken();

    /// Put a short text on the clipboard (the token, the report) for a message to whoever is helping.
    Q_INVOKABLE void copyText(const QString &text) const;

    /// A short report for the clipboard: versions, the files, the audio shape.
    Q_INVOKABLE QString report() const;

    /// Put that report on the clipboard, for a message to whoever is helping.
    Q_INVOKABLE void copyReport() const;

signals:
    /// The organ the DJ touched while Detect was listening, or an empty name when the time ran out.
    void organDetected(const QString &organ);

    /// The settings path whose value changed (`engine:audio.device`, `layout:collectionRoots`), so a line
    /// reloads itself instead of the whole window; an empty path means "everything" (a controller edit).
    void changed(const QString &path);
    void chosenDeviceChanged();

private:
    QString m_chosenDeviceFamily;
    /// The rows of a profile, kept for a moment: the deck panel asks on every redraw, and each answer costs a process.
    /// The listener behind the Detect button, while it runs: one press at a time, and the window stays awake.
    QProcess *m_detect = nullptr;
    QHash<QString, QStringList> m_profileRows;
    QElapsedTimer m_profileRowsAt;
    /// The controls of each family, kept for a moment: the editor asks on every switch, and each answer costs a process.
    mutable QHash<QString, QStringList> m_organs;
    mutable QElapsedTimer m_organsAt;
    QObject *ownerOf(const QString &path, QString *name) const;
    /// The lines of one profile, read once and kept for a moment (the deck panel asks on every redraw).
    QStringList profileRows(const QString &family, const QString &profile);
    /// Facts about the machine — the outputs, a device's shape, the MIDI ports, who owns the cue knobs:
    /// each answer costs a process and the rows ask again on every refresh, so they live for a moment.
    QVariant cachedFact(const QString &key) const;
    void rememberFact(const QString &key, const QVariant &value) const;
    void forgetFacts();
    /// The `--list-devices` lines (name, channels, native channels, rate, default star), kept for the fact window.
    QStringList deviceLines() const;
    mutable QHash<QString, QVariant> m_facts;
    mutable QElapsedTimer m_factsAt;

    LayoutSettings &m_layout;
    UiSettings &m_ui;
    SessionState &m_session;
    EngineSettings &m_engine;
};

