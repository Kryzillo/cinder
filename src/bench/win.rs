//! The parts of Windows' side of the benchmark that are plain logic (reading the structures Windows answers with,
//! choosing the folder), kept apart from the calls in sys/windows/volumes.rs so they are tested on any system.
#![cfg_attr(not(windows), allow(dead_code))]

/// The folder Cinder makes for the temporary file at the top of a drive that doesn't hold the user's own folders,
/// and on Linux wherever the file keeps its name. (`bench::sweep` removes a leftover one by this name.)
pub const FOLDER: &str = "Cinder benchmark";

/// CreateFile's flags for the benchmark's file: past the cache, each write on the drive before it returns, and gone
/// when its last handle closes (FILE_FLAG_NO_BUFFERING, _WRITE_THROUGH, _DELETE_ON_CLOSE).
pub const DIRECT: u32 = 0x2000_0000 | 0x8000_0000;
pub const DELETE_ON_CLOSE: u32 = 0x0400_0000;
/// GENERIC_READ | GENERIC_WRITE | DELETE: what the first handle asks for.
pub const ACCESS: u32 = 0x8000_0000 | 0x4000_0000 | 0x0001_0000;

/// "D:\" from a path on a lettered drive; a network path (\\server\share) has none.
pub fn letter(path: &str) -> Option<String> {
    let b = path.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b.get(2).is_none_or(|c| *c == b'\\' || *c == b'/')).then(|| format!("{}:\\", (b[0] as char).to_ascii_uppercase()))
}

/// The drive numbers a volume lies on, from a VOLUME_DISK_EXTENTS answer: a count, then 24-byte DISK_EXTENTs from
/// byte 8, each starting with its drive's number. More than one is a spanned or striped volume.
pub fn extent_disks(b: &[u8]) -> Vec<u32> {
    let at = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap_or_default()));
    let mut disks: Vec<u32> = (0..at(0).unwrap_or(0) as usize).map_while(|i| at(8 + 24 * i)).collect();
    disks.sort_unstable();
    disks.dedup();
    disks
}

/// The bytes a drive has read and written since Windows started, from a DISK_PERFORMANCE answer (BytesRead, then
/// BytesWritten, 8 bytes each); `None` when the answer is short or makes no sense.
pub fn perf_bytes(b: &[u8]) -> Option<[u64; 2]> {
    let at = |o: usize| b.get(o..o + 8).map(|x| i64::from_le_bytes(x.try_into().unwrap_or_default())).filter(|v| *v >= 0);
    Some([at(0)? as u64, at(8)? as u64])
}

/// Why a volume can't be benchmarked, from GetDriveType's answer and whether the volume is read-only.
pub fn refusal(drive_type: u32, read_only: bool) -> Option<&'static str> {
    match drive_type {
        // DRIVE_REMOTE
        4 => Some("It's a network drive: a benchmark would measure the network and the other computer, not a drive in this PC."),
        // DRIVE_RAMDISK
        6 => Some("It's a RAM disk: it lives in memory, so there's no drive to measure."),
        // DRIVE_CDROM
        5 => Some("It's a disc drive, which can't be written to like this."),
        // DRIVE_REMOVABLE, DRIVE_FIXED
        2 | 3 if read_only => Some("It's read-only, and the benchmark needs to write a temporary file."),
        2 | 3 => None,
        _ => Some("Windows doesn't say what kind of drive this is, so Cinder leaves it alone."),
    }
}

/// Where the temporary file goes on the volume `root` ("D:\"): Cinder's own folder under the user's local app data
/// when that is on this volume (always writable, never synced), else a folder of Cinder's own at the top of the
/// drive, which standard users may make on a data drive and on C: alike.
pub fn folder(root: &str, local_app_data: Option<&str>) -> String {
    match local_app_data.filter(|l| letter(l).as_deref() == letter(root).as_deref() && letter(root).is_some()) {
        Some(local) => format!("{}\\Cinder\\benchmark", local.trim_end_matches(['\\', '/'])),
        None => format!("{}\\{FOLDER}", root.trim_end_matches(['\\', '/'])),
    }
}

/// The filesystem's name from GetVolumeInformation's buffer ("NTFS", "exFAT"); "unknown" when Windows gave none.
pub fn fs_name(name: &str) -> String {
    if name.trim().is_empty() { "unknown".into() } else { name.trim().to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_names_its_drive_letter() {
        assert_eq!(letter(r"d:\Games\x").as_deref(), Some("D:\\"));
        assert_eq!(letter("C:").as_deref(), Some("C:\\"));
        assert_eq!(letter("C:/Users/alex").as_deref(), Some("C:\\"));
        for none in [r"\\server\share\x", "", "C", r"\Users", "CD:\\", "1:\\", "C:x"] {
            assert_eq!(letter(none), None, "{none}");
        }
    }

    #[test]
    fn a_volumes_extents_name_its_drives() {
        // VOLUME_DISK_EXTENTS: the count, padding, then per extent: drive number, padding, offset, length
        let extents = |disks: &[u32]| {
            let mut b = (disks.len() as u32).to_le_bytes().to_vec();
            b.extend([0; 4]);
            for d in disks {
                b.extend(d.to_le_bytes());
                b.extend([0; 4]);
                b.extend(1_048_576u64.to_le_bytes());
                b.extend(500_000_000_000u64.to_le_bytes());
            }
            b
        };
        assert_eq!(extent_disks(&extents(&[1])), [1]);
        // a spanned volume, with two pieces on one of its drives
        assert_eq!(extent_disks(&extents(&[2, 0, 2])), [0, 2]);
        // a count that promises more than the answer holds, and no answer at all
        let mut short = extents(&[3]);
        short[0] = 9;
        assert_eq!(extent_disks(&short), [3]);
        assert_eq!(extent_disks(&[]), Vec::<u32>::new());
        assert_eq!(extent_disks(&[1, 0, 0]), Vec::<u32>::new());
    }

    #[test]
    fn a_drives_counters_are_read_from_windows_answer() {
        // DISK_PERFORMANCE is 88 bytes: BytesRead, BytesWritten, then times and counts
        let mut b = [0u8; 88];
        b[..8].copy_from_slice(&123_456_789_012i64.to_le_bytes());
        b[8..16].copy_from_slice(&98_765i64.to_le_bytes());
        b[16..24].copy_from_slice(&7i64.to_le_bytes());
        assert_eq!(perf_bytes(&b), Some([123_456_789_012, 98_765]));
        // short or nonsense answers give no counter, never a zero
        assert_eq!(perf_bytes(&b[..12]), None);
        b[8..16].copy_from_slice(&(-1i64).to_le_bytes());
        assert_eq!(perf_bytes(&b), None);
    }

    #[test]
    fn only_local_writable_volumes_are_benchmarked() {
        assert_eq!((refusal(3, false), refusal(2, false)), (None, None));
        assert!(refusal(4, false).unwrap().contains("network drive") && refusal(6, false).unwrap().contains("RAM disk"));
        assert!(refusal(5, false).unwrap().contains("disc drive") && refusal(3, true).unwrap().contains("read-only"));
        // DRIVE_UNKNOWN, DRIVE_NO_ROOT_DIR and anything Windows may add
        assert!([0, 1, 7, 99].iter().all(|t| refusal(*t, false).is_some()));
    }

    #[test]
    fn the_file_goes_under_the_users_own_folder_where_that_is_on_the_drive() {
        let local = Some(r"C:\Users\alex\AppData\Local");
        assert_eq!(folder("C:\\", local), r"C:\Users\alex\AppData\Local\Cinder\benchmark");
        assert_eq!(folder("c:\\", Some(r"C:\Users\alex\AppData\Local\")), r"C:\Users\alex\AppData\Local\Cinder\benchmark");
        // another drive, an app data folder on the network, or none known: Cinder's own folder at the top
        assert_eq!(folder("D:\\", local), r"D:\Cinder benchmark");
        assert_eq!(folder("D:\\", Some(r"\\server\profiles\alex")), r"D:\Cinder benchmark");
        assert_eq!(folder("E:", None), r"E:\Cinder benchmark");
        assert_eq!((fs_name(" NTFS "), fs_name("")), ("NTFS".to_string(), "unknown".to_string()));
    }
}
