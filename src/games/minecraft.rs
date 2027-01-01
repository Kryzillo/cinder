//! The Minecraft launcher: Java Edition, on Windows (from the Microsoft Store or the older installer) and on Linux (its
//! packages, and the Flatpak). The game runs in the Java the launcher brings, so that folder is the game's: the launcher
//! alone isn't playing. Its Windows-only games (Minecraft for Windows, Dungeons, Legends) are the Xbox app's to list.
//! Only folders are looked at: files beside them hold the account's sign-in.
//! shortcut: a game set to another Java in the launcher isn't seen, and what else runs on the launcher's Java counts as
//! the game (a mod installer, another launcher's game, on Linux a server): telling them apart takes the program's
//! arguments, which hold a sign-in token. An older launcher in a folder the user picked isn't found, and an Xbox games
//! folder by another name has no picture; read the installer's registry key and `.GamingRoot` if testers miss either.

use super::start::{self, Start};
use super::{Env, Game, Scan, Source, State};
use std::path::PathBuf;

/// Below the launcher's folders on Windows: the Store's package keeps its files here.
const PACKAGE: [&str; 5] = ["Packages", "Microsoft.4297127D64EC6_8wekyb3d8bbwe", "LocalCache", "Local", "runtime"];

/// A server's or a tool's Java, by the program's name: on Windows the launcher starts the game with javaw.
pub fn console(name: &str) -> bool {
    cfg!(windows) && name.eq_ignore_ascii_case("java")
}

/// The game under `data` (each a `.minecraft`), run by the Java in one of `javas` (with what starts that one's launcher), with the first of `logos` there is.
fn found(data: Vec<PathBuf>, javas: Vec<(PathBuf, Option<Start>)>, logos: Vec<PathBuf>) -> Scan {
    let mut scan = Scan::default();
    let mut installed = false;
    for versions in data.iter().map(|d| d.join("versions")) {
        for version in std::fs::read_dir(&versions).into_iter().flatten().flatten().map(|v| v.path()).filter(|v| v.is_dir()) {
            // the game itself comes after its description: the launcher writes that one for a version it only looked at
            installed |= version.file_name().is_some_and(|n| version.join(format!("{}.jar", n.to_string_lossy())).is_file());
            scan.watch.push(version);
        }
        scan.watch.push(versions);
    }
    if installed || data.iter().any(|d| d.join("launcher_profiles.json").is_file()) {
        scan.state = State::Found;
    }
    let art = logos.into_iter().find(|l| l.is_file());
    let game = |(dir, start): &(PathBuf, Option<Start>)| Game { start: start.clone(), id: "minecraft:java".into(), name: "Minecraft: Java Edition".into(), source: Source::Minecraft, dir: dir.clone(), art: art.clone(), ..Default::default() };
    if installed {
        scan.games = javas.iter().filter(|j| j.0.is_dir()).map(game).collect();
    }
    scan.watch.extend(javas.into_iter().map(|j| j.0));
    scan
}

pub fn scan(env: &Env) -> Scan {
    let data = env.config.join(".minecraft");
    let store = Start::App("Microsoft.4297127D64EC6_8wekyb3d8bbwe!Minecraft".into());
    let mut javas = vec![(PACKAGE.iter().fold(env.local_data.clone(), |p, piece| p.join(piece)), Some(store))];
    if let Some(programs) = std::env::var_os("ProgramFiles(x86)").filter(|_| env.system).map(PathBuf::from) {
        javas.extend(["Minecraft Launcher", "Minecraft"].map(|d| programs.join(d)).map(|d| (d.join("runtime"), Some(Start::Program(d.join("MinecraftLauncher.exe"), String::new())))));
    }
    javas.push((data.join("runtime"), None));
    let drives = if env.system { super::xbox::drives() } else { vec![env.home.clone()] };
    let logos = drives.iter().map(|d| d.join("XboxGames").join("Minecraft Launcher").join("Content").join("SmallLogo.altform-unplated_targetsize-256.png")).collect();
    found(vec![data], javas, logos)
}

pub fn scan_linux(env: &Env) -> Scan {
    let data = vec![env.home.join(".minecraft"), env.home.join(".var/app/com.mojang.Minecraft/.minecraft")];
    let starts = [Start::Program("minecraft-launcher".into(), String::new()), start::flatpak("com.mojang.Minecraft")];
    let javas = data.iter().map(|d| d.join("runtime")).zip(starts.map(Some)).collect();
    let system = env.system.then(|| PathBuf::from("/var/lib/flatpak"));
    let icon = "app/com.mojang.Minecraft/current/active/files/share/app-info/icons/flatpak/128x128@2/com.mojang.Minecraft.png";
    let mut logos: Vec<PathBuf> = [env.home.join(".local/share/flatpak")].into_iter().chain(system).map(|d| d.join(icon)).collect();
    logos.extend(data.iter().map(|d| d.join("launcher/icons/minecraft256.png")));
    found(data, javas, logos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};
    use std::path::Path;

    #[test]
    fn java_edition_is_there_once_its_launcher_downloaded_it() {
        let tmp = scratch("minecraft");
        let env = Env::fake(&tmp);
        let flatpak = env.home.join(".var").join("app").join("com.mojang.Minecraft").join(".minecraft");
        let package = env.local_data.join("Packages").join("Microsoft.4297127D64EC6_8wekyb3d8bbwe").join("LocalCache").join("Local").join("runtime");
        for (scan, data, java) in [(scan as fn(&Env) -> Scan, env.config.join(".minecraft"), package), (scan_linux, flatpak.clone(), flatpak.join("runtime"))] {
            assert_eq!((scan(&env).state, scan(&env).games.len()), (State::NotInstalled, 0));
            // the launcher was opened, and wrote what a version is made of: nothing to play yet
            put(&data.join("launcher_profiles.json"), "{}");
            let version = data.join("versions").join("26.4.1");
            put(&version.join("26.4.1.json"), "{}");
            put(&java.join("java-runtime-epsilon").join("release"), "x");
            let early = scan(&env);
            assert_eq!((early.state, early.games.len()), (State::Found, 0));
            assert!(early.watch.contains(&version), "the game landing there is seen");
            put(&version.join("26.4.1.jar"), "x");
            let games = scan(&env).games;
            assert_eq!(games.iter().map(|g| (g.id.as_str(), g.dir.as_path(), g.art.as_deref())).collect::<Vec<_>>(), [("minecraft:java", java.as_path(), None)]);
            // its Java is the game; the launcher and its files aren't
            let lib = crate::games::demo(games, Vec::new());
            let is = |p: &Path| lib.by_path(p).is_some();
            // added by hand before Cinder knew it, by the folder around its Java: still one entry, and still that one
            let mut own = crate::games::demo(scan(&env).games, Vec::new());
            own.overlay.manual = vec![crate::games::Manual { id: "manual:mine".into(), name: "Mine".into(), dir: java.parent().unwrap().into(), ..Default::default() }];
            own.rebuild();
            assert_eq!(own.games.iter().map(|g| (g.id.as_str(), g.source)).collect::<Vec<_>>(), [("manual:mine", Source::Minecraft)]);
            assert!(is(&java.join("java-runtime-epsilon").join("bin").join("java")));
            assert!(!is(&data.join("launcher").join("minecraft-launcher")) && !is(&tmp.join("XboxGames").join("Minecraft Launcher").join("Content").join("Minecraft.exe")));
        }
        let logo = env.home.join("XboxGames").join("Minecraft Launcher").join("Content").join("SmallLogo.altform-unplated_targetsize-256.png");
        put(&logo, "x");
        assert_eq!(scan(&env).games[0].art, Some(logo));
        let icon = flatpak.join("launcher").join("icons").join("minecraft256.png");
        put(&icon, "x");
        assert_eq!(scan_linux(&env).games[0].art.as_deref().map(crate::games::canonical), Some(crate::games::canonical(&icon)));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
