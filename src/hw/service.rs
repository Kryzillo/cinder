//! The Windows service: reads once a second while a Cinder window is open and writes the status file.
//!
//! It runs as SYSTEM, so it takes no request from anyone: no arguments beyond the fixed `--hw-service`, no
//! environment, no file outside its own folder (%ProgramFiles%\Cinder\Hardware, which takes an administrator to
//! write), save one: with case fan control on, the fan rules of the tune file named by the elevated setup, which can
//! ask for a speed from 20 to 100% and nothing else. Its settings are in config.json in that folder, written by the
//! elevated setup. What a normal user's program can
//! still do to it, none of which gains rights: start it, read its files, keep it running (any program named
//! cinder.exe in a user's session counts as a Cinder window), make it miss readings by holding the locks or the
//! status file it shares, and hold up Update… and Remove by keeping its files open. It can't hold the service
//! itself up by keeping one of those files busy: `watchdog` ends a loop that stands still.
//!
//! The decisions are plain functions at the top, tested on every system; the Windows calls are below.

use super::status::Status;
use std::fs;
use std::path::{Path, PathBuf};

/// The service's name in Windows' service manager.
pub const NAME: &str = "CinderHardware";
/// Its name in Windows' Services list.
pub const DISPLAY: &str = "Cinder hardware sensors";
/// What the Services list says about it.
pub const ABOUT: &str = "Reads this PC's processor and motherboard sensors through the PawnIO driver while Cinder is open, so that Cinder can show them. It sets case fan speeds only if you turn that on in Cinder, and never a power limit or voltage. Cinder's Settings removes it.";
/// The one sentence a build without PawnIO's modules has to say.
pub const NO_MODULES: &str = "This build of Cinder has no PawnIO modules.";

/// config.json's first setting: `{"board": true}` reads the motherboard's sensor chip. Anything else, a file that
/// isn't there included, leaves it off.
pub fn board_on(config: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(config).is_ok_and(|v| v.get("board") == Some(&serde_json::Value::Bool(true)))
}

/// config.json's other setting: the tune file whose fan rules the service follows. None: case fan control is off, as it
/// is without the chip's readings and for a path the elevated setup wouldn't have written.
pub fn fans_path(config: &[u8]) -> Option<String> {
    let path = serde_json::from_slice::<serde_json::Value>(config).ok()?.get("fans")?.as_str()?.to_string();
    (board_on(config) && crate::nvtask::tune_arg_ok(&path)).then_some(path)
}

/// How long to wait for the sensor chip's lock while Cinder runs a fan, in ms; 10 for a mere reading. Together with
/// the last hand-back's (`LAST_MS`) less than `STOP_MS`.
pub const HELD_MS: u32 = 500;
pub const LAST_MS: u32 = 1000;
const _: () = assert!(HELD_MS + LAST_MS < STOP_MS);

/// Whether a Cinder window is open, from every running program's file name and session: a cinder.exe in somebody's
/// session. Session 0 has no desktop; this service and NVIDIA tuning's task, both cinder.exe, run there.
pub fn window_open(programs: &[(String, u32)]) -> bool {
    programs.iter().any(|(name, session)| *session != 0 && name.eq_ignore_ascii_case("cinder.exe"))
}

/// Whether this pass looks for a Cinder window: every fifth, which is every 5 s. `pass` counts from 0.
pub fn looks(pass: u64) -> bool {
    pass.is_multiple_of(5)
}

/// Whether the service stops after a look: no Cinder window is open, and none has been for 15 s. `open`: `window_open`
/// of the running programs, None when Windows wouldn't list them (not knowing isn't a reason to stop); `without`:
/// seconds since one was last seen.
pub fn stop_now(open: Option<bool>, without: u64) -> bool {
    open == Some(false) && without >= 15
}

/// Whether to try opening the driver and its modules now: something is still closed, and the last try was 10 s ago
/// or more (`since`; None before the first). The user may be installing PawnIO, so it is tried again, but never in
/// a loop. The same brake is on finding the sensor chip again when it stops answering (`superio::read_or_find`).
pub fn try_again(closed: bool, since: Option<u64>) -> bool {
    closed && since.is_none_or(|s| s >= 10)
}

/// How long the loop gets to finish once the service was told to stop, in ms, before `watchdog` ends the process.
/// Less than the 2.75 s the set-up waits for a stop (`setup`'s `stop`), so its first try finds the service stopped.
pub const STOP_MS: u32 = 2000;
// (the set-up looks 12 times, 250 ms apart; checked when Cinder is built)
const _: () = assert!(STOP_MS < 11 * 250);

/// The wake-ups in a row at which `watchdog` takes the loop to be stuck.
pub const STUCK: u32 = 2;

/// The watchdog's count after one of its wake-ups (10 s apart): the wake-ups in a row at which the loop hadn't
/// `turned` since the one before. The loop turns once a second, so one such wake-up can be a PC that has just woken
/// from sleep; two in a row (`STUCK`) is a loop that stands still.
pub fn quiet(before: u32, turned: bool) -> u32 {
    if turned { 0 } else { before + 1 }
}

/// Each physical core's logical processors, numbered across processor groups in the system's order (the order of
/// the app's core list), cores in the order of their first one. `records`: what GetLogicalProcessorInformationEx
/// gives for RelationProcessorCore on 64-bit Windows; `sizes`: each group's processors.
pub fn cores(records: &[u8], sizes: &[u32]) -> Vec<Vec<usize>> {
    let number = |at: usize, len: usize| records.get(at..at + len).map(|b| b.iter().rev().fold(0u64, |n, byte| n << 8 | *byte as u64));
    let (mut out, mut at) = (Vec::new(), 0);
    // a record: its kind (4 bytes), its size (4), then for a core 22 bytes that aren't needed, how many groups it
    // spans (2, at 30) and for each a mask of its processors (8) and the group's number (2), 16 bytes in all
    while let (Some(kind), Some(size)) = (number(at, 4), number(at + 4, 4)) {
        if size < 8 {
            break;
        }
        if kind == 0 {
            let mut core = Vec::new();
            for g in 0..number(at + 30, 2).unwrap_or(0) as usize {
                let (Some(mask), Some(group)) = (number(at + 32 + g * 16, 8), number(at + 40 + g * 16, 2)) else { break };
                let before: usize = sizes.iter().take(group as usize).map(|s| *s as usize).sum();
                core.extend((0..64).filter(|bit| mask >> bit & 1 == 1).map(|bit| before + bit));
            }
            core.sort_unstable();
            if !core.is_empty() {
                out.push(core);
            }
        }
        at += size as usize;
    }
    out.sort();
    out
}

/// Puts the status document in `dir` under a new name and then renames it, so a reader never sees half of one.
/// (Not `settings::save_atomic`, which waits for the disk each time: this file is out of date in a second.)
pub fn write(dir: &Path, status: &Status) -> std::io::Result<()> {
    let tmp = dir.join("status.tmp");
    fs::write(&tmp, serde_json::to_vec(status)?)?;
    fs::rename(&tmp, dir.join("status.json"))
}

/// The service's log in its folder, for test reports: when it started and stopped and what kept it from reading.
/// Two files of 64 KiB at most: a full service.log becomes service.old.log.
pub struct Log {
    path: PathBuf,
    last: String,
    /// Lines that wait for `speak`: none are written under a lock that other programs wait for, nor before a fan was
    /// given back, as any program can hold up a write to this file. None: lines are written as they come.
    later: Option<Vec<String>>,
}

impl Log {
    pub fn new(dir: &Path) -> Log {
        Log { path: dir.join("service.log"), last: String::new(), later: None }
    }

    /// Adds a line with the time (UTC), unless it says what the last one said: a driver that isn't there is looked
    /// for every 10 s.
    pub fn say(&mut self, text: &str) {
        if text == self.last {
            return;
        }
        self.last = text.to_string();
        match &mut self.later {
            Some(lines) => lines.push(text.into()),
            None => self.write(text),
        }
    }

    /// Keeps the lines from here on in memory.
    pub fn hush(&mut self) {
        self.later.get_or_insert_default();
    }

    /// Writes what was kept, and the next ones as they come.
    pub fn speak(&mut self) {
        for line in self.later.take().unwrap_or_default() {
            self.write(&line);
        }
    }

    fn write(&self, text: &str) {
        use std::io::Write;
        if fs::metadata(&self.path).is_ok_and(|m| m.len() > 65536) {
            let _ = fs::rename(&self.path, self.path.with_extension("old.log"));
        }
        let now = crate::tune::unix_now();
        let ((y, mo, d), s) = (crate::history::date_of((now / 86400) as i64), now % 86400);
        if let Ok(mut file) = fs::OpenOptions::new().append(true).create(true).open(&self.path) {
            let _ = writeln!(file, "{y}-{mo:02}-{d:02} {:02}:{:02}:{:02}Z {text}", s / 3600, s % 3600 / 60, s % 60);
        }
    }
}

#[cfg(windows)]
pub use win::{give_back_now, run};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::hw::amd::Amd;
    use crate::hw::bus::Fail;
    use crate::hw::cpuid::{self, CpuId, Vendor};
    use crate::hw::fans::{self, Fans, Now, Tune};
    use crate::hw::intel::Intel;
    use crate::hw::pawnio::{self, Blobs, Lpc, Module, Msrs, Shared, Smns};
    use crate::hw::status::LAYOUT;
    use crate::hw::superio::{self, Chip};
    use crate::sys::wide;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, ERROR_FILE_NOT_FOUND, ERROR_RETRY, ERROR_TIMEOUT, GetLastError, HANDLE, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RegCloseKey, RegDeleteKeyValueW, RegDeleteTreeW, RegFlushKey, RegOpenKeyExW, RegSetKeyValueW};
    use windows_sys::Win32::System::RemoteDesktop::{WTS_CURRENT_SERVER_HANDLE, WTS_PROCESS_INFOW, WTSEnumerateProcessesW, WTSFreeMemory};
    use windows_sys::Win32::System::Services::*;
    use windows_sys::Win32::System::SystemInformation::{GetLogicalProcessorInformationEx, RelationProcessorCore};
    use windows_sys::Win32::UI::WindowsAndMessaging::{PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND};
    use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentProcess, SetEvent, SetPriorityClass, WaitForSingleObject, HIGH_PRIORITY_CLASS};

    /// `--hw-service`: hands this process to Windows' service manager and returns when the service has stopped.
    /// Started any other way nobody is waiting for it: Windows says so and this returns its error code.
    pub fn run() -> i32 {
        let mut name = wide(NAME);
        let table = [SERVICE_TABLE_ENTRYW { lpServiceName: name.as_mut_ptr(), lpServiceProc: Some(service_main) }, SERVICE_TABLE_ENTRYW { lpServiceName: null_mut(), lpServiceProc: None }];
        // SAFETY: the table ends with an empty entry and outlives the call, which lasts as long as the service
        if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } != 0 { 0 } else { unsafe { GetLastError() as i32 } }
    }

    /// The service itself, on a thread of the service manager's. Its arguments are whatever the program that asked
    /// for the start passed along, and any signed-in user may ask: they are never looked at.
    extern "system" fn service_main(_count: u32, _arguments: *mut *mut u16) {
        let name = wide(NAME);
        // SAFETY: plain calls; the event lives as long as the process and is the handler's only state
        let (stop, handle) = unsafe {
            let stop = CreateEventW(null(), 1, 0, null());
            (stop, RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(control), stop))
        };
        if handle.is_null() {
            // nothing can be reported without the handle, and returning would leave Windows waiting on a service that
            // never says it started: ending the process is the one way to tell it
            std::process::exit(1);
        }
        let mut clean = true;
        if !stop.is_null() {
            report(handle, SERVICE_RUNNING, 0);
            // (handles as numbers: a pointer doesn't go to another thread. Without a thread to spare the service
            // runs unwatched)
            let (event, status) = (stop as usize, handle as usize);
            let _ = std::thread::Builder::new().spawn(move || watchdog(event, status));
            clean = serve(stop);
            DONE.store(true, Relaxed);
        }
        // everything `serve` opened is closed by now: PawnIO can't be updated while a handle to it is open
        // (a fan that couldn't be given back: an error, so that Windows starts the service again to have another try)
        report(handle, SERVICE_STOPPED, if clean { 0 } else { ERROR_RETRY });
    }

    /// The loop's turns so far, for `watchdog`.
    static TURNS: AtomicU64 = AtomicU64::new(0);
    /// `serve` has returned: everything is closed, and the service's own thread reports the stop.
    static DONE: AtomicBool = AtomicBool::new(false);
    /// A case fan is under Cinder's control.
    static HOLDING: AtomicBool = AtomicBool::new(false);
    /// The PC is going to sleep.
    static ASLEEP: AtomicBool = AtomicBool::new(false);
    /// The tune file's fan rules, when `tune_thread` found them changed.
    static TUNE: Mutex<Option<Tune>> = Mutex::new(None);
    /// The fan rules want the graphics card's temperature, and what `gpu_thread` last read.
    static WANT_GPU: AtomicBool = AtomicBool::new(false);
    static GPU: Mutex<Option<(Instant, f32)>> = Mutex::new(None);

    /// The service's notes about the case fans, in the registry: a file can be held up by any program that reads it.
    const NOTES: &str = r"SOFTWARE\CinderHardware";
    /// What the motherboard had set of each fan Cinder runs (`Fans::note`).
    const FANS: &str = "Fans";
    /// The tune that is on hold since the service or the PC broke off (`Fans::hold`).
    const HOLD: &str = "FanHold";

    fn noted(value: &str) -> Option<String> {
        crate::sys::reg_str(HKEY_LOCAL_MACHINE, NOTES, value)
    }

    /// Keeps a note, or deletes it (None). `flush`: wait until it is on the disk. Never under the chip's lock, as that
    /// can take a while. False when it didn't work.
    fn keep(value: &str, text: Option<&str>, flush: bool) -> bool {
        let (key, value) = (wide(NOTES), wide(value));
        // SAFETY: the strings outlive the calls and the size is the text's, in bytes; the key is our own handle
        unsafe {
            let Some(text) = text.map(wide) else {
                return matches!(RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr()), 0 | ERROR_FILE_NOT_FOUND);
            };
            if RegSetKeyValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), REG_SZ, text.as_ptr().cast(), (text.len() * 2) as u32) != 0 {
                return false;
            }
            let mut open = null_mut();
            if !flush {
                return true;
            }
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, key.as_ptr(), 0, KEY_READ, &mut open) != 0 {
                return false;
            }
            let done = RegFlushKey(open) == 0;
            RegCloseKey(open);
            done
        }
    }

    /// Reads the tune file when it has changed. On a thread of its own: any of the user's programs can hold up a read
    /// of it for as long as it likes, and the fans must not wait for that.
    fn tune_thread(path: PathBuf) {
        let (mut last, mut bad) = (None, 0);
        loop {
            let now = fans::stamp(&path);
            if last != Some(now) || bad > 0 {
                match fans::read_tune(&path) {
                    // (not there, or half written, for a moment while it is replaced)
                    Ok(t) if t.stamp != 0 => {
                        (last, bad) = (Some(t.stamp), 0);
                        *TUNE.lock().unwrap() = Some(t);
                    }
                    _ => {
                        bad += 1;
                        if bad == 3 {
                            *TUNE.lock().unwrap() = Some(Tune::default());
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    /// Reads the hottest NVIDIA card's temperature while the fan rules want it. On a thread of its own: a driver that
    /// has stopped answering keeps whoever asks it waiting. Other makers' cards have no way to be read from a service.
    fn gpu_thread() {
        let (mut nv, mut without) = (None, 0u32);
        loop {
            if WANT_GPU.load(Relaxed) {
                if nv.is_none() && without.is_multiple_of(10) {
                    nv = crate::nvml::Nvml::load();
                }
                let cards = nv.iter().flat_map(|nv| nv.devices().into_iter().map(|d| nv.temp(d.0)));
                // one card that can't be read makes the answer unknown
                let c = cards.reduce(|a, b| if a.is_nan() || b.is_nan() { f32::NAN } else { a.max(b) }).unwrap_or(f32::NAN);
                *GPU.lock().unwrap() = Some((Instant::now(), c));
                without = if c.is_nan() { without + 1 } else { 0 };
                if without >= 60 {
                    (nv, without) = (None, 0); // the driver may have been replaced: load it anew
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// Ends the process when the loop can't end itself. Every user can read the service's files, and Windows lets a
    /// program that has one of them open hold up the next open of it for as long as it likes: the loop then waits
    /// inside a write to its log or its status file, deaf to a stop, with PawnIO open. Ending the process is what
    /// frees it (Windows gives the wait up and closes every handle). The loop is taken to be stuck when it hasn't
    /// turned for `STUCK` wake-ups in a row, or hasn't finished `STOP_MS` after the service was told to stop.
    /// Nothing is written to a file here, as the log may be the file that is stuck: the stop goes to Windows with
    /// an error code, which its event log shows.
    fn watchdog(stop: usize, status: usize) {
        let (mut seen, mut still) = (0, 0);
        while still < STUCK {
            // SAFETY: the event `service_main` made, which lives as long as the process
            if unsafe { WaitForSingleObject(stop as HANDLE, if HOLDING.load(Relaxed) { 5_000 } else { 10_000 }) } != WAIT_TIMEOUT {
                std::thread::sleep(Duration::from_millis(STOP_MS.into()));
                if DONE.load(Relaxed) {
                    return;
                }
                break;
            }
            let turns = TURNS.load(Relaxed);
            (still, seen) = (quiet(still, turns != seen), turns);
        }
        report(status as SERVICE_STATUS_HANDLE, SERVICE_STOPPED, ERROR_TIMEOUT);
        std::process::exit(ERROR_TIMEOUT as i32);
    }

    /// What Windows asks of the running service: to stop, also when the PC shuts down. When the PC goes to sleep the
    /// fans go back first, as nobody watches the temperatures meanwhile: Windows waits about 2 s for this to return.
    extern "system" fn control(code: u32, kind: u32, _data: *mut c_void, stop: *mut c_void) -> u32 {
        match code {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN | SERVICE_CONTROL_PRESHUTDOWN => {
                // SAFETY: the event `service_main` made
                unsafe { SetEvent(stop) };
                0
            }
            SERVICE_CONTROL_POWEREVENT => {
                match kind {
                    PBT_APMSUSPEND => {
                        ASLEEP.store(true, Relaxed);
                        let asked = Instant::now();
                        while HOLDING.load(Relaxed) && asked.elapsed() < Duration::from_millis(1800) {
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => ASLEEP.store(false, Relaxed),
                    _ => {}
                }
                0
            }
            SERVICE_CONTROL_INTERROGATE => 0,
            _ => ERROR_CALL_NOT_IMPLEMENTED,
        }
    }

    /// Tells Windows the service's state; `exit`: with SERVICE_STOPPED, 0 or the error it stopped for.
    fn report(handle: SERVICE_STATUS_HANDLE, state: u32, exit: u32) {
        let accepts = if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_POWEREVENT } else { 0 };
        let status = SERVICE_STATUS { dwServiceType: SERVICE_WIN32_OWN_PROCESS, dwCurrentState: state, dwControlsAccepted: accepts, dwWin32ExitCode: exit, dwServiceSpecificExitCode: 0, dwCheckPoint: 0, dwWaitHint: 0 };
        // SAFETY: the handle Windows gave `service_main` and a struct that outlives the call
        unsafe { SetServiceStatus(handle, &status) };
    }

    /// Every running program's file name and session. None when Windows won't say.
    fn programs() -> Option<Vec<(String, u32)>> {
        let (mut list, mut count) = (null_mut::<WTS_PROCESS_INFOW>(), 0u32);
        // SAFETY: Windows allocates the list, which is read within its count, each name up to its NUL, and freed
        unsafe {
            if WTSEnumerateProcessesW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut list, &mut count) == 0 {
                return None;
            }
            let out = (0..count as usize).map(|i| {
                let (name, session) = ((*list.add(i)).pProcessName, (*list.add(i)).SessionId);
                let len = if name.is_null() { 0 } else { (0..).take_while(|&k| *name.add(k) != 0).count() };
                (if len == 0 { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(name, len)) }, session)
            });
            let out = out.collect();
            WTSFreeMemory(list.cast());
            Some(out)
        }
    }

    /// Each physical core's logical processors (see `cores`); none when Windows won't say, which the log notes.
    fn topology(log: &mut Log) -> Vec<Vec<usize>> {
        let mut len = 0u32;
        // SAFETY: the first call only asks for the size; the second gets a buffer of that size, aligned for its records
        let records = unsafe {
            GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8)];
            (len > 0 && GetLogicalProcessorInformationEx(RelationProcessorCore, buf.as_mut_ptr().cast(), &mut len) != 0).then_some(buf)
        };
        let Some(records) = records else {
            log.say(&format!("Windows didn't list the processor's cores: {}", std::io::Error::last_os_error()));
            return Vec::new();
        };
        let bytes: Vec<u8> = records.iter().flat_map(|w| w.to_ne_bytes()).take(len as usize).collect();
        cores(&bytes, &pawnio::group_sizes())
    }

    /// The processor's module and reader.
    enum Cpu {
        /// Not opened yet, or the last try failed.
        Closed,
        /// A processor the readers don't know, with their sentence: nothing to open.
        Unknown(String),
        Intel(Module, Intel),
        Amd(Module, Shared, Amd),
    }

    /// Everything the service holds open, and what the last try to open it said.
    struct Hw {
        id: CpuId,
        cores: Vec<Vec<usize>>,
        /// PawnIO's version; empty until it has answered.
        driver: String,
        cpu: Cpu,
        /// config.json asked for the board's chip, and it hasn't been opened yet.
        board_wanted: bool,
        /// LpcIO and the ports' lock, while the chip is looked for or read.
        board: Option<(Module, Shared)>,
        chip: Option<Chip>,
        /// Why the chip isn't read.
        board_note: String,
        errors: Vec<String>,
        /// The last try to open, for `try_again`.
        tried: Option<Instant>,
        /// The last search for a chip that had stopped answering, for `try_again`.
        sought: Option<Instant>,
        /// The last processor pass, for the readers' "seconds since".
        last: Option<Instant>,
        fans: Fans,
        /// Case fan control is on.
        fans_on: bool,
        /// The notes about the fans as they are in the registry.
        kept: (Option<String>, Option<u64>),
    }

    impl Hw {
        /// With nothing asked for yet (`asks`), save giving back the fans an earlier service left on note.
        fn new(log: &mut Log) -> Hw {
            let kept = (noted(FANS), noted(HOLD).and_then(|s| s.parse().ok()));
            let fans = Fans::new(kept.0.as_deref(), kept.1);
            let (board, board_note) = (fans.holding(), String::new());
            HOLDING.store(board, Relaxed);
            Hw { fans, fans_on: false, kept, id: cpuid::this_pc(), cores: topology(log), driver: String::new(), cpu: Cpu::Closed, board_wanted: board, board: None, chip: None, board_note, errors: Vec::new(), tried: None, sought: None, last: None }
        }

        /// What config.json asks for.
        fn asks(&mut self, board: bool, fans: bool) {
            self.fans_on = fans;
            if board {
                self.board_wanted = self.board.is_none();
            } else {
                self.board_note = "Motherboard sensors are switched off.".to_string();
            }
        }

        /// Brings the notes about the fans in the registry up to date: the hold before the record it came from goes, and
        /// a record before the first write it is for.
        fn save(&mut self, log: &mut Log) {
            let (note, hold) = (self.fans.note(), self.fans.hold());
            if hold != self.kept.1 {
                if keep(HOLD, hold.map(|h| h.to_string()).as_deref(), hold.is_some()) {
                    self.kept.1 = hold;
                } else {
                    log.say("case fans: Windows wouldn't save that they are on hold");
                }
            }
            if note != self.kept.0 {
                let ok = keep(FANS, note.as_deref(), note.is_some());
                // (after a failure it isn't known what is there: written again next time)
                self.kept.0 = if ok { note } else { Some(String::new()) };
                self.fans.noted(ok);
                log.say(&match (ok, &self.kept.0) {
                    (false, _) => "case fans: Windows wouldn't save what the motherboard had set".into(),
                    (true, Some(note)) => format!("case fans under Cinder's control, as the motherboard had them: {}", note.lines().skip(2).collect::<Vec<_>>().join(", ")),
                    (true, None) => "case fans: all back on the motherboard's control".to_string(),
                });
            }
            HOLDING.store(self.fans.holding(), Relaxed);
        }

        /// Gives every fan back, as the service ends. False: one is still under manual control, and there is a driver and
        /// a chip to try again with (without them the note waits for the next start).
        fn give_back(&mut self, log: &mut Log) -> bool {
            if let (true, Some((module, isa)), Some(chip)) = (self.fans.holding(), &self.board, &self.chip)
                && let Ok(_held) = isa.hold(LAST_MS)
            {
                self.fans.release(chip, &mut Lpc(module));
            }
            self.save(log);
            !self.fans.holding() || self.board.is_none() && (self.driver.is_empty() || !self.board_note.is_empty())
        }

        /// Opens what isn't open yet: the driver, the module this processor needs and, when asked for, the board's.
        /// What fails is a sentence in `errors`, and the caller tries again later: the user may be installing PawnIO.
        fn open(&mut self, log: &mut Log) {
            self.errors.clear();
            let Some(blobs) = pawnio::BLOBS else {
                self.errors.push(NO_MODULES.into());
                log.say(NO_MODULES);
                return;
            };
            match pawnio::driver() {
                Ok(v) => {
                    self.driver = format!("{}.{}.{}", v[0], v[1], v[2]);
                    self.errors.extend(pawnio::too_old(v));
                }
                Err(e) => {
                    self.driver.clear();
                    self.errors.push(e);
                }
            }
            if self.errors.is_empty() {
                if matches!(self.cpu, Cpu::Closed) {
                    match open_cpu(&self.id, &blobs) {
                        Ok(cpu) => self.cpu = cpu,
                        Err(e) => self.errors.push(e),
                    }
                }
                if self.board_wanted {
                    match open_board(&blobs) {
                        Ok(board) => (self.board, self.board_wanted) = (Some(board), false),
                        Err(e) => self.errors.push(e),
                    }
                }
            }
            log.say(&if self.errors.is_empty() { format!("PawnIO {} opened", self.driver) } else { self.errors.join(" | ") });
        }

        /// One second's document.
        fn pass(&mut self, log: &mut Log) -> Status {
            let mut s = Status { hw: LAYOUT, version: env!("CARGO_PKG_VERSION").into(), at: crate::tune::unix_now(), ..Status::default() };
            let now = Instant::now();
            if try_again(matches!(self.cpu, Cpu::Closed) || self.board_wanted, self.tried.map(|at| now.duration_since(at).as_secs())) {
                self.open(log);
                self.tried = Some(now);
            }
            (s.driver, s.errors) = (self.driver.clone(), self.errors.clone());
            let elapsed = self.last.map_or(0.0, |last| now.duration_since(last).as_secs_f64());
            match &mut self.cpu {
                Cpu::Closed => {}
                Cpu::Unknown(note) => s.cpu_note = note.clone(),
                Cpu::Intel(module, reader) => {
                    reader.energy.began = Some(now);
                    reader.read(&mut Msrs::new(module), &self.cores, elapsed, &mut s);
                    self.last = Some(now);
                }
                Cpu::Amd(module, pci, reader) => {
                    reader.energy.began = Some(now);
                    reader.read(&mut Msrs::new(module), &mut Smns { module, lock: pci }, elapsed, &mut s);
                    self.last = Some(now);
                }
            }
            let mut close = false;
            log.hush();
            let gpu = GPU.lock().unwrap().filter(|(at, _)| at.elapsed().as_secs() < 3).map(|(_, c)| c);
            let step = |fans: &mut Fans, chip: &Chip, module: &Module, s: &Status| {
                if s.fans.is_empty() { fans.missed() } else { fans.step(chip, &mut Lpc(module), &Now { cpu: s.cpu_temp_c, gpu, rpm: &s.fans }) }
            };
            if let Some((module, isa)) = &self.board {
                // other monitoring programs use the chip's ports too: a whole search or a whole pass under the lock
                // they share, and no board readings this second when one of them keeps it
                match (isa.hold(if self.fans.holding() { HELD_MS } else { 10 }), self.chip.as_mut()) {
                    (Err(e), _) => {
                        self.fans.missed();
                        if e != Fail::Busy {
                            log.say(&format!("the lock for the sensor chip's ports: {e:?}"));
                        }
                    }
                    (Ok(_held), Some(chip)) => {
                        // a Nuvoton chip that stopped answering (its lock closed again after sleep) is looked for
                        // again under this same lock: every 10 s at most, and `read_or_find` gives up after three
                        // searches in a row that brought no readings back
                        let find = try_again(true, self.sought.map(|at| now.duration_since(at).as_secs()));
                        if let Some(found) = superio::read_or_find(chip, &mut Lpc(module), find, self.fans.holding(), &mut s) {
                            self.sought = Some(now);
                            log.say(&match found {
                                Ok(()) => format!("sensor chip: {} stopped answering and was found again", chip.name()),
                                Err(note) => format!("sensor chip: {} stopped answering: {note}", chip.name()),
                            });
                        }
                        step(&mut self.fans, chip, module, &s);
                    }
                    (Ok(_held), None) => match superio::detect(&mut Lpc(module)) {
                        Ok(chip) => {
                            log.say(&format!("sensor chip: {}", chip.name()));
                            chip.read(&mut Lpc(module), &mut s);
                            if s.fans.is_empty() {
                                log.say(&format!("sensor chip: {}", chip.quiet(&mut Lpc(module))));
                            }
                            step(&mut self.fans, &chip, module, &s);
                            self.chip = Some(chip);
                        }
                        // looked for once: its handle isn't needed any more
                        Err(note) => {
                            log.say(&format!("sensor chip: {note}"));
                            (self.board_note, close) = (note, true);
                            self.fans.missed();
                        }
                    },
                }
            } else {
                self.fans.missed();
            }
            if close {
                self.board = None;
                // (a fan is still on note: looked for again, as often as `try_again` lets it)
                self.board_wanted = self.fans.holding();
            }
            self.save(log);
            WANT_GPU.store(self.fans_on && self.fans.wants_gpu(), Relaxed);
            // a second without a board pass (the lock was busy) or without an answer is no reading, not no fan inputs
            if let Some(chip) = self.chip.as_ref().filter(|_| s.fans.is_empty()) {
                chip.no_reading(&mut s);
            }
            s.board_chip = self.chip.as_ref().map_or(String::new(), Chip::name);
            s.board_note = self.board_note.clone();
            s.fan_ctl = self.chip.as_ref().map_or(Vec::new(), Chip::pwm);
            if self.fans_on {
                self.fans.report(&mut s);
            }
            s
        }
    }

    /// The module this processor needs and its reader. Err: a module the driver refused, as a sentence.
    fn open_cpu(id: &CpuId, blobs: &Blobs) -> Result<Cpu, String> {
        let Some((name, blob)) = pawnio::module_for(id.vendor, blobs.intel, blobs.amd) else {
            return Ok(Cpu::Unknown("Cinder reads Intel's and AMD's processors; this one is neither.".into()));
        };
        Ok(match id.vendor {
            Vendor::Intel => match Intel::new(id) {
                Ok(reader) => Cpu::Intel(Module::load(name, blob)?, reader),
                Err(note) => Cpu::Unknown(note),
            },
            // (AMD: a maker without a module went out above)
            _ => match Amd::new(id) {
                Ok(reader) => Cpu::Amd(Module::load(name, blob)?, Shared::open(pawnio::PCI)?, reader),
                Err(note) => Cpu::Unknown(note),
            },
        })
    }

    /// The module for the sensor chip's ports, told to use the chip at 0x2E (the only place `superio` looks; this
    /// touches no hardware), and the lock for those ports.
    fn open_board(blobs: &Blobs) -> Result<(Module, Shared), String> {
        let module = Module::load("LpcIO", blobs.lpc)?;
        module.call("ioctl_select_slot", &[0]).map_err(|status| pawnio::refused("LpcIO", status))?;
        Ok((module, Shared::open(pawnio::ISA)?))
    }

    /// Reads and writes once a second until Windows says stop or no Cinder window has been open for 15 s (looked for
    /// every 5 s), so nothing runs as SYSTEM while no program named cinder.exe runs in a user's session. False: a case
    /// fan couldn't be given back.
    fn serve(stop: HANDLE) -> bool {
        let Some(dir) = crate::hw::setup::dir() else { return true };
        let mut log = Log::new(&dir);
        log.hush();
        let mut hw = Hw::new(&mut log);
        if hw.fans.holding() {
            // the service or the PC broke off while Cinder ran these fans: they go back before anything that could
            // get stuck is touched, the log included
            log.say("case fans were under Cinder's control when the service or the PC stopped");
            hw.pass(&mut log);
        }
        // (the app's panic hook writes into the user's profile, which SYSTEM has none of)
        let panics = dir.clone();
        std::panic::set_hook(Box::new(move |info| Log::new(&panics).say(&format!("the service broke off: {info}"))));
        log.say(concat!("Cinder ", env!("CARGO_PKG_VERSION"), " hardware service started"));
        // Readings matter most while the PC is busiest, and a loop kept off the processor looks stuck to the watchdog
        // (seen on a laptop: 22 busy programs of high priority got the service ended). A pass is a few milliseconds a
        // second, so going ahead of ordinary programs costs them nothing.
        // SAFETY: the process's own pseudo-handle
        unsafe { SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS) };
        let config = crate::hw::setup::small(&dir.join("config.json")).unwrap_or_default();
        let tune = fans_path(&config);
        hw.asks(board_on(&config), tune.is_some());
        if let Some(path) = tune {
            let _ = std::thread::Builder::new().spawn(move || tune_thread(path.into()));
            let _ = std::thread::Builder::new().spawn(gpu_thread);
        }
        let mut slept = 0;
        let (mut seen, mut next, mut tick) = (Instant::now(), Instant::now(), 0u64);
        loop {
            TURNS.fetch_add(1, Relaxed);
            if let Some(tune) = TUNE.lock().unwrap().take() {
                hw.fans.tune(tune);
            }
            // (a resume Windows didn't tell of: turns only pass while the PC is awake)
            slept = if ASLEEP.load(Relaxed) { slept + 1 } else { 0 };
            if slept > 10 {
                ASLEEP.store(false, Relaxed);
            }
            hw.fans.sleep(ASLEEP.load(Relaxed));
            let status = hw.pass(&mut log);
            log.speak();
            // what is said from here on is written at the next turn, or once the fans are back
            log.hush();
            if let Err(e) = write(&dir, &status) {
                log.say(&format!("couldn't write status.json: {e}"));
            }
            if looks(tick) {
                let open = programs().map(|list| window_open(&list));
                if open.is_none() {
                    log.say("Windows won't list the running programs, so the service can't tell when Cinder closes");
                }
                if stop_now(open, seen.elapsed().as_secs()) {
                    // told to stop, by itself: from here `watchdog` gives the loop `STOP_MS` to finish, log line included
                    // SAFETY: the event `service_main` made
                    unsafe { SetEvent(stop) };
                    log.say("no Cinder window is open: stopping");
                    break;
                }
                if open != Some(false) {
                    seen = Instant::now();
                }
            }
            tick += 1;
            // once a second by the clock, not a second after each pass; after sleep, from now
            next = (next + Duration::from_secs(1)).max(Instant::now());
            let wait = next.saturating_duration_since(Instant::now()).as_millis() as u32;
            // SAFETY: the event `service_main` made
            if unsafe { WaitForSingleObject(stop, wait) } != WAIT_TIMEOUT {
                log.say("Windows stopped the service");
                break;
            }
        }
        let clean = hw.give_back(&mut log);
        log.speak();
        clean
    }

    /// Elevated, once the service is stopped and deleted: gives back the fans it left on note, if any, and deletes the
    /// notes. False: a fan is still under manual control.
    pub fn give_back_now() -> bool {
        let mut log = Log { path: PathBuf::new(), last: String::new(), later: Some(Vec::new()) };
        let mut hw = Hw::new(&mut log);
        // a pass gives back what is on note; a few, in case another program has the chip
        let clean = (0..5).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(300));
            }
            !hw.fans.holding() || { hw.pass(&mut log); !hw.fans.holding() }
        });
        let key = wide(NOTES);
        // SAFETY: the name outlives the call; a key that isn't there is fine
        unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, key.as_ptr()) };
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_true_boolean_switches_the_board_on() {
        assert!(board_on(br#"{"board":true}"#));
        assert!(board_on(br#"{ "board" : true, "more": 1 }"#));
        for off in [&br#"{"board":false}"#[..], br#"{"board":"true"}"#, br#"{"board":1}"#, br#"{"board":null}"#, br#"{"Board":true}"#, br#"{}"#, b"true", b"[true]", b"", b"{\"board\":true", b"\xff\xfe"] {
            assert!(!board_on(off), "{}", String::from_utf8_lossy(off));
        }
    }

    #[test]
    fn case_fans_are_set_only_by_a_tune_file_the_set_up_could_have_named_and_with_the_board_on() {
        let tune = r"C:\Users\a\AppData\Roaming\Cinder\tune.json";
        let config = |board: bool, fans: &str| serde_json::json!({ "board": board, "fans": fans }).to_string().into_bytes();
        assert_eq!(fans_path(&config(true, tune)).as_deref(), Some(tune));
        assert_eq!(fans_path(&config(false, tune)), None);
        for other in [r"\\server\share\tune.json", r"C:\a\..\tune.json", r"C:\a\other.json", "tune.json", ""] {
            assert_eq!(fans_path(&config(true, other)), None, "{other}");
        }
        assert!([&br#"{"board":true}"#[..], br#"{"board":true,"fans":true}"#, b"", b"[]"].iter().all(|c| fans_path(c).is_none()));
    }

    #[test]
    fn a_cinder_window_is_a_cinder_exe_outside_session_0() {
        let list = |rows: &[(&str, u32)]| rows.iter().map(|(n, s)| (n.to_string(), *s)).collect::<Vec<_>>();
        assert!(window_open(&list(&[("System", 0), ("explorer.exe", 1), ("cinder.exe", 1)])));
        assert!(window_open(&list(&[("Cinder.EXE", 3)])), "Windows doesn't care about case in file names");
        // the service itself and NVIDIA tuning's task
        assert!(!window_open(&list(&[("cinder.exe", 0), ("cinder.exe", 0), ("explorer.exe", 1)])));
        assert!(!window_open(&list(&[("cinder-helper.exe", 1), ("notcinder.exe", 1), ("cinder.exe.bak", 2), ("", 1)])));
        assert!(!window_open(&[]));
    }

    #[test]
    fn the_service_stops_15_s_after_the_last_cinder_window_and_never_for_not_knowing() {
        assert_eq!((0..16).filter(|pass| looks(*pass)).collect::<Vec<u64>>(), [0, 5, 10, 15]);
        // open: never, however long ago the last look was (the PC may have slept)
        assert!(!stop_now(Some(true), 0) && !stop_now(Some(true), 3600));
        // closed: once it has been 15 s
        assert_eq!([0, 5, 10, 14, 15, 20].map(|without| stop_now(Some(false), without)), [false, false, false, false, true, true]);
        // Windows wouldn't list the programs: that isn't "no window"
        assert!(!stop_now(None, 15) && !stop_now(None, 3600));
    }

    #[test]
    fn a_driver_that_isnt_there_is_tried_again_every_10_s_and_never_in_a_loop() {
        assert!(try_again(true, None), "the first pass tries");
        assert_eq!([0, 1, 9, 10, 11, 600].map(|since| try_again(true, Some(since))), [false, false, false, true, true, true]);
        // everything is open: nothing to try, however long ago
        assert!(!try_again(false, None) && !try_again(false, Some(600)));
    }

    #[test]
    fn the_services_list_says_what_it_is_how_to_remove_it_and_no_more_than_is_true() {
        assert!(ABOUT.contains("PawnIO") && ABOUT.ends_with("Cinder's Settings removes it."), "{ABOUT}");
        // reading the sensor chip and AMD's temperature writes index registers, so "changes nothing" would be untrue;
        // what the service never does is set anything
        assert!(ABOUT.contains("It sets case fan speeds only if you turn that on in Cinder, and never a power limit or voltage.") && !ABOUT.contains("nothing"), "{ABOUT}");
    }

    #[test]
    fn a_loop_that_stands_still_for_two_wake_ups_in_a_row_is_stuck_and_one_that_woke_late_isnt() {
        // it turns between the wake-ups: never stuck
        assert_eq!([true, true, true].iter().fold(0, |n, turned| quiet(n, *turned)), 0);
        // one wake-up without a turn (the PC had slept through the wait), then it turns again
        assert_eq!((quiet(0, false), quiet(quiet(0, false), true)), (1, 0));
        assert!(quiet(0, false) < STUCK && quiet(quiet(0, false), false) >= STUCK);
    }

    #[test]
    fn the_watchdog_writes_no_file_and_a_stop_of_its_own_is_on_the_clock_before_the_log_line() {
        // (these run on Windows only, as SYSTEM: what they do is read from the source)
        // without the carriage returns a Windows checkout puts at each line's end
        let code = include_str!("service.rs").replace('\r', "");
        let body = |from: &str| {
            let rest = &code[code.find(from).unwrap()..];
            &rest[..rest.find("\n    }\n").unwrap()]
        };
        // the log may be the file the loop is stuck on, and the status file the other
        let watchdog = body("    fn watchdog(");
        assert!(watchdog.contains("std::process::exit(") && watchdog.contains("SERVICE_STOPPED, ERROR_TIMEOUT"));
        for write in ["log", "Log", "fs::", "write("] {
            assert!(!watchdog.contains(write), "{write}");
        }
        // it is started before the loop's first line can get stuck
        let main = body("    extern \"system\" fn service_main(");
        assert!(main.find("watchdog(event, status)").unwrap() < main.find("serve(stop)").unwrap());
        let serve = body("    fn serve(");
        assert!(serve.find("TURNS.fetch_add(1, Relaxed)").unwrap() < serve.find("let status = hw.pass(").unwrap());
        // fans an ended service left behind go back before any file is touched, and before the last line as it stops
        let back = serve.find("            hw.pass(").unwrap();
        assert!(serve.find("log.hush()").unwrap() < back && back < serve.find("config.json").unwrap() && back < serve.find("log.speak()").unwrap());
        assert!(serve.find("hw.give_back(").unwrap() < serve.rfind("log.speak()").unwrap());
        assert!(serve.find("SetEvent(stop)").unwrap() < serve.find("no Cinder window is open: stopping").unwrap());
    }

    #[test]
    fn a_hushed_log_keeps_its_lines_until_it_may_speak() {
        let dir = crate::tune::TestDir::new("hw-hush");
        let text = || fs::read_to_string(dir.join("service.log")).unwrap_or_default();
        let mut log = Log::new(&dir);
        log.hush();
        log.say("one");
        log.say("one");
        log.say("two");
        assert_eq!(text(), "");
        log.speak();
        log.say("three");
        assert_eq!(text().lines().map(|l| l.split_once("Z ").unwrap().1).collect::<Vec<_>>(), ["one", "two", "three"]);
    }

    /// One core's record as 64-bit Windows lays it out, for each (group, mask) it spans.
    fn record(kind: u32, spans: &[(u16, u64)]) -> Vec<u8> {
        let mut r = Vec::new();
        r.extend(kind.to_le_bytes());
        r.extend((32 + 16 * spans.len() as u32).to_le_bytes());
        r.extend([0u8; 22]); // flags, efficiency class, reserved
        r.extend((spans.len() as u16).to_le_bytes());
        for (group, mask) in spans {
            r.extend(mask.to_le_bytes());
            r.extend(group.to_le_bytes());
            r.extend([0u8; 6]);
        }
        r
    }

    #[test]
    fn cores_list_their_logical_processors_in_the_systems_order() {
        // four cores with two threads each, then four with one (an Intel hybrid), given out of order
        let masks = [0b1100u64, 0b0011, 0b11_0000, 0b1100_0000, 1 << 9, 1 << 8, 1 << 10, 1 << 11];
        let records: Vec<u8> = masks.iter().flat_map(|m| record(0, &[(0, *m)])).collect();
        assert_eq!(cores(&records, &[12]), [vec![0, 1], vec![2, 3], vec![4, 5], vec![6, 7], vec![8], vec![9], vec![10], vec![11]]);
    }

    #[test]
    fn a_core_in_a_later_group_counts_on_from_the_groups_before() {
        // two groups of 64 and 32: the second group's first core is processors 64 and 65
        let records = [record(0, &[(1, 0b11)]), record(0, &[(0, 0b11)]), record(0, &[(1, 0b11 << 30)])].concat();
        assert_eq!(cores(&records, &[64, 32]), [vec![0, 1], vec![64, 65], vec![94, 95]]);
    }

    #[test]
    fn records_that_arent_cores_or_are_cut_short_add_nothing() {
        // a NUMA node's record (kind 1) between two cores is stepped over by its size
        let records = [record(0, &[(0, 0b01)]), record(1, &[(0, 0xff)]), record(0, &[(0, 0b10)])].concat();
        assert_eq!(cores(&records, &[2]), [vec![0], vec![1]]);
        assert_eq!(cores(&records[..records.len() - 10], &[2]), [vec![0]], "the last record's mask is missing");
        assert_eq!(cores(&[], &[2]), Vec::<Vec<usize>>::new());
        // a size of nothing would never end
        assert_eq!(cores(&[0; 64], &[2]), Vec::<Vec<usize>>::new());
    }

    #[test]
    fn the_status_file_is_whole_and_leaves_nothing_behind() {
        let dir = crate::tune::TestDir::new("hw-status");
        let first = Status { hw: 1, at: 5, fans: vec![Some(800.0), None], cpu_missed: true, pl1_on: Some(false), ..Status::default() };
        write(&dir, &first).unwrap();
        // the next pass replaces it
        let second = Status { at: 6, errors: vec!["PawnIO isn't installed.".into()], ..first.clone() };
        write(&dir, &second).unwrap();
        assert_eq!(serde_json::from_slice::<Status>(&fs::read(dir.join("status.json")).unwrap()).unwrap(), second);
        let left: Vec<_> = fs::read_dir(&*dir).unwrap().map(|f| f.unwrap().file_name()).collect();
        assert_eq!(left, ["status.json"]);
    }

    #[test]
    fn the_log_skips_a_repeated_line_and_keeps_to_two_small_files() {
        let dir = crate::tune::TestDir::new("hw-log");
        let mut log = Log::new(&dir);
        for line in ["PawnIO isn't installed.", "PawnIO isn't installed.", "PawnIO 2.2.0 opened", "PawnIO isn't installed."] {
            log.say(line);
        }
        let text = fs::read_to_string(dir.join("service.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        // "2026-12-28 14:03:22Z text"
        assert!(lines[0].ends_with("Z PawnIO isn't installed.") && lines[0].len() == 21 + "PawnIO isn't installed.".len() && lines[0].starts_with("20"), "{text}");
        // a full file is set aside once, replacing the one set aside before
        fs::write(dir.join("service.log"), vec![b'x'; 65537]).unwrap();
        fs::write(dir.join("service.old.log"), "older").unwrap();
        log.say("after");
        assert_eq!(fs::metadata(dir.join("service.old.log")).unwrap().len(), 65537);
        assert!(fs::read_to_string(dir.join("service.log")).unwrap().ends_with("Z after\n"));
        assert_eq!(fs::read_dir(&*dir).unwrap().count(), 2);
    }
}
