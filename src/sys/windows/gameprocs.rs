//! Windows' process pass for game sessions: the user's running programs with their executable paths, which drive a
//! game's folder is on, and the full-screen program in front, for a throttling event no library game explains.

use super::wide;
use crate::sessions::Running;
use std::path::Path;
use std::ptr::{null, null_mut};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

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
            let exe = p.exe().filter(|e| !e.as_os_str().is_empty())?;
            // the name without ".exe"; the desktop and Windows' own shells aren't programs anyone plays
            let name = crate::history::program_name(&exe.to_string_lossy())?;
            Some(Running { pid: pid.as_u32(), name, exe: Some(exe.to_path_buf()), ..Default::default() })
        };
        sys.processes().iter().filter_map(program).collect()
    }
}

/// The drive ("Drive 1", as `Info::disks` names it) that holds `path`, when its volume sits on exactly one.
pub fn drive_of(path: &Path) -> Option<String> {
    let letter = crate::sessions::drive_letter(&path.to_string_lossy())?;
    // shortcut: the first 16 drives; a PC with more names no drive for a game on the rest
    (0..16).map(|n| format!("Drive {n}")).find(|drive| super::drive_letters(drive).iter().any(|l| l.eq_ignore_ascii_case(&letter)))
}

/// The program whose window is in front and fills its screen, by its file's name; `None` when there's none or no way
/// to tell. What `activity::current` falls back on when the session detector names no game (one outside the
/// library, or Game sessions is off). A few calls on one window when a throttling event or a stress test starts:
/// never on a timer, and no process scan.
pub fn game_now() -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, RECT};
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId};
    // Windows has no list of games: the program whose window is in front and fills its screen is the best there is.
    // Only its file name is used, never its window title (a title can carry a document's or a person's name).
    // SAFETY: plain calls on the window in front; every out-parameter is a local of the right type, the class and
    // path buffers are passed with their lengths, and the process handle is closed once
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
        let mut pid = 0;
        GetWindowThreadProcessId(front, &mut pid);
        // a Microsoft Store (UWP) game's window belongs to Windows' frame host; the game owns the window inside it
        let mut class = [0u16; 32];
        let n = GetClassNameW(front, class.as_mut_ptr(), 32).max(0) as usize;
        if String::from_utf16_lossy(&class[..n]) == "ApplicationFrameWindow" {
            let inner = FindWindowExW(front, null_mut(), wide("Windows.UI.Core.CoreWindow").as_ptr(), null());
            if !inner.is_null() {
                GetWindowThreadProcessId(inner, &mut pid);
            }
        }
        if pid == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let (mut path, mut len) = ([0u16; 600], 600u32);
        let named = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        if named { crate::history::program_name(&String::from_utf16_lossy(&path[..len as usize])) } else { None }
    }
}
