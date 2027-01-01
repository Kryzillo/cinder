//! The Epic Games launcher on Windows, the old one and the rebuilt one. The old one keeps one JSON file per installed
//! item in %ProgramData%\Epic\EpicGamesLauncher\Data\Manifests. The rebuilt one (0.139, installed per user) writes
//! none of those: its installs are the lines of %LOCALAPPDATA%\com.epicgames.eglv2\installations.jsonl, and their
//! names and kinds are in its catalog beside it. Both are read, since either may be on a PC. Add-ons, engine content
//! and other software are not games.
//!
//! A game's cover is the tall box picture its catalog entry names. The rebuilt launcher keeps a copy of some of them (seen for one game)
//! (images\<md5>.jpg), which is used where it is there. Any other is a file in Cinder's own folder that covers.rs
//! downloads, when the setting allows it: until then the tile shows the game's name.
//! Not checked against a real file: the old launcher's catalog (`catcache`), which no PC at hand had. The rebuilt
//! launcher's files were read on one real PC with one game installed.

use super::covers::{self, Want};
use super::{Env, Game, Scan, Source, State};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Nothing the launcher writes here is near this size (an item is a few KB).
const MAX_FILE: u64 = 4 << 20;
/// A catalog lists everything the account owns, at about 2 KB an item.
const MAX_CATALOG: u64 = 8 << 20;

/// The program a launcher names: its path is relative to the game's folder, with forward slashes.
fn program(dir: &Path, relative: &str) -> PathBuf {
    relative.split(['/', '\\']).fold(dir.to_path_buf(), |p, piece| p.join(piece))
}

/// Where a catalog item's cover is, if it names one: its tall box picture, else its tall offer picture. The
/// launcher's own copy in `images` when it is there. Otherwise a file in `folder`, Cinder's own, whether it has been
/// downloaded yet or not, and `wanted` gets its address: a missing file shows the game's name.
fn art(item: &Value, images: Option<&Path>, folder: &Path, wanted: &mut Vec<Want>) -> Option<PathBuf> {
    let all = item.get("keyImages")?.as_array()?;
    let picture = ["DieselGameBoxTall", "OfferImageTall"].iter().find_map(|kind| all.iter().find(|i| i["type"] == *kind))?;
    // a file's name is made of it: 32 hex digits, or it isn't used
    let md5 = picture["md5"].as_str().filter(|m| m.len() == 32 && m.bytes().all(|c| c.is_ascii_hexdigit())).map(str::to_ascii_lowercase);
    // (the address may end in .png: the launcher's copy is a JPEG named .jpg all the same)
    let own = images.zip(md5.as_ref()).map(|(dir, md5)| dir.join(format!("{md5}.jpg"))).filter(|f| f.is_file());
    if own.is_some() {
        return own;
    }
    // any program can write the catalog: only an address on Epic's own server is ever asked for
    let url = picture["url"].as_str().filter(|u| covers::allowed(u))?;
    let file = folder.join(format!("epic-{}.cover", md5.unwrap_or_else(|| format!("{:016x}", crate::drivekey::fnv1a(url.as_bytes())))));
    wanted.push(Want { url: url.into(), file: file.clone() });
    Some(file)
}

/// Base64 text back to bytes (the usual alphabet; padding and line breaks are passed over). None for anything else.
fn base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for &c in text {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        (acc, bits) = (acc << 6 | u32::from(six), bits + 6);
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// The old launcher's catalog, Data\Catalog\catcache.bin: by other projects' accounts, base64 text of a JSON list
/// of catalog items shaped like the rebuilt launcher's ("id", "keyImages"). Read for the covers' addresses only.
/// Not checked against a real file, so anything else in it is no catalog: those games show their names.
fn catcache(file: &Path) -> Vec<Value> {
    let list = super::read_small(file, MAX_CATALOG).and_then(|text| base64(&text)).and_then(|json| serde_json::from_slice(&json).ok());
    match list {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// The game one manifest describes, if it describes a game, and the id of its catalog item, if it names one.
/// `windows`: whether its folder is a Windows path.
fn item(text: &str, windows: bool) -> Option<(Game, Option<String>)> {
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
    let exe = text("LaunchExecutable").map(|e| program(&dir, e));
    Some((Game { id: format!("epic:{}", app.to_lowercase()), name, source: Source::Epic, dir, exe, start: super::start::epic(text("CatalogNamespace"), text("CatalogItemId"), app), ..Default::default() }, text("CatalogItemId").map(String::from)))
}

/// The old launcher's games: the manifests in its Data\Manifests.
fn old(env: &Env) -> Scan {
    let data = env.program_data.join("Epic").join("EpicGamesLauncher").join("Data");
    let manifests = &data.join("Manifests");
    let files = match std::fs::read_dir(manifests) {
        Ok(files) => files,
        // watched all the same: the launcher installed later is seen
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Scan { watch: vec![manifests.to_path_buf()], ..Default::default() },
        Err(e) => return Scan { state: State::Failed(format!("{} couldn't be listed ({e})", manifests.display())), ..Default::default() },
    };
    let mut scan = Scan { state: State::Found, watch: vec![manifests.to_path_buf()], ..Default::default() };
    let catalog = catcache(&data.join("Catalog").join("catcache.bin"));
    let mut unread = Vec::new();
    for file in files.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("item"))) {
        match super::read_small(&file, MAX_FILE) {
            Some(bytes) => match item(&String::from_utf8_lossy(&bytes), cfg!(windows)) {
                Some((mut g, id)) if g.dir.is_dir() => {
                    // this launcher keeps no covers on the PC, only where each is; the rebuilt one's copy, on a PC that
                    // has both, saves asking for it
                    g.art = id.and_then(|id| catalog.iter().find(|i| i["id"] == id)).and_then(|i| art(i, Some(&env.local_data.join("com.epicgames.eglv2").join("images")), &env.covers, &mut scan.covers));
                    scan.games.push(g);
                }
                // an install whose folder is gone is not installed; on a drive that isn't there now it is watched, so
                // it shows when it is
                Some((g, _)) => scan.watch.push(g.dir),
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

/// The installs the rebuilt launcher's list holds: one JSON object per line, where a later line replaces an earlier
/// one with the same "installationId". The first line is a header and names none; a line that isn't JSON (one the
/// launcher is still writing) is passed over.
fn installs(text: &str) -> Vec<Value> {
    let mut last = BTreeMap::new();
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        if let Some(id) = v.get("installationId").and_then(Value::as_str).map(String::from) {
            last.insert(id, v);
        }
    }
    last.into_values().collect()
}

/// The game one install of the rebuilt launcher describes, if it is a game and all of it is there. `entry`: its item
/// in the launcher's catalog, which has its name and kind; without one the folder names it, as in the old launcher
/// with no DisplayName. `windows`: whether its folder is a Windows path.
fn install(v: &Value, entry: Option<&Value>, windows: bool) -> Option<Game> {
    let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    // what the old launcher called AppName, so a game keeps its id (and its sessions) from one launcher to the other
    let (app, dir) = (text("artifactId")?, text("dir")?);
    // false while it downloads. And as with the manifests: any program can add a line, and looking at a network path
    // signs the user in to the computer it names, so only a folder on a lettered drive counts
    if v.get("complete").and_then(Value::as_bool) != Some(true) || (windows && crate::bench::win::letter(dir).is_none()) {
        return None;
    }
    let dir = PathBuf::from(dir);
    let of = |key: &str| entry.and_then(|e| e.get(key));
    let categories: Vec<&str> = of("categories").and_then(Value::as_array).map(|a| a.iter().filter_map(|c| c["path"].as_str()).collect()).unwrap_or_default();
    // the same rules as for a manifest, in the catalog's words
    let addon = categories.contains(&"addons") && !categories.contains(&"addons/launchable");
    let engine = categories.iter().any(|c| c.starts_with("engines") || c.starts_with("plugins")) || text("namespace") == Some("ue") || of("namespace").and_then(Value::as_str) == Some("ue") || app.starts_with("UE_");
    let software = !categories.is_empty() && !categories.contains(&"games");
    // an add-on names the game it belongs to
    let part = of("mainGameItem").is_some_and(|main| !main.is_null());
    if addon || engine || software || part {
        return None;
    }
    let title = of("title").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
    let name = title.map(String::from).or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))?;
    let exe = text("launchExecutable").map(|e| program(&dir, e));
    Some(Game { id: format!("epic:{}", app.to_lowercase()), name, source: Source::Epic, dir, exe, start: super::start::epic(text("namespace"), text("itemId"), app), ..Default::default() })
}

/// The rebuilt launcher's games: the installs in its list.
fn rebuilt(env: &Env) -> Scan {
    let dir = env.local_data.join("com.epicgames.eglv2");
    let list = dir.join("installations.jsonl");
    // watched all the same: the launcher installed later, or its first game, is seen
    let mut scan = Scan { watch: vec![list.clone()], ..Default::default() };
    let Some(bytes) = super::read_small(&list, MAX_FILE) else {
        // its folder without a list is the launcher with nothing installed
        scan.state = if list.exists() { State::Failed(format!("{} couldn't be read", list.display())) } else if dir.is_dir() { State::Found } else { State::NotInstalled };
        return scan;
    };
    scan.state = State::Found;
    // not watched: the launcher writes it again every half hour, and each time would be a scan for nothing. A catalog
    // that can't be read is none: the games are still listed, by their folders' names
    let catalog: Value = super::read_small(&dir.join("cache").join("prod").join("catalog-cache.json"), MAX_CATALOG).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let images = dir.join("images");
    for v in installs(&String::from_utf8_lossy(&bytes)) {
        let entry = v.get("itemId").and_then(Value::as_str).map(|id| &catalog["items"][id]["item"]).filter(|item| item.is_object());
        match install(&v, entry, cfg!(windows)) {
            Some(mut g) if g.dir.is_dir() => {
                g.art = entry.and_then(|item| art(item, Some(&images), &env.covers, &mut scan.covers));
                scan.games.push(g);
            }
            // as with a manifest: a folder that is gone may be on a drive that isn't there now
            Some(g) => scan.watch.push(g.dir),
            None => {}
        }
    }
    scan
}

/// Both launchers' games as one list. A game both name is listed once, and Epic Games counts as installed if either
/// launcher is.
pub fn scan(env: &Env) -> Scan {
    let (mut scan, new) = (old(env), rebuilt(env));
    for g in new.games {
        match scan.games.iter_mut().find(|x| x.id == g.id) {
            // the old launcher's entry stands, with the cover either of them knows
            Some(x) => x.art = x.art.take().or(g.art),
            None => scan.games.push(g),
        }
    }
    scan.watch.extend(new.watch);
    scan.covers.extend(new.covers);
    scan.state = match (scan.state, new.state) {
        (State::Failed(why), _) | (_, State::Failed(why)) => State::Failed(why),
        (State::NotInstalled, State::NotInstalled) => State::NotInstalled,
        _ => State::Found,
    };
    scan
}

#[cfg(test)]
pub(crate) mod tests {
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
        let (g, catalog_id) = item(&base.to_string(), cfg!(windows)).unwrap();
        assert_eq!(catalog_id.as_deref(), Some("ffeeddccbbaa99887766554433221100"));
        assert_eq!((g.id.as_str(), g.name.as_str(), g.source, g.dir.as_path()), ("epic:0a1b2c3d4e5f60718293a4b5c6d7e8f9", "Example Quest", Source::Epic, dir));
        assert_eq!(g.exe, Some(dir.join("Binaries").join("Win64").join("ExampleQuest.exe")));
        let with = |key: &str, value: Value| {
            let mut m = base.clone();
            m[key] = value;
            item(&m.to_string(), cfg!(windows)).map(|(g, _)| g)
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
        let list = env.local_data.join("com.epicgames.eglv2/installations.jsonl");
        let absent = scan(&env);
        assert_eq!((absent.state, absent.watch), (State::NotInstalled, vec![manifests.clone(), list.clone()]), "watched, so either launcher installed later is seen");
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
        assert_eq!((found.state.clone(), found.games.len(), found.games[0].name.as_str(), found.watch.clone()), (State::Found, 1, "Example Quest", vec![manifests.clone(), gone, list]), "a folder that isn't there may be on a drive that isn't: watched");
        // a manifest that can't be read is said by name; the rest still count
        fs::File::create(manifests.join("CCCC.item")).unwrap().set_len(MAX_FILE + 1).unwrap();
        let before = crate::games::tests::bytes_read();
        let failed = scan(&env);
        assert!(crate::games::tests::bytes_read() - before < MAX_FILE, "too large to be one: not read at all");
        assert!(matches!(&failed.state, State::Failed(why) if why.contains("CCCC.item couldn't be read")), "{:?}", failed.state);
        assert_eq!(failed.games.len(), 1);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn base64_text_is_read_back() {
        assert_eq!(base64(b"RXhhbXBsZSBRdWVzdA==").as_deref(), Some(&b"Example Quest"[..]));
        assert_eq!(base64(b"RXhhbXBsZSBLYXJ0").as_deref(), Some(&b"Example Kart"[..]), "no padding needed");
        assert_eq!(base64(b"AP/+\r\nAw==\n").as_deref(), Some(&[0u8, 255, 254, 3][..]), "every kind of character, over two lines");
        assert_eq!(base64(b"").as_deref(), Some(&[][..]));
        for junk in [&b"RXhh bXBs"[..], b"RXhh-bXBs", b"{\"id\": 1}", b"\xff\xfeR\0X\0"] {
            assert_eq!(base64(junk), None, "{junk:?}");
        }
    }

    /// A catalog item as both launchers describe one.
    fn entry(id: &str, title: &str, md5: &str, url: &str) -> Value {
        json!({
            "id": id, "namespace": "00112233445566778899aabbccddeeff", "title": title, "mainGameItem": null, "description": title,
            "keyImages": [
                {"type": "DieselGameBox", "url": "https://cdn1.epicgames.com/item/example/wide.png", "width": 2560, "height": 1440, "size": 900000, "md5": "99999999999999999999999999999999"},
                {"type": "DieselGameBoxTall", "url": url, "width": 1200, "height": 1600, "size": 800000, "md5": md5}
            ],
            "categories": [{"path": "games"}, {"path": "applications"}], "releaseInfo": [{"appId": "app", "platform": ["Windows"]}]
        })
    }

    /// One line of the rebuilt launcher's list.
    fn line(install: &str, app: &str, item: &str, dir: &Path, complete: bool) -> String {
        json!({"installationId": install, "complete": complete, "dir": dir, "platform": "Windows", "namespace": "00112233445566778899aabbccddeeff", "itemId": item, "artifactId": app, "version": "1.2.3", "launchCommand": "-example", "launchExecutable": "Game/Binaries/Win64/ExampleQuest.exe", "writtenAt": "2026-12-01T10:00:00Z"}).to_string()
    }

    const HEADER: &str = r#"{"version":1,"writtenAt":"2026-12-01T10:00:00Z","entries":0}"#;
    const MD5: &str = "0123456789abcdef0123456789abcdef";
    const URL: &str = "https://cdn1.epicgames.com/item/example/ExampleQuest_1200x1600.png";

    /// The rebuilt launcher under `env` with Example Quest installed in `dir`, its catalog entry naming a cover.
    pub fn rebuilt_with_a_game(env: &Env, dir: &Path) -> Want {
        let eglv2 = env.local_data.join("com.epicgames.eglv2");
        fs::create_dir_all(dir).unwrap();
        put(&eglv2.join("installations.jsonl"), format!("{HEADER}\n{}\n", line("i1", "QuestApp", "item-quest", dir, true)));
        put(&eglv2.join("cache/prod/catalog-cache.json"), json!({"items": {"item-quest": {"item": entry("item-quest", "Example Quest", MD5, URL), "cachedAt": "2026-12-01T10:00:00Z"}}, "schemaVersion": "1", "locale": "en-US"}).to_string());
        Want { url: URL.into(), file: env.covers.join(format!("epic-{MD5}.cover")) }
    }

    #[test]
    fn an_install_of_the_rebuilt_launcher_is_a_game_or_it_is_not() {
        let dir = Path::new(if cfg!(windows) { r"D:\Epic\ExampleQuest" } else { "/mnt/epic/ExampleQuest" });
        let base: Value = serde_json::from_str(&line("i1", "0A1b2c3d4e5f60718293a4b5c6d7e8f9", "item-quest", dir, true)).unwrap();
        let catalog = entry("item-quest", " Example Quest ", MD5, URL);
        let g = install(&base, Some(&catalog), cfg!(windows)).unwrap();
        // the id the old launcher's manifest gives the same game
        assert_eq!((g.id.as_str(), g.name.as_str(), g.source, g.dir.as_path()), ("epic:0a1b2c3d4e5f60718293a4b5c6d7e8f9", "Example Quest", Source::Epic, dir));
        assert_eq!(g.exe, Some(dir.join("Game").join("Binaries").join("Win64").join("ExampleQuest.exe")));
        // not in the catalog (it is a cache): still a game, by its folder's name
        assert_eq!(install(&base, None, cfg!(windows)).map(|g| g.name), Some("ExampleQuest".into()));
        let with = |key: &str, value: Value| {
            let mut v = base.clone();
            v[key] = value;
            install(&v, Some(&catalog), cfg!(windows))
        };
        assert_eq!(with("launchExecutable", json!("")).map(|g| g.exe), Some(None));
        for (why, key, value) in [("still downloading", "complete", json!(false)), ("not said to be whole", "complete", Value::Null), ("no id", "artifactId", json!("")), ("no folder", "dir", Value::Null), ("the engine, by its namespace", "namespace", json!("ue")), ("the engine, by name", "artifactId", json!("UE_5.4"))] {
            assert_eq!(with(key, value), None, "{why}");
        }
        let filed = |key: &str, value: Value| {
            let mut c = catalog.clone();
            c[key] = value;
            install(&base, Some(&c), cfg!(windows))
        };
        assert_eq!(filed("title", json!("")).map(|g| g.name), Some("ExampleQuest".into()), "no title: the folder's name");
        assert!(filed("categories", json!([])).is_some(), "no categories at all says nothing either way");
        assert!(filed("categories", json!([{"path": "games"}, {"path": "addons"}, {"path": "addons/launchable"}])).is_some(), "an add-on that runs on its own is listed");
        for (why, key, value) in [
            ("the engine", "categories", json!([{"path": "engines"}, {"path": "engines/ue5"}])),
            ("the engine, by its catalog namespace", "namespace", json!("ue")),
            ("engine content", "categories", json!([{"path": "plugins"}, {"path": "plugins/engine"}])),
            ("other software", "categories", json!([{"path": "public"}, {"path": "applications"}])),
            ("an add-on", "categories", json!([{"path": "games"}, {"path": "addons"}])),
            ("an add-on, by the game it names", "mainGameItem", json!({"id": "item-main"})),
        ] {
            assert_eq!(filed(key, value), None, "{why}");
        }
        // on Windows only a folder on a lettered drive, as with a manifest
        let on_windows = |dir: &str| {
            let mut v = base.clone();
            v["dir"] = json!(dir);
            install(&v, Some(&catalog), true).is_some()
        };
        assert!(on_windows(r"D:\Epic\ExampleQuest") && on_windows("d:/Epic/ExampleQuest"));
        for network in [r"\\server\share\ExampleQuest", "//server/share/ExampleQuest", r"\\?\UNC\server\share\ExampleQuest"] {
            assert!(!on_windows(network), "{network}");
        }
    }

    #[test]
    fn the_rebuilt_launchers_list_is_scanned() {
        let tmp = scratch("epic-rebuilt");
        let env = Env::fake(&tmp);
        let eglv2 = env.local_data.join("com.epicgames.eglv2");
        let list = eglv2.join("installations.jsonl");
        fs::create_dir_all(&eglv2).unwrap();
        let none = scan(&env);
        assert_eq!((none.state, none.games.len()), (State::Found, 0), "the launcher with nothing installed, and no old launcher");
        let games = tmp.join("Epic Games");
        let (quest, kart, rogue, gone, editor) = (games.join("ExampleQuest"), games.join("ExampleKart"), games.join("ExampleRogue"), games.join("Removed"), games.join("ExampleEditor"));
        for dir in [&quest, &kart, &rogue, &editor] {
            fs::create_dir_all(dir).unwrap();
        }
        // a game is written twice: while it downloads, and when it is whole. Example Kart is still downloading, Example
        // Rogue was whole and is being updated (the later line counts), and the last line is being written right now
        let lines = [
            HEADER.to_string(),
            line("i1", "QuestApp", "item-quest", &quest, false),
            line("i2", "KartApp", "item-kart", &kart, false),
            line("i1", "QuestApp", "item-quest", &quest, true),
            line("i3", "RogueApp", "item-rogue", &rogue, true),
            line("i4", "GoneApp", "item-gone", &gone, true),
            line("i5", "EditorApp", "item-editor", &editor, true),
            line("i6", "UncatalogedApp", "item-unknown", &rogue, true),
            line("i3", "RogueApp", "item-rogue", &rogue, false),
            r#"{"installationId":"i1","complete":fal"#.to_string(),
        ];
        put(&list, lines.join("\n"));
        let mut editor_item = entry("item-editor", "Example Editor", MD5, URL);
        editor_item["categories"] = json!([{"path": "engines"}, {"path": "engines/ue5"}]);
        let item = |v: Value| json!({"item": v, "expiresAt": "2026-12-01T10:30:00Z", "cachedAt": "2026-12-01T10:00:00Z"});
        let in_launcher = "abcdefabcdefabcdefabcdefabcdef12";
        let catalog = json!({"schemaVersion": "1", "locale": "en-US", "items": {
            "item-quest": item(entry("item-quest", "Example Quest", in_launcher, "https://cdn1.epicgames.com/item/example/quest.png")),
            "item-kart": item(entry("item-kart", "Example Kart", MD5, URL)),
            "item-rogue": item(entry("item-rogue", "Example Rogue", MD5, URL)),
            "item-editor": item(editor_item),
        }});
        put(&eglv2.join("cache/prod/catalog-cache.json"), catalog.to_string());
        // the launcher's own copy of Example Quest's cover
        put(&eglv2.join("images").join(format!("{in_launcher}.jpg")), crate::games::covers::tests::picture());
        let found = scan(&env);
        let names: Vec<&str> = found.games.iter().map(|g| g.name.as_str()).collect();
        assert_eq!((found.state.clone(), names), (State::Found, vec!["Example Quest", "ExampleRogue"]), "the whole installs that are games; one the catalog doesn't know goes by its folder");
        assert_eq!(found.games[0].id, "epic:questapp");
        assert_eq!(found.games[0].art, Some(eglv2.join("images").join(format!("{in_launcher}.jpg"))), "the launcher's own copy: nothing to download");
        assert_eq!((found.games[1].art.clone(), found.covers.clone()), (None, vec![]), "no catalog entry, no cover");
        assert_eq!(found.watch[1..], [list.clone(), gone], "the list, and a folder that may be on a drive that isn't there; never the catalog");
        // Example Rogue's update ends: its cover isn't on the PC, so it is a file of Cinder's own, and wanted
        put(&list, format!("{}\n{}", lines.join("\n"), line("i3", "RogueApp", "item-rogue", &rogue, true)));
        let found = scan(&env);
        let rogue_game = found.games.iter().find(|g| g.name == "Example Rogue").expect("listed once whole");
        let file = env.covers.join(format!("epic-{MD5}.cover"));
        assert_eq!(rogue_game.art, Some(file.clone()), "named whether it is there yet or not: until then the tile shows the name");
        assert_eq!(found.covers, [Want { url: URL.into(), file }]);
        // a list that is too large to be one isn't read
        fs::File::create(&list).unwrap().set_len(MAX_FILE + 1).unwrap();
        let failed = scan(&env);
        assert!(matches!(&failed.state, State::Failed(why) if why.contains("installations.jsonl couldn't be read")) && failed.games.is_empty(), "{:?}", failed.state);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_catalog_item_names_its_cover_or_none() {
        let tmp = scratch("epic-art");
        let (images, folder) = (tmp.join("images"), tmp.join("covers"));
        let look = |item: &Value, images: Option<&Path>| {
            let mut wanted = Vec::new();
            (art(item, images, &folder, &mut wanted), wanted)
        };
        let item = entry("item-quest", "Example Quest", "0123456789ABCDEF0123456789abcdef", URL);
        let file = folder.join(format!("epic-{MD5}.cover"));
        assert_eq!(look(&item, Some(&images)), (Some(file.clone()), vec![Want { url: URL.into(), file: file.clone() }]), "the tall picture, not the wide one");
        assert_eq!(look(&item, None).0, Some(file.clone()), "with no pictures folder to look in");
        put(&images.join(format!("{MD5}.jpg")), "a picture");
        assert_eq!(look(&item, Some(&images)), (Some(images.join(format!("{MD5}.jpg"))), vec![]));
        let with = |change: &dyn Fn(&mut Value)| {
            let mut item = entry("item-quest", "Example Quest", MD5, URL);
            change(&mut item["keyImages"][1]);
            look(&item, None)
        };
        // a checksum that isn't one never becomes a file's name: the address names the file
        for md5 in [json!("..\\..\\evil"), json!("0123456789abcdef0123456789abcdeg"), json!("0123"), Value::Null] {
            let (art, wanted) = with(&|i| i["md5"] = md5.clone());
            let name = art.unwrap().file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.len() == "epic-.cover".len() + 16 && name[5..21].bytes().all(|c| c.is_ascii_hexdigit()) && wanted.len() == 1, "{md5}: {name}");
        }
        // an address that isn't Epic's is no cover at all
        for url in [json!("https://example.net/cover.png"), json!("http://cdn1.epicgames.com/cover.png"), json!("https://cdn1.epicgames.com@example.net/cover.png"), json!(7), Value::Null] {
            assert_eq!(with(&|i| i["url"] = url.clone()), (None, vec![]), "{url}");
        }
        assert_eq!(with(&|i| i["type"] = json!("OfferImageTall")).0, Some(file.clone()), "the tall offer picture, where there is no tall box");
        assert_eq!(with(&|i| i["type"] = json!("Thumbnail")), (None, vec![]));
        for odd in [json!({}), json!({"keyImages": 7}), json!({"keyImages": [7, "x", null]}), json!([]), Value::Null] {
            assert_eq!(look(&odd, Some(&images)), (None, vec![]), "{odd}");
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn both_launchers_are_one_list_and_the_old_ones_covers_come_from_its_catalog() {
        let tmp = scratch("epic-both");
        let env = Env::fake(&tmp);
        let data = env.program_data.join("Epic/EpicGamesLauncher/Data");
        let (quest, kart) = (tmp.join("Epic Games/ExampleQuest"), tmp.join("Epic Games/ExampleKart"));
        fs::create_dir_all(&kart).unwrap();
        // Example Quest is in both launchers' files (the old one was replaced by the rebuilt one); Example Kart only in
        // the old one's
        let want = rebuilt_with_a_game(&env, &quest);
        put(&data.join("Manifests/A.item"), manifest("QUESTAPP", "Example Quest (old)", &quest).to_string());
        let mut kart_manifest = manifest("kartapp", "Example Kart", &kart);
        kart_manifest["CatalogItemId"] = json!("item-kart");
        put(&data.join("Manifests/B.item"), kart_manifest.to_string());
        // (a folder's files come in no order)
        let by = |found: &Scan, id: &str| found.games.iter().find(|g| g.id == id).cloned().unwrap();
        let found = scan(&env);
        assert_eq!((found.state.clone(), found.games.len(), by(&found, "epic:questapp").name.as_str(), by(&found, "epic:kartapp").name.as_str()), (State::Found, 2, "Example Quest (old)", "Example Kart"), "one entry for the game both name");
        assert_eq!((by(&found, "epic:questapp").art, by(&found, "epic:kartapp").art, found.covers.clone()), (Some(want.file.clone()), None, vec![want.clone()]), "the rebuilt launcher knows the one's cover; without the old launcher's catalog the other has none");
        // the old launcher's catalog: base64 of a list of items
        let kart_url = "https://cdn2.epicgames.com/offer/example-kart/tall.jpg";
        let catalog = json!([entry("item-other", "Example Other", MD5, URL), entry("item-kart", "Example Kart", "not a checksum", kart_url)]).to_string();
        // (encoded by hand: the scanner only decodes)
        const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let encoded: String = catalog.as_bytes().chunks(3).flat_map(|c| {
            let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
            (0..4).map(move |i| if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
        }).collect();
        assert_eq!(base64(encoded.as_bytes()).as_deref(), Some(catalog.as_bytes()));
        put(&data.join("Catalog/catcache.bin"), &encoded);
        let found = scan(&env);
        let file = env.covers.join(format!("epic-{:016x}.cover", crate::drivekey::fnv1a(kart_url.as_bytes())));
        assert_eq!(by(&found, "epic:kartapp").art, Some(file.clone()), "no checksum to name the file by: the address names it");
        assert_eq!(found.covers, [Want { url: kart_url.into(), file }, want.clone()]);
        // a catalog in another form is no catalog: the games are listed all the same
        for junk in [&b"not base64 at all {"[..], b"e30=", b""] {
            put(&data.join("Catalog/catcache.bin"), junk);
            let found = scan(&env);
            assert_eq!((found.state.clone(), found.games.len(), found.covers.clone()), (State::Found, 2, vec![want.clone()]), "{junk:?}");
        }
        // without the old launcher's entry the rebuilt one's stands, with its name and cover
        fs::remove_file(data.join("Manifests/A.item")).unwrap();
        let found = scan(&env);
        let quest_game = by(&found, "epic:questapp");
        assert_eq!((quest_game.name.as_str(), quest_game.art.clone(), found.covers.clone()), ("Example Quest", Some(want.file.clone()), vec![want]));
        // one launcher's files that can't be read are said; the other's games still count
        fs::File::create(data.join("Manifests/C.item")).unwrap().set_len(MAX_FILE + 1).unwrap();
        let failed = scan(&env);
        assert!(matches!(&failed.state, State::Failed(why) if why.contains("C.item couldn't be read")) && failed.games.len() == 2, "{:?}", failed.state);
        let _ = fs::remove_dir_all(&tmp);
    }
}
