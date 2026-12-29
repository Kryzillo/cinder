//! Which programs use the network, from the system's own counters: no packet is looked at, nothing is saved. Read every
//! other second while the list is on the screen, and not otherwise. Traffic that stays on this PC (127.0.0.1) is left
//! out: programs talking to each other don't use the network.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Instant;

/// One program (a process) that has connections or moved something.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prog {
    pub pid: u32,
    pub name: String,
    /// Received and sent, bytes a second; None: only its connections are known.
    pub rate: Option<[f32; 2]>,
    /// Received and sent while the list was on the screen.
    pub total: [u64; 2],
    /// Its open TCP connections.
    pub conns: u32,
}

/// Why the list is less than everything.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Known {
    #[default]
    Waiting,
    Bytes,
    /// The system doesn't tell this account how much each program moves: Windows' error code (5: a permission it can
    /// get), 0 where it has no such figures.
    Counts(u32),
    /// The system's list of connections couldn't be read.
    Nothing,
}

#[derive(Clone, Debug, Default)]
pub struct Programs {
    /// Busiest first.
    pub list: Vec<Prog>,
    pub known: Known,
    /// Connections of programs this account can't look into.
    pub others: u32,
    /// Traffic came faster than Windows' records of it could be taken in: the figures are too low.
    pub missed: bool,
}

/// What one look at the system gives: by process, what it moved since the look before and its connections now.
#[derive(Default)]
pub struct Look {
    pub moved: HashMap<u32, [u64; 2]>,
    pub conns: HashMap<u32, u32>,
    pub known: Known,
    pub others: u32,
    pub missed: bool,
}

#[derive(Default)]
pub struct Reader {
    source: crate::sys::net::Source,
    totals: HashMap<(u32, u64), [u64; 2]>,
    at: Option<Instant>,
}

impl Reader {
    pub fn pass(&mut self, now: Instant) -> Programs {
        let secs = self.at.replace(now).map(|t| now.duration_since(t).as_secs_f32());
        let look = self.source.look(secs.is_none());
        let who = self.source.names(look.conns.keys().chain(look.moved.keys()).chain(self.totals.keys().map(|k| &k.0)).copied());
        fold(&mut self.totals, look, secs, &who)
    }

    /// The list left the screen: nothing is read or listened to until it's back, and what happens meanwhile isn't
    /// counted.
    pub fn pause(&mut self) {
        if self.at.take().is_some() {
            self.source = Default::default();
        }
    }
}

/// The list from one look. `who`: when each process started and its name; one that isn't in it has ended.
fn fold(totals: &mut HashMap<(u32, u64), [u64; 2]>, look: Look, secs: Option<f32>, who: &HashMap<u32, (u64, String)>) -> Programs {
    totals.retain(|(pid, start), _| who.get(pid).is_some_and(|w| w.0 == *start));
    for (pid, b) in &look.moved {
        if let Some((start, _)) = who.get(pid) {
            let t = totals.entry((*pid, *start)).or_default();
            *t = [t[0].saturating_add(b[0]), t[1].saturating_add(b[1])];
        }
    }
    let bytes = look.known == Known::Bytes;
    let mut list: Vec<Prog> = who.iter().filter_map(|(pid, (start, name))| {
        let total = totals.get(&(*pid, *start)).copied().unwrap_or_default();
        let conns = look.conns.get(pid).copied().unwrap_or(0);
        let moved = look.moved.get(pid).copied().unwrap_or_default();
        let rate = secs.filter(|s| bytes && *s > 0.0).map(|s| moved.map(|b| b as f32 / s));
        (conns > 0 || total != [0, 0]).then(|| Prog { pid: *pid, name: name.clone(), rate, total, conns })
    }).collect();
    let busy = |p: &Prog| p.rate.map_or(0.0, |r| r[0] + r[1]);
    list.sort_by(|a, b| busy(b).total_cmp(&busy(a)).then_with(|| (b.total[0].saturating_add(b.total[1])).cmp(&(a.total[0].saturating_add(a.total[1])))).then_with(|| b.conns.cmp(&a.conns)).then_with(|| a.name.cmp(&b.name)).then_with(|| a.pid.cmp(&b.pid)));
    Programs { list, known: look.known, others: look.others, missed: look.missed }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_ne_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// Whether an address is this PC itself.
fn at_home(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback()
}

/// Linux: the kernel's answer to a list of TCP sockets (sock_diag).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub mod diag {
    use super::*;

    /// One TCP socket.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Sock {
        /// The kernel's number for it, never used twice.
        pub cookie: u64,
        /// What `/proc/<pid>/fd` calls it.
        pub inode: u32,
        /// Received and sent so far; None: a kernel that doesn't say.
        pub bytes: Option<[u64; 2]>,
        pub home: bool,
    }

    /// The sockets in `buf`, one read from the kernel, added to `out`. True once it said that was all; an error it
    /// answered with, or something that isn't an answer, is an Err.
    pub fn parse(buf: &[u8], out: &mut Vec<Sock>) -> Result<bool, i32> {
        let mut at = 0;
        // netlink header: length u32, type u16, flags u16, sequence u32, port u32
        while let (Some(len), Some(kind)) = (u32_at(buf, at), u16_at(buf, at + 4)) {
            let len = len as usize;
            let msg = buf.get(at + 16..at.checked_add(len).ok_or(0)?).ok_or(0)?;
            match kind {
                3 => return Ok(true), // NLMSG_DONE
                2 => return Err(u32_at(msg, 0).map_or(0, |e| (e as i32).wrapping_neg())), // NLMSG_ERROR
                20 => out.extend(sock(msg)), // SOCK_DIAG_BY_FAMILY
                _ => {}
            }
            at += len.next_multiple_of(4);
        }
        Ok(false)
    }

    /// inet_diag_msg: family, state, timer, retransmits (a byte each), ports, addresses at 8 and 24, interface,
    /// cookie at 44, …, inode at 68, then attributes; attribute 2 is tcp_info, whose bytes_acked and bytes_received are
    /// at 120 and 128 (Linux 4.1 and newer).
    fn sock(msg: &[u8]) -> Option<Sock> {
        let far: [u8; 16] = msg.get(24..40)?.try_into().ok()?;
        let ip = match *msg.first()? {
            2 => IpAddr::from([far[0], far[1], far[2], far[3]]),
            10 => IpAddr::from(far),
            _ => return None,
        };
        let mut s = Sock { cookie: u64_at(msg, 44)?, inode: u32_at(msg, 68)?, bytes: None, home: at_home(ip) };
        let mut at = 72;
        while let (Some(len), Some(kind)) = (u16_at(msg, at), u16_at(msg, at + 2)) {
            let len = len as usize;
            if len < 4 {
                break;
            }
            if kind == 2 {
                let info = msg.get(at + 4..at + len)?;
                s.bytes = u64_at(info, 128).zip(u64_at(info, 120)).map(|(down, up)| [down, up]);
            }
            at += len.next_multiple_of(4);
        }
        Some(s)
    }

    /// What each process moved since the pass before, and its connections. `owner`: whose socket an inode is. `prev`
    /// becomes this pass's; on the `first` it only says where counting starts.
    pub fn tally(prev: &mut HashMap<u64, [u64; 2]>, socks: &[Sock], owner: &HashMap<u32, u32>, first: bool) -> Look {
        let mut look = Look { known: Known::Bytes, ..Default::default() };
        let mut next = HashMap::with_capacity(socks.len());
        for s in socks.iter().filter(|s| !s.home) {
            let now = s.bytes.unwrap_or_default();
            // a connection made since then did all of it since then
            let was = prev.get(&s.cookie).copied().unwrap_or(if first { now } else { [0, 0] });
            next.insert(s.cookie, now);
            // (inode 0: closed by its program, the kernel is still winding it up)
            let Some(pid) = owner.get(&s.inode) else {
                look.others += (s.inode != 0) as u32;
                continue;
            };
            *look.conns.entry(*pid).or_default() += 1;
            let m = look.moved.entry(*pid).or_default();
            *m = [m[0] + now[0].saturating_sub(was[0]), m[1] + now[1].saturating_sub(was[1])];
        }
        // Linux before 4.1 has no such counters
        if socks.iter().any(|s| s.bytes.is_none()) {
            look.known = Known::Counts(0);
        }
        *prev = next;
        look
    }
}

/// Windows: the records of its TCP/IP driver (Microsoft-Windows-TCPIP). The members of Performance Log Users may listen
/// to them, as to the frame records; the better known kernel network provider is for administrators only.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod tcpip {
    use super::*;

    /// The records listened to: connections there are, made and accepted; TCP received and sent; UDP sent and received.
    pub const IDS: [u16; 7] = [1300, 1033, 1017, 1074, 1332, 1169, 1170];
    /// Connections remembered at the most.
    const MAX: usize = 50_000;

    #[derive(Default)]
    pub struct Seen {
        /// A connection's block in the driver: its process, and whether it goes to this PC itself.
        owner: HashMap<u64, (u32, bool)>,
        pub moved: HashMap<u32, [u64; 2]>,
    }

    /// A length and as many bytes at `at` (a socket address): where the next field is, and whether it's this PC.
    fn address(b: &[u8], at: usize) -> Option<(usize, bool)> {
        let end = at.checked_add(4)?.checked_add(u32_at(b, at)? as usize)?;
        let a = b.get(at + 4..end)?;
        // Windows' families: 2 IPv4 (the address at 4), 23 IPv6 (at 8)
        let ip = match u16_at(a, 0) {
            Some(2) => a.get(4..8).and_then(|x| <[u8; 4]>::try_from(x).ok()).map(IpAddr::from),
            Some(23) => a.get(8..24).and_then(|x| <[u8; 16]>::try_from(x).ok()).map(IpAddr::from),
            _ => None,
        };
        Some((end, ip.is_some_and(at_home)))
    }

    impl Seen {
        /// Takes in one record; one too short for what it says is left out.
        pub fn take(&mut self, id: u16, b: &[u8]) -> Option<()> {
            match id {
                // block, local, remote, state, process
                1300 => {
                    let (at, home) = address(b, address(b, 8)?.0)?;
                    self.owned(u64_at(b, 0)?, u32_at(b, at + 4)?, home);
                }
                // local, remote, status, process, compartment, block
                1033 | 1017 => {
                    let (at, home) = address(b, address(b, 0)?.0)?;
                    self.owned(u64_at(b, at + 12)?, u32_at(b, at + 4)?, home);
                }
                1074 | 1332 => {
                    let (pid, home) = *self.owner.get(&u64_at(b, 0)?)?;
                    self.add(pid, home, (id == 1332) as usize, u32_at(b, if id == 1332 { 16 } else { 8 })?);
                }
                // endpoint, messages, bytes, local, remote, process
                1169 | 1170 => {
                    let (at, home) = address(b, address(b, 16)?.0)?;
                    self.add(u32_at(b, at)?, home, (id == 1169) as usize, u32_at(b, 12)?);
                }
                _ => {}
            }
            Some(())
        }

        fn owned(&mut self, block: u64, pid: u32, home: bool) {
            // shortcut: closed connections aren't taken out one by one; read the close records if the start-over at
            // 50,000 ever costs a busy server its figures
            if self.owner.len() >= MAX {
                self.owner.clear();
            }
            self.owner.insert(block, (pid, home));
        }

        fn add(&mut self, pid: u32, home: bool, way: usize, bytes: u32) {
            if !home {
                let m = self.moved.entry(pid).or_default();
                m[way] = m[way].saturating_add(bytes as u64);
            }
        }
    }
}

/// By hand on real hardware: the list over some seconds while `CINDER_NET_URL` (http://address:port/file on the local
/// network) is fetched by this program, whose own row is printed with what it really got. No other program is named.
#[cfg(test)]
pub fn live_check() {
    use std::io::{Read, Write};
    let mut r = Reader::default();
    let show = |p: &Programs, what: &str| {
        let me = p.list.iter().find(|x| x.pid == std::process::id());
        println!("{what}: {:?}, {} programs, {} with traffic, {} connections of others, missed {}; this one: {me:?}", p.known, p.list.len(), p.list.iter().filter(|p| p.total != [0, 0]).count(), p.others, p.missed);
    };
    show(&r.pass(Instant::now()), "first");
    std::thread::sleep(std::time::Duration::from_secs(2));
    show(&r.pass(Instant::now()), "idle");
    let mut open = None;
    if let Some((at, file)) = std::env::var("CINDER_NET_URL").ok().and_then(|u| Some((u.strip_prefix("http://")?.split_once('/')?.0.to_string(), u.rsplit('/').next()?.to_string()))) {
        let mut s = std::net::TcpStream::connect(at).expect("the server");
        write!(s, "GET /{file} HTTP/1.0\r\n\r\n").unwrap();
        // the body, until the server says that was all: it stays open for the look
        let (mut got, mut buf) = (0, vec![0; 1 << 16]);
        while let Ok(n) = s.read(&mut buf)
            && n > 0
        {
            got += n;
        }
        println!("really received: {got} bytes");
        open = Some(s);
    }
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let t = Instant::now();
    let p = r.pass(t);
    show(&p, "after");
    println!("a pass took {:?}", t.elapsed());
    // Windows hands its records over up to a few seconds late
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_secs(2));
        show(&r.pass(Instant::now()), "two seconds later");
    }
    drop(open);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(list: &[(u32, u64, &str)]) -> HashMap<u32, (u64, String)> {
        list.iter().map(|w| (w.0, (w.1, w.2.to_string()))).collect()
    }

    #[test]
    fn a_programs_figures_are_its_own_and_start_over_with_it() {
        let mut totals = HashMap::new();
        let look = |down: u64| Look { moved: HashMap::from([(7, [down, 100]), (8, [1, 1])]), conns: HashMap::from([(7, 2), (9, 1)]), known: Known::Bytes, others: 3, missed: false };
        // the first look has no time before it: no speed, not a speed of 0. Process 8 ended before it could be named
        let p = fold(&mut totals, look(0), None, &who(&[(7, 1, "browser"), (9, 1, "chat")]));
        assert_eq!(p.list.iter().map(|x| (x.name.as_str(), x.rate, x.conns)).collect::<Vec<_>>(), [("browser", None, 2), ("chat", None, 1)]);
        let p = fold(&mut totals, look(4000), Some(2.0), &who(&[(7, 1, "browser"), (9, 1, "chat")]));
        assert_eq!((p.list[0].rate, p.list[0].total, p.list[1].rate, p.others), (Some([2000.0, 50.0]), [4000, 200], Some([0.0, 0.0]), 3));
        // the process ended and its number went to another program
        let p = fold(&mut totals, look(10), Some(2.0), &who(&[(7, 55, "other")]));
        assert_eq!((p.list.len(), p.list[0].total), (1, [10, 100]));
        assert_eq!(totals.len(), 1, "what has ended is forgotten");
        // only connections are known: no speed is made up
        let p = fold(&mut totals, Look { known: Known::Counts(5), moved: HashMap::new(), ..look(0) }, Some(2.0), &who(&[(9, 1, "chat")]));
        assert_eq!((p.list[0].rate, p.known), (None, Known::Counts(5)));
    }

    /// A made-up sock_diag message: an IPv4 connection to `far` with its counters (`info` bytes of tcp_info).
    fn sock(cookie: u64, inode: u32, far: [u8; 4], down: u64, up: u64, info: usize) -> Vec<u8> {
        let mut m = vec![0u8; 72];
        m[0] = 2;
        m[24..28].copy_from_slice(&far);
        m[44..52].copy_from_slice(&cookie.to_ne_bytes());
        m[68..72].copy_from_slice(&inode.to_ne_bytes());
        let mut i = vec![0u8; 136];
        i[120..128].copy_from_slice(&up.to_ne_bytes());
        i[128..136].copy_from_slice(&down.to_ne_bytes());
        // another attribute first, of an odd length
        for (kind, data) in [(5u16, &[1u8, 2, 3][..]), (2, &i[..info])] {
            m.extend((data.len() as u16 + 4).to_ne_bytes());
            m.extend(kind.to_ne_bytes());
            m.extend(data);
            m.resize(m.len().next_multiple_of(4), 0);
        }
        nl(20, &m)
    }

    fn nl(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut m = (body.len() as u32 + 16).to_ne_bytes().to_vec();
        m.extend(kind.to_ne_bytes());
        m.resize(16, 0);
        m.extend(body);
        m
    }

    #[test]
    fn the_kernels_list_of_sockets_is_read_and_junk_isnt() {
        let buf = [sock(1, 11, [192, 0, 2, 1], 500, 60, 136), sock(2, 12, [127, 0, 0, 1], 9, 9, 136), sock(3, 13, [192, 0, 2, 1], 0, 0, 104)].concat();
        let mut out = Vec::new();
        assert_eq!(diag::parse(&buf, &mut out), Ok(false));
        assert_eq!(out[0], diag::Sock { cookie: 1, inode: 11, bytes: Some([500, 60]), home: false });
        assert_eq!((out[1].home, out[2].bytes), (true, None), "a kernel whose tcp_info is shorter doesn't say");
        assert_eq!(diag::parse(&nl(3, &[0; 4]), &mut out), Ok(true));
        assert_eq!(diag::parse(&nl(2, &(-1i32).to_ne_bytes()), &mut out), Err(1));
        // cut anywhere, and lengths that lie: an error or nothing, never a panic or an endless loop
        let whole = sock(1, 11, [192, 0, 2, 1], 500, 60, 136);
        for n in 0..whole.len() {
            let mut o = Vec::new();
            let _ = diag::parse(&whole[..n], &mut o);
            assert!(o.is_empty(), "{n}");
            for lie in [0u8, 1, 3, 255] {
                let mut b = whole.clone();
                b[n] = lie;
                let _ = diag::parse(&b, &mut Vec::new());
            }
        }
    }

    #[test]
    fn a_connections_bytes_count_from_the_first_look_or_from_its_start() {
        let s = |cookie, inode, down| diag::Sock { cookie, inode, bytes: Some([down, 0]), home: false };
        let owner = HashMap::from([(11, 7), (12, 7), (14, 9)]);
        let mut prev = HashMap::new();
        let l = diag::tally(&mut prev, &[s(1, 11, 1_000_000), s(2, 99, 5)], &owner, true);
        assert_eq!((l.moved[&7], l.conns[&7], l.others), ([0, 0], 1, 1), "what came before the first look isn't this list's");
        // one went on, one is new and did all of it since, one is another account's, one is only being wound up
        let l = diag::tally(&mut prev, &[s(1, 11, 1_000_400), s(3, 12, 70), s(2, 99, 900), s(4, 0, 5), diag::Sock { home: true, ..s(5, 14, 999) }], &owner, false);
        assert_eq!((l.moved[&7], l.conns[&7], l.others, l.moved.get(&9)), ([470, 0], 2, 1, None));
        assert_eq!(prev.len(), 4);
        assert_eq!(diag::tally(&mut prev, &[diag::Sock { bytes: None, ..s(1, 11, 0) }], &owner, false).known, Known::Counts(0));
    }

    /// A socket address as the driver writes it, behind its length.
    fn addr(ip: &str) -> Vec<u8> {
        let mut a = match ip.parse().unwrap() {
            IpAddr::V4(ip) => [&[2, 0, 1, 187][..], &ip.octets(), &[0; 8]].concat(),
            IpAddr::V6(ip) => [&[23, 0, 1, 187, 0, 0, 0, 0][..], &ip.octets(), &[0; 4]].concat(),
        };
        a.splice(..0, (a.len() as u32).to_ne_bytes());
        a
    }

    #[test]
    fn windows_records_go_to_the_connections_program() {
        let n = |v: u32| v.to_ne_bytes().to_vec();
        let b = |v: u64| v.to_ne_bytes().to_vec();
        let there = |block, far: &str, pid| [b(block), addr("192.0.2.9"), addr(far), n(4), n(pid)].concat();
        let made = |block, far: &str, pid| [addr("192.0.2.9"), addr(far), n(0), n(pid), n(1), b(block)].concat();
        let (got, sent) = (|block, bytes| [b(block), n(bytes), n(0)].concat(), |block, bytes| [b(block), n(1), n(2), n(bytes)].concat());
        let udp = |far: &str, bytes, pid| [b(5), n(1), n(bytes), addr("192.0.2.9"), addr(far), n(pid)].concat();
        let mut s = tcpip::Seen::default();
        s.take(1300, &there(1, "192.0.2.1", 7));
        s.take(1033, &made(2, "2001:db8::1", 8));
        s.take(1017, &made(3, "127.0.0.1", 9));
        s.take(1074, &got(1, 500));
        s.take(1332, &sent(1, 40));
        s.take(1332, &sent(2, 60));
        s.take(1074, &got(3, 999)); // stays on this PC
        s.take(1074, &got(4, 999)); // a connection nobody introduced
        s.take(1169, &udp("192.0.2.1", 30, 7));
        s.take(1170, &udp("2001:db8::1", 20, 7));
        s.take(1170, &udp("::1", 999, 7));
        assert_eq!(s.moved, HashMap::from([(7, [520, 70]), (8, [0, 60])]));
        // records cut anywhere, and lengths that lie, change nothing or are left out, without a panic
        for (id, full) in [(1300, there(1, "192.0.2.1", 7)), (1033, made(2, "2001:db8::1", 8)), (1074, got(1, 5)), (1332, sent(1, 5)), (1169, udp("192.0.2.1", 5, 7))] {
            for k in 0..full.len() {
                let mut lie = full.clone();
                lie[k] = 255;
                let mut s = tcpip::Seen::default();
                s.take(id, &full[..k]);
                assert!(s.moved.is_empty(), "{id} cut at {k}");
                s.take(id, &lie);
            }
        }
        // a server with endless connections: what's remembered starts over, the sums stay
        for k in 0..120_000u64 {
            s.take(1033, &made(100 + k, "192.0.2.1", 7));
        }
        s.take(1074, &got(100 + 119_999, 1));
        assert_eq!(s.moved[&7], [521, 70]);
    }
}
