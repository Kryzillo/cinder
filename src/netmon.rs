//! The network monitor: latency to the targets the user chose, each adapter's counters and what happened to its
//! connection. Two threads of its own: one times the targets, and only while that is switched on
//! (`Settings::net_monitor`); the other reads counters once a second, while that is on or the Network page is drawn.
//! Both sleep otherwise. Latency is saved in 5-minute lines for 30 days, with a hash in place of each target.

use crate::sampler::{Frame, GAP_S, clock, m};
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Seek, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Something whose answers are timed: a host name or an address, or `GATEWAY` for the router of the moment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    pub host: String,
    /// The TCP port to time a connection to; None: a ping, and where that isn't allowed or answered, TCP.
    pub port: Option<u16>,
}

pub const GATEWAY: &str = "gateway";
pub const MAX_TARGETS: usize = 4;
pub const EVERY_S: [u32; 4] = [1, 2, 5, 10];

impl Target {
    pub fn gateway() -> Self {
        Target { host: GATEWAY.into(), port: None }
    }

    /// As the page and a notification name it. Never for the log or a report.
    pub fn label(&self) -> String {
        match (self.host.as_str(), self.port) {
            (GATEWAY, _) => "Router".into(),
            (h, None) => h.into(),
            (h, Some(p)) if h.contains(':') => format!("[{h}]:{p}"),
            (h, Some(p)) => format!("{h}:{p}"),
        }
    }

    /// What the saved history calls it.
    fn id(&self) -> String {
        format!("{:016x}", crate::tune::fnv1a(format!("{} {:?}", self.host, self.port).as_bytes()))
    }

    /// A target as typed: "example.com", "192.168.1.1", "example.com:443", "[2001:db8::1]:443". It only ever goes to the
    /// system's own name lookup and sockets, but what can't be a host is turned away here with the reason.
    pub fn parse(text: &str) -> Result<Target, &'static str> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Type a name or an address.");
        }
        if text.contains('/') {
            return Err("Only the name or address, without https:// and without a path.");
        }
        let (host, port) = if text.parse::<std::net::Ipv6Addr>().is_ok() {
            (text, None)
        } else if let Some(rest) = text.strip_prefix('[') {
            let (h, rest) = rest.split_once(']').ok_or("The ] after the address is missing.")?;
            h.parse::<std::net::Ipv6Addr>().map_err(|_| "That isn't an IPv6 address.")?;
            (h, if rest.is_empty() { None } else { Some(rest.strip_prefix(':').ok_or("After ] comes a colon and the port.")?) })
        } else {
            text.split_once(':').map_or((text, None), |(h, p)| (h, Some(p)))
        };
        let port = match port {
            None => None,
            Some(p) => Some(Some(p).filter(|p| p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit())).and_then(|p| p.parse::<u16>().ok()).filter(|p| *p > 0).ok_or("A port is a number from 1 to 65535.")?),
        };
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if let Ok(ip) = host.parse::<IpAddr>() {
            let one = !ip.is_unspecified() && !ip.is_multicast() && ip != IpAddr::V4(Ipv4Addr::BROADCAST);
            return if one { Ok(Target { host, port }) } else { Err("That address isn't one computer's.") };
        }
        let name = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        // (a name that ends in a number would be read as a shortened address: 1.1 is 1.0.0.1)
        if host.len() > 253 || !host.split('.').all(name) || host.rsplit('.').next().is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit())) {
            return Err("That isn't a name or an address. Names have letters, digits, dots and dashes.");
        }
        Ok(Target { host, port })
    }

    /// Whether it is what `parse` would give: the settings file can be edited by hand.
    fn ok(&self) -> bool {
        self.port != Some(0) && Target::parse(&self.host).is_ok_and(|t| t.port.is_none() && t.host == self.host)
    }
}

// ---- settings ----

/// The settings as the threads use them, in range. The default is "off".
#[derive(Clone, Debug, Default, PartialEq)]
struct Cfg {
    on: bool,
    targets: Vec<Target>,
    every_s: u32,
    alerts: bool,
    ms: f32,
    loss: f32,
    again_s: f64,
}

impl Cfg {
    fn of(s: &Settings) -> Cfg {
        let mut targets: Vec<Target> = Vec::new();
        for t in s.net_targets.iter().filter(|t| t.ok()) {
            if targets.len() < MAX_TARGETS && !targets.contains(t) {
                targets.push(t.clone());
            }
        }
        let every_s = EVERY_S.into_iter().rfind(|e| *e <= s.net_every_s).unwrap_or(EVERY_S[0]);
        Cfg { on: s.net_monitor, targets, every_s, alerts: s.net_alerts, ms: s.net_alert_ms.clamp(5, 2000) as f32, loss: s.net_alert_loss.clamp(1, 100) as f32, again_s: s.net_alert_every_min.clamp(1, 1440) as f64 * 60.0 }
    }
}

// ---- latency ----

/// How a target is timed. One method per series: a ping and a TCP connection don't take equally long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Ping,
    Tcp(u16),
}

impl std::fmt::Display for Method {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Method::Ping => f.write_str("Ping"),
            Method::Tcp(p) => write!(f, "TCP port {p}"),
        }
    }
}

/// What came of asking a target once. Only `Reply` and `Lost` count: the rest says nothing about the connection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Reply(f32),
    Lost,
    /// It answered that nothing listens on the port. How long that takes isn't its latency: Windows asks three times.
    Closed,
    /// Its name couldn't be looked up.
    Unresolved,
    /// This PC has no connection, or no router.
    NoRoute,
    /// No answer from a target that has never answered: many routers and servers never do.
    Silent,
    /// Around sleep, or while Cinder itself was held up.
    Skip,
}

/// What a ping came to (`sys::net::ping`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ping {
    Reply(f32),
    Lost,
    NoRoute,
    /// This account may not send pings.
    Denied,
}

/// Every target asked once, at the same moment.
#[derive(Clone, Copy)]
pub struct Round {
    pub t: f64,
    pub out: [Outcome; MAX_TARGETS],
}

/// Latency figures; NaN where there were no answers to work them out from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub sent: u32,
    pub lost: u32,
    pub avg: f32,
    pub min: f32,
    pub max: f32,
    /// The average difference between one answer and the next.
    pub jitter: f32,
    /// How often three or more in a row went missing.
    pub interruptions: u32,
}

impl Stats {
    pub fn loss_pct(&self) -> f32 {
        if self.sent == 0 { f32::NAN } else { self.lost as f32 * 100.0 / self.sent as f32 }
    }
}

/// This many losses in a row are an interruption.
const RUN: u32 = 3;

pub fn stats(outcomes: impl Iterator<Item = Outcome>) -> Stats {
    let mut s = Stats { sent: 0, lost: 0, avg: f32::NAN, min: f32::NAN, max: f32::NAN, jitter: f32::NAN, interruptions: 0 };
    let (mut sum, mut diffs, mut n_diffs, mut last, mut run) = (0.0f64, 0.0f64, 0u32, None::<f32>, 0u32);
    for o in outcomes {
        match o {
            Outcome::Reply(ms) => {
                s.sent += 1;
                sum += ms as f64;
                (s.min, s.max) = (s.min.min(ms), s.max.max(ms));
                if let Some(l) = last.replace(ms) {
                    diffs += (ms - l).abs() as f64;
                    n_diffs += 1;
                }
                run = 0;
            }
            Outcome::Lost => {
                (s.sent, s.lost, run) = (s.sent + 1, s.lost + 1, run + 1);
                s.interruptions += (run == RUN) as u32;
            }
            _ => (last, run) = (None, 0),
        }
    }
    let replies = s.sent - s.lost;
    if replies > 0 {
        s.avg = (sum / replies as f64) as f32;
    }
    if n_diffs > 0 {
        s.jitter = (diffs / n_diffs as f64) as f32;
    }
    s
}

/// Where one target stands.
#[derive(Clone, Debug, Default)]
pub struct Aim {
    /// Settled by the first answer, and kept.
    pub method: Option<Method>,
    tries: usize,
    misses: u32,
    /// When the first of the present misses was, on `clock`.
    since: f64,
    out: bool,
    pub last: Option<Outcome>,
}

impl Aim {
    /// How to ask next. Until something answers: pings, then the ports a server or a router most often has open.
    fn next(&self, port: Option<u16>, may_ping: bool) -> Method {
        const LADDER: [Method; 6] = [Method::Ping, Method::Ping, Method::Ping, Method::Tcp(443), Method::Tcp(80), Method::Tcp(53)];
        let ladder = if may_ping { &LADDER[..] } else { &LADDER[3..] };
        port.map(Method::Tcp).or(self.method).unwrap_or(ladder[self.tries % ladder.len()])
    }

    /// How it is asked and what came of it last, for the page.
    pub fn text(&self, port: Option<u16>) -> String {
        let Some(last) = self.last else { return "Waiting for an answer…".into() };
        let how = self.method.or(port.map(Method::Tcp)).map_or("Ping".into(), |m| m.to_string());
        match last {
            Outcome::Silent => "Doesn't answer".into(),
            Outcome::Unresolved => "Name not found".into(),
            Outcome::NoRoute => "No connection".into(),
            Outcome::Closed => format!("{how} · closed"),
            Outcome::Lost if self.misses >= RUN => format!("{how} · no answer"),
            _ => how,
        }
    }

    /// Takes in what came of asking by `how` at `t`: the outcome as it counts, and what happened if something did.
    fn take(&mut self, t: f64, how: Method, port: Option<u16>, o: Outcome) -> (Outcome, Option<What>) {
        let known = self.method.is_some();
        let o = match o {
            Outcome::Lost if !known => Outcome::Silent,
            // on a port nobody asked for it's no news
            Outcome::Closed if !known && port.is_none() => Outcome::Silent,
            o => o,
        };
        let mut what = None;
        match o {
            Outcome::Reply(_) => {
                self.method = Some(how);
                if std::mem::take(&mut self.out) {
                    what = Some(What::Answers { secs: (t - self.since).round().max(0.0) as u32 });
                }
                self.misses = 0;
            }
            Outcome::Lost => {
                if self.misses == 0 {
                    self.since = t;
                }
                self.misses += 1;
                if self.misses == RUN {
                    self.out = true;
                    what = Some(What::Silent);
                }
            }
            Outcome::Silent => self.tries += 1,
            // sleep or no connection in between: how long it was away can't be told any more
            _ => (self.misses, self.out) = (0, false),
        }
        self.last = Some(o);
        (o, what)
    }
}

// ---- events ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Down,
    Up,
    /// The connection dropped and came back between two looks (Linux counts these).
    Blip,
    /// The adapter was removed or switched off.
    Gone,
    New,
    Speed { from: u32, to: u32 },
    /// A target stopped answering.
    Silent,
    Answers { secs: u32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub at: u64,
    pub what: What,
    /// The adapter's name, or the target's label; in the file, a target's hash.
    pub who: String,
}

impl Event {
    /// For the list: what happened, in a sentence.
    pub fn text(&self) -> String {
        let who = &self.who;
        match &self.what {
            What::Down => format!("{who} disconnected"),
            What::Up => format!("{who} connected"),
            What::Blip => format!("{who} dropped for a moment and reconnected"),
            What::Gone => format!("{who} was removed or switched off"),
            What::New => format!("{who} was plugged in or switched on"),
            What::Speed { from, to } => format!("{who} link speed changed from {} to {}", crate::net::link_speed(*from), crate::net::link_speed(*to)),
            What::Silent => format!("{who} stopped answering"),
            What::Answers { secs } => format!("{who} answers again after {secs} s"),
        }
    }
}

const MAX_EVENTS: usize = 200;

// ---- adapters ----

/// What an adapter has counted since it came up, received then sent. None: it doesn't say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub bytes: [Option<u64>; 2],
    pub packets: [Option<u64>; 2],
    pub errors: [Option<u64>; 2],
    pub drops: [Option<u64>; 2],
    /// How often its connection went up or down (Linux).
    pub changes: Option<u64>,
}

/// A network card as the monitor reads it every second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub name: String,
    pub wifi: bool,
    pub up: bool,
    pub mbps: Option<u32>,
    /// Wi-Fi signal: dBm on Linux, % on Windows.
    pub signal: Option<f32>,
    pub counts: Counts,
}

/// The whole PC's TCP counters since it started: neither system keeps them by adapter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TcpCounts {
    /// Connections cut off with a reset, from either end.
    pub resets: u64,
    /// Packets sent a second time because no confirmation came.
    pub resent: u64,
}

/// The places in an adapter's `Frame`s: errors and drops since the look before (both ways together), the signal, and
/// MB/s received then sent.
pub mod slot {
    pub const ERR: usize = 0;
    pub const DROP: usize = 1;
    pub const SIGNAL: usize = 2;
    pub const RATE: usize = 3;
    /// In `Live::tcp_frames`.
    pub const RESETS: usize = 0;
    pub const RESENT: usize = 1;
}

/// An hour at one a second.
const FRAMES: usize = 3600;
const MAX_LINKS: usize = 16;

#[derive(Default)]
pub struct LinkLive {
    pub link: Link,
    pub frames: VecDeque<Frame>,
}

/// A counter's two ways together; one that isn't reported adds nothing.
fn both(c: [Option<u64>; 2]) -> Option<u64> {
    c.into_iter().flatten().reduce(u64::saturating_add)
}

/// What two readings `secs` apart add to the graphs. A counter that went back was reset with its driver: that second
/// isn't known.
fn moved(was: &Counts, now: &Link, secs: f64) -> [f32; m::N] {
    let mut v = [f32::NAN; m::N];
    let diff = |a: Option<u64>, b: Option<u64>| a.zip(b).and_then(|(a, b)| b.checked_sub(a)).map_or(f32::NAN, |d| d as f32);
    v[slot::ERR] = diff(both(was.errors), both(now.counts.errors));
    v[slot::DROP] = diff(both(was.drops), both(now.counts.drops));
    for k in 0..2 {
        v[slot::RATE + k] = diff(was.bytes[k], now.counts.bytes[k]) / 1e6 / secs.max(0.05) as f32;
    }
    v[slot::SIGNAL] = now.signal.unwrap_or(f32::NAN);
    v
}

/// How long something has to last before it is worth a notification, and a new link speed before it is believed.
const SETTLE_S: f64 = 5.0;

struct Was {
    link: Link,
    /// The last speed it was seen connected at, kept while it's down: 2.5 Gb/s before and 100 Mb/s after is the news.
    speed: Option<u32>,
    new_speed: Option<(u32, f64)>,
    down_at: Option<f64>,
    gone_at: Option<f64>,
}

/// Works out what happened to the adapters from one look to the next.
#[derive(Default)]
struct Watch {
    seen: HashMap<String, Was>,
    t: Option<f64>,
}

impl Watch {
    /// The events, and which are worth a notification (those come later: only once they last).
    fn look(&mut self, t: f64, links: &[Link]) -> (Vec<(String, What)>, Vec<(String, What)>) {
        let (mut events, mut alerts) = (Vec::new(), Vec::new());
        // the first look, or one after sleep or a pause: what changed meanwhile has no time, so counting starts over
        let first = self.t.replace(t).is_none_or(|was| t - was > GAP_S || t < was);
        if first {
            self.seen.clear();
        }
        for l in links {
            let Some(w) = self.seen.get_mut(&l.name) else {
                if !first {
                    events.push((l.name.clone(), What::New));
                }
                self.seen.insert(l.name.clone(), Was { link: l.clone(), speed: l.mbps.filter(|_| l.up), new_speed: None, down_at: None, gone_at: None });
                continue;
            };
            let mut say = |what: What| events.push((l.name.clone(), what));
            if w.gone_at.take().is_some() {
                say(What::New);
                w.link.up = l.up;
            } else if w.link.up != l.up {
                say(if l.up { What::Up } else { What::Down });
            } else if l.up && w.link.counts.changes.zip(l.counts.changes).is_some_and(|(a, b)| b >= a + 2) {
                say(What::Blip);
            }
            w.down_at = if l.up { None } else if w.link.up { Some(t) } else { w.down_at };
            // a Wi-Fi adapter's speed changes all the time
            if let Some(now) = l.mbps.filter(|_| l.up && !l.wifi) {
                match (w.speed, w.new_speed) {
                    (None, _) => w.speed = Some(now),
                    (Some(old), _) if old == now => w.new_speed = None,
                    (Some(old), Some((new, at))) if new == now => {
                        if t - at >= SETTLE_S {
                            say(What::Speed { from: old, to: now });
                            alerts.push((l.name.clone(), What::Speed { from: old, to: now }));
                            (w.speed, w.new_speed) = (Some(now), None);
                        }
                    }
                    _ => w.new_speed = Some((now, t)),
                }
            }
            if w.down_at.is_some_and(|at| t - at >= SETTLE_S) {
                alerts.push((l.name.clone(), What::Down));
                w.down_at = None;
            }
            w.link = l.clone();
        }
        let here: HashSet<&str> = links.iter().map(|l| l.name.as_str()).collect();
        self.seen.retain(|name, w| {
            if here.contains(name.as_str()) {
                return true;
            }
            let at = *w.gone_at.get_or_insert_with(|| {
                events.push((name.clone(), What::Gone));
                t
            });
            let lasted = t - at >= SETTLE_S;
            if lasted {
                alerts.push((name.clone(), What::Gone));
            }
            !lasted
        });
        (events, alerts)
    }
}

// ---- notifications ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Loss,
    Slow,
    Down,
    Gone,
    Speed,
}

/// Keeps notifications few: one when something begins, no other of its kind about the same thing until it has passed,
/// and never two within the time the user set.
#[derive(Default)]
struct Bell {
    last: HashMap<(String, Kind), f64>,
    raised: HashSet<(String, Kind)>,
}

impl Bell {
    fn once(&mut self, who: &str, kind: Kind, now: f64, again_s: f64) -> bool {
        let key = (who.to_string(), kind);
        if self.last.get(&key).is_some_and(|t| now - t < again_s) {
            return false;
        }
        self.last.insert(key, now);
        true
    }

    /// `over`: past the limit now; `under`: clearly back below it. In between nothing changes, so a figure that hovers
    /// around the limit doesn't ring at every crossing.
    fn level(&mut self, who: &str, kind: Kind, over: bool, under: bool, now: f64, again_s: f64) -> bool {
        let key = (who.to_string(), kind);
        if under {
            self.raised.remove(&key);
        }
        over && !self.raised.contains(&key) && self.once(who, kind, now, again_s) && self.raised.insert(key)
    }
}

/// The least a limit is judged on: a minute of answers, and ten of them.
const JUDGE_S: f64 = 60.0;
const JUDGE_N: u32 = 10;

/// A target's notifications from its last minute or so. Title and text.
fn latency_alerts(bell: &mut Bell, cfg: &Cfg, who: &str, s: &Stats, now: f64) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if !cfg.on || !cfg.alerts || s.sent < JUDGE_N {
        return out;
    }
    let loss = s.loss_pct();
    if bell.level(who, Kind::Loss, loss >= cfg.loss, loss < cfg.loss * 0.5, now, cfg.again_s) {
        out.push(("Network answers are getting lost".into(), format!("{who}: {:.0}% of the last {} got no answer.", loss, s.sent)));
    }
    if bell.level(who, Kind::Slow, s.avg > cfg.ms, s.avg < cfg.ms * 0.8, now, cfg.again_s) {
        out.push(("The network is slow to answer".into(), format!("{who}: {:.0} ms on average over the last minute.", s.avg)));
    }
    out
}

fn link_alert(bell: &mut Bell, cfg: &Cfg, who: &str, what: &What, now: f64) -> Option<(String, String)> {
    let (kind, title) = match what {
        What::Down => (Kind::Down, "Network disconnected"),
        What::Gone => (Kind::Gone, "Network adapter gone"),
        What::Speed { .. } => (Kind::Speed, "Link speed changed"),
        _ => return None,
    };
    (cfg.on && cfg.alerts && bell.once(who, kind, now, cfg.again_s)).then(|| (title.into(), format!("{}.", Event { at: 0, what: what.clone(), who: who.into() }.text())))
}

// ---- saved history ----

/// Seconds one saved line covers.
const LINE_S: u64 = 300;
const KEEP_DAYS: i64 = 30;
/// How far back the page looks.
pub const BACK_S: u64 = 7 * 86400;
const VERSION: u64 = 1;
/// A day's file is about 130 KB at the most; one far larger isn't added to or read.
const MAX_FILE: u64 = 2 << 20;

/// One target over five minutes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// Where the five minutes began, in Unix seconds.
    pub t: u64,
    pub id: String,
    /// "ping", or the TCP port.
    pub how: String,
    pub n: u32,
    pub lost: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jit: Option<f32>,
    #[serde(default)]
    pub cuts: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Rec {
    V(u64),
    L(Line),
    E(Event),
}

impl Line {
    fn of(t: u64, target: &Target, how: Method, s: &Stats) -> Option<Line> {
        let r = |v: f32| v.is_finite().then(|| (v * 100.0).round() / 100.0);
        (s.sent > 0).then(|| Line { t, id: target.id(), how: match how { Method::Ping => "ping".into(), Method::Tcp(p) => p.to_string() }, n: s.sent, lost: s.lost, avg: r(s.avg), min: r(s.min), max: r(s.max), jit: r(s.jitter), cuts: s.interruptions })
    }
}

fn file_name(day: i64) -> String {
    let (y, m, d) = crate::history::date_of(day);
    format!("network-{y:04}-{m:02}-{d:02}.jsonl")
}

fn day_of_file(name: &str) -> Option<i64> {
    let mut p = name.strip_prefix("network-")?.strip_suffix(".jsonl")?.split('-').map(|x| x.parse::<u32>().ok());
    let day = crate::history::day_number(p.next()??, p.next()??, p.next()??);
    (p.next().is_none() && file_name(day) == name).then_some(day)
}

/// The version a file's first line says it has.
fn version(text: &str) -> Option<u64> {
    match serde_json::from_str(text.lines().next()?) {
        Ok(Rec::V(v)) => Some(v),
        _ => None,
    }
}

/// Adds lines to today's file, and deletes one that is over 30 days old: one each time, so a clock that is years ahead
/// for a while doesn't cost the whole history.
fn append(dir: &Path, now: u64, recs: &[Rec]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let today = now as i64 / 86400;
    let old = std::fs::read_dir(dir)?.flatten().filter_map(|e| Some((day_of_file(&e.file_name().to_string_lossy())?, e.path()))).filter(|f| f.0 < today - KEEP_DAYS).min();
    if let Some((_, path)) = old {
        std::fs::remove_file(path)?;
    }
    if recs.is_empty() {
        return Ok(());
    }
    let path = dir.join(file_name(today));
    let len = std::fs::metadata(&path).map_or(0, |m| m.len());
    if len > MAX_FILE {
        return Err(std::io::Error::other("today's file is full"));
    }
    if len > 0 && version(&std::fs::read_to_string(&path).unwrap_or_default()).is_some_and(|v| v > VERSION) {
        return Err(std::io::Error::other("today's file is a newer Cinder's"));
    }
    // a write that was cut short leaves half a line: this one starts on a line of its own
    let mut text = if len == 0 { serde_json::to_string(&Rec::V(VERSION))? } else { String::new() };
    for r in recs {
        text.push('\n');
        text += &serde_json::to_string(r)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
    let end = f.seek(std::io::SeekFrom::End(0))?;
    f.write_all(text.as_bytes()).inspect_err(|_| _ = f.set_len(end))
}

/// What was saved from `from` to `to`, oldest first. Lines that don't read are left out; so are files of a newer Cinder.
fn load(dir: &Path, from: u64, to: u64) -> std::io::Result<(Vec<Line>, Vec<Event>)> {
    let (mut lines, mut events) = (Vec::new(), Vec::new());
    for day in from as i64 / 86400..=to as i64 / 86400 {
        let path = dir.join(file_name(day));
        let text = match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(m) if m.len() > 2 * MAX_FILE => continue,
            _ => String::from_utf8_lossy(&std::fs::read(&path)?).into_owned(),
        };
        if version(&text).is_some_and(|v| v > VERSION) {
            continue;
        }
        for l in text.lines() {
            match serde_json::from_str(l) {
                Ok(Rec::L(l)) if (from..=to).contains(&l.t) && l.lost <= l.n => lines.push(l),
                Ok(Rec::E(e)) if (from..=to).contains(&e.at) => events.push(e),
                _ => {}
            }
        }
    }
    lines.sort_by_key(|l| l.t);
    events.sort_by_key(|e| e.at);
    events.drain(..events.len().saturating_sub(MAX_EVENTS));
    Ok((lines, events))
}

/// One target's saved lines from `from` on as a graph of averages, one value every `step` seconds (NaN: nothing
/// saved), and their figures together.
pub fn curve(lines: &[Line], target: &Target, from: u64, to: u64, step: u64) -> (Vec<f32>, Stats) {
    let id = target.id();
    let mut sums = vec![(0.0f64, 0u32); ((to - from) / step + 1) as usize];
    let mut all = stats(std::iter::empty());
    let (mut sum, mut jit, mut n_jit) = (0.0f64, 0.0f64, 0u32);
    for l in lines.iter().filter(|l| l.id == id && (from..=to).contains(&l.t)) {
        let got = l.n - l.lost.min(l.n);
        all.sent = all.sent.saturating_add(l.n);
        all.lost = all.lost.saturating_add(l.lost);
        all.interruptions = all.interruptions.saturating_add(l.cuts);
        if let Some(avg) = l.avg.filter(|_| got > 0) {
            let cell = &mut sums[((l.t - from) / step) as usize];
            *cell = (cell.0 + avg as f64 * got as f64, cell.1 + got);
            sum += avg as f64 * got as f64;
        }
        (all.min, all.max) = (all.min.min(l.min.unwrap_or(f32::NAN)), all.max.max(l.max.unwrap_or(f32::NAN)));
        if let Some(j) = l.jit {
            jit += j as f64 * got as f64;
            n_jit += got;
        }
    }
    if all.sent > all.lost {
        all.avg = (sum / (all.sent - all.lost) as f64) as f32;
    }
    if n_jit > 0 {
        all.jitter = (jit / n_jit as f64) as f32;
    }
    (sums.into_iter().map(|(s, n)| if n == 0 { f32::NAN } else { (s / n as f64) as f32 }).collect(), all)
}

// ---- what the page reads ----

/// The saved history as last read.
#[derive(Clone, Default)]
pub struct Saved {
    pub lines: Vec<Line>,
    pub error: Option<String>,
    /// When it was read, on `clock`.
    pub at: Option<f64>,
}

#[derive(Default)]
pub struct Live {
    pub links: Vec<LinkLive>,
    pub tcp: Option<TcpCounts>,
    pub tcp_frames: VecDeque<Frame>,
    /// What `rounds`, `frames` and `aims` are about, by place.
    pub targets: Vec<Target>,
    pub aims: Vec<Aim>,
    pub rounds: VecDeque<Round>,
    pub frames: VecDeque<Frame>,
    /// Oldest first.
    pub events: VecDeque<Event>,
    pub saved: Saved,
    pub programs: crate::netprocs::Programs,
    /// Events not in the file yet.
    unsaved: Vec<Event>,
    /// Why the last lines couldn't be saved.
    pub save_error: Option<String>,
}

impl Live {
    fn event(&mut self, at: u64, who: String, what: What) {
        let e = Event { at, what, who };
        if self.events.len() == MAX_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(e.clone());
        if self.unsaved.len() < MAX_EVENTS {
            self.unsaved.push(e);
        }
    }

    /// The figures of target `i` over the last `range` seconds.
    pub fn stats(&self, i: usize, now: f64, range: f64) -> Stats {
        stats(self.rounds.iter().skip(self.rounds.partition_point(|r| r.t < now - range)).map(|r| r.out[i]))
    }

    fn round(&mut self, r: Round) {
        let mut v = [f32::NAN; m::N];
        for (v, o) in v.iter_mut().zip(r.out) {
            if let Outcome::Reply(ms) = o {
                *v = ms;
            }
        }
        push(&mut self.frames, r.t, v);
        self.rounds.push_back(r);
        trim(&mut self.rounds);
    }

    /// Target `i` is another machine now (the router of another network): its figures start over.
    fn forget(&mut self, i: usize) {
        self.aims[i] = Aim::default();
        self.rounds.iter_mut().for_each(|r| r.out[i] = Outcome::Skip);
        self.frames.iter_mut().for_each(|f| f.v[i] = f32::NAN);
    }
}

fn trim<T>(q: &mut VecDeque<T>) {
    while q.len() > FRAMES {
        q.pop_front();
    }
}

fn push(q: &mut VecDeque<Frame>, t: f64, v: [f32; m::N]) {
    if let Some(last) = q.back().map(|f| f.t).filter(|last| t - last > GAP_S) {
        q.push_back(Frame { t: last + 0.001, v: [f32::NAN; m::N] });
    }
    q.push_back(Frame { t, v });
    trim(q);
}

pub struct NetMon {
    cfg: Mutex<Cfg>,
    live: Mutex<Live>,
    born: Instant,
    /// When the page, and its list of programs, were last drawn: milliseconds since `born`, 0 for never.
    page: AtomicU64,
    list: AtomicU64,
    loading: AtomicBool,
    threads: OnceLock<[std::thread::Thread; 2]>,
}

impl Default for NetMon {
    fn default() -> Self {
        NetMon { cfg: Default::default(), live: Default::default(), born: Instant::now(), page: AtomicU64::new(0), list: AtomicU64::new(0), loading: AtomicBool::new(false), threads: OnceLock::new() }
    }
}

/// The page or the list of programs counts as shown this long after it was last drawn.
const SHOWN_MS: u64 = 3000;

impl NetMon {
    /// Takes over the settings: called at the start and whenever one changes.
    pub fn set(&self, s: &Settings) {
        let new = Cfg::of(s);
        let mut cfg = self.cfg.lock().unwrap_or_else(|e| e.into_inner());
        if *cfg != new {
            *cfg = new;
            drop(cfg);
            self.wake();
        }
    }

    /// What the page draws. Held for moments only: neither thread waits for anything with it.
    pub fn live(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn cfg(&self) -> Cfg {
        self.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn wake(&self) {
        self.threads.get().into_iter().flatten().for_each(|t| t.unpark());
    }

    fn mark(&self, at: &AtomicU64) {
        let was = at.swap((self.born.elapsed().as_millis() as u64).max(1), Relaxed);
        if !self.shown(was) {
            self.wake();
        }
    }

    fn shown(&self, at: u64) -> bool {
        at != 0 && (self.born.elapsed().as_millis() as u64).saturating_sub(at) < SHOWN_MS
    }

    /// The page is being drawn: called every frame of it.
    pub fn page_drawn(&self) {
        self.mark(&self.page);
    }

    /// The list of programs is on the screen.
    pub fn list_drawn(&self) {
        self.mark(&self.list);
    }

    /// Reads the saved history when it was never read or five minutes ago, on a thread of its own.
    pub fn read_saved(self: &Arc<Self>) {
        let now = clock(Instant::now());
        if self.threads.get().is_none() || self.live().saved.at.is_some_and(|t| now - t < LINE_S as f64) || self.loading.swap(true, Relaxed) {
            return;
        }
        let mon = self.clone();
        std::thread::spawn(move || {
            let to = crate::tune::unix_now();
            let got = load(&crate::settings::net_dir(), to.saturating_sub(BACK_S), to);
            let mut live = mon.live();
            let first = live.saved.at.is_none();
            let (lines, events, error) = match got {
                Ok((l, e)) => (l, e, None),
                Err(e) => (Vec::new(), Vec::new(), Some(format!("The saved history couldn't be read: {e}"))),
            };
            live.saved = Saved { lines, error, at: Some(now) };
            // the events from before this start go in front of its own, once
            if first {
                let targets = mon.cfg().targets;
                let from = live.events.front().map_or(to, |e| e.at);
                for mut e in events.into_iter().filter(|e| e.at < from).rev() {
                    if matches!(e.what, What::Silent | What::Answers { .. }) {
                        e.who = targets.iter().find(|t| t.id() == e.who).map_or("A target you removed".into(), Target::label);
                    }
                    if live.events.len() < MAX_EVENTS {
                        live.events.push_front(e);
                    }
                }
            }
            drop(live);
            mon.loading.store(false, Relaxed);
        });
    }

    /// Puts made-up figures in for a screenshot or a test.
    #[cfg(test)]
    pub fn fake(&self, live: Live) {
        *self.live() = live;
    }
}

// ---- the threads ----

/// Starts the monitor's threads.
pub fn spawn(mon: Arc<NetMon>) {
    let start = |name: &str, run: fn(&NetMon)| {
        let mon = mon.clone();
        std::thread::Builder::new().name(name.into()).spawn(move || run(&mon)).map(|t| t.thread().clone())
    };
    match (start("net-latency", latency), start("net-counters", counters)) {
        (Ok(a), Ok(b)) => _ = mon.threads.set([a, b]),
        _ => crate::diag::log("the network monitor's threads didn't start"),
    }
    // (settings or a drawn page that came before the threads could be woken)
    mon.wake();
}

/// Waits until `secs` after `from`, or less when something changes.
fn wait(from: Instant, secs: f64) {
    if let Some(left) = Duration::from_secs_f64(secs).checked_sub(from.elapsed()) {
        std::thread::park_timeout(left);
    }
}

/// The counters' thread: once a second while anything wants them.
fn counters(mon: &NetMon) {
    let (mut watch, mut bell) = (Watch::default(), Bell::default());
    let (mut was, mut tcp): (HashMap<String, Counts>, Option<TcpCounts>) = Default::default();
    let mut last: Option<f64> = None;
    let (mut programs, mut listed) = (None::<crate::netprocs::Reader>, 0.0);
    let mut saved = Saver::default();
    loop {
        let (now, cfg) = (Instant::now(), mon.cfg());
        let t = clock(now);
        let list = mon.shown(mon.list.load(Relaxed));
        saved.pass(mon, &cfg, t);
        if !cfg.on && !mon.shown(mon.page.load(Relaxed)) {
            (watch, last, programs) = (Watch::default(), None, None);
            std::thread::park();
            continue;
        }
        let (links, tcp_now) = (crate::sys::net::links(), crate::sys::net::tcp_counts());
        let (events, alerts) = watch.look(t, &links);
        let secs = last.replace(t).map(|l| t - l).filter(|s| *s <= GAP_S);
        let at = crate::tune::unix_now();
        {
            let mut live = mon.live();
            for (who, what) in events {
                live.event(at, who, what);
            }
            let mut old = std::mem::take(&mut live.links);
            for link in links.into_iter().take(MAX_LINKS) {
                let mut frames = old.iter_mut().find(|l| l.link.name == link.name).map(|l| std::mem::take(&mut l.frames)).unwrap_or_default();
                let before = was.insert(link.name.clone(), link.counts);
                if let Some((before, secs)) = before.zip(secs) {
                    push(&mut frames, t, moved(&before, &link, secs));
                }
                live.links.push(LinkLive { link, frames });
            }
            was.retain(|name, _| live.links.iter().any(|l| l.link.name == *name));
            if let (Some(a), Some(b), Some(_)) = (tcp, tcp_now, secs) {
                let mut v = [f32::NAN; m::N];
                (v[slot::RESETS], v[slot::RESENT]) = (b.resets.saturating_sub(a.resets) as f32, b.resent.saturating_sub(a.resent) as f32);
                push(&mut live.tcp_frames, t, v);
            }
            (tcp, live.tcp) = (tcp_now, tcp_now);
        }
        for (title, body) in alerts.iter().filter_map(|(who, what)| link_alert(&mut bell, &cfg, who, what, t)) {
            crate::sys::notify(&title, &body, false);
        }
        // the programs every other second; a list that was scrolled away keeps its totals for as long as the page is open
        if list && t - listed >= 1.9 {
            listed = t;
            let found = programs.get_or_insert_with(Default::default).pass(now);
            mon.live().programs = found;
        } else if !list && let Some(p) = &mut programs {
            p.pause();
        }
        wait(now, 1.0);
    }
}

/// Collects the 5-minute lines and writes them.
#[derive(Default)]
struct Saver {
    /// Where the present five minutes began: on `clock`, and in Unix seconds.
    from: Option<(f64, u64)>,
}

impl Saver {
    fn pass(&mut self, mon: &NetMon, cfg: &Cfg, t: f64) {
        let unix = crate::tune::unix_now();
        let Some((from, at)) = self.from else {
            if cfg.on {
                self.from = Some((t, unix));
            }
            return;
        };
        // when it's switched off, what there is by then is kept
        if cfg.on && t - from < LINE_S as f64 {
            return;
        }
        self.from = cfg.on.then_some((t, unix));
        let recs = {
            let mut live = mon.live();
            let recent = live.rounds.partition_point(|r| r.t < from);
            let mut recs: Vec<Rec> = live.targets.iter().enumerate().filter_map(|(i, target)| Line::of(at, target, live.aims[i].method?, &stats(live.rounds.range(recent..).map(|r| r.out[i])))).map(Rec::L).collect();
            let ids: Vec<(String, String)> = live.targets.iter().map(|t| (t.label(), t.id())).collect();
            recs.extend(std::mem::take(&mut live.unsaved).into_iter().filter_map(|mut e| {
                if matches!(e.what, What::Silent | What::Answers { .. }) {
                    // a host's name stays out of the file
                    e.who = ids.iter().find(|i| i.0 == e.who)?.1.clone();
                }
                Some(Rec::E(e))
            }));
            recs
        };
        let error = append(&crate::settings::net_dir(), unix, &recs).err();
        let mut live = mon.live();
        if let Some(e) = error.as_ref().filter(|_| live.save_error.is_none()) {
            crate::diag::log(&format!("the network history couldn't be saved: {e}"));
        }
        live.save_error = error.map(|e| e.to_string());
    }
}

/// Addresses of the names that were looked up. A lookup can take half a minute, so each runs on a thread of its own.
#[derive(Clone, Default)]
struct Names(Arc<Mutex<HashMap<String, Name>>>);

#[derive(Default)]
struct Name {
    ip: Option<IpAddr>,
    asked: Option<Instant>,
    busy: bool,
}

impl Names {
    /// The address of `host`; looked up when there is none yet, or again when it no longer answers (`stale`).
    fn get(&self, host: &str, stale: bool) -> Option<IpAddr> {
        if let Ok(ip) = host.parse() {
            return Some(ip);
        }
        let mut names = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let n = names.entry(host.to_string()).or_default();
        if (n.ip.is_none() || stale) && !n.busy && n.asked.is_none_or(|t| t.elapsed().as_secs() >= if n.ip.is_some() { 60 } else { 10 }) {
            (n.busy, n.asked) = (true, Some(Instant::now()));
            let (names, host) = (self.0.clone(), host.to_string());
            std::thread::spawn(move || {
                let found: Vec<IpAddr> = (host.as_str(), 0).to_socket_addrs().map(|a| a.map(|a| a.ip()).collect()).unwrap_or_default();
                let ip = found.iter().find(|ip| ip.is_ipv4()).or(found.first()).copied();
                if let Some(n) = names.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&host) {
                    // the old address stays when nothing new is found
                    (n.ip, n.busy) = (ip.or(n.ip), false);
                }
            });
        }
        n.ip
    }
}

/// Times one TCP connection.
fn connect(ip: IpAddr, port: u16, timeout: Duration) -> Outcome {
    use std::io::ErrorKind::*;
    let t0 = Instant::now();
    match TcpStream::connect_timeout(&SocketAddr::new(ip, port), timeout) {
        Ok(_) => Outcome::Reply(t0.elapsed().as_secs_f32() * 1000.0),
        Err(e) => match e.kind() {
            ConnectionRefused => Outcome::Closed,
            NetworkUnreachable | NetworkDown | AddrNotAvailable => Outcome::NoRoute,
            _ => Outcome::Lost,
        },
    }
}

/// Set once this account turned out not to be allowed to ping.
static NO_PING: AtomicBool = AtomicBool::new(false);

/// Asks `ip` once by `how`.
fn ask(ip: IpAddr, how: Method, timeout: Duration) -> Outcome {
    match how {
        Method::Tcp(port) => connect(ip, port, timeout),
        Method::Ping => match crate::sys::net::ping(ip, timeout) {
            Ping::Reply(ms) => Outcome::Reply(ms),
            Ping::Lost => Outcome::Lost,
            Ping::NoRoute => Outcome::NoRoute,
            Ping::Denied => {
                NO_PING.store(true, Relaxed);
                Outcome::Skip
            }
        },
    }
}

/// After sleep a network takes a while to come back: no answer in this time isn't a loss.
const GRACE_S: f64 = 15.0;

/// Whether a round's losses say nothing: it is the first after a gap, soon after one, or it was itself held up
/// (the PC slept in the middle of it, or Cinder was stopped).
fn held_up(last: Option<f64>, t: f64, took: f64, every_s: f64, timeout_s: f64, grace: &mut f64) -> bool {
    if last.is_some_and(|l| t - l > every_s + 5.0) || took > timeout_s + 2.0 {
        *grace = t + took + GRACE_S;
    }
    t < *grace
}

/// The latency thread: every target asked at once, every so many seconds.
fn latency(mon: &NetMon) {
    let (names, mut bell) = (Names::default(), Bell::default());
    let (mut last, mut grace, mut router) = (None::<f64>, f64::MIN, None::<IpAddr>);
    loop {
        let (now, cfg) = (Instant::now(), mon.cfg());
        {
            let mut live = mon.live();
            if live.targets != cfg.targets {
                // those that stay keep their figures
                let keep: Vec<Option<usize>> = cfg.targets.iter().map(|t| live.targets.iter().position(|o| o == t)).collect();
                live.aims = keep.iter().map(|k| k.map(|k| live.aims[k].clone()).unwrap_or_default()).collect();
                live.rounds.iter_mut().for_each(|r| r.out = std::array::from_fn(|i| keep.get(i).copied().flatten().map_or(Outcome::Skip, |k| r.out[k])));
                live.frames.iter_mut().for_each(|f| {
                    let old = f.v;
                    (0..MAX_TARGETS).for_each(|i| f.v[i] = keep.get(i).copied().flatten().map_or(f32::NAN, |k| old[k]));
                });
                live.targets = cfg.targets.clone();
            }
        }
        if !cfg.on || cfg.targets.is_empty() {
            last = None;
            std::thread::park();
            continue;
        }
        let gateway = cfg.targets.iter().any(|t| t.host == GATEWAY).then(crate::sys::net::gateway).flatten();
        let t = clock(now);
        let plan: Vec<(Option<IpAddr>, Method, Option<Outcome>)> = {
            let mut live = mon.live();
            cfg.targets.iter().enumerate().map(|(i, target)| {
                let (ip, none) = if target.host == GATEWAY { (gateway, Outcome::NoRoute) } else { (names.get(&target.host, live.aims[i].misses >= RUN), Outcome::Unresolved) };
                if target.host == GATEWAY && gateway.is_some() && router.replace(gateway.unwrap()).is_some_and(|r| Some(r) != gateway) {
                    live.forget(i);
                }
                (ip, live.aims[i].next(target.port, !NO_PING.load(Relaxed)), ip.is_none().then_some(none))
            }).collect()
        };
        let timeout = Duration::from_millis((cfg.every_s as u64 * 900).min(1000));
        let mut out: Vec<Outcome> = std::thread::scope(|s| {
            let asked: Vec<_> = plan.iter().map(|(ip, how, _)| ip.map(|ip| s.spawn(move || ask(ip, *how, timeout)))).collect();
            asked.into_iter().zip(&plan).map(|(a, p)| a.map_or(p.2.unwrap_or(Outcome::Skip), |a| a.join().unwrap_or(Outcome::Skip))).collect()
        });
        if held_up(last, t, clock(Instant::now()) - t, cfg.every_s as f64, timeout.as_secs_f64(), &mut grace) {
            out.iter_mut().filter(|o| **o == Outcome::Lost).for_each(|o| *o = Outcome::Skip);
        }
        last = Some(t);
        let at = crate::tune::unix_now();
        let mut news = Vec::new();
        {
            let mut live = mon.live();
            let mut r = Round { t, out: [Outcome::Skip; MAX_TARGETS] };
            for (i, target) in cfg.targets.iter().enumerate() {
                let (o, what) = live.aims[i].take(t, plan[i].1, target.port, out[i]);
                r.out[i] = o;
                if let Some(what) = what {
                    live.event(at, target.label(), what);
                }
            }
            live.round(r);
            let window = JUDGE_S.max(cfg.every_s as f64 * (JUDGE_N as f64 + 0.5));
            for (i, target) in cfg.targets.iter().enumerate() {
                news.extend(latency_alerts(&mut bell, &cfg, &target.label(), &live.stats(i, t, window), t));
            }
        }
        news.iter().for_each(|(title, body)| crate::sys::notify(title, body, false));
        wait(now, cfg.every_s as f64);
    }
}

// ---- the report ----

/// The network in lines for the test report: adapters by model and driver, link speeds, error counts. Never an
/// address, a network's name or a target. Reads the system, so never on the window's thread.
pub fn report(mon: &NetMon) -> Vec<String> {
    let (links, cfg) = (crate::sys::net::links(), mon.cfg());
    let sum = |c| both(c).map_or("not reported".into(), |n| n.to_string());
    let mut out: Vec<String> = crate::sys::net_adapters().iter().filter_map(|a| {
        // (an adapter's own name can be one the user gave it)
        let l = links.iter().find(|l| l.name == a.name)?;
        let state = if a.up { a.link_mbps.map_or("connected".into(), |s| format!("connected at {}", crate::net::link_speed(s))) } else { "not connected".into() };
        let driver = if a.driver.is_empty() { String::new() } else { format!(" (driver {})", a.driver) };
        Some(format!("network adapter: {} · {}{driver} · {state} · errors {} · drops {}", if a.wifi { "Wi-Fi" } else { "Ethernet" }, a.model, sum(l.counts.errors), sum(l.counts.drops)))
    }).collect();
    if let Some(t) = crate::sys::net::tcp_counts() {
        out.push(format!("network, whole PC since it started: {} connections reset · {} packets sent again", t.resets, t.resent));
    }
    let live = mon.live();
    let answer = live.aims.iter().filter(|a| a.method.is_some()).count();
    out.push(if cfg.on { format!("latency monitoring: on, every {} s · {} targets, {answer} answer · pings {}", cfg.every_s, cfg.targets.len(), if NO_PING.load(Relaxed) { "not allowed" } else { "allowed" }) } else { "latency monitoring: off".into() });
    out
}

/// By hand on real hardware: the counters over a few seconds, and pings and connections to the router and to this PC.
/// Prints figures only: no address, no network's name.
#[cfg(test)]
pub fn live_check() {
    let a = crate::sys::net::links();
    println!("tcp {:?}", crate::sys::net::tcp_counts());
    std::thread::sleep(Duration::from_secs(2));
    for (l, was) in crate::sys::net::links().iter().zip(&a) {
        let v = moved(&was.counts, l, 2.0);
        println!("{}: wifi {} up {} {:?} Mb/s, signal {:?}, down {:.3} up {:.3} MB/s\n  {:?}", l.name, l.wifi, l.up, l.mbps, l.signal, v[slot::RATE], v[slot::RATE + 1], l.counts);
    }
    for a in crate::sys::net_adapters() {
        println!("adapter: wifi {} up {} {:?} model {:?} driver {:?} mac {} dns {} router {} ssid {} band {:?} quality {:?} location off {}", a.wifi, a.up, a.link_mbps, a.model, a.driver, a.mac.is_some(), a.dns.len(), a.gateway.is_some(), a.ssid.is_some(), a.band, a.quality_pct, a.wifi_denied);
    }
    let second = Duration::from_secs(1);
    let router = crate::sys::net::gateway();
    println!("router found: {}", router.is_some());
    for (name, ip) in [("this PC", Some("127.0.0.1".parse().unwrap())), ("this PC, IPv6", Some("::1".parse().unwrap())), ("router", router), ("nobody (192.0.2.1)", Some("192.0.2.1".parse().unwrap()))] {
        let Some(ip) = ip else { continue };
        let all: Vec<Outcome> = (0..10).map(|_| ask(ip, Method::Ping, second)).collect();
        println!("ping {name}: {:?}\n  first {:?}", stats(all.iter().copied()), all[0]);
    }
    let here = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = here.local_addr().unwrap().port();
    println!("tcp to this PC, open: {:?}", connect("127.0.0.1".parse().unwrap(), port, second));
    drop(here);
    println!("tcp to this PC, closed: {:?}", connect("127.0.0.1".parse().unwrap(), port, second));
    report(&NetMon::default()).iter().for_each(|l| println!("report: {l}"));
}
