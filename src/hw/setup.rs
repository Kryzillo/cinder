//! Windows: setting up, updating and removing the hardware service, and what state it is in. Nothing here happens
//! without the user asking: PawnIO comes from its own site, or its tick in the setup program (src/extras.rs), and the
//! service by a button that brings up Windows' permission prompt, or that same tick.

use super::status::Status;

/// Where the user gets the driver. Cinder doesn't ship it; its setup program downloads it if that is ticked.
pub const PAWNIO_SITE: &str = "https://pawnio.eu/";

/// The oldest PawnIO the service works with: 2.2.0 fixed crashes on older Windows 10 and is what its author asks
/// programs to rely on.
pub const MIN_DRIVER: [u32; 3] = [2, 2, 0];

/// "2.2.0.0" → [2, 2, 0]; None for anything that isn't numbers and dots.
pub fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.trim().split('.').map(|p| p.parse::<u32>().ok());
    let v = [parts.next()??, parts.next().unwrap_or(Some(0))?, parts.next().unwrap_or(Some(0))?];
    parts.all(|p| p.is_some()).then_some(v)
}

/// What is on this PC, as far as an unprivileged look can tell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// PawnIO's version, when it is installed.
    pub driver: Option<String>,
    /// The Cinder version that set the service up, when it is set up.
    pub service: Option<String>,
    /// The service's last status document, however old.
    pub status: Option<Status>,
    /// Whether the service is set to read the motherboard's chip (its config.json, the same for every account);
    /// None when that file isn't there, which the service takes as off.
    pub board: Option<bool>,
    /// The tune file whose fan rules it follows: case fan control is on, for the account whose file that is.
    pub fans: Option<String>,
}

/// The hardware service, as the pages see it.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// PawnIO isn't installed: nothing can be read, set up or not.
    NoDriver,
    /// PawnIO is older than `MIN_DRIVER` (or says a version that can't be read): the user updates it from its site.
    OldDriver(String),
    /// PawnIO is installed and the service isn't set up.
    Missing,
    /// Set up by another Cinder version: set it up again. It keeps reading meanwhile if it writes this layout.
    Outdated(String),
    /// Set up and not running (it stops when no Cinder window is open; the app starts it).
    Stopped,
    /// Running, but something keeps it from reading the processor, the motherboard or both: its first error.
    Failed(String),
    Running,
}

pub fn state(found: &Found, now: u64) -> State {
    let live = found.status.as_ref().filter(|s| s.live(now));
    match (&found.driver, &found.service) {
        (None, _) => State::NoDriver,
        (Some(d), _) if version(d).is_none_or(|v| v < MIN_DRIVER) => State::OldDriver(d.chars().take(24).collect()),
        (Some(_), None) => State::Missing,
        (Some(_), Some(v)) if v != env!("CARGO_PKG_VERSION") => State::Outdated(v.chars().take(24).collect()),
        (Some(_), Some(_)) => match live {
            None => State::Stopped,
            Some(s) => s.errors.first().map_or(State::Running, |e| State::Failed(e.clone())),
        },
    }
}

/// A small file of the service's folder; none when it isn't there or is larger than anything the service writes
/// (64 KiB).
pub(crate) fn small(path: &std::path::Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok().filter(|b| b.len() <= 65536)
}

/// A look at this PC: PawnIO's version from the registry, the service's version note and its status file. Cheap
/// enough for every few seconds; needs no rights.
pub fn found() -> Found {
    #[cfg(windows)]
    {
        win::found()
    }
    #[cfg(not(windows))]
    {
        Found::default()
    }
}

/// The service's status file, read fresh (one small file; the sampler asks every pass). None when there is none.
pub fn status() -> Option<Status> {
    #[cfg(windows)]
    {
        win::status()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Set up (or update) the service: Windows asks for permission. `board`: also read the motherboard's sensor chip.
/// `fans`: and set the case fans by the rules in this tune file.
pub fn set_up(board: bool, fans: Option<String>) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::set_up(board, fans)
    }
    #[cfg(not(windows))]
    {
        let _ = (board, fans);
        Err("The hardware service is for Windows.".into())
    }
}

/// Stop and remove the service and its folder. Windows asks for permission. Ok when it wasn't there.
pub fn remove() -> Result<(), String> {
    #[cfg(windows)]
    {
        win::remove()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Ask Windows to start the service if it is set up and not running. No permission prompt: the service lets a
/// signed-in user start it (and nothing more). Does nothing when it isn't set up.
pub fn start() {
    #[cfg(windows)]
    win::start();
}

/// Whether the case fans follow this account's tune file.
pub fn fans_mine(fans: Option<&str>) -> bool {
    // (Windows doesn't care about case in file names)
    fans.is_some_and(|f| f.eq_ignore_ascii_case(&crate::settings::tune_path().to_string_lossy()))
}

/// Apply, for the case fans: waits until the service goes by the tune file as it is now. The service watches that file
/// and takes nothing else from anyone.
pub fn apply_fans() -> Result<(), String> {
    let path = crate::settings::tune_path();
    // after a hold the service waits for a change, and applying the same tune again is one
    if status().is_some_and(|st| st.fan_held && st.fan_stamp == super::fans::stamp(&path))
        && let Ok(bytes) = std::fs::read(&path)
    {
        crate::settings::save_atomic(&path, &bytes).map_err(|e| e.to_string())?;
    }
    start();
    let stamp = super::fans::stamp(&path);
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if status().is_some_and(|st| st.live(crate::tune::unix_now()) && st.fan_stamp == stamp) {
            // the first pass notes what the motherboard had set, the next takes the fan: then its problems are known
            std::thread::sleep(std::time::Duration::from_secs(3));
            return Ok(());
        }
    }
    Err("Cinder's hardware service didn't answer, so the case fans may still follow the settings from before. Look at Settings → Hardware sensors".into())
}

/// The modes cinder.exe runs in for the service: `--hw-setup [board | fans <tune.json>]` and `--hw-remove` (through Windows' permission
/// prompt) and `--hw-service` (started by Windows' service manager). None for any other start.
pub fn run_mode(args: &[String]) -> Option<i32> {
    #[cfg(windows)]
    {
        win::run_mode(args)
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        None
    }
}

/// Who may do what to the service, as Windows writes such rules. One entry for each of:
/// - `(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;SY)` SYSTEM: everything.
/// - `(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)` administrators: everything (stop it, change it, delete it, change these
///   rules).
/// - `(A;;LCRP;;;IU)` whoever is signed in at this PC: ask whether it runs (LC) and start it (RP). Not stop it (WP),
///   not change it (DC) or its rules (WD), not even read how it is set up (CC).
///
/// Nobody else is named, so nobody else can do anything, a program on another PC included.
pub const SERVICE_SDDL: &str = "D:(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;LCRP;;;IU)";

/// All of SYSTEM's privileges the service keeps (Windows starts it without the rest): passing through folders it
/// isn't listed on, which every program has. Opening PawnIO, moving its own thread between processors and writing
/// into its own folder take none.
pub const SERVICE_PRIVILEGES: [&str; 1] = ["SeChangeNotifyPrivilege"];

/// What Windows runs for the service: the copy in Program Files, in quotes (unquoted, a path with a space in it
/// lets Windows try C:\Program.exe first), with the one fixed argument.
pub fn command(exe: &str) -> String {
    format!("\"{exe}\" --hw-service")
}

/// The starts of cinder.exe that belong to the service.
#[derive(Debug, PartialEq)]
pub enum Mode {
    /// Elevated: set the service up; `board` to read the board's chip as well, `fans` to set its fans by this tune file.
    SetUp { board: bool, fans: Option<String> },
    /// Elevated: remove it.
    Remove,
    /// The service itself, started by Windows.
    Service,
}

/// Exact matches only. The one thing a caller can shape is the tune file's path (as an argument: whoever gives Windows
/// permission may be another account), and that has to be one `nvtask::tune_arg_ok` lets through.
pub fn mode(args: &[String]) -> Option<Mode> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["--hw-setup"] => Some(Mode::SetUp { board: false, fans: None }),
        ["--hw-setup", "board"] => Some(Mode::SetUp { board: true, fans: None }),
        ["--hw-setup", "fans", tune] if crate::nvtask::tune_arg_ok(tune) => Some(Mode::SetUp { board: true, fans: Some(tune.into()) }),
        ["--hw-remove"] => Some(Mode::Remove),
        ["--hw-service"] => Some(Mode::Service),
        _ => None,
    }
}

/// Windows' code for a permission prompt the user said no to.
const CANCELED: u32 = 1223;

/// Why the elevated `--hw-setup` didn't finish, from its exit code. `before`: a service was set up already
/// (Update…, or the motherboard switch, sets up over it). A "no" at Windows' prompt leaves that one as it was, and a
/// copy that failed leaves its program: neither is a PC without the service.
pub fn set_up_error(code: u32, before: bool) -> String {
    match code {
        CANCELED if before => "Windows didn't get permission, so the hardware service stays as it was.".into(),
        CANCELED => "Windows didn't get permission, so the hardware service isn't set up.".into(),
        11 | 12 if before => "Couldn't copy Cinder into Program Files, so the hardware service wasn't updated.".into(),
        11 | 12 => "Couldn't copy Cinder into Program Files, so the hardware service isn't set up.".into(),
        13 => "Windows' service manager refused the hardware service.".into(),
        14 => "The hardware service is set up but didn't start. Its log is in Program Files\\Cinder\\Hardware.".into(),
        15 => "Windows refused the rules that let Cinder start the hardware service. Try again.".into(),
        16 => "Windows is still removing an older hardware service. Close the Services window if it's open, or restart the PC, and set it up again.".into(),
        18 => "Setting up the hardware service didn't finish in 2 minutes and was stopped. Another program may be keeping one of its files in Program Files busy. Try again.".into(),
        20 => "Windows refused the rule that restarts the hardware service if it breaks off, so case fan control isn't on.".into(),
        c => format!("Setting up the hardware service stopped (code {c})."),
    }
}

/// Why the elevated `--hw-remove` didn't finish, from its exit code.
pub fn remove_error(code: u32) -> String {
    match code {
        CANCELED => "Windows didn't get permission, so the hardware service is still installed.".into(),
        13 => "Windows' service manager wouldn't remove the hardware service.".into(),
        17 => "The hardware service is removed, but its folder in Program Files couldn't be deleted.".into(),
        18 => "Removing the hardware service didn't finish in 2 minutes and was stopped. Another program may be keeping one of its files in Program Files busy. Try again.".into(),
        19 => "The hardware service is removed, but the motherboard's sensor chip didn't take a case fan back. Restart the PC to put it back on the motherboard's control.".into(),
        c => format!("Couldn't remove the hardware service (code {c})."),
    }
}

#[cfg(windows)]
pub(crate) use win::dir;

#[cfg(windows)]
mod win {
    use super::{Found, Mode, SERVICE_PRIVILEGES, SERVICE_SDDL, Status, command, mode, remove_error, set_up_error, small};
    use std::sync::OnceLock;
    use crate::hw::pawnio::Descriptor;
    use crate::hw::service::{ABOUT, DISPLAY, Log, NAME};
    use crate::nvtask::{program_files, retry, run_elevated};
    use crate::sys::wide;
    use std::fs;
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_MARKED_FOR_DELETE, GetLastError};
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;
    use windows_sys::Win32::Storage::FileSystem::DELETE;
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    use windows_sys::Win32::System::Services::*;

    /// %ProgramFiles%\Cinder\Hardware: the service's program, its setting, its version note, its status file and
    /// its log. Only administrators and SYSTEM can write there; everyone can read. Asked of Windows, never taken
    /// from the environment.
    pub(crate) fn dir() -> Option<PathBuf> {
        // asked once: the app looks for the status file there every pass, service or none
        static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
        DIR.get_or_init(|| program_files().map(|p| p.join(r"Cinder\Hardware"))).clone()
    }

    pub fn found() -> Found {
        // where PawnIO's installer notes its version. (Cinder is a 64-bit program, so this is the registry's 64-bit
        // side, where the installer writes.)
        let driver = crate::sys::reg_str(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO", "DisplayVersion");
        let note = dir().and_then(|d| small(&d.join("version.txt")));
        let service = note.map(|b| String::from_utf8_lossy(&b).trim().to_string()).filter(|v| !v.is_empty());
        let config = dir().and_then(|d| small(&d.join("config.json")));
        let board = config.as_ref().map(|b| crate::hw::service::board_on(b));
        Found { driver, service, status: status(), board, fans: config.and_then(|b| crate::hw::service::fans_path(&b)) }
    }

    pub fn status() -> Option<Status> {
        serde_json::from_slice(&small(&dir()?.join("status.json"))?).ok()
    }

    /// Whether Windows knows the service: it is set up, whatever state it is in.
    fn registered() -> bool {
        manager(SC_MANAGER_CONNECT).is_ok_and(|scm| service(&scm, SERVICE_QUERY_STATUS).is_ok())
    }

    pub fn set_up(board: bool, fans: Option<String>) -> Result<(), String> {
        let arguments = match &fans {
            Some(tune) if !crate::nvtask::tune_arg_ok(tune) => return Err("Case fan control can't be set up for a settings folder in this place.".into()),
            Some(tune) => format!("--hw-setup fans \"{tune}\""),
            None if board => "--hw-setup board".into(),
            None => "--hw-setup".into(),
        };
        // (asked before the prompt: what a refusal leaves is what was there)
        let before = registered();
        run_elevated(&arguments).map_err(|code| set_up_error(code, before))
    }

    pub fn remove() -> Result<(), String> {
        if !registered() && !dir().is_some_and(|d| d.exists()) {
            return Ok(());
        }
        run_elevated("--hw-remove").map_err(remove_error)
    }

    pub fn start() {
        // a start that fails leaves the service stopped until Cinder is opened again, and a service that never ran
        // has no log: Windows' error code goes in Cinder's own, for the test report
        let failed = |what: &str, e: u32| crate::diag::log(&format!("hardware service didn't start: {what}, Windows error {e}"));
        let scm = match manager(SC_MANAGER_CONNECT) {
            Ok(scm) => scm,
            Err(e) => return failed("OpenSCManager", e),
        };
        // the two rights `SERVICE_SDDL` gives a signed-in user
        match service(&scm, SERVICE_START | SERVICE_QUERY_STATUS) {
            Ok(svc) if state(&svc) == Some(SERVICE_STOPPED) => {
                // SAFETY: our own handle; no arguments are passed (the service wouldn't read them). The error is
                // read right after the call that failed
                let e = unsafe { if StartServiceW(svc.0, 0, null()) == 0 { GetLastError() } else { 0 } };
                if e != 0 && e != ERROR_SERVICE_ALREADY_RUNNING {
                    failed("StartService", e);
                }
            }
            // running already, or not set up: nothing to do, and nothing to say
            Ok(_) | Err(ERROR_SERVICE_DOES_NOT_EXIST) => {}
            Err(e) => failed("OpenService", e),
        }
    }

    pub fn run_mode(args: &[String]) -> Option<i32> {
        let mode = mode(args)?;
        if mode != Mode::Service {
            // Every user can read the service's folder, and Windows lets a program that has a file open hold up the
            // next open of it for as long as it likes: a copy or a delete below would then wait for ever, and with
            // it the app or the uninstaller that waits for this process. Ending the process is what frees it.
            // 2 minutes is twice what the longest run takes (a copy tried 20 times over a service that won't stop)
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(120));
                std::process::exit(18);
            });
        }
        Some(match mode {
            Mode::SetUp { board, fans } => set_up_now(board, fans),
            Mode::Remove => remove_now(),
            Mode::Service => crate::hw::service::run(),
        })
    }

    /// A handle to Windows' service manager or to the service, closed when dropped.
    struct Sc(SC_HANDLE);

    impl Drop for Sc {
        fn drop(&mut self) {
            // SAFETY: our own handle, closed once
            unsafe { CloseServiceHandle(self.0) };
        }
    }

    /// `made`, or Windows' error code for the call that should have made it.
    fn handle(made: SC_HANDLE) -> Result<Sc, u32> {
        // SAFETY: plain call, right after the one that failed
        if made.is_null() { Err(unsafe { GetLastError() }) } else { Ok(Sc(made)) }
    }

    fn manager(access: u32) -> Result<Sc, u32> {
        // SAFETY: plain call: this PC's service manager, its usual database
        handle(unsafe { OpenSCManagerW(null(), null(), access) })
    }

    fn service(scm: &Sc, access: u32) -> Result<Sc, u32> {
        let name = wide(NAME);
        // SAFETY: the name outlives the call
        handle(unsafe { OpenServiceW(scm.0, name.as_ptr(), access) })
    }

    /// SERVICE_STOPPED, SERVICE_RUNNING…; none when Windows won't say.
    fn state(svc: &Sc) -> Option<u32> {
        // SAFETY: fills the struct
        unsafe {
            let mut status: SERVICE_STATUS = std::mem::zeroed();
            (QueryServiceStatus(svc.0, &mut status) != 0).then_some(status.dwCurrentState)
        }
    }

    /// Asks the service to stop and gives it 2.75 s: its loop hears at once, and its watchdog ends a loop that
    /// can't after 2 s (`service::STOP_MS`). True once it has stopped, or wasn't running.
    fn stop(svc: &Sc) -> bool {
        // SAFETY: fills the struct; it fails harmlessly when the service isn't running
        unsafe {
            let mut status: SERVICE_STATUS = std::mem::zeroed();
            ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status);
        }
        (0..12).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(250));
            }
            state(svc) == Some(SERVICE_STOPPED)
        })
    }

    /// What Windows does when the service ends without having stopped properly, or with an error: with `fans` it starts it
    /// again after 1 s, 10 s and then a minute, to give back the fans that ran at a speed of Cinder's; else nothing.
    fn restarts(svc: &Sc, fans: bool) -> Result<(), u32> {
        let mut again = [1_000, 10_000, 60_000].map(|ms| SC_ACTION { Type: SC_ACTION_RESTART, Delay: ms });
        // (no actions, with a list that isn't null: takes earlier ones away)
        let actions = SERVICE_FAILURE_ACTIONSW { dwResetPeriod: 86_400, lpRebootMsg: null_mut(), lpCommand: null_mut(), cActions: if fans { 3 } else { 0 }, lpsaActions: again.as_mut_ptr() };
        let flag = SERVICE_FAILURE_ACTIONS_FLAG { fFailureActionsOnNonCrashFailures: fans.into() };
        // SAFETY: the structs and the list outlive the calls; the error is read right after the call that failed
        unsafe {
            if ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_FAILURE_ACTIONS, (&raw const actions).cast()) == 0 || ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_FAILURE_ACTIONS_FLAG, (&raw const flag).cast()) == 0 {
                return Err(GetLastError());
            }
        }
        Ok(())
    }

    /// Elevated: `set_up_files`, and when that fails over a service that was set up before, its settings go back: the app
    /// then says that it wasn't changed.
    fn set_up_now(board: bool, fans: Option<String>) -> i32 {
        let config = dir().map(|dir| dir.join("config.json")).unwrap_or_default();
        let was = fs::read(&config);
        let code = set_up_files(board, fans);
        if matches!(code, 12 | 13 | 15 | 16 | 20)
            && let Ok(was) = was
        {
            let _ = crate::settings::save_atomic(&config, &was);
        }
        code
    }

    /// Elevated: copy this exe into the admin-only folder, register the service (or bring an older registration up
    /// to date), limit who may do what to it, and start it.
    fn set_up_files(board: bool, fans: Option<String>) -> i32 {
        let (Some(dir), Ok(me)) = (dir(), std::env::current_exe()) else { return 11 };
        let exe = dir.join("cinder.exe");
        // What went wrong goes in the service's log, for the test report: the exit code alone names neither the call
        // nor Windows' error. Only those two are written, never a path (this program may sit in a user's profile).
        // Before the folder is there (a first set-up that fails at once) the line is lost
        let fail = |code: i32, what: &str, e: u32| {
            Log::new(&dir).say(&format!("set-up: {what} failed, Windows error {e}"));
            code
        };
        let scm = match manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE) {
            Ok(scm) => scm,
            Err(e) => return fail(13, "OpenSCManager", e),
        };
        let old = match service(&scm, SERVICE_ALL_ACCESS) {
            Ok(svc) => Some(svc),
            Err(ERROR_SERVICE_DOES_NOT_EXIST) => None,
            Err(e) => return fail(13, "OpenService", e),
        };
        // a fan is never set by a service that nothing would start again, so that comes before the setting: whatever ends
        // the set-up half way, the old service may start with it
        if let (Some(svc), true) = (&old, fans.is_some())
            && let Err(e) = restarts(svc, true)
        {
            return fail(20, "ChangeServiceConfig2 (failure actions)", e);
        }
        // the service's settings, which it reads once, as it starts. In place before the old copy is stopped: an
        // open Cinder may start the service again at any moment from then on
        let config = match &fans {
            Some(tune) => serde_json::json!({ "board": true, "fans": tune }),
            None => serde_json::json!({ "board": board }),
        };
        if fs::create_dir_all(&dir).is_err() || crate::settings::save_atomic(&dir.join("config.json"), config.to_string().as_bytes()).is_err() {
            return 12;
        }
        // a running copy must stop before its file can be replaced; again on each try, as an open Cinder may have
        // started it again
        let mut copy_error = 0;
        let replace = || old.as_ref().is_none_or(stop) && fs::copy(&me, &exe).inspect_err(|e| copy_error = e.raw_os_error().unwrap_or(0) as u32).is_ok();
        if !retry(replace) {
            // (0: the old service didn't stop, so no copy was tried)
            return fail(12, "stopping the old service and copying the program", copy_error);
        }
        // started on request, as SYSTEM (PawnIO admits only SYSTEM and administrators), in a process of its own
        let (name, display, run, account, password) = (wide(NAME), wide(DISPLAY), wide(&command(&exe.to_string_lossy())), wide("LocalSystem"), wide(""));
        // SAFETY: every string outlives the calls; no load order group, tag or dependencies
        let fresh = old.is_none();
        let svc = match old {
            Some(svc) => match unsafe { ChangeServiceConfigW(svc.0, SERVICE_WIN32_OWN_PROCESS, SERVICE_DEMAND_START, SERVICE_ERROR_NORMAL, run.as_ptr(), null(), null_mut(), null(), account.as_ptr(), password.as_ptr(), display.as_ptr()) } {
                0 => Err(unsafe { GetLastError() }),
                _ => Ok(svc),
            },
            None => handle(unsafe { CreateServiceW(scm.0, name.as_ptr(), display.as_ptr(), SERVICE_ALL_ACCESS, SERVICE_WIN32_OWN_PROCESS, SERVICE_DEMAND_START, SERVICE_ERROR_NORMAL, run.as_ptr(), null(), null_mut(), null(), account.as_ptr(), password.as_ptr()) }),
        };
        let svc = match svc {
            Ok(svc) => svc,
            Err(ERROR_SERVICE_MARKED_FOR_DELETE) => return 16,
            Err(e) => return fail(13, "CreateService or ChangeServiceConfig", e),
        };
        let (mut about, mut keeps) = (wide(ABOUT), SERVICE_PRIVILEGES.iter().flat_map(|p| wide(p)).chain(Some(0)).collect::<Vec<u16>>());
        let (description, privileges) = (SERVICE_DESCRIPTIONW { lpDescription: about.as_mut_ptr() }, SERVICE_REQUIRED_PRIVILEGES_INFOW { pmszRequiredPrivileges: keeps.as_mut_ptr() });
        // SAFETY: the structs and the strings they point to outlive the calls; the privileges are a list of strings
        // ended by an empty one. Each error is read right after the call that failed, before the rules are freed
        // (which may leave another)
        let limited = unsafe {
            ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_DESCRIPTION, (&raw const description).cast());
            if ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO, (&raw const privileges).cast()) == 0 {
                Err(("ChangeServiceConfig2 (privileges)", GetLastError()))
            } else {
                match Descriptor::new(SERVICE_SDDL) {
                    None => Err(("reading the service's rules", GetLastError())),
                    Some(rules) if SetServiceObjectSecurity(svc.0, DACL_SECURITY_INFORMATION, rules.0) == 0 => Err(("SetServiceObjectSecurity", GetLastError())),
                    Some(_) => Ok(()),
                }
            }
        };
        if let Err((what, e)) = limited {
            if fresh {
                // a service just made, without its rules, isn't left behind: the app would call it "not set up" and
                // offer no way to remove it
                // SAFETY: our own handle
                unsafe { DeleteService(svc.0) };
            }
            return fail(15, what, e);
        }
        // (for a new service, and off again without fan control, where a failure doesn't matter)
        if let Err(e) = restarts(&svc, fans.is_some())
            && fans.is_some()
        {
            if fresh {
                // SAFETY: our own handle
                unsafe { DeleteService(svc.0) };
            }
            return fail(20, "ChangeServiceConfig2 (failure actions)", e);
        }
        // last of the files: from here on the app takes the service to be set up
        if let Err(e) = fs::write(dir.join("version.txt"), env!("CARGO_PKG_VERSION")) {
            return fail(12, "writing the version note", e.raw_os_error().unwrap_or(0) as u32);
        }
        // SAFETY: our own handle; no arguments. The error is read right after the call that failed
        let e = unsafe { if StartServiceW(svc.0, 0, null()) == 0 { GetLastError() } else { 0 } };
        if e == 0 || e == ERROR_SERVICE_ALREADY_RUNNING { 0 } else { fail(14, "StartService", e) }
    }

    /// Elevated: delete and stop the service and delete its folder. 0 also when there was nothing.
    fn remove_now() -> i32 {
        let Ok(scm) = manager(SC_MANAGER_CONNECT) else { return 13 };
        match service(&scm, SERVICE_STOP | SERVICE_QUERY_STATUS | DELETE) {
            Ok(svc) => {
                // deleted before it is stopped: Windows starts no service that is on its way out, so an open Cinder
                // can't bring it back (and lock its file again) before the folder goes
                // SAFETY: our own handle. Already on its way out counts as deleted
                if unsafe { DeleteService(svc.0) == 0 && GetLastError() != ERROR_SERVICE_MARKED_FOR_DELETE } {
                    return 13;
                }
                stop(&svc);
            }
            Err(ERROR_SERVICE_DOES_NOT_EXIST) => {}
            Err(_) => return 13,
        }
        // (it gave the fans back as it stopped, unless it couldn't)
        let back = crate::hw::service::give_back_now();
        let Some(dir) = dir() else { return if back { 0 } else { 19 } };
        // the exe can stay locked for a moment after the service stopped
        let gone = retry(|| !dir.exists() || fs::remove_dir_all(&dir).is_ok());
        if let Some(parent) = dir.parent() {
            let _ = fs::remove_dir_all(parent.join("PawnIO setup")); // src/extras.rs, if its clean-up failed
            let _ = fs::remove_dir(parent); // only if it's empty
        }
        match (back, gone) {
            (false, _) => 19,
            (true, false) => 17,
            (true, true) => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::status::LAYOUT;

    fn found(driver: bool, service: Option<&str>, status: Option<Status>) -> Found {
        Found { driver: driver.then(|| "2.2.0".to_string()), service: service.map(str::to_string), status, board: None, fans: None }
    }

    #[test]
    fn each_state_from_what_is_found() {
        let ours = env!("CARGO_PKG_VERSION");
        let live = Status { hw: LAYOUT, at: 1000, ..Status::default() };
        assert_eq!(state(&found(false, Some(ours), Some(live.clone())), 1000), State::NoDriver);
        assert_eq!(state(&found(true, None, None), 1000), State::Missing);
        let old = Found { driver: Some("2.1.0.0".into()), ..found(true, Some(ours), Some(live.clone())) };
        assert_eq!(state(&old, 1000), State::OldDriver("2.1.0.0".into()));
        assert_eq!((version("2.2.0.0"), version("2.10"), version("v2"), version("")), (Some([2, 2, 0]), Some([2, 10, 0]), None, None));
        assert_eq!(state(&found(true, Some("0.20.0"), Some(live.clone())), 1000), State::Outdated("0.20.0".into()));
        assert_eq!(state(&found(true, Some(ours), None), 1000), State::Stopped);
        assert_eq!(state(&found(true, Some(ours), Some(live.clone())), 1060), State::Stopped);
        assert_eq!(state(&found(true, Some(ours), Some(live.clone())), 1001), State::Running);
        let failed = Status { errors: vec!["PawnIO didn't take its module on this PC.".into(), "second".into()], ..live };
        assert_eq!(state(&found(true, Some(ours), Some(failed)), 1001), State::Failed("PawnIO didn't take its module on this PC.".into()));
    }

    #[test]
    fn only_the_four_exact_starts_are_the_services() {
        let m = |args: &[&str]| mode(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(m(&["--hw-setup"]), Some(Mode::SetUp { board: false, fans: None }));
        assert_eq!(m(&["--hw-setup", "board"]), Some(Mode::SetUp { board: true, fans: None }));
        let tune = r"C:\Users\a\AppData\Roaming\Cinder\tune.json";
        assert_eq!(m(&["--hw-setup", "fans", tune]), Some(Mode::SetUp { board: true, fans: Some(tune.into()) }));
        assert_eq!(m(&["--hw-remove"]), Some(Mode::Remove));
        assert_eq!(m(&["--hw-service"]), Some(Mode::Service));
        for other in [
            &[][..],
            &["--hw-setup", "Board"],
            &["--hw-setup", "board", "x"],
            &["--hw-setup", "fans"],
            &["--hw-setup", "fans", r"\\server\share\tune.json"],
            &["--hw-setup", "fans", r"C:\Windows\win.ini"],
            &["--hw-setup", "fans", r"C:\a\..\tune.json"],
            &["--hw-setup", "fans", r"C:\a\tune.json", "x"],
            &["--hw-setup", "board", r"C:\a\tune.json"],
            &["--hw-setup", ""],
            &["--hw-setup board"],
            &["--hw-remove", "x"],
            &["--hw-service", r"C:\somewhere\config.json"],
            &["board", "--hw-setup"],
            &["--hw-Service"],
            &["--hw"],
            &["--nvidia-remove"],
            &["--self-test"],
        ] {
            assert_eq!(m(other), None, "{other:?}");
        }
    }

    #[test]
    fn the_service_lets_a_signed_in_user_start_and_ask_and_nothing_else() {
        let entries: Vec<&str> = SERVICE_SDDL.strip_prefix("D:(").and_then(|s| s.strip_suffix(')')).unwrap().split(")(").collect();
        // allow; no flags; the rights; no object types; who
        let parts: Vec<Vec<&str>> = entries.iter().map(|e| e.split(';').collect()).collect();
        assert!(parts.iter().all(|p| p.len() == 6 && p[0] == "A" && p[1].is_empty() && p[3].is_empty() && p[4].is_empty()), "{parts:?}");
        let rights = |who: &str| parts.iter().filter(|p| p[5] == who).map(|p| p[2]).collect::<Vec<_>>();
        // every service right and every standard one
        let all = "CCDCLCSWRPWPDTLOCRSDRCWDWO";
        assert_eq!((rights("SY"), rights("BA")), (vec![all], vec![all]));
        // ask its state (LC) and start it (RP): no stop (WP), change (DC), delete (SD) or new rules (WD, WO)
        assert_eq!(rights("IU"), ["LCRP"]);
        // nobody else: not every user, not signed-in-anywhere users, not services, not the network
        assert_eq!(parts.len(), 3);
        // only who may do what: no owner, no group, no audit rules
        assert!(!SERVICE_SDDL.contains("O:") && !SERVICE_SDDL.contains("G:") && !SERVICE_SDDL.contains("S:"));
    }

    #[test]
    fn a_file_larger_than_anything_the_service_writes_isnt_read() {
        let dir = crate::tune::TestDir::new("hw-small");
        let file = dir.join("status.json");
        assert_eq!(small(&file), None, "not there");
        std::fs::write(&file, vec![b' '; 65536]).unwrap();
        assert_eq!(small(&file).map(|b| b.len()), Some(65536));
        std::fs::write(&file, vec![b' '; 65537]).unwrap();
        assert_eq!(small(&file), None);
    }

    #[test]
    fn an_open_cinder_cant_bring_the_old_service_back_half_way_through() {
        // the app may ask Windows to start the service at any moment. (These steps only run on Windows, elevated:
        // their order is read from the source.)
        let code = include_str!("setup.rs");
        let in_order = |from: &str, steps: &[&str]| {
            let body = &code[code.find(from).unwrap()..];
            let at: Vec<usize> = steps.iter().map(|step| body.find(step).expect(step)).collect();
            assert!(at.is_sorted(), "{from} {at:?}");
        };
        // the setting is written before the old copy is stopped, so a service started again from then on reads the
        // new one; an already running service counts as started at the end
        in_order("fn set_up_now(", &["save_atomic(&dir.join(\"config.json\")", "is_none_or(stop)", "fs::copy(", "StartServiceW("]);
        // marked as deleted before it is stopped: Windows won't start it again while its folder is removed
        in_order("fn remove_now(", &["DeleteService(", "stop(&svc)", "give_back_now()", "remove_dir_all("]);
    }

    #[test]
    fn windows_runs_the_copy_in_quotes_with_the_one_fixed_argument() {
        assert_eq!(command(r"C:\Program Files\Cinder\Hardware\cinder.exe"), r#""C:\Program Files\Cinder\Hardware\cinder.exe" --hw-service"#);
        assert_eq!(mode(&["--hw-service".to_string()]), Some(Mode::Service));
    }

    #[test]
    fn the_uninstaller_removes_the_service_when_its_copy_is_there() {
        let setup = include_str!("../../packaging/windows/cinder.iss");
        let undo = setup.split("procedure CurUninstallStepChanged").nth(1).unwrap();
        let (there, remove) = (undo.find(r"FileExists(ExpandConstant('{commonpf64}\Cinder\Hardware\cinder.exe'))").unwrap(), undo.find("'--hw-remove'").unwrap());
        assert!(there < remove);
        // through Windows' permission prompt, and with the mode this program takes
        assert!(undo[there..remove].contains("ShellExec('runas'"));
        assert_eq!(mode(&["--hw-remove".to_string()]), Some(Mode::Remove));
    }

    #[test]
    fn each_way_setting_up_or_removing_stops_has_its_own_sentence() {
        let said: std::collections::HashSet<String> = [1223, 12, 13, 14, 15, 16, 18, 20, 99].map(|code| set_up_error(code, false)).into_iter().chain([1223, 13, 17, 18, 19, 99].map(remove_error)).collect();
        assert_eq!(said.len(), 15);
        assert_eq!(set_up_error(11, false), set_up_error(12, false));
        assert!(set_up_error(99, false).contains("code 99") && remove_error(5).contains("code 5"));
        assert!(said.iter().all(|s| s.ends_with('.') && s.contains("hardware service")), "{said:?}");
    }

    #[test]
    fn a_no_at_windows_prompt_says_what_is_true_of_the_service_afterwards() {
        // the first set-up refused: there is no service
        assert_eq!(set_up_error(1223, false), "Windows didn't get permission, so the hardware service isn't set up.");
        // Update…, or the motherboard switch, refused: the service that was set up is still set up, and still reads
        assert_eq!(set_up_error(1223, true), "Windows didn't get permission, so the hardware service stays as it was.");
        // removal refused: nothing was removed
        assert_eq!(remove_error(1223), "Windows didn't get permission, so the hardware service is still installed.");
        // a copy that failed over a service that was there didn't take that one away either
        assert_eq!(set_up_error(12, true), "Couldn't copy Cinder into Program Files, so the hardware service wasn't updated.");
        assert!(!set_up_error(11, true).contains("isn't set up") && set_up_error(12, false).ends_with("isn't set up."));
        // what the elevated set-up itself reports is the same with or without one before
        for code in [13, 14, 15, 16, 18, 99] {
            assert_eq!(set_up_error(code, true), set_up_error(code, false), "{code}");
        }
    }

    #[test]
    fn a_set_up_or_removal_that_a_busy_file_holds_up_ends_itself_and_says_so() {
        // (elevated and Windows only: read from the source.) The limit is running before either can touch a file,
        // and never for the service itself, which has its own watchdog
        let code = include_str!("setup.rs");
        let body = &code[code.find("    pub fn run_mode(").unwrap()..];
        let at = |step: &str| body.find(step).expect(step);
        assert!(at("mode != Mode::Service") < at("std::process::exit(18)") && at("std::process::exit(18)") < at("set_up_now(board, fans)") && at("set_up_now(board, fans)") < at("remove_now()"));
        // code 18 says what was stopped and what to do, and claims nothing about what is left
        for said in [set_up_error(18, false), remove_error(18)] {
            assert!(said.contains("didn't finish in 2 minutes and was stopped") && said.ends_with("Try again.") && !said.contains("is set up") && !said.contains("is removed"), "{said}");
        }
    }
}
