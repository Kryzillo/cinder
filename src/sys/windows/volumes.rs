//! Windows' side of the drive benchmark: the lettered volumes on a drive (from each volume's disk extents), which
//! of them can be benchmarked, their free space, the temporary file itself (unbuffered, write-through and
//! delete-on-close, so it goes when Cinder does) and the drive's own byte counters. Nothing here needs
//! administrator rights. What can be decided without Windows is in bench/win.rs, where it's tested on any system.

use super::{from_wide, ioctl, open_device, wide, with_drive};
use crate::bench::{Handle, Note, Target, Volume, win};
use std::fs;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::ptr::null_mut;

const CHANGED: &str = "What's on that drive letter has changed since you picked it. Pick the volume again.";
/// FSCTL_SET_COMPRESSION and IOCTL_DISK_PERFORMANCE.
const SET_COMPRESSION: u32 = 0x0009_C040;
const DISK_PERFORMANCE: u32 = 0x0007_0020;

/// The volume at `root` ("D:\") as it is now: its filesystem, room, and the drives it lies on. Queries only.
fn volume(root: &str) -> Volume {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS};
    let w = wide(root);
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: a NUL-terminated path and two numbers to fill; the first is what this user may still use
    let sized = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, null_mut()) } != 0;
    let (mut name, mut flags) = ([0u16; 64], 0u32);
    // SAFETY: a NUL-terminated path, the name's buffer with its length, and one number to fill. (The volume's
    // serial number isn't asked for.)
    let known = unsafe { GetVolumeInformationW(w.as_ptr(), null_mut(), 0, null_mut(), null_mut(), &mut flags, name.as_mut_ptr(), name.len() as u32) } != 0;
    // SAFETY: a NUL-terminated path
    let kind = unsafe { GetDriveTypeW(w.as_ptr()) };
    let mut b = [0u8; 8 + 24 * 8];
    let extents = open_device(&format!(r"\\.\{}", root.trim_end_matches('\\')), |h| ioctl(h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut b)) == Some(true);
    let disks = if extents { win::extent_disks(&b) } else { Vec::new() };
    // FILE_READ_ONLY_VOLUME
    let refused = win::refusal(kind, known && flags & 0x0008_0000 != 0).or((!sized).then_some("Its free space couldn't be read."));
    let local = dirs::data_local_dir();
    Volume {
        label: root.to_string(),
        fs: win::fs_name(&from_wide(&name)),
        dir: PathBuf::from(win::folder(root, local.as_ref().and_then(|l| l.to_str()))),
        free,
        total,
        refused: refused.map(String::from),
        // (whether this user may make the folder shows only on trying, which looking doesn't do)
        restricted: false,
        disks: disks.iter().map(|n| format!("Drive {n}")).collect(),
        notes: Vec::new(),
    }
}

/// The lettered volumes on each of `disks` ("Drive N"), the ones that can be benchmarked first. Queries only.
pub fn scan(disks: &[String]) -> Vec<(String, Vec<Volume>)> {
    disks
        .iter()
        .map(|d| {
            let mut mine: Vec<Volume> = super::drive_letters(d).iter().map(|root| volume(root)).collect();
            mine.sort_by_key(|v| v.refused.is_some());
            (d.clone(), mine)
        })
        .collect()
}

/// The volume a folder is on and the first drive under it, with the folder itself as the place for the file: for
/// the live test, which runs in a throwaway folder.
#[cfg(test)]
pub fn volume_at(dir: &std::path::Path) -> Option<(String, Volume)> {
    let mut v = volume(&win::letter(dir.to_str()?)?);
    v.dir = dir.to_path_buf();
    Some((v.disks.first()?.clone(), v))
}

/// The bytes "Drive N" has read and written since Windows started (IOCTL_DISK_PERFORMANCE, which needs no access
/// to the drive's contents); `None` when Windows gives no counters for it.
fn counters(n: u32) -> Option<[u64; 2]> {
    with_drive(n, |h| {
        let mut b = [0u8; 88];
        ioctl(h, DISK_PERFORMANCE, &[], &mut b).then(|| win::perf_bytes(&b)).flatten()
    })
    .flatten()
}

/// The benchmark's file. Windows deletes it when its last handle closes, however Cinder ends; a power cut or a
/// drive that is unplugged mid-run can leave it, and the marker names it until it's known to be gone.
struct File {
    /// The first handle, the delete-on-close one; `None` only while this is being made or dropped.
    file: Option<fs::File>,
    path: PathBuf,
    dir: PathBuf,
    marker: PathBuf,
    drive: u32,
    notes: Vec<Note>,
}

impl Target for File {
    fn handle(&self) -> Result<Box<dyn Handle>, String> {
        // (sharing everything, deleting included, which a delete-on-close file asks of every later handle)
        match fs::OpenOptions::new().read(true).write(true).share_mode(7).custom_flags(win::DIRECT).open(&self.path) {
            Ok(f) => Ok(Box::new(f)),
            Err(e) => Err(format!("Couldn't open the temporary file once more: {e}.")),
        }
    }

    fn counters(&self) -> Option<[u64; 2]> {
        counters(self.drive)
    }

    fn notes(&self) -> Vec<Note> {
        self.notes.clone()
    }
}

impl Drop for File {
    fn drop(&mut self) {
        // closing the last handle deletes the file; then the note that named it, and the folder if it's the one
        // Cinder makes for this (it only goes when empty). Not when the file can't be seen to be gone (the drive
        // was unplugged, or another program still holds the file): the note is what gets it removed later
        self.file.take();
        if !crate::bench::gone(&self.path) {
            return;
        }
        let _ = crate::bench::mark(&self.marker, &self.path, false);
        if self.dir.file_name().is_some_and(|n| n == win::FOLDER) {
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

/// Makes the benchmark's file of `size` bytes on `v`, which the user picked as a volume on the drive `disk`
/// ("Drive N"). `Err` says why it can't be done, in words for the page.
pub fn open(v: &Volume, disk: &str, size: u64) -> Result<Box<dyn Target>, String> {
    let root = win::letter(&v.label).ok_or(CHANGED)?;
    // as things are now, not as they were when the page looked
    let now = volume(&root);
    if let Some(why) = now.refused {
        return Err(why);
    }
    crate::bench::room(size, Some((now.free, now.total)))?;
    let drive: u32 = disk.strip_prefix("Drive ").and_then(|n| n.parse().ok()).filter(|_| now.disks.iter().any(|d| d == disk)).ok_or(CHANGED)?;
    let denied = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::PermissionDenied => format!("Windows doesn't let this user create files on {root}, and Cinder doesn't ask for administrator rights."),
        _ => format!("Couldn't create the temporary file: {e}."),
    };
    let mut target = File { file: None, path: v.dir.join(crate::bench::file_name()), dir: v.dir.clone(), marker: crate::settings::bench_marker_path(), drive, notes: Vec::new() };
    // (from here on, dropping `target` takes the folder and the note away again)
    fs::create_dir_all(&target.dir).map_err(denied)?;
    crate::bench::mark(&target.marker, &target.path, true).map_err(|e| format!("Couldn't note the temporary file for cleaning up ({e}), so the benchmark wasn't started."))?;
    let file = fs::OpenOptions::new().read(true).write(true).create_new(true).access_mode(win::ACCESS).custom_flags(win::DIRECT | win::DELETE_ON_CLOSE).open(&target.path).map_err(denied)?;
    // a compressed folder hands compression down to a new file: off (COMPRESSION_FORMAT_NONE), while it's empty
    let _ = ioctl(file.as_raw_handle() as _, SET_COMPRESSION, &0u16.to_le_bytes(), &mut []);
    // FILE_ATTRIBUTE_COMPRESSED and FILE_ATTRIBUTE_ENCRYPTED (the folder's own encryption; BitLocker doesn't show here)
    let attrs = file.metadata().map_or(0, |m| m.file_attributes());
    target.notes.extend((attrs & 0x800 != 0).then_some(Note::Compressed));
    target.notes.extend((attrs & 0x4000 != 0).then_some(Note::Encrypted));
    // all its room up front: a full volume is found now (ERROR_DISK_FULL), not halfway through
    file.set_len(size).map_err(|e| if e.raw_os_error() == Some(112) { "There isn't enough free space for the temporary file.".to_string() } else { format!("Couldn't make room for the temporary file: {e}.") })?;
    target.file = Some(file);
    // one more handle must be possible before anything is measured
    target.handle()?;
    Ok(Box::new(target))
}
