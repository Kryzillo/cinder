//! The Battlestate Games launcher on Windows: Escape from Tarkov and Arena, from the uninstall entries it writes (HKLM,
//! the 32-bit view). Its own settings file isn't read: that one holds the account's sign-in. A copy from Steam is Steam's.

use super::{Env, Game, Scan, Source, State};
use std::path::PathBuf;

/// The launcher's own entry: its installer's fixed id.
const LAUNCHER: &str = "{b0fda062-7581-4d67-b085-c4e7c358037f}_is1";

/// The games among the entries (key, install folder). The launcher writes an entry when a download starts, so a game is
/// there once its program is. A key is EscapeFromTarkov or EscapeFromTarkovArena, then which version of it: "_live" on
/// the PC this was checked on, nothing in what others wrote about it, or a test server's name.
fn scan_records(records: Vec<(String, String)>) -> Scan {
    let mut scan = Scan::default();
    let folder = |dir: &str| Some(PathBuf::from(dir.trim().trim_matches('"'))).filter(|d| d.is_absolute());
    // the launcher's own drawings of its games: neither has a cover
    let launcher = records.iter().find(|(key, _)| key.eq_ignore_ascii_case(LAUNCHER)).and_then(|(_, dir)| folder(dir));
    let drawings = launcher.as_ref().map(|d| d.join("Content").join("img"));
    // the games only run when the launcher starts them, and it takes no order to: Play opens it
    let start = launcher.map(|d| super::start::Start::Program(d.join("BsgLauncher.exe"), String::new()));
    for (key, dir) in records {
        let key = key.to_lowercase();
        let (Some(rest), Some(dir)) = (key.strip_prefix("escapefromtarkov"), folder(&dir)) else { continue };
        let (name, program, drawing, version) = match rest.strip_prefix("arena") {
            Some(version) => ("Escape from Tarkov: Arena", "EscapeFromTarkovArena.exe", "arena_art.jpg", version),
            None => ("Escape from Tarkov", "EscapeFromTarkov.exe", "main_art.jpg", rest),
        };
        let version = version.trim_matches([' ', '_', '-']);
        let (id, name) = match version {
            "" | "live" => (program.trim_end_matches(".exe").to_lowercase(), name.to_string()),
            test => (key.clone(), format!("{name} ({test})")),
        };
        let exe = dir.join(program);
        scan.state = State::Found;
        scan.watch.push(exe.clone());
        if exe.is_file() {
            let art = drawings.as_ref().map(|d| d.join(drawing)).filter(|f| f.is_file());
            scan.games.push(Game { id: format!("bsg:{id}"), name, source: Source::Battlestate, dir, exe: Some(exe), art, start: start.clone(), ..Default::default() });
        }
    }
    scan
}

#[cfg(windows)]
fn records() -> Result<Vec<(String, String)>, String> {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let list = super::reg::open32(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall").map_err(|e| format!("Windows wouldn't open its list of installed programs (error {e})"))?;
    let entries = list.iter().flat_map(|l| l.subkeys().into_iter().filter(|k| k.to_lowercase().starts_with("escapefromtarkov") || k.eq_ignore_ascii_case(LAUNCHER)).filter_map(|k| Some((l.string(&k, "InstallLocation")?, k))));
    Ok(entries.map(|(dir, k)| (k, dir)).collect())
}

#[cfg(not(windows))]
fn records() -> Result<Vec<(String, String)>, String> {
    Ok(Vec::new())
}

pub fn scan(env: &Env) -> Scan {
    match if env.system { records() } else { Ok(Vec::new()) } {
        Ok(records) => scan_records(records),
        Err(e) => Scan { state: State::Failed(e), ..Default::default() },
    }
}

/// What changes when the launcher installs or removes a game, as `gog::stamp`.
pub fn stamp(env: &Env) -> Vec<(String, String)> {
    if env.system { records().unwrap_or_default() } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};

    #[test]
    fn tarkov_and_arena_are_read_from_their_entries() {
        let tmp = scratch("bsg");
        let at = |name: &str| tmp.join(name);
        put(&at("EFT").join("EscapeFromTarkov.exe"), "x");
        put(&at("Arena").join("EscapeFromTarkovArena.exe"), "x");
        put(&at("ETS").join("EscapeFromTarkov.exe"), "x");
        let entry = |key: &str, dir: &str| (key.to_string(), at(dir).to_string_lossy().into_owned());
        put(&at("Launcher").join("Content").join("img").join("arena_art.jpg"), "x");
        let quoted = format!("\"{}\"", at("Arena").display());
        let scan = scan_records(vec![entry("EscapeFromTarkov", "EFT"), ("EscapeFromTarkovArena_live".into(), quoted), entry("EscapeFromTarkov-ETS", "ETS"), ("EscapeFromTarkov_x".into(), String::new()), entry("Example", "EFT"), entry("{B0FDA062-7581-4D67-B085-C4E7C358037F}_is1", "Launcher")]);
        assert_eq!(scan.state, State::Found);
        assert_eq!(scan.games.iter().map(|g| (g.id.as_str(), g.name.as_str(), g.dir.clone())).collect::<Vec<_>>(), [
            ("bsg:escapefromtarkov", "Escape from Tarkov", at("EFT")),
            ("bsg:escapefromtarkovarena", "Escape from Tarkov: Arena", at("Arena")),
            ("bsg:escapefromtarkov-ets", "Escape from Tarkov (ets)", at("ETS")),
        ]);
        assert_eq!(scan.games.iter().map(|g| g.art.is_some()).collect::<Vec<_>>(), [false, true, false]);
        // the same game under either form of its key
        for key in ["EscapeFromTarkov", "EscapeFromTarkov_live"] {
            assert_eq!(scan_records(vec![entry(key, "EFT")]).games[0].id, "bsg:escapefromtarkov");
        }
        // an entry of a download that isn't done: no game yet, and its program is watched for
        let early = scan_records(vec![entry("EscapeFromTarkov", "Later")]);
        assert_eq!((early.games.len(), early.watch), (0, vec![at("Later").join("EscapeFromTarkov.exe")]));
        assert_eq!(scan_records(Vec::new()).state, State::NotInstalled);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
