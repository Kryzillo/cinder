//! Drive and memory health on Windows, for the health thread (src/health.rs). Drives are opened for queries only
//! (no read or write access, so no administrator rights): an NVMe drive's health log comes from
//! IOCTL_STORAGE_QUERY_PROPERTY, any other drive's own verdict and SMART attributes from
//! IOCTL_STORAGE_PREDICT_FAILURE, the temperature limits from the temperature property. Windows keeps no copy of
//! these, so each one asks the drive: a spinning hard drive is asked only when `health::may_ask` allows it. Memory:
//! the firmware's SMBIOS table says whether it is error-correcting, and Windows' event log holds the corrected
//! errors (WHEA-Logger event 47). What Windows hands over raw is decoded in src/health.rs, where every platform's
//! tests run it.

use crate::health::{Gap, Memory, Reading, attr_temp, may_ask, nvme_query, nvme_reply, predict_failure, whea_count, win_temps, windows_memory};
use crate::sampler::Disk;
use std::ptr::null_mut;
use std::time::Duration;
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, GetLastError, HANDLE};
use windows_sys::Win32::System::Ioctl::{IOCTL_STORAGE_PREDICT_FAILURE, IOCTL_STORAGE_QUERY_PROPERTY, StorageDeviceProperty, StorageDeviceTemperatureProperty};

/// The most events asked of the log.
const CAP: u64 = 1000;

/// Every drive's health in `disks` order. `None` is a hard drive that wasn't asked: between requests (`asked` is
/// the first pass and the Refresh button), or asleep.
pub fn drives(disks: &[Disk], asked: bool) -> Vec<Option<Reading>> {
    let now = crate::tune::unix_now();
    disks.iter().map(|d| drive(d, asked, now)).collect()
}

fn lost(gap: Gap) -> Reading {
    Reading { gap, ..Default::default() }
}

/// Why a request that just failed did: Windows' own "access denied", or `why`. Call it right after the failure.
fn missing(why: &str) -> Gap {
    // SAFETY: reads this thread's last error code
    if unsafe { GetLastError() } == ERROR_ACCESS_DENIED {
        Gap::Restricted("Windows only gives this drive's health to an administrator. Cinder doesn't ask for those rights.".into())
    } else {
        Gap::Unsupported(why.into())
    }
}

fn drive(d: &Disk, asked: bool, now: u64) -> Option<Reading> {
    // an internal hard drive between requests is left alone entirely
    if d.kind == "Hard drive" && !asked {
        return None;
    }
    let gone = || Some(lost(Gap::Failed("Windows no longer has this drive where it was when Cinder started (it was unplugged, or its number changed). Restart Cinder to read it.".into())));
    let Some(n) = d.name.strip_prefix("Drive ").and_then(|n| n.parse::<u32>().ok()) else { return gone() };
    // Windows hands an unplugged drive's number to the next one plugged in: the key says whether it's still this
    // drive (identical drives end in "#2", "#3" in the list)
    let Some((seen, spins)) = super::physical_drive(n) else { return gone() };
    if d.key.split('#').next() != Some(seen.key.as_str()) {
        return gone();
    }
    let read = |h: HANDLE| {
        let mut on = 0;
        // SAFETY: an open handle and a place for the answer
        let awake = (unsafe { windows_sys::Win32::System::Power::GetDevicePowerState(h, &mut on) } != 0).then_some(on != 0);
        // STORAGE_DEVICE_DESCRIPTOR's BusType: 17 is NVMe. This and the next are the two questions `physical_drive`
        // has just asked: nothing new to the drive
        let mut desc = [0u8; 1024];
        let bus = if super::storage_query(h, StorageDeviceProperty, &mut desc) { u32::from_le_bytes(desc[28..32].try_into().unwrap_or_default()) } else { 0 };
        // `physical_drive` counts a drive that won't say whether it spins as one that does: asked again here to tell
        let unsure = spins && !super::spins(h);
        if !may_ask(spins, asked, awake) {
            return None;
        }
        let mut r = if bus == 17 { nvme(h) } else { sata(h) };
        if unsure {
            r.notes.push("This drive doesn't say whether it is a spinning hard drive, so Cinder treats it as one: its health is read only when Cinder starts and when you press Refresh, and only while it's awake. Cinder never asks Windows for its temperature: asking can keep a hard drive from going to sleep.".into());
        } else if spins {
            r.notes.push("A spinning hard drive is read only when Cinder starts and when you press Refresh, and only while it's awake. Cinder never asks Windows for its temperature: asking can keep it from going to sleep.".into());
        } else {
            let mut b = [0u8; 512];
            if super::storage_query(h, StorageDeviceTemperatureProperty, &mut b) {
                let [temp, warn, crit] = win_temps(&b);
                (r.temp_c, r.warn_c, r.crit_c) = (r.temp_c.or(temp), warn, crit);
            }
        }
        // no temperature from Windows (not given, or a hard drive, which isn't asked): a SATA drive's own table has one
        if bus != 17 {
            attr_temp(&mut r);
        }
        let got = r.gap == Gap::None || r.temp_c.is_some();
        (r.at, r.source, r.kind) = (if got { now } else { 0 }, if got { "Windows" } else { "" }, crate::format::bus_kind((bus, spins && !unsure)));
        Some(r)
    };
    super::with_drive(n, read).unwrap_or_else(gone)
}

/// An NVMe drive's health log (log page 2). The request and its answer share one layout, so the request is as
/// long as the answer may be.
fn nvme(h: HANDLE) -> Reading {
    let (mut ask, mut out) = ([0u8; 4096], [0u8; 4096]);
    ask[..560].copy_from_slice(&nvme_query());
    if !super::ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, &ask, &mut out) {
        return lost(missing("Windows couldn't get this drive's health log: its driver (some RAID and USB adapters) doesn't pass it on."));
    }
    nvme_reply(&out).unwrap_or_else(|| lost(Gap::Unsupported("This drive's driver answered Windows' request for its health log with nothing in it.".into())))
}

/// Any other drive's own verdict, and for a SATA drive its SMART attributes.
fn sata(h: HANDLE) -> Reading {
    let (mut out, mut got) = ([0u8; 516], 0u32); // STORAGE_PREDICT_FAILURE: the verdict, then 512 bytes of the drive's own
    // SAFETY: the buffer outlives the call and its length matches. Asked here rather than through `ioctl`, which
    // doesn't say how many bytes came back
    if unsafe { windows_sys::Win32::System::IO::DeviceIoControl(h, IOCTL_STORAGE_PREDICT_FAILURE, null_mut(), 0, out.as_mut_ptr().cast(), out.len() as u32, &mut got, null_mut()) } == 0 {
        return lost(missing("This drive doesn't report its health through Windows (USB enclosures, card readers and some RAID setups pass none on)."));
    }
    // only the bytes the driver wrote are its answer: a "done" with no verdict in it is not a passing drive
    predict_failure(&out[..(got as usize).min(out.len())]).unwrap_or_else(|| lost(Gap::Unsupported("This drive's driver answered Windows' request for its health with nothing in it.".into())))
}

/// Whether the memory is error-correcting, and the corrected errors Windows has logged.
pub fn memory() -> Memory {
    windows_memory(ecc_code(), logged_errors(), CAP)
}

/// The firmware's error-correction code for the system memory (see `smbios::ecc`).
fn ecc_code() -> Option<u8> {
    use windows_sys::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};
    // SAFETY: a size query, then a buffer of that size
    let n = unsafe { GetSystemFirmwareTable(RSMB, 0, null_mut(), 0) };
    let mut b = vec![0u8; n as usize];
    if n < 8 || unsafe { GetSystemFirmwareTable(RSMB, 0, b.as_mut_ptr(), n) } != n {
        return None;
    }
    // RawSMBIOSData: version bytes and the table's length, then the table
    let len = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
    crate::smbios::ecc(b.get(8..8 + len).unwrap_or(&b[8..]))
}

/// How many corrected memory errors Windows' System log holds (WHEA-Logger event 47), at most `CAP`.
fn logged_errors() -> Result<u64, Gap> {
    let mut ask = super::quiet(r"System32\wevtutil.exe");
    ask.args(["qe", "System", "/f:xml", "/rd:true", &format!("/c:{CAP}"), "/q:*[System[Provider[@Name='Microsoft-Windows-WHEA-Logger'] and (EventID=47)]]"]);
    let failed = || Gap::Failed("Windows' event log didn't answer, so its record of memory errors couldn't be read.".into());
    // asked from a thread of its own and given ten seconds: an event log that doesn't answer mustn't hang the reader
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(ask.output()));
    let out = rx.recv_timeout(Duration::from_secs(10)).map_err(|_| failed())?.map_err(|_| failed())?;
    if out.status.success() {
        Ok(whea_count(&String::from_utf8_lossy(&out.stdout)))
    } else if String::from_utf8_lossy(&out.stderr).contains("Access is denied") {
        Err(Gap::Restricted("Windows doesn't let this account read its event log, where memory errors are recorded. Cinder doesn't ask for administrator rights.".into()))
    } else {
        Err(failed())
    }
}
