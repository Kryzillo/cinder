//! The Epic Games launcher on Windows: one JSON file per installed item in
//! %ProgramData%\Epic\EpicGamesLauncher\Data\Manifests. Add-ons, engine content and other software are not games.

use super::{Env, Game, Scan, Source, State};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Nothing the launcher writes here is near this size (an item is a few KB).
const MAX_FILE: u64 = 4 << 20;

/// The game one manifest describes, if it describes a game. `windows`: whether its folder is a Windows path.
fn item(text: &str, windows: bool) -> Option<Game> {
    let v: Value = serde_json::from_str(text).ok()?;
    let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let list = |key: &str| v.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>()).unwrap_or_default();
    let (app, dir) = (text("AppName")?, text("InstallLocation")?);
    // any account on the PC can add a file here, and looking at a network path signs the user in to the computer it
    // names: only a folder on a lettered drive counts
    if windows && crate::bench::win::letter(dir).is_none() {
        return None;
    }
    let dir = PathBuf::from(dir);
    let (categories, kind) = (list("AppCategories"), text("TechnicalType").unwrap_or(""));
    let addon = categories.contains(&"addons") && !categories.contains(&"addons/launchable");
    let engine = categories.iter().any(|c| c.starts_with("plugins")) || kind.contains("plugins/engine") || list("CompatibleApps").iter().any(|a| a.starts_with("UE_")) || text("CatalogNamespace") == Some("ue") || app.starts_with("UE_");
    // the launcher files games under "games"; what it files only as software is not one
    let software = !categories.is_empty() && !categories.contains(&"games");
    // an add-on names the game it belongs to
    let part = text("MainGameAppName").is_some_and(|main| !main.eq_ignore_ascii_case(app));
    if addon || engine || software || part || v.get("bIsIncompleteInstall").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let name = text("DisplayName").map(String::from).or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))?;
    // the program's path is relative, with forward slashes
    let exe = text("LaunchExecutable").map(|e| e.split(['/', '\\']).fold(dir.clone(), |p, piece| p.join(piece)));
    Some(Game { id: format!("epic:{}", app.to_lowercase()), name, source: Source::Epic, dir, exe, ..Default::default() })
}

/// The games of the manifests in `manifests`.
pub fn scan_dir(manifests: &Path) -> Scan {
    let files = match std::fs::read_dir(manifests) {
        Ok(files) => files,
        // watched all the same: the launcher installed later is seen
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Scan { watch: vec![manifests.to_path_buf()], ..Default::default() },
        Err(e) => return Scan { state: State::Failed(format!("{} couldn't be listed ({e})", manifests.display())), ..Default::default() },
    };
    let mut scan = Scan { state: State::Found, watch: vec![manifests.to_path_buf()], ..Default::default() };
    let mut unread = Vec::new();
    for file in files.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("item"))) {
        match super::read_small(&file, MAX_FILE) {
            Some(bytes) => match item(&String::from_utf8_lossy(&bytes), cfg!(windows)) {
                Some(g) if g.dir.is_dir() => scan.games.push(g),
                // an install whose folder is gone is not installed; on a drive that isn't there now it is watched, so
                // it shows when it is
                Some(g) => scan.watch.push(g.dir),
                None => {}
            },
            None => unread.push(file),
        }
    }
    if let Some(first) = unread.first() {
        let more = if unread.len() > 1 { format!(", and {} more like it", unread.len() - 1) } else { String::new() };
        scan.state = State::Failed(format!("{} couldn't be read{more}", first.display()));
    }
    scan
}

pub fn scan(env: &Env) -> Scan {
    scan_dir(&env.program_data.join("Epic").join("EpicGamesLauncher").join("Data").join("Manifests"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};
    use serde_json::json;
    use std::fs;

    fn manifest(app: &str, name: &str, dir: &Path) -> Value {
        json!({
            "FormatVersion": 0, "bIsIncompleteInstall": false, "LaunchCommand": "", "LaunchExecutable": "Binaries/Win64/ExampleQuest.exe",
            "ManifestLocation": dir.join(".egstore"), "bIsApplication": true, "bIsExecutable": true, "bCanRunOffline": true, "AppName": app,
            "CatalogNamespace": "00112233445566778899aabbccddeeff", "CatalogItemId": "ffeeddccbbaa99887766554433221100",
            "AppCategories": ["public", "games", "applications"], "DisplayName": name, "InstallationGuid": "0123456789ABCDEF0123456789ABCDEF",
            "InstallLocation": dir, "InstallSize": 15000000000u64, "MainGameAppName": app, "MandatoryAppFolderName": "ExampleQuest", "TechnicalType": "games,applications"
        })
    }

    #[test]
    fn a_manifest_is_a_game_or_it_is_not() {
        let dir = Path::new(if cfg!(windows) { r"D:\Epic\ExampleQuest" } else { "/mnt/epic/ExampleQuest" });
        let base = manifest("0A1b2c3d4e5f60718293a4b5c6d7e8f9", "Example Quest", dir);
        let g = item(&base.to_string(), cfg!(windows)).unwrap();
        assert_eq!((g.id.as_str(), g.name.as_str(), g.source, g.dir.as_path()), ("epic:0a1b2c3d4e5f60718293a4b5c6d7e8f9", "Example Quest", Source::Epic, dir));
        assert_eq!(g.exe, Some(dir.join("Binaries").join("Win64").join("ExampleQuest.exe")));
        let with = |key: &str, value: Value| {
            let mut m = base.clone();
            m[key] = value;
            item(&m.to_string(), cfg!(windows))
        };
        // no name: the folder's; no program named: none
        assert_eq!(with("DisplayName", json!("")).map(|g| g.name), Some("ExampleQuest".into()));
        assert_eq!(with("LaunchExecutable", json!("")).map(|g| g.exe), Some(None));
        assert!(with("AppCategories", json!([])).is_some(), "no categories at all says nothing either way");
        for (why, key, value) in [
            ("an add-on", "AppCategories", json!(["public", "addons", "games"])),
            ("an add-on, by the game it names", "MainGameAppName", json!("another")),
            ("engine content", "AppCategories", json!(["public", "plugins", "plugins/engine"])),
            ("engine content, by what it fits", "CompatibleApps", json!(["UE_5.4"])),
            ("engine content, by its kind", "TechnicalType", json!("plugins/engine")),
            ("the engine itself", "CatalogNamespace", json!("ue")),
            ("the engine itself, by name", "AppName", json!("UE_5.4")),
            ("other software", "AppCategories", json!(["public", "applications"])),
            ("half installed", "bIsIncompleteInstall", json!(true)),
            ("no id", "AppName", json!("")),
            ("no folder", "InstallLocation", Value::Null),
        ] {
            assert_eq!(with(key, value), None, "{why}");
        }
        assert!(with("AppCategories", json!(["public", "games", "addons", "addons/launchable"])).is_some(), "an add-on that runs on its own is listed");
        // on Windows only a folder on a lettered drive: looking at a network path signs the user in to that computer
        let on_windows = |dir: &str| {
            let mut m = base.clone();
            m["InstallLocation"] = json!(dir);
            item(&m.to_string(), true).is_some()
        };
        assert!(on_windows(r"D:\Epic\ExampleQuest") && on_windows("d:/Epic/ExampleQuest"));
        for network in [r"\\server\share\ExampleQuest", "//server/share/ExampleQuest", r"\\?\UNC\server\share\ExampleQuest"] {
            assert!(!on_windows(network), "{network}");
        }
        for junk in ["", "[]", "{", "7", "{\"AppName\": 7}"] {
            assert_eq!(item(junk, cfg!(windows)), None, "{junk}");
        }
    }

    #[test]
    fn the_manifests_folder_is_scanned() {
        let tmp = scratch("epic");
        let env = Env::fake(&tmp);
        let manifests = env.program_data.join("Epic/EpicGamesLauncher/Data/Manifests");
        let absent = scan(&env);
        assert_eq!((absent.state, absent.watch), (State::NotInstalled, vec![manifests.clone()]), "watched, so the launcher installed later is seen");
        fs::create_dir_all(&manifests).unwrap();
        let none = scan(&env);
        assert_eq!((none.state, none.games.len()), (State::Found, 0), "the launcher with nothing installed");
        let (quest, gone) = (tmp.join("Epic Games/ExampleQuest"), tmp.join("Epic Games/Removed"));
        fs::create_dir_all(&quest).unwrap();
        put(&manifests.join("0123456789ABCDEF0123456789ABCDEF.item"), manifest("quest", "Example Quest", &quest).to_string());
        put(&manifests.join("AAAA.item"), manifest("gone", "Example Removed", &gone).to_string());
        put(&manifests.join("BBBB.item"), "{ cut off");
        put(&manifests.join("notes.txt"), manifest("notes", "Example Notes", &quest).to_string());
        let found = scan(&env);
        assert_eq!((found.state.clone(), found.games.len(), found.games[0].name.as_str(), found.watch.clone()), (State::Found, 1, "Example Quest", vec![manifests.clone(), gone]), "a folder that isn't there may be on a drive that isn't: watched");
        // a manifest that can't be read is said by name; the rest still count
        fs::File::create(manifests.join("CCCC.item")).unwrap().set_len(MAX_FILE + 1).unwrap();
        let before = crate::games::tests::bytes_read();
        let failed = scan(&env);
        assert!(crate::games::tests::bytes_read() - before < MAX_FILE, "too large to be one: not read at all");
        assert!(matches!(&failed.state, State::Failed(why) if why.contains("CCCC.item couldn't be read")), "{:?}", failed.state);
        assert_eq!(failed.games.len(), 1);
        let _ = fs::remove_dir_all(&tmp);
    }
}
