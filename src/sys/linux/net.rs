//! Linux's side of the network monitor: adapters' counters, pings, and programs' traffic.

use super::{mbps, nics, rd, sys};
use crate::netmon::{Counts, Link, Ping, TcpCounts};
use crate::netprocs::{Known, Look, diag};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::os::fd::{FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

/// The signal level of a Wi-Fi adapter in dBm, and its link quality in %, from /proc/net/wireless:
/// "wlan0: 0000   54.  -56.  -256 ..." (quality of 70, level).
pub fn signal(wireless: &str, name: &str) -> (Option<i32>, Option<u8>) {
    let Some(rest) = wireless.lines().find_map(|l| l.trim_start().strip_prefix(name)?.strip_prefix(':')) else { return (None, None) };
    let col = |n: usize| rest.split_whitespace().nth(n)?.trim_end_matches('.').parse::<f32>().ok();
    // a driver without a level says 0 or -256
    (col(2).filter(|d| (-120.0..0.0).contains(d)).map(|d| d as i32), col(1).filter(|q| (0.0..=70.0).contains(q)).map(|q| (q * 100.0 / 70.0).round() as u8))
}

/// Every network card with its counters: a dozen small files each, nothing that waits.
pub fn links() -> Vec<Link> {
    let wireless = rd(sys("/proc/net/wireless")).unwrap_or_default();
    nics().into_iter().map(|name| {
        let dir = sys(&format!("/sys/class/net/{name}"));
        let num = |f: &str| rd(dir.join(f)).and_then(|s| s.parse::<u64>().ok());
        let both = |what: &str| [num(&format!("statistics/rx_{what}")), num(&format!("statistics/tx_{what}"))];
        let wifi = dir.join("wireless").exists() || dir.join("phy80211").exists();
        let up = rd(dir.join("operstate")).is_some_and(|s| s == "up");
        Link {
            wifi,
            up,
            // (a Wi-Fi adapter's file has none; its rate is asked for with the details)
            mbps: num("speed").filter(|s| *s > 0 && *s < 10_000_000).map(|s| s as u32),
            signal: signal(&wireless, &name).0.filter(|_| wifi && up).map(|d| d as f32),
            counts: Counts { bytes: both("bytes"), packets: both("packets"), errors: both("errors"), drops: both("dropped"), changes: num("carrier_changes") },
            name,
        }
    }).collect()
}

/// The TCP counters of /proc/net/snmp: a line of names, then one of values.
fn tcp_of(snmp: &str) -> Option<TcpCounts> {
    let mut lines = snmp.lines().filter_map(|l| l.strip_prefix("Tcp:"));
    let (names, values) = (lines.next()?, lines.next()?);
    let get = |k: &str| names.split_whitespace().zip(values.split_whitespace()).find(|p| p.0 == k)?.1.parse::<u64>().ok();
    Some(TcpCounts { resets: get("EstabResets")?, resent: get("RetransSegs")? })
}

pub fn tcp_counts() -> Option<TcpCounts> {
    tcp_of(&rd(sys("/proc/net/snmp"))?)
}

/// The router of the default route with the lowest metric: "Iface Destination Gateway Flags RefCnt Use Metric Mask …",
/// addresses as the kernel has them in memory.
/// shortcut: IPv4 only; read /proc/net/ipv6_route when someone's network has no IPv4 router
fn gateway_of(route: &str) -> Option<IpAddr> {
    route.lines().skip(1).filter_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        let g = u32::from_str_radix(f.get(2)?, 16).ok().filter(|g| *g != 0)?;
        (f[1] == "00000000" && *f.get(7)? == "00000000").then(|| (f[6].parse::<u32>().unwrap_or(u32::MAX), Ipv4Addr::from(g.to_ne_bytes())))
    }).min().map(|r| r.1.into())
}

pub fn gateway() -> Option<IpAddr> {
    gateway_of(&rd(sys("/proc/net/route"))?)
}

/// What it means that there is no ping socket: only a refusal, or a kernel without them, holds for every target. Without
/// IPv6 there is no way to that one address, and too many open files pass.
fn no_socket(errno: Option<i32>) -> Ping {
    match errno {
        Some(libc::EACCES | libc::EPERM | libc::EPROTONOSUPPORT) => Ping::Denied,
        _ => Ping::NoRoute,
    }
}

/// One ping, through the kernel's own ping sockets: no root, but the system decides which groups may
/// (net.ipv4.ping_group_range).
pub fn ping(ip: IpAddr, timeout: Duration) -> Ping {
    use std::io::ErrorKind::*;
    let (family, proto, kind) = if ip.is_ipv4() { (libc::AF_INET, libc::IPPROTO_ICMP, 8) } else { (libc::AF_INET6, libc::IPPROTO_ICMPV6, 128) };
    // SAFETY: a plain socket; the descriptor is checked, and owned from then on
    let sock = unsafe {
        let fd = libc::socket(family, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, proto);
        if fd < 0 {
            return no_socket(std::io::Error::last_os_error().raw_os_error());
        }
        UdpSocket::from(OwnedFd::from_raw_fd(fd))
    };
    let failed = |e: std::io::Error| match e.kind() {
        NetworkUnreachable | NetworkDown | AddrNotAvailable => Ping::NoRoute,
        PermissionDenied => Ping::Denied,
        _ => Ping::Lost,
    };
    // an echo request: type, code, checksum and id (both the kernel's to fill in), sequence, and something to send
    let mut msg = [0u8; 40];
    (msg[0], msg[7]) = (kind, 1);
    let t0 = Instant::now();
    if let Err(e) = sock.connect(SocketAddr::new(ip, 0)).and_then(|()| sock.send(&msg)) {
        return failed(e);
    }
    let mut buf = [0u8; 256];
    loop {
        let Some(left) = timeout.checked_sub(t0.elapsed()).filter(|d| !d.is_zero()) else { return Ping::Lost };
        let _ = sock.set_read_timeout(Some(left));
        match sock.recv(&mut buf) {
            // an echo reply with the same sequence: the socket is this ping's alone
            Ok(n) if n >= 8 && buf[0] == if kind == 8 { 0 } else { 129 } && buf[6..8] == msg[6..8] => return Ping::Reply(t0.elapsed().as_secs_f32() * 1000.0),
            Ok(_) => {}
            Err(e) if e.kind() == Interrupted => {}
            // (a router that says "unreachable" is no answer from the target)
            Err(_) => return Ping::Lost,
        }
    }
}

/// The name servers in use: systemd-resolved's own list, else resolv.conf's. They're the whole PC's, not one adapter's.
pub fn dns() -> Vec<String> {
    let of = |text: String| -> Vec<String> { text.lines().filter_map(|l| l.trim().strip_prefix("nameserver")?.split_whitespace().next()).filter(|a| a.split('%').next().is_some_and(|a| a.parse::<IpAddr>().is_ok())).map(String::from).collect() };
    ["/run/systemd/resolve/resolv.conf", "/etc/resolv.conf"].iter().filter_map(|p| rd(sys(p))).map(of).find(|l| !l.is_empty()).unwrap_or_default()
}

/// What the kernel's wireless extensions say about a connected Wi-Fi adapter: transmit rate in Mb/s, network name, and
/// band. None where the driver doesn't say (newer kernels may refuse them for Wi-Fi 7 connections).
pub fn wifi(name: &str) -> (Option<u32>, Option<String>, Option<String>) {
    if name.len() >= libc::IFNAMSIZ {
        return (None, None, None);
    }
    let mut ssid = [0u8; 33];
    // SAFETY: a plain socket, closed below; each request is zeroed, so the copied name stays NUL-terminated; the name's
    // buffer outlives its request, which says how long it is
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return (None, None, None);
        }
        let ask = |what: libc::c_ulong, fill: &mut dyn FnMut(&mut libc::iwreq)| {
            let mut req: libc::iwreq = std::mem::zeroed();
            for (d, b) in req.ifr_ifrn.ifrn_name.iter_mut().zip(name.bytes()) {
                *d = b as libc::c_char;
            }
            fill(&mut req);
            (libc::ioctl(fd, what as _, &mut req) == 0).then_some(req)
        };
        let rate = ask(libc::SIOCGIWRATE as _, &mut |_| {}).and_then(|r| mbps(r.u.bitrate.value));
        let band = ask(libc::SIOCGIWFREQ as _, &mut |_| {}).and_then(|r| band(r.u.freq.m, r.u.freq.e.into()));
        let buf = ssid.as_mut_ptr();
        let len = ask(libc::SIOCGIWESSID as _, &mut |r| (r.u.essid.pointer, r.u.essid.length) = (buf.cast(), 32)).map_or(0, |r| r.u.essid.length as usize);
        libc::close(fd);
        let id = String::from_utf8_lossy(&ssid[..len.min(32)]).trim_end_matches('\0').to_string();
        (rate, Some(id).filter(|s| !s.is_empty()), band)
    }
}

/// The band of a frequency of `m` times ten to the `e` Hz.
fn band(m: i32, e: i32) -> Option<String> {
    let mhz = m as f64 * 10f64.powi(e) / 1e6;
    let name = match mhz {
        x if (2400.0..2500.0).contains(&x) => "2.4 GHz",
        x if (4900.0..5925.0).contains(&x) => "5 GHz",
        x if (5925.0..7125.0).contains(&x) => "6 GHz",
        _ => return None,
    };
    Some(name.into())
}

/// Reads every TCP connection's counters from the kernel, and whose each is from the user's own programs' open files.
#[derive(Default)]
pub struct Source {
    prev: HashMap<u64, [u64; 2]>,
}

impl Source {
    pub fn look(&mut self, first: bool) -> Look {
        match sockets() {
            Ok(socks) => diag::tally(&mut self.prev, &socks, &owners(), first),
            Err(_) => Look { known: Known::Nothing, ..Default::default() },
        }
    }

    /// When each of these processes started, and its name; one that has ended is left out.
    pub fn names(&mut self, pids: impl Iterator<Item = u32>) -> HashMap<u32, (u64, String)> {
        pids.filter_map(|pid| {
            let read = |f: &str| std::fs::read(sys(&format!("/proc/{pid}/{f}"))).ok();
            Some((pid, (crate::procs::started(pid)?, crate::procs::name(&read("cmdline")?, &String::from_utf8_lossy(&read("stat")?)))))
        }).collect()
    }
}

/// Which process has each socket open, by the socket's inode: /proc/<pid>/fd is only open to its own user. Of several
/// that share one, the oldest.
fn owners() -> HashMap<u32, u32> {
    let mut pids: Vec<u32> = std::fs::read_dir(sys("/proc")).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
    pids.sort_unstable();
    let mut out = HashMap::new();
    for pid in pids {
        for fd in std::fs::read_dir(sys(&format!("/proc/{pid}/fd"))).into_iter().flatten().flatten() {
            if let Some(inode) = std::fs::read_link(fd.path()).ok().and_then(|l| l.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok()) {
                out.entry(inode).or_insert(pid);
            }
        }
    }
    out
}

/// Every open TCP connection, IPv4 and IPv6, from the kernel (NETLINK_SOCK_DIAG, which anyone may ask).
fn sockets() -> Result<Vec<diag::Sock>, i32> {
    let mut out = Vec::new();
    // SAFETY: a netlink socket, checked and owned from then on
    let sock = unsafe {
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::NETLINK_SOCK_DIAG);
        if fd < 0 {
            return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0));
        }
        UdpSocket::from(OwnedFd::from_raw_fd(fd))
    };
    let _ = sock.set_read_timeout(Some(Duration::from_secs(1)));
    let mut buf = vec![0u8; 64 * 1024];
    for family in [libc::AF_INET, libc::AF_INET6] {
        // header: length, type SOCK_DIAG_BY_FAMILY, flags NLM_F_REQUEST | NLM_F_DUMP, sequence, port. Then
        // inet_diag_req_v2: family, protocol, what to add (tcp_info), and the states: all but listening, closed and the
        // two where only the kernel still has it (1 << state, from TCP_ESTABLISHED = 1)
        let mut req = [0u8; 72];
        req[..4].copy_from_slice(&72u32.to_ne_bytes());
        req[4..6].copy_from_slice(&20u16.to_ne_bytes());
        req[6..8].copy_from_slice(&0x301u16.to_ne_bytes());
        (req[16], req[17], req[18]) = (family as u8, libc::IPPROTO_TCP as u8, 2);
        let states: u32 = [1, 2, 4, 5, 8, 9].iter().map(|s| 1 << s).sum();
        req[20..24].copy_from_slice(&states.to_ne_bytes());
        // (not `send`'s own way round: with no peer set, a netlink message goes to the kernel)
        // SAFETY: the buffer and its length match
        if unsafe { libc::send(std::os::fd::AsRawFd::as_raw_fd(&sock), req.as_ptr().cast(), req.len(), 0) } < 0 {
            return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0));
        }
        // a PC with 100,000 connections is not one this list is for
        while out.len() < 100_000 {
            let n = sock.recv(&mut buf).map_err(|e| e.raw_os_error().unwrap_or(0))?;
            if n == 0 || diag::parse(&buf[..n], &mut out)? {
                break;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counters_are_read_from_the_systems_files() {
        let f = super::super::tests::Fake::new("netmon");
        for (file, text) in [("operstate", "up"), ("speed", "2500"), ("carrier_changes", "3"), ("statistics/rx_bytes", "1000"), ("statistics/tx_bytes", "2000"), ("statistics/rx_packets", "10"), ("statistics/tx_packets", "20"), ("statistics/rx_errors", "1"), ("statistics/tx_errors", "0"), ("statistics/rx_dropped", "7")] {
            f.put(&format!("sys/class/net/enp1s0/{file}"), &format!("{text}\n"));
        }
        std::fs::create_dir_all(f.at("sys/class/net/enp1s0/device/x")).unwrap();
        // not a card: a bridge
        f.put("sys/class/net/br0/operstate", "up\n");
        std::fs::create_dir_all(f.at("sys/class/net/wlan0/device/x")).unwrap();
        std::fs::create_dir_all(f.at("sys/class/net/wlan0/wireless/x")).unwrap();
        f.put("sys/class/net/wlan0/operstate", "up\n");
        f.put("proc/net/wireless", "Inter-| sta-|\n face | tus |\n wlan0: 0000   54.  -56.  -256        0      0\n");
        let l = links();
        assert_eq!(l.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["enp1s0", "wlan0"]);
        assert_eq!(l[0], Link { name: "enp1s0".into(), wifi: false, up: true, mbps: Some(2500), signal: None, counts: Counts { bytes: [Some(1000), Some(2000)], packets: [Some(10), Some(20)], errors: [Some(1), Some(0)], drops: [Some(7), None], changes: Some(3) } }, "a missing file isn't 0");
        assert_eq!((l[1].wifi, l[1].signal, l[1].mbps, l[1].counts), (true, Some(-56.0), None, Counts::default()));
        assert_eq!((signal("wlan0: 0000 54. -56. -256", "wlan0"), signal("wlan0: 0000 0. 0. 0", "wlan0"), signal("wlan0: 00", "wlan0"), signal("", "wlan0")), ((Some(-56), Some(77)), (None, Some(0)), (None, None), (None, None)));
        assert_eq!((tcp_counts(), gateway(), dns()), (None, None, vec![]), "none of the files is there");
        f.put("proc/net/snmp", "Ip: A B\nIp: 1 2\nTcp: RtoMin EstabResets RetransSegs OutRsts\nTcp: 200 5 77 9\n");
        assert_eq!(tcp_counts(), Some(TcpCounts { resets: 5, resent: 77 }));
        assert_eq!((tcp_of("Tcp: EstabResets\n"), tcp_of("Tcp: EstabResets RetransSegs\nTcp: x 1\n")), (None, None));
        // two default routes: the cheaper one; a route without a router and one to a network aren't one
        f.put("proc/net/route", "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\nwlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\nenp1s0\t00000000\t010200C0\t0003\t0\t0\t100\t00000000\ntun0\t00000000\t00000000\t0001\t0\t0\t50\t00000000\nenp1s0\t000200C0\t010200C0\t0001\t0\t0\t1\t00FFFFFF\nshort\n");
        assert_eq!(gateway(), Some("192.0.2.1".parse().unwrap()));
        f.put("etc/resolv.conf", "# a comment\nnameserver 127.0.0.53\nsearch example\n");
        assert_eq!(dns(), ["127.0.0.53"]);
        f.put("run/systemd/resolve/resolv.conf", "nameserver 192.0.2.1\nnameserver 2001:db8::1%2\nnameserver junk\nnameserver\n");
        assert_eq!(dns(), ["192.0.2.1", "2001:db8::1%2"]);
        assert_eq!([band(518_000_000, 1), band(2412, 6), band(6135, 6), band(36, 0)].map(|b| b.unwrap_or_default()), ["5 GHz", "2.4 GHz", "6 GHz", ""]);
    }

    #[test]
    fn only_a_refusal_turns_pings_off() {
        assert_eq!([libc::EACCES, libc::EPERM, libc::EPROTONOSUPPORT].map(|e| no_socket(Some(e))), [Ping::Denied; 3]);
        assert_eq!([libc::EAFNOSUPPORT, libc::EMFILE, libc::ENFILE].map(|e| no_socket(Some(e))), [Ping::NoRoute; 3]);
    }

    /// This PC's own figures, by hand: `--ignored --nocapture this_pcs_network`. Prints no address and no name.
    #[test]
    #[ignore = "reads the network of the PC it runs on"]
    fn this_pcs_network() {
        crate::netmon::live_check();
    }

    #[test]
    #[ignore = "reads the network of the PC it runs on"]
    fn this_pcs_programs() {
        crate::netprocs::live_check();
    }
}
