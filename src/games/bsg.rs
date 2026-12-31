//! The Battlestate Games launcher on Windows: Escape from Tarkov and Arena, from the uninstall entries it writes (HKLM,
//! the 32-bit view). Its own settings file isn't read: that one holds the account's sign-in. A copy from Steam is Steam's.

use super::{Env, Game, Scan, Source, State};
use std::path::PathBuf;

/// The games among the entries (key, install folder). The launcher writes an entry when a download starts, so a game is
/// there once its program is.
fn scan_records(records: Vec<(String, String)>) -> Scan {
    let mut scan = Scan::default();
    for (key, dir) in records {
        let dir = PathBuf::from(dir.trim().trim_matches('"'));
        let Some(branch) = key.to_lowercase().strip_prefix("escapefromtarkov").map(|b| b.trim_matches([' ', '_', '-']).to_string()) else { continue };
        if !dir.is_absolute() {
            continue;
        }
        let (name, program) = match branch.as_str() {
            "" => ("Escape from Tarkov".to_string(), "EscapeFromTarkov.exe"),
            "arena" => ("Escape from Tarkov: Arena".to_string(), "EscapeFromTarkovArena.exe"),
            // a test server, installed beside the game
            other => (format!("Escape from Tarkov ({other})"), "EscapeFromTarkov.exe"),
        };
        let exe = dir.join(program);
        scan.state = State::Found;
        scan.watch.push(exe.clone());
        if exe.is_file() {
            scan.games.push(Game { id: format!("bsg:{}", key.to_lowercase()), name, source: Source::Battlestate, dir, exe: Some(exe), ..Default::default() });
        }
    }
    scan
}

#[cfg(windows)]
fn records() -> Result<Vec<(String, String)>, String> {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let list = super::reg::open32(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall").map_err(|e| format!("Windows wouldn't open its list of installed programs (error {e})"))?;
    let entries = list.iter().flat_map(|l| l.subkeys().into_iter().filter(|k| k.to_lowercase().starts_with("escapefromtarkov")).filter_map(|k| Some((l.string(&k, "InstallLocation")?, k))));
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
        let quoted = format!("\"{}\"", at("Arena").display());
        let scan = scan_records(vec![entry("EscapeFromTarkov", "EFT"), ("EscapeFromTarkovArena".into(), quoted), entry("EscapeFromTarkov-ETS", "ETS"), ("EscapeFromTarkov_x".into(), String::new()), entry("Example", "EFT")]);
        assert_eq!(scan.state, State::Found);
        assert_eq!(scan.games.iter().map(|g| (g.id.as_str(), g.name.as_str(), g.dir.clone())).collect::<Vec<_>>(), [
            ("bsg:escapefromtarkov", "Escape from Tarkov", at("EFT")),
            ("bsg:escapefromtarkovarena", "Escape from Tarkov: Arena", at("Arena")),
            ("bsg:escapefromtarkov-ets", "Escape from Tarkov (ets)", at("ETS")),
        ]);
        // an entry of a download that isn't done: no game yet, and its program is watched for
        let early = scan_records(vec![entry("EscapeFromTarkov", "Later")]);
        assert_eq!((early.games.len(), early.watch), (0, vec![at("Later").join("EscapeFromTarkov.exe")]));
        assert_eq!(scan_records(Vec::new()).state, State::NotInstalled);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
