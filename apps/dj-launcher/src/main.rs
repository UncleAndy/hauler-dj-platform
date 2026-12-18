//! The launcher: one action starts the application, and it ends as one application.
//!
//! The engine is an **audio** engine, so it runs in the user's session, as a child of this process. A Windows
//! service cannot do that: session 0 has no access to the user's audio endpoints, and its `%APPDATA%` is not the
//! DJ's. So the engine is a child here, and the launcher is what makes the pair behave like one program:
//!
//! - no console window on Windows (the binary is built for the GUI subsystem when it is a release build);
//! - the engine does not outlive its launcher (Linux: `PR_SET_PDEATHSIG`; Windows: the engine's own idle exit);
//! - a second launch does not start a second engine — it finds the lock taken and only opens the shell;
//! - the engine leaves by itself a grace period after its last client, so closing the shell closes everything
//!   while a shell restarted inside that window is instant.
//!
//! `--engine-only` exists for the checks: it brings the engine up, waits for its endpoint, says `engine ready`
//! and leaves — and the engine then dies with it, which is exactly the property under test.

// A release build on Windows is a windowed program: no console of its own, so a double click is the application
// rather than a black window. Debug builds keep the console, because that is where a developer reads the reason
// for a failure. This has to be the first thing in the crate, before any item.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

fn main() -> ExitCode {
    let options = match Options::parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            append_log("dj-launcher", &message);
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            // A failure has to be visible where the program was started, not only in a log file: "it hangs and says
            // nothing" is what a start that refuses a settings file used to look like (owner's report, 21.11).
            report("dj-launcher", &message);
            ExitCode::FAILURE
        }
    }
}

/// What the launcher was asked to do.
struct Options {
    engine: Option<PathBuf>,
    ui: Option<PathBuf>,
    timeout: Duration,
    engine_only: bool,
    /// Keeps the launcher (and so its lock and its engine) alive for this long after the engine is ready:
    /// the single-instance case needs a first launcher that is still there when the second one asks.
    hold: Duration,
    verbose: bool,
}

impl Options {
    fn parse(arguments: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut options = Self {
            engine: None,
            ui: None,
            timeout: Duration::from_secs(20),
            engine_only: false,
            hold: Duration::ZERO,
            verbose: false,
        };
        let mut arguments = arguments.peekable();
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--engine" => {
                    options.engine = Some(PathBuf::from(
                        arguments.next().ok_or("--engine needs a path")?,
                    ));
                }
                "--ui" => {
                    options.ui = Some(PathBuf::from(arguments.next().ok_or("--ui needs a path")?));
                }
                "--timeout-ms" => {
                    let value = arguments.next().ok_or("--timeout-ms needs a number")?;
                    let milliseconds: u64 = value
                        .parse()
                        .map_err(|_| format!("--timeout-ms does not read as a number: {value}"))?;
                    options.timeout = Duration::from_millis(milliseconds.max(200));
                }
                "--hold-ms" => {
                    let value = arguments.next().ok_or("--hold-ms needs a number")?;
                    let milliseconds: u64 = value
                        .parse()
                        .map_err(|_| format!("--hold-ms does not read as a number: {value}"))?;
                    options.hold = Duration::from_millis(milliseconds);
                }
                "--engine-only" => options.engine_only = true,
                "--verbose" => options.verbose = true,
                other => return Err(format!("unknown argument: {other}")),
            }
        }
        Ok(options)
    }
}

fn run(options: &Options) -> Result<u8, String> {
    let folder = std::env::current_exe()
        .map_err(|error| format!("cannot find my own path: {error}"))?
        .parent()
        .map(Path::to_path_buf)
        .ok_or("my own path has no folder")?;
    let engine = options
        .engine
        .clone()
        .or_else(|| std::env::var_os("HAULER_ENGINE").map(PathBuf::from))
        .unwrap_or_else(|| folder.join(program("dj-engine")));
    let ui = match options.ui.clone() {
        Some(path) => path,
        None => match find_shell(&folder, options) {
            Some(path) => path,
            None => {
                return Err(format!(
                    "no shell: looked for {} next to me, in PATH, in $HAULER_UI and in the build folders. A \
                     distribution keeps it beside the launcher; in a source tree build it with \
                     `BUILD_DIR=... bash scripts/ui.sh --build-only` and point $HAULER_UI at it.",
                    program("dj-ui")
                ));
            }
        },
    };
    if !engine.is_file() {
        return Err(format!(
            "no engine at {}: a distribution keeps it beside the launcher; point --engine or $HAULER_ENGINE at it",
            engine.display()
        ));
    }

    let lock = InstanceLock::acquire(&folder);
    // Where the shell asks this launcher to restart only the engine or only the controller. A file rather than a
    // socket: one short request, written only by the user's button, and it works the same on Unix and Windows without
    // another protocol to keep in step.
    let control_path = request_file();
    let mut engine_owned = false;
    // The controller is optional down to the process: when settings do not ask for it, nothing is started, and the run
    // is the one this program has always had (owner's rule, 22.11: "if the controller is off, everything works as now").
    let mut controller_process: Option<Child> = None;
    let mut engine_process = match &lock {
        InstanceLock::Held(_guard) => {
            let _ = std::fs::remove_file(&control_path);
            engine_owned = true;
            say(options, &format!("engine: starting {}", engine.display()));
            let mut process = start_engine(&engine)?;
            // Waiting for the socket alone would spend the whole timeout on an engine that has already stopped: a
            // settings file it cannot read ends it at once, and the message has to say so instead of looking like a hang.
            if let Err(reason) = wait_for_endpoint_while_alive(&mut process, options.timeout) {
                return Err(format!("{reason}\n(the log is {})", log_hint()));
            }
            say(options, "engine ready");
            // `--engine-only` means exactly that: a check asking for the engine gets the engine and nothing else.
            if !options.engine_only {
                controller_process = start_controller(&folder, options);
            }
            Some(process)
        }
        InstanceLock::Taken => {
            // Another launcher is running: its engine is the engine, and this process only opens the shell.
            say(
                options,
                "engine: another launcher holds it, opening the shell only",
            );
            None
        }
    };

    if !options.hold.is_zero() {
        std::thread::sleep(options.hold);
    }

    if options.engine_only {
        // Dropping the child is the lifeline: on Linux it dies when this process does (PDEATHSIG), on Windows
        // the engine leaves by its own idle exit. Either way the check can see the engine go.
        drop(engine_process.take());
        return Ok(0);
    }

    if !ui.is_file() {
        return Err(format!(
            "no shell at {}: run the launcher from the folder it came in",
            ui.display()
        ));
    }
    // Which file is started, and how old it is: "I rebuilt but see the old window" is answered by this one line.
    let age = std::fs::metadata(&ui)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .map(|age| format!(", built {} min ago", age.as_secs() / 60))
        .unwrap_or_default();
    say(options, &format!("shell: starting {}{age}", ui.display()));
    let mut shell_command = Command::new(&ui);
    // The shell asks the engine about audio devices before the DJ commits a name to the settings file, and the
    // engine's own flags answer that. This process started the engine, so it is the one that knows where it is.
    shell_command.arg("--engine").arg(&engine);
    // And the shell's controllers page talks to the controller program: this process was started from the folder
    // that holds it, so it says which one — a copy installed elsewhere on the path used to answer instead, with
    // an older set of arguments (owner's report: the settings window read nothing from it).
    shell_command.env(
        "DJ_CONTROLLER",
        std::path::Path::new(&engine)
            .parent()
            .map(|folder| folder.join(program("dj-controller")))
            .unwrap_or_default(),
    );
    if engine_owned {
        shell_command.env("HAULER_LAUNCHER_REQUEST", &control_path);
    }
    // The shell applies its own priority early in main(), before Qt creates its threads.
    // Passing the setting through the environment keeps the UI independent of the
    // engine's process scheduling; the engine reads the same setting for itself.
    let ui_priority = dj_config::Config::load_or_default(None)
        .map(|(config, _)| config.realtime.ui_priority.as_str().to_string())
        .unwrap_or_else(|_| "normal".to_string());
    shell_command.env("HAULER_UI_PRIORITY_LEVEL", ui_priority);
    shell_command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut shell = shell_command
        .spawn()
        .map_err(|error| format!("the shell did not start: {error}"))?;
    let status = loop {
        if let Some(status) = shell
            .try_wait()
            .map_err(|error| format!("the shell could not be waited for: {error}"))?
        {
            break status;
        }
        if engine_owned {
            handle_control_request(
                &control_path,
                &folder,
                &engine,
                &mut engine_process,
                &mut controller_process,
                options,
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // The panel must not outlive the program: the buttons would stay lit on a closed application, and nobody could tell
    // whether it is running (owner's report, 24.11). The service goes first, so nothing can repaint the panel after the
    // dark report, and then the dark report goes to the device.
    if let Some(mut service) = controller_process.take() {
        let _ = service.kill();
        let _ = service.wait();
    }
    panel_out(&folder);
    // The engine must not outlive the application. On Linux the parent-death signal does it, and the idle exit covers a
    // shell that lost its connection; on Windows there is neither a signal nor a job object, and the idle exit does not
    // cover an engine whose audio device keeps its loop busy — the record went on playing with no program in sight
    // (owner's report on Windows, 27.11). Stopping it here is the one place that knows the shell has gone.
    if let Some(mut engine) = engine_process.take() {
        say(options, "engine: stopping it with the shell");
        if let Err(error) = engine.kill() {
            append_log(
                "dj-launcher",
                &format!("engine: could not be stopped ({error})"),
            );
        }
        let _ = engine.wait();
    }
    Ok(status.code().unwrap_or(0).clamp(0, 255) as u8)
}

/// Where ONNX Runtime and the NVIDIA libraries sit in the application's store: `<data>/hauler-dj/models/<id>/<variant>/<version>/lib`.
///
/// Windows loads them by PATH, and PATH is read once, when a process starts. Setting it inside the process that needs it
/// is `unsafe` in Rust 2024 — which this workspace forbids — and is the wrong shape anyway: the loader has already read
/// the environment by then. So the launcher, which is the one thing that starts the engine, hands the search path to the
/// child it spawns.
fn dll_directories() -> Vec<PathBuf> {
    let Some(base) = dj_paths::data_dir() else {
        return Vec::new();
    };
    let models = base.join("hauler-dj").join("models");
    let mut found: Vec<PathBuf> = Vec::new();
    let Ok(packages) = std::fs::read_dir(&models) else {
        return Vec::new();
    };
    for package in packages.flatten() {
        let Ok(variants) = std::fs::read_dir(package.path()) else {
            continue;
        };
        for variant in variants.flatten() {
            let Ok(versions) = std::fs::read_dir(variant.path()) else {
                continue;
            };
            for version in versions.flatten() {
                let lib = version.path().join("lib");
                if lib.is_dir() {
                    found.push(lib);
                }
            }
        }
    }
    found.sort();
    found
}

/// The file the shell writes when the DJ asks for an engine or controller restart.
///
/// It lives beside the instance lock, in the runtime folder when there is one, so two installations and two
/// test runs never share a request.
fn request_file() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(dj_paths::data_dir)
        .unwrap_or_else(std::env::temp_dir);
    let directory = base.join("hauler-dj");
    let _ = std::fs::create_dir_all(&directory);
    directory.join("launcher.request")
}

/// Apply one request from the shell, if there is one. A bad or stale request is removed and logged, never retried
/// for ever: the next press writes a fresh file.
fn handle_control_request(
    path: &Path,
    folder: &Path,
    engine: &Path,
    engine_process: &mut Option<Child>,
    controller_process: &mut Option<Child>,
    options: &Options,
) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let _ = std::fs::remove_file(path);
    match text.trim() {
        "restart-engine" => {
            say(options, "engine: restarting at the shell's request");
            stop_engine(engine_process);
            if let Some(mut service) = controller_process.take() {
                let _ = service.kill();
                let _ = service.wait();
            }
            match start_engine_and_wait(engine, options) {
                Some(process) => {
                    *engine_process = Some(process);
                    *controller_process = start_controller(folder, options);
                }
                None => {
                    append_log(
                        "dj-launcher",
                        "engine: the requested restart did not bring the engine up",
                    );
                }
            }
        }
        "restart-controller" => {
            say(options, "controller: restarting at the shell's request");
            if let Some(mut service) = controller_process.take() {
                let _ = service.kill();
                let _ = service.wait();
            }
            *controller_process = start_controller(folder, options);
        }
        other => {
            append_log(
                "dj-launcher",
                &format!("engine: ignoring an unknown request {other:?}"),
            );
        }
    }
}

/// Start the engine and wait for its endpoint, logging why when it does not come up.
fn start_engine_and_wait(engine: &Path, options: &Options) -> Option<Child> {
    let mut process = match start_engine(engine) {
        Ok(process) => process,
        Err(error) => {
            append_log("dj-launcher", &error);
            return None;
        }
    };
    match wait_for_endpoint_while_alive(&mut process, options.timeout) {
        Ok(()) => {
            say(options, "engine ready");
            Some(process)
        }
        Err(reason) => {
            append_log(
                "dj-launcher",
                &format!("{reason}\n(the log is {})", log_hint()),
            );
            let _ = process.kill();
            let _ = process.wait();
            None
        }
    }
}

/// Ask the running engine to leave over the bridge and wait for the child, with a hard stop as the last word.
fn stop_engine(engine_process: &mut Option<Child>) {
    let Some(mut child) = engine_process.take() else {
        return;
    };
    let endpoint = dj_paths::default_endpoint();
    if let Ok((mut client, _welcome)) =
        dj_bridge::connect_with_timeout(&endpoint, Some(Duration::from_secs(2)))
    {
        let _ = client.send_client(&dj_bridge::ClientMessage::Quit);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

/// The engine, with the lifeline that makes it die with this process on Linux.
fn start_engine(engine: &Path) -> Result<Child, String> {
    let mut command = Command::new(engine);
    // An empty device name is a placeholder, not a choice: it tells the engine "I have no name to give you, ask the
    // settings file". That is where the DJ picks the interface, and getting it wrong sounds exactly like "no sound
    // but the meter is lit" — the engine used to read the empty name as "the system's own output" instead.
    command.arg("--device").arg("");
    command.stdin(Stdio::null());
    if cfg!(windows) {
        // Nothing to inherit and nothing to allocate: the engine keeps its own log file, and an inherited console
        // handle is what makes a windowed launcher grow a console under Wine.
        command.stdout(Stdio::null());
        command.stderr(Stdio::null());
        // The CUDA libraries and ONNX Runtime itself: the engine's provider loads them by name, and the loader looks
        // along PATH — set here, once, for the child, because it cannot be set inside the child.
        let directories = dll_directories();
        if !directories.is_empty() {
            let mut search = directories;
            search.extend(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ));
            match std::env::join_paths(&search) {
                Ok(joined) => {
                    command.env("PATH", joined);
                }
                Err(error) => eprintln!("dj-launcher: the search path is unusable: {error}"),
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The engine is a console program. Started from a windowed launcher without this flag, Windows gives it a
        // console of its own — a black window that stays on screen for as long as the engine runs (owner's
        // report, 2026-11-20). The console still exists; nobody sees it.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    attach_lifeline(&mut command);
    command
        .spawn()
        .map_err(|error| format!("the engine did not start: {error}"))
}

/// The controller service, when the settings file asks for one.
///
/// Everything about this function is "off means absent": no setting means no process, a driver of `none` means no
/// process, and a binary that is not there is a line in the log instead of a failed start — a machine that never had
/// the service must still play records.
fn start_controller(folder: &Path, options: &Options) -> Option<Child> {
    let (config, _) = dj_config::Config::load_or_default(None).ok()?;
    if !config.controller.enabled {
        // Silence here is what "the buttons are dark and nothing says why" looked like: the switch is off, and the
        // log says so in the one place a person looks first (owner's report, 23.11).
        append_log(
            "dj-launcher",
            "controller: off in settings (Settings -> Controller -> Use the controller) — no panel to light",
        );
        return None;
    }
    if config.controller.devices().is_empty() {
        say(
            options,
            "controller: switched on in settings, but no device is chosen — nothing to start",
        );
        return None;
    }
    if !config
        .controller
        .devices()
        .iter()
        .any(|device| device.enabled)
    {
        say(
            options,
            "controller: devices are registered, but none is enabled — flip the Use switch of one to start it",
        );
        return None;
    }
    let binary = folder.join(program("dj-controller"));
    // Which file is started, and how old it is: "I rebuilt but the panel is dark" is answered by this one line, the way
    // the shell's own line answers it.
    let age = std::fs::metadata(&binary)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .map(|age| format!(", built {} min ago", age.as_secs() / 60))
        .unwrap_or_default();
    append_log(
        "dj-launcher",
        &format!("controller: starting {}{age}", binary.display()),
    );
    if !binary.is_file() {
        say(
            options,
            &format!(
                "controller: no {} beside me — carrying on without it",
                binary.display()
            ),
        );
        return None;
    }
    let mut command = Command::new(&binary);
    // Started without a task, the service printed its usage and left — and nobody saw it, because its output went to
    // /dev/null. That is what "I start the application and the buttons do not light" looked like (owner's report,
    // 23.11). It is started for the one job it has: paint the panel from the engine's snapshots.
    // One process for both halves of the panel: the lights and the buttons. Reading the device in one process and
    // writing it in another splits the reports between them, so the service does both.
    command
        .arg("--serve")
        .arg("--engine")
        .arg(dj_paths::default_endpoint());
    command.stdin(Stdio::null());
    command.stdout(Stdio::null());
    // Its words go beside the engine's own log instead of nowhere: a service that cannot open the panel has to say why.
    match controller_log() {
        Some(file) => {
            let copy = file.try_clone();
            command.stdout(file);
            match copy {
                Ok(copy) => {
                    command.stderr(copy);
                }
                Err(_) => {
                    command.stderr(Stdio::null());
                }
            }
        }
        None => {
            command.stdout(Stdio::null());
            command.stderr(Stdio::null());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A console program started from a windowed launcher would grow a black window of its own.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    attach_lifeline(&mut command);
    match command.spawn() {
        Ok(child) => {
            say(
                options,
                &format!("controller: started {}", binary.display()),
            );
            Some(child)
        }
        Err(error) => {
            say(
                options,
                &format!(
                    "controller: {} did not start ({error}); carrying on without it",
                    binary.display()
                ),
            );
            None
        }
    }
}

/// Puts the panel out on the way out — the buttons and the screens, one after the other — and does not wait for it
/// long: a program that cannot close is worse than a panel left lit.
fn panel_out(folder: &Path) {
    lights_out(folder, "--lights-off");
    // The screens latch their last picture the way the buttons latch their colour, so the last thing they are shown is
    // the program itself: its emblem on the left and its name on the right (owner's request, 25.11). A closed
    // application that still shows the last track of the night reads as one that is playing it.
    lights_out(folder, "--farewell");
}

/// One command that puts part of the panel out, and a short wait for it.
fn lights_out(folder: &Path, what: &str) {
    let binary = folder.join(program("dj-controller"));
    if !binary.is_file() {
        return;
    }
    let mut command = Command::new(&binary);
    command.arg(what).stdin(Stdio::null());
    // The words go to the service's own log: "the panel is dark" or "no panel to darken" is the last thing a person
    // reads after closing the window, and it answers whether the lights went out.
    match controller_log() {
        Some(file) => {
            let copy = file.try_clone();
            command.stdout(file);
            match copy {
                Ok(copy) => {
                    command.stderr(copy);
                }
                Err(_) => {
                    command.stderr(Stdio::null());
                }
            }
        }
        None => {
            command.stdout(Stdio::null());
            command.stderr(Stdio::null());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(mut child) = command.spawn() else {
        return;
    };
    // One second each: the way out now asks two commands — the lights and the screens — and the panel must be dark in
    // about the time one command used to take, or a check that measures the exit starts measuring the wait.
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(_) => break,
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The file the controller service writes to: beside the launcher's own log, so one folder answers "why is nothing
/// lit".
fn controller_log() -> Option<std::fs::File> {
    let folder = dj_paths::data_dir()?;
    let path = folder.join("hauler-dj").join("logs").join("controller.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

/// Makes a child die with this process on Linux.
///
/// On other systems the child watches its parent by itself, or the system kills it with the session.
#[cfg(unix)]
fn attach_lifeline(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    #[allow(unsafe_code)]
    // SAFETY: `pre_exec` runs between fork and exec; the only call is `prctl`, which is async-signal-safe
    // and touches nothing this process owns.
    unsafe {
        command.pre_exec(|| {
            rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM))
                .map_err(std::io::Error::from)
        });
    }
}

/// Nothing to attach: Windows has no parent-death signal and the launcher owns no job object, so the engine is stopped
/// on the way out instead (`run`), and macOS closes children with the session.
#[cfg(not(unix))]
fn attach_lifeline(_command: &mut Command) {}

/// Waits until a client can actually talk to the engine, not merely until the file exists.
///
/// A socket file appears before the engine listens on it, and an endpoint file appears before the port is
/// bound: connecting is the only honest question.
/// Waits for the engine, and stops waiting when it dies.
///
/// A settings file the engine cannot read ends the engine immediately; waiting the full twenty seconds for an endpoint
/// that will never appear looks exactly like a hang, and says nothing about why (owner's report, 21.11).
fn wait_for_endpoint_while_alive(child: &mut Child, timeout: Duration) -> Result<(), String> {
    let endpoint = dj_paths::default_endpoint();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if endpoint.exists() && connect_once(&endpoint) {
            return Ok(());
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("cannot ask after the engine: {error}"))?
        {
            let hint = early_exit_hint(&status)
                .map(|hint| format!("\n{hint}"))
                .unwrap_or_default();
            return Err(format!(
                "the engine stopped at start ({status}).{hint}\n{}",
                engine_log_tail()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // Which of the two it was matters: no endpoint at all is an engine that never started, an endpoint that will not
    // take a connection is one that started and cannot serve. The line says which, so the next report does not have to.
    let state = if !endpoint.exists() {
        String::from("there is no endpoint file")
    } else if connect_once(&endpoint) {
        String::from("the endpoint answers now, but it did not inside the window")
    } else {
        String::from("the endpoint is there and refuses a connection")
    };
    Err(format!(
        "the engine did not answer within {:.0} s ({state}). Its log ends with:\n{}",
        timeout.as_secs_f64(),
        engine_log_tail()
    ))
}

/// What an exit code means when the program never got as far as writing a log of its own.
///
/// `0xC0000135` is Windows' `STATUS_DLL_NOT_FOUND`: a library the exe was built against is not beside it. The engine
/// writes nothing in that case — it never starts — so the tail the launcher prints belongs to *another* run, and a
/// report of this read as "the engine is alive and answering" while it was not (owner's log, 2026-11-28: an engine from
/// an earlier evening was still on the endpoint). Naming the code turns three days of guessing into one rebuild.
fn early_exit_hint(status: &std::process::ExitStatus) -> Option<String> {
    #[cfg(windows)]
    {
        if let Some(code) = status.code() {
            if code as u32 == 0xC000_0135 {
                return Some(String::from(
                    "0xC0000135 is \"a library the engine was built against is not in this folder\": rebuild the package \
                     with `scripts/windows.sh --dist`, which copies the runtime DLLs the binaries name, instead of \
                     copying the exes by hand",
                ));
            }
        }
    }
    let _ = status;
    None
}

/// The last lines the engine wrote, so a start that failed says why without anyone opening a file by hand.
fn engine_log_tail() -> String {
    let Some(path) =
        dj_paths::data_dir().map(|base| base.join("hauler-dj").join("logs").join("dj-engine.log"))
    else {
        return String::from("(no log)");
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return format!("(no log at {})", path.display());
    };
    // How old the file is, said out loud: an engine that died before its first line leaves the *previous* run's tail
    // behind, and read without the age it looks like this engine's own last words.
    let age = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .map(|age| {
            if age.as_secs() < 120 {
                format!("{} s", age.as_secs())
            } else {
                format!("{} min", age.as_secs() / 60)
            }
        })
        .unwrap_or_else(|| String::from("an unknown time"));
    let header = format!("(the file was last written {age} ago)");
    let lines: Vec<&str> = text.lines().rev().take(8).collect();
    if lines.is_empty() {
        // A settings file the engine cannot read stops it before the first log line, and the engine's own message is the
        // one the terminal already shows. Saying "its log ends with:" and nothing after it reads as a bug.
        return String::from(
            "(the log is empty: the engine stopped before writing one; its own message is above)",
        );
    }
    let mut tail: Vec<&str> = lines.into_iter().collect();
    tail.reverse();
    format!("{header}\n{}", tail.join("\n"))
}

#[cfg(unix)]
fn connect_once(endpoint: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(endpoint).is_ok()
}

#[cfg(windows)]
fn connect_once(endpoint: &Path) -> bool {
    // On Windows the endpoint file holds `127.0.0.1:port`, written once the listener is bound.
    let Ok(text) = std::fs::read_to_string(endpoint) else {
        return false;
    };
    text.trim()
        .parse::<std::net::SocketAddr>()
        .map(|address| {
            std::net::TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok()
        })
        .unwrap_or(false)
}

/// One launcher at a time, and the second one still opens the shell.
///
/// The lock is a file nobody else may open: `flock` on Linux, and on Windows the file is opened with a share
/// mode of zero, which makes a second open fail the same way. No named mutex, no FFI.
enum InstanceLock {
    Held(LockGuard),
    Taken,
}

impl InstanceLock {
    fn acquire(folder: &Path) -> Self {
        let file = lock_file(folder);
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match LockGuard::open(&file) {
            Some(guard) => Self::Held(guard),
            None => Self::Taken,
        }
    }
}

/// Where the lock lives: the runtime folder when there is one, else the data folder.
fn lock_file(_folder: &Path) -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(dj_paths::data_dir)
        .unwrap_or_else(std::env::temp_dir);
    base.join("hauler-dj").join("launcher.lock")
}

/// The held lock. Dropping it releases the lock and leaves the file (removing it would race the next launcher).
struct LockGuard {
    /// Held for its lifetime: the lock lives exactly as long as this descriptor.
    _file: std::fs::File,
}

impl LockGuard {
    #[cfg(unix)]
    fn open(path: &Path) -> Option<Self> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .ok()?;
        // `flock` is released by the kernel when the descriptor closes, so a killed launcher cannot leave a
        // stale lock behind.
        match rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Some(Self { _file: file }),
            Err(_) => None,
        }
    }

    #[cfg(windows)]
    fn open(path: &Path) -> Option<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        // Share mode zero: a second open of the same file fails while this one is open, which is exactly the
        // named mutex without the FFI.
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .share_mode(0)
            .open(path)
            .ok()?;
        Some(Self { _file: file })
    }

    #[cfg(not(any(unix, windows)))]
    fn open(_path: &Path) -> Option<Self> {
        None
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        // The descriptor closes with the guard, and with it the lock; the file itself stays, because removing
        // it would race a launcher that has just opened it.
    }
}

/// Where the shell is, when the caller did not say.
///
/// A distribution keeps it beside the launcher, and that is the first place to look. A source tree builds the
/// shell with CMake into its own folder, so the launcher looks there too: without this it is only usable from a
/// package, and `cargo run -p dj-launcher` ends with "no shell" (owner's report, 2026-11-20).
fn find_shell(folder: &Path, options: &Options) -> Option<PathBuf> {
    let name = program("dj-ui");
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(named) = std::env::var_os("HAULER_UI") {
        candidates.push(PathBuf::from(named));
    }
    candidates.push(folder.join(&name));
    for path in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        candidates.push(path.join(&name));
    }
    // The build trees this project writes: the gate's own, and one made by hand.
    if let Some(cache) = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
    {
        candidates.push(
            cache
                .join("dj-platform-ui-build")
                .join("apps/dj-ui")
                .join(&name),
        );
    }
    if let Ok(working) = std::env::current_dir() {
        candidates.push(working.join("build").join("apps/dj-ui").join(&name));
    }
    // The newest of them wins, not the first in the list.
    //
    // A build folder from a previous month sits in the tree, and the first match made the launcher start a shell without
    // the settings the tree had just gained: the DJ rebuilds, runs, and sees the old window (owner's report, 21.11).
    // `$HAULER_UI` still wins outright — a person naming a file means that file.
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for candidate in &candidates {
        say(
            options,
            &format!("shell: looking at {}", candidate.display()),
        );
        let Ok(meta) = std::fs::metadata(candidate) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        if best.as_ref().is_none_or(|(newest, _)| modified > *newest) {
            best = Some((modified, candidate.clone()));
        }
    }
    best.map(|(_, path)| path)
}

/// `dj-engine` or `dj-engine.exe`, depending on the platform.
fn program(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// Where the engine writes, for the one message that matters when it does not come up.
fn log_hint() -> String {
    dj_paths::data_dir()
        .map(|folder| {
            folder
                .join("hauler-dj")
                .join("logs")
                .join("dj-engine.log")
                .display()
                .to_string()
        })
        .unwrap_or_else(|| "the engine's log".to_string())
}

fn say(options: &Options, text: &str) {
    if !options.verbose {
        return;
    }
    // A windowed program that writes to a console gets one: Windows allocates a console for the write, and Wine
    // opens a window for it. So the words go into the launcher's own journal, and only a platform that has a
    // terminal to read them from prints them as well (owner's report, 2026-11-20).
    append_log("dj-launcher", text);
    if cfg!(unix) {
        println!("dj-launcher: {text}");
    }
}

/// Write to the launcher's log, and to the terminal when there is one.
///
/// Windows is the reason for the split: a windowed program that writes to stderr gets a console allocated for the write,
/// which is a black window under Wine. A unix start from a shell is a person waiting to read it.
fn report(prefix: &str, text: &str) {
    append_log(prefix, text);
    if cfg!(unix) {
        eprintln!("{prefix}: {text}");
    }
}

fn append_log(prefix: &str, text: &str) {
    let Some(folder) = dj_paths::data_dir() else {
        return;
    };
    let path = folder.join("hauler-dj").join("logs").join("launcher.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write as _;
        let _ = writeln!(file, "{prefix}: {text}");
    }
}

/// A line from the shell's own output, for the `--engine-only` mode's sibling: nothing, for now.
#[allow(dead_code)]
fn drain(reader: impl BufRead) -> Option<String> {
    BufReader::new(reader).lines().next().and_then(Result::ok)
}
