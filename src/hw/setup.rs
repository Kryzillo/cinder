//! Windows: setting up, updating and removing the hardware service, and what state it is in. Nothing here happens
//! without the user asking: PawnIO is installed by the user from its own site, and the service by a button that
//! brings up Windows' permission prompt.

use super::status::Status;

/// Where the user gets the driver. Cinder doesn't ship or install it.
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
pub fn set_up(board: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::set_up(board)
    }
    #[cfg(not(windows))]
    {
        let _ = board;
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

/// The modes cinder.exe runs in for the service: `--hw-setup [board]` and `--hw-remove` (through Windows' permission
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
    /// Elevated: set the service up; true to read the board's chip as well.
    SetUp(bool),
    /// Elevated: remove it.
    Remove,
    /// The service itself, started by Windows.
    Service,
}

/// Exact matches only: nothing here takes a path, a number or anything else a caller could shape.
pub fn mode(args: &[String]) -> Option<Mode> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["--hw-setup"] => Some(Mode::SetUp(false)),
        ["--hw-setup", "board"] => Some(Mode::SetUp(true)),
        ["--hw-remove"] => Some(Mode::Remove),
        ["--hw-service"] => Some(Mode::Service),
        _ => None,
    }
}

/// Windows' code for a permission prompt the user said no to.
const CANCELLED: u32 = 1223;

/// Why the elevated `--hw-setup` didn't finish, from its exit code. `before`: a service was set up already
/// (Update…, or the motherboard switch, sets up over it). A "no" at Windows' prompt leaves that one as it was, and a
/// copy that failed leaves its program: neither is a PC without the service.
pub fn set_up_error(code: u32, before: bool) -> String {
    match code {
        CANCELLED if before => "Windows didn't get permission, so the hardware service stays as it was.".into(),
        CANCELLED => "Windows didn't get permission, so the hardware service isn't set up.".into(),
        11 | 12 if before => "Couldn't copy Cinder into Program Files, so the hardware service wasn't updated.".into(),
        11 | 12 => "Couldn't copy Cinder into Program Files, so the hardware service isn't set up.".into(),
        13 => "Windows' service manager refused the hardware service.".into(),
        14 => "The hardware service is set up but didn't start. Its log is in Program Files\\Cinder\\Hardware.".into(),
        15 => "The hardware service is set up, but Windows refused the rules that let Cinder start it.".into(),
        16 => "Windows is still removing an older hardware service. Close the Services window if it's open, or restart the PC, and set it up again.".into(),
        c => format!("Setting up the hardware service stopped (code {c})."),
    }
}

/// Why the elevated `--hw-remove` didn't finish, from its exit code.
pub fn remove_error(code: u32) -> String {
    match code {
        CANCELLED => "Windows didn't get permission, so the hardware service is still installed.".into(),
        13 => "Windows' service manager wouldn't remove the hardware service.".into(),
        17 => "The hardware service is removed, but its folder in Program Files couldn't be deleted.".into(),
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
    use crate::hw::service::{ABOUT, DISPLAY, NAME};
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
        Found { driver, service, status: status() }
    }

    pub fn status() -> Option<Status> {
        serde_json::from_slice(&small(&dir()?.join("status.json"))?).ok()
    }

    /// Whether Windows knows the service: it is set up, whatever state it is in.
    fn registered() -> bool {
        manager(SC_MANAGER_CONNECT).is_ok_and(|scm| service(&scm, SERVICE_QUERY_STATUS).is_ok())
    }

    pub fn set_up(board: bool) -> Result<(), String> {
        // (asked before the prompt: what a refusal leaves is what was there)
        let before = registered();
        run_elevated(if board { "--hw-setup board" } else { "--hw-setup" }).map_err(|code| set_up_error(code, before))
    }

    pub fn remove() -> Result<(), String> {
        if !registered() && !dir().is_some_and(|d| d.exists()) {
            return Ok(());
        }
        run_elevated("--hw-remove").map_err(remove_error)
    }

    pub fn start() {
        let Ok(scm) = manager(SC_MANAGER_CONNECT) else { return };
        // the two rights `SERVICE_SDDL` gives a signed-in user
        if let Ok(svc) = service(&scm, SERVICE_START | SERVICE_QUERY_STATUS)
            && state(&svc) == Some(SERVICE_STOPPED)
        {
            // SAFETY: our own handle; no arguments are passed (the service wouldn't read them)
            unsafe { StartServiceW(svc.0, 0, null()) };
        }
    }

    pub fn run_mode(args: &[String]) -> Option<i32> {
        Some(match mode(args)? {
            Mode::SetUp(board) => set_up_now(board),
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

    /// Asks the service to stop and gives it 3 s (it checks every second at the latest). True once it has stopped,
    /// or wasn't running.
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

    /// Elevated: copy this exe into the admin-only folder, register the service (or bring an older registration up
    /// to date), limit who may do what to it, and start it.
    fn set_up_now(board: bool) -> i32 {
        let (Some(dir), Ok(me)) = (dir(), std::env::current_exe()) else { return 11 };
        let exe = dir.join("cinder.exe");
        let Ok(scm) = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE) else { return 13 };
        let old = match service(&scm, SERVICE_ALL_ACCESS) {
            Ok(svc) => Some(svc),
            Err(ERROR_SERVICE_DOES_NOT_EXIST) => None,
            Err(_) => return 13,
        };
        // the service's only setting, which it reads once, as it starts. In place before the old copy is stopped: an
        // open Cinder may start the service again at any moment from then on
        let config: &[u8] = if board { br#"{"board":true}"# } else { br#"{"board":false}"# };
        if fs::create_dir_all(&dir).is_err() || crate::settings::save_atomic(&dir.join("config.json"), config).is_err() {
            return 12;
        }
        // a running copy must stop before its file can be replaced; again on each try, as an open Cinder may have
        // started it again
        let replace = || old.as_ref().is_none_or(stop) && fs::copy(&me, &exe).is_ok();
        if !retry(replace) {
            return 12;
        }
        // started on request, as SYSTEM (PawnIO admits only SYSTEM and administrators), in a process of its own
        let (name, display, run, account, password) = (wide(NAME), wide(DISPLAY), wide(&command(&exe.to_string_lossy())), wide("LocalSystem"), wide(""));
        // SAFETY: every string outlives the calls; no load order group, tag or dependencies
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
            Err(_) => return 13,
        };
        let (mut about, mut keeps) = (wide(ABOUT), SERVICE_PRIVILEGES.iter().flat_map(|p| wide(p)).chain(Some(0)).collect::<Vec<u16>>());
        let (description, privileges) = (SERVICE_DESCRIPTIONW { lpDescription: about.as_mut_ptr() }, SERVICE_REQUIRED_PRIVILEGES_INFOW { pmszRequiredPrivileges: keeps.as_mut_ptr() });
        // SAFETY: the structs and the strings they point to outlive the calls; the privileges are a list of strings
        // ended by an empty one
        let limited = unsafe {
            ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_DESCRIPTION, (&raw const description).cast());
            ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO, (&raw const privileges).cast()) != 0
                && Descriptor::new(SERVICE_SDDL).is_some_and(|rules| SetServiceObjectSecurity(svc.0, DACL_SECURITY_INFORMATION, rules.0) != 0)
        };
        if !limited {
            return 15;
        }
        // last of the files: from here on the app takes the service to be set up
        if fs::write(dir.join("version.txt"), env!("CARGO_PKG_VERSION")).is_err() {
            return 12;
        }
        // SAFETY: our own handle; no arguments
        let started = unsafe { StartServiceW(svc.0, 0, null()) != 0 || GetLastError() == ERROR_SERVICE_ALREADY_RUNNING };
        if started { 0 } else { 14 }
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
        let Some(dir) = dir() else { return 0 };
        // the exe can stay locked for a moment after the service stopped
        let gone = retry(|| !dir.exists() || fs::remove_dir_all(&dir).is_ok());
        if let Some(parent) = dir.parent() {
            let _ = fs::remove_dir(parent); // only if it's empty
        }
        if gone { 0 } else { 17 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::status::LAYOUT;

    fn found(driver: bool, service: Option<&str>, status: Option<Status>) -> Found {
        Found { driver: driver.then(|| "2.2.0".to_string()), service: service.map(str::to_string), status }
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
        let failed = Status { errors: vec!["PawnIO refused Cinder's module.".into(), "second".into()], ..live };
        assert_eq!(state(&found(true, Some(ours), Some(failed)), 1001), State::Failed("PawnIO refused Cinder's module.".into()));
    }

    #[test]
    fn only_the_four_exact_starts_are_the_services() {
        let m = |args: &[&str]| mode(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(m(&["--hw-setup"]), Some(Mode::SetUp(false)));
        assert_eq!(m(&["--hw-setup", "board"]), Some(Mode::SetUp(true)));
        assert_eq!(m(&["--hw-remove"]), Some(Mode::Remove));
        assert_eq!(m(&["--hw-service"]), Some(Mode::Service));
        for other in [
            &[][..],
            &["--hw-setup", "Board"],
            &["--hw-setup", "board", "x"],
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
        in_order("fn remove_now(", &["DeleteService(", "stop(&svc)", "remove_dir_all("]);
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
        let said: std::collections::HashSet<String> = [1223, 12, 13, 14, 15, 16, 99].map(|code| set_up_error(code, false)).into_iter().chain([1223, 13, 17, 99].map(remove_error)).collect();
        assert_eq!(said.len(), 11);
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
        for code in [13, 14, 15, 16, 99] {
            assert_eq!(set_up_error(code, true), set_up_error(code, false), "{code}");
        }
    }
}
