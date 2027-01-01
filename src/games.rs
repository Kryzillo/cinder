//! The game library: the games installed on this PC, from Steam, Epic, GOG, the Xbox app, Roblox, the
//! Battlestate Games and the Minecraft launcher (Steam, Heroic, Legendary, Sober and Minecraft on Linux), plus the ones the user adds. `settings::games_path` holds only what a rescan can't rebuild
//! (added games, renames, hidden ones, programs tied to a game). Scanned on a worker thread, never by the window or
//! the sampler: both only ever take the lock for arithmetic on what the worker left.
//!
//! One launcher is one file under games/ with a `scan(&Env) -> Scan`, and one line in `launchers()`.
//! The types and the `get` / `by_steam` / `by_path` signatures are the contract with the session
//! detector (sessions.rs), which matches running programs against them. A game the user hid is ignored: the two
//! lookups leave it out, so the detector opens no session for it.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

pub mod art;
mod bsg;
pub mod covers;
mod epic;
mod gog;
mod heroic;
pub mod minecraft;
#[cfg(windows)]
mod reg;
pub mod roblox;
pub mod start;
mod steam;
mod vdf;
mod xbox;

/// Where a library entry comes from: the store it was bought in, whichever launcher installed it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Steam,
    Epic,
    Gog,
    Xbox,
    Roblox,
    Battlestate,
    Minecraft,
    /// Added by the user.
    #[default]
    Manual,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Steam => "Steam",
            Source::Epic => "Epic Games",
            Source::Gog => "GOG",
            Source::Xbox => "Xbox app",
            Source::Roblox => "Roblox",
            Source::Battlestate => "Battlestate Games",
            Source::Minecraft => "Minecraft Launcher",
            Source::Manual => "Added by you",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Game {
    /// Stable across rescans: what sessions and the overlay file name the game by.
    pub id: String,
    pub name: String,
    pub source: Source,
    /// The install folder.
    pub dir: PathBuf,
    /// The program the launcher starts, where the launcher says which.
    pub exe: Option<PathBuf>,
    pub steam_app: Option<u32>,
    /// How its launcher is asked to start it, where that isn't told by the fields above (`starts`).
    pub start: Option<start::Start>,
    /// A cover image on this PC (Steam's library cache, an Xbox game's logo, an Epic game's from its launcher), if there
    /// is one, or the file in Cinder's own folder an Epic game's cover is downloaded to (covers.rs), there yet or not.
    pub art: Option<PathBuf>,
    pub hidden: bool,
    pub manual: bool,
    /// The other launchers that name this same install folder.
    pub also: Vec<Source>,
    /// Every folder this entry answers for, as `key`s: its folder as the launcher wrote it and with links resolved,
    /// and the programs the user tied to it. Filled by the scan; `by_path` reads `dir` for an entry without any.
    pub paths: Vec<String>,
    /// The drive the folder is on, as the user knows it: "D:" on Windows, where it is mounted on Linux. Empty when
    /// that can't be told.
    pub drive: String,
    /// What the user tied to it, as it was added: a program's folder, or the program itself.
    pub tied: Vec<PathBuf>,
}

impl Game {
    /// "Steam", or "Steam + Epic Games" for an install two launchers name.
    pub fn launchers(&self) -> String {
        std::iter::once(self.source).chain(self.also.iter().copied()).map(Source::label).collect::<Vec<_>>().join(" + ")
    }
}

/// Where the launchers' files are looked for: the real folders, or a made-up tree in tests.
pub struct Env {
    pub home: PathBuf,
    /// ~/.config, or wherever the desktop keeps settings.
    pub config: PathBuf,
    /// Windows' %ProgramData%.
    pub program_data: PathBuf,
    /// Windows' %LOCALAPPDATA%: the rebuilt Epic Games launcher keeps its files there.
    pub local_data: PathBuf,
    /// Cinder's own folder for the covers it downloads (covers.rs).
    pub covers: PathBuf,
    /// Whether what has no folder to point elsewhere is read too: Windows' registry and its list of drives.
    pub system: bool,
}

impl Env {
    fn real() -> Self {
        // tests never read the real PC: settings::home() is their own, and the registry is left alone
        let real = !cfg!(test);
        let home = crate::settings::home();
        let config = dirs::config_dir().filter(|_| real).unwrap_or_else(|| home.join(".config"));
        let program_data = std::env::var_os("ProgramData").filter(|_| real).map_or_else(|| home.join("ProgramData"), PathBuf::from);
        let local_data = std::env::var_os("LOCALAPPDATA").filter(|_| real).map_or_else(|| home.join("AppData").join("Local"), PathBuf::from);
        Env { home, config, program_data, local_data, covers: covers::dir(), system: real }
    }

    /// A made-up PC under `home`.
    #[cfg(test)]
    pub fn fake(home: &Path) -> Self {
        Env { home: home.into(), config: home.join(".config"), program_data: home.join("ProgramData"), local_data: home.join("AppData").join("Local"), covers: home.join("covers"), system: false }
    }
}

/// How a launcher's scan went.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    /// None of its files are on this PC.
    #[default]
    NotInstalled,
    Found,
    /// Some of its files couldn't be read, and why. What could be read is still listed.
    Failed(String),
}

/// What one launcher's scan found.
#[derive(Default)]
pub struct Scan {
    pub games: Vec<Game>,
    pub state: State,
    /// The files and folders whose date changes when a game is installed or removed.
    pub watch: Vec<PathBuf>,
    /// The covers its games have that aren't on this PC: where each is, and the file a game's `art` already names.
    pub covers: Vec<covers::Want>,
}

pub struct Launcher {
    pub name: &'static str,
    pub scan: fn(&Env) -> Scan,
}

/// The launchers read on this system. Their order decides which one an install folder two of them name is filed
/// under.
pub fn launchers() -> &'static [Launcher] {
    if cfg!(windows) {
        &[Launcher { name: "Steam", scan: steam::scan }, Launcher { name: "Epic Games", scan: epic::scan }, Launcher { name: "GOG Galaxy", scan: gog::scan }, Launcher { name: "Xbox app", scan: xbox::scan }, Launcher { name: "Roblox", scan: roblox::scan }, Launcher { name: "Battlestate Games", scan: bsg::scan }, Launcher { name: "Minecraft Launcher", scan: minecraft::scan }]
    } else if cfg!(target_os = "linux") {
        &[Launcher { name: "Steam", scan: steam::scan }, Launcher { name: "Heroic", scan: heroic::scan }, Launcher { name: "Legendary", scan: heroic::scan_legendary }, Launcher { name: "Sober (Roblox)", scan: roblox::scan_sober }, Launcher { name: "Minecraft Launcher", scan: minecraft::scan_linux }]
    } else {
        &[]
    }
}

/// The launchers Cinder doesn't read on this system: their install records are in formats it can't open (databases,
/// encrypted files) or couldn't be checked. Their games can be added by hand.
pub fn not_read() -> &'static str {
    if cfg!(windows) { "Heroic, Legendary, the EA app, Ubisoft Connect, Battle.net, Rockstar Games, Riot, Amazon Games and itch" } else { "Lutris, Bottles, itch, and Amazon games or games added by hand in Heroic" }
}

/// One launcher's line on the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub name: &'static str,
    pub state: State,
    pub found: usize,
}

// ---------------------------------------------------------------- paths

/// A path as text to compare and prefix-match: separators single and of one kind, none at the end, and on Windows
/// lower case with the long-path prefix gone (`\\?\C:\x` is `C:\x`, `\\?\UNC\server\share` is `\\server\share`).
/// On Linux a path as a Proton game sees it, `Z:\mnt\games\x`, is `/mnt/games/x`. Text only: links and Windows
/// short names are resolved by `canonical`, off the window's thread.
pub fn key(path: &str, windows: bool) -> String {
    if windows {
        let p = path.replace('/', "\\");
        let (unc, rest) = match p.get(..8).filter(|s| s.eq_ignore_ascii_case(r"\\?\UNC\")) {
            Some(_) => (true, &p[8..]),
            None => {
                let rest = p.strip_prefix(r"\\?\").or_else(|| p.strip_prefix(r"\??\")).unwrap_or(&p);
                (rest.starts_with(r"\\"), rest)
            }
        };
        let parts: Vec<&str> = rest.split('\\').filter(|s| !s.is_empty() && *s != ".").collect();
        format!("{}{}", if unc { r"\\" } else { "" }, parts.join("\\")).to_lowercase()
    } else {
        // Wine shows the whole Linux file system as drive Z:
        let b = path.as_bytes();
        let wine = b.len() > 2 && b[0].eq_ignore_ascii_case(&b'z') && b[1] == b':' && matches!(b[2], b'\\' | b'/');
        let p = if wine { path[2..].replace('\\', "/") } else { path.to_string() };
        let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
        format!("/{}", parts.join("/"))
    }
}

/// `key` for this system.
pub fn key_of(path: &Path) -> String {
    key(&path.to_string_lossy(), cfg!(windows))
}

/// Whether the folder `dir` is `path` or holds it, both as `key`s. Whole names only: `/games/Example` doesn't hold
/// `/games/Example 2/x`. The root holds nothing: an entry can't be "everything".
fn holds(dir: &str, path: &str, windows: bool) -> bool {
    let sep = if windows { '\\' } else { '/' };
    dir.len() > 1 && path.strip_prefix(dir).is_some_and(|rest| rest.is_empty() || rest.starts_with(sep))
}

/// A path with its links (and on Windows its short names and junctions) resolved, when it exists; as given when it
/// doesn't. Reads the disk: never under a lock the window takes.
pub fn canonical(path: &Path) -> PathBuf {
    let Ok(real) = std::fs::canonicalize(path) else { return path.to_path_buf() };
    // Windows answers in the long-path form, which other programs and people don't use
    match real.to_str() {
        Some(s) if s.starts_with(r"\\?\UNC\") => PathBuf::from(format!(r"\\{}", &s[8..])),
        Some(s) if s.starts_with(r"\\?\") => PathBuf::from(&s[4..]),
        _ => real,
    }
}

/// The keys an install folder answers for: as the launcher wrote it, resolved, and as Steam's or Minecraft's
/// Flatpak sees it (its home is ~/.var/app/com.valvesoftware.Steam, so a program in it reports paths without that part).
fn keys(written: &Path, resolved: &Path) -> Vec<String> {
    let own = [key_of(resolved), key_of(written)];
    // (as written too: the app's folder can be a link to another drive)
    let inside = |k: &String| ["/.var/app/com.valvesoftware.Steam/", "/.var/app/com.mojang.Minecraft/"].iter().find_map(|app| k.split_once(app)).map(|(home, rest)| format!("{home}/{rest}"));
    let sandbox: Vec<String> = own.iter().filter_map(inside).collect();
    let mut out = Vec::new();
    for k in own.into_iter().chain(sandbox) {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// A name to tell the same game on two launchers by: lower case, no trademark signs, punctuation as single spaces.
pub fn name_key(name: &str) -> String {
    let plain: String = name.to_lowercase().chars().filter(|c| !matches!(c, '™' | '®' | '©')).map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The mount points of /proc/self/mounts, as keys.
fn mount_points(mounts: &str) -> Vec<String> {
    let unescape = |s: &str| s.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\");
    mounts.lines().filter_map(|l| l.split(' ').nth(1)).filter(|p| p.starts_with('/')).map(|p| key(&unescape(p), false)).collect()
}

/// The drive a folder is on, as the user knows it: the drive letter on Windows, the mount point on Linux.
fn drive(dir_key: &str, mounts: &[String], windows: bool) -> String {
    if windows {
        return if dir_key.as_bytes().get(1) == Some(&b':') { dir_key[..2].to_uppercase() } else if dir_key.starts_with(r"\\") { "Network".into() } else { String::new() };
    }
    mounts.iter().filter(|m| m.as_str() == "/" || holds(m, dir_key, false)).max_by_key(|m| m.len()).cloned().unwrap_or_default()
}

/// Folders that hold more than one program: one of these is never a game's own folder.
fn shared(dir: &str, home: &str, windows: bool) -> bool {
    let under_home = |names: &[&str]| dir.strip_prefix(home).and_then(|rest| rest.strip_prefix(if windows { '\\' } else { '/' })).is_some_and(|rest| names.contains(&rest));
    if windows {
        let rest = if dir.as_bytes().get(1) == Some(&b':') { &dir[2..] } else { dir };
        rest.is_empty()
            || holds(dir, home, true)
            || holds(r"\windows", rest, true)
            || [r"\program files", r"\program files (x86)", r"\programdata", r"\users", r"\games"].contains(&rest)
            || under_home(&["desktop", "documents", "downloads", "appdata", r"appdata\local", r"appdata\roaming", r"appdata\local\programs", "games", r"onedrive\desktop", r"onedrive\documents"])
    } else {
        const SYSTEM: [&str; 27] = ["/usr", "/bin", "/sbin", "/lib", "/lib64", "/etc", "/var", "/opt", "/tmp", "/proc", "/sys", "/dev", "/run", "/mnt", "/media", "/home", "/usr/bin", "/usr/sbin", "/usr/lib", "/usr/lib64", "/usr/local", "/usr/local/bin", "/usr/share", "/usr/games", "/var/lib", "/run/media", "/srv"];
        dir.len() <= 1 || holds(dir, home, false) || SYSTEM.contains(&dir) || under_home(&[".local", ".local/bin", ".local/share", ".config", ".cache", ".var", ".var/app", "Desktop", "Documents", "Downloads", "Games", "Applications", "AppImages", "bin"])
    }
}

// ---------------------------------------------------------------- what a rescan can't rebuild

const VERSION: u32 = 1;
/// Far more than anyone adds by hand; a file with more was not written by Cinder.
const MAX_MANUAL: usize = 1000;
const MAX_FILE: u64 = 4 << 20;
const MAX_NAME: usize = 100;

/// A game added by hand.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Manual {
    id: String,
    name: String,
    /// Its folder, links resolved.
    dir: PathBuf,
    /// The folder as it was typed, when that differs.
    typed: Option<PathBuf>,
    exe: Option<PathBuf>,
    /// The program sits in a folder it shares with others (/usr/bin), or is an AppImage: only the program itself is
    /// the game.
    only_exe: bool,
}

/// A program the user said belongs to a game the library already has.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Link {
    /// The program's folder, or the program itself when it shares its folder with others.
    path: PathBuf,
    id: String,
}

/// games.json.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Overlay {
    version: u32,
    manual: Vec<Manual>,
    /// Names the user gave, by game id.
    names: BTreeMap<String, String>,
    hidden: BTreeSet<String>,
    links: Vec<Link>,
}

fn clamp(name: &str) -> String {
    name.trim().chars().take(MAX_NAME).collect()
}

fn parse(bytes: &[u8]) -> Result<Overlay, String> {
    let mut o: Overlay = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if o.version > VERSION {
        return Err(format!("it was written by a newer Cinder (format {})", o.version));
    }
    // nothing a hand-edited file holds may upset the page or the matching
    o.manual.retain(|m| !m.id.is_empty() && m.dir.is_absolute() && !clamp(&m.name).is_empty());
    o.manual.truncate(MAX_MANUAL);
    o.links.retain(|l| !l.id.is_empty() && l.path.is_absolute());
    // the Minecraft launcher was a game of the Xbox app's until Beta 0.21.4: what was tied to it is the game's
    for l in o.links.iter_mut().filter(|l| l.id == "xbox:microsoft.4297127d64ec6") {
        l.id = "minecraft:java".into();
    }
    o.links.truncate(MAX_MANUAL);
    for name in o.manual.iter_mut().map(|m| &mut m.name).chain(o.names.values_mut()) {
        *name = clamp(name);
    }
    o.names.retain(|_, name| !name.is_empty());
    Ok(o)
}

/// Reads games.json. A file that can't be read is set aside, never overwritten; when even that fails nothing is
/// saved this run (no path comes back).
fn load(path: PathBuf) -> (Overlay, Option<String>, Option<PathBuf>) {
    match crate::settings::read_saved(&path, MAX_FILE).and_then(|b| b.map_or(Ok(Overlay::default()), |b| parse(&b))) {
        Ok(o) => (o, None, Some(path)),
        Err(e) => {
            let aside = path.with_extension("bad.json");
            let moved = crate::settings::set_aside(&path, &aside, std::fs::rename);
            // the reason only: the file holds folder names
            crate::diag::log(&format!("game library: the saved additions are unreadable ({e})"));
            let kept = if moved { format!("The old file was kept as {}.", aside.display()) } else { "The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.".into() };
            (Overlay::default(), Some(format!("The games you added, renamed or hid couldn't be read ({e}), so the library starts without them. {kept}")), moved.then_some(path))
        }
    }
}

/// A typed path that passed `check`.
pub struct Checked {
    dir: PathBuf,
    typed: PathBuf,
    exe: Option<PathBuf>,
    only_exe: bool,
    /// What the game is called when the user gives it no name; empty when nothing in the path names it.
    name: String,
}

/// Whether a typed or pasted path can be a game: an existing folder that is one program's own, or a program file.
/// Reads the disk: never under a lock the window takes.
pub fn check(path: &Path, home: &Path) -> Result<Checked, String> {
    let text = path.to_string_lossy();
    let text = text.trim().trim_matches('"');
    let typed = match text.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(text),
    };
    if text.is_empty() {
        return Err("Type or paste the game's folder, or the path of its program file.".into());
    }
    if !typed.is_absolute() {
        return Err(format!("That isn't a full path. Start it from {}.", if cfg!(windows) { r"the drive, like D:\Games\Example" } else { "the top, like /home/alex/Games/Example" }));
    }
    let meta = std::fs::metadata(&typed).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "There's no folder or file at that path.".to_string(),
        std::io::ErrorKind::PermissionDenied => "Cinder isn't allowed to look at that path.".to_string(),
        _ => format!("That path couldn't be read: {e}."),
    })?;
    let real = canonical(&typed);
    let (dir, exe) = if meta.is_dir() { (real, None) } else { (real.parent().map(Path::to_path_buf).unwrap_or_default(), Some(real)) };
    // an AppImage is a whole program in one file, and people keep many of them in one folder
    let appimage = exe.as_ref().and_then(|e| e.extension()).is_some_and(|x| x.eq_ignore_ascii_case("appimage"));
    let only_exe = appimage || shared(&key_of(&dir), &key_of(home), cfg!(windows));
    if only_exe && exe.is_none() {
        return Err("That folder holds more than one program. Pick the game's own folder, or its program file.".into());
    }
    // unnamed: the folder's name, or the program's when no folder is the game's own. A folder an engine builds into
    // (Binaries\Win64), or usr/bin in an unpacked AppImage, names no game: the one around it does
    const BUILD: [&str; 8] = ["binaries", "win64", "win32", "wingdk", "linux", "bin", "x64", "usr"];
    let own = dir.ancestors().take_while(|d| !shared(&key_of(d), &key_of(home), cfg!(windows)));
    let folder = own.filter_map(Path::file_name).find(|n| !BUILD.contains(&n.to_string_lossy().to_ascii_lowercase().as_str()));
    let name = folder.filter(|_| !only_exe).or(exe.as_deref().and_then(Path::file_stem)).map(|n| clamp(&n.to_string_lossy())).unwrap_or_default();
    Ok(Checked { dir, typed, exe, only_exe, name })
}

// ---------------------------------------------------------------- the library

#[derive(Default)]
pub struct Library {
    pub games: Vec<Game>,
    /// How each launcher's scan went, in `launchers()` order; empty until the first scan ends.
    pub status: Vec<Status>,
    /// The first scan has ended: until then an empty list means "still looking", not "no games".
    pub scanned: bool,
    pub scanning: bool,
    /// Settings → Download Epic Games covers: the start's scan may ask Epic's server for the covers that aren't on
    /// this PC (covers.rs). Off until the window says otherwise.
    pub download: bool,
    /// Covers are being downloaded: the page looks again as each one lands.
    pub fetching: bool,
    /// Goes up whenever anything above changes: the page copies the list only when it moved.
    pub rev: u64,
    /// Why the saved additions couldn't be read, when they couldn't.
    pub load_error: Option<String>,
    /// What the launchers' scans found, before the user's choices are laid over it.
    found: Vec<Game>,
    overlay: Overlay,
    /// Ids that now go by another: a launcher's game in a folder another launcher names first, or one the user
    /// had added by hand (the hand-added id stays: sessions are filed under it).
    alias: HashMap<String, String>,
    /// /proc/self/mounts as the last scan read it.
    mounts: Vec<String>,
    /// games.json; none keeps everything in memory (tests, and after a file that couldn't be set aside).
    path: Option<PathBuf>,
    writer: Option<std::thread::JoinHandle<()>>,
    save_error: Arc<Mutex<Option<String>>>,
    worker: Option<std::thread::Thread>,
    /// The worker's next look is a scan, whether a launcher's files changed or not.
    scan: bool,
}

/// The one library, held by the window (`App::lib`) and the session detector (`Control::lib`).
pub type Lib = Arc<Mutex<Library>>;

/// The library is plain data: a thread that died holding it left nothing half-done that matters.
pub fn lock(lib: &Lib) -> MutexGuard<'_, Library> {
    lib.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Library {
    /// The entry with this id, or the one that took it over.
    pub fn get(&self, id: &str) -> Option<&Game> {
        let id = self.alias.get(id).map_or(id, String::as_str);
        self.games.iter().find(|g| g.id == id)
    }

    /// The game Steam started as this app. A hidden game is ignored: the detector is told of none, so it gets no
    /// sessions.
    pub fn by_steam(&self, app: u32) -> Option<&Game> {
        self.games.iter().find(|g| g.steam_app == Some(app) && !g.hidden)
    }

    /// The entry whose install folder holds this executable (longest folder wins). A hidden game is ignored, as
    /// in `by_steam`: its programs are nobody's, not the game's around it.
    /// Text only, so the detector can call it for every program: a path that may go through a link or a Windows
    /// short name should be passed through `canonical` first (off any lock).
    pub fn by_path(&self, exe: &Path) -> Option<&Game> {
        self.by_key(&key_of(exe), false)
    }

    /// Whether this program belongs to a game the library has, hidden ones too: it isn't offered to be added.
    pub fn knows(&self, exe: &Path) -> bool {
        self.by_key(&key_of(exe), true).is_some()
    }

    /// `by_path` on a key; `all` counts the hidden games too.
    fn by_key(&self, exe: &str, all: bool) -> Option<&Game> {
        let win = cfg!(windows);
        let held = |g: &Game| {
            if g.paths.is_empty() {
                // an entry not made by a scan (tests, fixtures): its folder as written
                let dir = key_of(&g.dir);
                return (!g.dir.as_os_str().is_empty() && holds(&dir, exe, win)).then_some(dir.len());
            }
            g.paths.iter().filter(|k| holds(k, exe, win)).map(String::len).max()
        };
        let counts = |g: &Game| all || !g.hidden;
        let (mut longest, mut best, mut steam) = (0, None, 0);
        for (n, g) in self.games.iter().filter_map(|g| Some((held(g)?, g))) {
            if n > longest {
                (longest, best, steam) = (n, None, 0);
            }
            if n == longest {
                steam += g.steam_app.is_some() as usize;
                // of two entries with the same folder the first stays: the list's order is stable
                if best.is_none() && counts(g) {
                    best = Some(g);
                }
            }
        }
        // several Steam games in one folder: which of them a program there belongs to, only Steam says. On Linux
        // its reaper names the game (`by_steam`), so the path names none and one game is never two sessions.
        // Windows has no reaper: there the first by name stands, unless Steam names another (`sessions::matched`).
        if steam > 1 && !all && !win {
            return None;
        }
        if longest == 0 {
            // a program inside a Proton prefix (steamapps/compatdata/<app>/pfx/…) belongs to the game the prefix is for
            let app = exe.split_once("/steamapps/compatdata/")?.1.split('/').next()?.parse().ok()?;
            return self.games.iter().find(|g| g.steam_app == Some(app) && counts(g));
        }
        best
    }

    /// Adds a game by hand, from its folder or its executable; returns the new entry's id. Looks at the disk while
    /// the library is held, so the window calls `add` instead, which checks on a thread first: this is the tests'.
    #[cfg(test)]
    pub fn add_manual(&mut self, name: &str, path: &Path) -> Result<String, String> {
        let checked = check(path, &crate::settings::home())?;
        self.insert(name, checked, None)
    }

    /// Files a checked path as a new game, or under the game `to`. Arithmetic only.
    fn insert(&mut self, name: &str, c: Checked, to: Option<&str>) -> Result<String, String> {
        let at = c.exe.as_ref().filter(|_| c.only_exe).unwrap_or(&c.dir);
        let k = key_of(at);
        if let Some(g) = self.by_key(&k, true) {
            let hidden = if g.hidden { " It's in the hidden list." } else { "" };
            return Err(format!("That's already in the library as “{}”.{hidden}", g.name));
        }
        if let Some(g) = self.games.iter().find(|g| !c.only_exe && g.paths.iter().any(|p| holds(&k, p, cfg!(windows)))) {
            return Err(format!("That folder also holds “{}”, which is already in the library. Pick the game's own folder, or its program file.", g.name));
        }
        if let Some(to) = to {
            let id = self.get(to).ok_or("That game is no longer in the library.")?.id.clone();
            if self.overlay.links.len() >= MAX_MANUAL {
                return Err("The library can't hold more added programs.".into());
            }
            self.overlay.links.push(Link { path: at.clone(), id: id.clone() });
            self.changed();
            return Ok(id);
        }
        if self.overlay.manual.len() >= MAX_MANUAL {
            return Err("The library can't hold more added games.".into());
        }
        let given = clamp(name);
        let name = if given.is_empty() { c.name } else { given };
        if name.is_empty() {
            return Err("Give the game a name.".into());
        }
        let id = format!("manual:{:016x}", crate::drivekey::fnv1a(k.as_bytes()));
        self.overlay.manual.push(Manual { id: id.clone(), name, typed: Some(c.typed).filter(|t| *t != c.dir && c.exe.is_none()), dir: c.dir, exe: c.exe, only_exe: c.only_exe });
        self.changed();
        Ok(id)
    }

    /// Gives a game the user's name for it. An empty name, or the launcher's own, takes the user's away.
    pub fn rename(&mut self, id: &str, name: &str) {
        let Some((id, manual)) = self.get(id).map(|g| (g.id.clone(), g.manual)) else { return };
        let name = clamp(name);
        // a name filed under this id, or under one it took over, would lie over the new one: a launcher's game
        // goes by a hand-added id while it owns the folder, and is the hand-added game again when it's gone
        let alias = &self.alias;
        self.overlay.names.retain(|k, _| *k != id && alias.get(k) != Some(&id));
        // (a launcher's game can go by a hand-added id: it is renamed as the launcher's)
        if let Some(m) = self.overlay.manual.iter_mut().find(|m| manual && m.id == id) {
            if !name.is_empty() {
                m.name = name;
            }
        } else if !name.is_empty() && !self.found.iter().any(|g| g.name == name && self.get(&g.id).is_some_and(|x| x.id == id)) {
            self.overlay.names.insert(id, name);
        }
        self.changed();
    }

    /// Hides a game from the library, or brings it back. A hidden game is ignored: `by_path` and `by_steam` leave
    /// it out, so it gets no sessions until it is shown again.
    pub fn hide(&mut self, id: &str, hidden: bool) {
        let Some(id) = self.get(id).map(|g| g.id.clone()) else { return };
        if hidden {
            self.overlay.hidden.insert(id);
        } else {
            // under any id it went by, as in `rename`: one of those would hide it again
            let alias = &self.alias;
            self.overlay.hidden.retain(|k| *k != id && alias.get(k) != Some(&id));
        }
        self.changed();
    }

    /// Unties what the user had tied to a game: its programs stop counting as the game.
    pub fn untie(&mut self, path: &Path) {
        self.overlay.links.retain(|l| l.path != path);
        self.changed();
    }

    /// Ties a path to a game without the disk's say: the fixtures'.
    #[cfg(test)]
    pub fn tie(&mut self, path: &Path, id: &str) {
        self.overlay.links.push(Link { path: path.into(), id: id.into() });
        self.rebuild();
    }

    /// Takes a game the user added out of the library, with the choices made for it. A launcher's game can only be
    /// hidden: the next scan would find it again.
    pub fn remove(&mut self, id: &str) {
        if !self.games.iter().any(|g| g.manual && g.id == id) {
            return;
        }
        self.overlay.manual.retain(|m| m.id != id);
        self.overlay.names.remove(id);
        self.overlay.hidden.remove(id);
        self.overlay.links.retain(|l| l.id != id);
        self.changed();
    }

    /// Why the last save of games.json failed, if it did.
    pub fn save_error(&self) -> Option<String> {
        self.save_error.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Asks the worker for a scan now (the Rescan button).
    pub fn rescan(&mut self) {
        if self.worker.is_none() {
            return;
        }
        self.scan = true;
        if !self.scanning {
            (self.scanning, self.rev) = (true, self.rev + 1);
        }
        self.refresh();
    }

    /// Asks the worker to look now, not at its next turn: it scans if a launcher's files changed since the last scan
    /// (the page, while it's open).
    pub fn refresh(&mut self) {
        if let Some(worker) = &self.worker {
            worker.unpark();
        }
    }

    /// Cinder is closing: the write that is still going on, if any, to wait for. (Each waits for the one before it.)
    pub fn closing(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.writer.take()
    }

    /// The user's choices changed: the list follows, and the file is written (on a thread of its own).
    fn changed(&mut self) {
        self.rebuild();
        let Some(path) = self.path.clone() else { return };
        let overlay = Overlay { version: VERSION, ..self.overlay.clone() };
        let (before, error) = (self.writer.take(), self.save_error.clone());
        self.writer = std::thread::Builder::new()
            .name("games-save".into())
            .spawn(move || {
                // writes land in order
                if let Some(before) = before {
                    let _ = before.join();
                }
                let done = serde_json::to_vec_pretty(&overlay).map_err(|e| e.to_string()).and_then(|b| crate::settings::save_atomic(&path, &b).map_err(|e| e.to_string()));
                *error.lock().unwrap_or_else(PoisonError::into_inner) = done.err().map(|e| format!("The games you added, renamed or hid couldn't be saved: {e}"));
            })
            .ok();
    }

    /// Makes the list from what the scans found and the user's choices. Arithmetic only: it runs under the lock.
    fn rebuild(&mut self) {
        let win = cfg!(windows);
        let manual = self.overlay.manual.iter().map(|m| {
            let paths = if m.only_exe { m.exe.iter().map(|e| key_of(e)).collect() } else { keys(m.typed.as_ref().unwrap_or(&m.dir), &m.dir) };
            Game { id: m.id.clone(), name: m.name.clone(), dir: m.dir.clone(), exe: m.exe.clone(), manual: true, paths, ..Default::default() }
        });
        let (mut games, mut alias): (Vec<Game>, HashMap<String, String>) = Default::default();
        for g in self.found.iter().cloned().chain(manual) {
            // one entry per install: the same id, the same folder from another launcher, or a folder added by hand
            // inside a launcher's. One launcher's games that share a folder are different games (Steam keeps every
            // GoldSrc game in common/Half-Life).
            // (Roblox Studio, added by hand, is in the game's folder without being the game.)
            let studio = g.manual && g.exe.as_deref().and_then(Path::file_name).is_some_and(|n| roblox::studio(&n.to_string_lossy()));
            // (Minecraft's folder is only its Java: added by hand, it was the one around that.)
            let around = |x: &Game, k: &str| x.source == Source::Minecraft && x.paths.iter().any(|d| holds(k, d, win));
            let same = |x: &Game| x.id == g.id || g.paths.first().is_some_and(|k| (x.paths.first() == Some(k) && g.source != x.source) || (g.manual && !x.manual && !studio && (around(x, k) || x.paths.iter().any(|d| holds(d, k, win)))));
            match games.iter_mut().find(|x| same(x)) {
                Some(x) => {
                    if x.id != g.id {
                        // a game added by hand keeps its id when a launcher turns out to own its folder: its
                        // sessions are filed under it (the first one's, when two were added inside the folder)
                        let keeps = g.manual && !self.overlay.manual.iter().any(|m| m.id == x.id);
                        let (old, new) = if keeps { (std::mem::replace(&mut x.id, g.id.clone()), g.id.clone()) } else { (g.id.clone(), x.id.clone()) };
                        for to in alias.values_mut().filter(|to| **to == old) {
                            *to = new.clone();
                        }
                        alias.insert(old, new);
                    }
                    if g.source != x.source && g.source != Source::Manual && !x.also.contains(&g.source) {
                        x.also.push(g.source);
                    }
                    for k in g.paths {
                        if !x.paths.contains(&k) {
                            x.paths.push(k);
                        }
                    }
                    (x.exe, x.art, x.steam_app, x.start) = (x.exe.take().or(g.exe), x.art.take().or(g.art), x.steam_app.or(g.steam_app), x.start.take().or(g.start));
                }
                None => games.push(g),
            }
        }
        let at = |games: &[Game], id: &str| {
            let id = alias.get(id).map_or(id, String::as_str);
            games.iter().position(|g| g.id == id)
        };
        for (id, name) in &self.overlay.names {
            if let Some(i) = at(&games, id) {
                games[i].name = name.clone();
            }
        }
        for id in &self.overlay.hidden {
            if let Some(i) = at(&games, id) {
                games[i].hidden = true;
            }
        }
        for l in &self.overlay.links {
            let k = key_of(&l.path);
            if let Some(i) = at(&games, &l.id) {
                games[i].tied.push(l.path.clone());
                if !games[i].paths.contains(&k) {
                    games[i].paths.push(k);
                }
            }
        }
        for g in &mut games {
            g.drive = g.paths.first().map(|k| drive(k, &self.mounts, win)).unwrap_or_default();
        }
        games.sort_by_cached_key(|g| (name_key(&g.name), g.id.clone()));
        (self.games, self.alias, self.rev) = (games, alias, self.rev + 1);
    }
}

/// Checks a typed path and files it as a new game, or under the game `to`, on a thread of its own (the check reads
/// the disk); `done` gets the entry's id or the sentence to show.
pub fn add(lib: &Lib, name: String, path: PathBuf, to: Option<String>, done: impl FnOnce(Result<String, String>) + Send + 'static) {
    add_while(lib, name, path, to, || true, done);
}

/// `add` for a dialog that can be closed while the path is checked (a sleeping drive answers late): `wanted` is
/// asked once the check is in, under the library's lock. After a no nothing is filed and `done` isn't called.
pub fn add_while(lib: &Lib, name: String, path: PathBuf, to: Option<String>, wanted: impl FnOnce() -> bool + Send + 'static, done: impl FnOnce(Result<String, String>) + Send + 'static) {
    let lib = lib.clone();
    let work = move || {
        let checked = check(&path, &crate::settings::home());
        let answer = {
            let mut l = lock(&lib);
            if !wanted() {
                return;
            }
            checked.and_then(|c| l.insert(&name, c, to.as_deref()))
        };
        done(answer);
    };
    if let Err(e) = std::thread::Builder::new().name("games-add".into()).spawn(work) {
        crate::diag::log(&format!("game library: couldn't start a thread ({e})"));
    }
}

// ---------------------------------------------------------------- scanning

/// A launcher's file, unless it is larger than `max`: then it isn't the launcher's, and it isn't read at all.
fn read_small(path: &Path, max: u64) -> Option<Vec<u8>> {
    std::fs::metadata(path).ok().filter(|m| m.len() <= max)?;
    std::fs::read(path).ok()
}

/// Every launcher's games with their folders resolved, each launcher's state, the files to watch, and the covers
/// that aren't on this PC.
fn scan_all(env: &Env) -> (Vec<Game>, Vec<Status>, Vec<PathBuf>, Vec<covers::Want>) {
    let (mut found, mut status, mut watch, mut wanted) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for l in launchers() {
        let scan = (l.scan)(env);
        // (Roblox and Minecraft are one game in several folders)
        let found_here = scan.games.iter().map(|g| &g.id).collect::<BTreeSet<_>>().len();
        status.push(Status { name: l.name, state: scan.state, found: found_here });
        watch.extend(scan.watch);
        wanted.extend(scan.covers);
        for mut g in scan.games {
            let written = std::mem::take(&mut g.dir);
            g.dir = canonical(&written);
            g.paths = keys(&written, &g.dir);
            found.push(g);
        }
    }
    (found, status, watch, wanted)
}

/// The dates and sizes of the watched files: it changes when a game is installed or removed.
fn fingerprint(watch: &[PathBuf]) -> Vec<Option<(SystemTime, u64)>> {
    watch.iter().map(|p| std::fs::metadata(p).ok().and_then(|m| Some((m.modified().ok()?, m.len())))).collect()
}

/// How often the worker looks at the launchers' files by itself (a handful of dates): a game installed while Cinder
/// runs is in the library, and gets its sessions, whatever page is open.
const LOOK: Duration = Duration::from_secs(60);

/// Starts the worker: it reads games.json, scans, and then scans again whenever a launcher's files changed or it
/// is asked to. The first scan's missing covers are downloaded, if the setting allows it: once per start.
pub fn spawn(lib: Lib) {
    spawn_with(lib, Env::real(), crate::settings::games_path(), LOOK, Some(Box::new(crate::update::cover)));
}

/// `get`: what downloads a cover; none in tests, which never go online.
fn spawn_with(lib: Lib, env: Env, path: PathBuf, every: Duration, mut get: Option<covers::Get>) {
    let work = move || {
        let (overlay, load_error, path) = load(path);
        {
            let mut l = lock(&lib);
            (l.overlay, l.load_error, l.path, l.worker, l.scan) = (overlay, load_error, path, Some(std::thread::current()), true);
            (l.scanning, l.rev) = (true, l.rev + 1);
        }
        // what a scan would read differently: the watched files' dates, and GOG's and Battlestate's lists in the registry
        let look = |watch: &[PathBuf]| (fingerprint(watch), gog::stamp(&env), bsg::stamp(&env));
        let (mut watch, mut print) = (Vec::new(), look(&[]));
        loop {
            let scan = std::mem::take(&mut lock(&lib).scan);
            let now = look(&watch);
            if scan || now != print {
                {
                    let mut l = lock(&lib);
                    (l.scanning, l.rev) = (true, l.rev + 1);
                }
                let (found, status, files, wanted) = scan_all(&env);
                let mounts = mount_points(&std::fs::read_to_string("/proc/self/mounts").unwrap_or_default());
                // a file that changed while the scan read it shows at the next look
                print = if files == watch { now } else { look(&files) };
                watch = files;
                let mut l = lock(&lib);
                (l.found, l.status, l.mounts, l.scanned, l.scanning) = (found, status, mounts, true, false);
                l.rebuild();
                // the start's scan only: a rescan, or a game installed later, asks nobody
                if let Some(get) = get.take().filter(|_| l.download) {
                    drop(l);
                    covers::spawn(lib.clone(), wanted, get, covers::WAITS);
                }
            }
            // a `refresh` between the take above and here leaves its wake-up for this park
            std::thread::park_timeout(every);
        }
    };
    if let Err(e) = std::thread::Builder::new().name("games".into()).spawn(work) {
        crate::diag::log(&format!("game library: couldn't start the scan ({e})"));
    }
}

/// Made-up data for tests and screenshots: a library as a scan would leave it, saving nothing.
#[cfg(test)]
pub fn demo(found: Vec<Game>, status: Vec<Status>) -> Library {
    let found = found.into_iter().map(|mut g| {
        g.paths = keys(&g.dir, &g.dir);
        g
    });
    let mut lib = Library { found: found.collect(), status, scanned: true, mounts: mount_points("/dev/a / ext4 rw 0 0\n/dev/b /home ext4 rw 0 0\n/dev/c /run/media/alex/Games ext4 rw 0 0\n"), ..Default::default() };
    lib.rebuild();
    lib
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    /// An empty folder of this test's own.
    pub fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cinder-test-{}-games-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        canonical(&dir)
    }

    /// Writes a file and the folders above it.
    pub fn put(path: &Path, content: impl AsRef<[u8]>) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// The bytes this thread has read from files so far, where Linux counts them: a file that is too large must not
    /// be read at all, not read and then dropped. Always 0 on Windows.
    pub fn bytes_read() -> u64 {
        fs::read_to_string("/proc/thread-self/io").ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("rchar: ")?.parse().ok())).unwrap_or(0)
    }

    fn game(id: &str, dir: &str, steam_app: Option<u32>) -> Game {
        Game { id: id.into(), name: format!("Example {id}"), dir: dir.into(), steam_app, ..Default::default() }
    }

    fn wait(lib: &Lib, what: &str, done: impl Fn(&Library) -> bool) {
        for _ in 0..1000 {
            if done(&lock(lib)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never happened: {what}");
    }

    fn flush(lib: &Lib) {
        if let Some(w) = lock(lib).writer.take() {
            w.join().unwrap();
        }
    }

    #[test]
    fn a_game_changed_just_before_closing_is_saved() {
        let path = scratch("closing").join("games.json");
        let app = crate::app::App::build(&egui::Context::default(), false, None);
        // a disk that takes its time over the write before this one
        *lock(&app.lib) = Library { path: Some(path.clone()), writer: Some(std::thread::spawn(|| std::thread::sleep(Duration::from_millis(500)))), ..Default::default() };
        lock(&app.lib).untie(Path::new("/games/Example Rogue"));
        assert!(!path.exists());
        app.closing();
        assert!(path.exists(), "waited for");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    /// For the live checks (live.rs): the real worker over the launchers' own files under `home`, which it only
    /// reads, with the user's choices saved where a test's go. Back once the first scan is in.
    pub fn live_spawn(lib: &Lib, home: &Path) {
        spawn_with(lib.clone(), Env::fake(home), crate::settings::games_path(), LOOK, None);
        wait(lib, "the first scan of the real library", |l| l.scanned);
    }

    /// Waits for the choices made so far to be in games.json.
    pub fn live_flush(lib: &Lib) {
        flush(lib);
    }

    #[test]
    fn a_running_program_finds_its_library_entry() {
        let lib = Library { games: vec![game("racing", "/games/Example Racing 4", Some(1001)), game("dlc", "/games/Example Racing 4/dlc", None), game("nowhere", "", None), Game { hidden: true, ..game("quest", "/games/Example Quest II", None) }], ..Default::default() };
        assert_eq!(lib.get("quest").map(|g| g.name.as_str()), Some("Example quest"));
        assert_eq!((lib.get("missing"), lib.by_steam(7)), (None, None));
        assert_eq!(lib.by_steam(1001).map(|g| g.id.as_str()), Some("racing"));
        let by = |exe: &str| lib.by_path(Path::new(exe)).map(|g| g.id.as_str());
        // a hidden game is ignored: the detector is told of none of its programs, so it gets no sessions
        let ignored = Library { games: vec![Game { hidden: true, ..game("racing", "/games/Example Racing 4", Some(1001)) }, game("dlc", "/games/Example Racing 4/dlc", None)], ..Default::default() };
        assert_eq!((ignored.by_steam(1001), ignored.by_path(Path::new("/games/Example Racing 4/bin/racing"))), (None, None));
        assert_eq!(ignored.by_path(Path::new("/games/Example Racing 4/dlc/tool")).map(|g| g.id.as_str()), Some("dlc"), "the game inside it is its own");
        // but it is still in the library: its programs aren't offered as something to add
        assert!(ignored.knows(Path::new("/games/Example Racing 4/bin/racing")) && !ignored.knows(Path::new("/games/Example Quest II/quest")));
        assert_eq!(by("/games/Example Racing 4/bin/racing"), Some("racing"));
        assert_eq!(by("/games/Example Racing 4/dlc/tool"), Some("dlc"), "the longest folder wins");
        assert_eq!(by("/games/Example Quest II/quest"), None, "a hidden game is ignored");
        assert!(lib.knows(Path::new("/games/Example Quest II/quest")));
        // whole folder names: a neighbor whose name starts the same is another folder
        assert_eq!((by("/games/Example Racing 42/racing"), by("/usr/bin/editor")), (None, None));
        // the folder itself (a program's working folder), with or without a separator at the end
        assert_eq!((by("/games/Example Racing 4"), by("/games/Example Racing 4/"), by("/games//Example Racing 4/./bin/x")), (Some("racing"), Some("racing"), Some("racing")));
        assert_eq!((by("/games"), by("/"), by("")), (None, None, None), "a folder above a game isn't the game");
    }

    #[test]
    fn paths_compare_as_keys() {
        // Linux: case counts, separators collapse, a Proton game's Z: path is the Linux one
        for (path, k) in [
            ("/mnt/games/Example Quest/", "/mnt/games/Example Quest"),
            ("//mnt///games/./x", "/mnt/games/x"),
            ("/", "/"),
            ("", "/"),
            (r"Z:\mnt\games\SteamLibrary\steamapps\common\Example Quest\Quest.exe", "/mnt/games/SteamLibrary/steamapps/common/Example Quest/Quest.exe"),
            ("z:/mnt/games/x.exe", "/mnt/games/x.exe"),
            // any other Wine drive is inside a prefix Cinder can't place from the text alone: it matches nothing
            (r"C:\Program Files\Example\x.exe", r"/C:\Program Files\Example\x.exe"),
        ] {
            assert_eq!(key(path, false), k, "{path}");
        }
        // Windows: lower case, one kind of separator, the long-path and network forms
        for (path, k) in [
            (r"D:\Games\Example Quest\", r"d:\games\example quest"),
            ("D:/Games//Example Quest", r"d:\games\example quest"),
            (r"\\?\D:\Games\Example Quest", r"d:\games\example quest"),
            (r"\??\D:\Games", r"d:\games"),
            (r"\\?\UNC\Server\Share\Games", r"\\server\share\games"),
            (r"\\?\unc\server\share", r"\\server\share"),
            (r"\\SERVER\Share\Games\", r"\\server\share\games"),
            (r"C:\", "c:"),
            (r"c:/program files (x86)/steam", r"c:\program files (x86)\steam"),
            (r"C:\PROGRA~1\Example", r"c:\progra~1\example"),
            (r"D:\Spiele\Größe", r"d:\spiele\größe"),
        ] {
            assert_eq!(key(path, true), k, "{path}");
        }
        // holding is by whole names, on either system
        for (dir, path, windows, yes) in [
            ("/games/Example", "/games/Example/bin/x", false, true),
            ("/games/Example", "/games/Example", false, true),
            ("/games/Example", "/games/Example 2/x", false, false),
            ("/games/Example", "/games/example/x", false, false),
            ("/games/Example", r"/games/Example\x", false, false),
            ("/", "/usr/bin/x", false, false),
            (r"d:\games\example", r"d:\games\example\bin\x.exe", true, true),
            (r"d:\games\example", r"d:\games\example2\x.exe", true, false),
            (r"\\server\share\games", r"\\server\share\games\x.exe", true, true),
            (r"\\server\share", r"\\server\share2\x.exe", true, false),
            ("c:", r"c:\x.exe", true, true),
        ] {
            assert_eq!(holds(dir, path, windows), yes, "{dir} {path}");
        }
    }

    #[test]
    fn a_scanned_entry_answers_for_every_form_of_its_folder() {
        if cfg!(windows) {
            return; // these forms are Linux's; Windows' are in `paths_compare_as_keys`
        }
        // as a scan leaves it: the folder resolved, as the launcher wrote it, and as Steam's Flatpak sees it
        let entry = |id: &str, written: &str, resolved: &str| Game { paths: keys(Path::new(written), Path::new(resolved)), ..game(id, resolved, (id == "linked").then_some(1234560)) };
        let mut lib = Library {
            games: vec![
                entry("linked", "/home/alex/.steam/steam/steamapps/common/Example Game", "/home/alex/.local/share/Steam/steamapps/common/Example Game"),
                entry("moved", "/home/kim/.var/app/com.mojang.Minecraft/.minecraft/runtime", "/mnt/games/minecraft/.minecraft/runtime"),
                entry("minecraft", "/home/alex/.var/app/com.mojang.Minecraft/.minecraft/runtime", "/home/alex/.var/app/com.mojang.Minecraft/.minecraft/runtime"),
                entry("flatpak", "/home/alex/.var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common/Example Quest", "/home/alex/.var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common/Example Quest"),
                entry("outer", "/games/Example Outer", "/games/Example Outer"),
                entry("inner", "/games/Example Outer/Launcher/Example Inner", "/games/Example Outer/Launcher/Example Inner"),
                Game { paths: vec![key_of(Path::new("/usr/bin/example-rogue"))], ..game("one-program", "/usr/bin", None) },
            ],
            ..Default::default()
        };
        let by = |lib: &Library, exe: &str| lib.by_path(Path::new(exe)).map(|g| g.id.clone());
        for (exe, id) in [
            ("/home/alex/.local/share/Steam/steamapps/common/Example Game/bin/game", Some("linked")),
            ("/home/alex/.steam/steam/steamapps/common/Example Game/bin/game", Some("linked")),
            (r"Z:\home\alex\.local\share\Steam\steamapps\common\Example Game\Game.exe", Some("linked")),
            // inside Steam's Flatpak the home is the app's own folder: both views find the game
            ("/home/alex/.var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common/Example Quest/quest", Some("flatpak")),
            ("/home/alex/.minecraft/runtime/jre/bin/java", Some("minecraft")),
            ("/home/alex/.minecraft/launcher/minecraft-launcher", None),
            ("/home/kim/.minecraft/runtime/jre/bin/java", Some("moved")),
            ("/mnt/games/minecraft/.minecraft/runtime/jre/bin/java", Some("moved")),
            ("/home/alex/.local/share/Steam/steamapps/common/Example Quest/quest", Some("flatpak")),
            ("/games/Example Outer/bin/outer", Some("outer")),
            ("/games/Example Outer/Launcher/Example Inner/inner", Some("inner")),
            ("/games/Example Outer/Launcher/updater", Some("outer")),
            ("/usr/bin/example-rogue", Some("one-program")),
            ("/usr/bin/example-rogue-editor", None),
            ("/usr/bin/bash", None),
            // a launcher running inside a game's Proton prefix is that game's; a prefix of no game here is nobody's
            ("/home/alex/.local/share/Steam/steamapps/compatdata/1234560/pfx/drive_c/Program Files/Example Launcher/launcher.exe", Some("linked")),
            (r"Z:\home\alex\.local\share\Steam\steamapps\compatdata\1234560\pfx\drive_c\users\steamuser\x.exe", Some("linked")),
            ("/home/alex/.local/share/Steam/steamapps/compatdata/999/pfx/drive_c/x.exe", None),
            ("/home/alex/.local/share/Steam/steamapps/compatdata/notanumber/x.exe", None),
            ("/home/alex/.local/share/Steam/steamapps/common/Example Gamepad Tool/x", None),
            (r"C:\windows\system32\services.exe", None),
        ] {
            assert_eq!(by(&lib, exe).as_deref(), id, "{exe}");
        }
        // a program the user tied to a game answers for it too, and the longest folder still wins
        lib.found = std::mem::take(&mut lib.games);
        lib.tie(Path::new("/opt/example-launcher"), "outer");
        assert_eq!(by(&lib, "/opt/example-launcher/bin/launcher").as_deref(), Some("outer"));
        assert_eq!(by(&lib, "/games/Example Outer/Launcher/Example Inner/inner").as_deref(), Some("inner"));
        // the entry lists what was tied to it, and untying it takes it away: for a launcher's game too
        assert_eq!(lib.get("outer").unwrap().tied, [PathBuf::from("/opt/example-launcher")]);
        lib.untie(Path::new("/opt/example-launcher"));
        assert_eq!(by(&lib, "/opt/example-launcher/bin/launcher"), None);
        assert!(lib.get("outer").unwrap().tied.is_empty() && lib.overlay.links.is_empty());
        assert_eq!(by(&lib, "/games/Example Outer/bin/outer").as_deref(), Some("outer"), "the game itself stays");
    }

    #[test]
    fn names_and_drives() {
        assert_eq!(name_key("Example  Quest™ II: The Return®"), "example quest ii the return");
        assert_eq!(name_key("EXAMPLE-QUEST_ii"), "example quest ii");
        let mounts = mount_points("/dev/nvme0n1p1 / ext4 rw 0 0\n/dev/nvme0n1p2 /home ext4 rw 0 0\n/dev/sda1 /run/media/alex/My\\040Games ext4 rw 0 0\nbroken line\n");
        assert_eq!(mounts, ["/", "/home", "/run/media/alex/My Games"]);
        for (dir, d) in [("/home/alex/.local/share/Steam/steamapps/common/x", "/home"), ("/run/media/alex/My Games/SteamLibrary/x", "/run/media/alex/My Games"), ("/opt/x", "/"), ("/homework/x", "/")] {
            assert_eq!(drive(dir, &mounts, false), d, "{dir}");
        }
        assert_eq!(drive("/opt/x", &[], false), "", "no mount list: not known, not guessed");
        assert_eq!((drive(r"d:\games\x", &[], true), drive(r"\\server\share\x", &[], true), drive("x", &[], true)), ("D:".into(), "Network".into(), String::new()));
    }

    #[test]
    fn folders_many_programs_share_are_not_games() {
        for (dir, yes) in [("/", true), ("/usr/bin", true), ("/home", true), ("/home/alex", true), ("/home/alex/.local/share", true), ("/home/alex/Games", true), ("/home/alex/Applications", true), ("/home/alex/AppImages", true), ("/home/alex/bin", true), ("/home/alex/Applications/Example", false), ("/opt", true), ("/opt/example", false), ("/home/alex/Games/Example", false), ("/mnt/games/Example", false), ("/home/alex/.local/share/example", false), ("/home/alexandra", false)] {
            assert_eq!(shared(dir, "/home/alex", false), yes, "{dir}");
        }
        for (dir, yes) in [("c:", true), (r"c:\windows", true), (r"c:\windows\system32", true), (r"d:\program files", true), (r"c:\users", true), (r"c:\users\alex", true), (r"c:\users\alex\desktop", true), (r"c:\users\alex\onedrive\desktop", true), (r"c:\users\alex\onedrive\documents", true), (r"c:\users\alex\onedrive\example", false), (r"c:\users\alex\appdata\local", true), (r"d:\games", true), (r"d:\games\example", false), (r"c:\program files\example", false), (r"c:\users\alex\appdata\local\example", false), (r"c:\windowsapps\example", false)] {
            assert_eq!(shared(dir, r"c:\users\alex", true), yes, "{dir}");
        }
    }

    fn steam(app: u32, name: &str, dir: &Path) -> Game {
        Game { id: format!("steam:{app}"), name: name.into(), source: Source::Steam, dir: dir.into(), steam_app: Some(app), paths: keys(dir, dir), ..Default::default() }
    }

    #[test]
    fn one_entry_per_install() {
        let root = scratch("merge");
        let dir = |name: &str| {
            let d = root.join(name);
            fs::create_dir_all(d.join("bin")).unwrap();
            d
        };
        let (shared_dir, other, quest) = (dir("Example Game"), dir("Example Game (Epic)"), dir("Example Quest"));
        let epic = |id: &str, name: &str, d: &Path| Game { id: format!("epic:{id}"), name: name.into(), source: Source::Epic, dir: d.into(), exe: Some(d.join("bin/game.exe")), paths: keys(d, d), ..Default::default() };
        let mut lib = Library { found: vec![steam(1234560, "Example Game", &shared_dir), steam(1234560, "Example Game", &shared_dir), epic("aaa", "Example Game", &shared_dir), epic("bbb", "Example Game", &other), steam(1234570, "Example Quest", &quest)], ..Default::default() };
        lib.rebuild();
        let ids = |lib: &Library| lib.games.iter().map(|g| g.id.clone()).collect::<Vec<_>>();
        // the same id twice is one entry; the same folder from two launchers is one entry naming both; the same
        // name in another folder is another install, listed beside it
        assert_eq!(ids(&lib), ["epic:bbb", "steam:1234560", "steam:1234570"]);
        let both = lib.get("steam:1234560").unwrap();
        assert_eq!((both.launchers().as_str(), both.also.as_slice(), both.exe.is_some()), ("Steam + Epic Games", &[Source::Epic][..], true), "the launcher that names the program lends it");
        assert_eq!(lib.get("epic:aaa").map(|g| g.id.as_str()), Some("steam:1234560"), "the old id still finds the game");
        assert_eq!(lib.get("epic:bbb").unwrap().launchers(), "Epic Games");

        // a folder added by hand inside a launcher's game is that game; one beside it is its own entry
        let inside = lib.add_manual("", &quest.join("bin")).unwrap_err();
        assert!(inside.contains("already in the library as “Example Quest”"), "{inside}");
        let own = dir("Example Rogue");
        let id = lib.add_manual("  Example Rogue  ", &own).unwrap();
        assert!(id.starts_with("manual:") && lib.get(&id).is_some_and(|g| g.manual && g.name == "Example Rogue" && g.source == Source::Manual), "{id}");
        assert_eq!(lib.add_manual("Again", &own).unwrap_err(), "That's already in the library as “Example Rogue”.");
        assert_eq!(lib.by_path(&own.join("rogue")).map(|g| g.id.clone()), Some(id.clone()));
        // a launcher finds the hand-added folder later: its entry takes over under the id the game already has,
        // which its sessions are filed under
        lib.found.push(steam(1234580, "Example Rogue Deluxe", &own));
        lib.rebuild();
        assert_eq!(lib.get(&id).map(|g| (g.id.as_str(), g.manual, g.source, g.name.as_str())), Some((id.as_str(), false, Source::Steam, "Example Rogue Deluxe")));
        assert_eq!((lib.get("steam:1234580").map(|g| g.id.clone()), lib.by_steam(1234580).map(|g| g.id.clone())), (Some(id.clone()), Some(id.clone())), "the launcher's id finds it too");
        assert_eq!(lib.games.iter().filter(|g| g.dir == own).count(), 1);
        // it is the launcher's game now: renamed over the launcher's name, and not removed
        lib.rename(&id, "Mine");
        assert_eq!(lib.get(&id).map(|g| g.name.as_str()), Some("Mine"));
        lib.rename("steam:1234580", "Example Rogue Deluxe");
        assert!(lib.overlay.names.is_empty(), "the launcher's own name takes the user's away");
        lib.remove(&id);
        assert_eq!(lib.get(&id).map(|g| (g.id.as_str(), g.name.as_str())), Some((id.as_str(), "Example Rogue Deluxe")));
        // uninstalled again: the hand-added game stands as it was
        let claimed = lib.found.pop().unwrap();
        lib.rebuild();
        assert_eq!(lib.get(&id).map(|g| (g.id.as_str(), g.manual, g.name.as_str())), Some((id.as_str(), true, "Example Rogue")));
        lib.found.push(claimed);
        lib.rebuild();
        // a name given while the launcher had the folder stays when the launcher's entry goes, and doesn't lie
        // over the one given after that
        let name = |lib: &Library| lib.get(&id).map(|g| g.name.clone()).unwrap_or_default();
        lib.rename(&id, "Mine");
        let claimed = lib.found.pop().unwrap();
        lib.rebuild();
        assert_eq!((name(&lib).as_str(), lib.get(&id).is_some_and(|g| g.manual)), ("Mine", true));
        lib.rename(&id, "Ours");
        assert_eq!((name(&lib).as_str(), lib.overlay.names.len()), ("Ours", 0));
        // nor does one given under the launcher's own id, before the game was added by hand
        lib.overlay.names.insert("steam:1234580".into(), "Old".into());
        lib.found.push(claimed);
        lib.rebuild();
        assert_eq!(name(&lib), "Old");
        lib.rename(&id, "New");
        assert_eq!((name(&lib).as_str(), lib.overlay.names.keys().collect::<Vec<_>>()), ("New", vec![&id]));
        lib.overlay.names.insert("steam:1234580".into(), "Old".into());
        lib.rename(&id, "");
        assert_eq!((name(&lib).as_str(), lib.overlay.names.len()), ("Example Rogue Deluxe", 0), "an empty name takes them all away");
        // hidden under the launcher's own id before it was added by hand: showing it brings it back all the same
        lib.overlay.hidden.insert("steam:1234580".into());
        lib.rebuild();
        assert!(lib.get(&id).unwrap().hidden);
        lib.hide(&id, false);
        assert!(!lib.get(&id).unwrap().hidden && lib.overlay.hidden.is_empty());
        // the folder above games is refused, by name: as a game, and as part of one
        let above = lib.add_manual("Everything", &root).unwrap_err();
        assert!(above.contains("also holds “") && above.contains("Pick the game's own folder"), "{above}");
        let above = check(&root, &crate::settings::home()).and_then(|c| lib.insert("", c, Some("steam:1234570"))).unwrap_err();
        assert!(above.contains("also holds “"), "{above}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn games_of_one_launcher_that_share_a_folder_stay_apart() {
        // Steam installs every game of one old engine into the same folder
        let (dir, other) = (Path::new("/games/steamapps/common/Example Engine"), Path::new("/games/steamapps/common/Example Quest"));
        let mut lib = Library { found: vec![steam(10, "Example Strike", dir), steam(70, "Example Life", dir), steam(80, "Example Quest", other)], ..Default::default() };
        lib.rebuild();
        assert_eq!(lib.games.iter().map(|g| (g.id.as_str(), g.name.as_str())).collect::<Vec<_>>(), [("steam:70", "Example Life"), ("steam:80", "Example Quest"), ("steam:10", "Example Strike")]);
        assert!(lib.alias.is_empty());
        assert_eq!((lib.by_steam(10).map(|g| g.name.as_str()), lib.by_steam(70).map(|g| g.name.as_str())), (Some("Example Strike"), Some("Example Life")));
        // which of them a program in the folder belongs to, only Steam says: on Linux its reaper names the game
        // (`by_steam`), so the path names none and one game is never two sessions. Windows has no reaper: the
        // first by name stands here.
        let by = |lib: &Library, dir: &str| lib.by_path(&Path::new(dir).join("engine")).map(|g| g.id.clone());
        assert_eq!(by(&lib, "/games/steamapps/common/Example Engine").as_deref(), cfg!(windows).then_some("steam:70"));
        assert_eq!(by(&lib, "/games/steamapps/common/Example Quest").as_deref(), Some("steam:80"), "a folder of one game's own");
        assert!(lib.knows(&dir.join("engine")), "in the library all the same: not offered to be added");
        // hiding one of them doesn't hand its programs to the other
        lib.hide("steam:70", true);
        assert_eq!(by(&lib, "/games/steamapps/common/Example Engine").as_deref(), cfg!(windows).then_some("steam:10"));
        assert_eq!((lib.by_steam(70), lib.by_steam(10).map(|g| g.id.as_str())), (None, Some("steam:10")));
        // the same folder from another launcher is still one entry, the first Steam game's
        lib.found.push(Game { id: "epic:engine".into(), name: "Example Life".into(), source: Source::Epic, dir: dir.into(), paths: keys(dir, dir), ..Default::default() });
        lib.rebuild();
        assert_eq!((lib.games.len(), lib.get("epic:engine").map(|g| g.id.as_str())), (3, Some("steam:10")));
    }

    #[test]
    fn a_hand_added_id_stays_when_launchers_claim_its_folder() {
        let dir = Path::new("/games/Example Rogue");
        let by_hand = |id: &str, dir: &Path| Manual { id: id.into(), name: "Mine".into(), dir: dir.into(), ..Default::default() };
        let mut lib = Library { overlay: Overlay { manual: vec![by_hand("manual:1", &dir.join("bin")), by_hand("manual:2", &dir.join("mods"))], ..Default::default() }, ..Default::default() };
        lib.rebuild();
        assert_eq!(lib.games.len(), 2);
        // two launchers name the folder both were added inside: one entry, under the first hand-added id, and
        // every id it ever went by finds it
        lib.found = vec![steam(1234580, "Example Rogue", dir), Game { id: "epic:rogue".into(), source: Source::Epic, steam_app: None, ..steam(0, "Example Rogue", dir) }];
        lib.rebuild();
        assert_eq!(lib.games.iter().map(|g| (g.id.as_str(), g.manual, g.launchers())).collect::<Vec<_>>(), [("manual:1", false, "Steam + Epic Games".to_string())]);
        for id in ["manual:1", "manual:2", "steam:1234580", "epic:rogue"] {
            assert_eq!(lib.get(id).map(|g| g.id.as_str()), Some("manual:1"), "{id}");
        }
        assert_eq!(lib.by_path(&dir.join("mods").join("tool")).map(|g| g.id.as_str()), Some("manual:1"));
    }

    #[test]
    fn a_typed_path_is_checked() {
        let root = scratch("check");
        let home = root.join("home/alex");
        put(&home.join("Games/Example Rogue/rogue.bin"), "");
        put(&home.join("tools/example-tool"), "");
        let err = |p: &str| check(Path::new(p), &home).err().unwrap_or_default();
        assert!(err("").contains("Type or paste"), "{}", err(""));
        assert!(err("Games/Example Rogue").contains("isn't a full path"));
        assert_eq!(err(&root.join("nowhere").to_string_lossy()), "There's no folder or file at that path.");
        assert!(err(&home.to_string_lossy()).contains("more than one program"), "the home folder is not a game");
        assert!(err(&home.join("Games").to_string_lossy()).contains("more than one program"));
        // a folder, quoted as a file manager copies it, with the home's short form
        let folder = check(Path::new(&format!("  \"{}\" ", home.join("Games/Example Rogue").display())), &home).ok().unwrap();
        assert_eq!((folder.dir.clone(), folder.exe.clone(), folder.only_exe), (home.join("Games").join("Example Rogue"), None, false));
        if cfg!(unix) {
            assert_eq!(check(Path::new("~/Games/Example Rogue"), &home).ok().unwrap().dir, folder.dir);
        }
        // a program file: its folder is the game's, unless that folder is shared
        let file = check(&home.join("Games/Example Rogue/rogue.bin"), &home).ok().unwrap();
        assert_eq!((file.dir.clone(), file.exe.as_ref().and_then(|e| e.file_name()).map(|n| n.to_string_lossy().into_owned()), file.only_exe), (folder.dir.clone(), Some("rogue.bin".into()), false));
        // a program in the home folder itself: only the program is the game
        put(&home.join("example-solo"), "");
        let solo = check(&home.join("example-solo"), &home).ok().unwrap();
        assert!(solo.only_exe);
        let mut lib = Library::default();
        let id = lib.insert("", solo, None).unwrap();
        assert_eq!(lib.get(&id).map(|g| g.name.as_str()), Some("example-solo"), "named after the program");
        assert_eq!(lib.by_path(&home.join("example-solo")).map(|g| g.id.clone()), Some(id));
        assert_eq!(lib.by_path(&home.join("tools/example-tool")), None, "its neighbors are not the game");
        // an AppImage is a whole program in one file: the ones beside it are other programs, whatever the folder
        for folder in ["Applications", "Emulators"] {
            let [one, two] = ["example-one.AppImage", "example-two.appimage"].map(|file| home.join(folder).join(file));
            put(&one, "");
            put(&two, "");
            for (path, name) in [(&one, "example-one"), (&two, "example-two")] {
                let id = lib.insert("", check(path, &home).ok().unwrap(), None).unwrap();
                assert_eq!(lib.by_path(path).map(|g| (g.id.clone(), g.name.as_str())), Some((id, name)), "{folder}");
            }
        }
        // an unnamed game isn't named after the folders its engine builds into
        let quest = root.join("Example Quest");
        put(&quest.join("Binaries").join("Win64").join("Quest-Win64-Shipping.exe"), "");
        let id = lib.insert("", check(&quest.join("Binaries").join("Win64").join("Quest-Win64-Shipping.exe"), &home).ok().unwrap(), None).unwrap();
        assert_eq!(lib.get(&id).map(|g| g.name.as_str()), Some("Example Quest"));
        // nor after a folder many programs share: with no folder of its own between them, the program's name it is
        for (file, name) in [("Games/Win64/Example Racer.exe", "Example Racer"), ("Games/Example Emulator/usr/bin/emulator", "Example Emulator"), ("Games/usr/bin/example-player", "example-player")] {
            put(&home.join(file), "");
            assert_eq!(check(&home.join(file), &home).ok().unwrap().name, name, "{file}");
        }
        assert_eq!(check(&home.join("Games/Win64"), &home).ok().unwrap().name, "", "a folder alone has no program to name it");
        // a link to the folder is the same game
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(home.join("Games/Example Rogue"), root.join("link")).unwrap();
            let id = lib.add_manual("Example Rogue", &root.join("link")).unwrap();
            assert_eq!(lib.by_path(&home.join("Games/Example Rogue/rogue.bin")).map(|g| g.id.clone()), Some(id.clone()), "resolved");
            assert_eq!(lib.by_path(&root.join("link/rogue.bin")).map(|g| g.id.clone()), Some(id), "and as typed");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn choices_survive_a_restart_and_a_rescan() {
        let root = scratch("overlay");
        let (file, home) = (root.join("config/games.json"), root.join("home/alex"));
        let env = || Env::fake(&home);
        put(&home.join("Games/Example Rogue/rogue"), "");
        put(&home.join("Apps/example-launcher/launcher"), "");
        let lib = Lib::default();
        spawn_with(lib.clone(), env(), file.clone(), LOOK, None);
        wait(&lib, "the first scan", |l| l.scanned && !l.scanning);
        {
            // one guard at a time: a second `lock` in the same expression would wait on the first for ever
            let l = lock(&lib);
            assert!(l.games.is_empty() && l.load_error.is_none());
            assert_eq!(l.status.len(), launchers().len());
            assert!(l.status.iter().all(|s| s.state == State::NotInstalled && s.found == 0), "an empty home has no launcher");
        }

        // added through the window's route: checked on a thread
        let (tx, rx) = std::sync::mpsc::channel();
        add(&lib, String::new(), home.join("Games/Example Rogue"), None, move |r| tx.send(r).unwrap());
        let id = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        add(&lib, String::new(), home.join("Apps/example-launcher/launcher"), Some(id.clone()), move |r| tx.send(r).unwrap());
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Ok(id.clone()), "a program tied to the game");
        let (tx, rx) = std::sync::mpsc::channel();
        add(&lib, String::new(), home.join("nowhere"), None, move |r| tx.send(r).unwrap());
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Err("There's no folder or file at that path.".into()));
        {
            let mut l = lock(&lib);
            assert_eq!(l.get(&id).map(|g| g.name.as_str()), Some("Example Rogue"), "named after its folder");
            l.rename(&id, "  Example Rogue: Director's Cut ");
            assert_eq!(l.by_path(&home.join("Apps/example-launcher/launcher")).map(|g| g.id.clone()), Some(id.clone()));
            l.hide(&id, true);
        }
        flush(&lib);
        assert!(lock(&lib).save_error().is_none());
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"version\": 1") && text.contains("Director's Cut"), "{text}");

        // a restart reads it back; a rescan keeps it
        let again = Lib::default();
        spawn_with(again.clone(), env(), file.clone(), LOOK, None);
        wait(&again, "the scan after a restart", |l| l.scanned && !l.scanning);
        let rev = {
            let mut l = lock(&again);
            l.rescan();
            assert!(l.scanning, "the button's press shows at once");
            l.rev - 1
        };
        wait(&again, "the rescan", |l| !l.scanning && l.rev > rev + 1);
        // nothing changed on disk: asking again scans nothing
        let rev = lock(&again).rev;
        lock(&again).refresh();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(lock(&again).rev, rev);
        {
            let mut l = lock(&again);
            let g = l.get(&id).cloned().unwrap();
            assert_eq!((g.name.as_str(), g.hidden, g.manual, g.source), ("Example Rogue: Director's Cut", true, true, Source::Manual));
            assert_eq!((l.by_path(&home.join("Games/Example Rogue/rogue")), l.by_path(&home.join("Apps/example-launcher/launcher"))), (None, None), "a hidden game and the programs tied to it get no sessions");
            assert_eq!(l.add_manual("Again", &home.join("Games/Example Rogue")).unwrap_err(), "That's already in the library as “Example Rogue: Director's Cut”. It's in the hidden list.");
            l.hide(&id, false);
            assert!(!l.get(&id).unwrap().hidden);
            assert_eq!(l.by_path(&home.join("Games/Example Rogue/rogue")).map(|g| g.id.clone()), Some(id.clone()));
            assert_eq!(l.by_path(&home.join("Apps/example-launcher/launcher")).map(|g| g.id.clone()), Some(id.clone()));
            l.remove(&id);
            assert!(l.games.is_empty() && l.by_path(&home.join("Apps/example-launcher/launcher")).is_none(), "its tied program goes with it");
        }
        flush(&again);
        assert_eq!(parse(&fs::read(&file).unwrap()).unwrap(), Overlay { version: 1, ..Default::default() });
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_add_nobody_waits_for_any_more_adds_nothing() {
        let root = scratch("unwanted");
        put(&root.join("Example Rogue").join("rogue"), "");
        let lib = Lib::default();
        // the dialog was closed while the path was checked (a sleeping drive answers late)
        let (tx, rx) = std::sync::mpsc::channel();
        let closed = move || {
            tx.send(()).unwrap();
            false
        };
        add_while(&lib, String::new(), root.join("Example Rogue"), None, closed, |_| ());
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        {
            // (it is asked under the library's lock: taking the lock here waits for what the thread made of the no)
            let l = lock(&lib);
            assert!(l.games.is_empty() && l.overlay.manual.is_empty(), "nothing is added behind the user's back");
        }
        // while it is wanted, the same path is added
        let (tx, rx) = std::sync::mpsc::channel();
        add_while(&lib, String::new(), root.join("Example Rogue"), None, || true, move |r| tx.send(r).unwrap());
        assert!(rx.recv_timeout(Duration::from_secs(10)).unwrap().is_ok());
        assert_eq!(lock(&lib).games.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_game_installed_while_cinder_runs_shows_after_a_refresh() {
        let root = scratch("refresh");
        let home = root.join("home").join("alex");
        let client = home.join(".local").join("share").join("Steam");
        put(&client.join("steamapps").join("libraryfolders.vdf"), "\"libraryfolders\"\n{\n}\n");
        steam::tests::install(&client, 1234560, "Example Game", "Example Game");
        let lib = Lib::default();
        spawn_with(lib.clone(), Env::fake(&home), root.join("games.json"), LOOK, None);
        wait(&lib, "the first scan", |l| l.scanned && !l.scanning);
        assert_eq!(lock(&lib).games.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Example Game"]);
        // (file dates are coarse: give the folder's a moment to differ)
        std::thread::sleep(Duration::from_millis(50));
        steam::tests::install(&client, 1234570, "Example Quest", "Example Quest");
        lock(&lib).refresh();
        wait(&lib, "the scan after an install", |l| l.games.len() == 2);
        std::thread::sleep(Duration::from_millis(50));
        fs::remove_file(client.join("steamapps").join("appmanifest_1234560.acf")).unwrap();
        lock(&lib).refresh();
        wait(&lib, "the scan after a removal", |l| l.games.len() == 1 && l.games[0].name == "Example Quest");
        assert_eq!(lock(&lib).status[0], Status { name: "Steam", state: State::Found, found: 1 });
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_starts_scan_downloads_missing_covers_and_a_rescan_none() {
        let root = scratch("download");
        let env = Env::fake(&root.join("home"));
        // (Epic Games is only read on Windows: elsewhere no scan wants a cover, and nobody is asked)
        let want = epic::tests::rebuilt_with_a_game(&env, &root.join("Epic Games").join("ExampleQuest"));
        let asked: Arc<Mutex<Vec<String>>> = Default::default();
        let get = |asked: &Arc<Mutex<Vec<String>>>| -> Option<covers::Get> {
            let asked = asked.clone();
            Some(Box::new(move |url: &str| {
                asked.lock().unwrap().push(url.to_string());
                Ok(covers::tests::picture())
            }))
        };
        // the switch off: nothing is asked for, at the start or later
        let off = Lib::default();
        spawn_with(off.clone(), Env::fake(&root.join("home")), root.join("off.json"), LOOK, get(&asked));
        wait(&off, "the first scan", |l| l.scanned && !l.scanning);
        lock(&off).download = true;
        lock(&off).rescan();
        wait(&off, "the rescan", |l| l.scanned && !l.scanning);
        std::thread::sleep(Duration::from_millis(100));
        assert!(asked.lock().unwrap().is_empty() && !want.file.exists(), "switched on after the start: the next start's");
        // the switch on
        let lib = Lib::default();
        lock(&lib).download = true;
        spawn_with(lib.clone(), env, root.join("games.json"), LOOK, get(&asked));
        wait(&lib, "the first scan", |l| l.scanned && !l.scanning);
        if cfg!(windows) {
            for _ in 0..1000 {
                if want.file.exists() && !lock(&lib).fetching {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(*asked.lock().unwrap(), std::slice::from_ref(&want.url));
            let l = lock(&lib);
            assert_eq!(l.games.iter().map(|g| (g.name.as_str(), g.art.clone())).collect::<Vec<_>>(), [("Example Quest", Some(want.file.clone()))], "the tile asked for this file all along");
            assert!(art::decode(&want.file, false).is_some());
        }
        // a rescan asks nobody, whether the cover is there or not
        let _ = fs::remove_file(&want.file);
        lock(&lib).rescan();
        wait(&lib, "the rescan", |l| l.scanned && !l.scanning);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(asked.lock().unwrap().len(), cfg!(windows) as usize);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_game_installed_while_nobody_asks_is_found() {
        let root = scratch("unasked");
        let home = root.join("home").join("alex");
        let (client, unplugged) = (home.join(".local").join("share").join("Steam"), root.join("mnt").join("SteamLibrary"));
        fs::create_dir_all(&home).unwrap();
        let lib = Lib::default();
        // no launcher at all when Cinder starts, and from here on nothing asks for a scan: no page is open
        spawn_with(lib.clone(), Env::fake(&home), root.join("games.json"), Duration::from_millis(20), None);
        wait(&lib, "the first scan", |l| l.scanned && !l.scanning);
        assert!(lock(&lib).games.is_empty());
        let names = |l: &Library| l.games.iter().map(|g| g.name.clone()).collect::<Vec<_>>();
        // Steam is installed, with a game, and a library on a drive that isn't plugged in (its list written last,
        // as a whole: the worker may look at any moment)
        steam::tests::install(&client, 1234560, "Example Game", "Example Game");
        put(&root.join("list"), format!("\"libraryfolders\"\n{{\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", steam::tests::quoted(&unplugged)));
        fs::rename(root.join("list"), client.join("steamapps").join("libraryfolders.vdf")).unwrap();
        wait(&lib, "the scan after Steam was installed", |l| names(l) == ["Example Game"]);
        // the drive is plugged in: nothing of the client's own changed
        steam::tests::install(&root.join("staged"), 1234570, "Example Quest", "Example Quest");
        fs::create_dir_all(&unplugged).unwrap();
        fs::rename(root.join("staged").join("steamapps"), unplugged.join("steamapps")).unwrap();
        wait(&lib, "the scan after the drive came back", |l| names(l) == ["Example Game", "Example Quest"]);
        // Heroic's first install: the list it hadn't written until now
        if cfg!(target_os = "linux") {
            fs::create_dir_all(home.join("Games").join("Example Rogue")).unwrap();
            // (one more is on a drive that isn't there)
            let away = root.join("mnt").join("Heroic").join("Example Tactics");
            put(&root.join("installed"), serde_json::json!({"rogue": {"app_name": "rogue", "install_path": home.join("Games").join("Example Rogue"), "title": "Example Rogue"}, "tactics": {"app_name": "tactics", "install_path": away, "title": "Example Tactics"}}).to_string());
            let list = home.join(".config").join("heroic").join("legendaryConfig").join("legendary").join("installed.json");
            fs::create_dir_all(list.parent().unwrap()).unwrap();
            fs::rename(root.join("installed"), &list).unwrap();
            wait(&lib, "the scan after Heroic's first install", |l| names(l) == ["Example Game", "Example Quest", "Example Rogue"]);
            fs::create_dir_all(&away).unwrap();
            wait(&lib, "the scan after that drive came back", |l| names(l) == ["Example Game", "Example Quest", "Example Rogue", "Example Tactics"]);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn what_isnt_read_is_named() {
        // Heroic is read on Linux only, and its Amazon games aren't
        assert!(not_read().contains(if cfg!(windows) { "Heroic, Legendary" } else { "Amazon games" }), "{}", not_read());
    }

    #[test]
    fn renaming_and_hiding_a_launchers_game() {
        let dir = Path::new("/games/Example Game");
        let mut lib = Library { found: vec![steam(1234560, "Example Game", dir)], ..Default::default() };
        lib.rebuild();
        lib.rename("steam:1234560", "My Game");
        assert_eq!((lib.games[0].name.as_str(), lib.found[0].name.as_str()), ("My Game", "Example Game"));
        lib.rename("steam:1234560", &"x".repeat(500));
        assert_eq!(lib.games[0].name.chars().count(), MAX_NAME);
        // the launcher's own name, or nothing, takes the user's away
        lib.rename("steam:1234560", "Example Game");
        assert_eq!((lib.games[0].name.as_str(), lib.overlay.names.len()), ("Example Game", 0));
        lib.rename("steam:1234560", "Mine");
        lib.rename("steam:1234560", "   ");
        assert_eq!(lib.games[0].name, "Example Game");
        lib.hide("steam:1234560", true);
        lib.remove("steam:1234560");
        assert!(lib.games[0].hidden, "a launcher's game can be hidden, not removed");
        lib.rename("steam:999", "Nothing");
        lib.hide("steam:999", true);
        assert!(lib.overlay.names.is_empty() && lib.overlay.hidden.len() == 1, "a game the library doesn't have keeps no choices");
    }

    #[test]
    fn a_damaged_file_is_set_aside_not_overwritten() {
        let root = scratch("damaged");
        let file = root.join("games.json");
        for (n, bytes) in [&b"{ not json"[..], b"", b"[1, 2]", b"{\"version\": 99}", b"{\"manual\": 7}"].into_iter().enumerate() {
            fs::write(&file, bytes).unwrap();
            let (overlay, error, path) = load(file.clone());
            let error = error.unwrap_or_default();
            assert!(overlay == Overlay::default() && error.contains("couldn't be read") && error.contains("games.bad.json"), "{n}: {error}");
            assert_eq!((path, fs::read(root.join("games.bad.json")).unwrap()), (Some(file.clone()), bytes.to_vec()), "{n}");
            assert!(!file.exists(), "{n}");
            assert_eq!(fs::read_dir(&root).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("games.bad")).count(), n + 1, "the ones kept before are still there");
        }
        // a file that can't be moved is left alone, and nothing is saved over it
        fs::create_dir_all(file.join("in the way")).unwrap();
        let _ = fs::remove_file(root.join("games.bad.json"));
        fs::create_dir_all(root.join("games.bad.json/full")).unwrap();
        let (_, error, path) = load(file.clone());
        assert!(path.is_none() && error.unwrap().contains("nothing is saved until Cinder is restarted"));
        // odd entries are dropped or tamed
        let full = if cfg!(windows) { r"C:\games\c" } else { "/games/c" };
        let odd = serde_json::json!({"version": 1, "manual": [{"id": "", "name": "No id", "dir": full}, {"id": "a", "name": "Relative", "dir": "x"}, {"id": "b", "name": " ", "dir": full}, {"id": "c", "name": "y".repeat(300), "dir": full, "unknown": 1}], "names": {"steam:1": "  Spaced  ", "steam:2": ""}, "links": [{"path": "relative", "id": "c"}, {"path": full, "id": ""}], "later": true});
        let o = parse(odd.to_string().as_bytes()).unwrap();
        assert_eq!((o.manual.len(), o.manual[0].name.len(), o.links.len()), (1, MAX_NAME, 0));
        assert_eq!(o.names.into_iter().collect::<Vec<_>>(), [("steam:1".to_string(), "Spaced".to_string())]);
        let _ = fs::remove_dir_all(&root);
    }

    /// The cover formats Steam's library cache holds (JPEG, PNG) decode with the `image` crate's `jpeg` and `png`
    /// features. Both pictures are made here: no file from a real PC.
    #[test]
    fn cover_formats_decode() {
        use image::{ExtendedColorType, ImageEncoder, ImageFormat};
        let rgb = [200u8, 40, 40].repeat(64); // an 8×8 red square
        let (mut jpeg, mut png) = (Vec::new(), Vec::new());
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).write_image(&rgb, 8, 8, ExtendedColorType::Rgb8).unwrap();
        image::codecs::png::PngEncoder::new(&mut png).write_image(&rgb, 8, 8, ExtendedColorType::Rgb8).unwrap();
        for (bytes, format) in [(jpeg, ImageFormat::Jpeg), (png, ImageFormat::Png)] {
            assert_eq!(image::guess_format(&bytes).unwrap(), format);
            let img = image::load_from_memory(&bytes).unwrap().to_rgb8();
            assert_eq!(img.dimensions(), (8, 8), "{format:?}");
            // JPEG rounds colors a little
            let p = img.get_pixel(4, 4).0;
            assert!(p[0].abs_diff(200) < 12 && p[1].abs_diff(40) < 12 && p[2].abs_diff(40) < 12, "{format:?}: {p:?}");
        }
    }

    /// Reads the real launchers under `CINDER_LIVE_HOME` and prints counts only: no name, id or path.
    /// `CINDER_LIVE_HOME=/home/you cargo test --release live_library -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_library() {
        let home = PathBuf::from(std::env::var_os("CINDER_LIVE_HOME").expect("set CINDER_LIVE_HOME to the home folder to read"));
        let env = Env::fake(&home);
        let started = std::time::Instant::now();
        let (found, status, watch, _) = scan_all(&env);
        println!("scan took {:.0} ms, watching {} files", started.elapsed().as_secs_f64() * 1000.0, watch.len());
        for s in &status {
            println!("{}: {} ({} games)", s.name, match &s.state { State::NotInstalled => "not installed", State::Found => "found", State::Failed(_) => "couldn't be read" }, s.found);
        }
        let mut lib = Library { found, mounts: mount_points(&fs::read_to_string("/proc/self/mounts").unwrap_or_default()), ..Default::default() };
        lib.rebuild();
        let drives: BTreeSet<usize> = lib.games.iter().map(|g| g.drive.len()).collect();
        let covers: Vec<_> = lib.games.iter().filter_map(|g| g.art.as_ref()).collect();
        let decoded: Vec<[usize; 2]> = covers.iter().filter_map(|p| art::decode(p, false)).map(|i| i.resolution()).collect();
        println!("{} entries, {} with a cover file, {} covers decode (sizes {:?}), {} drives (label lengths {drives:?})", lib.games.len(), covers.len(), decoded.len(), decoded, drives.len());
        // every entry answers for a program inside its own folder, and for nothing above it
        for g in &lib.games {
            assert_eq!(lib.by_path(&g.dir.join("bin").join("x")).map(|x| &x.id), Some(&g.id));
            assert!(g.dir.parent().is_none_or(|p| lib.by_path(p).is_none()));
        }
    }
}
