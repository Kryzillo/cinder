//! The Xbox app on Windows: each drive's `.GamingRoot` file names the folder its games are installed in (XboxGames
//! unless the user chose another), and a game's folder holds a `MicrosoftGame.config`. A Store app without that file
//! is not a game.

use super::{Env, Game, Scan, Source, State};
use std::path::{Path, PathBuf};

/// The folders a drive's `.GamingRoot` names, relative to the drive: "RGBX", a count, then that many NUL-terminated
/// UTF-16 names. None when the file isn't one.
fn gaming_root(b: &[u8]) -> Option<Vec<String>> {
    let count = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    if b.get(..4)? != b"RGBX" || count > 64 {
        return None;
    }
    let units: Vec<u16> = b[8..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    let names: Vec<String> = units.split(|u| *u == 0).take(count).map(String::from_utf16_lossy).filter(|s| !s.is_empty()).collect();
    (names.len() == count).then_some(names)
}

/// The elements of an XML file with their attributes, in order: all `MicrosoftGame.config` is read for.
fn tags(xml: &str) -> Vec<(&str, Vec<(&str, String)>)> {
    let plain = |s: &str| s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let name_end = rest.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(rest.len());
        let (name, mut at) = (&rest[..name_end], &rest[name_end..]);
        let mut attrs = Vec::new();
        // name="value" pairs up to the tag's end
        loop {
            at = at.trim_start();
            let Some(eq) = at.find('=').filter(|eq| !at[..*eq].contains(['>', '<'])) else { break };
            let key = at[..eq].trim();
            let value = at[eq + 1..].trim_start();
            let Some(quote) = value.chars().next().filter(|q| matches!(q, '"' | '\'')) else { break };
            let Some(end) = value[1..].find(quote) else { break };
            attrs.push((key, plain(&value[1..1 + end])));
            at = &value[end + 2..];
        }
        if !name.is_empty() && !name.starts_with(['/', '?', '!']) {
            out.push((name, attrs));
        }
        rest = at;
    }
    out
}

/// What a `MicrosoftGame.config` says of its game.
#[derive(Debug, Default, PartialEq)]
struct Config {
    /// The package's name: the same across updates and reinstalls.
    identity: Option<String>,
    name: Option<String>,
    /// The program a PC starts, relative to the folder.
    exe: Option<String>,
    /// The logo files it names, largest first, relative to the folder.
    logos: Vec<String>,
}

fn config(xml: &str) -> Config {
    let mut c = Config::default();
    for (tag, attrs) in tags(xml) {
        let get = |key: &str| attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
        match tag {
            "Identity" => c.identity = c.identity.or(get("Name")),
            "ShellVisuals" => {
                // a name that points into the package's resources can't be read from here
                c.name = get("DefaultDisplayName").filter(|n| !n.starts_with("ms-resource:"));
                c.logos = ["Square480x480Logo", "Square150x150Logo", "StoreLogo"].iter().filter_map(|k| get(k)).collect();
            }
            // a console's program is listed beside the PC's
            "Executable" if c.exe.is_none() && get("TargetDeviceFamily").is_none_or(|f| f.eq_ignore_ascii_case("PC")) => c.exe = get("Name").filter(|n| n.to_lowercase().ends_with(".exe")),
            _ => {}
        }
    }
    c
}

/// A config file as text: UTF-8, or UTF-16 with its mark.
fn text(b: &[u8]) -> String {
    match b {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()),
        _ => String::from_utf8_lossy(b).trim_start_matches('\u{feff}').to_string(),
    }
}

/// What starts the game, from its package's `appxmanifest.xml`: Windows starts it as the Start menu does.
fn app(xml: &str) -> Option<super::start::Start> {
    let tags = tags(xml);
    let of = |tag: &str, key: &str| tags.iter().find(|t| t.0 == tag)?.1.iter().find(|a| a.0 == key).map(|a| a.1.as_str());
    super::start::package(of("Identity", "Name")?, of("Identity", "Publisher")?, of("Application", "Id")?)
}

/// The game in one folder of a games folder: the Xbox app puts a game's files in `<Title>\Content`.
fn game(title: &Path) -> Option<Game> {
    let dir = [title.join("Content"), title.to_path_buf()].into_iter().find(|d| d.join("MicrosoftGame.config").is_file())?;
    let file = dir.join("MicrosoftGame.config");
    let c = config(&text(&super::read_small(&file, 1 << 20)?));
    // the Minecraft launcher comes as a game of its own: minecraft.rs has what it starts
    if c.identity.as_deref().is_some_and(|i| i.eq_ignore_ascii_case("Microsoft.4297127D64EC6")) {
        return None;
    }
    let folder = title.file_name()?.to_string_lossy().into_owned();
    let join = |rel: &str| rel.split(['/', '\\']).fold(dir.clone(), |p, piece| p.join(piece));
    // only the plain file: the scaled variants beside it go by other names
    let art = c.logos.iter().map(|l| join(l)).find(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")));
    let exe = c.exe.as_deref().map(join);
    let start = super::read_small(&dir.join("appxmanifest.xml"), 1 << 20).and_then(|b| app(&text(&b)));
    Some(Game { start, id: format!("xbox:{}", c.identity.unwrap_or_else(|| folder.clone()).to_lowercase()), name: c.name.unwrap_or(folder), source: Source::Xbox, dir, exe, art, ..Default::default() })
}

/// The games on these drives.
pub fn scan_drives(drives: &[PathBuf]) -> Scan {
    let mut scan = Scan::default();
    for drive in drives {
        let marker = drive.join(".GamingRoot");
        scan.watch.push(marker.clone());
        // the app's file is under 100 bytes: one far larger is not read at all
        let huge = std::fs::metadata(&marker).is_ok_and(|m| m.len() > 64 << 10);
        let folders = match if huge { Ok(Vec::new()) } else { std::fs::read(&marker) } {
            Ok(bytes) => match gaming_root(&bytes) {
                Some(names) => names,
                None => {
                    scan.state = State::Failed(format!("{} isn't in the form the Xbox app writes", marker.display()));
                    continue;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            // the drive itself can't be opened (locked, or in another system's format): that says nothing about the
            // Xbox app
            Err(_) if std::fs::read_dir(drive).is_err() => continue,
            Err(e) => {
                scan.state = State::Failed(format!("{} couldn't be read ({e})", marker.display()));
                continue;
            }
        };
        if scan.state == State::NotInstalled {
            scan.state = State::Found;
        }
        for folder in folders.iter().map(|f| f.split(['/', '\\']).filter(|p| !p.is_empty() && *p != "..").fold(drive.clone(), |p, piece| p.join(piece))) {
            let Ok(titles) = std::fs::read_dir(&folder) else { continue };
            scan.watch.push(folder);
            scan.games.extend(titles.flatten().map(|e| e.path()).filter(|p| p.is_dir()).filter_map(|p| game(&p)));
        }
    }
    scan
}

/// The roots of the drives fixed in this PC ("C:\").
#[cfg(windows)]
pub fn drives() -> Vec<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    // SAFETY: no arguments; the answer is a bit per letter
    let mask = unsafe { GetLogicalDrives() };
    // SAFETY: a NUL-terminated root path. 3 is DRIVE_FIXED: network and removable drives are never woken
    let fixed = |root: &String| unsafe { GetDriveTypeW(crate::sys::wide(root).as_ptr()) == 3 };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:\\", (b'A' + i) as char)).filter(fixed).map(PathBuf::from).collect()
}

#[cfg(not(windows))]
pub fn drives() -> Vec<PathBuf> {
    Vec::new()
}

pub fn scan(env: &Env) -> Scan {
    if env.system { scan_drives(&drives()) } else { Scan::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};

    /// A `.GamingRoot` naming these folders.
    fn marker(folders: &[&str]) -> Vec<u8> {
        let names = folders.iter().flat_map(|f| f.encode_utf16().chain(Some(0))).flat_map(u16::to_le_bytes);
        b"RGBX".iter().copied().chain((folders.len() as u32).to_le_bytes()).chain(names).collect()
    }

    const CONFIG: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- <Identity Name="Commented.Out"/> -->
<Game configVersion="1">
  <Identity Name="ExampleStudio.ExampleQuest" Publisher="CN=00000000-0000-0000-0000-000000000000" Version="1.0.0.0"/>
  <MSAAppId>00000000-0000-0000-0000-000000000000</MSAAppId>
  <TitleId>00000000</TitleId>
  <ExecutableList>
    <Executable Name="ExampleQuest_Console.exe" Id="Console" TargetDeviceFamily="XboxOne"/>
    <Executable Name="bin\ExampleQuest.exe" Id="Game" TargetDeviceFamily="PC"/>
    <Executable Name="Launcher.exe" Id="Launcher"/>
  </ExecutableList>
  <ShellVisuals DefaultDisplayName="Example Quest &amp; Friends" PublisherDisplayName='Example Studio' Square480x480Logo="Art\Logo480.png"
                Square150x150Logo = "Art\Logo150.png" Square44x44Logo="Art\Logo44.png" StoreLogo="Art\Store.png" Description="x > y"/>
</Game>"#;

    #[test]
    fn the_marker_and_the_config_are_read() {
        assert_eq!(gaming_root(&marker(&["XboxGames"])), Some(vec!["XboxGames".to_string()]));
        assert_eq!(gaming_root(&marker(&["Games\\Xbox", "Spiele"])), Some(vec!["Games\\Xbox".to_string(), "Spiele".to_string()]));
        assert_eq!(gaming_root(&marker(&[])), Some(vec![]));
        // not the app's file: another magic, a count the names don't fill, a cut file, a count out of all reason
        let good = marker(&["XboxGames"]);
        let mut wrong = good.clone();
        wrong[0] = b'X';
        let mut two = good.clone();
        two[4] = 2;
        let mut many = good.clone();
        many[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!((gaming_root(&wrong), gaming_root(&two), gaming_root(&good[..6]), gaming_root(&many), gaming_root(b"")), (None, None, None, None, None));

        let c = config(CONFIG);
        assert_eq!(c, Config { identity: Some("ExampleStudio.ExampleQuest".into()), name: Some("Example Quest & Friends".into()), exe: Some("bin\\ExampleQuest.exe".into()), logos: vec!["Art\\Logo480.png".into(), "Art\\Logo150.png".into(), "Art\\Store.png".into()] });
        // a name kept in the package's resources isn't one; a program for any device is the PC's
        let other = config(r#"<Game><Identity Name="Example.Rogue"/><ExecutableList><Executable Name="Rogue.exe"/></ExecutableList><ShellVisuals DefaultDisplayName="ms-resource:AppName"/></Game>"#);
        assert_eq!(other, Config { identity: Some("Example.Rogue".into()), exe: Some("Rogue.exe".into()), ..Default::default() });
        for junk in ["", "<", "<<<>>>", "<Identity Name=", "<Identity Name=\"cut", "<a b=c>", "no tags at all", "<!-- never closed <Identity Name=\"x\"/>"] {
            assert_eq!(config(junk), Config::default(), "{junk}");
        }
        assert_eq!(text(b"\xEF\xBB\xBF<Game/>"), "<Game/>");
        assert_eq!(text(&[0xFF, 0xFE, b'<', 0, b'a', 0, b'>', 0]), "<a>");
    }

    #[test]
    fn games_are_the_folders_with_a_config() {
        let tmp = scratch("xbox");
        let (c, d, e) = (tmp.join("c"), tmp.join("d"), tmp.join("e"));
        for drive in [&c, &d, &e] {
            std::fs::create_dir_all(drive).unwrap();
        }
        assert_eq!(scan_drives(&[c.clone(), d.clone()]).state, State::NotInstalled, "no marker: the Xbox app never installed here");
        put(&c.join(".GamingRoot"), marker(&["XboxGames"]));
        put(&d.join(".GamingRoot"), marker(&["Games\\Xbox"]));
        let quest = c.join("XboxGames/Example Quest/Content");
        put(&quest.join("MicrosoftGame.config"), format!("\u{feff}{CONFIG}"));
        put(&quest.join("Art/Logo150.png"), "");
        put(&quest.join("bin/ExampleQuest.exe"), "");
        // a second drive, a config beside the files rather than in Content, and a name from the folder
        put(&quest.join("appxmanifest.xml"), r#"<?xml version="1.0"?><Package><Identity Name="ExampleStudio.ExampleQuest" Publisher="CN=6FEF9772-62F8-4C8B-8DE0-70F628846515" Version="1.0.0.0"/><Applications><Application Id="Game" Executable="GameLaunchHelper.exe"/></Applications></Package>"#);
        put(&d.join("Games/Xbox/Minecraft Launcher/Content/MicrosoftGame.config"), r#"<Game><Identity Name="Microsoft.4297127D64EC6"/><ShellVisuals DefaultDisplayName="Minecraft Launcher"/></Game>"#);
        put(&d.join("Games/Xbox/Example Rogue/MicrosoftGame.config"), r#"<Game><Identity Name="Example.Rogue"/><ShellVisuals DefaultDisplayName="ms-resource:AppName" StoreLogo="Store.jpg"/></Game>"#);
        put(&d.join("Games/Xbox/Example Rogue/Store.jpg"), "");
        // not games: a Store app without the config, a stray file, a folder the marker doesn't name
        put(&c.join("XboxGames/Example Notes App/Content/AppxManifest.xml"), "<Package/>");
        put(&c.join("XboxGames/readme.txt"), "");
        put(&c.join("Elsewhere/Example Hidden/Content/MicrosoftGame.config"), CONFIG);
        // nor a config far too large to be one, which isn't read at all
        put(&c.join("XboxGames/Example Huge/Content/MicrosoftGame.config"), CONFIG);
        std::fs::File::options().write(true).open(c.join("XboxGames/Example Huge/Content/MicrosoftGame.config")).unwrap().set_len((1 << 20) + 1).unwrap();
        let before = crate::games::tests::bytes_read();
        let found = scan_drives(&[c.clone(), d.clone(), e.clone()]);
        assert!(crate::games::tests::bytes_read() - before < 1 << 20);
        assert_eq!(found.state, State::Found);
        let got: Vec<(&str, &str)> = found.games.iter().map(|g| (g.id.as_str(), g.name.as_str())).collect();
        assert_eq!(got, [("xbox:examplestudio.examplequest", "Example Quest & Friends"), ("xbox:example.rogue", "Example Rogue")]);
        let g = &found.games[0];
        assert_eq!((g.source, g.dir.clone(), g.exe.clone(), g.art.clone()), (Source::Xbox, quest.clone(), Some(quest.join("bin").join("ExampleQuest.exe")), Some(quest.join("Art").join("Logo150.png"))), "the largest logo that is there");
        assert_eq!((g.start.clone(), found.games[1].start.clone()), (Some(crate::games::start::Start::App("ExampleStudio.ExampleQuest_55nm5eh3cm0pr!Game".into())), None));
        assert_eq!((found.games[1].exe.clone(), found.games[1].art.clone()), (None, None), "a logo Cinder can't decode is no cover");
        // a drive without the marker is watched for one too: the app's first install there is seen
        assert_eq!(found.watch, [c.join(".GamingRoot"), c.join("XboxGames"), d.join(".GamingRoot"), d.join("Games").join("Xbox"), e.join(".GamingRoot")]);
        // a marker that isn't one is said; the other drive still counts. One that points out of its drive stays in it
        put(&c.join(".GamingRoot"), "not the app's file");
        put(&e.join(".GamingRoot"), marker(&["..\\c\\Elsewhere"]));
        let failed = scan_drives(&[c.clone(), d.clone(), e.clone()]);
        assert!(matches!(&failed.state, State::Failed(why) if why.contains(".GamingRoot isn't in the form the Xbox app writes")), "{:?}", failed.state);
        assert_eq!(failed.games.len(), 1);
        assert_eq!(scan(&Env::fake(&tmp)).state, State::NotInstalled, "nothing of the real PC is read in tests");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_drive_that_cant_be_opened_says_nothing_about_the_xbox_app() {
        // a drive locked by BitLocker, or one in another system's format: here a file, which can't be opened as a folder
        let tmp = scratch("xbox-locked");
        put(&tmp.join("locked"), "");
        let locked = scan_drives(&[tmp.join("locked")]);
        assert_eq!((locked.state, locked.watch), (State::NotInstalled, vec![tmp.join("locked").join(".GamingRoot")]), "watched, so unlocking it is seen");
        // a marker that can't be read on a drive that can be is still said
        std::fs::create_dir_all(tmp.join("open").join(".GamingRoot")).unwrap();
        let open = scan_drives(&[tmp.join("open")]);
        assert!(matches!(&open.state, State::Failed(why) if why.contains(".GamingRoot couldn't be read")), "{:?}", open.state);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_huge_marker_is_not_read() {
        let tmp = scratch("xbox-huge");
        put(&tmp.join("XboxGames/Example Quest/Content/MicrosoftGame.config"), CONFIG);
        // a marker in the app's own form, then far more than the app ever writes
        let mut huge = marker(&["XboxGames"]);
        huge.resize((64 << 10) + 2, 0);
        assert_eq!(gaming_root(&huge), Some(vec!["XboxGames".to_string()]), "its form alone doesn't give it away");
        put(&tmp.join(".GamingRoot"), huge);
        let scan = scan_drives(std::slice::from_ref(&tmp));
        assert!(matches!(&scan.state, State::Failed(why) if why.contains(".GamingRoot isn't in the form the Xbox app writes")), "{:?}", scan.state);
        assert!(scan.games.is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
