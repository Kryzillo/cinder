use super::*;
use serde_json::{Value, json};
use std::collections::VecDeque;

const X64: &str = "x86_64";

fn hash(b: &[u8]) -> String {
    sha256(b)
}

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

fn file(tag: &str, name: &str, bytes: &[u8]) -> Value {
    json!({"name": name, "size": bytes.len(), "state": "uploaded", "digest": format!("sha256:{}", hash(bytes)), "browser_download_url": format!("{REPO}/releases/download/{tag}/{name}")})
}

/// A release as GitHub lists it, with the files Cinder's build makes.
fn release(tag: &str, draft: bool, pre: bool) -> Value {
    let n = tag.trim_start_matches('v');
    let names = [format!("Cinder-{n}-linux-x86_64.tar.gz"), format!("Cinder-{n}-Setup-x64.exe"), format!("Cinder-{n}-windows-x64-portable.zip"), format!("Cinder-{n}-windows-x64.pdb"), SIGNATURE.into(), SUMS.into()];
    json!({"tag_name": tag, "name": format!("Cinder Beta {n}"), "draft": draft, "prerelease": pre, "body": "## What's new\n\n- **One** thing", "assets": names.iter().map(|n| file(tag, n, b"x")).collect::<Vec<_>>()})
}

fn find(list: &[Value]) -> Result<Release, String> {
    newest(&serde_json::to_vec(list).unwrap(), Family::Tarball, X64, false)
}

/// The version found with pre-releases switched on.
fn find_pre(list: &[Value]) -> Option<String> {
    newest(&serde_json::to_vec(list).unwrap(), Family::Tarball, X64, true).ok().map(|r| r.version.to_string())
}

type Answer = Box<dyn Fn() -> Result<Reply, Fail> + Send + Sync>;

/// Answers in GitHub's place, and remembers what it was asked.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Told>>);

type Told = (Vec<(String, Answer)>, Vec<String>);

impl Fake {
    fn on(self, url: &str, a: impl Fn() -> Result<Reply, Fail> + Send + Sync + 'static) -> Self {
        self.0.lock().unwrap().0.push((url.into(), Box::new(a)));
        self
    }
    fn body(self, url: &str, b: Vec<u8>) -> Self {
        self.on(url, move || Ok(reply(200, &[], b.clone())))
    }
    fn asked(&self) -> Vec<String> {
        self.0.lock().unwrap().1.clone()
    }
}

impl Net for Fake {
    fn signed(&self, sums: &[u8], signature: &[u8]) -> bool {
        signature == hash(sums).as_bytes()
    }
    fn get(&self, url: &str) -> Result<Reply, Fail> {
        let mut g = self.0.lock().unwrap();
        g.1.push(url.into());
        g.0.iter().find(|a| a.0 == url).unwrap_or_else(|| panic!("nobody expected {url}")).1()
    }
}

fn reply(status: u16, headers: &[(&str, &str)], body: Vec<u8>) -> Reply {
    Reply { status, headers: headers.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), body: Box::new(std::io::Cursor::new(body)) }
}

/// Gives its bytes, then fails like a dropped connection.
struct Drops(VecDeque<u8>, i32);
impl Read for Drops {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.0.is_empty() {
            return Err(std::io::Error::other(CurlExit(Some(self.1))));
        }
        self.0.read(buf)
    }
}

#[test]
fn what_version_prints_is_what_released_updaters_read() {
    assert_eq!(crate::NAME.split_whitespace().last().and_then(|v| Version::parse(v).ok()), Some(installed()));
    assert!(crate::NAME.starts_with("Cinder "), "{}", crate::NAME);
    assert_eq!(crate::NAME.contains("Beta"), env!("CARGO_PKG_VERSION_MAJOR") == "0", "a beta until 1.0.0: {}", crate::NAME);
}

/// These share the update folder and its lock.
static ONE: Mutex<()> = Mutex::new(());
fn alone() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn temp(name: &str) -> crate::tune::TestDir {
    crate::tune::TestDir::new(&format!("update-{name}"))
}

/// What the packaging scripts put into the downloads (they run only in the release build).
#[test]
fn the_downloads_are_packed_with_what_they_need() {
    let setup = include_str!("../../packaging/windows/cinder.iss");
    for (name, script) in [("Linux", include_str!("../../packaging/package-linux.sh")), ("portable", include_str!("../../packaging/windows/package.ps1")), ("setup", setup)] {
        assert!(script.contains("Geist-LICENSE.txt") && script.contains("THIRD-PARTY-LICENSES.txt"), "{name}");
    }
    let notices = include_str!("../../THIRD-PARTY-LICENSES.txt");
    for part in ["UBUNTU FONT LICENCE", "Bitstream Vera", "John Slegers", "Noto Emoji (font)", "Phosphor Icons", "option-ext 0.2.0 (MPL-2.0), https://crates.io/crates/option-ext/"] {
        assert!(notices.contains(part), "{part}");
    }
    // Windows joins a window to a pinned shortcut only when both have the same id
    let icons: Vec<&str> = setup.lines().filter(|l| l.contains(r#"\Cinder"; Filename"#)).collect();
    assert_eq!(icons.len(), 2);
    for l in icons {
        assert!(l.contains(&format!(r#"AppUserModelID: "{}""#, settings::APP_ID)), "{l}");
    }
    // what Cinder set outside its folder is undone before the program is gone
    let undo = setup.split("procedure CurUninstallStepChanged").nth(1).unwrap();
    // (whose NVIDIA task it is comes before removing it)
    let at = ["--cpu-restore", "--amd-restore", "--nvidia-mine", "--nvidia-remove"].map(|option| undo.find(option).expect(option));
    assert!(at.is_sorted(), "{at:?}");
}

#[test]
fn the_newest_stable_release_is_found_whatever_the_order() {
    let r = find(&[release("v0.20.9", false, false), release("v0.21.0", false, false), release("v0.9.0", false, false)]).unwrap();
    assert_eq!((r.version, r.page.as_str(), r.notes.as_str()), (v("0.21.0"), "https://github.com/Kryzillo/cinder/releases/tag/v0.21.0", "What's new\n\n- One thing"));
    let a = r.asset.unwrap();
    assert_eq!(a.url, "https://github.com/Kryzillo/cinder/releases/download/v0.21.0/Cinder-0.21.0-linux-x86_64.tar.gz");
    // as numbers, not as text
    assert_eq!(find(&[release("v0.20.9", false, false), release("v0.20.10", false, false)]).unwrap().version, v("0.20.10"));
}

#[test]
fn pre_releases_and_drafts_are_never_offered() {
    let good = release("v0.20.1", false, false);
    // marked on GitHub, by the tag alone (these are real tags of Cinder's, and sort above 0.20), or not a version at all
    for bad in [
        release("v0.22.0", false, true),
        release("v0.22.0", true, false),
        release("v3.0.0-beta.18", false, false),
        release("v3.0.0-beta.18", false, true),
        release("v1.0.0-rc.1", false, false),
        release("v1.0.0-alpha", false, false),
        release("v0.22.0beta", false, false),
        release("beta-0.22.0", false, false),
        release("v0.22", false, false),
        release("v0.22.0.1", false, false),
        release("v0.22.0+build", false, false),
        release("v00.22.0", false, false),
        release("nightly", false, false),
    ] {
        assert_eq!(find(&[bad.clone(), good.clone()]).unwrap().version, v("0.20.1"), "{}", bad["tag_name"]);
        assert!(find(&[bad]).is_err());
    }
    // one that doesn't say
    let mut silent = release("v0.22.0", false, false);
    silent.as_object_mut().unwrap().remove("prerelease");
    assert!(find(&[silent]).is_err());
}

#[test]
fn pre_releases_are_offered_once_the_user_wants_them() {
    let (old, one, two, done) = (release("v0.21.0", false, false), release("v0.22.0-pre.2", false, true), release("v0.22.0-pre.10", false, true), release("v0.22.0", false, false));
    let is = |list: &[Value], want: &str| assert_eq!(find_pre(list).as_deref(), Some(want));
    is(&[old.clone(), two.clone(), one.clone()], "0.22.0-pre.10");
    is(&[two.clone(), done, one], "0.22.0"); // the finished one is newer than its pre-releases
    is(std::slice::from_ref(&old), "0.21.0");
    assert_eq!(find(&[old.clone(), two]).unwrap().version, v("0.21.0"), "switched off");
    // the old numbering, drafts, other marks, and a tag that says something else than GitHub's mark
    for bad in [("v3.0.0-beta.18", false, true), ("v0.22.0-pre.1", true, true), ("v0.22.0-pre.1", false, false), ("v0.22.0", false, true), ("v0.22.0-rc.1", false, true), ("v0.22.0-pre", false, true), ("v0.22.0-pre.x", false, true), ("v0.22.0-pre.1.2", false, true)] {
        is(&[release(bad.0, bad.1, bad.2), old.clone()], "0.21.0");
    }
}

#[test]
fn only_a_higher_version_is_an_update() {
    let _g = alone();
    let after = |latest: &str, mine: &str| {
        let u = Updater::with(Box::new(Fake::default()));
        u.checked(Ok(find(&[release(latest, false, false)]).unwrap()), Err("no folder in this test".into()), &v(mine));
        u.view()
    };
    for (latest, mine, newer) in [
        ("v0.20.0", "0.20.0", false),
        ("v0.19.2", "0.20.0", false),
        ("v0.20.0", "0.20.1", false),
        ("v0.9.9", "0.10.0", false),
        ("v0.20.1", "0.20.0", true),
        ("v0.20.10", "0.20.9", true),
        ("v0.100.0", "0.20.0", true),
        ("v1.0.0", "0.20.0", true),
        ("v0.20.0", "0.20.0-pre.1", true),
        ("v0.19.2", "0.20.0-pre.1", false),
        ("v0.21.0", "0.21.0-rc.1", true), // a pre-release comes before its release
        ("v0.20.9", "0.21.0-rc.1", false),
    ] {
        let view = after(latest, mine);
        assert_eq!((view.stage, view.found.is_some()), (if newer { Stage::Available } else { Stage::UpToDate }, newer), "{latest} against {mine}");
        // with the date: the check may be days old
        assert!(view.checked.is_some_and(|c| c.starts_with(&format!("{:04}-", sys::local_time()[0]))) && view.latest.is_some());
    }
    // the copy can't be changed: the update is still announced, with the reason
    assert_eq!(after("v9.0.0", "0.20.0").found.unwrap().asset, Err("no folder in this test".into()));
}

#[test]
fn github_troubles_are_told_in_words() {
    let ask = |r: Result<Reply, Fail>| {
        let r = Mutex::new(Some(r));
        check(&Fake::default().on(API, move || r.lock().unwrap().take().unwrap()), Family::Tarball, X64, false).unwrap_err().text
    };
    let soon = (unix_now() + 600).to_string();
    assert_eq!(ask(Ok(reply(403, &[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", &soon)], vec![]))), "GitHub limits how often a PC may ask, and that limit is used up. Try again in about 10 minutes.");
    assert_eq!(ask(Ok(reply(429, &[("retry-after", "60")], vec![]))), "GitHub limits how often a PC may ask, and that limit is used up. Try again in a minute.");
    // nonsense in the headers doesn't become nonsense on screen
    assert!(ask(Ok(reply(429, &[("retry-after", "99999999999")], vec![]))).ends_with("Try again later."));
    assert!(ask(Ok(reply(403, &[], vec![]))).ends_with("Try again later."));
    assert!(ask(Ok(reply(503, &[], vec![]))).contains("having trouble"));
    assert!(ask(Ok(reply(404, &[], vec![]))).contains("can't be found"));
    // the list itself never redirects anywhere
    assert!(ask(Ok(reply(301, &[("location", "https://example.com/")], vec![]))).contains("unexpected"));
    for junk in [&b"not json"[..], b"{}", b"", b"{\"message\": \"hello\"}", b"\xff\xfe", b"[1, null, {\"tag_name\": 5}]", b"[]"] {
        assert!(!ask(Ok(reply(200, &[], junk.to_vec()))).is_empty());
    }
    assert!(ask(Ok(reply(200, &[], vec![b' '; MAX_ANSWER as usize + 1]))).contains("couldn't be read"));
    // curl's own failures
    assert!(CurlExit(Some(6)).to_string().contains("online") && CurlExit(Some(60)).to_string().contains("secure connection"));
    let cut = read_all(Box::new(Drops(VecDeque::from(b"[".to_vec()), 18)), 100).unwrap_err();
    assert!(!cut.offline && cut.text.contains("dropped"));
    // 28: also a network that's only half up at login, where the lookup or the connection hangs
    for code in [6, 28] {
        assert!(read_fail(std::io::Error::other(CurlExit(Some(code)))).offline, "{code}");
    }
}

#[test]
fn curls_output_is_read_as_an_answer() {
    let r = read_reply(&b"HTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\nHTTP/2 302 \r\nLocation: https://a/b?c=d:e\r\n\r\nrest\r\n\r\nof it"[..]).unwrap();
    assert_eq!((r.status, r.header("location")), (302, Some("https://a/b?c=d:e")));
    assert_eq!(read_all(r.body, 100).unwrap(), b"rest\r\n\r\nof it");
    for bad in [&b""[..], b"hello\n", b"HTTP/2 200\r\n", b"HTTP/2 abc\r\n\r\n"] {
        assert!(read_reply(bad).is_err());
    }
    assert!(read_reply(Drops(VecDeque::new(), 7)).err().unwrap().offline);
}

#[test]
fn each_system_gets_its_own_file() {
    let list = release("v0.21.0", false, false)["assets"].as_array().unwrap().clone();
    let name = |f, arch: &str| pick(&list, "v0.21.0", f, arch).map(|a| a.name);
    assert_eq!(name(Family::Tarball, X64).unwrap(), "Cinder-0.21.0-linux-x86_64.tar.gz");
    assert_eq!(name(Family::Setup, X64).unwrap(), "Cinder-0.21.0-Setup-x64.exe");
    assert_eq!(name(Family::Portable, X64).unwrap(), "Cinder-0.21.0-windows-x64-portable.zip");
    // another processor's file, or none, is no file
    for f in [Family::Tarball, Family::Setup, Family::Portable] {
        assert!(name(f, "aarch64").is_err() && name(f, "riscv64").is_err());
    }
    // names in another style, beside other systems' files and a source archive
    let other: Vec<Value> = ["cinder-1.0.0_linux-arm64.tar.gz", "cinder-1.0.0-source-x64.tar.gz", "cinder-1.0.0-linux-amd64.tar.gz", "cinder-1.0.0-linux-source-amd64.tar.gz", "cinder-1.0.0-installer-arm64.exe", "cinder-1.0.0-windows-installer-amd64.exe", SIGNATURE, SUMS].iter().map(|n| file("v1.0.0", n, b"x")).collect();
    assert_eq!(pick(&other, "v1.0.0", Family::Tarball, X64).unwrap().name, "cinder-1.0.0-linux-amd64.tar.gz");
    assert_eq!(pick(&other, "v1.0.0", Family::Setup, X64).unwrap().name, "cinder-1.0.0-windows-installer-amd64.exe");
    assert!(pick(&other, "v1.0.0", Family::Portable, X64).is_err());
    // two that fit: guessing isn't safe
    let two: Vec<Value> = ["cinder-1.0.0-linux-x64.tar.gz", "cinder-1.0.0-linux-x86_64.tar.gz", SIGNATURE, SUMS].iter().map(|n| file("v1.0.0", n, b"x")).collect();
    assert!(pick(&two, "v1.0.0", Family::Tarball, X64).is_err() && pick(&[], "v1.0.0", Family::Tarball, X64).is_err());
}

#[test]
fn a_release_with_odd_details_is_announced_but_not_installed() {
    let with = |change: &dyn Fn(&mut Value)| {
        let mut r = release("v0.21.0", false, false);
        change(&mut r);
        let r = find(&[r]).unwrap();
        assert_eq!(r.version, v("0.21.0"));
        r.asset
    };
    assert!(with(&|_| {}).is_ok());
    assert!(with(&|r| r["assets"] = json!([])).is_err());
    assert!(with(&|r| r["assets"] = json!("none")).is_err());
    for url in ["https://example.com/Cinder-0.21.0-linux-x86_64.tar.gz", "http://github.com/Kryzillo/cinder/releases/download/v0.21.0/Cinder-0.21.0-linux-x86_64.tar.gz", "https://github.com/someone/cinder/releases/download/v0.21.0/Cinder-0.21.0-linux-x86_64.tar.gz", ""] {
        assert!(with(&|r| r["assets"][0]["browser_download_url"] = json!(url)).unwrap_err().contains("unexpected address"), "{url}");
    }
    for size in [json!(0), json!(-5), json!(MAX_FILE + 1), json!("7"), Value::Null] {
        assert!(with(&|r| r["assets"][0]["size"] = size.clone()).is_err());
    }
    assert!(with(&|r| r["assets"][0]["state"] = json!("starter")).is_err()); // still uploading
    assert!(with(&|r| r["assets"][0]["name"] = json!("../Cinder-0.21.0-linux-x86_64.tar.gz")).is_err());
    // GitHub's own checksum is extra; the signed list isn't
    assert!(with(&|r| r["assets"][0]["digest"] = Value::Null).is_ok());
    for name in [SUMS, SIGNATURE] {
        assert!(with(&|r| r["assets"].as_array_mut().unwrap().retain(|a| a["name"] != name)).unwrap_err().contains("isn't signed"), "{name}");
    }
    // a pre-release's file under the finished version's tag: signed too, and older
    assert!(with(&|r| r["assets"][0] = file("v0.21.0", "Cinder-0.21.0-pre.1-linux-x86_64.tar.gz", b"x")).unwrap_err().contains("no file for your system"));
    let pre = release("v0.21.0-pre.1", false, true);
    assert!(pick(pre["assets"].as_array().unwrap(), "v0.21.0-pre.1", Family::Tarball, X64).is_ok());
    // an older release's file under a new tag: its signed checksum would be right
    let old = with(&|r| r["assets"][0] = file("v0.21.0", "Cinder-0.20.0-linux-x86_64.tar.gz", b"x"));
    assert!(old.unwrap_err().contains("no file for your system"));
}

#[test]
fn only_githubs_hosts_serve_downloads() {
    for good in ["https://github.com/a/b", "https://objects.githubusercontent.com/x?y=z&w=%2F", "https://release-assets.githubusercontent.com/x"] {
        assert!(github_file(good), "{good}");
    }
    for bad in [
        "http://github.com/a", "https://github.com.evil.com/a", "https://evilgithubusercontent.com/a", "https://.githubusercontent.com/a", "https://github.com@evil.com/a", "https://evil.com/https://github.com/",
        "https://github.com:8443/a", "https://a@x.githubusercontent.com/", "https://evil.com#.githubusercontent.com", "https://evil.com\\.githubusercontent.com/", "https://github.com/a b", "file:///etc/passwd", "ftp://github.com/a", "",
    ] {
        assert!(!github_file(bad), "{bad}");
    }
}

#[test]
fn a_small_answer_is_all_of_it_or_nothing() {
    let cover = "https://cdn1.epicgames.com/item/example/cover.png";
    let net = Fake::default().body(cover, vec![7; 100]);
    assert_eq!(small(&net, cover, 100), Ok(vec![7; 100]));
    assert_eq!(small(&net, cover, 99), Err(false), "larger than a cover may be: none of it is kept");
    // a redirect is no answer, and it is followed nowhere
    let moved = Fake::default().on(cover, || Ok(reply(302, &[("location", "https://example.net/cover.png")], Vec::new())));
    assert_eq!((small(&moved, cover, 100), moved.asked()), (Err(false), vec![cover.to_string()]));
    for (status, offline) in [(404, false), (500, false)] {
        assert_eq!(small(&Fake::default().on(cover, move || Ok(reply(status, &[], b"no".to_vec()))), cover, 100), Err(offline), "{status}");
    }
    // nobody reached is told apart: that is worth another try later
    for offline in [true, false] {
        assert_eq!(small(&Fake::default().on(cover, move || Err(Fail { offline, text: "no".into() })), cover, 100), Err(offline));
    }
    let dropped = Fake::default().on(cover, || Ok(reply(200, &[], Vec::new())).map(|mut r| {
        r.body = Box::new(Drops(vec![7; 10].into(), 56));
        r
    }));
    assert_eq!(small(&dropped, cover, 100), Err(false), "a connection that dropped halfway gives no half cover");
}

const URL: &str = "https://github.com/Kryzillo/cinder/releases/download/v0.21.0/Cinder.bin";
const SUMS_AT: &str = "https://github.com/Kryzillo/cinder/releases/download/v0.21.0/SHA256SUMS.txt";
const SIGNED_AT: &str = "https://github.com/Kryzillo/cinder/releases/download/v0.21.0/CHECKSUMS.minisig";
const STORE: &str = "https://release-assets.githubusercontent.com/file?sig=1";

fn asset(bytes: &[u8]) -> Asset {
    Asset { name: "Cinder.bin".into(), size: bytes.len() as u64, url: URL.into(), digest: Some(hash(bytes)), sums: SUMS_AT.into(), signature: SIGNED_AT.into() }
}

fn get(net: &Fake, a: &Asset) -> Result<Vec<u8>, String> {
    download(net, a, &AtomicBool::new(false), |_| {})
}

#[test]
fn a_download_is_checked_before_its_kept() {
    let bytes: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
    let served = |b: Vec<u8>, sums: String| Fake::default().body(SIGNED_AT, hash(sums.as_bytes()).into()).body(SUMS_AT, sums.into_bytes()).on(URL, || Ok(reply(302, &[("location", STORE)], vec![]))).body(STORE, b);
    let sums = format!("{}  Other.bin\n{} *Cinder.bin\n", hash(b"o"), hash(&bytes).to_uppercase());
    let mut seen = Vec::new();
    assert_eq!(download(&served(bytes.clone(), sums.clone()), &asset(&bytes), &AtomicBool::new(false), |n| seen.push(n)).unwrap(), bytes);
    assert!(seen.len() > 1 && seen.is_sorted() && seen.last() == Some(&200_000));

    let mut wrong = bytes.clone();
    wrong[100_000] ^= 1;
    assert!(get(&served(wrong, sums.clone()), &asset(&bytes)).unwrap_err().contains("doesn't match its checksum"));
    let longer = [&bytes[..], b"!"].concat();
    assert!(get(&served(longer, sums.clone()), &asset(&bytes)).unwrap_err().contains("bigger"));
    // the list disagrees with GitHub, or doesn't know the file: nothing is even asked for
    for bad in [format!("{}  Cinder.bin", hash(b"o")), "abc  Cinder.bin".into(), String::new()] {
        let net = served(bytes.clone(), bad);
        assert!(get(&net, &asset(&bytes)).is_err());
        assert_eq!(net.asked(), [SUMS_AT, SIGNED_AT]);
    }
    // nor when the list isn't signed, or was changed after it was
    for signature in [vec![], hash(b"another list").into_bytes()] {
        let net = Fake::default().body(SUMS_AT, sums.clone().into_bytes()).body(SIGNED_AT, signature);
        assert!(get(&net, &asset(&bytes)).unwrap_err().contains("isn't signed with Cinder's key"));
    }
    // without GitHub's own checksum the list alone decides
    let a = Asset { digest: None, ..asset(&bytes) };
    assert!(get(&served(bytes.clone(), sums.clone()), &a).is_ok());
    let net = Fake::default().body(SIGNED_AT, hash(sums.as_bytes()).into()).body(SUMS_AT, sums.into_bytes()).on(URL, || Ok(reply(200, &[("content-length", "5")], b"hello".to_vec())));
    assert!(get(&net, &asset(&bytes)).unwrap_err().contains("isn't the size"));
}

#[test]
fn an_interrupted_download_leaves_nothing() {
    let bytes = vec![7u8; 100_000];
    let a = asset(&bytes);
    let sums = format!("{}  Cinder.bin\n", hash(&bytes));
    let fake = || Fake::default().body(SUMS_AT, sums.clone().into_bytes()).body(SIGNED_AT, hash(sums.as_bytes()).into());
    // the connection drops, and ends early without saying so
    let half = bytes[..50_000].to_vec();
    let b = half.clone();
    let net = fake().on(URL, move || Ok(Reply { status: 200, headers: vec![], body: Box::new(Drops(b.clone().into(), 18)) }));
    assert_eq!(get(&net, &a).unwrap_err(), "The download didn't finish. The connection to GitHub dropped.");
    assert!(get(&fake().body(URL, half), &a).unwrap_err().contains("stopped partway"));
    // Cancel
    let stop = AtomicBool::new(false);
    let r = download(&fake().body(URL, bytes.clone()), &a, &stop, |_| stop.store(true, Relaxed));
    assert_eq!(r.unwrap_err(), CANCELED);
    // the file vanished, a redirect leads elsewhere, or never ends
    assert!(get(&fake().on(URL, || Ok(reply(404, &[], vec![]))), &a).unwrap_err().contains("no longer"));
    let net = fake().on(URL, || Ok(reply(302, &[("location", "https://example.com/x")], vec![])));
    assert!(get(&net, &a).unwrap_err().contains("isn't GitHub"));
    assert_eq!(net.asked(), [SUMS_AT, SIGNED_AT, URL]);
    assert!(get(&fake().on(URL, || Ok(reply(302, &[("location", URL)], vec![]))), &a).unwrap_err().contains("redirecting"));
}

#[test]
fn sha256_gives_the_published_answers() {
    assert_eq!(hash(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(hash(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(hash(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    assert_eq!(hash(&vec![b'a'; 1_000_000]), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    // around the block edges, where padding goes wrong: 55, 56 and 64 zero bytes
    assert_eq!(hash(&[0; 55]), "02779466cdec163811d078815c633f21901413081449002f24aa3e80f0b88ef7");
    assert_eq!(hash(&[0; 56]), "d4817aa5497628e7c77e6b606107042bbba3130888c5f47a375e6179be789fbb");
    assert_eq!(hash(&[0; 64]), "f5a5fd42d16a20302798ef6ed309979b43003d2320d9f0e8ea9831a92759fb4b");
}

#[test]
fn notes_are_plain_words() {
    assert_eq!(plain("## New\r\n\r\nSee [the **docs**](https://x.y/z) and `this`, [a] (b)\n### More"), "New\n\nSee the docs and this, [a] (b)\nMore");
    assert_eq!(plain("a\u{202e}b\u{7}c\u{2066}"), "abc");
    let long = plain(&"é".repeat(20_000));
    assert!(long.len() < 12_100 && long.ends_with("release's page."));
    for odd in ["](", "[](", "[a](b", "](x)[", ")]([", "#", ""] {
        plain(odd);
    }
}

#[test]
fn a_launch_checks_by_itself_and_the_button_checks_again() {
    let _g = alone();
    let ctx = egui::Context::default();
    let body = serde_json::to_vec(&[release("v999.0.0", false, false), release("v1000.0.0", false, true)]).unwrap();
    let net = Fake::default().body(API, body);
    let u = Updater::with(Box::new(net.clone()));
    let settle = |n: usize| {
        for _ in 0..500 {
            if net.asked().len() >= n && !matches!(u.view().stage, Stage::Checking) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(net.asked().len(), n);
    };
    assert_eq!(u.view().stage, Stage::Idle);
    u.auto(true);
    for _ in 0..3 {
        u.check_by_itself(&ctx);
    }
    settle(1);
    assert_eq!((u.view().stage, u.view().found.unwrap().version), (Stage::Available, v("999.0.0")));
    u.check(&ctx);
    settle(2);
    u.check_by_itself(&ctx);
    settle(2);
    // nothing was downloaded: only the list was asked for
    assert!(net.asked().iter().all(|a| a == API));
}

#[test]
fn a_pc_that_stays_on_checks_every_12_hours() {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let hours = |h: f64| t + Duration::from_secs_f64(h * 3600.0);
    assert!(due(None, t) && !due(Some(t), t) && !due(Some(t), hours(11.99)) && due(Some(t), hours(12.0)) && due(Some(t), hours(80.0)));
    assert!(due(Some(hours(1.0)), t), "the clock was set back");
    // switched off, a start asks nobody
    let net = Fake::default();
    let u = Updater::with(Box::new(net.clone()));
    u.check_by_itself(&egui::Context::default());
    std::thread::sleep(Duration::from_millis(100));
    assert!(net.asked().is_empty());
}

#[test]
fn offline_at_login_tries_again_but_an_answer_ends_it() {
    let _g = alone();
    let ctx = egui::Context::default();
    let tries = |offline: bool| {
        let net = Fake::default().on(API, move || Err(Fail { offline, text: "no".into() }));
        let u = Updater::with(Box::new(net.clone()));
        u.auto(true);
        u.check_now(&ctx, &[0, 0, 0]);
        assert_eq!((u.view().stage, u.view().checked), (Stage::Failed("no".into()), None));
        // the same with a version that was found before (a PC that wakes up without a network)
        let before = net.asked().len();
        u.set(View { stage: Stage::Available, found: Some(demo_release("", true)), latest: None, checked: None });
        u.check_now(&ctx, &[0, 0, 0]);
        assert_eq!((u.view().stage, u.view().found.is_some(), net.asked().len()), (Stage::Available, true, before * 2));
        // switched off, it doesn't go on
        u.auto(false);
        u.check_now(&ctx, &[0, 0, 0]);
        assert_eq!(net.asked().len(), before * 2 + 1);
        before
    };
    assert_eq!((tries(true), tries(false)), (4, 1));
}

#[test]
fn a_failed_check_keeps_what_was_found() {
    let _g = alone();
    let u = Updater::with(Box::new(Fake::default()));
    let fail = || Err(Fail { offline: false, text: "No.".into() });
    u.checked(fail(), Err(String::new()), &v("0.20.0"));
    assert_eq!((u.view().stage, u.view().found), (Stage::Failed("No.".into()), None));
    u.checked(Ok(find(&[release("v0.21.0", false, false)]).unwrap()), Err(String::new()), &v("0.20.0"));
    u.checked(fail(), Err(String::new()), &v("0.20.0"));
    assert_eq!((u.view().stage, u.view().checked.as_deref()), (Stage::Available, Some("Couldn't check just now. No.")));
    // and an answer that nothing is newer clears it
    u.checked(Ok(find(&[release("v0.20.0", false, false)]).unwrap()), Err(String::new()), &v("0.20.0"));
    assert_eq!((u.view().stage, u.view().found), (Stage::UpToDate, None));
}

#[test]
fn a_check_never_disturbs_an_update_under_way() {
    let ctx = egui::Context::default();
    for stage in [Stage::Checking, Stage::Downloading(5), Stage::Ready, Stage::Installing, Stage::Restart(None)] {
        let u = Updater::with(Box::new(Fake::default())); // would panic if asked
        u.set(View { stage: stage.clone(), found: Some(demo_release("", true)), latest: None, checked: None });
        u.check_now(&ctx, &[]);
        assert_eq!(u.view().stage, stage);
        // nor does a second click start a second download or installation
        if stage != Stage::Ready {
            u.download(&ctx);
            u.install(&ctx);
            assert_eq!(u.view().stage, stage);
        }
    }
}

#[test]
fn one_update_at_a_time() {
    let _g = alone();
    let d = temp("lock");
    let p = d.join("update.lock");
    let first = lock(&p).unwrap();
    assert!(lock(&p).is_none());
    // a program that is just being started has a copy of the open file: it must not hold the lock on
    #[cfg(unix)]
    let _copy = first.0.try_clone().unwrap();
    drop(first);
    assert!(lock(&p).is_some());
}

#[test]
fn swapping_is_all_or_nothing() {
    let d = temp("swap");
    let at = |n: &str| d.join(n);
    let text = |n: &str| fs::read_to_string(at(n)).ok();
    for (n, t) in [("app", "old app"), ("helper", "old helper"), ("new-app", "new app"), ("new-helper", "new helper")] {
        fs::write(at(n), t).unwrap();
    }
    fs::write(at("settings.json"), "mine").unwrap();
    // the second file can't be put in place (a full folder stands there and its name for the old one is taken): both stay
    fs::create_dir_all(at("stuck/x")).unwrap();
    fs::create_dir_all(at("stuck.cinder-old/x")).unwrap();
    assert!(swap(&[(at("new-app"), at("app")), (at("new-helper"), at("stuck"))]).unwrap_err().contains("unchanged"));
    assert_eq!(text("app").as_deref(), Some("old app"));
    assert!(at("stuck/x").exists() && !at("app.cinder-new").exists() && !at("stuck.cinder-new").exists());
    // a missing new file changes nothing either
    assert!(swap(&[(at("new-app"), at("app")), (at("gone"), at("helper"))]).is_err());
    assert_eq!((text("app").as_deref(), text("helper").as_deref()), (Some("old app"), Some("old helper")));

    swap(&[(at("new-app"), at("app")), (at("new-helper"), at("helper"))]).unwrap();
    assert_eq!((text("app").as_deref(), text("helper").as_deref(), text("settings.json").as_deref()), (Some("new app"), Some("new helper"), Some("mine")));
    assert_eq!(text("app.cinder-old").as_deref(), Some("old app"));
}

#[test]
fn the_next_start_says_how_it_went() {
    let _g = alone();
    let u = Updater::with(Box::new(Fake::default()));
    let _ = fs::remove_dir_all(work_dir());
    assert_eq!(u.after_restart(), None);
    let mine = env!("CARGO_PKG_VERSION");
    for (o, ok, says) in [
        (Outcome { version: mine.into(), error: None }, true, format!("Cinder was updated to {mine}.")),
        (Outcome { version: "999.0.0".into(), error: None }, false, format!("Cinder wasn't updated to 999.0.0: this is still {mine}.")),
        (Outcome { version: "999.0.0".into(), error: Some("Why.".into()) }, false, "Cinder wasn't updated. Why.".into()),
    ] {
        note(&o);
        assert_eq!(u.after_restart(), Some((says, ok)));
        assert!(!work_dir().exists());
        assert_eq!(u.after_restart(), None);
    }
}

#[test]
fn junk_isnt_unpacked() {
    let d = temp("junk");
    for f in [Family::Setup, Family::Portable] {
        assert!(unpack(f, b"<html>not a program</html>", &v("1.0.0"), &d.join("w")).unwrap_err().contains("doesn't contain"), "{f:?}");
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    /// A release's archive with stand-ins for its programs.
    /// Its program answers `--version`, after waiting (5 s at most) while there's a file `d/hold`.
    fn tarball(d: &Path, version: &str, install: &str) -> Vec<u8> {
        let wait = format!("n=0; while [ -e '{0}/hold' ] && [ $n -lt 100 ]; do : > '{0}/waiting'; n=$((n+1)); sleep 0.05; done", d.display());
        let name = format!("Cinder-{version}-linux-x86_64");
        let top = d.join(&name);
        fs::create_dir_all(&top).unwrap();
        fs::write(top.join("cinder"), format!("#!/bin/sh\nif [ \"$1\" = --version ]; then {wait}; echo Cinder Beta {version}; exit; fi\n{install}\n")).unwrap();
        fs::write(top.join("cinder-helper"), format!("helper {version}")).unwrap();
        fs::write(top.join("README.txt"), "read me").unwrap();
        let out = Command::new("tar").arg("-C").arg(d).args(["-czf", "-", &name]).output().unwrap();
        assert!(out.status.success());
        out.stdout
    }

    fn old_copy(d: &Path, installed: bool) -> Copy {
        let home = d.join("app");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("cinder"), "old app").unwrap();
        fs::write(home.join("cinder-helper"), "old helper").unwrap();
        Copy { exe: home.join("cinder"), family: Family::Tarball, installed }
    }

    #[test]
    fn a_folder_copy_is_updated_from_the_archive() {
        let _g = alone();
        let d = temp("folder");
        let copy = old_copy(&d, false);
        let files = unpack(Family::Tarball, &tarball(&d, "0.21.0", ""), &v("0.21.0"), &work_dir()).unwrap();
        // nothing has changed yet
        assert_eq!(fs::read_to_string(&copy.exe).unwrap(), "old app");
        assert_eq!(apply(&copy, &files, "", &v("0.21.0")), Ok(true));
        assert_eq!(says_version(&copy.exe), Ok(v("0.21.0")));
        assert_eq!(fs::read_to_string(copy.dir().join("cinder-helper")).unwrap(), "helper 0.21.0");
    }

    #[test]
    fn a_wrong_or_broken_program_is_turned_away() {
        let _g = alone();
        let d = temp("wrong");
        let e = unpack(Family::Tarball, &tarball(&d, "0.20.5", ""), &v("0.21.0"), &work_dir()).unwrap_err();
        assert_eq!(e, "The download says it's Cinder 0.20.5, not 0.21.0, so it wasn't installed.");
        assert!(unpack(Family::Tarball, b"junk", &v("0.21.0"), &work_dir()).is_err());
        // an archive without the helper
        fs::remove_file(d.join("Cinder-0.20.5-linux-x86_64/cinder-helper")).unwrap();
        let out = Command::new("tar").arg("-C").arg(&*d).args(["-czf", "-", "Cinder-0.20.5-linux-x86_64"]).output().unwrap();
        assert!(unpack(Family::Tarball, &out.stdout, &v("0.20.5"), &work_dir()).unwrap_err().contains("doesn't contain"));
    }

    #[test]
    fn a_failed_installation_leaves_the_old_version() {
        let _g = alone();
        let d = temp("failed");
        let copy = old_copy(&d, true);
        let unpacked = |script: &str| unpack(Family::Tarball, &tarball(&d, "0.21.0", script), &v("0.21.0"), &work_dir()).unwrap();
        assert_eq!(apply(&copy, &unpacked("echo Couldn\\'t install: disk full >&2; exit 1"), "", &v("0.21.0")), Err("Couldn't install: disk full".into()));
        assert!(apply(&copy, &unpacked("exit 0"), "", &v("0.21.0")).unwrap_err().contains("isn't the new version"));
        assert_eq!(fs::read_to_string(&copy.exe).unwrap(), "old app");
        assert!(!work_dir().join("result.json").exists());
        // and one that works
        let script = format!("cp \"$0\" '{}'.new && mv '{0}'.new '{0}'", copy.exe.display()).replace("{0}", &copy.exe.display().to_string());
        assert_eq!(apply(&copy, &unpacked(&script), "", &v("0.21.0")), Ok(true));
        assert_eq!(says_version(&copy.exe), Ok(v("0.21.0")));
    }

    #[test]
    fn the_copy_the_menu_opens_is_the_one_updated() {
        let d = temp("settle");
        let (menu, here) = (d.join("share/cinder"), d.join("Cinder-0.20.0"));
        fs::create_dir_all(&here).unwrap();
        fs::write(here.join("cinder"), "x").unwrap();
        // nothing installed: the folder it runs from, also after its file was replaced
        assert_eq!(Copy::settle(here.join("cinder"), &menu), (here.join("cinder"), false));
        assert_eq!(Copy::settle(here.join("cinder (deleted)"), &menu), (here.join("cinder"), false));
        fs::create_dir_all(&menu).unwrap();
        fs::write(menu.join("cinder"), "x").unwrap();
        for running in [here.join("cinder"), menu.join("cinder"), menu.join("cinder (deleted)")] {
            assert_eq!(Copy::settle(running, &menu), (menu.join("cinder"), true));
        }
        // a build from source stays what it is
        fs::write(here.join(".cargo-lock"), "").unwrap();
        assert_eq!(Copy::settle(here.join("cinder"), &menu), (here.join("cinder"), false));
    }

    /// The whole way from the list to "Restart required", through the same steps the window takes.
    #[test]
    fn from_the_list_to_ready() {
        let _g = alone();
        let (d, ctx) = (temp("ready"), egui::Context::default());
        // (this test program isn't installed, so its update waits beside it)
        let stage = Copy::this().unwrap().stage();
        assert_eq!(stage.parent(), std::env::current_exe().unwrap().parent());
        let bytes = tarball(&d, "999.0.0", "");
        let mut r = release("v999.0.0", false, false);
        r["assets"][0] = file("v999.0.0", "Cinder-999.0.0-linux-x86_64.tar.gz", &bytes);
        let at = |n: &str| format!("{REPO}/releases/download/v999.0.0/{n}");
        let sums = format!("{}  Cinder-999.0.0-linux-x86_64.tar.gz\n", hash(&bytes)).into_bytes();
        let net = Fake::default().body(API, serde_json::to_vec(&[r]).unwrap()).body(&at(SIGNATURE), hash(&sums).into()).body(&at(SUMS), sums).body(&at("Cinder-999.0.0-linux-x86_64.tar.gz"), bytes);
        let u = Updater::with(Box::new(net.clone()));
        u.check_now(&ctx, &[]);
        assert_eq!((u.view().stage, net.asked().len()), (Stage::Available, 1));
        let until = |what: &str, done: &dyn Fn() -> bool| {
            for _ in 0..500 {
                if done() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("{what}: {:?}", u.view().stage);
        };
        // a Cancel after the last byte, while the new program is being checked, still counts
        fs::write(d.join("hold"), "").unwrap();
        u.download(&ctx);
        until("being checked", &|| d.join("waiting").exists());
        u.cancel();
        fs::remove_file(d.join("hold")).unwrap();
        until("canceled", &|| !matches!(u.view().stage, Stage::Downloading(_)));
        assert_eq!(u.view().stage, Stage::Available);
        assert!(u.0.staged.lock().unwrap().is_none() && !stage.exists());
        // and it doesn't spoil the next try
        u.download(&ctx);
        until("downloaded", &|| !matches!(u.view().stage, Stage::Downloading(_)));
        assert_eq!(u.view().stage, Stage::Ready);
        // it holds the lock until it's installed or Cinder ends
        assert!(lock(&lock_path()).is_none() && u.after_restart().is_none() && stage.join("cinder").exists());
        drop(u);
        assert!(lock(&lock_path()).is_some());
        let _ = fs::remove_dir_all(&stage);
    }
}

/// The window itself, with its buttons really clicked.
mod window {
    use super::*;
    use crate::app::{App, Page};
    use egui_kittest::{Harness, kittest::Queryable};

    fn harness(net: &Fake) -> Harness<'static, App> {
        let net = net.clone();
        let mut h = Harness::builder().with_size(egui::vec2(1320.0, 4000.0)).build_eframe(move |cc| {
            let mut app = App::build(&cc.egui_ctx, false, None);
            app.update = Updater::with(Box::new(net));
            app.setup_needed = false;
            app
        });
        h.run_steps(3);
        h
    }

    fn click(h: &mut Harness<App>, label: &str) {
        h.get_by_label(label).click();
        for _ in 0..200 {
            h.run_steps(1);
            if !matches!(h.state().update.view().stage, Stage::Idle | Stage::Checking) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        h.run_steps(3);
    }

    #[test]
    fn the_button_finds_an_update_and_waits_for_a_yes() {
        let _g = alone();
        let net = Fake::default().body(API, serde_json::to_vec(&[release("v999.0.0", false, false), release("v1000.0.0-beta.1", false, true)]).unwrap());
        let mut h = harness(&net);
        // a test's window makes no check by itself, and says nothing
        assert!(net.asked().is_empty() && h.query_by_label("Update available").is_none());
        h.state_mut().page = Page::Settings;
        h.run_steps(3);
        click(&mut h, "Check for updates");
        assert_eq!(net.asked(), [API]);
        let app = h.state();
        assert_eq!((app.update.view().stage, app.update.view().found.unwrap().version), (Stage::Available, v("999.0.0")));
        h.get_by_label("Update available: Cinder 999.0.0");
        h.get_by_label_contains("One thing");
        // elsewhere, the notice; it leads back here, or goes away until the next start
        h.state_mut().page = Page::Overview;
        h.run_steps(3);
        h.get_by_label("Update available");
        h.get_by_label(&format!("Cinder 999.0.0 is out. You have {}.", env!("CARGO_PKG_VERSION")));
        click(&mut h, "View update");
        assert!(h.state().page == Page::Settings);
        h.state_mut().page = Page::Overview;
        h.run_steps(3);
        click(&mut h, "Later");
        assert!(h.query_by_label("Update available").is_none());
        // all of that without fetching a single file
        assert_eq!(net.asked(), [API]);
    }

    #[test]
    fn the_button_says_when_there_is_nothing_newer_or_it_failed() {
        let _g = alone();
        let same = serde_json::to_vec(&[release("v0.19.2", false, false), release("v3.0.0-beta.18", false, true)]).unwrap();
        for (net, says) in [
            (Fake::default().body(API, same), "You're running the latest version of Cinder."),
            (Fake::default().on(API, || Ok(reply(502, &[], vec![]))), "Couldn't check for updates. GitHub is having trouble right now (error 502). Try again later."),
        ] {
            let mut h = harness(&net);
            h.state_mut().page = Page::Settings;
            h.run_steps(3);
            click(&mut h, "Check for updates");
            h.get_by_label(says);
            assert!(h.query_by_label("Download and install").is_none());
            h.state_mut().page = Page::Overview;
            h.run_steps(3);
            assert!(h.query_by_label("Update available").is_none());
        }
    }

    /// A real update to GitHub's newest stable release, through the window's own buttons. This program replaces itself,
    /// so it only runs as a copy in a throwaway home, in a folder called "cinder-e2e", built with an older version.
    #[test]
    #[ignore]
    fn live_update() {
        let me = std::env::current_exe().unwrap();
        assert!(me.to_string_lossy().contains("cinder-e2e"), "only as a copy in a throwaway folder");
        let mut h = harness(&Fake::default());
        h.state_mut().update = Updater::default();
        h.state_mut().page = Page::Settings;
        h.run_steps(3);
        let copy = Copy::this().unwrap();
        println!("this is {} (installed: {})", installed(), copy.installed);
        click(&mut h, "Check for updates");
        let r = h.state().update.view().found.expect("a newer release");
        println!("found {}: {} bytes of notes, {:?}", r.version, r.notes.len(), r.asset);
        assert!(r.version > installed() && r.asset.is_ok());
        let wait = |h: &mut Harness<App>, label: &str, busy: fn(&Stage) -> bool| {
            h.get_by_label(label).click();
            h.run_steps(1);
            let (t, mut seen) = (std::time::Instant::now(), 0);
            while busy(&h.state().update.view().stage) && t.elapsed().as_secs() < 120 {
                h.step();
                seen += 1;
                std::thread::sleep(Duration::from_millis(5));
            }
            h.run_steps(2);
            println!("{label}: {:?} after {:.1} s, {seen} frames drawn meanwhile", h.state().update.view().stage, t.elapsed().as_secs_f32());
        };
        wait(&mut h, "Download and install", |s| matches!(s, Stage::Downloading(_)));
        assert_eq!(h.state().update.view().stage, Stage::Ready);
        assert_eq!(fs::read(&me).unwrap().len(), fs::metadata("/proc/self/exe").unwrap().len() as usize); // untouched so far
        wait(&mut h, "Restart and update", |s| matches!(s, Stage::Installing));
        assert_eq!(h.state().update.view().stage, Stage::Restart(Some(me.clone())));
        assert_eq!(says_version(&me), Ok(r.version.clone()));
        h.run_steps(2);
        println!("result file: {}", fs::read_to_string(work_dir().join("result.json")).unwrap());
    }

    #[test]
    fn restarting_waits_for_other_work() {
        let _g = alone();
        let mut h = harness(&Fake::default());
        crate::pages::update::demo(h.state_mut(), Stage::Ready, true);
        h.state_mut().busy = Some("Formatting…");
        h.run_steps(3);
        h.get_by_label("Wait for what Cinder is doing now to finish, then restart.");
        h.get_by_label("Restart and update").click();
        h.run_steps(3);
        assert_eq!(h.state().update.view().stage, Stage::Ready);
    }

    #[test]
    fn the_notice_leads_to_the_card_the_first_time_too() {
        let _g = alone();
        let mut h = harness(&Fake::default());
        h.set_size(egui::vec2(1280.0, 720.0));
        crate::pages::update::demo(h.state_mut(), Stage::Available, true);
        h.state_mut().page = Page::Overview;
        h.run_steps(3);
        h.get_by_label("View update").click();
        h.run_steps(8);
        let r = h.get_by_label("Download and install").rect();
        assert!(r.top() > 0.0 && r.bottom() < 720.0, "{r:?}");
    }

    #[test]
    fn a_download_that_fails_elsewhere_is_noticed() {
        let _g = alone();
        let mut h = harness(&Fake::default());
        crate::pages::update::demo(h.state_mut(), Stage::Failed("The connection dropped.".into()), true);
        h.state_mut().page = Page::Overview;
        h.run_steps(3);
        h.get_by_label("Update failed");
        h.get_by_label("The connection dropped.");
        // work under way holds back the restart, and nothing else does
        h.state_mut().busy = Some("Formatting…");
        h.state_mut().update.set(View { stage: Stage::Restart(Some("/nonexistent/cinder".into())), found: None, latest: None, checked: None });
        h.run_steps(3);
        assert!(!h.state().closing_for_update);
        h.state_mut().busy = None;
        h.run_steps(3);
        assert!(h.state().closing_for_update);
    }

    #[test]
    fn a_failed_update_is_told_until_its_read() {
        let _g = alone();
        let mut h = harness(&Fake::default());
        h.state_mut().update_failed = Some("Cinder wasn't updated. Why.".into());
        h.run_steps(3);
        h.get_by_label("Update failed");
        h.get_by_label("Cinder wasn't updated. Why.");
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.query_by_label("Update failed").is_none());
    }

    #[test]
    fn a_release_without_a_file_for_this_pc_is_explained() {
        let _g = alone();
        let mut h = harness(&Fake::default());
        crate::pages::update::demo(h.state_mut(), Stage::Available, false);
        h.run_steps(3);
        h.get_by_label_contains("Cinder can't install it by itself.");
        assert!(h.query_by_label("Download and install").is_none() && h.query_by_label("Release page").is_some());
    }
}

/// Made with minisign 0.12 and two throwaway keys: `list` signed by the first, by the second, and by the first the old way (-l).
#[test]
fn only_cinders_key_signs_a_checksum_list() {
    let list = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  Cinder-0.99.0-Setup-x64.exe\n";
    let key = "RWRMNaIjfZBM9GNEqjmDSLPIQ1wCTj6oJ7H4FKLlGYktb9rMJGNaOKMl";
    let file = |sig: &str, global: &str| format!("untrusted comment: signature from minisign secret key\n{sig}\ntrusted comment: Cinder 0.99.0\n{global}\n");
    let good = file("RURMNaIjfZBM9MOakDLRDgupg4bOegXNG2zbtsFJvBTjCd+0Flyq6RsAuLtxGxvv3j5UVQ7G0dA73IBSOSyjJvxWysCWZToTkAc=", "sOF4UPrJDs7XHC3OM4vJwfAUVDYBc9x9mgsxTX9EY+/Cehjp2bX7JJsKWSLAfB3hPz7uGjL4DEcxZduMyaV6Bg==");
    let other = file("RURzuyjOPDrioJ8Evreda0xhFsL8NBASqhF6+lhQGtIv9FiD+l5db0+zK7H1qrHowsMi2qlvKfvn/vq08XKf43BtqivwxAHbRwc=", "ScgGXu7HTWM90QxWpwu8OpvKLGdBg9Lteo6RO1pHcua0zqQXvc3dQs7RX6Q+LJco8o5LWpZkN//AyRZtgieRDg==");
    let old_way = file("RWRMNaIjfZBM9HmQvtCVOQ3HVflubcp6PfzB+/uHExNAOh2wuAdmUXoSaUIhzKBHckM/AU/vrAo/Kgd50CCIx5Br3Yy/LrNaYgE=", "DgJewVRUIdoWPXmJh2qbsS38meX2itbEFGMCTuQTMb4QquKaYXnUPuOEZFqDGaibimPzC9WKt7L9q67VqkO2Bg==");
    assert!(signed_by(key, list, good.as_bytes()));
    assert!(!signed_by(key, &list[1..], good.as_bytes()));
    for bad in [other.as_str(), &old_way, &good.replace("0.99.0", "0.99.1"), "", "\u{0}", good.lines().next().unwrap()] {
        assert!(!signed_by(key, list, bad.as_bytes()), "{bad}");
    }
    assert!(!signed_by("", list, good.as_bytes()) && !signed_by(key, list, b"\xff"));
    // the kind minisign 2 makes (SLH-DSA), which Cinder's own key is
    let (key2, good2) = ("U0yoOt2dcvRhfW8uLgwXYbVCtQ0TOMdPZatcUzjBam22sZ6oFOzZ0Uxk", include_str!("slh-dsa.minisig"));
    assert!(signed_by(key2, list, good2.as_bytes()));
    assert!(!signed_by(key2, &list[1..], good2.as_bytes()) && !signed_by(key2, list, good2.replace("0.99.0", "0.99.1").as_bytes()));
    assert!(!signed_by("U0xxF/s+XNMLRV4XTjnP4Dt/hakzokFMcQdNl595LXouBBos92VJvD1z", list, good2.as_bytes()) && !signed_by(KEY, list, good2.as_bytes()));
    assert!(!signed_by(key2, list, good.as_bytes()) && !signed_by(key, list, good2.as_bytes()));
}

/// Without it Cinder could never update itself again.
#[test]
fn the_release_key_is_in_place() {
    assert!(minisign_verify::PublicKey::from_base64(KEY).is_ok(), "put the public key in KEY: docs/release-signing.md");
}
