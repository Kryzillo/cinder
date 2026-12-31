//! Covers that aren't on this PC. Steam, the Xbox app and the rebuilt Epic Games launcher keep their games' covers
//! on the disk; the old Epic Games launcher keeps only their addresses, and the rebuilt one hasn't fetched every
//! picture. Those are downloaded from Epic's server into a folder of Cinder's own: once per start, after the start's
//! scan, and only while Settings → Download Epic Games covers is on. A rescan downloads nothing.
//!
//! The addresses come from files any program on the PC can write, so one is only asked for when it is plainly on
//! Epic's server (`allowed`), nothing it answers is followed elsewhere, and what comes back is kept only if it is a
//! picture Cinder can show.
//! shortcut: a cover the server refuses, or one that isn't a picture, is asked for again at every start (nothing
//! remembers it), and 60 such covers at the head of the list keep the ones after them from ever being asked for; write
//! the refusals down if that ever shows in someone's traffic or library.

use super::{Lib, lock};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A cover to download: its address, and the file it is kept in.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub url: String,
    pub file: PathBuf,
}

/// What downloads one address: the bytes, or whether the server wasn't reached at all (true) or gave no picture.
pub type Get = Box<dyn Fn(&str) -> Result<Vec<u8>, bool> + Send>;

/// The most covers asked for in one start: a library is rarely larger, and the rest come at the next start.
const MOST: usize = 60;
/// Seconds before each try. Cinder opens at login, often before the network is up: only while the server can't be
/// reached is there a second and a third try.
pub const WAITS: &[u64] = &[0, 30, 120];

/// Where the downloaded covers are kept: ~/.cache/cinder/covers, %LOCALAPPDATA%\Cinder\covers.
pub fn dir() -> PathBuf {
    crate::settings::cache_dir().join("covers")
}

/// Whether a cover may be asked for at `url`: https only, on epicgames.com or a host under it, with a path, and
/// written so that no program can read another host into it (no user name, port, backslash, space or odd character).
pub fn allowed(url: &str) -> bool {
    let Some((host, _)) = url.strip_prefix("https://").and_then(|rest| rest.split_once('/')) else { return false };
    let plain = url.len() <= 2048 && url.bytes().all(|c| c.is_ascii_graphic() && c != b'\\');
    let host = host.to_ascii_lowercase();
    // letters, digits and hyphens between dots: an '@', ':', '?', '#', '%' or '[' in the host is refused with the rest
    let named = host.split('.').all(|l| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'));
    plain && named && (host == "epicgames.com" || host.ends_with(".epicgames.com"))
}

/// Keeps `bytes` as `file` if they are a picture Cinder can show. Written under another name first, so a tile never
/// reads half a cover.
fn keep(file: &Path, bytes: &[u8]) -> bool {
    let part = file.with_extension("part");
    let written = file.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok()) && std::fs::write(&part, bytes).is_ok();
    let kept = written && super::art::decode(&part, false).is_some() && std::fs::rename(&part, file).is_ok();
    if !kept {
        let _ = std::fs::remove_file(&part);
    }
    kept
}

/// One try: every cover that isn't there yet, one after the other, while `on` says the setting still is. False when
/// the server wasn't reached, which is worth another try later. `landed` hears of each cover kept.
fn round(wanted: &[Want], get: &dyn Fn(&str) -> Result<Vec<u8>, bool>, on: &dyn Fn() -> bool, landed: &mut dyn FnMut()) -> bool {
    for w in wanted.iter().filter(|w| !w.file.exists()) {
        if !on() {
            return true;
        }
        match get(&w.url) {
            Ok(bytes) => {
                if keep(&w.file, &bytes) {
                    landed();
                }
            }
            Err(true) => return false,
            Err(false) => {}
        }
    }
    true
}

/// Downloads the covers of `wanted` that aren't on the disk. The library's `rev` goes up with each one kept, so the
/// page asks for it again and the tile shows it without a restart.
fn run(lib: &Lib, mut wanted: Vec<Want>, get: &dyn Fn(&str) -> Result<Vec<u8>, bool>, waits: &[u64]) {
    wanted.sort_by(|a, b| a.file.cmp(&b.file));
    wanted.dedup_by(|a, b| a.file == b.file);
    // (the scan asked `allowed` already: asked again here, at the door)
    wanted.retain(|w| allowed(&w.url) && !w.file.exists());
    wanted.truncate(MOST);
    if wanted.is_empty() {
        return;
    }
    let flag = |on: bool| {
        let mut l = lock(lib);
        (l.fetching, l.rev) = (on, l.rev + 1);
    };
    flag(true);
    let mut kept = 0;
    for wait in waits {
        std::thread::sleep(Duration::from_secs(*wait));
        let mut landed = || {
            kept += 1;
            lock(lib).rev += 1;
        };
        if round(&wanted, get, &|| lock(lib).download, &mut landed) {
            break;
        }
    }
    flag(false);
    // counts only: an address names a game
    crate::diag::log(&format!("game covers: {kept} of {} missing ones downloaded", wanted.len()));
}

/// `run` on a thread of its own: a download may take a while, and the library's worker has scans to do.
pub fn spawn(lib: Lib, wanted: Vec<Want>, get: Get, waits: &'static [u64]) {
    if wanted.is_empty() {
        return;
    }
    if let Err(e) = std::thread::Builder::new().name("games-download".into()).spawn(move || run(&lib, wanted, &*get, waits)) {
        crate::diag::log(&format!("game covers: couldn't start a thread ({e})"));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};
    use image::{ExtendedColorType, ImageEncoder};
    use std::sync::{Arc, Mutex};

    /// A small picture, as a server would send it.
    pub fn picture() -> Vec<u8> {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(&[200u8, 40, 40].repeat(60 * 80), 60, 80, ExtendedColorType::Rgb8).unwrap();
        png
    }

    #[test]
    fn a_cover_is_only_asked_for_on_epics_own_server() {
        for url in [
            "https://cdn1.epicgames.com/item/0123456789abcdef/ExampleQuest_1200x1600-0123456789abcdef.png",
            "https://epicgames.com/cover.jpg",
            "https://CDN2.EpicGames.com/offer/example-quest/tall?h=800&resize=1",
            "https://media-cdn.epicgames.com/a/b.jpg",
        ] {
            assert!(allowed(url), "{url}");
        }
        for url in [
            "",
            "cdn1.epicgames.com/cover.png",
            "//cdn1.epicgames.com/cover.png",
            "http://cdn1.epicgames.com/cover.png",
            "HTTPS://cdn1.epicgames.com/cover.png",
            "file:///C:/Windows/win.ini",
            "ftp://cdn1.epicgames.com/cover.png",
            // no path: not a picture
            "https://cdn1.epicgames.com",
            // another host that only looks like Epic's
            "https://epicgames.com.example.net/cover.png",
            "https://exampleepicgames.com/cover.png",
            "https://cdn1.epicgames.co/cover.png",
            "https://example.net/cdn1.epicgames.com/cover.png",
            "https://example.net/?https://cdn1.epicgames.com/cover.png",
            "https://example.net#.epicgames.com/cover.png",
            "https://example.net?.epicgames.com/cover.png",
            // a user name, a port, a backslash, an address in numbers: what programs read differently
            "https://cdn1.epicgames.com@example.net/cover.png",
            "https://alex@cdn1.epicgames.com/cover.png",
            "https://alex:word@cdn1.epicgames.com/cover.png",
            "https://cdn1.epicgames.com:8443/cover.png",
            "https://cdn1.epicgames.com:443/cover.png",
            r"https://example.net\@cdn1.epicgames.com/cover.png",
            r"https://cdn1.epicgames.com\@example.net/cover.png",
            r"https://cdn1.epicgames.com/a\..\b.png",
            "https://example.net%2f.epicgames.com/cover.png",
            "https://[::1]/cover.png",
            "https://127.0.0.1/cover.png",
            // an empty or odd piece of the name
            "https://.epicgames.com/cover.png",
            "https://cdn1..epicgames.com/cover.png",
            "https://cdn1.epicgames.com./cover.png",
            "https://-cdn.epicgames.com/cover.png",
            "https://cdn1.épicgames.com/cover.png",
            // spaces, line breaks and other characters that end an address early for some readers
            " https://cdn1.epicgames.com/cover.png",
            "https://cdn1.epicgames.com/cover.png\n",
            "https://cdn1.epicgames.com/a b.png",
            "https://cdn1.epicgames.com/a\tb.png",
            "https://cdn1.epicgames.com/a\0b.png",
            "https://cdn1.epicgames.com/ä.png",
        ] {
            assert!(!allowed(url), "{url:?}");
        }
        assert!(!allowed(&format!("https://cdn1.epicgames.com/{}", "a".repeat(2048))), "far longer than any address of a cover");
    }

    #[test]
    fn missing_covers_are_downloaded_and_only_pictures_are_kept() {
        let tmp = scratch("covers");
        let want = |name: &str| Want { url: format!("https://cdn1.epicgames.com/item/{name}.png"), file: tmp.join("covers").join(format!("epic-{name}.cover")) };
        let (quest, text, refused, there) = (want("a-quest"), want("b-text"), want("c-refused"), want("d-there"));
        let elsewhere = Want { url: "https://example.net/cover.png".into(), file: tmp.join("covers").join("epic-e.cover") };
        put(&there.file, picture());
        let asked: Arc<Mutex<Vec<String>>> = Default::default();
        let get = {
            let asked = asked.clone();
            move |url: &str| {
                asked.lock().unwrap().push(url.to_string());
                match url {
                    u if u.ends_with("a-quest.png") => Ok(picture()),
                    u if u.ends_with("b-text.png") => Ok(b"<html>Not here</html>".to_vec()),
                    _ => Err(false),
                }
            }
        };
        let lib = Lib::default();
        lock(&lib).download = true;
        // (a cover two games share is asked for once)
        let wanted = vec![refused.clone(), there.clone(), quest.clone(), elsewhere.clone(), text.clone(), quest.clone()];
        run(&lib, wanted.clone(), &get, &[0]);
        assert_eq!(*asked.lock().unwrap(), [quest.url.clone(), text.url.clone(), refused.url.clone()], "not the one that's there, nor the one that isn't Epic's");
        assert!(crate::games::art::decode(&quest.file, false).is_some(), "the picture is kept under the name the game's tile asks for");
        let kept: Vec<String> = std::fs::read_dir(tmp.join("covers")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(kept.len(), 2, "what isn't a picture is thrown away, and nothing half-written stays: {kept:?}");
        {
            let l = lock(&lib);
            assert!(l.rev >= 3 && !l.fetching, "the page hears of the cover, and that the downloads are over");
        }
        // no more than 60 in one start, however long the list
        asked.lock().unwrap().clear();
        let many: Vec<Want> = (0..61).map(|n| want(&format!("many-{n}"))).collect();
        run(&lib, many, &get, &[0]);
        assert_eq!(asked.lock().unwrap().len(), 60);
        // the next start asks only for what is still missing
        asked.lock().unwrap().clear();
        run(&lib, wanted.clone(), &get, &[0]);
        assert_eq!(*asked.lock().unwrap(), [text.url.clone(), refused.url.clone()]);
        // the switch turned off: nothing more is asked for
        asked.lock().unwrap().clear();
        lock(&lib).download = false;
        run(&lib, wanted, &get, &[0]);
        assert!(asked.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_server_that_cant_be_reached_is_tried_again_later_not_cover_by_cover() {
        let tmp = scratch("covers-offline");
        let wanted: Vec<Want> = (0..5).map(|n| Want { url: format!("https://cdn1.epicgames.com/item/{n}.png"), file: tmp.join(format!("epic-{n}.cover")) }).collect();
        let asked: Arc<Mutex<Vec<String>>> = Default::default();
        let get = {
            let asked = asked.clone();
            move |url: &str| {
                let mut asked = asked.lock().unwrap();
                asked.push(url.to_string());
                // offline at the first try, online at the second
                if asked.len() == 1 { Err(true) } else { Ok(picture()) }
            }
        };
        let lib = Lib::default();
        lock(&lib).download = true;
        run(&lib, wanted.clone(), &get, &[0, 0, 0]);
        assert_eq!(asked.lock().unwrap().len(), 6, "one that found nobody, then each cover once");
        assert!(wanted.iter().all(|w| w.file.is_file()));
        // never online: one question per try, and no more tries than there are waits
        asked.lock().unwrap().clear();
        let never = {
            let asked = asked.clone();
            move |url: &str| {
                asked.lock().unwrap().push(url.to_string());
                Err(true)
            }
        };
        let missing = vec![Want { url: "https://cdn1.epicgames.com/item/late.png".into(), file: tmp.join("epic-late.cover") }, Want { url: "https://cdn1.epicgames.com/item/later.png".into(), file: tmp.join("epic-later.cover") }];
        run(&lib, missing, &never, &[0, 0]);
        assert_eq!(asked.lock().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
