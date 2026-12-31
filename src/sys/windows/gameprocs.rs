//! Windows' process pass for game sessions: the user's running programs with their executable paths, which drive a
//! game's folder is on, and the full-screen program in front, for a throttling event no library game explains.

use super::wide;
use crate::sessions::Running;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;

/// The process list, kept between passes so a program's path is asked for once.
#[derive(Default)]
pub struct Scanner(Option<System>);

impl Scanner {
    /// The running programs of the account Cinder runs as, for the session detector. A program whose path Windows
    /// won't give (a protected or elevated one, seen from a Cinder that isn't) is left out.
    pub fn running(&mut self) -> Vec<Running> {
        let sys = self.0.get_or_insert_with(System::new);
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet).with_user(UpdateKind::OnlyIfNotSet));
        let me = sysinfo::get_current_pid().ok().and_then(|pid| sys.process(pid)).and_then(|p| p.user_id().cloned());
        let program = |(pid, p): (&sysinfo::Pid, &sysinfo::Process)| {
            // services and other accounts' programs aren't the user's; where the own account can't be told, all stay
            if me.is_some() && p.user_id() != me.as_ref() {
                return None;
            }
            // an anti-cheat driver takes away the right sysinfo asks for the path with; the smaller one still answers
            let exe = p.exe().filter(|e| !e.as_os_str().is_empty()).map(Path::to_path_buf).or_else(|| path_of(pid.as_u32()))?;
            // the name without ".exe"; the desktop and Windows' own shells aren't programs anyone plays
            let name = crate::history::program_name(&exe.to_string_lossy())?;
            // Roblox stays running without a window after it is closed (and can start that way with Windows): nobody is
            // playing then.
            if name.eq_ignore_ascii_case("RobloxPlayerBeta") && !has_window(pid.as_u32()) {
                return None;
            }
            Some(Running { pid: pid.as_u32(), name, exe: Some(exe), ..Default::default() })
        };
        sys.processes().iter().filter_map(program).collect()
    }
}

/// The app Steam says is running; none when it says 0, or has never run here.
pub fn steam_app() -> Option<u32> {
    super::reg_dword(HKEY_CURRENT_USER, "Software\\Valve\\Steam", "RunningAppID").filter(|app| *app != 0)
}

/// The drive ("Drive 1", as `Info::disks` names it) that holds `path`, when its volume sits on exactly one.
pub fn drive_of(path: &Path) -> Option<String> {
    only_drive(&super::volume_disks(&crate::sessions::drive_letter(&path.to_string_lossy())?))
}

/// The one drive of a volume; none for a spanned or striped volume, whose figures are no single drive's.
fn only_drive(disks: &[u32]) -> Option<String> {
    if let [n] = disks { Some(format!("Drive {n}")) } else { None }
}

#[test]
fn a_game_on_two_drives_names_neither() {
    // VOLUME_DISK_EXTENTS: how many pieces, then 24 bytes for each, starting with its drive's number
    let mut b = [0u8; 8 + 24 * 2];
    (b[0], b[8]) = (1, 1);
    assert_eq!(only_drive(&crate::bench::win::extent_disks(&b)).as_deref(), Some("Drive 1"));
    // two pieces of one drive are still that drive
    (b[0], b[32]) = (2, 1);
    assert_eq!(only_drive(&crate::bench::win::extent_disks(&b)).as_deref(), Some("Drive 1"));
    b[32] = 3;
    assert_eq!(only_drive(&crate::bench::win::extent_disks(&b)), None);
    assert_eq!(only_drive(&[]), None);
}

/// A program's file, asked for with the least right Windows has for it.
fn path_of(pid: u32) -> Option<PathBuf> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    // SAFETY: the path buffer is passed with its length, and the process handle is closed once
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let (mut path, mut len) = ([0u16; 600], 600u32);
        let named = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        named.then(|| String::from_utf16_lossy(&path[..len as usize]).into())
    }
}

/// Whether a window has any size (a minimized one does). Roblox from the Xbox app keeps one without "visible" while it
/// waits in the background.
fn sized(window: HWND) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: plain calls on a window handle; the rectangle is a local
    unsafe { GetWindowRect(window, &mut r) != 0 && r.right > r.left && r.bottom > r.top }
}

/// Whether a program has a window that is shown.
fn has_window(pid: u32) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
    unsafe extern "system" fn look(window: HWND, wanted: isize) -> i32 {
        let mut pid = 0;
        // SAFETY: plain calls on the window Windows passes in; `wanted` is the (program, found) pair below, which outlives the call
        unsafe {
            GetWindowThreadProcessId(window, &mut pid);
            let wanted = &mut *(wanted as *mut (u32, bool));
            wanted.1 |= pid == wanted.0 && IsWindowVisible(window) != 0 && sized(window);
            !wanted.1 as i32
        }
    }
    let mut wanted = (pid, false);
    // SAFETY: the callback only runs during the call
    unsafe { EnumWindows(Some(look), &mut wanted as *mut (u32, bool) as isize) };
    wanted.1
}

#[test]
fn a_minimized_window_has_a_size_and_an_empty_one_none() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, SW_SHOWMINNOACTIVE, ShowWindow, WS_POPUP};
    let class = crate::sys::wide("STATIC");
    // SAFETY: windows of a class Windows has, made and destroyed on this thread
    unsafe {
        let make = |size| CreateWindowExW(0, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, size, size, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        let (empty, plain) = (make(0), make(200));
        assert!(!empty.is_null() && !plain.is_null());
        assert_eq!((sized(empty), sized(plain)), (false, true));
        ShowWindow(plain, SW_SHOWMINNOACTIVE);
        assert!(sized(plain));
        DestroyWindow(empty);
        DestroyWindow(plain);
    }
}

#[test]
fn a_programs_file_and_window_are_told_with_little_rights() {
    let me = std::process::id();
    let key = |p: &Path| crate::games::key_of(&crate::games::canonical(p));
    assert_eq!(path_of(me).map(|p| key(&p)), std::env::current_exe().ok().map(|p| key(&p)));
    assert_eq!((path_of(0), has_window(0)), (None, false));
    // the desktop always has its window; where nobody is signed in there is none to look at
    use windows_sys::Win32::UI::WindowsAndMessaging::GetShellWindow;
    // SAFETY: takes nothing, gives a window or null
    let shell = unsafe { GetShellWindow() };
    assert!(shell.is_null() || has_window(program_of(shell)));
}

/// The program a window belongs to; 0 when there's no such window.
pub fn program_of(window: HWND) -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetClassNameW, GetWindowThreadProcessId};
    let (mut pid, mut class) = (0, [0u16; 32]);
    // SAFETY: plain calls that take any window handle; the class buffer is passed with its length
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
        // a Microsoft Store (UWP) game's window belongs to Windows' frame host; the game owns the window inside it
        let n = GetClassNameW(window, class.as_mut_ptr(), 32).max(0) as usize;
        if String::from_utf16_lossy(&class[..n]) == "ApplicationFrameWindow" {
            let inner = FindWindowExW(window, null_mut(), wide("Windows.UI.Core.CoreWindow").as_ptr(), null());
            if !inner.is_null() {
                GetWindowThreadProcessId(inner, &mut pid);
            }
        }
    }
    pid
}

/// The program whose window is in front and fills its screen, by its file's name; `None` when there's none or no way
/// to tell. What `activity::current` falls back on when the session detector names no game (one outside the
/// library, or Game sessions is off). A few calls on one window when a throttling event or a stress test starts:
/// never on a timer, and no process scan.
pub fn game_now() -> Option<String> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};
    // Windows has no list of games: the program whose window is in front and fills its screen is the best there is.
    // Only its file name is used, never its window title (a title can carry a document's or a person's name).
    // SAFETY: plain calls on the window in front; every out-parameter is a local of the right type
    unsafe {
        let front = GetForegroundWindow();
        let (mut rect, mut mi): (RECT, MONITORINFO) = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if front.is_null() || GetWindowRect(front, &mut rect) == 0 || GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return None;
        }
        let screen = mi.rcMonitor;
        if rect.left > screen.left || rect.top > screen.top || rect.right < screen.right || rect.bottom < screen.bottom {
            return None;
        }
        let pid = program_of(front);
        if pid == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        crate::history::program_name(&path_of(pid)?.to_string_lossy())
    }
}
