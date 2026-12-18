//! Cross-platform priority control for the three parts of the application.
//!
//! - The audio callback requests real-time scheduling (`SCHED_FIFO` on Linux,
//!   MMCSS `Pro Audio` on Windows, a time-constraint policy on macOS).
//! - Every other engine thread (and the UI process) uses one of five named
//!   classes, mapped to nice values on Unix and priority classes on Windows.
//!
//! FFI is unavoidable here. Every unsafe call is isolated in this crate and
//! carries a `SAFETY` comment; the rest of the tree keeps `unsafe_code = deny`.
#![allow(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

use serde::{Deserialize, Serialize};

/// Named priority class for all non-audio threads and the UI process.
///
/// The names are the settings values (`idle`, `below_normal`, `normal`,
/// `above_normal`, `high`). On Unix they map to nice 19/10/0/-5/-10; on
/// Windows to the matching process priority classes. Raising priority above
/// `normal` needs `CAP_SYS_NICE`/`RLIMIT_NICE` on Unix, while lowering it is
/// always allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Lowest: nice 19 / `IDLE_PRIORITY_CLASS`.
    Idle,
    /// Below normal: nice 10 / `BELOW_NORMAL_PRIORITY_CLASS`.
    BelowNormal,
    /// Normal: nice 0 / `NORMAL_PRIORITY_CLASS`.
    #[default]
    Normal,
    /// Above normal: nice -5 / `ABOVE_NORMAL_PRIORITY_CLASS` (privilege on Unix).
    AboveNormal,
    /// High: nice -10 / `HIGH_PRIORITY_CLASS` (privilege on Unix).
    High,
}

impl Level {
    /// Every accepted value, in increasing priority order.
    pub const ALL: [Self; 5] = [
        Self::Idle,
        Self::BelowNormal,
        Self::Normal,
        Self::AboveNormal,
        Self::High,
    ];

    /// The spelling used in `config.toml` and in the settings window.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::BelowNormal => "below_normal",
            Self::Normal => "normal",
            Self::AboveNormal => "above_normal",
            Self::High => "high",
        }
    }

    /// Unix nice value corresponding to this level.
    ///
    /// The mapping is monotonic with the named levels; negative values are the
    /// ones requiring a privilege on Linux and macOS.
    pub const fn nice(self) -> i32 {
        match self {
            Self::Idle => 19,
            Self::BelowNormal => 10,
            Self::Normal => 0,
            Self::AboveNormal => -5,
            Self::High => -10,
        }
    }
}

/// Why scheduling the audio callback or setting a priority class failed.
///
/// Kept small and allocation-free: the audio callback stores the encoded code
/// in an atomic and the control thread turns it into text later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealtimeError {
    /// The platform has no implementation for this operation.
    UnsupportedPlatform,
    /// The request was outside the accepted range (audio priority is 1..=95).
    OutOfRange(u8),
    /// The process lacks the privilege for the requested policy or nice level.
    PermissionDenied,
    /// Any other OS error code (errno on Unix, Win32 error on Windows).
    Os(i32),
}

impl RealtimeError {
    /// Encode for storing in an atomic integer inside the audio callback.
    pub const fn code(self) -> i32 {
        match self {
            Self::PermissionDenied => 1,
            Self::UnsupportedPlatform => 2,
            Self::OutOfRange(priority) => 100 + priority as i32,
            Self::Os(errno) => 1_000 + errno,
        }
    }

    /// Decode a code produced by [`RealtimeError::code`].
    pub const fn from_code(code: i32) -> Self {
        match code {
            1 => Self::PermissionDenied,
            2 => Self::UnsupportedPlatform,
            100..=195 => Self::OutOfRange((code - 100) as u8),
            1_000.. => Self::Os(code - 1_000),
            _ => Self::Os(code),
        }
    }
}

impl std::fmt::Display for RealtimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedPlatform => write!(f, "not implemented on this platform"),
            Self::OutOfRange(priority) => {
                write!(f, "audio real-time priority {priority} is outside 1..=95")
            }
            Self::PermissionDenied => write!(
                f,
                "permission denied (raise rtprio/RLIMIT_NICE or run with the privilege granted by the package)"
            ),
            Self::Os(code) => write!(f, "OS error {code}"),
        }
    }
}

impl std::error::Error for RealtimeError {}

#[cfg(unix)]
fn last_unix_error() -> RealtimeError {
    let raw = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    if raw == libc::EPERM || raw == libc::EACCES {
        RealtimeError::PermissionDenied
    } else {
        RealtimeError::Os(raw)
    }
}

#[cfg(windows)]
fn last_windows_error() -> RealtimeError {
    // ERROR_ACCESS_DENIED
    let raw = unsafe {
        // SAFETY: GetLastError has no preconditions and only reads thread-local state.
        windows_sys::Win32::Foundation::GetLastError() as i32
    };
    if raw == 5 {
        RealtimeError::PermissionDenied
    } else {
        RealtimeError::Os(raw)
    }
}

/// Set the priority class of the current thread / process for non-audio work.
///
/// Call this early, before spawning worker threads or creating the Qt
/// application: Linux keeps nice per thread and children inherit the value
/// from the creating thread; Windows sets the process priority class, which
/// every existing and future thread inherits.
#[cfg(target_os = "linux")]
pub fn apply_current_thread(level: Level) -> Result<(), RealtimeError> {
    // Nice is per thread on Linux, so early startup is the only moment when
    // setting one thread reaches every worker. Walk the existing tasks too:
    // anything a library created before the settings were read is lowered as
    // well, and future threads inherit the creative thread's nice value.
    let nice = level.nice();
    let mut first_error = None;
    let mut saw_task = false;
    if let Ok(tasks) = std::fs::read_dir("/proc/self/task") {
        for entry in tasks.flatten() {
            let Some(tid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<libc::id_t>().ok())
            else {
                continue;
            };
            saw_task = true;
            // SAFETY: setpriority with PRIO_PROCESS and a numeric TID only
            // changes the scheduling nice value of that thread in our process.
            let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, tid, nice) };
            if result != 0 {
                let error = last_unix_error();
                if !matches!(error, RealtimeError::Os(code) if code == libc::ESRCH) {
                    first_error.get_or_insert(error);
                }
            }
        }
    }
    if !saw_task {
        // SAFETY: fall back to the calling thread when procfs is unavailable.
        let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, nice) };
        if result != 0 {
            return Err(last_unix_error());
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// macOS has a process-wide nice value; apply it to the calling process.
#[cfg(target_os = "macos")]
pub fn apply_current_thread(level: Level) -> Result<(), RealtimeError> {
    // SAFETY: setpriority takes plain integers; PRIO_PROCESS with id 0 means
    // the calling process on macOS.
    let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, level.nice()) };
    if result == 0 {
        Ok(())
    } else {
        Err(last_unix_error())
    }
}

/// Other Unix systems share the POSIX process-level call.
#[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
pub fn apply_current_thread(level: Level) -> Result<(), RealtimeError> {
    // SAFETY: setpriority takes plain integers; PRIO_PROCESS with id 0 means
    // the calling process on POSIX systems.
    let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, level.nice()) };
    if result == 0 {
        Ok(())
    } else {
        Err(last_unix_error())
    }
}

/// Set the Windows process priority class for non-audio work.
#[cfg(windows)]
pub fn apply_current_thread(level: Level) -> Result<(), RealtimeError> {
    use windows_sys::Win32::System::Threading::{
        ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess,
        HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, SetPriorityClass,
    };
    let class = match level {
        Level::Idle => IDLE_PRIORITY_CLASS,
        Level::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
        Level::Normal => NORMAL_PRIORITY_CLASS,
        Level::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
        Level::High => HIGH_PRIORITY_CLASS,
    };
    // SAFETY: GetCurrentProcess returns a pseudo-handle that must not be closed;
    // SetPriorityClass accepts it and only changes the current process.
    let result = unsafe {
        let process = GetCurrentProcess();
        SetPriorityClass(process, class)
    };
    if result != 0 {
        Ok(())
    } else {
        Err(last_windows_error())
    }
}

/// Fallback for the audio thread when real-time scheduling is denied: keep
/// the audio callback at least at normal priority. On Windows this is a
/// thread priority, not a process-class change, so the engine workers stay at
/// their configured class.
#[cfg(target_os = "linux")]
pub fn apply_audio_fallback() -> Result<(), RealtimeError> {
    // SAFETY: setpriority on the calling thread with nice 0 is always allowed.
    let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, Level::Normal.nice()) };
    if result == 0 {
        Ok(())
    } else {
        Err(last_unix_error())
    }
}

/// macOS nice is process-wide, so changing it in the fallback would also lift
/// every engine worker above its configured class; leave the process level.
#[cfg(target_os = "macos")]
pub fn apply_audio_fallback() -> Result<(), RealtimeError> {
    Ok(())
}

/// Other Unix systems: best effort at normal nice for the process.
#[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
pub fn apply_audio_fallback() -> Result<(), RealtimeError> {
    // SAFETY: setpriority with nice 0 is always allowed.
    let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, Level::Normal.nice()) };
    if result == 0 {
        Ok(())
    } else {
        Err(last_unix_error())
    }
}

/// Windows fallback: raise only the callback thread inside the engine process.
#[cfg(windows)]
pub fn apply_audio_fallback() -> Result<(), RealtimeError> {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    };
    // SAFETY: GetCurrentThread returns a pseudo-handle for the calling thread.
    let result = unsafe {
        let thread = GetCurrentThread();
        SetThreadPriority(thread, THREAD_PRIORITY_HIGHEST)
    };
    if result != 0 {
        Ok(())
    } else {
        Err(last_windows_error())
    }
}

/// Put the calling thread into a real-time scheduling class for audio.
///
/// Linux: `SCHED_FIFO` with `priority` (1..=95). Windows: MMCSS `Pro Audio`
/// with `AVRT_PRIORITY_NORMAL` below 20, `HIGH` for 20..49 and `CRITICAL` for
/// 50+. macOS: `THREAD_TIME_CONSTRAINT_POLICY` (10 ms period, 1 ms
/// computation, 5 ms constraint); the numeric priority is validated but Mach's
/// time-constraint policy has no FIFO priority scale.
#[cfg(target_os = "linux")]
pub fn apply_realtime(priority: u8) -> Result<(), RealtimeError> {
    if !(1..=95).contains(&priority) {
        return Err(RealtimeError::OutOfRange(priority));
    }
    let param = libc::sched_param {
        sched_priority: i32::from(priority),
    };
    // SAFETY: sched_setscheduler with pid 0 targets the calling thread; the
    // pointer to the stack-allocated sched_param is valid for the call.
    let result = unsafe { libc::sched_setscheduler(0, libc::SCHED_FIFO, &param) };
    if result == 0 {
        Ok(())
    } else {
        Err(last_unix_error())
    }
}

/// Windows: MMCSS Pro Audio, with AVRT priority selected by the 1..=95 value.
#[cfg(windows)]
pub fn apply_realtime(priority: u8) -> Result<(), RealtimeError> {
    use windows_sys::Win32::System::Threading::{
        AVRT_PRIORITY_CRITICAL, AVRT_PRIORITY_HIGH, AVRT_PRIORITY_NORMAL,
        AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, AvSetMmThreadPriority,
    };
    if !(1..=95).contains(&priority) {
        return Err(RealtimeError::OutOfRange(priority));
    }
    // "Pro Audio" + NUL, as UTF-16 code units. Kept on the stack so the
    // callback does not allocate while requesting the scheduling class.
    const PRO_AUDIO: [u16; 10] = [
        b'P' as u16,
        b'r' as u16,
        b'o' as u16,
        b' ' as u16,
        b'A' as u16,
        b'u' as u16,
        b'd' as u16,
        b'i' as u16,
        b'o' as u16,
        0,
    ];
    let avrt_priority = if priority >= 50 {
        AVRT_PRIORITY_CRITICAL
    } else if priority >= 20 {
        AVRT_PRIORITY_HIGH
    } else {
        AVRT_PRIORITY_NORMAL
    };
    let mut task_index = 0u32;
    // SAFETY: PRO_AUDIO is a NUL-terminated UTF-16 string valid for the call;
    // task_index is a valid mutable out-pointer.
    let handle = unsafe { AvSetMmThreadCharacteristicsW(PRO_AUDIO.as_ptr(), &mut task_index) };
    if handle.is_null() {
        return Err(last_windows_error());
    }
    // SAFETY: handle came from AvSetMmThreadCharacteristicsW and is a valid
    // MMCSS handle for this thread.
    let result = unsafe { AvSetMmThreadPriority(handle, avrt_priority) };
    if result == 0 {
        let error = last_windows_error();
        // SAFETY: handle is a live MMCSS registration from the call above.
        unsafe {
            AvRevertMmThreadCharacteristics(handle);
        }
        return Err(error);
    }
    Ok(())
}

/// macOS: Mach time-constraint policy for the calling thread.
#[cfg(target_os = "macos")]
pub fn apply_realtime(priority: u8) -> Result<(), RealtimeError> {
    if !(1..=95).contains(&priority) {
        return Err(RealtimeError::OutOfRange(priority));
    }
    let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: timebase is a valid out-pointer; mach_timebase_info fills it.
    let info = unsafe { libc::mach_timebase_info(&mut timebase) };
    if info != 0 {
        return Err(RealtimeError::Os(info));
    }
    let ticks = |micros: u32| -> u32 {
        let nanos = u64::from(micros) * 1_000;
        let numerator = u64::from(timebase.denom.max(1));
        let denominator = u64::from(timebase.numer.max(1));
        u32::try_from(nanos.saturating_mul(numerator) / denominator).unwrap_or(u32::MAX)
    };
    let mut policy = libc::thread_time_constraint_policy {
        period: ticks(10_000),
        computation: ticks(1_000),
        constraint: ticks(5_000),
        preemptible: 1,
    };
    // SAFETY: pthread_mach_thread_np returns the Mach port of the calling
    // thread; policy is a valid thread_time_constraint_policy on the stack.
    let result = unsafe {
        let thread = libc::pthread_mach_thread_np(libc::pthread_self());
        libc::thread_policy_set(
            thread,
            libc::THREAD_TIME_CONSTRAINT_POLICY,
            &mut policy as *mut _ as libc::thread_policy_t,
            libc::THREAD_TIME_CONSTRAINT_POLICY_COUNT,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(RealtimeError::Os(result))
    }
}

/// Every other platform: priority control is not implemented.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn apply_realtime(_priority: u8) -> Result<(), RealtimeError> {
    Err(RealtimeError::UnsupportedPlatform)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn apply_current_thread(_level: Level) -> Result<(), RealtimeError> {
    Err(RealtimeError::UnsupportedPlatform)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn apply_audio_fallback() -> Result<(), RealtimeError> {
    Err(RealtimeError::UnsupportedPlatform)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_have_the_documented_nice_values() {
        assert_eq!(Level::Idle.nice(), 19);
        assert_eq!(Level::BelowNormal.nice(), 10);
        assert_eq!(Level::Normal.nice(), 0);
        assert_eq!(Level::AboveNormal.nice(), -5);
        assert_eq!(Level::High.nice(), -10);
        assert_eq!(Level::ALL.len(), 5);
        assert_eq!(Level::BelowNormal.as_str(), "below_normal");
    }

    #[test]
    fn settings_names_round_trip_through_serde() {
        for level in Level::ALL {
            let text = format!("\"{}\"", level.as_str());
            let Ok(parsed) = serde_json::from_str::<Level>(&text) else {
                panic!("level {text} did not parse");
            };
            assert_eq!(parsed, level);
        }
        assert!(serde_json::from_str::<Level>("\"urgent\"").is_err());
    }

    #[test]
    fn error_codes_round_trip() {
        for error in [
            RealtimeError::PermissionDenied,
            RealtimeError::UnsupportedPlatform,
            RealtimeError::OutOfRange(0),
            RealtimeError::OutOfRange(95),
            RealtimeError::Os(13),
        ] {
            assert_eq!(RealtimeError::from_code(error.code()), error);
        }
    }

    #[test]
    fn audio_priority_outside_the_fifo_range_is_refused() {
        assert_eq!(apply_realtime(0), Err(RealtimeError::OutOfRange(0)));
        assert_eq!(apply_realtime(96), Err(RealtimeError::OutOfRange(96)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_thread_asks_for_rt_and_falls_back_without_crashing() {
        let outcome = std::thread::spawn(|| apply_realtime(20));
        match outcome.join() {
            Ok(Ok(())) | Ok(Err(RealtimeError::PermissionDenied)) => {}
            Ok(Err(other)) => panic!("unexpected real-time error: {other}"),
            Err(_) => panic!("priority request thread panicked"),
        }
        let fallback = std::thread::spawn(apply_audio_fallback);
        match fallback.join() {
            Ok(Ok(())) => {}
            Ok(Err(error)) => panic!("audio fallback failed: {error}"),
            Err(_) => panic!("fallback thread panicked"),
        }
    }
}
