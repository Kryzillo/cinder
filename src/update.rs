//! Updating Cinder from its own GitHub releases: finding the newest one (stable, unless the user also wants pre-releases), downloading and checking the right
//! file, and installing it once the user says so. The Settings page draws it (pages/update.rs).
//!
//! What a release may do here is narrow on purpose. Its version comes from a plain x.y.z or x.y.z-pre.n tag, every address is put
//! together from Cinder's own repository and only compared with what GitHub's answer says, redirects are followed to
//! GitHub's hosts alone, and nothing is written down as a program before its size and SHA-256 match. The checksum list has to
//! be signed with a key that isn't on GitHub (`KEY`), so a stolen GitHub account can't make Cinder install anything.

use crate::tune::unix_now;
use crate::{diag, settings, sys};
use semver::Version;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

const REPO: &str = crate::pages::prefs::REPO;
const API: &str = "https://api.github.com/repos/Kryzillo/cinder/releases?per_page=100";
/// Cinder's files are about 7 MB; more than this isn't one of them.
const MAX_FILE: u64 = 200 << 20;
const MAX_ANSWER: u64 = 8 << 20;
/// The public half of the key releases are signed with (minisign; docs/release-signing.md). Copies of Cinder with this
/// key install nothing signed with another one.
const KEY: &str = "U0w0bkaP3CaQEmfiyVwhzNKibO9Yon0DWXlLDGvBCr/WTkWNAfqQGdjL";
/// The signature of `SUMS`. Not "SHA256SUMS….minisig": Beta 0.20.0 to 0.21.2 take any file that starts like that for the
/// checksum list itself.
const SIGNATURE: &str = "CHECKSUMS.minisig";
const SUMS: &str = "SHA256SUMS.txt";

pub fn installed() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo only builds valid versions")
}

// ---- what GitHub offers ----

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    pub page: String,
    /// The file for this copy of Cinder, or why there's none it can install by itself.
    pub asset: Result<Asset, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    url: String,
    /// GitHub's own SHA-256 of the file, in hex.
    digest: Option<String>,
    /// The addresses of the release's checksum list and of its signature.
    sums: String,
    signature: String,
}

/// Which of a release's files a copy of Cinder is updated with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Family {
    Tarball,
    Setup,
    Portable,
}

/// "v0.21.0" or "0.21.0". None for a pre-release tag (v3.0.0-beta.18, v1.0.0-rc.1) and for anything else.
fn stable(tag: &str) -> Option<Version> {
    let v = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    (v.pre.is_empty() && v.build.is_empty()).then_some(v)
}

/// "v0.22.0-pre.1", as Cinder's pre-releases are tagged since Beta 0.20.0. Not the older v3.0.0-beta.18, which would
/// count as newer than everything.
fn pre_release(tag: &str) -> Option<Version> {
    let v = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    let ours = v.pre.strip_prefix("pre.").is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
    (ours && v.build.is_empty()).then_some(v)
}

/// The newest release in GitHub's list, whatever order it's in: a stable one, or with `pre` also a pre-release. Err when the answer can't be read or lists none.
fn newest(json: &[u8], family: Family, arch: &str, pre: bool) -> Result<Release, String> {
    let list: serde_json::Value = serde_json::from_slice(json).map_err(|_| UNREADABLE)?;
    let best = list
        .as_array()
        .ok_or(UNREADABLE)?
        .iter()
        // a release that doesn't say it's no draft and whether it's a pre-release isn't offered, nor one whose tag
        // says otherwise
        .filter(|r| r["draft"] == false)
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            Some((if r["prerelease"].as_bool()? { pre_release(tag).filter(|_| pre)? } else { stable(tag)? }, r))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    let (version, r) = best.ok_or("GitHub doesn't list a finished release of Cinder right now.")?;
    let tag = r["tag_name"].as_str().unwrap_or_default();
    Ok(Release {
        notes: plain(r["body"].as_str().unwrap_or_default()),
        page: format!("{REPO}/releases/tag/{tag}"),
        asset: pick(r["assets"].as_array().map_or(&[][..], |a| a), tag, family, arch),
        version,
    })
}

const UNREADABLE: &str = "GitHub's answer about Cinder's releases couldn't be read.";

/// The one file made for this system. Names have changed between releases and may again, so they're told by the words
/// in them, never by position; source archives aren't in this list at all, and nothing named like one is taken. The
/// version has to be in the name: that ties a signed checksum to it, so an old release can't be passed off as a new one, nor a
/// pre-release as the finished version.
fn pick(assets: &[serde_json::Value], tag: &str, family: Family, arch: &str) -> Result<Asset, String> {
    let named = |a: &serde_json::Value| {
        let n = a["name"].as_str()?;
        let plain = n.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) && a["state"].as_str().is_none_or(|s| s == "uploaded");
        plain.then(|| (n.to_string(), n.to_ascii_lowercase()))
    };
    let arch: &[&str] = match arch {
        "x86_64" => &["x86_64", "x64", "amd64"],
        "aarch64" => &["aarch64", "arm64"],
        _ => &[],
    };
    let start = format!("cinder-{}-", tag.trim_start_matches('v').to_ascii_lowercase());
    let ours = |n: &str| {
        let what = match family {
            Family::Tarball => n.contains("linux") && n.ends_with(".tar.gz"),
            Family::Setup => (n.contains("setup") || n.contains("installer")) && n.ends_with(".exe"),
            Family::Portable => n.contains("windows") && n.contains("portable") && n.ends_with(".zip"),
        };
        what && n.strip_prefix(&start).is_some_and(|rest| !rest.starts_with("pre.")) && !n.contains("source") && n.split(['-', '.']).any(|w| arch.contains(&w))
    };
    let mut found = assets.iter().filter(|a| named(a).is_some_and(|n| ours(&n.1)));
    let (Some(a), None) = (found.next(), found.next()) else {
        return Err("This release has no file for your system that Cinder can install by itself.".into());
    };
    // the address is Cinder's own to know: one that differs in GitHub's answer means the answer isn't right
    let at = |a: &serde_json::Value| {
        let url = format!("{REPO}/releases/download/{tag}/{}", named(a)?.0);
        (a["browser_download_url"].as_str() == Some(&url)).then_some(url)
    };
    let url = at(a).ok_or("GitHub's answer gives an unexpected address for this release's file, so Cinder won't download it.")?;
    let size = a["size"].as_u64().filter(|s| (1..=MAX_FILE).contains(s)).ok_or("GitHub's answer gives an impossible size for this release's file.")?;
    let digest = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).filter(|d| is_hash(d)).map(str::to_ascii_lowercase);
    let beside = |name: &str| assets.iter().find(|a| named(a).is_some_and(|n| n.0 == name)).and_then(at);
    let (Some(sums), Some(signature)) = (beside(SUMS), beside(SIGNATURE)) else {
        return Err("This release isn't signed, so Cinder can't tell whether a download is genuine.".into());
    };
    Ok(Asset { name: named(a).unwrap_or_default().0, size, url, digest, sums, signature })
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Release notes without their Markdown marks, and without characters that could rearrange the text around them.
fn plain(md: &str) -> String {
    const MOST: usize = 12_000;
    let mut out = String::new();
    for line in md.lines() {
        let line = line.trim_end();
        let line = if line.starts_with('#') { line.trim_start_matches('#').trim_start() } else { line };
        let mut rest = line;
        // [words](address) → words
        while let Some((before, words, after)) = rest.find("](").and_then(|m| {
            let open = rest[..m].rfind('[')?;
            let close = m + 2 + rest[m + 2..].find(')')?;
            Some((&rest[..open], &rest[open + 1..m], &rest[close + 1..]))
        }) {
            out.push_str(before);
            out.push_str(words);
            rest = after;
        }
        out.push_str(rest);
        out.push('\n');
        if out.len() > MOST {
            break;
        }
    }
    let mut out: String = out.replace("**", "").replace('`', "");
    out.retain(|c| c == '\n' || !(c.is_control() || ('\u{202a}'..='\u{202e}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c)));
    if out.len() > MOST {
        let cut = (0..=MOST).rev().find(|i| out.is_char_boundary(*i)).unwrap_or(0);
        out.truncate(cut);
        out.push_str("…\nThe rest is on the release's page.");
    }
    out.trim().to_string()
}

// ---- the connection ----

/// Why a request got no answer. `offline`: GitHub was never reached, or didn't answer in time.
#[derive(Clone, Debug, PartialEq)]
pub struct Fail {
    offline: bool,
    text: String,
}

impl From<String> for Fail {
    fn from(text: String) -> Self {
        Fail { offline: false, text }
    }
}

pub struct Reply {
    status: u16,
    /// Names in lower case.
    headers: Vec<(String, String)>,
    body: Box<dyn Read + Send>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0 == name).map(|h| h.1.as_str())
    }
}

/// One GET without following redirects. The tests answer in GitHub's place.
pub trait Net: Send + Sync {
    fn get(&self, url: &str) -> Result<Reply, Fail>;
    /// Whether a release's checksum list is signed with Cinder's key. (Here so that tests can stand in for the key.)
    fn signed(&self, sums: &[u8], signature: &[u8]) -> bool {
        signed_by(KEY, sums, signature)
    }
}

/// The system's curl. Certificates are always checked: `-q` leaves out a .curlrc that might say otherwise.
struct Curl;

impl Net for Curl {
    fn get(&self, url: &str) -> Result<Reply, Fail> {
        let mut c = sys::curl();
        c.args(["-q", "-sS", "-i", "--suppress-connect-headers", "--globoff", "--proto", "=https", "--connect-timeout", "10", "--max-time", "1800"]);
        // a connection that stalls gives up instead of hanging
        c.args(["--speed-limit", "500", "--speed-time", "30", "-A", "Cinder"]);
        // only a release's file takes long: a list of releases or a game's cover is small
        if !github_file(url) {
            c.args(["--max-time", "30"]);
        }
        if url.starts_with("https://api.github.com/") {
            c.args(["-H", "Accept: application/vnd.github+json"]);
        }
        let mut child = c.arg(url).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "Updating needs curl, which isn't installed on this PC.".to_string(),
            _ => format!("Couldn't start curl: {e}"),
        })?;
        let out = child.stdout.take().ok_or_else(|| "Couldn't read from curl.".to_string())?;
        read_reply(CurlBody { child, out: BufReader::new(out) })
    }
}

struct CurlBody {
    child: Child,
    out: BufReader<ChildStdout>,
}

impl Read for CurlBody {
    /// The end of the output is only the end of the file if curl says so.
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.out.read(buf)?;
        if n == 0 && !buf.is_empty() {
            let code = self.child.wait()?.code();
            if code != Some(0) {
                return Err(std::io::Error::other(CurlExit(code)));
            }
        }
        Ok(n)
    }
}

impl Drop for CurlBody {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Debug)]
struct CurlExit(Option<i32>);

impl std::fmt::Display for CurlExit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.0 {
            Some(5..=7) => write!(f, "Couldn't reach GitHub. Check that this PC is online."),
            Some(28) => write!(f, "GitHub took too long to answer. The connection may be very slow or dropping."),
            Some(35 | 51 | 53 | 54 | 58..=60 | 77 | 83 | 90 | 91) => write!(f, "Couldn't set up a secure connection to GitHub, so nothing was read."),
            Some(18 | 52 | 55 | 56 | 92) => write!(f, "The connection to GitHub dropped."),
            Some(c) => write!(f, "The connection to GitHub failed (curl error {c})."),
            None => write!(f, "The connection to GitHub was stopped."),
        }
    }
}

impl std::error::Error for CurlExit {}

fn read_fail(e: std::io::Error) -> Fail {
    let offline = e.get_ref().and_then(|e| e.downcast_ref::<CurlExit>()).is_some_and(|c| matches!(c.0, Some(5..=7 | 28)));
    Fail { offline, text: e.to_string() }
}

/// Splits what curl printed into the status, the headers and the rest. (Passes over 1xx answers.)
fn read_reply(body: impl Read + Send + 'static) -> Result<Reply, Fail> {
    let mut r = BufReader::new(body);
    let line = |r: &mut BufReader<_>| -> Result<String, Fail> {
        let mut b = Vec::new();
        Read::take(&mut *r, 16 << 10).read_until(b'\n', &mut b).map_err(read_fail)?;
        if b.last() == Some(&b'\n') { Ok(String::from_utf8_lossy(&b).trim_end().to_string()) } else { Err(UNREADABLE.to_string().into()) }
    };
    loop {
        let first = line(&mut r)?;
        let status = first.strip_prefix("HTTP/").and_then(|l| l.split(' ').nth(1)?.parse::<u16>().ok()).ok_or_else(|| UNREADABLE.to_string())?;
        let mut headers = Vec::new();
        loop {
            let l = line(&mut r)?;
            if l.is_empty() {
                break;
            }
            if headers.len() >= 200 {
                return Err(UNREADABLE.to_string().into());
            }
            if let Some((k, v)) = l.split_once(':') {
                headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
        }
        if status >= 200 {
            return Ok(Reply { status, headers, body: Box::new(r) });
        }
    }
}

/// Reads all of it, or fails: never more than `most`.
fn read_all(body: Box<dyn Read + Send>, most: u64) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::new();
    body.take(most + 1).read_to_end(&mut out).map_err(read_fail)?;
    if out.len() as u64 > most { Err(UNREADABLE.to_string().into()) } else { Ok(out) }
}

/// What `url` answers with, if that is no more than `most` bytes. One GET: a redirect is no answer, so nothing is
/// followed anywhere. Err(true) when the server wasn't reached or didn't answer in time.
fn small(net: &dyn Net, url: &str, most: u64) -> Result<Vec<u8>, bool> {
    let r = net.get(url).map_err(|e| e.offline)?;
    if r.status != 200 {
        return Err(false);
    }
    read_all(r.body, most).map_err(|e| e.offline)
}

/// A game's cover from Epic's server, for the game library (games/covers.rs, which decides what may be asked for and
/// when): the same curl as an update, so https only and certificates checked. Never more than a cover's size.
pub fn cover(url: &str) -> Result<Vec<u8>, bool> {
    small(&Curl, url, crate::games::art::MAX_FILE)
}

/// What a status other than 200 means.
fn refused(r: &Reply) -> String {
    match r.status {
        403 | 429 => {
            let wait = r.header("retry-after").and_then(|v| v.parse::<u64>().ok());
            let spent = r.header("x-ratelimit-remaining") == Some("0");
            let reset = r.header("x-ratelimit-reset").filter(|_| spent).and_then(|v| v.parse::<u64>().ok()).map(|t| t.saturating_sub(unix_now()));
            let when = match wait.or(reset) {
                Some(s) if s <= 24 * 3600 => match s.div_ceil(60).max(1) {
                    1 => "in a minute".to_string(),
                    m => format!("in about {m} minutes"),
                },
                _ => "later".into(),
            };
            format!("GitHub limits how often a PC may ask, and that limit is used up. Try again {when}.")
        }
        404 => "Cinder's releases can't be found on GitHub right now.".into(),
        500..=599 => format!("GitHub is having trouble right now (error {}). Try again later.", r.status),
        s => format!("GitHub gave an unexpected answer (error {s})."),
    }
}

/// Asks GitHub for the newest release (`newest`).
fn check(net: &dyn Net, family: Family, arch: &str, pre: bool) -> Result<Release, Fail> {
    let r = net.get(API)?;
    if r.status != 200 {
        return Err(refused(&r).into());
    }
    Ok(newest(&read_all(r.body, MAX_ANSWER)?, family, arch, pre)?)
}

/// Whether `url` is an address GitHub serves its releases' files from.
fn github_file(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let clean = url.bytes().all(|c| c.is_ascii_graphic() && c != b'\\');
    clean && (host == "github.com" || host.strip_suffix(".githubusercontent.com").is_some_and(|h| !h.is_empty() && h.bytes().all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))))
}

/// A release's file as a stream: GitHub answers with a redirect to its storage.
fn open_file(net: &dyn Net, url: &str) -> Result<Reply, String> {
    let mut url = url.to_string();
    for _ in 0..4 {
        if !github_file(&url) {
            return Err("GitHub pointed the download somewhere that isn't GitHub, so it was stopped.".into());
        }
        let r = net.get(&url).map_err(|e| e.text)?;
        match (r.status, r.header("location")) {
            (200, _) => return Ok(r),
            (301 | 302 | 303 | 307 | 308, Some(to)) => url = to.to_string(),
            (404, _) => return Err("This release's file is no longer on GitHub. Check for updates again.".into()),
            _ => return Err(refused(&r)),
        }
    }
    Err("GitHub kept redirecting the download, so it was stopped.".into())
}

/// The file's SHA-256 according to the release's checksum list ("<hash>  <name>" lines, as sha256sum writes them).
fn listed(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, n) = l.trim().split_once(char::is_whitespace)?;
        (n.trim_start().trim_start_matches('*') == name && is_hash(hash)).then(|| hash.to_ascii_lowercase())
    })
}

/// Whether `signature` (a minisign file) is `key`'s for `data`. Not minisign's oldest kind, which signs without
/// hashing first.
fn signed_by(key: &str, data: &[u8], signature: &[u8]) -> bool {
    let key = minisign_verify::PublicKey::from_base64(key);
    let signature = std::str::from_utf8(signature).ok().and_then(|s| minisign_verify::Signature::decode(s).ok());
    key.is_ok_and(|k| signature.is_some_and(|s| k.verify(data, &s, false).is_ok()))
}

/// The whole file, checked: exactly the promised size, and matching the signed checksum list. It's kept in
/// memory until then, so an interrupted or wrong download leaves nothing behind.
fn download(net: &dyn Net, a: &Asset, stop: &AtomicBool, mut progress: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    let list = |url: &str| read_all(open_file(net, url)?.body, 64 << 10).map_err(|e| e.text);
    let sums = list(&a.sums)?;
    if !net.signed(&sums, &list(&a.signature)?) {
        return Err("This release isn't signed with Cinder's key, so it may not be genuine. Cinder won't download it. Please report this.".into());
    }
    let hash = listed(&String::from_utf8_lossy(&sums), &a.name).ok_or("The release's checksum list doesn't mention this file, so Cinder won't install it.")?;
    if a.digest.as_ref().is_some_and(|d| *d != hash) {
        return Err("GitHub and the release's checksum list disagree about this file, so Cinder won't download it.".into());
    }
    let mut r = open_file(net, &a.url)?;
    if r.header("content-length").and_then(|v| v.parse().ok()).is_some_and(|n: u64| n != a.size) {
        return Err("The file on GitHub isn't the size the release says, so it wasn't downloaded.".into());
    }
    let (mut out, mut buf) = (Vec::with_capacity(a.size as usize), vec![0u8; 64 << 10]);
    loop {
        if stop.load(Relaxed) {
            return Err(CANCELED.into());
        }
        match r.body.read(&mut buf).map_err(|e| format!("The download didn't finish. {e}"))? {
            0 => break,
            n => out.extend_from_slice(&buf[..n]),
        }
        if out.len() as u64 > a.size {
            return Err("The file is bigger than the release says, so it was thrown away.".into());
        }
        progress(out.len() as u64);
    }
    if (out.len() as u64) < a.size {
        return Err("The download stopped partway. Nothing was changed; try again.".into());
    }
    if sha256(&out) != hash {
        return Err("The download doesn't match its checksum, so it was thrown away. Nothing was changed.".into());
    }
    Ok(out)
}

const CANCELED: &str = "Download canceled";

/// SHA-256 in hex (FIPS 180-4). Written out rather than brought in: a mistake here could only turn a good file away.
pub fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
        0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let whole = data.len() / 64 * 64;
    let mut tail = data[whole..].to_vec();
    tail.push(0x80);
    tail.resize(if tail.len() > 56 { 120 } else { 56 }, 0);
    tail.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in data[..whole].chunks(64).chain(tail.chunks(64)) {
        let mut w = [0u32; 64];
        for (w, b) in w.iter_mut().zip(block.chunks(4)) {
            *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let t1 = v[7].wrapping_add(s1).wrapping_add((v[4] & v[5]) ^ (!v[4] & v[6])).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let t2 = s0.wrapping_add((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]));
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (h, v) in h.iter_mut().zip(v) {
            *h = h.wrapping_add(v);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

// ---- this copy of Cinder, and changing it ----

/// The running copy: how it got here decides how it's updated.
#[derive(Clone, Debug)]
struct Copy {
    exe: PathBuf,
    family: Family,
    /// Put in place by Cinder's installer (else a folder the user unpacked).
    installed: bool,
}

impl Copy {
    fn this() -> Result<Copy, String> {
        let exe = std::env::current_exe().map_err(|e| format!("Couldn't tell where Cinder is installed: {e}"))?;
        #[cfg(windows)]
        let installed = sys::installed_copy();
        #[cfg(target_os = "linux")]
        let (exe, installed) = Self::settle(exe, &crate::setup::install_dir());
        #[cfg(not(any(windows, target_os = "linux")))]
        let installed = false;
        Ok(Copy { exe, family: if !cfg!(windows) { Family::Tarball } else if installed { Family::Setup } else { Family::Portable }, installed })
    }

    /// The program to update, and whether it's the installed one. The installed copy wins over a download it was
    /// installed from: that's the one the menu and the login open. And a program whose file was replaced while it runs
    /// (a newer version installed by hand) is known to Linux as "<path> (deleted)".
    #[cfg(target_os = "linux")]
    fn settle(exe: PathBuf, install_dir: &Path) -> (PathBuf, bool) {
        let exe = exe.to_str().filter(|_| !exe.exists()).and_then(|s| s.strip_suffix(" (deleted)")).map(PathBuf::from).unwrap_or(exe);
        let menu = install_dir.join("cinder");
        if menu.exists() && !exe.with_file_name(".cargo-lock").exists() { (menu, true) } else { (exe, false) }
    }

    fn dir(&self) -> &Path {
        self.exe.parent().unwrap_or(Path::new("."))
    }

    /// Where its update is unpacked and waits. A copy that isn't installed keeps it in its own folder, so nothing that
    /// may not change the program (say, one an administrator keeps in Program Files) can change its update either.
    fn stage(&self) -> PathBuf {
        if self.installed { work_dir() } else { self.dir().join(".cinder-update") }
    }

    /// Why Cinder can't update this copy by itself.
    fn fixed(&self) -> Option<String> {
        if self.dir().join(".cargo-lock").exists() {
            return Some("This copy of Cinder was built from source, so update it from there.".into());
        }
        let probe = self.dir().join("cinder-update-test.tmp");
        match fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
            Ok(_) => _ = fs::remove_file(&probe),
            Err(_) => return Some(format!("Cinder may not change its own folder ({}), so update it the way it was installed.", self.dir().display())),
        }
        None
    }
}

/// Where an installed copy's update waits, and any copy's result: ~/.cache/cinder/update, %LOCALAPPDATA%\Cinder\update.
fn work_dir() -> PathBuf {
    settings::cache_dir().join("update")
}

/// A lock that `lock` got. Let go of by hand: a program Cinder is just starting has a copy of the open file until it
/// runs, which would hold the lock that much longer.
pub struct Lock(fs::File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Held from the download to the end of the installation: only one update at a time, across copies of Cinder. The
/// system lets go of it when its holder ends, however that happens.
pub fn lock(path: &Path) -> Option<Lock> {
    fs::create_dir_all(path.parent()?).ok()?;
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(false);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 0);
    let f = o.open(path).ok()?;
    #[cfg(unix)]
    // SAFETY: flock on a descriptor that stays open for the call
    if unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&f), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return None;
    }
    Some(Lock(f))
}

fn lock_path() -> PathBuf {
    settings::cache_dir().join("update.lock")
}

/// An empty folder only this user can read, for one update.
fn fresh(dir: &Path) -> Result<(), String> {
    let err = |e: std::io::Error| format!("Couldn't make a folder for the update: {e}");
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(err(e)),
        _ => {}
    }
    fs::create_dir_all(dir).map_err(err)?;
    #[cfg(unix)]
    fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).map_err(err)?;
    Ok(())
}

/// Written through to the disk, so what runs next is what was checked; runnable on Linux.
fn write_program(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let err = |e: std::io::Error| format!("Couldn't write the update: {e}");
    let mut f = fs::File::create(path).map_err(err)?;
    f.write_all(bytes).and_then(|()| f.sync_all()).map_err(err)?;
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(err)?;
    Ok(())
}

/// Unpacks the checked download into `dir` and makes sure it runs here and is the version it should be.
/// Gives the files that belong next to each other in Cinder's folder, Cinder first (for Setup, the setup program).
fn unpack(family: Family, bytes: &[u8], version: &Version, dir: &Path) -> Result<Vec<PathBuf>, String> {
    fresh(dir)?;
    let odd = || "The download doesn't contain what a Cinder release should, so it wasn't installed.".to_string();
    let files = match family {
        Family::Setup => {
            if !bytes.starts_with(b"MZ") {
                return Err(odd());
            }
            let setup = dir.join("setup.exe");
            write_program(&setup, bytes)?;
            return Ok(vec![setup]);
        }
        Family::Portable => {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| odd())?;
            let name = zip.file_names().flatten().find(|n| n.rsplit(['/', '\\']).next() == Some("cinder.exe")).ok_or_else(odd)?.to_string();
            let mut exe = Vec::new();
            zip.by_name(&name).map_err(|_| odd())?.take(MAX_FILE).read_to_end(&mut exe).map_err(|_| odd())?;
            let to = dir.join("cinder.exe");
            write_program(&to, &exe)?;
            vec![to]
        }
        Family::Tarball => {
            let tgz = dir.join("cinder.tar.gz");
            fs::write(&tgz, bytes).map_err(|e| format!("Couldn't write the update: {e}"))?;
            let tar = |args: &[&str]| -> Result<Vec<u8>, String> {
                let out = Command::new("tar").args(args).stdin(Stdio::null()).output().map_err(|e| format!("Couldn't start tar to unpack the update: {e}"))?;
                if out.status.success() { Ok(out.stdout) } else { Err(odd()) }
            };
            let tgz = tgz.to_str().ok_or_else(odd)?;
            let list = String::from_utf8(tar(&["-tzf", tgz])?).map_err(|_| odd())?;
            // tar only ever prints the two files, so nothing in the archive decides where anything is written
            let mut files = Vec::new();
            for name in ["cinder", "cinder-helper"] {
                let mut at = list.lines().filter(|l| l.rsplit('/').next() == Some(name));
                let (Some(member), None) = (at.next(), at.next()) else { return Err(odd()) };
                let to = dir.join(name);
                write_program(&to, &tar(&["-xzOf", tgz, "--", member])?)?;
                files.push(to);
            }
            files
        }
    };
    match says_version(&files[0]) {
        Ok(v) if v == *version => Ok(files),
        Ok(v) => Err(format!("The download says it's Cinder {v}, not {version}, so it wasn't installed.")),
        Err(e) => Err(format!("The new version doesn't run on this PC, so it wasn't installed. {e}")),
    }
}

/// The version in what `<exe> --version` prints (`crate::NAME`): "Cinder 1.0.0", "Cinder Beta 0.20.0" before that.
fn says_version(exe: &Path) -> Result<Version, String> {
    let run = || Command::new(exe).arg("--version").stdin(Stdio::null()).output();
    let mut out = run();
    // "Text file busy": another thread was starting a program just as this one was written, and holds it a moment longer
    for _ in 0..10 {
        if !out.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::ExecutableFileBusy) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        out = run();
    }
    let out = out.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    match text.split_whitespace().last().and_then(|v| Version::parse(v).ok()) {
        Some(v) if out.status.success() => Ok(v),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().lines().next_back().unwrap_or_default().to_string()),
    }
}

const OLD: &str = ".cinder-old";

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

/// Puts each new file in the place of the old one, all of them or none: on any failure the old ones are put back.
/// The old ones stay as "….cinder-old" (Windows can't delete a running program) until the next start.
fn swap(pairs: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let err = |e: std::io::Error| format!("Couldn't put the new version in place: {e}. The installed version is unchanged.");
    // the slow part first, and next to its place, so that what's left is only renames
    let copied = pairs.iter().try_for_each(|(new, place)| fs::read(new).map_err(err).and_then(|b| write_program(&beside(place, ".cinder-new"), &b)));
    let mut done: Vec<(&PathBuf, bool)> = Vec::new();
    let swapped = copied.and_then(|()| {
        for (_, place) in pairs {
            let had = place.exists();
            if had {
                fs::rename(place, beside(place, OLD)).map_err(err)?;
            }
            done.push((place, had));
            fs::rename(beside(place, ".cinder-new"), place).map_err(err)?;
        }
        Ok(())
    });
    if swapped.is_err() {
        for (place, had) in done.iter().rev() {
            if *had {
                let _ = fs::rename(beside(place, OLD), place);
            } else {
                let _ = fs::remove_file(place);
            }
        }
        for (_, place) in pairs {
            let _ = fs::remove_file(beside(place, ".cinder-new"));
        }
    }
    swapped
}

/// Installs what `unpack` left. Ok: the new version is in place, or (Windows' setup program) will be once this
/// Cinder has closed; true = the caller starts the new one.
fn apply(copy: &Copy, files: &[PathBuf], hash: &str, version: &Version) -> Result<bool, String> {
    match copy.family {
        Family::Setup => {
            hand_over(copy, &files[0], hash, version)?;
            return Ok(false);
        }
        // the new version's own installer: it knows what belongs in the menu and where
        Family::Tarball if copy.installed => {
            let out = Command::new(&files[0]).arg("--install").stdin(Stdio::null()).output().map_err(|e| format!("Couldn't start the new version's installer: {e}"))?;
            if !out.status.success() {
                let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if why.is_empty() { "The new version's installer failed.".into() } else { why });
            }
            if says_version(&copy.exe).as_ref() != Ok(version) {
                return Err(format!("The installer finished, but {} isn't the new version.", copy.exe.display()));
            }
        }
        _ => {
            let pairs: Vec<_> = files.iter().filter_map(|f| {
                let name = f.file_name()?;
                Some((f.clone(), if *f == files[0] { copy.exe.clone() } else { copy.dir().join(name) }))
            }).collect();
            swap(&pairs)?;
        }
    }
    note(&Outcome { version: version.to_string(), error: None });
    Ok(true)
}

/// How an update went, for the next start to say.
#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
struct Outcome {
    version: String,
    error: Option<String>,
}

fn note(o: &Outcome) {
    let _ = settings::save_atomic(&work_dir().join("result.json"), &serde_json::to_vec(o).unwrap_or_default());
}

/// Windows: a copy of Cinder, outside the folder that's about to change, waits for this one to close, runs the setup
/// program and opens Cinder again.
#[cfg(windows)]
fn hand_over(copy: &Copy, setup: &Path, hash: &str, version: &Version) -> Result<(), String> {
    let updater = setup.with_file_name("cinder-update.exe");
    let err = |e: std::io::Error| format!("Couldn't start the updater: {e}. The installed version is unchanged.");
    fs::copy(&copy.exe, &updater).map_err(err)?;
    // the setup program repeats the choices made when Cinder was first installed: not one that was since undone
    let mut tasks = Vec::new();
    if !sys::autostart_enabled() {
        tasks.push("!autostart");
    }
    if !dirs::desktop_dir().is_some_and(|d| d.join("Cinder.lnk").exists()) {
        tasks.push("!desktopicon");
    }
    Command::new(updater).arg(FINISH).arg(std::process::id().to_string()).arg(&copy.exe).args([hash, &version.to_string(), &tasks.join(",")]).spawn().map_err(err)?;
    Ok(())
}

#[cfg(not(windows))]
fn hand_over(_: &Copy, _: &Path, _: &str, _: &Version) -> Result<(), String> {
    Err("Only used on Windows".into())
}

#[cfg(windows)]
const FINISH: &str = "--finish-update";

/// Windows: the updater process (`cinder-update.exe --finish-update <pid> <cinder.exe> <hash> <version> <tasks>`).
#[cfg(windows)]
pub fn run_mode(args: &[String]) -> Option<i32> {
    let [mode, pid, exe, hash, version, tasks] = args else { return None };
    if mode != FINISH {
        return None;
    }
    let exe = Path::new(exe);
    let r = finish(pid.parse().ok()?, exe, hash, version, tasks);
    if let Err(e) = &r {
        diag::log(&format!("update to {version} failed: {e}"));
    }
    note(&Outcome { version: version.clone(), error: r.as_ref().err().cloned() });
    // also after a failure: the old version is still there
    let _ = Command::new(exe).arg("--restart").spawn();
    Some(r.is_err() as i32)
}

#[cfg(windows)]
fn finish(pid: u32, exe: &Path, hash: &str, version: &str, tasks: &str) -> Result<(), String> {
    use std::os::windows::fs::OpenOptionsExt;
    if !sys::wait_exit(pid, 60_000) {
        return Err("Cinder didn't close, so the update wasn't installed.".into());
    }
    let _lock = (0..50).find_map(|i| {
        std::thread::sleep(Duration::from_millis(if i == 0 { 0 } else { 100 }));
        lock(&lock_path())
    }).ok_or("Another update is running.")?;
    // held open, readable only, from the check to the end: what runs is what was checked
    let setup = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("setup.exe");
    let mut f = fs::OpenOptions::new().read(true).share_mode(1).open(&setup).map_err(|e| format!("Couldn't open the setup program: {e}"))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).map_err(|e| format!("Couldn't read the setup program: {e}"))?;
    if sha256(&bytes) != hash {
        return Err("The setup program changed after it was checked, so it wasn't run.".into());
    }
    let mut c = Command::new(&setup);
    // /SILENT keeps the progress window and asks nothing
    c.args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"]);
    if !tasks.is_empty() {
        c.arg(format!("/MERGETASKS={tasks}"));
    }
    let status = c.status().map_err(|e| format!("Windows didn't start the setup program: {e}"))?;
    if !status.success() {
        return Err(format!("The setup program stopped with error {}. The version you had should still be in place.", status.code().unwrap_or(-1)));
    }
    match says_version(exe) {
        Ok(v) if v.to_string() == version => Ok(()),
        _ => Err("The setup program finished, but the new version isn't in place.".into()),
    }
}

/// How long Cinder waits between the checks it makes by itself.
const EVERY: Duration = Duration::from_secs(12 * 3600);

/// Never checked, `EVERY` ago or longer, or the clock was set back since.
fn due(last: Option<SystemTime>, now: SystemTime) -> bool {
    last.is_none_or(|t| now.duration_since(t).map_or(true, |d| d >= EVERY))
}

// ---- the state the window shows ----

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Not looked yet.
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading(u64),
    /// Downloaded and checked: installing waits for the user, because Cinder has to restart.
    Ready,
    Installing,
    /// In place: the window closes, and the new version is started from here (Windows' setup program sees to it itself).
    Restart(Option<PathBuf>),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct View {
    pub stage: Stage,
    /// The newest release, once one newer than this version is known.
    pub found: Option<Release>,
    /// The newest version, newer or not.
    pub latest: Option<Version>,
    /// When GitHub last answered ("2026-12-25 14:05:09"): Cinder may have been open for days.
    pub checked: Option<String>,
}

struct Inner {
    view: Mutex<View>,
    stop: AtomicBool,
    started: AtomicBool,
    /// Settings → Updates: Cinder checks by itself.
    auto: AtomicBool,
    /// Pre-releases count too (Settings → Updates).
    pre: AtomicBool,
    /// What `unpack` left, its checksum, and the lock that goes with it.
    staged: Mutex<Option<(Vec<PathBuf>, String, Lock)>>,
    net: Box<dyn Net>,
}

#[derive(Clone)]
pub struct Updater(Arc<Inner>);

impl Default for Updater {
    fn default() -> Self {
        Self::with(Box::new(Curl))
    }
}

impl Updater {
    fn with(net: Box<dyn Net>) -> Self {
        let view = View { stage: Stage::Idle, found: None, latest: None, checked: None };
        Updater(Arc::new(Inner { view: Mutex::new(view), stop: AtomicBool::new(false), started: AtomicBool::new(false), auto: AtomicBool::new(false), pre: AtomicBool::new(false), staged: Mutex::new(None), net }))
    }

    fn lock(&self) -> MutexGuard<'_, View> {
        self.0.view.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn view(&self) -> View {
        self.lock().clone()
    }

    /// Whether pre-releases are offered from the next check on.
    pub fn pre_releases(&self, on: bool) {
        self.0.pre.store(on, Relaxed);
    }

    /// Pictures and tests: show this.
    #[cfg(test)]
    pub fn set(&self, v: View) {
        *self.lock() = v;
    }

    /// Whether Cinder checks by itself from now on.
    pub fn auto(&self, on: bool) {
        self.0.auto.store(on, Relaxed);
    }

    /// The checks Cinder makes by itself while `auto` is on: one at the start, and one every `EVERY` for as long as it
    /// stays open. Off the window's thread, and silent unless something newer is out. Cinder opens at login, often
    /// before the network is up: only while GitHub can't be reached or doesn't answer in time does it try again, three
    /// times.
    pub fn check_by_itself(&self, ctx: &egui::Context) {
        if self.0.started.swap(true, Relaxed) {
            return;
        }
        let (me, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut last = None;
            loop {
                if me.0.auto.load(Relaxed) && due(last, SystemTime::now()) {
                    last = Some(SystemTime::now());
                    me.check_now(&ctx, &[15, 30, 60]);
                }
                // looked at often, by the clock: a sleep doesn't count the time a PC was asleep
                std::thread::sleep(Duration::from_secs(60));
            }
        });
    }

    /// "Check for updates".
    pub fn check(&self, ctx: &egui::Context) {
        let (me, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || me.check_now(&ctx, &[]));
    }

    /// `again`: seconds to wait before each further try while this PC is offline (only for the checks Cinder makes by
    /// itself).
    fn check_now(&self, ctx: &egui::Context, again: &[u64]) {
        let mut waits = again.iter();
        loop {
            {
                let mut v = self.lock();
                // one thing at a time: a check never disturbs a download or what it left
                if !matches!(v.stage, Stage::Idle | Stage::UpToDate | Stage::Available | Stage::Failed(_)) {
                    return;
                }
                v.stage = Stage::Checking;
            }
            ctx.request_repaint();
            let copy = Copy::this();
            let family = copy.as_ref().map_or(Family::Tarball, |c| c.family);
            let found = check(&*self.0.net, family, std::env::consts::ARCH, self.0.pre.load(Relaxed));
            let offline = matches!(&found, Err(e) if e.offline);
            self.checked(found, copy, &installed());
            let left = self.view();
            ctx.request_repaint();
            match waits.next().filter(|_| offline) {
                Some(s) => std::thread::sleep(Duration::from_secs(*s)),
                None => return,
            }
            // the user looked, or downloaded what was found before, or switched these checks off in the meantime
            let v = self.view();
            if (v.stage, v.checked) != (left.stage, left.checked) || !self.0.auto.load(Relaxed) {
                return;
            }
        }
    }

    fn checked(&self, found: Result<Release, Fail>, copy: Result<Copy, String>, mine: &Version) {
        let mut v = self.lock();
        v.stage = match found {
            Err(e) => {
                diag::log(&format!("update check: {}", e.text));
                // a release found earlier is still there
                if v.found.is_some() {
                    v.checked = Some(format!("Couldn't check just now. {}", e.text));
                    Stage::Available
                } else {
                    Stage::Failed(e.text)
                }
            }
            Ok(mut r) => {
                v.found = None;
                v.checked = Some(crate::sampler::stamp(false));
                v.latest = Some(r.version.clone());
                if r.version > *mine {
                    diag::log(&format!("update check: {} is available", r.version));
                    if let Some(why) = copy.map_or_else(Some, |c| c.fixed()) {
                        r.asset = Err(why);
                    }
                    v.found = Some(r);
                    Stage::Available
                } else {
                    Stage::UpToDate
                }
            }
        };
    }

    /// "Download and install": downloads, checks and unpacks. The installed version isn't touched.
    pub fn download(&self, ctx: &egui::Context) {
        let asset = {
            let mut v = self.lock();
            if !matches!(v.stage, Stage::Available | Stage::Failed(_)) {
                return;
            }
            let Some(Release { asset: Ok(a), version, .. }) = v.found.clone() else { return };
            v.stage = Stage::Downloading(0);
            (a, version)
        };
        self.0.stop.store(false, Relaxed);
        let (me, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = me.fetch(&asset.0, &asset.1, &ctx);
            me.lock().stage = match r {
                Ok(()) => Stage::Ready,
                Err(e) if e == CANCELED || me.0.stop.load(Relaxed) => Stage::Available,
                Err(e) => {
                    diag::log(&format!("update to {} failed: {e}", asset.1));
                    Stage::Failed(e)
                }
            };
            ctx.request_repaint();
        });
    }

    fn fetch(&self, a: &Asset, version: &Version, ctx: &egui::Context) -> Result<(), String> {
        let lock = lock(&lock_path()).ok_or_else(|| format!("Another copy of Cinder is updating right now, or {} can't be written to.", settings::cache_dir().display()))?;
        let bytes = download(&*self.0.net, a, &self.0.stop, |n| {
            self.lock().stage = Stage::Downloading(n);
            ctx.request_repaint();
        })?;
        let copy = Copy::this()?;
        let files = unpack(copy.family, &bytes, version, &copy.stage()).inspect_err(|_| _ = fs::remove_dir_all(copy.stage()))?;
        if self.0.stop.load(Relaxed) {
            let _ = fs::remove_dir_all(copy.stage());
            return Err(CANCELED.into());
        }
        *self.0.staged.lock().unwrap_or_else(|e| e.into_inner()) = Some((files, sha256(&bytes), lock));
        Ok(())
    }

    pub fn cancel(&self) {
        self.0.stop.store(true, Relaxed);
    }

    /// "Restart and update": the user's go-ahead. Changes the installed version, then asks the window to close.
    pub fn install(&self, ctx: &egui::Context) {
        let version = {
            let mut v = self.lock();
            let (Stage::Ready, Some(r)) = (&v.stage, &v.found) else { return };
            let version = r.version.clone();
            v.stage = Stage::Installing;
            version
        };
        let (me, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            let staged = me.0.staged.lock().unwrap_or_else(|e| e.into_inner()).take();
            let copy = Copy::this();
            let stage = copy.as_ref().map_or_else(|_| work_dir(), Copy::stage);
            let r = copy.and_then(|c| {
                let (files, hash, _lock) = staged.as_ref().ok_or("The download is gone. Download it again.")?;
                diag::log(&format!("updating to {version}"));
                Ok(apply(&c, files, hash, &version)?.then_some(c.exe))
            });
            me.lock().stage = match r {
                Ok(start) => Stage::Restart(start),
                Err(e) => {
                    diag::log(&format!("update to {version} failed: {e}"));
                    let _ = fs::remove_dir_all(stage);
                    Stage::Failed(e)
                }
            };
            ctx.request_repaint();
        });
    }

    /// The first thing after a start: how an update went, if one just did, and what it left behind is removed.
    pub fn after_restart(&self) -> Option<(String, bool)> {
        let _lock = lock(&lock_path())?;
        let outcome = fs::read(work_dir().join("result.json")).ok().and_then(|b| serde_json::from_slice::<Outcome>(&b).ok());
        // (Windows' updater may still be ending: its folder then goes at the next start)
        let _ = fs::remove_dir_all(work_dir());
        if let Ok(c) = Copy::this() {
            let _ = fs::remove_dir_all(c.stage());
        }
        if let Ok(exe) = std::env::current_exe() {
            for f in [exe.clone(), exe.with_file_name("cinder-helper")] {
                let _ = fs::remove_file(beside(&f, OLD));
            }
        }
        Some(match outcome? {
            Outcome { error: Some(e), .. } => (format!("Cinder wasn't updated. {e}"), false),
            Outcome { version, .. } if version == env!("CARGO_PKG_VERSION") => (format!("Cinder was updated to {version}."), true),
            Outcome { version, .. } => (format!("Cinder wasn't updated to {version}: this is still {}.", env!("CARGO_PKG_VERSION")), false),
        })
    }
}

#[cfg(test)]
pub fn demo_release(notes: &str, file: bool) -> Release {
    let asset = Asset { name: "Cinder-0.21.0-linux-x86_64.tar.gz".into(), size: 7_525_959, url: String::new(), digest: None, sums: String::new(), signature: String::new() };
    let asset = if file { Ok(asset) } else { Err("This release has no file for your system that Cinder can install by itself.".into()) };
    Release { version: Version::new(0, 21, 0), notes: notes.into(), page: format!("{REPO}/releases/tag/v0.21.0"), asset }
}

#[cfg(test)]
mod tests;
