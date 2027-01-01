//! GOG Galaxy on Windows: one registry key per installed product (HKLM, the 32-bit view, `GOG.com\Games\<id>`),
//! and the `goggame-<id>.info` file in each install folder, which says what is DLC and which program starts the game.

use super::start::Start;
use super::{Env, Game, Scan, Source, State};
use serde_json::Value;
use std::path::PathBuf;

/// One product's registry key.
#[derive(Clone, Debug, Default)]
pub struct Record {
    pub id: String,
    pub name: Option<String>,
    pub path: Option<String>,
    /// The main program's full path.
    pub exe: Option<String>,
    /// The product this one is DLC for.
    pub depends_on: Option<String>,
}

/// What an install's `goggame-<id>.info` says: DLC (it names another product as its root, or starts nothing), or a
/// game with its name and, where a primary task names a file, its program with its arguments and the folder it runs in, both relative to
/// the install's.
#[derive(Debug, PartialEq)]
enum Info {
    Dlc,
    Game(Option<String>, Option<(String, String, Option<String>)>),
}

fn info(text: &str, id: &str) -> Option<Info> {
    let v: Value = serde_json::from_str(text).ok()?;
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let tasks = v.get("playTasks").and_then(Value::as_array);
    if text(&v, "rootGameId").is_some_and(|root| root != id) || tasks.is_some_and(|t| t.is_empty()) {
        return Some(Info::Dlc);
    }
    let primary = tasks.into_iter().flatten().find(|t| t.get("isPrimary").and_then(Value::as_bool) == Some(true));
    Some(Info::Game(text(&v, "name"), primary.and_then(|t| Some((text(t, "path")?, text(t, "arguments").unwrap_or_default(), text(t, "workingDir"))))))
}

/// The games among the registry's products.
pub fn scan_records(records: Vec<Record>) -> Scan {
    let mut scan = Scan { state: State::Found, ..Default::default() };
    for r in records {
        let Some(dir) = r.path.as_deref().map(PathBuf::from) else { continue };
        if r.depends_on.is_some() || !r.id.chars().all(|c| c.is_ascii_digit()) || r.id.is_empty() {
            continue;
        }
        if !dir.is_dir() {
            // on a drive that isn't there now: watched, so it shows when it is
            scan.watch.push(dir);
            continue;
        }
        let file = dir.join(format!("goggame-{}.info", r.id));
        let inside = |path: &str| path.split(['/', '\\']).fold(dir.clone(), |p, piece| p.join(piece));
        let (name, program) = match super::read_small(&file, 4 << 20).and_then(|b| info(&String::from_utf8_lossy(&b), &r.id)) {
            Some(Info::Dlc) => continue,
            Some(Info::Game(name, program)) => (name, program.map(|(e, args, cwd)| (inside(&e), args, cwd.map(|d| inside(&d)).filter(|d| d.is_dir())))),
            // no file to say more: the registry's own word
            None => (None, None),
        };
        // (a game in DOSBox is what its arguments say)
        let start = program.clone().map(|(e, args, cwd)| match cwd {
            Some(cwd) => Start::In(cwd, e, args),
            None => Start::Program(e, args),
        });
        let exe = program.map(|p| p.0).or_else(|| r.exe.as_deref().map(PathBuf::from).filter(|e| e.is_file()));
        let Some(name) = r.name.or(name).or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned())) else { continue };
        scan.watch.push(dir.clone());
        scan.games.push(Game { id: format!("gog:{}", r.id), name, source: Source::Gog, dir, exe, start, ..Default::default() });
    }
    scan
}

/// The products in the registry; `Ok(None)` when GOG's key isn't there.
#[cfg(windows)]
fn records() -> Result<Option<Vec<Record>>, String> {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let Some(games) = super::reg::open32(HKEY_LOCAL_MACHINE, r"SOFTWARE\GOG.com\Games").map_err(|e| format!("Windows wouldn't open GOG's list of installed games (error {e})"))? else { return Ok(None) };
    let record = |id: String| Record { name: games.string(&id, "gameName"), path: games.string(&id, "path"), exe: games.string(&id, "exe"), depends_on: games.string(&id, "dependsOn"), id };
    Ok(Some(games.subkeys().into_iter().map(record).collect()))
}

#[cfg(not(windows))]
fn records() -> Result<Option<Vec<Record>>, String> {
    Ok(None)
}

pub fn scan(env: &Env) -> Scan {
    match if env.system { records() } else { Ok(None) } {
        Ok(Some(records)) => scan_records(records),
        Ok(None) => Scan::default(),
        Err(e) => Scan { state: State::Failed(e), ..Default::default() },
    }
}

/// What changes when GOG installs or removes a game: the registry has no file whose date could be watched, so the
/// worker compares this between scans.
pub fn stamp(env: &Env) -> Vec<(String, Option<String>)> {
    let records = if env.system { records().ok().flatten() } else { None };
    records.into_iter().flatten().map(|r| (r.id, r.path)).collect()
}

/// `scan_records` for tests elsewhere, by what a registry key would hold.
#[cfg(test)]
pub fn record(id: &str, name: &str, dir: &std::path::Path) -> Record {
    Record { id: id.into(), name: Some(name.into()), path: Some(dir.to_string_lossy().into_owned()), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};
    use serde_json::json;

    #[test]
    fn the_info_file_tells_games_from_dlc() {
        let game = json!({
            "buildId": "55555555555555555", "clientId": "44444444444444444", "gameId": "1234567890", "language": "English", "languages": ["en-US"], "name": "Example Quest",
            "playTasks": [
                {"category": "launcher", "languages": ["*"], "name": "Settings", "path": "Launcher.exe", "type": "FileTask"},
                {"category": "game", "isPrimary": true, "languages": ["*"], "name": "Example Quest", "path": "bin\\ExampleQuest.exe", "arguments": "-conf \"a b\"", "workingDir": "bin", "type": "FileTask"},
                {"category": "document", "link": "http://example.invalid/manual", "name": "Manual", "type": "URLTask"}
            ],
            "rootGameId": "1234567890", "version": 1
        });
        assert_eq!(info(&game.to_string(), "1234567890"), Some(Info::Game(Some("Example Quest".into()), Some(("bin\\ExampleQuest.exe".into(), "-conf \"a b\"".into(), Some("bin".into()))))));
        assert_eq!(info(&json!({"gameId": "1234567891", "rootGameId": "1234567890", "name": "Example Quest: More", "playTasks": []}).to_string(), "1234567891"), Some(Info::Dlc));
        assert_eq!(info(&json!({"gameId": "1234567891", "name": "Starts nothing", "playTasks": []}).to_string(), "1234567891"), Some(Info::Dlc));
        // a primary task that opens a link names no program; a file without tasks says nothing about them
        assert_eq!(info(&json!({"name": "Example Link", "playTasks": [{"isPrimary": true, "link": "http://example.invalid", "type": "URLTask"}]}).to_string(), "5"), Some(Info::Game(Some("Example Link".into()), None)));
        assert_eq!(info("{}", "5"), Some(Info::Game(None, None)));
        assert_eq!((info("", "5"), info("{ cut", "5")), (None, None));
    }

    #[test]
    fn registry_products_become_games() {
        let tmp = scratch("gog");
        let dir = |name: &str| {
            let d = tmp.join(name);
            std::fs::create_dir_all(d.join("bin")).unwrap();
            d
        };
        let (quest, rogue, bare) = (dir("Example Quest"), dir("Example Rogue"), dir("Example Bare"));
        put(&quest.join("goggame-1234567890.info"), json!({"gameId": "1234567890", "rootGameId": "1234567890", "name": "Example Quest (info)", "playTasks": [{"isPrimary": true, "path": "bin\\ExampleQuest.exe", "workingDir": "bin", "type": "FileTask"}]}).to_string());
        put(&quest.join("goggame-1234567891.info"), json!({"gameId": "1234567891", "rootGameId": "1234567890", "name": "Example Quest: More"}).to_string());
        put(&rogue.join("goggame-1234567892.info"), json!({"gameId": "1234567892", "name": "Example Rogue", "playTasks": [{"isPrimary": true, "path": "rogue.exe"}]}).to_string());
        put(&bare.join("bare.exe"), "");
        let records = vec![
            record("1234567890", "Example Quest", &quest),
            // DLC, by its own file and by the registry
            record("1234567891", "Example Quest: More", &quest),
            Record { depends_on: Some("1234567890".into()), ..record("1234567893", "Example Quest: Even More", &quest) },
            // no name in the registry: the file's
            Record { name: None, ..record("1234567892", "", &rogue) },
            // no file: the registry's program, when it is there
            Record { exe: Some(bare.join("bare.exe").to_string_lossy().into_owned()), ..record("1234567894", "Example Bare", &bare) },
            Record { exe: Some(bare.join("gone.exe").to_string_lossy().into_owned()), ..record("1234567895", "Example Bare Two", &bare) },
            // not installs: a folder that's gone, a key that isn't a product id, a key without a path
            record("1234567896", "Example Gone", &tmp.join("gone")),
            record("GOGPACKEXAMPLE", "Example Bundle", &quest),
            Record { path: None, ..record("1234567897", "Example Nowhere", &quest) },
        ];
        // an info file far too large to be one isn't read: the registry's word stands
        std::fs::File::create(bare.join("goggame-1234567894.info")).unwrap().set_len((4 << 20) + 1).unwrap();
        let before = crate::games::tests::bytes_read();
        let found = scan_records(records);
        assert!(crate::games::tests::bytes_read() - before < 4 << 20);
        assert!(found.watch.contains(&tmp.join("gone")), "it may be on a drive that isn't there now: watched");
        let got: Vec<(&str, &str, Option<PathBuf>)> = found.games.iter().map(|g| (g.id.as_str(), g.name.as_str(), g.exe.clone())).collect();
        assert_eq!(got, [
            ("gog:1234567890", "Example Quest", Some(quest.join("bin").join("ExampleQuest.exe"))),
            ("gog:1234567892", "Example Rogue", Some(rogue.join("rogue.exe"))),
            ("gog:1234567894", "Example Bare", Some(bare.join("bare.exe"))),
            ("gog:1234567895", "Example Bare Two", None),
        ]);
        assert!(found.games.iter().all(|g| g.source == Source::Gog) && found.state == State::Found);
        // nothing of the real PC is read in tests
        assert_eq!(scan(&Env::fake(&tmp)).state, State::NotInstalled);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
