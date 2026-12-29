//! Crashes and hardware errors in Windows' logs, for src/crashes.rs. Read with Windows' own wevtutil, which needs no
//! administrator for the System and Application logs. Minidumps do need one, and aren't opened.

use crate::crashes::{Found, Ran, Reader, run, windows_events};
use crate::health::Gap;
use std::time::Duration;
use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;

/// What is asked of each log: how many events at most, and which. Apart, so that a flood of one kind (a corrected PCIe
/// error every second) can't push out a blue screen.
const SYSTEM: &[(usize, &str)] = &[
    (200, "Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='EventLog'] and EventID=6008)"),
    (200, "Provider[@Name='Microsoft-Windows-WHEA-Logger'] and (Level=1 or Level=2)"),
    (500, "Provider[@Name='Microsoft-Windows-WHEA-Logger'] and Level=3"),
    (200, "(Provider[@Name='Display'] and EventID=4101) or (Provider[@Name='nvlddmkm'] and (Level=1 or Level=2))"),
    (300, "(Provider[@Name='disk'] and (EventID=7 or EventID=11 or EventID=51 or EventID=153 or EventID=154)) or (Provider[@Name='storahci' or @Name='stornvme' or @Name='iaStorAC' or @Name='iaStorVD' or @Name='iaStorA'] and (EventID=129 or EventID=11)) or (Provider[@Name='Ntfs' or @Name='Microsoft-Windows-Ntfs'] and EventID=55)"),
    (300, "Provider[@Name='Microsoft-Windows-Kernel-Processor-Power'] and EventID=37"),
];
const PROGRAMS: &[(usize, &str)] = &[(500, "(Provider[@Name='Application Error'] and EventID=1000) or (Provider[@Name='Application Hang'] and EventID=1002)"), (200, LIVE)];
/// Windows Error Reporting notes every kind of report under one number: only these are wanted.
const LIVE: &str = "Provider[@Name='Windows Error Reporting'] and EventID=1001";
const BYTES: u64 = 16 << 20;

pub const READERS: &[Reader] = &[("Windows' System log", |since| read("System", SYSTEM, since)), ("Windows' Application log", |since| read("Application", PROGRAMS, since))];

fn query(what: &str, age_s: u64) -> String {
    let which = if what == LIVE { " and *[EventData[Data='LiveKernelEvent']]" } else { "" };
    format!("*[System[({what}) and TimeCreated[timediff(@SystemTime) <= {}]]]{which}", age_s.saturating_mul(1000))
}

fn read(log: &str, asks: &[(usize, &str)], since: u64) -> Found {
    let age = crate::tune::unix_now().saturating_sub(since);
    let mut found = Found::default();
    for (cap, what) in asks {
        let mut ask = super::quiet(r"System32\wevtutil.exe");
        // (Unicode: a program's name can be in any script)
        ask.args(["qe", log, "/f:xml", "/rd:true", "/uni:true", &format!("/c:{cap}"), &format!("/q:{}", query(what, age))]);
        found.gap = match run(ask, Duration::from_secs(20), BYTES) {
            Ok((out, _, true)) => {
                let events = windows_events(&utf16(&out));
                found.full |= events.len() >= *cap;
                found.events.extend(events);
                continue;
            }
            Ok(_) if super::health::log_denied(log) => Gap::Restricted("Windows doesn't let this account read this log. Cinder doesn't ask for administrator rights.".into()),
            Ok(_) | Err(Ran::NotStarted) => Gap::Failed("Windows' event log couldn't be read. Press Refresh to try again.".into()),
            Err(Ran::Timeout) => Gap::Failed("Windows' event log didn't answer in 20 seconds. Press Refresh to try again.".into()),
        };
        break;
    }
    found
}

fn utf16(b: &[u8]) -> String {
    String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())
}

/// The drivers of the graphics cards, drives, network adapters and the chipset, for the test report: what Windows lists
/// them as and their version. Only hardware's (a VPN's adapter would name a program), and of the chipset only its maker's.
pub fn drivers() -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    for (what, class) in [("graphics", "{4d36e968-e325-11ce-bfc1-08002be10318}"), ("storage", "{4d36e97b-e325-11ce-bfc1-08002be10318}"), ("storage", "{4d36e96a-e325-11ce-bfc1-08002be10318}"), ("network", "{4d36e972-e325-11ce-bfc1-08002be10318}"), ("chipset", "{4d36e97d-e325-11ce-bfc1-08002be10318}")] {
        for i in 0..400 {
            let key = format!(r"SYSTEM\CurrentControlSet\Control\Class\{class}\{i:04}");
            let get = |v: &str| super::reg_str(HKEY_LOCAL_MACHINE, &key, v);
            let (Some(name), Some(version), Some(id)) = (get("DriverDesc"), get("DriverVersion"), get("MatchingDeviceId")) else { continue };
            let bus = id.to_lowercase();
            if (bus.starts_with("pci\\") || bus.starts_with("usb\\")) && !(what == "chipset" && get("ProviderName").is_none_or(|p| p == "Microsoft")) {
                out.insert(format!("{what}: {name}, version {version}"));
            }
        }
    }
    out.into_iter().take(60).collect()
}

/// This PC's own logs, read as Cinder reads them: what was found, in counts and codes (no program is named), and how
/// long each log took.
#[test]
#[ignore = "reads this PC's event logs"]
fn live_event_logs() {
    for (name, reader) in READERS {
        let start = std::time::Instant::now();
        let found = reader(crate::tune::unix_now() - 30 * 86400);
        let mut kinds = std::collections::BTreeMap::<String, u32>::new();
        for e in &found.events {
            assert!(e.at > 0 && !e.title.is_empty() && !e.why.is_empty() && !e.program.contains(['\\', '/']));
            *kinds.entry(format!("{:?} · {} · {:?} · {}", e.kind, e.part.name(), e.severity, e.code)).or_default() += 1;
        }
        println!("{name}: gap {:?}, full {}, {} events in {} ms: {kinds:#?}", found.gap, found.full, found.events.len(), start.elapsed().as_millis());
        assert_eq!(found.gap, Gap::None);
    }
    println!("drivers: {:#?}", drivers());
    // the filter for one kind of error report, asked for a kind this log may really hold: the form of it is right
    let some = query(LIVE, 30 * 86400).replace("LiveKernelEvent", "crashpad_log");
    let mut ask = super::quiet(r"System32\wevtutil.exe");
    ask.args(["qe", "Application", "/f:xml", "/uni:true", "/c:5", &format!("/q:{some}")]);
    let (out, err, ok) = run(ask, Duration::from_secs(20), BYTES).unwrap();
    println!("the EventData filter: ok {ok}, {} events, {err:?}", utf16(&out).matches("<Event ").count());
    assert!(ok);
    // a log that isn't there is a failure, never an empty list
    assert!(matches!(read("Cinder has no such log", SYSTEM, 0).gap, Gap::Failed(_)));
}
