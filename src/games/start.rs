//! What starts a game, for the library's Play button: its launcher, asked the way the launcher's own shortcuts do, or
//! its program (games from GOG on Windows, Roblox's own app and games added by hand). Cinder passes on nothing else, and starts nothing by itself.

use super::{Game, Source};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    /// A launcher's own link.
    Link(String),
    /// Windows: an installed app, by its package family and its name in the package ("Family!App").
    App(String),
    /// A program and its arguments as one line (on Linux none of them holds a space).
    Program(PathBuf, String),
    /// Windows: the same, in a folder that isn't the program's own.
    In(PathBuf, PathBuf, String),
}

/// A launcher's name for a game, when it can go into a link or a command as it is: these names come from files.
fn plain(name: &str) -> Option<&str> {
    (!name.is_empty() && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))).then_some(name)
}

/// The Epic Games launcher: by the game's namespace, catalog item and name, or the name alone.
pub fn epic(space: Option<&str>, item: Option<&str>, app: &str) -> Option<Start> {
    let app = plain(app)?;
    let whole = match (space.and_then(plain), item.and_then(plain)) {
        (Some(space), Some(item)) => format!("{space}%3A{item}%3A{app}"),
        _ => app.to_string(),
    };
    Some(Start::Link(format!("com.epicgames.launcher://apps/{whole}?action=launch&silent=true")))
}

/// Heroic, told to run a game of `runner` ("legendary" for Epic Games, "gog"). `flatpak`: its Flatpak, which the desktop
/// may not know the links of.
pub fn heroic(app: &str, runner: &str, flatpak: bool) -> Option<Start> {
    let link = format!("heroic://launch?appName={}&runner={runner}", plain(app)?);
    Some(if flatpak { Start::Program("flatpak".into(), format!("run com.heroicgameslauncher.hgl --no-gui --no-sandbox {link}")) } else { Start::Link(link) })
}

pub fn legendary(app: &str) -> Option<Start> {
    Some(Start::Program("legendary".into(), format!("launch {}", plain(app)?)))
}

pub fn flatpak(app: &str) -> Start {
    Start::Program("flatpak".into(), format!("run {app}"))
}

/// A package's app. Windows names the family after the package and its publisher: the first 8 bytes of the publisher's
/// SHA-256, five bits to a letter.
pub fn package(name: &str, publisher: &str, app: &str) -> Option<Start> {
    let wide: Vec<u8> = publisher.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let bits = (u64::from_str_radix(&crate::update::sha256(&wide)[..16], 16).ok()? as u128) << 1;
    let hash: String = (0..13).rev().map(|n| b"0123456789abcdefghjkmnpqrstvwxyz"[(bits >> (n * 5)) as usize & 31] as char).collect();
    Some(Start::App(format!("{}_{hash}!{}", plain(name)?, plain(app)?)))
}

impl Game {
    /// What its Play button does; None when nothing Cinder read says how the game is started.
    pub fn starts(&self) -> Option<Start> {
        let steam = self.steam_app.filter(|_| self.source == Source::Steam).map(|app| Start::Link(format!("steam://rungameid/{app}")));
        // (a Windows program on Linux needs its launcher)
        let runs = |e: &&PathBuf| e.is_absolute() && (cfg!(windows) || !e.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")));
        // (any account can write these two's files: they may name a game to the launcher, not a program to run)
        let trusted = !matches!(self.source, Source::Epic | Source::Xbox);
        steam.or_else(|| self.start.clone()).or_else(|| self.exe.as_ref().filter(|_| trusted).filter(runs).map(|e| Start::Program(e.clone(), String::new())))
    }
}

/// The folder a program starts in: its own.
pub fn folder(program: &Path) -> Option<&Path> {
    program.parent().filter(|d| d.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_launcher_is_asked_in_its_own_way() {
        let link = |s: &str| Some(Start::Link(s.into()));
        assert_eq!(epic(Some("ab12"), Some("cd34"), "ExampleQuest"), link("com.epicgames.launcher://apps/ab12%3Acd34%3AExampleQuest?action=launch&silent=true"));
        assert_eq!(epic(None, Some("cd34"), "ExampleQuest"), link("com.epicgames.launcher://apps/ExampleQuest?action=launch&silent=true"));
        assert_eq!(heroic("ExampleQuest", "gog", false), link("heroic://launch?appName=ExampleQuest&runner=gog"));
        // the publisher of Microsoft's own packages, whose family everyone knows, and one more
        let microsoft = "CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US";
        assert_eq!(package("Microsoft.MinecraftUWP", microsoft, "Game"), Some(Start::App("Microsoft.MinecraftUWP_8wekyb3d8bbwe!Game".into())));
        assert_eq!(package("ROBLOXCorporation.RobloxGDK", "CN=6FEF9772-62F8-4C8B-8DE0-70F628846515", "Game"), Some(Start::App("ROBLOXCorporation.RobloxGDK_55nm5eh3cm0pr!Game".into())));
        // a name from a file that would say more than a name starts nothing
        for bad in ["", "a b", "a&b", "a/../b", "--x", "a\"b", "a%20b"] {
            assert_eq!((epic(None, None, bad), heroic(bad, "gog", true), legendary(bad), package(bad, microsoft, "Game")), (None, None, None, None), "{bad:?}");
        }
    }

    #[test]
    fn steam_then_the_launcher_then_the_program() {
        let program = |name: &str| std::env::temp_dir().join(name);
        let mut g = Game { source: Source::Manual, exe: Some(program("game")), ..Default::default() };
        assert_eq!(g.starts(), Some(Start::Program(program("game"), String::new())));
        g.exe = Some(program("game.EXE"));
        assert_eq!(g.starts().is_some(), cfg!(windows));
        for source in [Source::Epic, Source::Xbox] {
            let g = Game { source, exe: Some(program("game")), start: epic(None, None, "a b"), ..Default::default() };
            assert_eq!(g.starts(), None, "a file with a bad name for the launcher doesn't get its program run");
        }
        g.exe = None;
        assert_eq!(g.starts(), None, "only a folder is known");
        g.start = epic(None, None, "Quest");
        assert_eq!(g.starts(), g.start);
        (g.source, g.steam_app) = (Source::Steam, Some(1234560));
        assert_eq!(g.starts(), Some(Start::Link("steam://rungameid/1234560".into())));
    }
}
