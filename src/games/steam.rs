//! Steam: its library folders (libraryfolders.vdf, across drives), each one's appmanifest_*.acf files, the app type
//! from the client's app info index (so tools, DLC and other software are left out), and the cover the client cached.

use super::vdf::{self, Val};
use super::{Env, Game, Scan, Source, State, canonical};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The Flatpak client's own folder under the home: it is that client's home (its `--persist=.`).
const FLATPAK: &str = ".var/app/com.valvesoftware.Steam";

/// App types the client's index gives (one per app): only these are games.
const GAME: u32 = 1;
const DEMO: u32 = 8;
const BETA: u32 = 65536;

/// Where a Steam client keeps its files under a Linux home: the client's own links, the plain folder, the Debian
/// package's, Flatpak's (new and old layout) and Snap's.
fn roots(home: &Path) -> Vec<PathBuf> {
    [".steam/steam", ".steam/root", ".local/share/Steam", ".steam/debian-installation", ".var/app/com.valvesoftware.Steam/.local/share/Steam", ".var/app/com.valvesoftware.Steam/data/Steam", "snap/steam/common/.local/share/Steam"].iter().map(|p| home.join(p)).collect()
}

/// Where Windows' client says it is, and where it installs by default.
#[cfg(windows)]
fn windows_roots() -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;
    let said = crate::sys::reg_str(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath").map(PathBuf::from);
    said.into_iter().chain(std::env::var_os("ProgramFiles(x86)").map(|p| PathBuf::from(p).join("Steam"))).collect()
}

#[cfg(not(windows))]
fn windows_roots() -> Vec<PathBuf> {
    Vec::new()
}

pub fn scan(env: &Env) -> Scan {
    let mut candidates = roots(&env.home);
    if env.system {
        candidates.extend(windows_roots());
    }
    scan_roots(&candidates)
}

/// The library folders a libraryfolders.vdf lists. Today's files give each a block with a `path`; files from
/// before mid-2021 map the number straight to the path, among other keys that aren't folders.
fn library_paths(file: &Val) -> Vec<PathBuf> {
    let folders = file.get("libraryfolders").map_or(&[][..], Val::pairs);
    let path = |v: &Val| match v {
        Val::Str(path) => Some(PathBuf::from(path)),
        Val::Block(_) => v.str("path").map(PathBuf::from),
    };
    folders.iter().filter(|(k, _)| k.parse::<u32>().is_ok()).filter_map(|(_, v)| path(v)).collect()
}

/// A library folder as the client under `root` wrote it, where it really is: Flatpak's client sees its own folder
/// as the home, so a folder it lists under the home is inside that folder.
fn outside_sandbox(root: &Path, listed: PathBuf) -> PathBuf {
    // the client's folder is three names under the home: .var/app/com.valvesoftware.Steam
    let Some((app, home)) = root.ancestors().find(|a| a.ends_with(FLATPAK)).and_then(|app| Some((app, app.ancestors().nth(3)?))) else { return listed };
    match listed.strip_prefix(home) {
        Ok(rest) if !rest.starts_with(FLATPAK) && app.join(rest).join("steamapps").is_dir() => app.join(rest),
        _ => listed,
    }
}

/// The shard of the app info index an app is in: the low byte of MurmurHash3's finalizer over its id.
fn shard(app: u32) -> u8 {
    let mut h = app;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h as u8
}

/// The app type of every app in one shard of the client's app info (appcache/appinfo/appinfo_XX.vdf, the client's
/// format 42). Only the index is read, and only if the file's own sizes add up and the walk ends where the index
/// does; anything else is "not known", never a guess.
fn index(b: &[u8], number: u8) -> Option<HashMap<u32, u32>> {
    let at32 = |o: usize| Some(u32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?));
    let (apps, index, strings, data) = (at32(16)?, at32(20)? as usize, at32(28)? as usize, at32(32)? as usize);
    if at32(0)? != 0x0756_442A || at32(8)? != number as u32 || 44usize.checked_add(index)?.checked_add(strings)?.checked_add(data)? != b.len() {
        return None;
    }
    let end = 44 + index;
    let (mut at, mut out) = (44usize, HashMap::new());
    for _ in 0..apps {
        // an entry: the id, 49 bytes of bookkeeping, the type at 53, the parent, a flag, then a counted list of
        // ids, three release states, a flag and a NUL-terminated list of countries
        let (app, kind, extra) = (at32(at)?, at32(at.checked_add(53)?)?, at32(at.checked_add(62)?)? as usize);
        let text = at.checked_add(66)?.checked_add(extra.checked_mul(4)?)?.checked_add(13)?;
        at = text + b.get(text..end)?.iter().position(|c| *c == 0)? + 1;
        out.insert(app, kind);
    }
    (at == end).then_some(out)
}

/// The app types read so far, a shard at a time.
#[derive(Default)]
struct Types(HashMap<(PathBuf, u8), Option<HashMap<u32, u32>>>);

impl Types {
    fn of(&mut self, root: &Path, app: u32) -> Option<u32> {
        let n = shard(app);
        let read = || {
            let file = root.join("appcache").join("appinfo").join(format!("appinfo_{n:02x}.vdf"));
            // a shard is tens of KB; anything far larger is not the client's
            index(&super::read_small(&file, 16 << 20)?, n)
        };
        self.0.entry((root.to_path_buf(), n)).or_insert_with(read).as_ref()?.get(&app).copied()
    }
}

/// Without the client's own word on the type: Proton and the Steam Linux Runtimes carry a toolmanifest.vdf, and the
/// redistributables go by their id and name.
fn tool(app: u32, name: &str, dir: &Path) -> bool {
    dir.join("toolmanifest.vdf").is_file() || app == 228980 || ["Proton ", "Steam Linux Runtime", "Steamworks Common Redistributables"].iter().any(|p| name.starts_with(p))
}

/// The cover the client cached for an app: the upright one, else the wide header. Today's clients keep them in
/// appcache/librarycache/<app>/, some inside folders named by a hash (the newest wins); older ones kept them flat.
pub fn cover(root: &Path, app: u32) -> Option<PathBuf> {
    let cache = root.join("appcache").join("librarycache");
    let list = |dir: &Path| std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>()).unwrap_or_default();
    let (top, nested): (Vec<PathBuf>, Vec<PathBuf>) = list(&cache.join(app.to_string())).into_iter().partition(|p| !p.is_dir());
    let nested: Vec<PathBuf> = nested.iter().flat_map(|dir| list(dir)).collect();
    let newest = |name: &str| nested.iter().filter(|p| p.file_name().is_some_and(|n| n == name)).max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
    for name in ["library_600x900.jpg", "library_capsule.jpg", "library_header.jpg", "header.jpg"] {
        if let Some(found) = top.iter().find(|p| p.file_name().is_some_and(|n| n == name)).or_else(|| newest(name)) {
            return Some(found.clone());
        }
    }
    ["library_600x900.jpg", "header.jpg"].iter().map(|name| cache.join(format!("{app}_{name}"))).find(|p| p.is_file())
}

/// The game an appmanifest describes, if it is one and it is installed.
fn game(file: &Val, app: u32, library: &Path, roots: &[PathBuf], types: &mut Types) -> Option<Game> {
    let state = file.get("AppState")?;
    let (name, folder) = (state.str("name")?.trim(), state.str("installdir")?);
    // bit 2 is "fully installed": a game still downloading can't run yet
    let installed = state.str("StateFlags")?.parse::<u32>().ok()? & 4 != 0;
    // one folder name, not a path out of the library
    let plain = Path::new(folder).components().count() == 1 && Path::new(folder).file_name().is_some();
    let dir = library.join("steamapps").join("common").join(folder);
    if !installed || name.is_empty() || !plain || !dir.is_dir() {
        return None;
    }
    let is_game = match roots.iter().find_map(|root| types.of(root, app)) {
        Some(kind) => matches!(kind, GAME | DEMO | BETA),
        None => !tool(app, name, &dir),
    };
    is_game.then(|| Game { id: format!("steam:{app}"), name: name.into(), source: Source::Steam, dir, steam_app: Some(app), art: roots.iter().find_map(|root| cover(root, app)), ..Default::default() })
}

/// The games of every Steam client found among `candidates`.
pub fn scan_roots(candidates: &[PathBuf]) -> Scan {
    let lists = |root: &Path| [root.join("steamapps").join("libraryfolders.vdf"), root.join("config").join("libraryfolders.vdf")];
    let mut roots: Vec<PathBuf> = Vec::new();
    for c in candidates.iter().filter(|c| lists(c).iter().any(|f| f.is_file())).map(|c| canonical(c)) {
        // ~/.steam/steam is a link to the same client
        if !roots.contains(&c) {
            roots.push(c);
        }
    }
    // every place a client could be is watched, so one installed later is seen
    let mut scan = Scan { watch: candidates.iter().flat_map(|c| lists(c)).collect(), ..Default::default() };
    if roots.is_empty() {
        return scan;
    }
    let mut problems = Vec::new();
    scan.state = State::Found;
    let mut libraries: Vec<PathBuf> = Vec::new();
    for root in &roots {
        let mut listed = vec![root.clone()];
        for file in lists(root).into_iter().filter(|f| f.is_file()).take(1) {
            match vdf::read(&file) {
                Ok(v) => listed.extend(library_paths(&v).into_iter().map(|p| outside_sandbox(root, p))),
                Err(e) => problems.push(format!("{} couldn't be read ({e})", file.display())),
            }
        }
        for library in listed {
            if !library.join("steamapps").is_dir() {
                // a library on a drive that isn't plugged in is simply not there now: watched, so it shows when it is
                scan.watch.push(library.join("steamapps"));
                continue;
            }
            let library = canonical(&library);
            if !libraries.contains(&library) {
                libraries.push(library);
            }
        }
    }
    let mut types = Types::default();
    for library in &libraries {
        let apps = library.join("steamapps");
        scan.watch.push(apps.clone());
        let files = match std::fs::read_dir(&apps) {
            Ok(files) => files,
            Err(e) => {
                problems.push(format!("{} couldn't be listed ({e})", apps.display()));
                continue;
            }
        };
        for file in files.flatten().map(|e| e.path()) {
            let id = |name: &str| name.strip_prefix("appmanifest_")?.strip_suffix(".acf")?.parse::<u32>().ok();
            let Some(app) = file.file_name().and_then(|n| n.to_str()).and_then(id) else { continue };
            match vdf::read(&file) {
                Ok(v) => scan.games.extend(game(&v, app, library, &roots, &mut types)),
                Err(e) => problems.push(format!("{} couldn't be read ({e})", file.display())),
            }
        }
    }
    if let Some(first) = problems.first() {
        let more = if problems.len() > 1 { format!(", and {} more like it", problems.len() - 1) } else { String::new() };
        scan.state = State::Failed(format!("{first}{more}"));
    }
    scan
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};
    use std::fs;

    /// One shard of the app info index holding these apps' types, in the client's layout.
    pub fn shard_file(number: u8, apps: &[(u32, u32)]) -> Vec<u8> {
        let mut index = Vec::new();
        for (n, (app, kind)) in apps.iter().enumerate() {
            index.extend(app.to_le_bytes());
            index.extend([0u8; 49]); // offsets, sizes, change number, date, token, prerelease, hash
            index.extend(kind.to_le_bytes());
            index.extend([0u8; 5]); // parent, flag
            // every other entry lists two more ids and a country, so the entries differ in length
            let (extra, countries): (&[u32], &[u8]) = if n % 2 == 1 { (&[7, 8], b"XX YY") } else { (&[], b"") };
            index.extend((extra.len() as u32).to_le_bytes());
            index.extend(extra.iter().flat_map(|e| e.to_le_bytes()));
            index.extend([0u8; 13]);
            index.extend(countries);
            index.push(0);
        }
        let (strings, data) = (b"appinfo\0common\0".to_vec(), vec![0u8; 24]);
        let header = [0x0756_442A, 1, number as u32, 256, apps.len() as u32, index.len() as u32, 2, strings.len() as u32, data.len() as u32, 0, 0];
        header.iter().flat_map(|v: &u32| v.to_le_bytes()).chain(index).chain(strings).chain(data).collect()
    }

    pub fn manifest(app: u32, name: &str, folder: &str, flags: u32) -> String {
        format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{app}\"\n\t\"Universe\"\t\t\"1\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"{flags}\"\n\t\"installdir\"\t\t\"{folder}\"\n\t\"LastOwner\"\t\t\"76561190000000000\"\n\t\"UserConfig\"\n\t{{\n\t\t\"language\"\t\t\"english\"\n\t}}\n}}\n")
    }

    /// A library folder with one installed app in it.
    pub fn install(library: &Path, app: u32, name: &str, folder: &str) {
        put(&library.join(format!("steamapps/appmanifest_{app}.acf")), manifest(app, name, folder, 4));
        put(&library.join("steamapps/common").join(folder).join("game.bin"), "");
    }

    /// A VDF string for a path: backslashes doubled, as the client writes Windows paths.
    pub fn quoted(p: &Path) -> String {
        p.to_string_lossy().replace('\\', "\\\\")
    }

    fn names(scan: &Scan) -> Vec<&str> {
        let mut names: Vec<&str> = scan.games.iter().map(|g| g.name.as_str()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_index_gives_app_types() {
        assert_eq!((shard(1493710), shard(228980), shard(1628350)), (0x7a, 0x97, 0xb8), "checked against a real client's file names");
        let apps = [(1234560, GAME), (1234561, 32), (1493710, 4), (1234570, DEMO), (7, 0)];
        let file = shard_file(0x21, &apps);
        assert_eq!(index(&file, 0x21), Some(apps.into_iter().collect()));
        assert_eq!(index(&shard_file(3, &[]), 3), Some(HashMap::new()));
        // anything that doesn't add up is not known: another shard's file, a cut or padded file, a wrong magic,
        // a count that runs past the index, sizes that overflow
        assert_eq!(index(&file, 0x22), None);
        assert_eq!((index(&file[..file.len() - 1], 0x21), index(&[file.clone(), vec![0]].concat(), 0x21), index(&file[..40], 0x21), index(&[], 0x21)), (None, None, None, None));
        let with = |at: usize, v: u32| {
            let mut f = file.clone();
            f[at..at + 4].copy_from_slice(&v.to_le_bytes());
            index(&f, 0x21)
        };
        assert_eq!((with(0, 0x0756_4429), with(16, 6), with(16, 4), with(16, u32::MAX), with(20, u32::MAX), with(44 + 62, u32::MAX)), (None, None, None, None, None, None));
    }

    #[test]
    fn library_folders_in_both_formats() {
        let new = vdf::parse("\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/alex/.local/share/Steam\"\n\t\t\"apps\"\n\t\t{\n\t\t\t\"1234560\"\t\t\"15000000000\"\n\t\t}\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n\t\"2\"\n\t{\n\t\t\"label\"\t\t\"no path\"\n\t}\n}\n");
        assert_eq!(library_paths(&new), [PathBuf::from("/home/alex/.local/share/Steam"), PathBuf::from("D:\\SteamLibrary")]);
        let old = vdf::parse("\"LibraryFolders\"\n{\n\t\"TimeNextStatsReport\"\t\t\"1700000000\"\n\t\"ContentStatsID\"\t\t\"-1111111111111111111\"\n\t\"1\"\t\t\"D:\\\\SteamLibrary\"\n\t\"2\"\t\t\"/mnt/games/SteamLibrary\"\n}\n");
        assert_eq!(library_paths(&old), [PathBuf::from("D:\\SteamLibrary"), PathBuf::from("/mnt/games/SteamLibrary")]);
        assert!(library_paths(&vdf::parse("\"something else\" { \"1\" \"/x\" }")).is_empty() && library_paths(&vdf::parse("")).is_empty());
    }

    #[test]
    fn games_are_found_across_libraries_and_tools_are_left_out() {
        let tmp = scratch("steam");
        let home = tmp.join("home/alex");
        let (root, second) = (home.join(".local/share/Steam"), tmp.join("mnt/games/SteamLibrary"));
        let absent = scan(&Env::fake(&home));
        assert_eq!(absent.state, State::NotInstalled, "no client, no games");
        assert!(absent.watch.contains(&root.join("steamapps").join("libraryfolders.vdf")), "watched, so a client installed later is seen");
        put(&root.join("steamapps/libraryfolders.vdf"), format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"2\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", quoted(&root), quoted(&second), quoted(&tmp.join("unplugged/SteamLibrary"))));
        install(&root, 1234560, "Example Game", "Example Game");
        install(&second, 1234570, "Example Quest™", "ExampleQuest");
        install(&second, 1234580, "Example Demo", "Example Demo");
        // not games: a tool, DLC and other software by the client's own index; a download in progress; a manifest
        // whose folder is gone, one that points out of the library, one that isn't a manifest
        install(&root, 1493710, "Proton Experimental", "Proton - Experimental");
        install(&second, 1234561, "Example Game: Soundtrack", "Example Soundtrack");
        install(&second, 1234590, "Example Wallpaper Tool", "Example Wallpaper Tool");
        put(&second.join("steamapps/appmanifest_1234600.acf"), manifest(1234600, "Example Download", "Example Download", 1026));
        fs::create_dir_all(second.join("steamapps/common/Example Download")).unwrap();
        put(&second.join("steamapps/appmanifest_1234610.acf"), manifest(1234610, "Example Gone", "Example Gone", 4));
        put(&second.join("steamapps/appmanifest_1234620.acf"), manifest(1234620, "Example Escape", "../../..", 4));
        put(&second.join("steamapps/appmanifest_1234630.acf"), "not a manifest {{{");
        put(&second.join("steamapps/appmanifest_notanumber.acf"), manifest(1, "Example Odd", "Example Game", 4));
        fs::create_dir_all(second.join("steamapps/common/Steam Controller Configs")).unwrap();
        let mut by_shard: HashMap<u8, Vec<(u32, u32)>> = HashMap::new();
        for (app, kind) in [(1234560, GAME), (1234570, GAME), (1234580, DEMO), (1493710, 4), (1234561, 8192), (1234590, 2), (1234600, GAME), (1234610, GAME)] {
            by_shard.entry(shard(app)).or_default().push((app, kind));
        }
        for (n, apps) in &by_shard {
            put(&root.join(format!("appcache/appinfo/appinfo_{n:02x}.vdf")), shard_file(*n, apps));
        }
        // covers: an upright one at the top, one in a hash-named folder, only a header
        put(&root.join("appcache/librarycache/1234560/library_600x900.jpg"), "");
        put(&root.join("appcache/librarycache/1234560/header.jpg"), "");
        put(&root.join("appcache/librarycache/1234570/1111111111111111111111111111111111111111/library_capsule.jpg"), "");
        put(&root.join("appcache/librarycache/1234570/2222222222222222222222222222222222222222/library_header.jpg"), "");
        put(&root.join("appcache/librarycache/1234570/library_hero.jpg"), "");
        // the client's own link to itself is the same client, not a second one
        #[cfg(unix)]
        {
            fs::create_dir_all(home.join(".steam")).unwrap();
            std::os::unix::fs::symlink(&root, home.join(".steam/steam")).unwrap();
        }
        let found = scan(&Env::fake(&home));
        assert_eq!(found.state, State::Found);
        assert_eq!(names(&found), ["Example Demo", "Example Game", "Example Quest™"]);
        let by = |name: &str| found.games.iter().find(|g| g.name == name).unwrap();
        let quest = by("Example Quest™");
        assert_eq!((quest.id.as_str(), quest.source, quest.steam_app, quest.exe.as_ref()), ("steam:1234570", Source::Steam, Some(1234570), None));
        assert_eq!(quest.dir, second.join("steamapps").join("common").join("ExampleQuest"), "on the second drive");
        assert_eq!(by("Example Game").art, Some(root.join("appcache/librarycache/1234560/library_600x900.jpg")));
        assert_eq!(quest.art, Some(root.join("appcache/librarycache/1234570/1111111111111111111111111111111111111111/library_capsule.jpg")));
        assert_eq!(by("Example Demo").art, None, "no cover is not a problem");
        // watched: the client's list, each library, and the listed library that isn't there now (a drive not plugged in)
        for watched in [root.join("steamapps").join("libraryfolders.vdf"), root.join("steamapps"), second.join("steamapps"), tmp.join("unplugged/SteamLibrary").join("steamapps")] {
            assert!(found.watch.contains(&watched), "{watched:?} in {:?}", found.watch);
        }

        // without the client's index: the tool is still left out (its toolmanifest.vdf, then its name), but other
        // software can't be told from a game any more
        fs::remove_dir_all(root.join("appcache/appinfo")).unwrap();
        put(&root.join("steamapps/common/Proton - Experimental/toolmanifest.vdf"), "\"manifest\"\n{\n  \"commandline\" \"/proton %verb%\"\n}\n");
        install(&root, 228980, "Steamworks Common Redistributables", "Steamworks Shared");
        install(&root, 1628350, "Steam Linux Runtime 3.0 (sniper)", "SteamLinuxRuntime_sniper");
        assert_eq!(names(&scan(&Env::fake(&home))), ["Example Demo", "Example Game", "Example Game: Soundtrack", "Example Quest™", "Example Wallpaper Tool"]);
        // an index that doesn't add up is the same as none
        put(&root.join(format!("appcache/appinfo/appinfo_{:02x}.vdf", shard(1234590))), b"\x2a\x44\x56\x07 cut short");
        assert!(names(&scan(&Env::fake(&home))).contains(&"Example Wallpaper Tool"));
        // nor is one far too large to be the client's: it isn't even read
        fs::File::create(root.join(format!("appcache/appinfo/appinfo_{:02x}.vdf", shard(1234590)))).unwrap().set_len((16 << 20) + 1).unwrap();
        let before = crate::games::tests::bytes_read();
        assert!(names(&scan(&Env::fake(&home))).contains(&"Example Wallpaper Tool"));
        assert!(crate::games::tests::bytes_read() - before < 16 << 20);

        // a list that can't be read is said, and the client's own folder is still scanned
        fs::File::create(root.join("steamapps/libraryfolders.vdf")).unwrap().set_len(5 << 20).unwrap();
        let failed = scan(&Env::fake(&home));
        assert!(matches!(&failed.state, State::Failed(why) if why.contains("libraryfolders.vdf couldn't be read (it is 5 MB")), "{:?}", failed.state);
        assert!(names(&failed).contains(&"Example Game") && !names(&failed).contains(&"Example Demo"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn older_and_packaged_clients() {
        let tmp = scratch("steam-old");
        let home = tmp.join("home/alex");
        // the list only in config/, in the old format, and covers under the old flat names
        let root = home.join(".steam/debian-installation");
        let extra = tmp.join("mnt/old/SteamLibrary");
        put(&root.join("config/libraryfolders.vdf"), format!("\"LibraryFolders\"\n{{\n\t\"TimeNextStatsReport\"\t\t\"1700000000\"\n\t\"1\"\t\t\"{}\"\n}}\n", quoted(&extra)));
        install(&root, 1234560, "Example Game", "Example Game");
        install(&extra, 1234570, "Example Quest", "Example Quest");
        put(&root.join("appcache/librarycache/1234570_header.jpg"), "");
        let found = scan(&Env::fake(&home));
        assert_eq!((names(&found), &found.state), (vec!["Example Game", "Example Quest"], &State::Found));
        assert_eq!(found.games.iter().find(|g| g.steam_app == Some(1234570)).unwrap().art, Some(root.join("appcache/librarycache/1234570_header.jpg")));

        // Flatpak: the client's home is its own folder, so the folders it lists under "the home" are inside it
        let other = tmp.join("home/blake");
        let app = other.join(FLATPAK);
        let (root, extra) = (app.join(".local/share/Steam"), app.join("Games/Library"));
        put(&root.join("steamapps/libraryfolders.vdf"), format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", quoted(&other.join(".local/share/Steam")), quoted(&other.join("Games/Library"))));
        install(&root, 1234560, "Example Game", "Example Game");
        install(&extra, 1234570, "Example Quest", "Example Quest");
        let found = scan(&Env::fake(&other));
        assert_eq!(names(&found), ["Example Game", "Example Quest"]);
        assert!(found.games.iter().all(|g| g.dir.starts_with(&app)), "{:?}", found.games.iter().map(|g| &g.dir).collect::<Vec<_>>());
        // a native client beside it is a second client with its own games, each listed once
        install(&other.join(".local/share/Steam"), 1234580, "Example Rogue", "Example Rogue");
        put(&other.join(".local/share/Steam/steamapps/libraryfolders.vdf"), "\"libraryfolders\"\n{\n}\n");
        assert_eq!(names(&scan(&Env::fake(&other))), ["Example Game", "Example Quest", "Example Rogue"]);
        let _ = fs::remove_dir_all(&tmp);
    }
}
