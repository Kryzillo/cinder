//! Linux's process pass for game sessions: the user's running programs with their executables from /proc (under
//! `sys("/proc")`, so a fake root can test it), Steam's whole-argument `SteamLaunch AppId=N` match, where a Windows
//! program run by Wine or Proton really is on this PC, and which drive a game's folder is on.

use super::sys;
use crate::sessions::Running;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The Steam app id in a process's command line: Steam starts every game through "reaper SteamLaunch AppId=N -- ...".
pub fn steam_app(cmdline: &[u8]) -> Option<u32> {
    let mut args = cmdline.split(|b| *b == 0).skip_while(|a| *a != b"SteamLaunch");
    std::str::from_utf8(args.nth(1)?).ok()?.strip_prefix("AppId=")?.parse().ok().filter(|id| *id != 0)
}

/// The process pass (Windows' keeps its process list between passes; this one has nothing to keep).
#[derive(Default)]
pub struct Scanner;

impl Scanner {
    /// The user's running programs, for the session detector: one stat and two or three small reads per program.
    pub fn running(&mut self) -> Vec<Running> {
        scan(&sys("/proc"), crate::tune::my_uid())
    }
}

/// Every program under `proc` that belongs to `uid`. Another user's programs are left out: their executables can't
/// be read, and a game the user plays runs as the user.
fn scan(proc: &Path, uid: u32) -> Vec<Running> {
    let dirs = fs::read_dir(proc).into_iter().flatten().flatten();
    dirs.filter_map(|e| Some((e.file_name().to_str()?.parse::<u32>().ok()?, e.path()))).filter(|(_, dir)| fs::metadata(dir).is_ok_and(|m| m.uid() == uid)).filter_map(|(pid, dir)| program(pid, &dir)).collect()
}

/// One program from its /proc folder; `None` for one with no command line (a kernel thread, or one that just ended).
fn program(pid: u32, dir: &Path) -> Option<Running> {
    let cmdline = fs::read(dir.join("cmdline")).ok().filter(|c| !c.is_empty())?;
    let exe = fs::read_link(dir.join("exe")).ok();
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    if let Some(app) = steam_app(&cmdline) {
        // Steam's reaper: it lives exactly as long as the game it started, whatever the game's own programs are
        return Some(Running { pid, name: exe.as_deref().and_then(name).unwrap_or_default(), steam_app: Some(app), ..Default::default() });
    }
    let first = String::from_utf8_lossy(cmdline.split(|b| *b == 0).next().unwrap_or_default()).into_owned();
    let found = |exe: &Option<PathBuf>| exe.as_ref().is_some_and(|e| e.exists());
    if windows_path(&first) {
        // a Windows program inside Wine or Proton: `exe` is Wine's loader, the command line has the program's
        // Windows path. Its working folder is the fallback, for a path that can't be found on this PC: one that can
        // is where the program is, whatever folder it was started from.
        let prefix = environ(&fs::read(dir.join("environ")).unwrap_or_default(), "WINEPREFIX").map(PathBuf::from);
        let file = first.rsplit('\\').next().unwrap_or_default().to_string();
        let exe = wine_path(&first, prefix.as_deref());
        let cwd = if found(&exe) { None } else { fs::read_link(dir.join("cwd")).ok() };
        return Some(Running { pid, name: file, exe, cwd, steam_app: None });
    }
    if exe.as_deref().and_then(name).is_some_and(|loader| WINE_LOADERS.contains(&loader.as_str())) {
        // Wine's loader with the program as it was started: `wine /games/Example/game.exe` keeps the path it was
        // given, and a program started from inside Wine can have a relative one ("bin\game.exe"). The path is
        // taken from the working folder when it isn't whole, and the working folder is the fallback again.
        let cwd = fs::read_link(dir.join("cwd")).ok();
        let given = PathBuf::from(first.replace('\\', "/"));
        let path = if given.is_absolute() { Some(given.clone()) } else { cwd.as_ref().map(|c| c.join(&given)) };
        let exe = path.map(|p| fs::canonicalize(&p).unwrap_or(p));
        let cwd = cwd.filter(|_| !found(&exe));
        return Some(Running { pid, name: name(&given)?, exe, cwd, steam_app: None });
    }
    let exe = exe.map(|e| flatpak_path(&e, dir).unwrap_or(e));
    let name = exe.as_deref().and_then(name).or_else(|| name(Path::new(&first)))?;
    Some(Running { pid, name, exe, ..Default::default() })
}

/// Where a Flatpak's own program is on this PC: inside, every app is /app, and which one it is stands in the
/// `.flatpak-info` Flatpak puts at the top of its file system.
fn flatpak_path(exe: &Path, dir: &Path) -> Option<PathBuf> {
    let rest = exe.strip_prefix("/app").ok()?;
    let info = fs::read_to_string(dir.join("root/.flatpak-info")).ok()?;
    Some(Path::new(info.lines().find_map(|l| l.strip_prefix("app-path="))?).join(rest))
}

/// The programs among `pids` that run under one of `reapers` (Steam's, one for each game it started), and which: what
/// a game's processes leave behind goes to its reaper, so all of them stay below it.
pub fn under(reapers: &[u32], pids: &[u32]) -> Vec<(u32, u32)> {
    under_in(&sys("/proc"), reapers, pids)
}

fn under_in(proc: &Path, reapers: &[u32], pids: &[u32]) -> Vec<(u32, u32)> {
    if reapers.is_empty() {
        return Vec::new();
    }
    // "123 (name) S 45 …": the name can hold anything, a bracket too
    let parent = |pid: u32| -> Option<u32> { fs::read_to_string(proc.join(pid.to_string()).join("stat")).ok()?.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok() };
    let top = |pid: u32| std::iter::successors(Some(pid), |p| parent(*p)).skip(1).take(64).find(|p| reapers.contains(p));
    pids.iter().filter_map(|pid| Some((*pid, top(*pid)?))).collect()
}

/// Wine's own program files: a process running one of these is a Windows program, whatever its command line says.
const WINE_LOADERS: [&str; 4] = ["wine", "wine64", "wine-preloader", "wine64-preloader"];

/// "C:\Games\Example\game.exe": a drive letter, a colon and a backslash, which no Linux program starts with.
fn windows_path(arg: &str) -> bool {
    let b = arg.as_bytes();
    b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

/// A variable's value in a program's environment block (NUL-separated "NAME=value").
fn environ<'a>(block: &'a [u8], name: &str) -> Option<&'a str> {
    block.split(|b| *b == 0).find_map(|var| std::str::from_utf8(var).ok()?.strip_prefix(name)?.strip_prefix('='))
}

/// Where a Windows path inside a Wine prefix is on this PC. Every drive is a link under the prefix's `dosdevices`;
/// without the prefix only Z: can be told, which Wine sets up as the whole file system. Links on the way to the
/// program are followed, as the library knows a game by where it really is; one that is the program itself isn't:
/// Proton's own programs (services.exe) are links out of the prefix, and what's in a prefix belongs to its game.
fn wine_path(win: &str, prefix: Option<&Path>) -> Option<PathBuf> {
    let (drive, rest) = (win[..1].to_ascii_lowercase(), win[3..].replace('\\', "/"));
    let root = match prefix.map(|p| p.join(format!("dosdevices/{drive}:"))).and_then(|link| fs::canonicalize(link).ok()) {
        Some(root) => root,
        None if drive == "z" => PathBuf::from("/"),
        None => return None,
    };
    let path = root.join(rest);
    let folder = path.parent().and_then(|dir| fs::canonicalize(dir).ok());
    Some(folder.zip(path.file_name()).map(|(dir, file)| dir.join(file)).unwrap_or(path))
}

pub use super::volumes::drive_of;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steam_games_programs_are_those_under_its_reaper() {
        let d = std::env::temp_dir().join(format!("cinder-test-{}-under", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for (pid, name, parent) in [(1, "init", 0), (10, "reaper", 1), (11, "sh (x) S 7", 10), (12, "game", 11), (20, "reaper", 1), (21, "other", 20), (30, "desktop", 1)] {
            fs::create_dir_all(d.join(pid.to_string())).unwrap();
            fs::write(d.join(pid.to_string()).join("stat"), format!("{pid} ({name}) S {parent} 1 1 0")).unwrap();
        }
        assert_eq!(under_in(&d, &[10, 20], &[11, 12, 21, 30, 99]), [(11, 10), (12, 10), (21, 20)]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn steam_launch_lines_give_the_app_id() {
        let line = |args: &[&str]| args.join("\0").into_bytes();
        assert_eq!(steam_app(&line(&["/home/alex/.steam/ubuntu12_32/reaper", "SteamLaunch", "AppId=1234", "--", "/games/Example/game.x86_64", ""])), Some(1234));
        // a shortcut to another program has a number too
        assert_eq!(steam_app(&line(&["reaper", "SteamLaunch", "AppId=4000000001", "--", "/usr/bin/other"])), Some(4000000001));
        // whole arguments only: the words inside another argument aren't a launch
        for not_a_game in [&["bash", "-c", "echo AppId=5"][..], &["reaper", "SteamLaunch"], &["reaper", "SteamLaunch", "AppId=0"], &["reaper", "SteamLaunch", "AppId=x"], &["SteamLaunch AppId=7"], &[]] {
            assert_eq!(steam_app(&line(not_a_game)), None, "{not_a_game:?}");
        }
    }

    /// A made-up /proc for user `uid`: Steam's reaper with a native game under it, a Proton game, a Wine game in a
    /// prefix of its own, games started by Wine itself, an everyday program, a kernel thread and another user's
    /// program.
    #[test]
    fn the_users_programs_are_read_from_proc() {
        let d = std::env::temp_dir().join(format!("cinder-test-{}-gameprocs", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let proc = d.join("proc");
        let put = |pid: u32, args: &[&str], exe: Option<&str>, cwd: Option<&str>, env: &[&str]| {
            let dir = proc.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("cmdline"), if args.is_empty() { Vec::new() } else { format!("{}\0", args.join("\0")).into_bytes() }).unwrap();
            fs::write(dir.join("environ"), env.join("\0")).unwrap();
            for (link, to) in [("exe", exe), ("cwd", cwd)] {
                if let Some(to) = to {
                    std::os::unix::fs::symlink(to, dir.join(link)).unwrap();
                }
            }
        };
        let real_file = |dir: &Path, name: &str| {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join(name), "").unwrap();
            fs::canonicalize(dir.join(name)).unwrap()
        };
        // the prefix's drives: C: inside it, D: a second library, Z: everything
        let prefix = d.join("prefix");
        fs::create_dir_all(prefix.join("dosdevices")).unwrap();
        fs::create_dir_all(prefix.join("drive_c")).unwrap();
        fs::create_dir_all(d.join("library")).unwrap();
        std::os::unix::fs::symlink("../drive_c", prefix.join("dosdevices/c:")).unwrap();
        std::os::unix::fs::symlink(d.join("library"), prefix.join("dosdevices/d:")).unwrap();
        std::os::unix::fs::symlink("/", prefix.join("dosdevices/z:")).unwrap();
        // Proton's own programs in a prefix are links to its files elsewhere: they stay the prefix's
        fs::create_dir_all(prefix.join("drive_c/windows/system32")).unwrap();
        fs::write(d.join("services.exe"), "").unwrap();
        std::os::unix::fs::symlink(d.join("services.exe"), prefix.join("drive_c/windows/system32/services.exe")).unwrap();
        let wineprefix = format!("WINEPREFIX={}", prefix.display());
        put(100, &["/home/alex/.steam/ubuntu12_32/reaper", "SteamLaunch", "AppId=1001", "--", "/games/Example Racing 4/racing"], Some("/home/alex/.steam/ubuntu12_32/reaper"), Some("/games/Example Racing 4"), &[]);
        put(101, &["/games/Example Racing 4/racing", "-fullscreen"], Some("/games/Example Racing 4/racing"), Some("/games/Example Racing 4"), &[]);
        put(200, &["D:\\Example Quest II\\bin\\quest.exe", "-dx12"], Some("/opt/proton/files/bin/wine64-preloader"), Some("/games/Example Quest II"), &["HOME=/home/alex", &wineprefix, "LANG=C"]);
        put(201, &["C:\\windows\\system32\\services.exe"], Some("/opt/proton/files/bin/wine64-preloader"), Some("/tmp"), &[&wineprefix]);
        put(202, &["Z:\\games\\Example Tactics\\tactics.exe"], Some("/usr/bin/wine64-preloader"), Some("/games/Example Tactics"), &[]);
        put(203, &["E:\\setup.exe"], Some("/usr/bin/wine-preloader"), Some("/media/disc"), &[&wineprefix]);
        // started by Wine itself (a Heroic or Lutris runner): the path as it was given, whole or from the working folder
        put(204, &["/home/alex/Games/Heroic/Example Arena/arena.exe", "-windowed"], Some("/opt/wine-ge/bin/wine64-preloader"), Some("/home/alex/Games/Heroic/Example Arena"), &[]);
        put(205, &["bin\\arena.exe"], Some("/usr/bin/wine"), Some("/games/Example Arena"), &[]);
        put(206, &["launcher.exe"], Some("/usr/bin/wine-preloader"), None, &[]);
        // through a link to a library on another drive, from a working folder above the program's (Unreal's games)
        std::os::unix::fs::symlink(d.join("library"), d.join("link")).unwrap();
        let rogue = real_file(&d.join("library/Example Rogue/Binaries/Win64"), "rogue.exe");
        put(207, &[&format!("Z:{}\\Example Rogue\\Binaries\\Win64\\rogue.exe", d.join("link").to_string_lossy().replace('/', "\\"))], Some("/usr/bin/wine64-preloader"), Some("/games/Example Rogue"), &[&wineprefix]);
        // another program, started from a game's folder in either way: it is where it is, not in that game
        let tool = real_file(&d.join("tools"), "other.exe");
        put(208, &[&format!("Z:{}", tool.to_string_lossy().replace('/', "\\"))], Some("/usr/bin/wine64-preloader"), Some("/games/Example Tactics"), &[]);
        put(209, &[tool.to_str().unwrap()], Some("/usr/bin/wine"), Some("/games/Example Tactics"), &[]);
        put(300, &["/usr/bin/editor", "notes.txt"], Some("/usr/bin/editor"), Some("/home/alex"), &[]);
        // two Flatpaks' programs: one says which app it is, one can't be looked into
        put(301, &["/proc/self/exe"], Some("/app/bin/sober"), Some("/home/alex"), &[]);
        fs::create_dir_all(proc.join("301/root")).unwrap();
        fs::write(proc.join("301/root/.flatpak-info"), "[Application]\nname=org.vinegarhq.Sober\n\n[Instance]\napp-path=/var/lib/flatpak/app/org.vinegarhq.Sober/x86_64/stable/1f/files\n").unwrap();
        put(302, &["/app/bin/example"], Some("/app/bin/example"), Some("/home/alex"), &[]);
        put(2, &[], None, None, &[]);
        fs::write(proc.join("uptime"), "1 1").unwrap();
        let uid = fs::metadata(&proc).unwrap().uid();
        let mut got = scan(&proc, uid);
        got.sort_by_key(|p| p.pid);
        let real = |p: &Path| fs::canonicalize(p).unwrap();
        let plain = |pid, name: &str, exe: &str| Running { pid, name: name.into(), exe: Some(exe.into()), ..Default::default() };
        let wine = |pid, name: &str, exe: Option<PathBuf>, cwd: &str| Running { pid, name: name.into(), exe, cwd: Some(cwd.into()), steam_app: None };
        let want = vec![
            Running { pid: 100, name: "reaper".into(), steam_app: Some(1001), ..Default::default() },
            plain(101, "racing", "/games/Example Racing 4/racing"),
            wine(200, "quest.exe", Some(real(&d.join("library")).join("Example Quest II/bin/quest.exe")), "/games/Example Quest II"),
            plain(201, "services.exe", &real(&prefix.join("drive_c")).join("windows/system32/services.exe").to_string_lossy()),
            wine(202, "tactics.exe", Some("/games/Example Tactics/tactics.exe".into()), "/games/Example Tactics"),
            // a drive the prefix doesn't have: only the working folder is left to go by
            wine(203, "setup.exe", None, "/media/disc"),
            wine(204, "arena.exe", Some("/home/alex/Games/Heroic/Example Arena/arena.exe".into()), "/home/alex/Games/Heroic/Example Arena"),
            wine(205, "arena.exe", Some("/games/Example Arena/bin/arena.exe".into()), "/games/Example Arena"),
            // no working folder to take a relative path from: its name is all there is
            Running { pid: 206, name: "launcher.exe".into(), ..Default::default() },
            plain(207, "rogue.exe", rogue.to_str().unwrap()),
            plain(208, "other.exe", tool.to_str().unwrap()),
            plain(209, "other.exe", tool.to_str().unwrap()),
            plain(300, "editor", "/usr/bin/editor"),
            plain(301, "sober", "/var/lib/flatpak/app/org.vinegarhq.Sober/x86_64/stable/1f/files/bin/sober"),
            plain(302, "example", "/app/bin/example"),
        ];
        assert_eq!(got, want);
        // nobody else's programs: this user owns none of these
        assert_eq!(scan(&proc, uid.wrapping_add(1)), Vec::new());
        assert_eq!(scan(&d.join("missing"), uid), Vec::new());
        assert_eq!(environ(b"A=1\0WINEPREFIX_OLD=/x\0WINEPREFIX=/home/alex/p\0", "WINEPREFIX"), Some("/home/alex/p"));
        assert!(!windows_path("/usr/bin/x") && !windows_path("C:") && !windows_path("c:/x/y") && windows_path("c:\\x"));
        let _ = fs::remove_dir_all(&d);
    }

    /// On a real PC, read-only: `cargo test -- --ignored live_programs`. Prints counts, never a name or a path.
    #[test]
    #[ignore = "reads this PC's own /proc"]
    fn live_programs_of_this_pc() {
        let all = scan(Path::new("/proc"), crate::tune::my_uid());
        let me = all.iter().find(|p| p.pid == std::process::id()).expect("this test's own program is among the user's");
        assert_eq!(me.exe, std::env::current_exe().ok(), "its program file is read whole");
        let wine: Vec<&Running> = all.iter().filter(|p| p.cwd.is_some() || p.name.to_lowercase().ends_with(".exe")).collect();
        println!("{} programs: {} with a program file, {} started by Steam, {} inside Wine or Proton ({} of them found on this PC)", all.len(), all.iter().filter(|p| p.exe.is_some()).count(), all.iter().filter(|p| p.steam_app.is_some()).count(), wine.len(), wine.iter().filter(|p| p.exe.as_ref().is_some_and(|e| e.exists())).count());
        // from a folder to a whole drive: where one is named, it is one the kernel lists (a folder in memory names none)
        for dir in ["/", "/home", "/tmp"] {
            let drive = drive_of(Path::new(dir));
            println!("{dir} is on: {drive:?}");
            assert!(drive.is_none_or(|d| Path::new("/sys/block").join(d).exists()));
        }
    }
}
