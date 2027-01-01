//! Roblox: its own app on Windows, also as the Microsoft Store and the Bloxstrap family install it, and Sober, which runs
//! it on Linux (a Flatpak). One library entry, whichever experience is played: the app is the only program there is.

use super::start::Start;
use super::{Env, Game, Scan, Source, State};
use std::path::PathBuf;

/// One entry for each of `dirs` with a player in it, all under one id: the library makes one game of them.
/// `installed` gives where its logo would be, and what starts it.
fn found(id: &str, dirs: Vec<PathBuf>, installed: impl Fn(&PathBuf) -> Option<(PathBuf, Start)>) -> Scan {
    let games: Vec<Game> = dirs.iter().filter_map(|d| Some((d, installed(d)?))).map(|(d, (logo, start))| Game { start: Some(start), id: id.into(), name: "Roblox".into(), source: Source::Roblox, dir: d.clone(), art: Some(logo).filter(|l| l.is_file()), ..Default::default() }).collect();
    let state = if games.is_empty() { State::NotInstalled } else { State::Found };
    // watched whether or not they are there: installing makes them
    Scan { games, state, watch: dirs, ..Default::default() }
}

/// Roblox Studio or its installer, by the program's name: they sit in the game's folder and aren't the game.
pub fn studio(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["robloxstudiobeta", "robloxstudioinstaller"].contains(&name.strip_suffix(".exe").unwrap_or(&name))
}

/// Each version has a folder of its own that an update replaces, so the game's folder is the one around them.
/// shortcut: a Bloxstrap installed in a folder the user picked isn't found; read its uninstall key if testers miss it.
pub fn scan(env: &Env) -> Scan {
    let roots = [r"Roblox\Versions", r"Packages\ROBLOXCORPORATION.ROBLOX_55nm5eh3cm0pr\LocalCache\Local\Roblox\Versions", r"Bloxstrap\Versions", r"Fishstrap\Versions", r"Froststrap\Versions", r"Voidstrap\RblxVersions"];
    let own = roots.map(|r| r.split('\\').fold(env.local_data.clone(), |p, piece| p.join(piece)));
    // where its installer puts it when run as administrator
    let system = std::env::var_os("ProgramFiles(x86)").filter(|_| env.system).map(|p| PathBuf::from(p).join("Roblox").join("Versions"));
    let versions = |d: &PathBuf| std::fs::read_dir(d).into_iter().flatten().flatten().map(|v| v.path()).collect::<Vec<_>>();
    let mut scan = found("roblox:player", own.into_iter().chain(system).collect(), |d| {
        let version = versions(d).into_iter().filter(|v| v.join("RobloxPlayerBeta.exe").is_file()).max_by_key(|v| v.metadata().and_then(|m| m.modified()).ok())?;
        // a Bloxstrap and its like start Roblox themselves, with the user's settings (2026: Bloxstrap's program became Corestrap.exe)
        let strap = d.parent().and_then(|p| [p.file_name()?.to_str()?, "Corestrap"].map(|n| p.join(format!("{n}.exe"))).into_iter().find(|e| e.is_file()));
        let start = strap.map_or_else(|| Start::Program(version.join("RobloxPlayerBeta.exe"), String::new()), |e| Start::Program(e, "-player".into()));
        Some((["content", "textures", "loading", "robloxTilt.png"].iter().fold(version, |p, piece| p.join(piece)), start))
    });
    // one entry, so one way to start it: a Bloxstrap rather than the plain app, else the newest
    let rank = |g: &Game| match &g.start {
        Some(Start::Program(e, args)) => Some((!args.is_empty(), e.parent()?.metadata().and_then(|m| m.modified()).ok())),
        _ => None,
    };
    let best = scan.games.iter().max_by_key(|g| rank(g)).and_then(|g| g.start.clone());
    scan.games.iter_mut().for_each(|g| g.start = best.clone());
    // a version being unpacked changes only its own folder's date
    let inner: Vec<PathBuf> = scan.watch.iter().flat_map(versions).collect();
    scan.watch.extend(inner);
    scan
}

/// Sober, installed for everybody or for this user. The process pass gives a Flatpak's programs their place in here.
pub fn scan_sober(env: &Env) -> Scan {
    let system = env.system.then(|| PathBuf::from("/var/lib/flatpak"));
    let dirs = [env.home.join(".local/share/flatpak")].into_iter().chain(system).map(|d| d.join("app/org.vinegarhq.Sober")).collect();
    found("roblox:sober", dirs, |d| {
        let files = d.join("current/active/files");
        files.join("bin/sober").is_file().then(|| (files.join("share/app-info/icons/flatpak/128x128@2/org.vinegarhq.Sober.png"), super::start::flatpak("org.vinegarhq.Sober")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};

    #[test]
    fn roblox_is_one_game_however_it_is_installed() {
        let tmp = scratch("roblox");
        let env = Env::fake(&tmp);
        for scan in [scan(&env), scan_sober(&env)] {
            assert_eq!((scan.state, scan.games.len()), (State::NotInstalled, 0));
            assert!(!scan.watch.is_empty(), "an install is seen");
        }
        // Studio alone isn't the game
        let versions = env.local_data.join("Roblox").join("Versions");
        put(&versions.join("version-1").join("RobloxStudioBeta.exe"), "x");
        let early = scan(&env);
        assert_eq!(early.state, State::NotInstalled);
        assert!(early.watch.contains(&versions.join("version-1")), "a player unpacked there later is seen");
        put(&versions.join("version-2").join("RobloxPlayerBeta.exe"), "x");
        let bloxstrap = env.local_data.join("Bloxstrap").join("Versions");
        put(&bloxstrap.join("version-2").join("RobloxPlayerBeta.exe"), "x");
        let logo = versions.join("version-2").join("content").join("textures").join("loading").join("robloxTilt.png");
        put(&logo, "x");
        let both = scan(&env);
        assert_eq!(both.games.iter().map(|g| g.art.clone()).collect::<Vec<_>>(), [Some(logo), None]);
        assert_eq!(both.games.iter().map(|g| (g.id.as_str(), g.dir.clone())).collect::<Vec<_>>(), [("roblox:player", versions.clone()), ("roblox:player", bloxstrap.clone())]);
        put(&env.local_data.join("Bloxstrap").join("Bloxstrap.exe"), "x");
        let strap = Some(Start::Program(env.local_data.join("Bloxstrap").join("Bloxstrap.exe"), "-player".into()));
        assert!(scan(&env).games.iter().all(|g| g.start == strap), "the one the user set up, also with the plain app there");
        // one game in the library, and a program of either folder is it, in a version that came after the scan too
        let lib = crate::games::demo(both.games, Vec::new());
        assert_eq!(lib.games.len(), 1);
        for dir in [&versions, &bloxstrap] {
            assert_eq!(lib.by_path(&dir.join("version-3").join("RobloxPlayerBeta.exe")).map(|g| g.name.as_str()), Some("Roblox"));
        }
        // one added by hand before Cinder knew Roblox stays that entry, whichever folder it is in; Studio stays its own
        let by_hand = |id: &str, dir: PathBuf, exe: &str| crate::games::Manual { id: id.into(), name: id.into(), exe: Some(dir.join(exe)), dir, ..Default::default() };
        let mut lib = lib;
        lib.overlay.manual = vec![by_hand("manual:player", bloxstrap.join("version-1"), "RobloxPlayerBeta.exe"), by_hand("manual:studio", versions.join("version-1"), "RobloxStudioBeta.exe")];
        lib.rebuild();
        assert_eq!(lib.games.iter().map(|g| (g.id.as_str(), g.source)).collect::<Vec<_>>(), [("manual:studio", Source::Manual), ("manual:player", Source::Roblox)]);
        assert_eq!(lib.by_path(&versions.join("version-1").join("RobloxStudioBeta.exe")).map(|g| g.id.as_str()), Some("manual:studio"));
        let sober = env.home.join(".local/share/flatpak/app/org.vinegarhq.Sober");
        put(&sober.join("current/active/files/bin/sober"), "x");
        assert_eq!(scan_sober(&env).games[0].art, None);
        let icon = sober.join("current/active/files/share/app-info/icons/flatpak/128x128@2/org.vinegarhq.Sober.png");
        put(&icon, "x");
        assert_eq!(scan_sober(&env).games[0].art, Some(icon));
        assert_eq!(scan_sober(&env).games.iter().map(|g| (g.id.as_str(), g.dir.clone())).collect::<Vec<_>>(), [("roblox:sober", sober)]);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
