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
    if windows_path(&first) {
        // a Windows program inside Wine or Proton: `exe` is Wine's loader, the command line has the program's
        // Windows path. Its working folder is the fallback, for a path whose drive can't be found.
        let prefix = environ(&fs::read(dir.join("environ")).unwrap_or_default(), "WINEPREFIX").map(PathBuf::from);
        let file = first.rsplit('\\').next().unwrap_or_default().to_string();
        return Some(Running { pid, name: file, exe: wine_path(&first, prefix.as_deref()), cwd: fs::read_link(dir.join("cwd")).ok(), steam_app: None });
    }
    if exe.as_deref().and_then(name).is_some_and(|loader| WINE_LOADERS.contains(&loader.as_str())) {
        // Wine's loader with the program as it was started: `wine /games/Example/game.exe` keeps the path it was
        // given, and a program started from inside Wine can have a relative one ("bin\game.exe"). The path is
        // taken from the working folder when it isn't whole, and the working folder is the fallback again.
        let cwd = fs::read_link(dir.join("cwd")).ok();
        let given = PathBuf::from(first.replace('\\', "/"));
        let path = if given.is_absolute() { Some(given.clone()) } else { cwd.as_ref().map(|c| c.join(&given)) };
        return Some(Running { pid, name: name(&given)?, exe: path.map(|p| fs::canonicalize(&p).unwrap_or(p)), cwd, steam_app: None });
    }
    let name = exe.as_deref().and_then(name).or_else(|| name(Path::new(&first)))?;
    Some(Running { pid, name, exe, ..Default::default() })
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
/// without the prefix only Z: can be told, which Wine sets up as the whole file system.
fn wine_path(win: &str, prefix: Option<&Path>) -> Option<PathBuf> {
    let (drive, rest) = (win[..1].to_ascii_lowercase(), win[3..].replace('\\', "/"));
    let root = match prefix.map(|p| p.join(format!("dosdevices/{drive}:"))).and_then(|link| fs::canonicalize(link).ok()) {
        Some(root) => root,
        None if drive == "z" => PathBuf::from("/"),
        None => return None,
    };
    Some(root.join(rest))
}

/// The drive (its kernel name, as `Info::disks` names it: "nvme0n1") that holds `path`, when that can be told: a
/// folder on one partition of one drive, straight or through one device-mapper layer (encryption). `None` for a
/// network folder, a file system across several drives, or anything else that isn't one drive.
pub fn drive_of(path: &Path) -> Option<String> {
    let dev = mount_source(&fs::read_to_string(sys("/proc/self/mountinfo")).ok()?, path)?;
    // "/dev/mapper/home" and "/dev/disk/by-uuid/..." are links to the kernel's name
    let dev = fs::canonicalize(&dev).unwrap_or(PathBuf::from(dev));
    whole_disk(&sys("/sys/class/block"), dev.strip_prefix("/dev").ok()?.to_str()?, 0)
}

/// The device mounted where `path` is: the mount with the longest mount point that holds it, the later one of two
/// at the same place (it covers the earlier). `None` when that isn't a device (tmpfs, a network share, overlay).
fn mount_source(mountinfo: &str, path: &Path) -> Option<String> {
    // "36 35 98:0 /root /mount/point rw,noatime shared:1 - ext4 /dev/sda2 rw": spaces in names are written \040
    let unescape = |s: &str| s.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\");
    let mounts = mountinfo.lines().filter_map(|l| {
        let (left, right) = l.split_once(" - ")?;
        Some((PathBuf::from(unescape(left.split(' ').nth(4)?)), unescape(right.split(' ').nth(1)?)))
    });
    let (_, source) = mounts.filter(|(at, _)| path.starts_with(at)).max_by_key(|(at, _)| at.as_os_str().len())?;
    source.starts_with("/dev/").then_some(source)
}

/// The whole drive a block device (`name`: "nvme0n1p3", "dm-0", "sda") is part of, from `block` (/sys/class/block).
fn whole_disk(block: &Path, name: &str, depth: u8) -> Option<String> {
    let dir = block.join(name);
    if dir.join("partition").exists() {
        // a partition's folder sits inside its drive's
        return fs::canonicalize(&dir).ok()?.parent()?.file_name()?.to_str().map(String::from);
    }
    let below: Vec<String> = fs::read_dir(dir.join("slaves")).ok()?.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    match below.as_slice() {
        [] => dir.exists().then(|| name.to_string()),
        // shortcut: one layer over one drive (LUKS, a single-drive LVM); RAID and multi-drive volumes name no drive
        [one] if depth < 3 => whole_disk(block, one, depth + 1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // the prefix's drives: C: inside it, D: a second library, Z: everything
        let prefix = d.join("prefix");
        fs::create_dir_all(prefix.join("dosdevices")).unwrap();
        fs::create_dir_all(prefix.join("drive_c")).unwrap();
        fs::create_dir_all(d.join("library")).unwrap();
        std::os::unix::fs::symlink("../drive_c", prefix.join("dosdevices/c:")).unwrap();
        std::os::unix::fs::symlink(d.join("library"), prefix.join("dosdevices/d:")).unwrap();
        std::os::unix::fs::symlink("/", prefix.join("dosdevices/z:")).unwrap();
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
        put(300, &["/usr/bin/editor", "notes.txt"], Some("/usr/bin/editor"), Some("/home/alex"), &[]);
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
            wine(201, "services.exe", Some(real(&prefix.join("drive_c")).join("windows/system32/services.exe")), "/tmp"),
            wine(202, "tactics.exe", Some("/games/Example Tactics/tactics.exe".into()), "/games/Example Tactics"),
            // a drive the prefix doesn't have: only the working folder is left to go by
            wine(203, "setup.exe", None, "/media/disc"),
            wine(204, "arena.exe", Some("/home/alex/Games/Heroic/Example Arena/arena.exe".into()), "/home/alex/Games/Heroic/Example Arena"),
            wine(205, "arena.exe", Some("/games/Example Arena/bin/arena.exe".into()), "/games/Example Arena"),
            // no working folder to take a relative path from: its name is all there is
            Running { pid: 206, name: "launcher.exe".into(), ..Default::default() },
            plain(300, "editor", "/usr/bin/editor"),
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
        let wine: Vec<&Running> = all.iter().filter(|p| p.cwd.is_some()).collect();
        println!("{} programs: {} with a program file, {} started by Steam, {} inside Wine or Proton ({} of them found on this PC)", all.len(), all.iter().filter(|p| p.exe.is_some()).count(), all.iter().filter(|p| p.steam_app.is_some()).count(), wine.len(), wine.iter().filter(|p| p.exe.as_ref().is_some_and(|e| e.exists())).count());
        // from a folder to a whole drive: where one is named, it is one the kernel lists (a folder in memory names none)
        for dir in ["/", "/home", "/tmp"] {
            let drive = drive_of(Path::new(dir));
            println!("{dir} is on: {drive:?}");
            assert!(drive.is_none_or(|d| Path::new("/sys/block").join(d).exists()));
        }
    }

    #[test]
    fn a_games_folder_names_its_drive() {
        let info = "22 1 259:8 / / rw,relatime shared:1 - btrfs /dev/nvme0n1p8 rw,ssd\n\
                    30 22 0:27 / /tmp rw - tmpfs tmpfs rw\n\
                    41 22 259:3 / /home rw - ext4 /dev/nvme0n1p3 rw\n\
                    55 22 259:12 / /run/media/alex/Game\\040Drive rw - ext4 /dev/nvme1n1p1 rw\n\
                    60 22 0:50 / /mnt/share rw - nfs server:/export rw\n\
                    61 22 254:0 / /home/alex/vault rw - ext4 /dev/mapper/vault rw\n\
                    70 22 8:1 / /mnt/old rw - ext4 /dev/sda1 rw\n\
                    71 22 8:17 / /mnt/old rw - ext4 /dev/sdb1 rw\n";
        let of = |p: &str| mount_source(info, Path::new(p));
        assert_eq!(of("/home/alex/.steam/steamapps/common/Example").as_deref(), Some("/dev/nvme0n1p3"));
        assert_eq!(of("/run/media/alex/Game Drive/SteamLibrary/Example").as_deref(), Some("/dev/nvme1n1p1"), "a space in the mount point");
        assert_eq!(of("/usr/games/example").as_deref(), Some("/dev/nvme0n1p8"));
        assert_eq!(of("/home/alex/vault/Example").as_deref(), Some("/dev/mapper/vault"), "the longest mount point wins");
        assert_eq!(of("/mnt/old/Example").as_deref(), Some("/dev/sdb1"), "a later mount covers the one under it");
        assert_eq!((of("/tmp/x"), of("/mnt/share/Example"), mount_source("", Path::new("/x")), of("relative/path")), (None, None, None, None));

        // /sys/class/block as the kernel lays it out: links into each drive's folder, partitions inside it
        let d = std::env::temp_dir().join(format!("cinder-test-{}-gamedrive", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let block = d.join("class/block");
        fs::create_dir_all(&block).unwrap();
        for (disk, parts) in [("nvme0n1", &["nvme0n1p3", "nvme0n1p8"][..]), ("sda", &["sda1"]), ("sdb", &["sdb1"]), ("dm-0", &[]), ("dm-1", &[])] {
            fs::create_dir_all(d.join("devices").join(disk).join("slaves")).unwrap();
            std::os::unix::fs::symlink(d.join("devices").join(disk), block.join(disk)).unwrap();
            for part in parts {
                fs::create_dir_all(d.join("devices").join(disk).join(part)).unwrap();
                fs::write(d.join("devices").join(disk).join(part).join("partition"), "1\n").unwrap();
                std::os::unix::fs::symlink(d.join("devices").join(disk).join(part), block.join(part)).unwrap();
            }
        }
        // dm-0: an encrypted partition of one drive; dm-1: a volume across two
        fs::write(d.join("devices/dm-0/slaves/nvme0n1p3"), "").unwrap();
        fs::write(d.join("devices/dm-1/slaves/sda1"), "").unwrap();
        fs::write(d.join("devices/dm-1/slaves/sdb1"), "").unwrap();
        let disk = |name: &str| whole_disk(&block, name, 0);
        assert_eq!((disk("nvme0n1p8").as_deref(), disk("nvme0n1").as_deref(), disk("sda1").as_deref()), (Some("nvme0n1"), Some("nvme0n1"), Some("sda")));
        assert_eq!(disk("dm-0").as_deref(), Some("nvme0n1"), "through the encryption layer");
        assert_eq!((disk("dm-1"), disk("nvme9n1"), disk("")), (None, None, None), "two drives, or none, name no drive");
        let _ = fs::remove_dir_all(&d);
    }
}
