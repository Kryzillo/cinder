//! Everything the logs say here is made up in the systems' own forms: the names of the fields are those Windows 11 gives
//! for these events (Get-WinEvent -ListProvider) and the ones real events had on a laptop, the kernel's lines are written
//! as its source prints them.

use super::*;

const T: u64 = 1_800_000_000_000; // 2027-01-15T08:00:00Z

/// One event as wevtutil prints it.
fn xml(provider: &str, id: u32, at: &str, data: &[(&str, &str)]) -> String {
    let data: String = data.iter().map(|(n, v)| if n.is_empty() { format!("<Data>{v}</Data>") } else { format!("<Data Name='{n}'>{v}</Data>") }).collect();
    format!("<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='{provider}' Guid='{{0f67e49f-fe51-4e9f-b490-6f2948cc6027}}'/><EventID Qualifiers='0'>{id}</EventID><Level>2</Level><TimeCreated SystemTime='{at}'/><EventRecordID>783</EventRecordID><Computer>SOMEONES-PC</Computer><Security UserID='S-1-5-21-1-2-3-1001'/></System><EventData>{data}</EventData></Event>\r\n")
}

fn one(xml: &str) -> Event {
    let mut all = windows_events(xml);
    assert_eq!(all.len(), 1, "{xml}");
    all.remove(0)
}

fn fact<'a>(e: &'a Event, name: &str) -> &'a str {
    e.facts.iter().find(|f| f.0 == name).map_or("", |f| &f.1)
}

const AT: &str = "2027-01-15T08:00:00.1234567Z";

#[test]
fn blue_screens_and_restarts() {
    let e = one(&xml("Microsoft-Windows-WER-SystemErrorReporting", 1001, AT, &[("param1", "0x00000116 (0xffffc00f1a2b3010, 0xfffff8021234, 0xffffffffc0000001, 0x3)"), ("param2", r"C:\Users\Someone\MEMORY.DMP"), ("param3", "1e46cf9d-d0b4-4b3e-93c2-b7aaab8622b4")]));
    assert_eq!((e.at, e.kind, e.part, e.severity, e.confidence, e.code.as_str(), fact(&e, "Stop code")), (T + 123, Kind::Bugcheck, Part::Gpu, Severity::Critical, Confidence::High, "0x116", "VIDEO_TDR_FAILURE"));
    assert!(!format!("{e:?}").contains("Someone") && !format!("{e:?}").contains("1e46cf9d"), "neither the dump's path nor the report's id is kept");
    // a stop code nobody knows is said to be that, with its number
    let e = one(&xml("Microsoft-Windows-WER-SystemErrorReporting", 1001, AT, &[("", "0x00000abc (0x1)")]));
    assert!((e.part, e.confidence, e.code.as_str()) == (Part::Unknown, Confidence::Low, "0xABC") && e.text.contains("doesn't know this stop code"));
    // the form a small dump gives a code it does know, shown as Windows wrote it
    let e = one(&xml("Microsoft-Windows-WER-SystemErrorReporting", 1001, AT, &[("param1", "0x1000007e (0xffffffffc0000005, 0x1)")]));
    assert_eq!((e.part, e.code.as_str(), fact(&e, "Stop code")), (Part::Driver, "0x1000007E", "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED"));
    // Kernel-Power 41 gives the code in decimal; 0 is a restart nothing explains, and never a part's fault
    let power = |code: &str, held: &str| one(&xml("Microsoft-Windows-Kernel-Power", 41, AT, &[("BugcheckCode", code), ("BugcheckParameter1", "0x0"), ("SleepInProgress", "0"), ("PowerButtonTimestamp", "0"), ("LongPowerButtonPressDetected", held)]));
    assert_eq!((power("292", "false").code.as_str(), power("292", "false").hardware()), ("0x124", true));
    let e = power("0", "true");
    assert_eq!((e.kind, e.part, e.severity, e.confidence, fact(&e, "Power button")), (Kind::Shutdown, Part::Unknown, Severity::Medium, Confidence::Low, "It was pressed before the PC went down"));
    // 6008's binary holds when it went down: local time, then UTC (a quarter past three in the night before)
    let went = "EB0701000500 0F00 0400 0F00 0000 0000 EB0701000500 0F00 0300 0F00 0000 0000".replace(' ', "");
    let old = xml("EventLog", 6008, AT, &[("", "4:15:00"), ("", "1/15/2027"), ("", ""), ("", "")]).replace("</EventData>", &format!("<Binary>{went}</Binary></EventData>"));
    assert_eq!(one(&old).down, utc_ms("2027-01-15T03:15:00Z"));
    for junk in ["", "EB07", "zz", &"FF".repeat(32), &"00".repeat(32)] {
        assert_eq!(went_down(junk, T), None, "{junk}");
    }
    assert_eq!(went_down(&went, T - 86_400_000), None, "a time after the start that logged it");
    // every stop code is there once, in words
    for (i, s) in STOPS.iter().enumerate() {
        assert!(STOPS[..i].iter().all(|o| o.0 < s.0) && s.2.ends_with('.') && !s.1.is_empty(), "{:x}", s.0);
    }
}

#[test]
fn hardware_errors_windows_reports() {
    let whea = |id: u32, data: &[(&str, &str)]| one(&xml("Microsoft-Windows-WHEA-Logger", id, AT, data));
    let e = whea(17, &[("ErrorSource", "4"), ("FRUText", "S/N 1234"), ("Bus", "0x1"), ("Device", "0x0"), ("Function", "0x0"), ("VendorID", "0x10de"), ("DeviceID", "0x2684"), ("DeviceSerialNumber", "0x48b02d"), ("CorrectableErrorStatus", "0x1"), ("UncorrectableErrorStatus", "0x0"), ("RawData", "435045")]);
    assert_eq!((e.part, e.severity, e.confidence, e.code.as_str(), fact(&e, "PCIe address"), fact(&e, "Device"), fact(&e, "Corrected errors"), fact(&e, "Uncorrected errors")), (Part::Pcie, Severity::Low, Confidence::High, "WHEA 17", "01:00.0", "10DE:2684 NVIDIA", "0x1", ""));
    assert!(!format!("{e:?}").contains("48b02d") && !format!("{e:?}").contains("435045") && !format!("{e:?}").contains("1234"), "no serial number, raw record or FRU text: {e:?}");
    let e = whea(18, &[("ErrorSource", "3"), ("ApicId", "6"), ("MCABank", "0"), ("MciStat", "0xbea0000000000108"), ("ErrorType", "9")]);
    assert_eq!((e.part, e.severity, e.confidence, fact(&e, "Processor (APIC ID)"), fact(&e, "Bank")), (Part::Cpu, Severity::Critical, Confidence::Medium, "6", "0"));
    for (id, part, severity) in [(19, Part::Cpu, Severity::Medium), (46, Part::Ram, Severity::Critical), (47, Part::Ram, Severity::Medium), (49, Part::Ram, Severity::Medium), (16, Part::Pcie, Severity::Critical), (1, Part::Unknown, Severity::Critical)] {
        assert_eq!((whea(id, &[]).part, whea(id, &[]).severity), (part, severity), "{id}");
    }
    assert!(windows_events(&xml("Microsoft-Windows-WHEA-Logger", 3, AT, &[])).is_empty(), "a note that isn't an error");
}

#[test]
fn graphics_drives_programs_and_the_rest() {
    let e = one(&xml("Display", 4101, AT, &[("", "nvlddmkm"), ("", "")]));
    assert_eq!((e.part, e.severity, e.module.as_str()), (Part::Gpu, Severity::Medium, "nvlddmkm"));
    let live = |code: &str, name: &str| xml("Windows Error Reporting", 1001, AT, &[("Bucket", ""), ("BucketType", "0"), ("EventName", name), ("Response", "Not available"), ("CabId", "0"), ("P1", code), ("AttachedFiles", r"\\?\C:\Users\Someone\x.dmp")]);
    for (code, kind, part) in [("141", Kind::Gpu, Part::Gpu), ("117", Kind::Gpu, Part::Gpu), ("fff", Kind::Kernel, Part::Unknown)] {
        let e = one(&live(code, "LiveKernelEvent"));
        assert!((e.kind, e.part) == (kind, part) && !format!("{e:?}").contains("Someone"), "{e:?}");
    }
    // a reset only where the code is one
    for (code, reset) in [("141", true), ("117", true), ("193", false), ("1a8", false), ("1b0", false), ("fff", false)] {
        assert_eq!(one(&live(code, "LiveKernelEvent")).title.contains("reset"), reset, "{code}");
    }
    assert!(windows_events(&live("MicrosoftEdgeUpdate.exe", "crashpad_log")).is_empty());
    // positional, as Windows 10 logs it, and named
    let old = one(&xml("Windows Error Reporting", 1001, AT, &[("", ""), ("", "0"), ("", "LiveKernelEvent"), ("", "Not available"), ("", "0"), ("", "141")]));
    assert_eq!(old.code, "LiveKernelEvent 141");
    let e = one(&xml("disk", 7, AT, &[("", r"\Device\Harddisk1\DR1")]));
    assert_eq!((e.part, e.severity, fact(&e, "Drive")), (Part::Storage, Severity::Critical, "Disk 1, as Windows' Disk Management numbers them"));
    let e = one(&xml("stornvme", 129, AT, &[("", r"\Device\RaidPort1")]));
    assert_eq!((e.part, e.title.as_str(), e.facts.len(), fact(&e, "Controller")), (Part::Storage, "A drive stopped answering and was reset", 1, "RaidPort1, Windows' name for it"));
    assert!(windows_events(&xml("Microsoft-Windows-Ntfs", 98, AT, &[("DriveName", r"\\?\Volume{dc780e20-9d57-4cd5-879b-6e20e64cf8a4}")])).is_empty());
    let e = one(&xml("Microsoft-Windows-Kernel-Processor-Power", 37, AT, &[("Group", "0"), ("Number", "23"), ("CapDurationInSeconds", "71")]));
    assert_eq!((e.kind, e.severity, fact(&e, "Held back for")), (Kind::Limit, Severity::Low, "71 seconds since Windows' last note"));
    // a program that crashed is its own affair: low, and no part's fault
    let app = |name: &str, module: &str, code: &str| one(&xml("Application Error", 1000, AT, &[("AppName", name), ("AppVersion", "1"), ("AppTimeStamp", "3"), ("ModuleName", module), ("ExceptionCode", code), ("AppPath", r"C:\Users\Someone\Games\x.exe")]));
    let e = app("Exämple &amp; Söhne.exe", "KERNELBASE.dll", "c00000fd");
    assert_eq!((e.program.as_str(), e.module.as_str(), e.code.as_str(), e.part, e.severity, e.confidence), ("Exämple & Söhne.exe", "KERNELBASE.dll", "0xC00000FD", Part::Unknown, Severity::Low, Confidence::Low));
    assert!(!format!("{e:?}").contains("Someone"));
    assert_eq!((app("a.exe", "nvwgf2umx.dll", "c0000005").part, app("a.exe", "a.exe", "c0000006").part), (Part::Driver, Part::Storage));
    let old = one(&xml("Application Error", 1000, AT, &[("", "a.exe"), ("", "1"), ("", "2"), ("", "b.dll"), ("", "1"), ("", "2"), ("", "c0000005"), ("", "1000"), ("", "44"), ("", "01d"), ("", r"C:\Users\Someone\a.exe")]));
    assert_eq!((old.module.as_str(), old.code.as_str()), ("b.dll", "0xC0000005"));
    assert_eq!(one(&xml("Application Hang", 1002, AT, &[("", "a.exe"), ("", "1.0")])).code, "Hang");
    assert!(known_module("nvlddmkm.sys") && known_module("KERNELBASE.dll") && known_module("nvlddmkm") && !known_module("Example.dll") && !known_module("Example.exe"));
}

#[test]
fn junk_from_the_logs_does_no_harm() {
    let good = xml("disk", 7, AT, &[]);
    // cut off in the middle, empty tags, no time, a number that isn't one, no end
    for junk in ["", "<Event ", "<Event ><System></System></Event>", "<Event xmlns=''><System><Provider/><EventID/><TimeCreated/></System></Event>", &good[..good.len() / 2], &good.replace(AT, "2027-99-99T00:00:00Z"), &good.replace(">7<", ">seven<"), &good.replace("Name='disk'", "Name="), "<Data", "\u{0}\u{ffff}"] {
        assert!(windows_events(junk).is_empty(), "{junk}");
    }
    assert_eq!(windows_events(&format!("{good}{}", &good[..good.len() - 30])).len(), 1, "what came before a cut is used");
    for cut in 0..good.len() {
        windows_events(&good[..cut]);
    }
    // a name as long as a book, with line breaks in it
    let e = one(&xml("Application Error", 1000, AT, &[("AppName", &"x\n".repeat(5000)), ("ExceptionCode", "c0000005")]));
    assert!(e.program.chars().count() <= CLIP && !e.program.contains('\n'));
    assert_eq!((utc_ms("1969-12-31T00:00:00Z"), utc_ms("2027-01-15T08:00:00Z"), utc_ms("é27-01-15T08:00:00Z")), (None, Some(T), None));
    for line in ["", "NVRM: Xid (", "NVRM: Xid (PCI:0000:01:00): x, pid", "[Hardware Error]: Machine Check", "mce: [Hardware Error]: CPU 0: Machine Check: 0 Bank 5: zz", "Out of memory: Killed process (", "PCIe Bus Error: severity="] {
        kernel_line(T, line);
    }
}

#[test]
fn the_kernels_lines() {
    let of = |line: &str| kernel_line(T, line).unwrap_or_else(|| panic!("{line}"));
    for (line, kind, part, severity, code) in [
        ("mce: [Hardware Error]: CPU 3: Machine Check: 0 Bank 5: 9c20000000010151", Kind::Hardware, Part::Cpu, Severity::Medium, "MCE"),
        ("mce: [Hardware Error]: CPU 3: Machine Check: 0 Bank 5: bea0000000000108", Kind::Hardware, Part::Cpu, Severity::Critical, "MCE"),
        ("mce: [Hardware Error]: CPU 3: Machine Check Exception: 5 Bank 5: 9c20000000010151", Kind::Hardware, Part::Cpu, Severity::Critical, "MCE"),
        ("[Hardware Error]: Corrected error, no action required.", Kind::Hardware, Part::Cpu, Severity::Medium, "MCE"),
        ("[Hardware Error]: Deferred error, no action required.", Kind::Hardware, Part::Cpu, Severity::Medium, "MCE"),
        ("mce: [Hardware Error]: CPU 3: Machine Check: 0 Bank 17: 9c2030000001011b", Kind::Hardware, Part::Cpu, Severity::Medium, "MCE"),
        ("{1}[Hardware Error]: event severity: recoverable", Kind::Hardware, Part::Unknown, Severity::Critical, "APEI"),
        ("{1}[Hardware Error]: event severity: fatal", Kind::Hardware, Part::Unknown, Severity::Critical, "APEI"),
        ("{2}[Hardware Error]: event severity: corrected", Kind::Hardware, Part::Unknown, Severity::Medium, "APEI"),
        ("EDAC MC0: 1 CE memory read error on CPU_SrcID#0_MC#0_Chan#1_DIMM#0", Kind::Hardware, Part::Ram, Severity::Medium, "EDAC CE"),
        ("EDAC MC0: 1 UE memory read error on CPU_SrcID#0", Kind::Hardware, Part::Ram, Severity::Critical, "EDAC UE"),
        ("pcieport 0000:00:01.1: PCIe Bus Error: severity=Correctable, type=Physical Layer, (Receiver ID)", Kind::Hardware, Part::Pcie, Severity::Low, "AER"),
        ("nvme 0000:01:00.0: PCIe Bus Error: severity=Uncorrected (Fatal), type=Transaction Layer", Kind::Hardware, Part::Pcie, Severity::Critical, "AER"),
        ("amdgpu 0000:03:00.0: amdgpu: ring gfx_0.0.0 timeout, signaled seq=1, emitted seq=3", Kind::Gpu, Part::Gpu, Severity::Medium, "amdgpu"),
        ("amdgpu 0000:03:00.0: amdgpu: GPU reset begin!", Kind::Gpu, Part::Gpu, Severity::Medium, "amdgpu"),
        ("[drm:amdgpu_device_gpu_recover [amdgpu]] *ERROR* GPU Recovery Failed: -110", Kind::Gpu, Part::Gpu, Severity::Critical, "amdgpu"),
        ("i915 0000:00:02.0: [drm] GPU HANG: ecode 12:1:85dffffb, in Example Game [1234]", Kind::Gpu, Part::Gpu, Severity::Medium, "i915"),
        ("i915 0000:00:02.0: [drm] GT0: Resetting chip for stopped heartbeat on rcs0", Kind::Gpu, Part::Gpu, Severity::Medium, "i915"),
        ("i915 0000:00:02.0: [drm] Resetting rcs0 for preemption time out", Kind::Gpu, Part::Gpu, Severity::Medium, "i915"),
        ("xe 0000:03:00.0: [drm] GT0: Timedout job: seqno=4294967169, lrc_seqno=4294967169, guc_id=2, flags=0x0 in Example Game [1234]", Kind::Gpu, Part::Gpu, Severity::Medium, "xe"),
        ("xe 0000:03:00.0: [drm] GT0: Engine reset: engine_class=rcs, logical_mask: 0x1, guc_id=2", Kind::Gpu, Part::Gpu, Severity::Medium, "xe"),
        ("NVRM: Xid (PCI:0000:01:00): 79, pid='<unknown>', name=<unknown>, GPU has fallen off the bus.", Kind::Gpu, Part::Gpu, Severity::Critical, "Xid 79"),
        ("NVRM: Xid (PCI:0000:01:00): 31, pid=1234, name=Example Game, Ch 00000018", Kind::Gpu, Part::Gpu, Severity::Low, "Xid 31"),
        ("NVRM: Xid (PCI:0000:01:00): 999, pid=1", Kind::Gpu, Part::Gpu, Severity::Medium, "Xid 999"),
        ("nvme nvme0: I/O tag 1 (1001) opcode 0x2 QID 3 timeout, reset controller", Kind::Storage, Part::Storage, Severity::Medium, "nvme"),
        ("critical medium error, dev sda, sector 1234 op 0x0:(READ) flags 0x0", Kind::Storage, Part::Storage, Severity::Critical, "Medium error"),
        ("I/O error, dev sdb, sector 0 op 0x0:(READ)", Kind::Storage, Part::Storage, Severity::Medium, "I/O error"),
        ("ata1.00: exception Emask 0x0 SAct 0x0 SErr 0x0 action 0x6 frozen", Kind::Storage, Part::Storage, Severity::Medium, "ata"),
        ("EXT4-fs error (device sda1): ext4_lookup:1234: inode #2: comm example: deleted inode referenced", Kind::Storage, Part::Storage, Severity::Medium, "File system"),
        ("Kernel panic - not syncing: Fatal exception", Kind::Panic, Part::Os, Severity::Critical, "Panic"),
        ("watchdog: BUG: soft lockup - CPU#3 stuck for 22s! [Example Game:99]", Kind::Kernel, Part::Os, Severity::Medium, "Lockup"),
        ("BUG: unable to handle page fault for address: ffffb0a", Kind::Kernel, Part::Os, Severity::Medium, "Oops"),
        ("BUG: Bad page state in process Example Game  pfn:12345", Kind::Kernel, Part::Os, Severity::Medium, "Oops"),
        ("BUG: Bad page map in process Example Game  pte:8000 pmd:1234", Kind::Kernel, Part::Os, Severity::Medium, "Oops"),
        ("BUG: scheduling while atomic: Example Game/991/0x00000002", Kind::Kernel, Part::Os, Severity::Medium, "Oops"),
        ("BUG: using smp_processor_id() in preemptible [00000000] code: Example Game/991", Kind::Kernel, Part::Os, Severity::Medium, "Oops"),
        ("INFO: task Example Game:991 blocked for more than 122 seconds.", Kind::Kernel, Part::Os, Severity::Low, "Hung task"),
        ("CPU3: Core temperature above threshold, cpu clock throttled (total events = 1)", Kind::Limit, Part::Cpu, Severity::Low, "Too hot"),
    ] {
        let e = of(line);
        assert_eq!((e.kind, e.part, e.severity, e.code.as_str()), (kind, part, severity, code), "{line}");
        assert!(!e.why.is_empty() && !e.text.is_empty() && !format!("{e:?}").contains("Example Game") && !format!("{e:?}").contains("comm example"), "{e:?}");
    }
    assert_eq!(fact(&of("pcieport 0000:00:01.1: PCIe Bus Error: severity=Correctable, type=Physical Layer"), "PCIe address"), "0000:00:01.1");
    // what is known to name no program is kept
    assert_eq!(fact(&of("BUG: Bad page state in process Example Game  pfn:12345"), "The log's line"), "BUG: Bad page state");
    assert!(fact(&of("BUG: unable to handle page fault for address: ffffb0a"), "The log's line").contains("ffffb0a"));
    // neither corrected nor lost isn't called either
    for line in ["[Hardware Error]: Deferred error, no action required.", "mce: [Hardware Error]: CPU 3: Machine Check: 0 Bank 17: 9c2030000001011b"] {
        assert!(!of(line).title.contains("corrected") && !of(line).text.contains("damaged") && !of(line).text.contains("put it right"), "{line}");
    }
    // a reset only where the line says one
    for (line, reset) in [
        ("nvme nvme0: I/O tag 5 (1005) QID 3 timeout, completion polled", false),
        ("nvme nvme0: I/O tag 5 (1005) opcode 0x2 (I/O Cmd) QID 3 timeout, aborting req_op:READ(0) size:4096", false),
        ("nvme nvme0: I/O tag 5 (1005) QID 0 timeout, disable controller", false),
        ("nvme nvme0: I/O tag 5 (1005) QID 3 timeout, reset controller", true),
        ("nvme nvme0: controller is down; will reset: CSTS=0xffffffff, PCI_STATUS=0x10", true),
        ("ata1.00: exception Emask 0x0 SAct 0x0 SErr 0x0 action 0x0", false),
        ("ata1: hard resetting link", true),
        ("amdgpu 0000:03:00.0: amdgpu: ring gfx_0.0.0 timeout, but soft recovered", false),
        ("amdgpu 0000:03:00.0: amdgpu: GPU reset begin!", true),
    ] {
        assert_eq!(of(line).title.contains("reset"), reset, "{line}");
        assert!(reset || !of(line).text.contains("restarted"), "{line}");
    }
    for (line, drive) in [
        ("critical medium error, dev sda, sector 1234 op 0x0:(READ) flags 0x0", "sda"), ("nvme0n1: I/O Cmd(0x2) @ LBA 12, 8 blocks, I/O Error (sct 0x3 / sc 0x71)", "nvme0n1"), ("I/O error, dev nvme0n1, sector 12 op 0x0:(READ)", "nvme0n1"),
        ("nvme nvme1: I/O tag 5 (1005) QID 3 timeout, aborting", "nvme1"), ("ata1.00: exception Emask 0x0 SAct 0x0", "ata1"), ("ata1: hard resetting link", "ata1"),
        ("EXT4-fs error (device dm-0): ext4_lookup:1234: inode #2: comm example: x", "dm-0"), ("BTRFS error (device sda1: state EA): x", "sda1"), ("XFS (sdb2): Metadata corruption detected at x", "sdb2"),
    ] {
        assert_eq!(fact(&of(line), "Drive"), drive, "{line}");
    }
    assert_eq!(fact(&of("EDAC MC0: 1 CE memory read error on CPU_SrcID#0_MC#0_Chan#1_DIMM#0 (channel:1 slot:0 page:0x12 offset:0x40 grain:32)"), "Memory module"), "CPU_SrcID#0_MC#0_Chan#1_DIMM#0");
    // out of memory says nothing about bad memory; the program is kept as one, so the report can leave it out
    let e = of("Out of memory: Killed process 991 (Example Game) total-vm:1kB");
    assert_eq!((e.part, e.severity, e.program.as_str()), (Part::Os, Severity::Low, "Example Game"));
    // what isn't an error of these kinds, two of them from the real PC's log
    for line in ["amdgpu 0000:03:00.0: [drm] enabling link 2 failed: 15", "input: Pen Tablet as /devices/virtual/input/input61", "amdgpu 0000:03:00.0: amdgpu: GPU reset(1) succeeded!", "traps: example[99] general protection fault ip:1 sp:2 error:0", "loop: I/O error, dev loop0, sector 1", "{3}[Hardware Error]: event severity: info", "{1}[Hardware Error]:  Error 0, type: corrected", "usb 1-1: reset high-speed USB device"] {
        assert_eq!(kernel_line(T, line), None, "{line}");
    }
}

#[test]
fn programs_that_crashed_on_linux() {
    let dump = |exe: &str, comm: serde_json::Value| coredump(&serde_json::json!({"COREDUMP_EXE": exe, "COREDUMP_COMM": comm, "COREDUMP_SIGNAL_NAME": "SIGSEGV", "COREDUMP_TIMESTAMP": "1800000000000000", "__REALTIME_TIMESTAMP": "1800000005000000"}));
    let e = dump("/home/someone/x/example", "exam".into()).unwrap();
    assert_eq!((e.program.as_str(), e.at, e.code.as_str(), e.part, e.severity), ("example", T, "SIGSEGV", Part::Unknown, Severity::Low));
    // a Windows program goes by its own name, not Wine's; a name journald gives as bytes; none at all
    assert_eq!(dump("/usr/bin/wine64-preloader", "Example.exe".into()).unwrap().program, "Example.exe");
    assert_eq!(dump("", serde_json::json!([0x61, 0xff, 0x62])).unwrap().program, "a\u{fffd}b");
    assert!(dump("", serde_json::Value::Null).is_none() && coredump(&serde_json::json!([])).is_none());
}

fn ev(at: u64, code: &str) -> Event {
    Event::new(at, Kind::Hardware, Severity::Medium, (Part::Ram, Confidence::High, "why"), code, "t", "x")
}

#[test]
fn repeats_are_one_event_however_often_the_log_is_read() {
    let mut s = Store::default();
    let batch = || (0..5).map(|i| ev(T + i * 60_000, "A")).chain([ev(T + 1000, "B")]).collect::<Vec<_>>();
    s.take(batch());
    let first = s.events.clone();
    assert_eq!(first.iter().map(|e| (e.code.as_str(), e.count, e.last - e.at)).collect::<Vec<_>>(), [("B", 1, 0), ("A", 5, 240_000)]);
    // all of it again, and a part of it with something new at the end
    s.take(batch());
    assert_eq!(s.events, first);
    s.take(vec![ev(T + 240_000, "A"), ev(T + 300_000, "A")]);
    assert_eq!(s.events.iter().find(|e| e.code == "A").unwrap().count, 6);
    // more than a day after the first it is an event of its own
    s.take(vec![ev(T + DAY_MS + 1, "A")]);
    assert_eq!(s.events.iter().filter(|e| e.code == "A").count(), 2);
    // several lines of one incident count once
    let mut s = Store::default();
    s.take((0..16).map(|i| Event { kind: Kind::Limit, ..ev(T + i * 10, "37") }).chain([Event { kind: Kind::Limit, ..ev(T + 60_000, "37") }]).collect());
    assert_eq!((s.events.len(), s.events[0].count), (1, 2));
}

#[test]
fn two_devices_are_never_one_event() {
    let lines = |lines: &[&str]| {
        let mut s = Store::default();
        s.take(lines.iter().enumerate().map(|(i, l)| kernel_line(T + i as u64 * 60_000, l).unwrap_or_else(|| panic!("{l}"))).collect());
        s.events.iter().map(|e| e.count).collect::<Vec<_>>()
    };
    assert_eq!(lines(&["critical medium error, dev sda, sector 1", "critical medium error, dev sda, sector 2", "critical medium error, dev sdb, sector 1"]), [2, 1]);
    assert_eq!(lines(&["EDAC MC0: 1 CE memory read error on DIMM_A1 (channel:0 page:0x1)", "EDAC MC0: 1 CE memory read error on DIMM_A1 (channel:0 page:0x2)", "EDAC MC0: 1 CE memory read error on DIMM_B1 (channel:1 page:0x1)"]), [2, 1]);
    assert_eq!(lines(&["ata1.00: exception Emask 0x0", "ata1: exception Emask 0x10"]), [2], "one drive in both of its names");
    // an older amdgpu names the card in only one of a reset's lines; a second card is one of its own
    let card = |n: u32| format!("amdgpu 0000:0{n}:00.0: amdgpu: GPU reset begin!");
    assert_eq!(lines(&[&card(3), "[drm:amdgpu_job_timedout [amdgpu]] *ERROR* ring gfx_0.0.0 timeout, signaled seq=1, emitted seq=3", &card(4)]), [2, 1]);
    // two devices behind Intel's VMD, whose addresses start with a longer number
    assert_eq!(lines(&["pcieport 10000:e0:06.0: PCIe Bus Error: severity=Correctable", "pcieport 10000:e0:06.0: PCIe Bus Error: severity=Correctable", "pcieport 10000:e0:1d.0: PCIe Bus Error: severity=Correctable"]), [2, 1]);
    // Windows' disks, controllers, PCIe addresses and memory modules
    let bus = |n: &'static str| [("Bus", n), ("Device", "0x0"), ("Function", "0x0")];
    for (provider, id, a, b) in [("disk", 7, vec![("", r"\Device\Harddisk0\DR0")], vec![("", r"\Device\Harddisk1\DR1")]), ("stornvme", 129, vec![("", r"\Device\RaidPort0")], vec![("", r"\Device\RaidPort1")]), ("Microsoft-Windows-WHEA-Logger", 17, bus("0x1").to_vec(), bus("0x4").to_vec()), ("Microsoft-Windows-WHEA-Logger", 47, vec![("Card", "0"), ("Module", "0")], vec![("Card", "0"), ("Module", "1")])] {
        let mut s = Store::default();
        s.take([("08:00", &a), ("08:05", &a), ("08:10", &b)].iter().map(|(at, d)| one(&xml(provider, id, &format!("2027-01-15T{at}:00Z"), d))).collect());
        assert_eq!(s.events.iter().map(|e| e.count).collect::<Vec<_>>(), [2, 1], "{provider}");
    }
}

#[test]
fn one_restart_is_one_event_with_everything_known_about_it() {
    let power = one(&xml("Microsoft-Windows-Kernel-Power", 41, "2027-01-15T08:00:05Z", &[("BugcheckCode", "278"), ("LongPowerButtonPressDetected", "true")]));
    let down = Event { from: vec![("6008".into(), T)], down: Some(T - 3_600_000), ..Event::new(T, Kind::Shutdown, Severity::Medium, Default::default(), "", "down", "") };
    let screen = blue_screen(T + 60_000, "1001", 0x116, "0x1");
    let blame = one(&xml("Microsoft-Windows-WER-SystemErrorReporting", 1019, "2027-01-15T08:01:01Z", &[("SuspectedDriver", "nvlddmkm.sys")]));
    for order in [[0, 1, 2, 3], [3, 2, 1, 0], [2, 0, 3, 1]] {
        let all = [&down, &power, &screen, &blame];
        let mut s = Store::default();
        // (each in a scan of its own, then all of them once more)
        order.iter().for_each(|i| s.take(vec![all[*i].clone()]));
        s.take(all.iter().map(|e| (*e).clone()).collect());
        assert_eq!(s.events.len(), 1, "{:?}", s.events);
        let e = &s.events[0];
        assert_eq!((e.kind, e.code.as_str(), e.count, e.down, e.module.as_str(), fact(e, "Power button").is_empty()), (Kind::Bugcheck, "0x116", 1, Some(T - 3_600_000), "nvlddmkm.sys", false));
        assert_eq!(e.from.len(), 4);
        // it went down again three minutes later: that is another restart
        s.take(vec![blue_screen(T + 240_000, "1001", 0x116, "0x1")]);
        assert_eq!(s.events.len(), 2);
    }
}

#[test]
fn the_list_stays_bounded_and_keeps_what_matters() {
    let mut s = Store::default();
    let bad = Event { severity: Severity::Critical, ..ev(T, "old and serious") };
    s.take(vec![bad]);
    for i in 0..60u64 {
        s.take((0..100).map(|n| Event { severity: Severity::Low, ..ev(T + (i * 100 + n) * 1000, &format!("{i} {n}")) }).collect());
    }
    assert_eq!(s.events.len(), KEEP);
    assert!(s.events[0].code == "old and serious" && s.events.last().unwrap().code == "59 99");
    assert!(serde_json::to_vec(&s.events).unwrap().len() < 1 << 20);
}

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cinder-crashes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_scan_goes_on_from_where_the_last_good_one_ended() {
    static ASKED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    static NOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(T / 1000);
    let clock = || NOW.load(Relaxed);
    let good: Reader = ("Good", |since| {
        ASKED.lock().unwrap().push(since);
        Found { events: vec![ev(T - 5000, "A")], ..Default::default() }
    });
    let shut: Reader = ("Shut", |since| {
        ASKED.lock().unwrap().push(since);
        Found { gap: Gap::Restricted("no".into()), ..Default::default() }
    });
    let asked = || std::mem::take(&mut *ASKED.lock().unwrap());
    let d = folder("scan");
    let path = d.join("crash-history.json");
    let (shared, mut store) = (Mutex::new(Shared::default()), Store::load_from(path.clone()));
    let now = T / 1000;
    pass(&shared, &mut store, &[good, shut], clock);
    assert_eq!(asked(), [now - FIRST_S, now - FIRST_S]);
    {
        let g = shared.lock().unwrap();
        assert_eq!((g.crashes.events.len(), g.crashes.read_at, g.crashes.since, g.crashes.sources[1].gap.words().unwrap().0), (1, now, now - FIRST_S, "Needs more rights"));
    }
    // ten minutes on: only what's new of the one that answered; nothing changed, so nothing is written
    let written = std::fs::metadata(&path).unwrap().modified().unwrap();
    NOW.store(now + 600, Relaxed);
    pass(&shared, &mut store, &[good, shut], clock);
    assert_eq!(asked(), [now - OVERLAP_S, now + 600 - FIRST_S]);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), written);
    // a restart of Cinder reads on from what was saved, and has the list at once
    let mut store = Store::load_from(path.clone());
    assert_eq!((store.events.len(), store.from("Good", now + 900)), (1, now - OVERLAP_S));
    // the clock had run ahead: how far the log was read isn't known, so it is read as the first time
    assert_eq!(store.from("Good", now - 5 * 3600), now - 5 * 3600 - FIRST_S);
    // cleared: gone here and in the file, and what the log still holds stays away
    shared.lock().unwrap().crashes.clear(now + 700);
    NOW.store(now + 700, Relaxed);
    pass(&shared, &mut store, &[], clock);
    pass(&shared, &mut store, &[good], clock);
    assert!(shared.lock().unwrap().crashes.events.is_empty() && Store::load_from(path.clone()).events.is_empty());
    assert_eq!(Store::load_from(path.clone()).cleared, now + 700);
    // cleared while the clock ran ahead: what comes after it was put right is listed again
    shared.lock().unwrap().crashes.clear(now + 9_000_000);
    pass(&shared, &mut store, &[], clock);
    assert_eq!((store.cleared, shared.lock().unwrap().crashes.cleared), (now + 700, now + 700));
    // looked at then: neither may that hide a new error, and one listed with a later time stays seen
    shared.lock().unwrap().crashes.viewed = now + 9_000_000;
    pass(&shared, &mut store, &[], clock);
    assert_eq!((store.viewed, shared.lock().unwrap().crashes.viewed), (now + 700, now + 700));
    store.events = vec![ev((now + 5000) * 1000, "A")];
    shared.lock().unwrap().crashes.viewed = now + 5000;
    pass(&shared, &mut store, &[], clock);
    assert_eq!((store.viewed, shared.lock().unwrap().crashes.viewed), (now + 5000, now + 5000));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_damaged_or_newer_file_is_set_aside() {
    let d = folder("damaged");
    let path = d.join("crash-history.json");
    assert!(Store::load_from(path.clone()).load_error.is_none(), "nothing saved yet");
    for bad in ["{\"version\":1,\"events\":[", "7", r#"{"version":99}"#] {
        std::fs::write(&path, bad).unwrap();
        let s = Store::load_from(path.clone());
        assert!(s.load_error.is_some() && s.events.is_empty() && !path.exists() && path.with_extension("bad.json").exists(), "{bad}");
    }
    // one event that can't be read costs only itself, and nothing in the others is longer than Cinder writes it
    let long = "x".repeat(9000);
    std::fs::write(&path, format!(r#"{{"version":1,"events":[{{"at":5,"kind":"Alien"}},{{"at":7,"title":"{long}","facts":[["a","{long}"]]}},{{}}]}}"#)).unwrap();
    let s = Store::load_from(path.clone());
    assert!(s.events.len() == 2 && s.load_error.unwrap().starts_with("1 saved") && s.events[1].title.len() == CLIP && s.events[1].facts[0].1.len() == CLIP && s.events[1].last == 7);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn only_a_new_serious_hardware_error_marks_the_page() {
    let now = T / 1000;
    let mut c = Crashes { events: vec![Event { severity: Severity::Critical, ..ev(T - 3_600_000, "UE") }], ..Default::default() };
    assert!(c.alarm(now) && !c.alarm(now + 86400));
    c.seen(now);
    assert!(!c.alarm(now) && c.viewed == now);
    // a program's crash, a corrected error and a blue screen that no part is behind don't
    let quiet = [ev(T, "CE"), blue_screen(T, "1001", 0x1A, ""), blue_screen(T, "1001", 0x154, ""), blue_screen(T, "1001", 0x116, ""), Event { severity: Severity::Critical, ..program(T, String::new(), "", "", "a", "") }, blue_screen(T, "1001", 0xEF, "")];
    for e in quiet {
        assert!(!Crashes { events: vec![e.clone()], ..Default::default() }.alarm(now), "{e:?}");
    }
    for code in [0x124, 0x9C, 0x80] {
        assert!(Crashes { events: vec![blue_screen(T, "1001", code, "")], ..Default::default() }.alarm(now), "{code:x}");
    }
}

#[test]
fn what_came_before_is_looked_for_in_the_right_place() {
    let d = folder("before");
    let now = T / 1000;
    let min = |t: u64, closed: bool| format!("{{\"t\":{t},\"n\":60,\"boot\":{}{}}}\n", now - 90000, if closed { ",\"closed\":true" } else { "" });
    let day = crate::history::date_of((now / 86400) as i64);
    let put = |lines: String| std::fs::write(d.join(format!("trail-{:04}-{:02}-{:02}.jsonl", day.0, day.1, day.2)), lines).unwrap();
    put((0..60).map(|i| min(now - 7200 + i * 60, false)).collect());
    // an error at a known time: the ten minutes up to it (the first minute reaches into them), or nothing
    let b = before(&ev((now - 5400) * 1000, "A"), &d);
    assert_eq!((b.lines.len(), b.loose, b.lines.last().unwrap().t), (11, false, now - 5400));
    assert_eq!(before(&ev(now * 1000, "A"), &d), Before { until: now, ..Default::default() });
    // a restart logged an hour after: the log's last ten minutes, said to be that
    let stop = blue_screen(now * 1000, "1001", 0x116, "");
    let b = before(&stop, &d);
    assert_eq!((b.lines.len(), b.loose, b.closed, b.until), (10, true, false, now - 3600));
    // where Windows says when it went down, that is what counts
    let b = before(&Event { down: Some((now - 3630) * 1000), ..stop.clone() }, &d);
    assert_eq!((b.loose, b.lines.len()), (false, 11));
    // (it can be long out of date, as on a real blue screen: Cinder's own later minutes are nearer)
    let b = before(&Event { down: Some((now - 6000) * 1000), ..stop.clone() }, &d);
    assert_eq!((b.until, b.loose, b.lines.len(), b.lines.last().unwrap().t), (now - 3600, false, 10, now - 3660));
    // the clock ran ahead when it was logged: minutes from after the restart look like minutes before it, and aren't
    let ahead = Event { at: (now + 18000) * 1000, last: (now + 18000) * 1000, down: Some((now - 3630) * 1000), ..stop.clone() };
    let after = |i: u64| format!("{{\"t\":{},\"n\":60,\"boot\":{}}}\n", now - 1800 + i * 60, now - 1900);
    put((0..60).map(|i| min(now - 7200 + i * 60, false)).chain((0..20).map(after)).collect());
    let b = before(&ahead, &d);
    assert_eq!((b.until, b.closed, b.lines.last().unwrap().t), (now - 3630, false, now - 3660));
    // Cinder had been closed before: its last minutes say nothing about this
    put((0..5).map(|i| min(now - 7200 + i * 60, i == 4)).collect());
    let b = before(&stop, &d);
    assert!(b.closed && b.lines.is_empty());
    let b = before(&Event { down: Some((now - 7200) * 1000), ..stop.clone() }, &d);
    assert!(b.closed && b.lines.is_empty() && b.until == now - 6960);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_command_has_a_time_and_a_size_limit() {
    #[cfg(unix)]
    {
        let sh = |script: &str| {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", script]);
            c
        };
        let (out, err, ok) = run(sh("echo out; echo err >&2"), Duration::from_secs(5), 1000).unwrap();
        assert_eq!((out.as_slice(), err.as_str(), ok), (b"out\n".as_slice(), "err\n", true));
        assert!(!run(sh("exit 3"), Duration::from_secs(5), 1000).unwrap().2);
        let start = Instant::now();
        assert_eq!(run(sh("exec sleep 30"), Duration::from_millis(200), 1000), Err(Ran::Timeout));
        // more than is wanted, from a program that would never stop
        let (out, _, ok) = run(sh("exec yes"), Duration::from_secs(10), 5000).unwrap();
        assert!(out.len() == 5000 && ok && start.elapsed() < Duration::from_secs(8));
    }
    assert_eq!(run(Command::new("/nowhere/cinder-has-no-such-program"), Duration::from_secs(1), 10), Err(Ran::NotStarted));
}

/// This PC's own logs, read as Cinder reads them: counts and codes only, no program is named.
#[test]
#[ignore = "reads this PC's logs"]
fn live_logs() {
    let start = Instant::now();
    let (shared, mut store) = (Mutex::new(Shared::default()), std::env::var_os("CINDER_LIVE_LIST").map_or_else(Store::default, |p| Store::load_from(p.into())));
    pass(&shared, &mut store, crate::sys::crashes::READERS, crate::tune::unix_now);
    let first = start.elapsed();
    let events = store.events.clone();
    pass(&shared, &mut store, crate::sys::crashes::READERS, crate::tune::unix_now);
    println!("first scan {} ms, the next {} ms", first.as_millis(), (start.elapsed() - first).as_millis());
    assert_eq!(store.events, events, "the same log read again adds nothing");
    let g = shared.lock().unwrap();
    for s in &g.crashes.sources {
        println!("{}: {}{}", s.name, s.gap.words().map_or("read".into(), |(state, why)| format!("{state}. {why}")), if s.full { " (full)" } else { "" });
    }
    let mut kinds = BTreeMap::<String, (u32, u32)>::new();
    for e in &g.crashes.events {
        assert!(!e.program.contains('/') && !e.title.is_empty() && !e.why.is_empty());
        let k = kinds.entry(format!("{:?} · {} · {:?} · {}", e.kind, e.part.name(), e.severity, e.code)).or_default();
        *k = (k.0 + 1, k.1 + e.count);
    }
    println!("(entries in the list, times): {kinds:#?}");
    for e in g.crashes.events.iter().filter(|e| e.kind != Kind::Program || e.why.contains("reset")) {
        println!("{} · {:?} · {} · {} times · {} facts", crate::diag::utc(e.last / 1000), e.severity, e.title, e.count, e.facts.len());
    }
    println!("drivers: {:#?}", crate::sys::crashes::drivers());
}

/// The whole way on this PC: its logs, its sensors for a little over a minute, Cinder closing, what is shown as recorded
/// before an event (a made-up one, now), and the report with none of this PC's names in it. Prints readings and counts.
#[test]
#[ignore = "reads this PC's sensors and logs for over a minute, and saves a report which it removes again"]
fn live_sensor_log_and_report() {
    // (tests have a home of their own in the temp folder: what an earlier run left there goes)
    let _ = std::fs::remove_dir_all(crate::settings::trail_dir());
    let app = crate::app::App::build(&egui::Context::default(), false, None);
    let mut feeder = crate::sampler::Feeder::new(&app.shared, &app.ctl);
    assert!(app.ctl.trail.load(Relaxed), "on by default");
    pass(&app.shared, &mut Store::default(), crate::sys::crashes::READERS, crate::tune::unix_now);
    let start = Instant::now();
    let first = crate::tune::unix_now() / 60;
    while crate::tune::unix_now() < (first + 1) * 60 + 5 {
        app.ctl.seen();
        feeder.tick(&app.shared, &app.ctl);
        std::thread::sleep(Duration::from_secs(1));
    }
    app.closing();
    let dir = crate::settings::trail_dir();
    let b = before(&ev(crate::tune::unix_now() * 1000, "made up"), &dir);
    println!("{} s of samples: {}", start.elapsed().as_secs(), b.lines.iter().map(|l| serde_json::to_string(l).unwrap()).collect::<Vec<_>>().join("\n"));
    assert!(b.lines.len() == 2 && !b.lines[0].closed && b.lines[1].closed && b.lines[0].v.contains_key("cpu_pct"));
    let g = app.shared.lock().unwrap();
    let input = crate::diag::ReportInput { info: g.info.clone(), now: g.now.clone(), sensors: g.sensors.clone(), renderer: "none: a live check".into(), safe: None, description: None, counts: String::new(), crashes: g.crashes.clone(), battery: crate::battery::report(&g.batteries), netmon: app.netmon.clone() };
    let programs: Vec<String> = g.crashes.events.iter().map(|e| e.program.clone()).filter(|p| p.len() > 4).collect();
    drop(g);
    let path = crate::diag::test_report(input).unwrap();
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let files: Vec<(String, String)> = (0..zip.len()).map(|i| { let (mut f, mut b) = (zip.by_index(i).unwrap(), Vec::new()); f.read_to_end(&mut b).unwrap(); (f.name().unwrap().to_string(), String::from_utf8_lossy(&b).into_owned()) }).collect();
    drop(zip);
    std::fs::remove_file(&path).unwrap();
    let host = std::env::var("COMPUTERNAME").or_else(|_| std::fs::read_to_string("/proc/sys/kernel/hostname")).unwrap();
    // (a default name is left in on purpose, see diag::scrub)
    let host = Some(host.trim().to_string()).filter(|h| !h.eq_ignore_ascii_case("steamos"));
    for (name, text) in &files {
        let low = text.to_lowercase();
        let found = programs.iter().chain(&host).filter(|w| low.contains(&w.to_lowercase())).count();
        println!("{name}: {} bytes, {found} names of crashed programs or this PC", text.len());
        assert_eq!(found, 0, "{name}");
    }
    assert!(files.iter().any(|f| f.0.starts_with("sensor-log-") && f.1.contains("\"cpu_pct\"")));
    println!("{}", files[0].1.split("\nSystem: ").next().unwrap());
}

/// A reset as amdgpu logs it on a recent kernel (the lines a scan asks for: warnings and worse).
const RESET_LINES: [(u64, &str); 12] = [
    (0, "amdgpu 0000:03:00.0: ring gfx_0.0.0 timeout, signaled seq=1, emitted seq=3"),
    (1, "amdgpu 0000:03:00.0:  Process Example Game pid 99 thread vkd3d_queue pid 100"),
    (2, "amdgpu 0000:03:00.0: Starting gfx_0.0.0 ring reset"),
    (3, "[drm:gfx_v11_0_bad_op_irq [amdgpu]] *ERROR* Illegal opcode in command stream"),
    (1990, "amdgpu 0000:03:00.0: failed to reset legacy queue"),
    (2000, "amdgpu 0000:03:00.0: Ring gfx_0.0.0 reset failed"),
    (5200, "amdgpu 0000:03:00.0: PCIe Bus Error: severity=Correctable"),
    (5201, "amdgpu 0000:03:00.0: PCIe Bus Error: severity=Uncorrectable (Non-Fatal)"),
    (5202, "snd_hda_intel 0000:03:00.1: PCIe Bus Error: severity=Uncorrectable (Non-Fatal)"),
    (5300, "nvme 0000:01:00.0: PCIe Bus Error: severity=Uncorrected (Fatal), type=Transaction Layer"),
    (5400, "amdgpu 0000:03:00.0: [drm] device wedged, but no recovery needed"),
    (60_000, "amdgpu 0000:03:00.0: PCIe Bus Error: severity=Uncorrectable (Non-Fatal)"),
];

#[test]
fn a_reset_that_worked_is_one_event_and_what_it_caused_is_said_to_be_that() {
    let kernel = || kernel_lines(RESET_LINES.iter().map(|(ms, l)| (T + ms, l.to_string())));
    let crash = |ms: u64, name: &str| program(T + ms, "SIGABRT".into(), "A program crashed", "", name, "");
    let mut s = Store::default();
    s.take(kernel());
    s.take(vec![crash(5000, "a"), crash(40_000, "b")]);
    let gpu: Vec<_> = s.events.iter().filter(|e| e.kind == Kind::Gpu).collect();
    assert_eq!(gpu.len(), 1, "{gpu:?}");
    assert_eq!((gpu[0].severity, gpu[0].count, gpu[0].title.as_str(), gpu[0].program.as_str(), fact(gpu[0], "The card said")), (Severity::Medium, 1, RESET.0, "Example Game (vkd3d_queue)", "Illegal opcode in command stream"));
    let aer: Vec<_> = s.events.iter().filter(|e| e.code == "AER").map(|e| (fact(e, "PCIe address"), e.severity, e.title.contains("was reset"), e.count)).collect();
    assert_eq!(aer, [("0000:03:00.0", Severity::Low, true, 2), ("0000:03:00.1", Severity::Low, true, 1), ("0000:01:00.0", Severity::Critical, false, 1), ("0000:03:00.0", Severity::Medium, false, 1)], "another device, and the card at another time, keep their own");
    let why = |name: &str| s.events.iter().find(|e| e.program == name).unwrap().why.contains("graphics card's reset");
    assert!(why("a") && !why("b"));
    // the connection itself failing, a program's own fault with no reset, and a repeat hours later are not excused
    let mut t = Store::default();
    t.take(vec![kernel_line(T, RESET_LINES[0].1).unwrap(), kernel_line(T + 3000, "amdgpu 0000:03:00.0: PCIe Bus Error: severity=Uncorrected (Fatal)").unwrap(), crash(5000, "a"), crash(9_000_000, "a")]);
    assert!(t.events.iter().any(|e| e.code == "AER" && e.severity == Severity::Critical));
    assert!(t.events.iter().filter(|e| e.program == "a").all(|e| e.count == 2 && !e.why.contains("reset")));
    let mut t = Store::default();
    t.take(vec![kernel_line(T, "NVRM: Xid (PCI:0000:01:00): 31, pid=1234, name=x, Ch 00000018").unwrap(), crash(1000, "a")]);
    assert!(t.events.iter().all(|e| !e.why.contains("card's reset")));
    // read again: whole, and from between the reset and what it caused
    let first = s.events.clone();
    s.take(kernel());
    s.take(kernel().into_iter().filter(|e| e.at > T + 3000).chain([crash(5000, "a")]).collect());
    assert_eq!(s.events, first);
    // a card that really didn't come back is still said to be that
    for line in ["amdgpu 0000:03:00.0: [drm] device wedged, needs recovery", "amdgpu 0000:03:00.0: amdgpu: ASIC reset failed with error, -62 for drm dev, 0000:03:00.0"] {
        assert_eq!(kernel_line(T, line).unwrap().severity, Severity::Critical, "{line}");
    }
    assert_eq!(stuck_on("amdgpu 0000:03:00.0: amdgpu: Process information: process example.exe pid 9 thread example.exe pid 9").as_deref(), Some("example.exe"));
}

#[test]
fn what_an_older_cinder_saved_about_a_reset_is_put_right() {
    let d = folder("older");
    let path = d.join("crash-history.json");
    let gpu = |ms: u64, line: &str| kernel_line(T + ms, line).unwrap();
    let old = |ms: u64, severity, address: &str| Event { severity, count: 10, last: T + ms + 200, ..Event::new(T + ms, Kind::Hardware, severity, (Part::Pcie, Confidence::High, "x"), "AER", "Hardware error: a PCIe device or slot", "x") }.fact("PCIe address", address);
    let failed = |ms: u64, line: &str| Event { severity: Severity::Critical, title: "The graphics driver couldn't bring the card back".into(), ..gpu(ms, line) };
    let mut store = Store { path: Some(path.clone()), ..Default::default() };
    store.events = vec![gpu(0, RESET_LINES[0].1), failed(2000, RESET_LINES[5].1), old(5000, Severity::Low, "0000:03:00.0"), old(5001, Severity::Critical, "0000:03:00.0"), failed(90_000, "[drm:amdgpu_device_gpu_recover [amdgpu]] *ERROR* GPU Recovery Failed: -110")];
    store.events.push(Event { last: T + 9_000_000, ..old(5100, Severity::Critical, "0000:03:00.1") });
    store.save(T / 1000);
    let s = Store::load_from(path.clone());
    assert_eq!(s.events.iter().map(|e| (e.at - T, e.last - T, e.severity, e.count)).collect::<Vec<_>>(), [(0, 2000, Severity::Medium, 1), (5000, 5201, Severity::Low, 20), (90_000, 90_000, Severity::Critical, 1), (5100, 9_000_000, Severity::Critical, 10)]);
    // once put right it stays as it is
    let mut again = Store { path: Some(path.clone()), events: s.events.clone(), ..Default::default() };
    again.save(T / 1000);
    assert_eq!(Store::load_from(path).events, s.events);
    let _ = std::fs::remove_dir_all(&d);
}
