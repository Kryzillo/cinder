//! Heroic and Legendary on Linux: Epic games (Legendary's installed.json, which Heroic keeps a copy of its own of)
//! and GOG games (Heroic's gog_store/installed.json, with the titles from its library cache).

use super::start::{self, Start};
use super::{Env, Game, Scan, Source, State};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Nothing these launchers write is near this size.
const MAX_FILE: u64 = 16 << 20;

/// A JSON file; `Ok(None)` when it isn't there.
fn json(path: &Path) -> Result<Option<Value>, String> {
    let said = |e: String| format!("{} couldn't be read ({e})", path.display());
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(said(e.to_string())),
        Ok(m) if m.len() > MAX_FILE => Err(said(format!("it is {} MB, far larger than the launcher writes", m.len() >> 20))),
        Ok(_) => std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())).map(Some).map_err(said),
    }
}

/// The Epic games in a Legendary installed.json: an object of installs by app name. DLC is not a game of its own.
fn epic(file: &Value, start: impl Fn(&str) -> Option<Start>) -> Vec<Game> {
    let installs = file.as_object().into_iter().flat_map(|o| o.iter());
    let game = |(app, v): (&String, &Value)| {
        let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let dir = PathBuf::from(text("install_path")?);
        if v.get("is_dlc").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        // the same id the Epic launcher's own records give on Windows
        let app = text("app_name").unwrap_or(app);
        let id = format!("epic:{}", app.to_lowercase());
        let name = text("title").map(String::from).or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))?;
        Some(Game { id, name, source: Source::Epic, exe: text("executable").map(|e| dir.join(e)), dir, start: start(app), ..Default::default() })
    };
    installs.filter_map(game).collect()
}

/// The GOG games in Heroic's installed list. It has no titles: they come from Heroic's library cache, and a game
/// the cache doesn't know goes by its folder's name.
fn gog(installed: &Value, library: Option<&Value>, flatpak: bool) -> Vec<Game> {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let title = |app: &str| library?.get("games")?.as_array()?.iter().find(|g| g.get("app_name").and_then(Value::as_str) == Some(app)).and_then(|g| text(g, "title"));
    let game = |v: &Value| {
        let (app, dir) = (text(v, "appName")?, PathBuf::from(text(v, "install_path")?));
        if v.get("is_dlc").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let name = title(&app).or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))?;
        Some(Game { id: format!("gog:{app}"), name, source: Source::Gog, exe: text(v, "executable").map(|e| dir.join(e)), dir, start: start::heroic(&app, "gog", flatpak), ..Default::default() })
    };
    installed.get("installed").and_then(Value::as_array).into_iter().flatten().filter_map(game).collect()
}

/// Reads the launcher files that exist among `files` into `scan`: installed games whose folder is still there.
fn read(scan: &mut Scan, file: &Path, games: impl FnOnce(&Value) -> Vec<Game>) {
    // watched whether or not it is there: the launcher writes it with its first install
    scan.watch.push(file.to_path_buf());
    match json(file) {
        Ok(None) => {}
        Ok(Some(v)) => {
            for g in games(&v) {
                if !g.dir.is_dir() {
                    // on a drive that isn't there now: watched, so it shows when it is
                    scan.watch.push(g.dir);
                } else if !scan.games.iter().any(|x| x.id == g.id) {
                    scan.games.push(g);
                }
            }
            if scan.state == State::NotInstalled {
                scan.state = State::Found;
            }
        }
        Err(e) => scan.state = State::Failed(e),
    }
}

/// Heroic, as installed by the distribution or its own package, and as a Flatpak.
pub fn scan(env: &Env) -> Scan {
    let mut scan = Scan::default();
    for (config, flatpak) in [(env.config.join("heroic"), false), (env.home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"), true)] {
        let before = scan.games.len();
        read(&mut scan, &config.join("legendaryConfig").join("legendary").join("installed.json"), |v| epic(v, |app| start::heroic(app, "legendary", flatpak)));
        let library = json(&config.join("store_cache").join("gog_library.json")).ok().flatten();
        read(&mut scan, &config.join("gog_store").join("installed.json"), |v| gog(v, library.as_ref(), flatpak));
        // the covers Heroic keeps for the shortcuts it makes, by the game's own name there. Watched: they come a little
        // after the lists name the game.
        // shortcut: none for GOG games that bring an icon file of their own, which Heroic then uses; read the address in its
        // library cache if testers miss them
        let icons = config.join("icons");
        let covers: Vec<PathBuf> = std::fs::read_dir(&icons).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jpg" || e == "png")).collect();
        for g in &mut scan.games[before..] {
            g.art = g.id.split_once(':').and_then(|(_, app)| covers.iter().find(|p| p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(app)))).cloned();
        }
        scan.watch.push(icons);
        // Heroic without a game installed has written neither list yet
        if scan.state == State::NotInstalled && config.join("config.json").is_file() {
            scan.state = State::Found;
        }
    }
    scan
}

/// Legendary on its own.
pub fn scan_legendary(env: &Env) -> Scan {
    let mut scan = Scan::default();
    read(&mut scan, &env.config.join("legendary").join("installed.json"), |v| epic(v, start::legendary));
    if scan.state == State::NotInstalled && env.config.join("legendary").join("config.ini").is_file() {
        scan.state = State::Found;
    }
    scan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};
    use serde_json::json;
    use std::fs;

    #[test]
    fn heroic_and_legendary_installs() {
        let tmp = scratch("heroic");
        let env = Env::fake(&tmp.join("home/alex"));
        assert_eq!((scan(&env).state, scan_legendary(&env).state), (State::NotInstalled, State::NotInstalled));
        let games = env.home.join("Games/Heroic");
        for folder in ["ExampleQuest", "Example Rogue", "Example Tactics", "Example Native"] {
            fs::create_dir_all(games.join(folder)).unwrap();
        }
        let dir = |folder: &str| games.join(folder).to_string_lossy().into_owned();
        let heroic = env.config.join("heroic");
        // Heroic is there but nothing is installed through it yet
        put(&heroic.join("config.json"), "{}");
        let empty = scan(&env);
        assert_eq!((empty.state, empty.games.len()), (State::Found, 0));
        // the lists it hasn't written yet are watched, so its first install is seen
        assert!(empty.watch.contains(&heroic.join("legendaryConfig/legendary/installed.json")) && empty.watch.contains(&heroic.join("gog_store/installed.json")), "{:?}", empty.watch);
        assert_eq!(scan_legendary(&env).watch, [env.config.join("legendary/installed.json")]);

        let legendary = json!({
            "0a1b2c3d4e5f60718293a4b5c6d7e8f9": {"app_name": "0A1B2C3D4E5F60718293A4B5C6D7E8F9", "install_path": dir("ExampleQuest"), "title": "Example Quest", "executable": "Binaries/Win64/ExampleQuest.exe", "is_dlc": false, "platform": "Windows", "install_size": 15000000000u64},
            "dlc0": {"app_name": "dlc0", "install_path": dir("ExampleQuest"), "title": "Example Quest: More", "is_dlc": true},
            "gone": {"app_name": "gone", "install_path": dir("Example Removed"), "title": "Example Removed"},
            "untitled": {"app_name": "untitled", "install_path": dir("Example Rogue"), "title": ""},
            "nowhere": {"app_name": "nowhere", "title": "Example Nowhere"},
            "odd": 7
        });
        put(&heroic.join("legendaryConfig/legendary/installed.json"), legendary.to_string());
        put(&heroic.join("gog_store/installed.json"), json!({"installed": [
            {"appName": "1234567890", "install_path": dir("Example Tactics"), "executable": "", "platform": "windows", "is_dlc": false},
            {"appName": "1234567891", "install_path": dir("Example Native"), "executable": "start.sh", "platform": "linux"},
            {"appName": "1234567892", "install_path": dir("Example Tactics"), "is_dlc": true},
            {"install_path": dir("Example Tactics")}
        ]}).to_string());
        put(&heroic.join("store_cache/gog_library.json"), json!({"games": [{"app_name": "1234567890", "title": "Example Tactics: Gold"}, {"app_name": "5", "title": "Example Other"}], "__timestamp": {"games": "x"}}).to_string());
        // Heroic's own cover of one of them, named as Heroic writes the game (the id here is in small letters)
        put(&heroic.join("icons/0A1B2C3D4E5F60718293A4B5C6D7E8F9.jpg"), "x");
        put(&heroic.join("icons/untitled.svg"), "x");
        let found = scan(&env);
        assert_eq!(found.games.iter().filter_map(|g| Some((g.name.as_str(), g.art.clone()?))).collect::<Vec<_>>(), [("Example Quest", heroic.join("icons/0A1B2C3D4E5F60718293A4B5C6D7E8F9.jpg"))]);
        assert!(found.watch.contains(&heroic.join("icons")), "a cover that comes later is seen");
        let mut got: Vec<(&str, &str, Source)> = found.games.iter().map(|g| (g.id.as_str(), g.name.as_str(), g.source)).collect();
        got.sort();
        assert_eq!(got, [
            ("epic:0a1b2c3d4e5f60718293a4b5c6d7e8f9", "Example Quest", Source::Epic),
            ("epic:untitled", "Example Rogue", Source::Epic),
            ("gog:1234567890", "Example Tactics: Gold", Source::Gog),
            ("gog:1234567891", "Example Native", Source::Gog),
        ]);
        assert_eq!(found.state, State::Found);
        let quest = found.games.iter().find(|g| g.name == "Example Quest").unwrap();
        assert_eq!((quest.dir.clone(), quest.exe.clone()), (games.join("ExampleQuest"), Some(games.join("ExampleQuest").join("Binaries/Win64/ExampleQuest.exe"))));
        assert_eq!(found.games.iter().find(|g| g.id == "gog:1234567890").unwrap().exe, None, "no program named");
        assert_eq!(found.watch.len(), 7, "both lists and the covers of both Heroics, and the folder that isn't there");
        assert!(found.watch.contains(&games.join("Example Removed")), "it may be on a drive that isn't there now: {:?}", found.watch);

        // Legendary on its own keeps the same file elsewhere; the Flatpak Heroic keeps its own under ~/.var
        put(&env.config.join("legendary/installed.json"), json!({"solo": {"app_name": "solo", "install_path": dir("Example Rogue"), "title": "Example Rogue"}}).to_string());
        let solo = scan_legendary(&env);
        assert_eq!((solo.state, solo.games.len(), solo.games[0].id.as_str()), (State::Found, 1, "epic:solo"));
        put(&env.home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic/legendaryConfig/legendary/installed.json"), json!({"flat": {"app_name": "flat", "install_path": dir("Example Native"), "title": "Example Flat"}, "untitled": {"app_name": "untitled", "install_path": dir("Example Rogue"), "title": "Example Rogue again"}}).to_string());
        let both = scan(&env);
        assert_eq!(both.games.len(), 5, "the same game in both Heroics is listed once");
        assert!(both.games.iter().any(|g| g.id == "epic:flat") && !both.games.iter().any(|g| g.name == "Example Rogue again"));

        // a list that can't be read is said, and the other list is still read
        put(&heroic.join("legendaryConfig/legendary/installed.json"), "{ cut off");
        let failed = scan(&env);
        assert!(matches!(&failed.state, State::Failed(why) if why.contains("installed.json couldn't be read")), "{:?}", failed.state);
        assert!(failed.games.iter().any(|g| g.id == "gog:1234567890"));
        let _ = fs::remove_dir_all(&tmp);
    }
}
