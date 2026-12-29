//! The batteries as Windows reports them: the battery driver's own queries, which need no administrator. The device is
//! opened for reading only, which rules out the one request that sets anything.

use super::{from_wide, interfaces, ioctl, wide};
use crate::battery::{Reading, clean};
use crate::health::Gap;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, GENERIC_READ, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::Power::*;

/// Whether the PC runs from its battery.
pub fn on_battery() -> Option<bool> {
    // SAFETY: a plain C struct for the call to fill
    let mut st: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: as above
    if unsafe { GetSystemPowerStatus(&mut st) } == 0 {
        return None;
    }
    crate::battery::windows_power(st.ACLineStatus, st.BatteryFlag)
}

/// Every battery that is in, without a UPS.
pub fn batteries() -> Vec<Reading> {
    let mut all: Vec<Reading> = interfaces(&GUID_DEVICE_BATTERY).iter().filter_map(|(path, _)| read(path)).collect();
    for (n, r) in all.iter_mut().enumerate() {
        r.name = format!("Battery {}", n + 1);
        r.at = crate::tune::unix_now();
    }
    crate::drivekey::dedup(all.iter_mut().map(|r| &mut r.key).filter(|k| !k.is_empty()));
    all
}

/// The battery behind a device interface; None for an empty bay or a UPS.
fn read(path: &str) -> Option<Reading> {
    let path = wide(path);
    // SAFETY: a NUL-terminated path; the handle is closed below
    let h = unsafe { CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut()) };
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        // SAFETY: reads this thread's last error
        return failed(unsafe { GetLastError() });
    }
    let r = ask(h).unwrap_or_else(failed);
    // SAFETY: our own handle, closed once
    unsafe { CloseHandle(h) };
    r
}

/// What a refused or failed request (Windows' error code) means for the page.
fn failed(code: u32) -> Option<Reading> {
    let gap = match code {
        // the bay is empty, or the battery was just taken out
        ERROR_FILE_NOT_FOUND => return None,
        ERROR_ACCESS_DENIED => Gap::Restricted("Windows doesn't let this account read the battery.".into()),
        code => Gap::Failed(format!("Windows gave no reading of this battery (error {code}). Cinder tries again every minute.")),
    };
    Some(Reading { gap, ..Default::default() })
}

/// Asks an open battery for everything; Err with Windows' error code.
fn ask(h: HANDLE) -> Result<Option<Reading>, u32> {
    // SAFETY: reads this thread's last error
    let error = || unsafe { GetLastError() };
    // the tag stands for the battery that is in now: another one gets another
    let mut tag = [0u8; 4];
    if !ioctl(h, IOCTL_BATTERY_QUERY_TAG, &0u32.to_le_bytes(), &mut tag) {
        return Err(error());
    }
    if u32::from_le_bytes(tag) == BATTERY_TAG_INVALID {
        return Ok(None);
    }
    // BATTERY_QUERY_INFORMATION: the tag, what is asked for, and a rate only the time left takes (0 = as now)
    let query = |level: i32, out: &mut [u8]| ioctl(h, IOCTL_BATTERY_QUERY_INFORMATION, &[tag, level.to_le_bytes(), [0; 4]].concat(), out);
    let number = |level: i32| {
        let mut b = [0u8; 4];
        query(level, &mut b).then(|| u32::from_le_bytes(b))
    };
    let text = |level: i32| {
        let mut b = [0u8; 2 * MAX_BATTERY_STRING_SIZE as usize];
        if query(level, &mut b) { from_wide(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()) } else { String::new() }
    };
    let mut info = [0u8; size_of::<BATTERY_INFORMATION>()];
    if !query(BatteryInformation, &mut info) {
        return Err(error());
    }
    // BATTERY_WAIT_STATUS with nothing to wait for: the tag, then zeros
    let (mut wait, mut status) = ([0u8; size_of::<BATTERY_WAIT_STATUS>()], [0u8; size_of::<BATTERY_STATUS>()]);
    wait[..4].copy_from_slice(&tag);
    let answered = ioctl(h, IOCTL_BATTERY_QUERY_STATUS, &wait, &mut status);
    let Some(mut r) = crate::battery::windows(&info, answered.then_some(&status[..]), number(BatteryTemperature), number(BatteryEstimatedTime)) else { return Ok(None) };
    (r.maker, r.model) = (clean(&text(BatteryManufactureName)), clean(&text(BatteryDeviceName)));
    // hashed here and dropped
    r.key = crate::drivekey::key(crate::drivekey::salt(), &format!("battery\0{}\0{}", r.maker, r.model), 0, &text(BatterySerialNumber));
    Ok(Some(r))
}
