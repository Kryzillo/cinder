//! Windows' side of the network monitor: adapters' counters, pings, and programs' traffic.

use crate::fps;
use crate::netmon::{Counts, Link, Ping, TcpCounts};
use crate::netprocs::{Known, Look, tcpip};
use std::collections::HashMap;
use std::ffi::c_void;
use std::net::IpAddr;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_HOST_UNREACHABLE, ERROR_NETWORK_UNREACHABLE, ERROR_SHUTDOWN_IN_PROGRESS, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::NetworkManagement::WiFi::*;
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, SOCKADDR_IN6};
use windows_sys::Win32::System::Diagnostics::Etw::EVENT_RECORD;
use windows_sys::core::GUID;

fn text(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())])
}

/// Every network card with its counters: one table from the driver interface. The cards are the ones the traffic total
/// counts (`net_cards`).
pub fn links() -> Vec<Link> {
    let mut table = null_mut();
    // SAFETY: Windows allocates the table, whose rows follow its count; it's read here and freed once
    let mut out: Vec<Link> = unsafe {
        if GetIfTable2(&mut table) != 0 || table.is_null() {
            return Vec::new();
        }
        let list = std::slice::from_raw_parts((&raw const (*table).Table).cast::<MIB_IF_ROW2>(), (*table).NumEntries as usize);
        let rows: Vec<_> = list.iter().map(|r| (r.InterfaceAndOperStatusFlags._bitfield, r.PhysicalAddressLength > 0, r.InterfaceLuid.Value, [0, 0])).collect();
        let cards = super::net_cards(&rows);
        let out = list.iter().filter(|r| cards.contains_key(&r.InterfaceLuid.Value)).map(|r| {
            let up = r.OperStatus == 1 && r.MediaConnectState == 1; // IfOperStatusUp, MediaConnectStateConnected
            Link {
                name: text(&r.Alias),
                wifi: r.Type == IF_TYPE_IEEE80211,
                up,
                mbps: speed(r.TransmitLinkSpeed).filter(|_| up),
                signal: None,
                counts: Counts {
                    bytes: [Some(r.InOctets), Some(r.OutOctets)],
                    packets: [Some(r.InUcastPkts.wrapping_add(r.InNUcastPkts)), Some(r.OutUcastPkts.wrapping_add(r.OutNUcastPkts))],
                    errors: [Some(r.InErrors), Some(r.OutErrors)],
                    drops: [Some(r.InDiscards), Some(r.OutDiscards)],
                    changes: None,
                },
            }
        }).collect();
        FreeMibTable(table.cast());
        out
    };
    // one Wi-Fi adapter that's connected: ask for its signal
    if out.iter().any(|l| l.wifi && l.up)
        && let Ok(found) = wifi()
    {
        // (the service names adapters by GUID; with several connected Wi-Fi adapters none is guessed)
        let mut up: Vec<&mut Link> = out.iter_mut().filter(|l| l.wifi && l.up).collect();
        if let ([l], [(_, w)]) = (&mut up[..], &found[..]) {
            l.signal = Some(w.quality as f32);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// A link speed in Mb/s from Windows' bits a second; none when it doesn't know (0 or all ones).
pub fn speed(bps: u64) -> Option<u32> {
    (bps != u64::MAX).then_some((bps / 1_000_000) as u32).filter(|m| *m > 0)
}

pub fn tcp_counts() -> Option<TcpCounts> {
    [AF_INET, AF_INET6].into_iter().try_fold(TcpCounts::default(), |sum, family| {
        let mut s = MIB_TCPSTATS_LH::default();
        // SAFETY: fills the struct
        (unsafe { GetTcpStatisticsEx(&mut s, family as u32) } == 0).then(|| TcpCounts { resets: sum.resets + s.dwEstabResets as u64, resent: sum.resent + s.dwRetransSegs as u64 })
    })
}

/// The router of the default route with the lowest metric.
/// shortcut: IPv4 only, as on Linux; ask for AF_INET6 too when someone's network has no IPv4 router
pub fn gateway() -> Option<IpAddr> {
    let mut table = null_mut();
    // SAFETY: Windows allocates the table, whose rows follow its count; it's read here and freed once. Every address in
    // it is an IPv4 one: that was asked for
    unsafe {
        if GetIpForwardTable2(AF_INET, &mut table) != 0 || table.is_null() {
            return None;
        }
        let rows = std::slice::from_raw_parts((&raw const (*table).Table).cast::<MIB_IPFORWARD_ROW2>(), (*table).NumEntries as usize);
        let router = rows.iter().filter(|r| r.DestinationPrefix.PrefixLength == 0).filter_map(|r| {
            let ip = std::net::Ipv4Addr::from(r.NextHop.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes());
            // the route's own metric counts on top of its adapter's
            let mut adapter = MIB_IPINTERFACE_ROW { Family: AF_INET, InterfaceLuid: r.InterfaceLuid, ..Default::default() };
            let known = GetIpInterfaceEntry(&mut adapter) == 0;
            (!ip.is_unspecified() && known && adapter.Connected).then(|| (r.Metric.saturating_add(adapter.Metric), ip))
        }).min();
        FreeMibTable(table.cast());
        router.map(|r| r.1.into())
    }
}

/// One ping through Windows' own ICMP calls, which need no rights. Timed here: Windows gives whole milliseconds.
pub fn ping(ip: IpAddr, timeout: Duration) -> Ping {
    let (data, ms) = ([0u8; 32], timeout.as_millis() as u32);
    // room for one reply (the IPv6 one, which is the larger), what was sent, and an ICMP error
    let mut reply = [0u64; 32];
    let (buf, size) = (reply.as_mut_ptr().cast::<c_void>(), size_of_val(&reply) as u32);
    // SAFETY: the handle is checked and closed; every buffer outlives its call, with its own length. The reply lies at the
    // start of the 8-byte aligned buffer
    unsafe {
        let icmp = if ip.is_ipv4() { IcmpCreateFile() } else { Icmp6CreateFile() };
        if icmp == INVALID_HANDLE_VALUE {
            return Ping::Denied;
        }
        let t0 = Instant::now();
        let n = match ip {
            IpAddr::V4(a) => IcmpSendEcho(icmp, u32::from_ne_bytes(a.octets()), data.as_ptr().cast(), data.len() as u16, null(), buf, size, ms),
            IpAddr::V6(a) => {
                let from = SOCKADDR_IN6 { sin6_family: AF_INET6, ..Default::default() };
                let mut to = from;
                to.sin6_addr.u.Byte = a.octets();
                Icmp6SendEcho2(icmp, null_mut(), None, null(), &from, &to, data.as_ptr().cast(), data.len() as u16, null(), buf, size, ms)
            }
        };
        let (took, err) = (t0.elapsed(), GetLastError());
        IcmpCloseHandle(icmp);
        let status = if n == 0 { err } else if ip.is_ipv4() { (*buf.cast::<ICMP_ECHO_REPLY>()).Status } else { (*buf.cast::<ICMPV6_ECHO_REPLY_LH>()).Status };
        match status {
            IP_SUCCESS if n > 0 => Ping::Reply(took.as_secs_f32() * 1000.0),
            ERROR_ACCESS_DENIED => Ping::Denied,
            ERROR_NETWORK_UNREACHABLE | ERROR_HOST_UNREACHABLE => Ping::NoRoute,
            _ => Ping::Lost,
        }
    }
}

// ---- Wi-Fi ----

/// What Windows' Wi-Fi service says about a connected adapter.
#[derive(Default)]
pub struct Wifi {
    pub ssid: String,
    pub band: Option<String>,
    /// Signal quality in %: Windows' own scale, which isn't dBm.
    pub quality: u8,
}

/// The band of a Wi-Fi channel. 6 GHz numbers its channels from 1 again, so with Wi-Fi 6 and newer (`six`) some
/// numbers are in two bands, and then both are named.
fn band(channel: u32, six: bool) -> Option<String> {
    let also = six && channel % 4 == 1 && channel <= 233;
    let name = match channel {
        1..=14 if also => "2.4 or 6 GHz",
        1..=14 => "2.4 GHz",
        32..=177 if also => "5 or 6 GHz",
        32..=177 => "5 GHz",
        15..=233 if also => "6 GHz",
        _ => return None,
    };
    Some(name.into())
}

/// The connected Wi-Fi adapters by their GUID. From wlanapi.dll, looked up when it's needed: Windows Server and some
/// slimmed-down installations have none, and Cinder has to start there too. Err: Windows' error code (5 while location
/// access is off, on Windows 11 24H2 and newer).
pub fn wifi() -> Result<Vec<(GUID, Wifi)>, u32> {
    type Open = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
    type Enum = unsafe extern "system" fn(HANDLE, *const c_void, *mut *mut WLAN_INTERFACE_INFO_LIST) -> u32;
    type Query = unsafe extern "system" fn(HANDLE, *const GUID, WLAN_INTF_OPCODE, *const c_void, *mut u32, *mut *mut c_void, *mut i32) -> u32;
    type Close = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
    type Free = unsafe extern "system" fn(*const c_void);
    let lib = crate::nvml::open_system_lib("wlanapi.dll").ok_or(0u32)?;
    // SAFETY: the types are Windows' own for these names, and nothing of the library is used after it's let go; what it
    // allocates is freed with its own function, and each answer's length is checked before it's read
    unsafe {
        let (Ok(open), Ok(list), Ok(query), Ok(close), Ok(free)) = (lib.get::<Open>(b"WlanOpenHandle\0"), lib.get::<Enum>(b"WlanEnumInterfaces\0"), lib.get::<Query>(b"WlanQueryInterface\0"), lib.get::<Close>(b"WlanCloseHandle\0"), lib.get::<Free>(b"WlanFreeMemory\0")) else { return Err(0) };
        let (mut version, mut h) = (0, null_mut());
        match open(2, null(), &mut version, &mut h) {
            0 => {}
            e => return Err(e),
        }
        let done = (|| {
            let mut found = null_mut();
            match list(h, null(), &mut found) {
                0 if !found.is_null() => {}
                e => return Err(e),
            }
            let all = std::slice::from_raw_parts((&raw const (*found).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>(), (*found).dwNumberOfItems as usize);
            let guids: Vec<GUID> = all.iter().filter(|i| i.isState == wlan_interface_state_connected).map(|i| i.InterfaceGuid).collect();
            free(found.cast());
            let mut out = Vec::new();
            for g in guids {
                let ask = |what: WLAN_INTF_OPCODE, least: usize| {
                    let (mut size, mut data) = (0, null_mut());
                    match query(h, &g, what, null(), &mut size, &mut data, null_mut()) {
                        0 if data.is_null() => Err(0),
                        0 if (size as usize) < least => {
                            free(data);
                            Err(0)
                        }
                        0 => Ok(data),
                        e => Err(e),
                    }
                };
                let data = ask(wlan_intf_opcode_current_connection, size_of::<WLAN_CONNECTION_ATTRIBUTES>())?;
                let a = (*data.cast::<WLAN_CONNECTION_ATTRIBUTES>()).wlanAssociationAttributes;
                free(data);
                let channel = ask(wlan_intf_opcode_channel_number, 4).ok().map(|d| {
                    let c = *d.cast::<u32>();
                    free(d);
                    c
                });
                let ssid = String::from_utf8_lossy(&a.dot11Ssid.ucSSID[..(a.dot11Ssid.uSSIDLength as usize).min(32)]).into_owned();
                out.push((g, Wifi { ssid, band: channel.and_then(|c| band(c, a.dot11PhyType >= dot11_phy_type_he)), quality: a.wlanSignalQuality.min(100) as u8 }));
            }
            Ok(out)
        })();
        close(h, null());
        done
    }
}

// ---- programs ----

static SEEN: Mutex<Option<tcpip::Seen>> = Mutex::new(None);

pub static TCPIP: fps::Source = fps::Source { name: "Cinder Net", events: &[(GUID::from_u128(0x2f07e2ee_15db_40f1_90ef_9d7ba282188a), &tcpip::IDS)], buffers: (128, 128), on_event, forget };

fn forget() {
    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Called by Windows on the trace's thread for every record.
unsafe extern "system" fn on_event(rec: *mut EVENT_RECORD) {
    // SAFETY: Windows passes a valid record for the length of the call, with its data's length
    let (id, data) = unsafe {
        let r = &*rec;
        if r.UserData.is_null() {
            return;
        }
        (r.EventHeader.EventDescriptor.Id, std::slice::from_raw_parts(r.UserData.cast::<u8>(), r.UserDataLength as usize))
    };
    if let Ok(mut seen) = SEEN.lock() {
        seen.get_or_insert_with(Default::default).take(id, data);
    }
}

/// Ends the listening a Cinder that was killed left behind, and this one's when it closes.
pub fn stop() {
    fps::stop_named(TCPIP.name);
}

/// Listens to the TCP/IP driver's records while it exists, where this account may; the connections come from Windows'
/// table either way.
#[derive(Default)]
pub struct Source {
    trace: Option<Result<fps::Trace, u32>>,
    sys: Option<sysinfo::System>,
}

impl Source {
    pub fn look(&mut self, _first: bool) -> Look {
        // ended from outside (another tool, or another Cinder that started): once more
        if self.trace.as_ref().is_some_and(|t| t.as_ref().is_ok_and(|t| t.ended())) {
            self.trace = None;
        }
        // refused before, and the permission was given since
        if self.trace.as_ref().is_some_and(|t| t.as_ref().is_err_and(|e| *e == fps::DENIED)) && fps::ALLOWED.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.trace = None;
        }
        // (not while Windows signs out: the trace would outlive Cinder)
        let ending = crate::hud::ENDING.load(std::sync::atomic::Ordering::Relaxed);
        let trace = self.trace.get_or_insert_with(|| if ending { Err(ERROR_SHUTDOWN_IN_PROGRESS) } else { fps::Trace::listen(&TCPIP) });
        let known = match trace {
            Ok(_) => Known::Bytes,
            Err(e) => Known::Counts(*e),
        };
        let moved = SEEN.lock().ok().and_then(|mut s| Some(std::mem::take(&mut s.as_mut()?.moved))).unwrap_or_default();
        let missed = trace.as_ref().is_ok_and(|t| t.lost());
        match connections() {
            Some(conns) => Look { moved, conns, known, missed, others: 0 },
            None if known == Known::Bytes => Look { moved, known, missed, ..Default::default() },
            None => Look { known: Known::Nothing, ..Default::default() },
        }
    }

    /// When each of these processes started, and its name; one that has ended is left out.
    pub fn names(&mut self, pids: impl Iterator<Item = u32>) -> HashMap<u32, (u64, String)> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
        let sys = self.sys.get_or_insert_with(sysinfo::System::new);
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
        // (0 is no program: connections whose own has closed)
        pids.filter(|p| *p != 0).filter_map(|pid| {
            let p = sys.process(sysinfo::Pid::from_u32(pid))?;
            Some((pid, (p.start_time(), p.name().to_string_lossy().trim_end_matches(".exe").to_string())))
        }).collect()
    }
}

/// Open TCP connections by process, the ones that stay on this PC left out. None when Windows doesn't answer.
fn connections() -> Option<HashMap<u32, u32>> {
    let mut out = HashMap::new();
    const OPEN: u32 = 5; // MIB_TCP_STATE_ESTAB
    let mut count = |ip: IpAddr, pid: u32| if !ip.to_canonical().is_loopback() { *out.entry(pid).or_default() += 1 };
    // SAFETY: each buffer holds what the table's own count says, which is checked against the buffer's length
    unsafe {
        let b = table(AF_INET as u32)?;
        for r in rows::<MIB_TCPROW_OWNER_PID>(&b).iter().filter(|r| r.dwState == OPEN) {
            count(IpAddr::from(r.dwRemoteAddr.to_ne_bytes()), r.dwOwningPid);
        }
        let b = table(AF_INET6 as u32)?;
        for r in rows::<MIB_TCP6ROW_OWNER_PID>(&b).iter().filter(|r| r.dwState == OPEN) {
            count(IpAddr::from(r.ucRemoteAddr), r.dwOwningPid);
        }
    }
    Some(out)
}

/// Windows' table of TCP connections with their processes: a count, then the rows.
fn table(family: u32) -> Option<Vec<u32>> {
    let mut size = 32 * 1024u32;
    // it can grow between two calls: a few tries
    for _ in 0..5 {
        let mut b = vec![0u32; size as usize / 4 + 256];
        size = b.len() as u32 * 4;
        // SAFETY: the buffer holds `size` bytes
        match unsafe { GetExtendedTcpTable(b.as_mut_ptr().cast(), &mut size, 0, family, TCP_TABLE_OWNER_PID_ALL, 0) } {
            0 => return Some(b),
            122 => {} // ERROR_INSUFFICIENT_BUFFER: `size` now says how much it needs
            _ => return None,
        }
    }
    None
}

/// SAFETY: `T` is a struct of `u32`s and bytes, as the two tables' rows are.
unsafe fn rows<T>(b: &[u32]) -> &[T] {
    let n = (b[0] as usize).min((b.len() - 1) * 4 / size_of::<T>());
    // SAFETY: as many rows as the buffer has room for, after the count; `T` needs no more than a u32's alignment
    unsafe { std::slice::from_raw_parts(b[1..].as_ptr().cast(), n) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wifi_channel_names_its_band_where_it_can() {
        assert_eq!([band(6, true), band(1, false), band(1, true), band(36, true), band(149, false), band(149, true), band(21, true), band(0, true), band(21, false)].map(|b| b.unwrap_or_default()), ["2.4 GHz", "2.4 GHz", "2.4 or 6 GHz", "5 GHz", "5 GHz", "5 or 6 GHz", "6 GHz", "", ""]);
        assert_eq!((speed(2_500_000_000), speed(0), speed(u64::MAX)), (Some(2500), None, None));
    }

    /// This PC's own figures, by hand: `--ignored --nocapture this_pcs_network`. Prints no address and no name.
    #[test]
    #[ignore = "reads the network of the PC it runs on"]
    fn this_pcs_network() {
        println!("Wi-Fi: {:?}", wifi().map(|w| w.iter().map(|w| (w.1.quality, w.1.band.clone())).collect::<Vec<_>>()));
        let listed: Vec<String> = crate::sys::net_adapters().into_iter().map(|a| a.name).collect();
        assert!(links().iter().all(|l| listed.contains(&l.name)), "a card without a connection is missing from the list");
        crate::netmon::live_check();
    }

    #[test]
    #[ignore = "reads the network of the PC it runs on"]
    fn this_pcs_programs() {
        crate::netprocs::live_check();
    }
}
