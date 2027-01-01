//! Crashes and hardware errors in Linux's logs, for src/crashes.rs: the kernel's lines and systemd-coredump's notes in the
//! journal, the boots that ended without a shutdown, and the kernel's own crash dumps (pstore). Read with journalctl, which
//! shows an account what it may see. Only named fields are asked for: never a command line, an environment or a folder.

use crate::crashes::{Found, Ran, Reader, coredump, field, journal_ms, kernel_line, kernel_lines, run, unclean};
use crate::health::Gap;
use serde_json::Value;
use std::process::Command;
use std::time::Duration;

pub const READERS: &[Reader] = &[("Kernel messages", |since| kernel(since, &journal)), ("Restarts", earlier_boots), ("Program crashes", |since| dumps(since, &journal)), ("Kernel crash dumps", |_| pstore(super::root()))];

/// Lines read of one log at a time, and bytes.
const LINES: usize = 5000;
const BYTES: u64 = 16 << 20;
/// Intel's graphics drivers log a hang and a reset as a notice or less, so those are searched for.
const INTEL: &str = "--grep=GPU HANG|Resetting [a-z0-9]+ for |Timedout job|Engine reset";
/// systemd's names for "Shutting down" and "Journal stopped", and for a program's crash.
const ENDS: [&str; 2] = ["98268866d1d54a499c4e98921d93bc40", "d93fb3c9c24d451a97cea615ce59c00b"];
const COREDUMP: &str = "fc2e22bc6ee647b6b90729ab34a250b1";

/// What journalctl printed for these arguments, and what it said about it.
type Said = Result<(Vec<u8>, String, bool), Gap>;

fn journal(args: &[&str]) -> Said {
    if std::env::var_os("CINDER_FAKE_ROOT").is_some() {
        return Err(Gap::Unsupported("This is a simulated PC, so its system log isn't read.".into()));
    }
    let mut cmd = Command::new("journalctl");
    cmd.env("LC_ALL", "C").arg("--no-pager").args(args);
    run(cmd, Duration::from_secs(30), BYTES).map_err(|e| match e {
        Ran::NotStarted => Gap::Unsupported("Cinder reads the system log with systemd's journalctl, which isn't on this system.".into()),
        Ran::Timeout => Gap::Failed("The system log didn't answer in 30 seconds. Press Refresh to try again.".into()),
    })
}

fn entries(out: &[u8]) -> Vec<Value> {
    // (the last line of an answer that was cut off doesn't parse, and is left out)
    out.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice::<Value>(l).ok()).filter(Value::is_object).collect()
}

/// Why this account sees none of the system's messages; None when it does.
fn closed(call: &dyn Fn(&[&str]) -> Said) -> Option<Gap> {
    let (out, said, _) = match call(&["_TRANSPORT=kernel", "-n", "1", "-o", "json", "--output-fields=PRIORITY"]) {
        Ok(got) => got,
        Err(gap) => return Some(gap),
    };
    if !entries(&out).is_empty() {
        None
    } else if said.contains("insufficient permissions") || said.contains("not seeing messages") || said.contains("Permission denied") {
        Some(Gap::Restricted("Your account may not read the system log. An administrator can allow it by adding the account to the systemd-journal group; Cinder doesn't ask for those rights.".into()))
    } else {
        // a running kernel always says something: silence is a log that isn't kept, not a PC without errors
        Some(Gap::Unsupported("The system log holds no kernel messages, so errors can't be told from none.".into()))
    }
}

/// Asks for `what` since then: the entries, and whether there may have been more.
fn ask(what: &[&str], fields: &str, since: u64, call: &dyn Fn(&[&str]) -> Said) -> Result<(Vec<Value>, bool), Gap> {
    let (since, lines, fields) = (format!("--since=@{since}"), LINES.to_string(), format!("--output-fields={fields}"));
    let args: Vec<&str> = what.iter().copied().chain([since.as_str(), "-n", &lines, "-o", "json", &fields]).collect();
    let (out, _, ok) = call(&args)?;
    let got = entries(&out);
    // (it also ends with an error when nothing matched, on some versions: only one without any answer to `closed` is)
    if !ok && !out.is_empty() && got.is_empty() {
        return Err(Gap::Failed("The system log answered with something Cinder couldn't read. Press Refresh to try again.".into()));
    }
    let full = got.len() >= LINES || out.len() as u64 >= BYTES;
    Ok((got, full))
}

fn gave(got: Result<(Vec<Value>, bool), Gap>, one: impl Fn(&Value) -> Option<crate::crashes::Event>) -> Found {
    match got {
        Ok((entries, full)) => Found { events: entries.iter().filter_map(one).collect(), full, gap: Gap::None },
        Err(gap) => Found { gap, ..Default::default() },
    }
}

fn kernel(since: u64, call: &dyn Fn(&[&str]) -> Said) -> Found {
    if let Some(gap) = closed(call) {
        return Found { gap, ..Default::default() };
    }
    // (not -k: that is this boot's messages only)
    let read = |what: &[&str], call: &dyn Fn(&[&str]) -> Said| match ask(what, "MESSAGE", since, call) {
        Ok((entries, full)) => Found { events: kernel_lines(entries.iter().filter_map(|v| Some((journal_ms(v, "__REALTIME_TIMESTAMP")?, field(v, "MESSAGE"))))), full, gap: Gap::None },
        Err(gap) => Found { gap, ..Default::default() },
    };
    let mut found = read(&["_TRANSPORT=kernel", "-p", "4"], call);
    if found.gap == Gap::None {
        // (finding nothing is an error too, but with -q a silent one; a journalctl that can't search says so. A journal file
        // broken by a crash is named every time, whatever is asked)
        let search = |args: &[&str]| match call(args)? {
            (out, said, false) if out.is_empty() && said.lines().any(|l| !l.trim().is_empty() && !l.ends_with("ignoring file.")) => Err(Gap::Failed("The system log couldn't be searched for hangs of Intel graphics, so those would be missing here. The other kernel messages were read.".into())),
            got => Ok(got),
        };
        let intel = read(&["_TRANSPORT=kernel", "-q", "-p", "5..6", INTEL], &search);
        found.events.extend(intel.events);
        (found.full, found.gap) = (found.full || intel.full, intel.gap);
    }
    found
}

fn dumps(since: u64, call: &dyn Fn(&[&str]) -> Said) -> Found {
    let found = gave(ask(&[&format!("MESSAGE_ID={COREDUMP}")], "COREDUMP_COMM,COREDUMP_EXE,COREDUMP_SIGNAL_NAME,COREDUMP_TIMESTAMP", since, call), coredump);
    // an account that may not read the system's log still sees its own programs' crashes
    match closed(call).filter(|_| found.gap == Gap::None) {
        Some(Gap::Restricted(_)) => Found { gap: Gap::Restricted("Your account may only see the crashes of its own programs, not the system's.".into()), ..found },
        Some(gap) => Found { gap, ..found },
        None if found.events.is_empty() && !std::path::Path::new("/usr/lib/systemd/systemd-coredump").exists() && !std::path::Path::new("/lib/systemd/systemd-coredump").exists() => Found { gap: Gap::Unsupported("Program crashes aren't recorded here: systemd's crash recorder (systemd-coredump) isn't installed.".into()), ..found },
        None => found,
    }
}

fn boot_id() -> String {
    super::rd("/proc/sys/kernel/random/boot_id").unwrap_or_default().trim().replace('-', "")
}

/// The boots the journal knows, as (id, last entry in ms), oldest first. Its list is JSON from systemd 253 or so on; an
/// older one's is a table whose dates aren't worth parsing: each boot's last entry is asked for.
fn boot_list(out: &[u8], call: &dyn Fn(&[&str]) -> Said) -> Vec<(String, u64)> {
    const NEWEST: usize = 20;
    if let Ok(list) = serde_json::from_slice::<Vec<Value>>(out) {
        return list.iter().filter_map(|b| Some((field(b, "boot_id"), journal_ms(b, "last_entry")?))).filter(|b| !b.0.is_empty()).collect();
    }
    let text = String::from_utf8_lossy(out);
    let ids: Vec<&str> = text.lines().filter_map(|l| l.split_whitespace().nth(1)).filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).collect();
    ids[ids.len().saturating_sub(NEWEST)..].iter().filter_map(|id| {
        let last = call(&[&format!("_BOOT_ID={id}"), "-n", "1", "-o", "json", "--output-fields=PRIORITY"]).ok()?.0;
        Some((id.to_string(), journal_ms(entries(&last).last()?, "__REALTIME_TIMESTAMP")?))
    }).collect()
}

/// How the boots before this one ended doesn't change while Cinder runs: asked once, and again only after a failure.
/// SteamOS keeps few boots: when none of them ended cleanly, an answer within the last 30 days (`since` is later than a
/// first scan's) still says that this PC's log has notes of shutting down.
fn earlier_boots(since: u64) -> Found {
    static KNOWN: std::sync::Mutex<Option<Found>> = std::sync::Mutex::new(None);
    let mut known = KNOWN.lock().unwrap();
    if let Some(found) = &*known {
        return found.clone();
    }
    let found = boots(&journal, &boot_id(), since > crate::tune::unix_now().saturating_sub(crate::crashes::FIRST_S) + 60);
    if !matches!(found.gap, Gap::Failed(_)) {
        *known = Some(found.clone());
    }
    found
}

fn boots(call: &dyn Fn(&[&str]) -> Said, this: &str, noted: bool) -> Found {
    if let Some(gap) = closed(call) {
        return Found { gap, ..Default::default() };
    }
    let missing = |why: &str| Found { gap: Gap::Unsupported(why.into()), ..Default::default() };
    let list = match call(&["--list-boots", "-o", "json"]) {
        Ok((out, ..)) => boot_list(&out, call),
        Err(gap) => return Found { gap, ..Default::default() },
    };
    let since = crate::tune::unix_now().saturating_sub(30 * 86400) * 1000;
    let list: Vec<_> = list.into_iter().filter(|b| b.1 >= since).collect();
    if list.len() < 2 || list.last().is_none_or(|b| b.0 != this) {
        return missing("The system log only goes back to this start, so how earlier ones ended isn't known.");
    }
    let ids = ENDS.map(|id| format!("MESSAGE_ID={id}"));
    // (from a time before every boot in the list: a boot's end is in the boot)
    let ended = match ask(&[&ids[0], &ids[1]], "MESSAGE_ID", since / 1000, call) {
        Ok((ends, _)) => ends.iter().map(|v| field(v, "_BOOT_ID")).collect::<Vec<_>>(),
        Err(gap) => return Found { gap, ..Default::default() },
    };
    unclean(&list, &ended, noted).map_or_else(|| missing("This system's log has no notes of shutting down, so a clean end can't be told from a crash."), |events| Found { events, ..Default::default() })
}

/// The dumps the kernel saved while it crashed, where this account may see them (on most systems only an administrator).
fn pstore(root: &std::path::Path) -> Found {
    let mut found = Found::default();
    for dir in ["sys/fs/pstore", "var/lib/systemd/pstore"] {
        let list = |dir: &std::path::Path| std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).take(200).collect::<Vec<_>>());
        let files = match list(&root.join(dir)) {
            Ok(files) => files,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                found.gap = Gap::Restricted("Only an administrator may see the dumps the kernel saves when it crashes. Cinder doesn't ask for those rights.".into());
                continue;
            }
            Err(_) => continue,
        };
        // systemd files each crash in a folder of its own
        for file in files.into_iter().flat_map(|f| if f.is_dir() { list(&f).unwrap_or_default() } else { vec![f] }).filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("dmesg"))) {
            use std::io::Read;
            let Some(at) = file.metadata().ok().and_then(|m| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()) else { continue };
            let mut text = Vec::new();
            if std::fs::File::open(&file).and_then(|f| f.take(256 << 10).read_to_end(&mut text)).is_err() {
                found.gap = Gap::Restricted("Only an administrator may read the dumps the kernel saved when it crashed. Cinder doesn't ask for those rights.".into());
                continue;
            }
            // "<0>[  123.456789] Kernel panic - not syncing: …"
            let line = |l: &str| kernel_line(at.as_millis() as u64, l.split_once("] ").map_or(l, |(_, r)| r));
            let text = String::from_utf8_lossy(&text);
            found.events.extend(text.lines().filter_map(line).find(|e| e.kind == crate::crashes::Kind::Panic));
        }
    }
    found
}

/// The drivers of the graphics cards, drives and network adapters, for the test report: names and versions, no address.
pub fn drivers() -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    for (what, class) in [("graphics", "drm"), ("storage", "nvme"), ("storage", "scsi_host"), ("network", "net")] {
        for dev in std::fs::read_dir(super::root().join("sys/class").join(class)).into_iter().flatten().flatten() {
            let up = if class == "scsi_host" { "device/../driver" } else { "device/driver" };
            let Some(name) = std::fs::canonicalize(dev.path().join(up)).ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())) else { continue };
            let version = super::rd(super::root().join("sys/module").join(&name).join("version")).map(|v| format!("version {}", v.trim()));
            out.insert(format!("{what}: {name}, {}", version.unwrap_or_else(|| "part of the kernel".into())));
        }
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crashes::{Kind, Part};
    use std::cell::RefCell;

    const HINT: &str = "Hint: You are currently not seeing messages from other users and the system.\n      Users in groups 'adm', 'systemd-journal' can see all messages.\n";

    fn said(out: &str) -> Said {
        Ok((out.as_bytes().to_vec(), String::new(), true))
    }

    #[test]
    fn a_log_this_account_may_not_read_is_never_a_log_without_errors() {
        // (made-up answers of journalctl)
        let refused = |_: &[&str]| -> Said { Ok((Vec::new(), HINT.into(), true)) };
        for found in [kernel(0, &refused), boots(&refused, "x", false), dumps(0, &refused)] {
            assert!(matches!(found.gap, Gap::Restricted(_)) && found.events.is_empty(), "{:?}", found.gap);
        }
        assert!(matches!(kernel(0, &|_| Ok((Vec::new(), "No journal files were opened due to insufficient permissions.".into(), false))).gap, Gap::Restricted(_)));
        // a journal without a single kernel line, one without journalctl, one that doesn't answer
        assert!(matches!(kernel(0, &|_| said("")).gap, Gap::Unsupported(_)));
        assert!(matches!(kernel(0, &|_| Err(Gap::Failed("late".into()))).gap, Gap::Failed(_)));
        // its own programs' crashes are still there
        let own = |a: &[&str]| -> Said { if a[0].contains(COREDUMP) { said(r#"{"COREDUMP_COMM":"example","COREDUMP_EXE":"/home/someone/secret/example","COREDUMP_SIGNAL_NAME":"SIGSEGV","COREDUMP_TIMESTAMP":"1800000000000000"}"#) } else { refused(a) } };
        let found = dumps(0, &own);
        assert!(matches!(found.gap, Gap::Restricted(_)) && found.events.len() == 1);
        assert!((found.events[0].program.as_str(), found.events[0].at) == ("example", 1_800_000_000_000) && !format!("{:?}", found.events).contains("someone"));
    }

    #[test]
    fn only_what_is_needed_is_asked_for() {
        let asked = RefCell::new(Vec::new());
        let call = |a: &[&str]| -> Said {
            asked.borrow_mut().push(a.join(" "));
            said("{\"MESSAGE\":\"nvme nvme0: I/O tag 1 (1001) opcode 0x2 QID 3 timeout, reset controller\",\"__REALTIME_TIMESTAMP\":\"1800000000123456\"}\nnot json\n{\"MESSAGE\":null}\n[1]\n{\"MESSA")
        };
        let found = kernel(1_799_999_000, &call);
        // (the same made-up answer to both of its questions)
        assert_eq!((found.gap, found.full, found.events.len()), (Gap::None, false, 2));
        assert_eq!((found.events[0].part, found.events[0].at), (Part::Storage, 1_800_000_000_123));
        dumps(1_799_999_000, &call);
        let asked = asked.borrow();
        assert!(asked.iter().all(|a| a.contains("--output-fields=") && a.contains(" -n ")), "{asked:?}");
        assert!(asked.iter().any(|a| a.contains("--since=@1799999000") && a.contains("-p 4")));
        for private in ["CMDLINE", "ENVIRON", "CWD", "HOSTNAME", "_UID", "OWNER"] {
            assert!(!asked.iter().any(|a| a.contains(private)), "{private}");
        }
    }

    #[test]
    fn intels_hangs_are_asked_for_apart() {
        // (made up, in the forms of i915's and xe's source)
        let line = |m: &str| format!(r#"{{"MESSAGE":"{m}","__REALTIME_TIMESTAMP":"1800000000000000"}}"#);
        let with = |answer: Said| move |a: &[&str]| -> Said {
            match a.iter().any(|a| a.starts_with("--grep=")) {
                true if a.contains(&"5..6") && a.contains(&"-n") => answer.clone(),
                true => panic!("{a:?}"),
                false => said(&line("nvme nvme0: I/O tag 1 (1001) QID 3 timeout, reset controller")),
            }
        };
        let found = kernel(0, &with(said(&line("i915 0000:00:02.0: [drm] GT0: Resetting chip for stopped heartbeat on rcs0"))));
        assert_eq!((found.gap, found.events.iter().map(|e| e.part).collect::<Vec<_>>()), (Gap::None, vec![Part::Storage, Part::Gpu]));
        // nothing found, and as many as are read at once
        assert_eq!(kernel(0, &with(Ok((Vec::new(), String::new(), false)))).gap, Gap::None);
        let broken = "Journal file /var/log/journal/x/system.journal is truncated, ignoring file.\n";
        assert_eq!(kernel(0, &with(Ok((Vec::new(), broken.into(), false)))).gap, Gap::None);
        assert!(matches!(kernel(0, &with(Ok((Vec::new(), format!("{broken}Compiled without pattern matching support"), false)))).gap, Gap::Failed(_)));
        assert!(kernel(0, &with(said(&vec![line("x"); LINES].join("\n")))).full);
        // a journalctl that can't search: what was read is kept, and it isn't passed off as everything
        let found = kernel(0, &with(Ok((Vec::new(), "Compiled without pattern matching support".into(), false))));
        assert!(matches!(found.gap, Gap::Failed(_)) && found.events.len() == 1, "{:?}", found.gap);
    }

    #[test]
    fn a_boot_without_a_shutdown_is_found_in_new_and_old_lists() {
        let now = crate::tune::unix_now();
        let id = |c: char| c.to_string().repeat(32);
        let at = |ago: u64| (now - ago) * 1_000_000;
        let json = format!(r#"[{{"index":-2,"boot_id":"{}","first_entry":1,"last_entry":{}}},{{"index":-1,"boot_id":"{}","first_entry":1,"last_entry":{}}},{{"index":0,"boot_id":"{}","first_entry":1,"last_entry":{}}}]"#, id('a'), at(9000), id('b'), at(5000), id('c'), at(1));
        let table = format!("-2 {} Mon 2026-12-28 10:00:00 UTC—Mon 2026-12-28 11:00:00 UTC\n-1 {} Mon\n 0 {} Tue\n", id('a'), id('b'), id('c'));
        for list in [&json, &table] {
            let call = |ended: bool| {
                let list = list.clone();
                move |a: &[&str]| -> Said {
                    match a[0] {
                        "--list-boots" => said(&list),
                        a if a.starts_with("_BOOT_ID=") => said(&format!(r#"{{"__REALTIME_TIMESTAMP":"{}"}}"#, if a.contains("bbb") { at(5000) } else { at(9000) })),
                        a if a.starts_with("MESSAGE_ID=") => said(&if ended { format!(r#"{{"MESSAGE_ID":"x","_BOOT_ID":"{}"}}"#, id('a')) } else { String::new() }),
                        _ => said("{}"),
                    }
                }
            };
            let found = boots(&call(true), &id('c'), false);
            assert_eq!((found.gap, found.events.len()), (Gap::None, 1), "{list}");
            assert_eq!((found.events[0].kind, found.events[0].down), (Kind::Shutdown, Some((now - 5000) * 1000)));
            // a system that never notes a shutdown can't be asked this
            assert!(matches!(boots(&call(false), &id('c'), false).gap, Gap::Unsupported(why) if why.contains("no notes of shutting down")));
            // unless it has answered before: then both earlier starts ended without one
            assert_eq!(boots(&call(false), &id('c'), true).events.len(), 2);
        }
        // only this start in the log (as on the SteamOS PC this was written with), and junk
        for list in [r#"[{"index":0,"boot_id":"c","first_entry":1,"last_entry":1800000000000000}]"#, "", "\u{0}\u{1}", "{}"] {
            assert!(matches!(boots(&|a| if a[0] == "--list-boots" { said(list) } else { said("{}") }, "c", true).gap, Gap::Unsupported(_)), "{list:?}");
        }
    }

    #[test]
    fn the_kernels_own_dumps() {
        let d = std::env::temp_dir().join(format!("cinder-pstore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert!(pstore(&d).events.is_empty(), "a PC without pstore");
        let one = d.join("var/lib/systemd/pstore/1800000000");
        std::fs::create_dir_all(&one).unwrap();
        std::fs::write(one.join("dmesg.txt"), "<4>[    1.0] hello\n<0>[  123.456789] Kernel panic - not syncing: Fatal exception\n<0>[  124.0] Kernel panic - not syncing: again\n").unwrap();
        std::fs::write(one.join("dmesg-efi-2"), [0xffu8; 300]).unwrap();
        std::fs::write(one.join("console-ramoops"), "Kernel panic - not syncing: not a dmesg").unwrap();
        let found = pstore(&d);
        assert_eq!((found.events.len(), found.events[0].kind, found.gap), (1, Kind::Panic, Gap::None));
        let _ = std::fs::remove_dir_all(&d);
    }
}
