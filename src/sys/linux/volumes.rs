//! Linux's side of the drive benchmark: which filesystems lie on a drive (through the mount table and /sys/block,
//! down through encryption, LVM and RAID layers), which of them can be benchmarked (network, FUSE, memory and
//! read-only ones are refused), their free space, the temporary file itself (unlinked as soon as it's made, except
//! on FAT, exFAT and NTFS, where it sits in a folder of Cinder's own; then reopened past the cache), and the drive's
//! own byte counters. Nothing here needs root, and looking writes nothing.

use super::{rd, sys};
use crate::bench::{Handle, Note, Target, Volume};
use crate::format::{kernel_names, unescape};
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const SIMULATED: &str = "This is a simulated PC: its drives aren't real, so there's nothing to benchmark.";
const READ_ONLY: &str = "It's mounted read-only, and the benchmark needs to write a temporary file.";
const CHANGED: &str = "What's mounted there has changed since you picked it. Pick the filesystem again.";
const NO_DIRECT: &str = "This filesystem doesn't allow reads and writes that go past the system's cache, so the drive's own speed can't be measured on it.";

/// One line of /proc/self/mountinfo: "36 35 98:0 /root /mnt/point rw,… shared:1 - ext4 /dev/sda1 rw".
#[derive(Clone)]
struct Mount {
    /// The filesystem's device number ("259:8"): the same for every mount of one filesystem.
    dev: String,
    /// The folder of the filesystem that is mounted; "/" is all of it.
    root: String,
    point: String,
    ro: bool,
    fs: String,
    /// The kernel names its source refers to; none for anything that isn't a block device.
    names: Vec<String>,
}

fn mounts(mountinfo: &str) -> Vec<Mount> {
    mountinfo
        .lines()
        .filter_map(|l| {
            let (a, b) = l.split_once(" - ")?;
            let a: Vec<&str> = a.split(' ').collect();
            let mut b = b.split(' ');
            let (fs, source, sup) = (b.next()?, b.next()?, b.next().unwrap_or(""));
            // read-only as mounted here, or the whole filesystem
            let ro = a.get(5)?.split(',').chain(sup.split(',')).any(|o| o == "ro");
            Some(Mount { dev: a.get(2)?.to_string(), root: unescape(a.get(3)?), point: unescape(a.get(4)?), ro, fs: fs.to_string(), names: kernel_names(&unescape(source)) })
        })
        .collect()
}

/// The mount a path is on: the longest mount point above it (the later one when two stack on one folder).
fn holder<'a>(ms: &'a [Mount], p: &Path) -> Option<&'a Mount> {
    ms.iter().filter(|m| p.starts_with(&m.point)).max_by_key(|m| m.point.len())
}

/// Why a filesystem of this kind can't be benchmarked, if it can't: what stands between the file and a drive
/// would be measured instead of the drive.
fn refusal(fs: &str) -> Option<&'static str> {
    match fs {
        "nfs" | "nfs4" | "cifs" | "smb3" | "smbfs" | "9p" | "afs" | "ceph" | "glusterfs" | "lustre" | "ncpfs" | "virtiofs" => Some("It's a network or shared folder: a benchmark would measure the network and the other computer, not a drive in this PC."),
        // (ntfs-3g and exfat-fuse mount as "fuseblk", sshfs and the desktop's document portal as "fuse.…")
        f if f.starts_with("fuse") => Some("A helper program handles this filesystem (FUSE) and sits between the benchmark and the drive, so the figures wouldn't be the drive's."),
        "tmpfs" | "ramfs" | "devtmpfs" | "hugetlbfs" => Some("It lives in memory, so there's no drive to measure."),
        "squashfs" | "iso9660" | "udf" | "erofs" | "cramfs" | "romfs" => Some("This kind of filesystem is read-only, and the benchmark needs to write a temporary file."),
        _ => None,
    }
}

/// Why this mount can't be benchmarked, if it can't.
fn refused(m: &Mount) -> Option<&'static str> {
    refusal(&m.fs).or(m.ro.then_some(READ_ONLY))
}

fn names_in(dir: PathBuf) -> Vec<String> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

/// The whole drives (as /sys/block names them) that the block device `name` lies on, into `out`: a partition's
/// drive, and through device-mapper and RAID layers down to theirs. `crypt` is set when a layer is LUKS encryption.
fn disks_under(root: &Path, name: &str, crypt: &mut bool, out: &mut Vec<String>, depth: u8) {
    let block = root.join("sys/block");
    // a partition is a folder inside its drive's
    let whole = names_in(block.clone()).into_iter().find(|d| d != name && block.join(d).join(name).join("partition").exists()).unwrap_or_else(|| name.to_string());
    let dir = block.join(&whole);
    // (layers that go round in a circle don't exist; a tree that says so is only read so far)
    if depth > 8 || !dir.is_dir() {
        return;
    }
    if rd(dir.join("dm/uuid")).is_some_and(|u| u.starts_with("CRYPT-")) {
        *crypt = true;
    }
    let below = names_in(dir.join("slaves"));
    if below.is_empty() && !out.contains(&whole) {
        out.push(whole);
    }
    below.iter().for_each(|b| disks_under(root, b, crypt, out, depth + 1));
}

/// Every device of the Btrfs filesystem `name` belongs to: its mount line names only one of them.
fn btrfs_members(root: &Path, name: &str) -> Vec<String> {
    let all = root.join("sys/fs/btrfs");
    names_in(all.clone()).into_iter().map(|id| names_in(all.join(id).join("devices"))).find(|members| members.iter().any(|m| m == name)).unwrap_or_else(|| vec![name.to_string()])
}

/// A mounted filesystem and the drives under it.
struct Found {
    mount: Mount,
    disks: Vec<String>,
    crypt: bool,
}

/// The whole drives under the filesystem mounted at `m`, and whether one of them is reached through LUKS encryption.
fn drives_of(root: &Path, m: &Mount) -> (Vec<String>, bool) {
    let names: Vec<String> = if m.fs == "btrfs" { m.names.iter().flat_map(|n| btrfs_members(root, n)).collect() } else { m.names.clone() };
    let (mut disks, mut crypt) = (Vec::new(), false);
    names.iter().for_each(|n| disks_under(root, n, &mut crypt, &mut disks, 0));
    disks.sort();
    (disks, crypt)
}

/// The drive (its kernel name, as `Info::disks` names it: "nvme0n1") that holds `path`, when that can be told: the
/// one drive its filesystem lies on, straight or through encryption or LVM. `None` for a network folder, a
/// filesystem across several drives, or anything else that isn't one drive.
pub fn drive_of(path: &Path) -> Option<String> {
    let ms = mounts(&String::from_utf8_lossy(&fs::read(sys("/proc/self/mountinfo")).ok()?));
    let mut disks = drives_of(super::root(), holder(&ms, path)?).0;
    if disks.len() == 1 { disks.pop() } else { None }
}

/// Every mounted filesystem that lies on block devices, once each: a bind mount, a Btrfs subvolume or a second mount
/// of the same filesystem shares its device number. The mount kept is a writable one if there is one (a system with
/// a read-only root still has its home folder on the same Btrfs), and of those the one of the whole filesystem.
fn found(root: &Path, ms: &[Mount]) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for m in ms.iter().filter(|m| !m.names.is_empty()) {
        if let Some(seen) = out.iter_mut().find(|f| f.mount.dev == m.dev) {
            if (!m.ro, m.root == "/") > (!seen.mount.ro, seen.mount.root == "/") {
                seen.mount = m.clone();
            }
            continue;
        }
        let (disks, crypt) = drives_of(root, m);
        if !disks.is_empty() {
            out.push(Found { mount: m.clone(), disks, crypt });
        }
    }
    out
}

/// Where on the filesystem `m` the temporary file could go, best first: each of `cands` (the user's cache folder,
/// /var/tmp) that is on it, then its mount point unless something else is mounted over that.
fn places(ms: &[Mount], m: &Mount, cands: &[PathBuf]) -> Vec<PathBuf> {
    cands.iter().cloned().chain([PathBuf::from(&m.point)]).filter(|p| holder(ms, p).is_some_and(|h| h.dev == m.dev)).collect()
}

fn c_path(p: &Path) -> Option<std::ffi::CString> {
    std::ffi::CString::new(p.as_os_str().as_bytes()).ok()
}

/// Whether this user may make a file in the folder. Asking writes nothing.
fn writable(dir: &Path) -> bool {
    // SAFETY: a NUL-terminated path
    c_path(dir).is_some_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) } == 0)
}

/// Bytes this user may still fill (root's reserve left out), and the filesystem's size.
fn space(point: &Path) -> Option<(u64, u64)> {
    let c = c_path(point)?;
    // SAFETY: statvfs fills the zeroed struct it's given
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    Some(((s.f_bavail as u64).saturating_mul(s.f_frsize as u64), (s.f_blocks as u64).saturating_mul(s.f_frsize as u64)))
}

fn volume(ms: &[Mount], f: &Found, cands: &[PathBuf]) -> Volume {
    let m = &f.mount;
    let sized = space(Path::new(&m.point));
    let refused = refused(m).or(sized.is_none().then_some("Its free space couldn't be read.")).map(String::from);
    let dir = places(ms, m, cands).into_iter().find(|p| writable(p));
    let (free, total) = sized.unwrap_or_default();
    Volume {
        // where the file really goes: another mount of the same filesystem may be the one with the folder
        label: dir.as_ref().and_then(|d| holder(ms, d)).unwrap_or(m).point.clone(),
        fs: m.fs.clone(),
        restricted: refused.is_none() && dir.is_none(),
        dir: dir.unwrap_or_else(|| PathBuf::from(&m.point)),
        free,
        total,
        refused,
        disks: f.disks.clone(),
        notes: if f.crypt { vec![Note::Encrypted] } else { Vec::new() },
    }
}

/// With a simulated PC the drives on screen aren't the ones a file would land on.
fn simulated() -> bool {
    std::env::var_os("CINDER_FAKE_ROOT").is_some()
}

/// (Lossy: one odd byte in a mount point mustn't empty the whole table.)
fn mountinfo() -> String {
    String::from_utf8_lossy(&fs::read("/proc/self/mountinfo").unwrap_or_default()).into_owned()
}

/// The mounted filesystems on each of `disks` (`Disk::name`), the ones that can be benchmarked first. Reads only.
pub fn scan(disks: &[String]) -> Vec<(String, Vec<Volume>)> {
    if simulated() {
        return disks.iter().map(|d| (d.clone(), vec![Volume { label: "Simulated PC".into(), refused: Some(SIMULATED.into()), ..Default::default() }])).collect();
    }
    let ms = mounts(&mountinfo());
    let all = found(Path::new("/"), &ms);
    let cands: Vec<PathBuf> = dirs::cache_dir().into_iter().chain([PathBuf::from("/var/tmp")]).filter_map(|p| fs::canonicalize(p).ok()).collect();
    // (each filesystem asked once, though several drives may share one)
    let vols: Vec<Volume> = all.iter().map(|f| volume(&ms, f, &cands)).collect();
    disks
        .iter()
        .map(|d| {
            let mut mine: Vec<Volume> = all.iter().zip(&vols).filter(|(f, _)| f.disks.contains(d)).map(|(_, v)| v.clone()).collect();
            mine.sort_by_key(|v| (v.refused.is_some(), v.restricted));
            (d.clone(), mine)
        })
        .collect()
}

/// The volume a folder is on and the first drive under it, with the folder itself as the place for the file: for
/// the live test, which runs in a throwaway folder.
#[cfg(test)]
pub fn volume_at(dir: &Path) -> Option<(String, Volume)> {
    let ms = mounts(&mountinfo());
    let here = fs::canonicalize(dir).ok()?;
    let all = found(Path::new("/"), &ms);
    let f = all.iter().find(|f| holder(&ms, &here).is_some_and(|m| m.dev == f.mount.dev))?;
    Some((f.disks[0].clone(), volume(&ms, f, &[here])))
}

/// The bytes a drive has read and written since boot, from its stat file under `blocks` (/sys/block). A sector there
/// is 512 bytes whatever the drive's own are.
fn drive_bytes(blocks: &Path, disk: &str) -> Option<[u64; 2]> {
    super::read_stat(blocks, disk).map(|f| [f[2].saturating_mul(512), f[6].saturating_mul(512)])
}

/// Btrfs: turns copy-on-write (and with it compression) off for this still-empty file, so a write lands in place
/// as on any other filesystem. False when that couldn't be done.
fn no_cow(file: &fs::File) -> bool {
    // FS_IOC_GETFLAGS, FS_IOC_SETFLAGS and FS_NOCOW_FL
    const GET: u64 = 0x8008_6601;
    const SET: u64 = 0x4008_6602;
    let mut flags: libc::c_long = 0;
    // SAFETY: both calls read or fill the one number they're given
    unsafe {
        libc::ioctl(file.as_raw_fd(), GET as _, &mut flags as *mut libc::c_long) == 0 && {
            flags |= 0x0080_0000;
            libc::ioctl(file.as_raw_fd(), SET as _, &flags as *const libc::c_long) == 0
        }
    }
}

/// Filesystems that keep no list of the files that have lost their name while still open (FAT, exFAT, NTFS): after
/// a power cut or an unplugged drive, such a file's space would stay taken with nothing left to delete.
fn forgets_nameless(fs: &str) -> bool {
    matches!(fs, "vfat" | "msdos" | "exfat" | "ntfs3")
}

/// Gives the file all its room up front on the filesystem `fs`, so a full one is found now and not halfway through.
/// Nothing is written for it: filling the file is the one time its size is written to the drive.
fn reserve(file: &fs::File, size: u64, fs: &str) -> Result<(), String> {
    // FAT can only give a file its full length by writing zeros over all of it, which filling it would then write
    // a second time: there the clusters are set aside and the length is left to grow as the file is filled
    let mode = if matches!(fs, "vfat" | "msdos") { libc::FALLOC_FL_KEEP_SIZE } else { 0 };
    // SAFETY: plain numbers
    if unsafe { libc::fallocate(file.as_raw_fd(), mode, 0, size as libc::off_t) } == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::ENOSPC) | Some(libc::EDQUOT) => Err("There isn't enough free space for the temporary file.".into()),
        // a filesystem that can't set room aside (exFAT): the file grows as it's filled instead. (Not by setting
        // its length, which such a filesystem does by writing zeros; the free space was checked a moment ago)
        Some(libc::EOPNOTSUPP) => Ok(()),
        _ => Err(format!("Couldn't make room for the temporary file: {e}.")),
    }
}

/// The benchmark's file: without a name from the moment it's made, so it's gone when Cinder lets go of it, however
/// Cinder ends. Except where a power cut or an unplugged drive would leave a nameless file's space taken with
/// nothing to delete (`forgets_nameless`): there it keeps its name, and the marker that names it, until it's dropped.
/// It then sits in a folder of Cinder's own (`bench::win::FOLDER`): a mount folder whose drive isn't mounted is
/// there and empty, and without that folder in it, it isn't taken for the drive with the file gone.
struct File {
    file: fs::File,
    disk: String,
    notes: Vec<Note>,
    /// The file's name and the marker, where the file keeps its name while it's used.
    named: Option<(PathBuf, PathBuf)>,
}

impl Drop for File {
    fn drop(&mut self) {
        if let Some((path, marker)) = &self.named {
            let _ = fs::remove_file(path);
            // The note goes only once the file is seen to be gone and the drive itself has the removal: a drive
            // pulled a moment ago still takes it, in memory only, and has the file when it's back.
            let Some(dir) = path.parent() else { return };
            if fs::File::open(dir).and_then(|d| d.sync_all()).is_ok() && crate::bench::gone(path) {
                let _ = crate::bench::mark(marker, path, false);
            }
            // (the folder made for the file; it only goes when empty)
            let _ = fs::remove_dir(dir);
        }
    }
}

impl Target for File {
    fn handle(&self) -> Result<Box<dyn Handle>, String> {
        // the file has no name to open it by: /proc/self/fd/N opens it anew, with a position and flags of its own
        let again = fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_DIRECT).open(format!("/proc/self/fd/{}", self.file.as_raw_fd()));
        match again {
            Ok(f) => Ok(Box::new(f)),
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => Err(NO_DIRECT.into()),
            Err(e) => Err(format!("Couldn't open the temporary file for reads and writes past the cache: {e}.")),
        }
    }

    fn counters(&self) -> Option<[u64; 2]> {
        drive_bytes(&sys("/sys/block"), &self.disk)
    }

    fn notes(&self) -> Vec<Note> {
        self.notes.clone()
    }
}

/// Makes the benchmark's file of `size` bytes on `v`, which the user picked as a filesystem on the drive `disk`.
/// `Err` says why it can't be done, in words for the page.
pub fn open(v: &Volume, disk: &str, size: u64) -> Result<Box<dyn Target>, String> {
    if simulated() {
        return Err(SIMULATED.into());
    }
    // as things are now, not as they were when the page looked: something else may be mounted there since
    let ms = mounts(&mountinfo());
    let here = fs::canonicalize(&v.dir).map_err(|e| format!("The folder for the temporary file can't be reached: {e}."))?;
    let m = holder(&ms, &here).ok_or(CHANGED)?;
    if let Some(why) = refused(m) {
        return Err(why.into());
    }
    if !found(Path::new("/"), &ms).iter().any(|f| f.mount.dev == m.dev && f.disks.iter().any(|d| d == disk)) {
        return Err(CHANGED.into());
    }
    crate::bench::room(size, space(&here))?;
    let named = forgets_nameless(&m.fs);
    let dir = if named { here.join(crate::bench::win::FOLDER) } else { here.clone() };
    let (path, marker) = (dir.join(crate::bench::file_name()), crate::settings::bench_marker_path());
    let denied = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::PermissionDenied => format!("Cinder may not write to {} as this user, and it doesn't ask for more rights.", v.label),
        _ => format!("Couldn't create the temporary file: {e}."),
    };
    // (a start that fails takes the folder away again; it only goes when empty)
    let tidy = || {
        if named {
            let _ = fs::remove_dir(&dir);
        }
    };
    if named {
        fs::create_dir_all(&dir).map_err(denied)?;
        // (onto the drive before the file is: after a power cut the folder is then there to look into)
        let _ = fs::File::open(&here).and_then(|d| d.sync_all());
    }
    // the file has a name for an instant (for the whole run where `forgets_nameless`); a kill or a power cut
    // meanwhile is cleaned up from this note at the next start
    crate::bench::mark(&marker, &path, true).map_err(|e| {
        tidy();
        format!("Couldn't note the temporary file for cleaning up ({e}), so the benchmark wasn't started.")
    })?;
    let file = fs::OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path).map_err(|e| {
        // (unless a file an earlier run left is in the way: the note is what gets that one removed)
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            let _ = crate::bench::mark(&marker, &path, false);
        }
        tidy();
        denied(e)
    })?;
    // (from here on, dropping `target` takes a file that keeps its name away again, with its folder and its note)
    let mut target = File { file, disk: disk.to_string(), notes: Vec::new(), named: named.then(|| (path.clone(), marker.clone())) };
    if target.named.is_none() {
        // (the note stays if the name couldn't be taken away, so the next start removes the file)
        fs::remove_file(&path).map_err(|e| format!("Couldn't take the temporary file's name away ({e}), so the benchmark wasn't started."))?;
        let _ = crate::bench::mark(&marker, &path, false);
    }
    if m.fs == "btrfs" && !no_cow(&target.file) {
        target.notes.push(Note::Cow);
    }
    reserve(&target.file, size, &m.fs)?;
    // reads and writes past the cache must be possible before anything is measured
    target.handle()?;
    Ok(Box::new(target))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up PC's mount table: an encrypted home with a bind mount of one of its folders, a Btrfs across two
    /// drives with a space in its name, an LVM volume across two drives, and what isn't a drive at all.
    const MOUNTS: &str = "\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
30 22 0:25 / /tmp rw,nosuid shared:5 - tmpfs tmpfs rw
32 22 253:0 /alex/.steam /var/lib/example rw shared:7 - ext4 /dev/dm-0 rw
31 22 253:0 / /home rw,relatime shared:6 - ext4 /dev/dm-0 rw
33 22 8:1 / /run/media/alex/Example\\040Games rw,nosuid shared:8 - btrfs /dev/sda1 rw,ssd
34 22 0:40 / /mnt/share rw - nfs4 server:/export rw
35 22 0:41 / /run/user/1000/doc rw - fuse.portal portal rw
36 22 8:33 / /mnt/windows rw - fuseblk /dev/sdc1 rw
37 22 8:49 / /mnt/disc ro,relatime - iso9660 /dev/sdd1 ro
38 22 0:50 / /efi rw - autofs systemd-1 rw
39 38 259:1 / /efi rw - vfat /dev/nvme0n1p1 rw
40 22 253:1 / /data rw,relatime - xfs /dev/dm-1 ro,noquota
garbage";

    /// The made-up PC's /sys: drives with partitions, the encrypted layer under /home, the LVM volume's two parts,
    /// and the Btrfs filesystem's two members.
    fn tree(name: &str) -> PathBuf {
        let root = std::path::absolute(crate::settings::home().join(format!("bench-sys-{name}-{}", std::process::id()))).unwrap();
        let _ = fs::remove_dir_all(&root);
        let put = |p: &str, text: &str| {
            let p = root.join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        for (disk, parts) in [("nvme0n1", &["nvme0n1p1", "nvme0n1p2", "nvme0n1p3"][..]), ("nvme1n1", &["nvme1n1p1"]), ("sda", &["sda1"]), ("sdb", &["sdb1"]), ("sdc", &["sdc1"]), ("sdd", &["sdd1"]), ("sde", &["sde1"])] {
            put(&format!("sys/block/{disk}/stat"), "  100 0 2048 5 200 0 4096 7 0 9 12 0 0 0 0 0 0\n");
            parts.iter().for_each(|p| put(&format!("sys/block/{disk}/{p}/partition"), "1\n"));
        }
        put("sys/block/dm-0/dm/uuid", "CRYPT-LUKS2-0123456789abcdef-example\n");
        put("sys/block/dm-0/slaves/nvme1n1p1/dev", "259:5\n");
        put("sys/block/dm-1/dm/uuid", "LVM-example\n");
        put("sys/block/dm-1/slaves/nvme0n1p3/dev", "259:3\n");
        put("sys/block/dm-1/slaves/sde1/dev", "8:65\n");
        put("sys/fs/btrfs/01234567-89ab-cdef-0123-456789abcdef/devices/sda1/dev", "8:1\n");
        put("sys/fs/btrfs/01234567-89ab-cdef-0123-456789abcdef/devices/sdb1/dev", "8:17\n");
        root
    }

    #[test]
    fn the_mount_table_gives_each_filesystem_its_drives() {
        let (root, ms) = (tree("found"), mounts(MOUNTS));
        assert_eq!(ms.len(), 12, "the line that isn't one is skipped");
        let all = found(&root, &ms);
        let seen: Vec<(&str, &str, Vec<&str>, bool)> = all.iter().map(|f| (f.mount.point.as_str(), f.mount.fs.as_str(), f.disks.iter().map(String::as_str).collect(), f.crypt)).collect();
        assert_eq!(seen, [
            ("/", "ext4", vec!["nvme0n1"], false),
            // the encrypted home, once: the mount of the whole filesystem, not the bind mount of a folder in it
            ("/home", "ext4", vec!["nvme1n1"], true),
            // a Btrfs names one device and lies on two; the space in its name is read back
            ("/run/media/alex/Example Games", "btrfs", vec!["sda", "sdb"], false),
            ("/mnt/windows", "fuseblk", vec!["sdc"], false),
            ("/mnt/disc", "iso9660", vec!["sdd"], false),
            // the automount trigger at /efi is no filesystem; what it mounted is
            ("/efi", "vfat", vec!["nvme0n1"], false),
            // an LVM volume across two drives
            ("/data", "xfs", vec!["nvme0n1", "sde"], false),
        ]);
        // which of them can be benchmarked, and why not
        let why = |point: &str| refused(&all.iter().find(|f| f.mount.point == point).unwrap().mount);
        assert_eq!((why("/"), why("/home"), why("/efi")), (None, None, None));
        assert!(why("/mnt/windows").unwrap().contains("FUSE") && why("/mnt/disc").unwrap().contains("read-only"));
        // mounted writable on a filesystem that is itself read-only
        assert_eq!(why("/data"), Some(READ_ONLY));
        // a drive that isn't there, and a tree that isn't there, give nothing rather than a guess
        let (mut out, mut crypt) = (Vec::new(), false);
        disks_under(&root, "sdz1", &mut crypt, &mut out, 0);
        assert!(out.is_empty() && !crypt && found(Path::new("/nonexistent-cinder-root"), &ms).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_temporary_file_goes_where_the_filesystem_really_is() {
        let ms = mounts(MOUNTS);
        let at = |point: &str| ms.iter().rfind(|m| m.point == point).unwrap();
        let on = |p: &str| holder(&ms, Path::new(p)).map(|m| (m.point.as_str(), m.fs.as_str()));
        assert_eq!(on("/home/alex/.cache"), Some(("/home", "ext4")));
        assert_eq!(on("/tmp/x"), Some(("/tmp", "tmpfs")));
        // two mounts on one folder: the later one is what's there
        assert_eq!(on("/efi/EFI"), Some(("/efi", "vfat")));
        assert_eq!(on("/homework"), Some(("/", "ext4")));
        let cands = [PathBuf::from("/home/alex/.cache"), PathBuf::from("/var/tmp")];
        let p = |point: &str| places(&ms, at(point), &cands).iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
        // the user's cache folder on the home filesystem, /var/tmp on the system's, else the mount point itself
        assert_eq!(p("/home"), ["/home/alex/.cache", "/home"]);
        assert_eq!(p("/"), ["/var/tmp", "/"]);
        assert_eq!(p("/data"), ["/data"]);
        // a bind mount of the same filesystem counts as that filesystem
        assert_eq!(places(&ms, at("/home"), &[PathBuf::from("/var/lib/example/x")]).len(), 2);
    }

    #[test]
    fn filesystems_that_arent_a_local_drive_are_refused_with_the_reason() {
        for fs in ["ext4", "xfs", "btrfs", "f2fs", "vfat", "exfat", "ntfs3", "bcachefs", "zfs"] {
            assert_eq!(refusal(fs), None, "{fs}");
        }
        for (fs, word) in [("nfs4", "network"), ("cifs", "network"), ("9p", "network"), ("fuseblk", "FUSE"), ("fuse.sshfs", "FUSE"), ("fuse", "FUSE"), ("tmpfs", "memory"), ("ramfs", "memory"), ("squashfs", "read-only"), ("iso9660", "read-only")] {
            assert!(refusal(fs).is_some_and(|why| why.contains(word)), "{fs}");
        }
    }

    #[test]
    fn room_is_set_aside_without_writing_the_file_twice() {
        let dir = std::path::absolute(crate::settings::home().join(format!("bench-reserve-{}", std::process::id()))).unwrap();
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let new = |name: &str| fs::OpenOptions::new().read(true).write(true).create_new(true).open(dir.join(name)).unwrap();
        // as on FAT: the room is set aside and the file stays empty, so filling it is the only write. (Its length
        // set up front is what FAT writes zeros for.)
        let f = new("fat");
        reserve(&f, 1 << 20, "vfat").unwrap();
        assert_eq!(f.metadata().unwrap().len(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_keeps_its_name_goes_with_its_note() {
        let dir = std::path::absolute(crate::settings::home().join(format!("bench-named-{}", std::process::id()))).unwrap();
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let new = |name: &str| fs::OpenOptions::new().read(true).write(true).create_new(true).open(dir.join(name)).unwrap();
        assert_eq!(["vfat", "msdos", "exfat", "ntfs3", "ext4", "btrfs", "xfs", "f2fs"].map(forgets_nameless), [true, true, true, true, false, false, false, false]);
        // it goes when the benchmark lets go of it, and its folder and its note with it; one whose folder can't be
        // looked into any more (the drive was unplugged) stays noted
        let folder = crate::bench::win::FOLDER;
        let (kept, away, marker) = (dir.join(folder).join("cinder-benchmark-1.tmp"), dir.join("unplugged").join(folder).join("cinder-benchmark-2.tmp"), dir.join("benchmark-running"));
        // (the drive's mount folder is still there, empty: it was mounted by hand)
        fs::create_dir_all(dir.join("unplugged")).unwrap();
        // and so does one whose removal the drive itself can't be seen to have: its folder can't be opened to ask
        let unsure = dir.join("unsure").join(folder).join("cinder-benchmark-3.tmp");
        for path in [&kept, &away, &unsure] {
            crate::bench::mark(&marker, path, true).unwrap();
        }
        let target = |path: &Path| File { file: new(&format!("held-{}", path.file_name().unwrap().to_string_lossy())), disk: "sda".into(), notes: Vec::new(), named: Some((path.to_path_buf(), marker.clone())) };
        for path in [&kept, &unsure] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"x").unwrap();
        }
        // (files may be removed from it and it may not be opened: as near as a test gets to a drive that takes a
        // removal it can no longer write down. An administrator may open it all the same.)
        fs::set_permissions(unsure.parent().unwrap(), std::os::unix::fs::PermissionsExt::from_mode(0o300)).unwrap();
        let asked = fs::File::open(unsure.parent().unwrap()).is_err();
        for path in [&kept, &away, &unsure] {
            drop(target(path));
        }
        assert!(!kept.exists() && !kept.parent().unwrap().exists() && !unsure.exists());
        let noted = if asked { format!("{}\n{}", away.display(), unsure.display()) } else { away.display().to_string() };
        assert_eq!(fs::read_to_string(&marker).unwrap(), noted);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_drives_counters_come_from_its_stat_line() {
        let root = tree("counters");
        let blocks = root.join("sys/block");
        // sectors read 2048, sectors written 4096: 512 bytes each
        assert_eq!(drive_bytes(&blocks, "sda"), Some([2048 * 512, 4096 * 512]));
        // a kernel line cut short, or not numbers: no counter, never a zero
        for damaged in ["100 0 2048 5 200 0", "a b c d e f g h", ""] {
            fs::write(blocks.join("sdb/stat"), damaged).unwrap();
            assert_eq!(drive_bytes(&blocks, "sdb"), None, "{damaged:?}");
        }
        // told not to count, its numbers stand still: a test then can't be checked, and isn't taken for a cached one
        fs::create_dir_all(blocks.join("sda/queue")).unwrap();
        fs::write(blocks.join("sda/queue/iostats"), "0\n").unwrap();
        assert_eq!(drive_bytes(&blocks, "sda"), None);
        let _ = fs::remove_dir_all(&root);
    }

    /// Subvolumes of one Btrfs: MicroOS mounts its root read-only and /home writable; Fedora Atomic's first mount is
    /// /etc and one of the others is read-only.
    #[test]
    fn a_btrfs_with_a_read_only_root_can_be_benchmarked() {
        let root = tree("subvolumes");
        let micro = "22 1 0:30 /@/.snapshots/1/snapshot / ro,relatime - btrfs /dev/sdc1 rw,ssd\n40 22 0:30 /@/home /home rw,relatime - btrfs /dev/sdc1 rw,ssd\n";
        let atomic = "22 1 0:30 /root/deploy/etc /etc rw,relatime - btrfs /dev/sdc1 rw\n23 1 0:30 /root /sysroot ro,relatime - btrfs /dev/sdc1 rw\n40 1 0:30 /home /var/home rw,relatime - btrfs /dev/sdc1 rw\n";
        // (and a writable subvolume listed before a read-only mount of the whole filesystem)
        let top = "22 1 0:30 /@home /home rw,relatime - btrfs /dev/sdc1 rw\n23 1 0:30 / /mnt/all ro,relatime - btrfs /dev/sdc1 rw\n";
        for (table, kept) in [(micro, "/home"), (atomic, "/etc"), (top, "/home")] {
            let ms = mounts(table);
            let all = found(&root, &ms);
            assert_eq!(all.iter().map(|f| (f.mount.point.as_str(), refused(&f.mount))).collect::<Vec<_>>(), [(kept, None)]);
        }
        // with nothing writable it's still refused
        assert_eq!(refused(&found(&root, &mounts(&micro.replace("rw,relatime", "ro,relatime")))[0].mount), Some(READ_ONLY));
        // the picker names the mount the file goes on, not the one the filesystem was first seen at
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let ms = mounts(&atomic.replace("/var/home", home.to_str().unwrap()));
        let v = volume(&ms, &found(&root, &ms)[0], std::slice::from_ref(&home));
        assert_eq!((v.label.as_str(), &v.dir), (home.to_str().unwrap(), &home));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_games_folder_names_its_drive() {
        let root: &'static Path = Box::leak(tree("gamedrive").into_boxed_path());
        super::super::TEST_ROOT.set(Some(root));
        let of = |p: &str| drive_of(Path::new(p));
        assert_eq!(of("/usr/games/example"), None, "no mount table");
        fs::create_dir_all(root.join("proc/self")).unwrap();
        // one mount point with a name that isn't UTF-8 (0xFF) must not hide the others
        let more = b"50 22 8:33 / /mnt/old\xFFstick rw - vfat /dev/sdc1 rw\n\
            60 22 8:33 / /mnt/two rw - ext4 /dev/sda1 rw\n\
            61 22 8:34 / /mnt/two rw - ext4 /dev/sdc1 rw\n\
            62 22 0:51 / /mnt/one rw - btrfs /dev/sde1 rw\n";
        fs::write(root.join("proc/self/mountinfo"), [MOUNTS.as_bytes(), b"\n", &more[..]].concat()).unwrap();
        assert_eq!(of("/usr/games/example").as_deref(), Some("nvme0n1"));
        assert_eq!(of("/home/alex/.steam/steamapps/common/Example").as_deref(), Some("nvme1n1"), "through the encryption layer");
        assert_eq!(of("/mnt/two/Example").as_deref(), Some("sdc"), "a later mount covers the one under it");
        assert_eq!(of("/mnt/one/Example").as_deref(), Some("sde"), "a Btrfs on one drive");
        assert_eq!(of("/run/media/alex/Example Games/Example"), None, "a Btrfs across two drives, whose mount line names one");
        assert_eq!(of("/data/Example"), None, "an LVM volume across two drives");
        assert_eq!((of("/tmp/x"), of("/mnt/share/Example"), of("relative/path")), (None, None, None), "in memory, on the network, nowhere");
        super::super::TEST_ROOT.set(None);
        let _ = fs::remove_dir_all(root);
    }

    /// What the picker would offer on this PC, printed: `cinder-<hash> --ignored this_pcs_filesystems --nocapture`.
    /// Reads only.
    #[test]
    #[ignore]
    fn this_pcs_filesystems_are_found() {
        let disks: Vec<String> = names_in(PathBuf::from("/sys/block")).into_iter().filter(|d| !d.starts_with("loop") && !d.starts_with("zram") && !d.starts_with("ram")).collect();
        for (disk, vols) in scan(&disks) {
            println!("{disk}: {} filesystem(s), counters {:?}", vols.len(), drive_bytes(Path::new("/sys/block"), &disk).map(|c| c.map(|b| b >> 30)));
            for v in vols {
                println!("  {} [{}] free {} of {} GiB, on {:?}, refused {:?}, restricted {}, notes {:?}, file in {}", v.label, v.fs, v.free >> 30, v.total >> 30, v.disks, v.refused, v.restricted, v.notes, v.dir.display());
            }
        }
    }
}
