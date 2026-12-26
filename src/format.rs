//! Formatting a whole drive from the Drives page, and what that page shows about each drive. Cinder never formats
//! anything itself and never as root: on Linux it asks UDisks2 over D-Bus (through busctl), which asks for a password
//! when the system wants one; on Windows it opens Windows' own Format window. Only drives that hold nothing the
//! running system uses are offered.

use crate::sampler::Disk;
use crate::theme::*;
use crate::widgets::*;
use egui::{Margin, RichText, Stroke, Ui};
use egui_phosphor::regular as icon;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The filesystems offered: (shown name, UDisks2's name, GPT partition type, longest label).
/// exFAT goes in a Microsoft basic data partition, the only kind Windows gives a drive letter.
const FS: [(&str, &str, &str, usize); 2] = [
    ("exFAT", "exfat", "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7", 11),
    ("ext4", "ext4", "0fc63daf-8483-4772-8e79-3d69d8477de4", 16),
];

/// What the user types to unlock the erase button.
const WORD: &str = "ERASE";

/// Linux: why a drive the checks allow still can't be formatted.
const NO_UDISKS: &str = "The system's disk service (UDisks2) isn't answering";

/// The drive the confirmation dialog is about, and what the user picks there.
#[derive(Clone, Default)]
pub struct Target {
    /// Linux: the kernel's name ("nvme0n1"); Windows: the drive's one volume ("D:\")
    name: String,
    model: String,
    size_gb: f32,
    /// One line per partition: its label (or name) and "ext4 · /run/media/… · 960 of 1,968 GB used"
    parts: Vec<(String, String)>,
    steam_games: usize,
    /// Linux: UDisks2's name for the new filesystem, its label, and what was typed to confirm
    fs: &'static str,
    label: String,
    typed: String,
    /// When the dialog opened: Linux, the sysfs path, size, serial and WWID; Windows, the drive's number, model and
    /// size and the volume's GUID path. Never shown, only compared before erasing
    id: String,
}

/// What the Drives page shows about a drive beyond `Disk`, read on the worker thread.
#[derive(Clone)]
pub struct Details {
    /// "NVMe SSD", "Hard drive"…; empty when it isn't clear
    pub kind: &'static str,
    /// One line per partition (Windows: per drive letter), as in the dialog
    pub parts: Vec<(String, String)>,
    pub steam_games: usize,
    /// Ok when it may be formatted; otherwise why not, in words for anyone
    pub format: Result<(), &'static str>,
}

/// Every drive's details and which ones may be formatted, worked out on a worker thread every 5 s while the Drives
/// page is open.
#[derive(Default)]
pub struct Drives {
    found: Arc<Mutex<Found>>,
    asked: Option<Instant>,
}

#[derive(Default)]
struct Found {
    /// What UDisks2 can make, asked once; empty hides the feature
    fs: Option<Vec<&'static str>>,
    /// By the drive's name in `Info::disks`
    drives: Vec<(String, Details)>,
}

impl Drives {
    pub fn refresh(&mut self, disks: &[Disk]) {
        // not in the tests, which draw the Drives page: they leave UDisks2 and the real drives alone
        // one worker at a time: it holds the other clone of found until it's done, so a lookup stuck on a dead mount
        // can't pile up threads
        if !cfg!(test) && Arc::strong_count(&self.found) == 1 && self.asked.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            self.asked = Some(Instant::now());
            let found = self.found.clone();
            let names: Vec<String> = disks.iter().map(|d| d.name.clone()).collect();
            std::thread::spawn(move || {
                let fs = found.lock().unwrap().fs.clone(); // not locked while busctl runs: the UI reads it every frame
                #[cfg(target_os = "linux")]
                let (fs, details) = (fs.unwrap_or_else(linux::filesystems), linux::details);
                #[cfg(windows)]
                let (fs, details) = (fs.unwrap_or_default(), win::details);
                let drives = names.iter().map(|n| (n.clone(), details(n))).collect();
                *found.lock().unwrap() = Found { fs: Some(fs), drives };
            });
        }
    }

    /// Check again soon (after a format).
    pub fn forget(&mut self) {
        self.asked = None;
    }

    pub fn filesystems(&self) -> Vec<&'static str> {
        self.found.lock().unwrap().fs.clone().unwrap_or_default()
    }

    /// As if the worker had found only the drive `name`.
    #[cfg(test)]
    pub fn set(&self, name: &str, x: Details) {
        *self.found.lock().unwrap() = Found { fs: Some(FS.iter().map(|f| f.1).collect()), drives: vec![(name.into(), x)] };
    }

    /// What the worker last found about the drive `name`, if it has looked yet.
    pub fn details(&self, name: &str) -> Option<Details> {
        let f = self.found.lock().unwrap();
        let mut d = f.drives.iter().find(|d| d.0 == name)?.1.clone();
        // Windows' own Format window picks the filesystem; on Linux UDisks2 must be able to make one
        if !cfg!(windows) && f.fs.as_ref().is_none_or(|v| v.is_empty()) {
            d.format = d.format.and(Err(NO_UDISKS));
        }
        Some(d)
    }
}

/// "NVMe SSD", "Hard drive"…, from the bus the drive is on (udev's ID_BUS names: "nvme", "ata", "usb", plus "sd" and
/// "mmc" for memory cards and eMMC) and whether it spins. Empty when it isn't clear.
fn kind(bus: &str, spins: bool) -> &'static str {
    match bus {
        "usb" => "USB drive",
        "sd" => "SD card",
        "mmc" => "eMMC",
        // shortcut: VM disks without SSD emulation report rotational (Linux) or a seek penalty (Windows) and read as "Hard drive"; check QEMU's vendor if testers mind
        _ if spins => "Hard drive",
        "nvme" => "NVMe SSD",
        "ata" => "SATA SSD",
        _ => "",
    }
}

/// "960 of 1,968 GB used", or the size alone ("5 GB"); in MB below 1 GB, where whole GB would read "0 of 0".
fn space(used: Option<f32>, total_gb: f32) -> String {
    let (k, unit) = if total_gb < 1.0 { (1000.0, "MB") } else { (1.0, "GB") };
    match used {
        Some(u) => format!("{} of {} {unit} used", num(u * k, 0), num(total_gb * k, 0)),
        None => format!("{} {unit}", num(total_gb * k, 0)),
    }
}

fn shown(fs: &str) -> &str {
    FS.iter().find(|f| f.1 == fs).map_or(fs, |f| f.0)
}

/// The new filesystem's label: empty, or one both filesystems take and busctl can't mistake for an option.
/// shortcut: ASCII only (both take Unicode); allow it if asked, counting exFAT's limit in UTF-16 units
fn label_ok(fs: &str, label: &str) -> Result<(), &'static str> {
    let max = FS.iter().find(|f| f.1 == fs).map_or(0, |f| f.3);
    if label.len() > max {
        return Err(if max == 11 { "Up to 11 characters for exFAT" } else { "Up to 16 characters for ext4" });
    }
    if label.starts_with('-') {
        return Err("Can't start with -");
    }
    if !label.bytes().all(|c| c.is_ascii_alphanumeric() || b" _-.".contains(&c)) {
        return Err("Letters, digits, spaces and - _ . only");
    }
    Ok(())
}

fn confirmed(typed: &str) -> bool {
    typed.trim() == WORD
}

/// Games in Steam libraries at the top of `root` or one folder down (SteamLibrary/steamapps), not looking inside the
/// mount points in `skip` (an automounted ESP would be mounted again, a dead network share never answers).
fn steam_games(root: &Path, skip: &[&Path]) -> usize {
    let count = |dir: &Path| {
        fs::read_dir(dir.join("steamapps")).map_or(0, |d| {
            d.flatten()
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    n.starts_with("appmanifest_") && n.ends_with(".acf")
                })
                .count()
        })
    };
    let walk = |e: &fs::DirEntry| e.file_type().is_ok_and(|t| t.is_dir()) && !skip.iter().any(|m| *m == e.path().as_path());
    count(root) + fs::read_dir(root).map_or(0, |d| d.flatten().filter(walk).map(|e| count(&e.path())).sum::<usize>())
}

/// The dialog's details, read when it opens (Linux also checks the drive may be formatted).
pub fn read(d: &Disk) -> Result<Target, String> {
    #[cfg(target_os = "linux")]
    return linux::read(&crate::sys::sys("/"), &d.name).and_then(|t| linux::as_listed(d, t));
    #[cfg(windows)]
    return win::read(d);
}

/// The drive at that name isn't the one on the card. The list catches up by itself, except where Windows can't tell
/// (a spinning hard drive swapped for another under the same number: `sys::drives_changed`).
fn swapped(name: &str) -> String {
    format!("{name} isn't the drive Cinder last found there. Wait half a minute and try again. If it still says this, restart Cinder.")
}

/// The dialog's title and its red button's label.
pub fn words(t: &Target) -> (String, String) {
    if cfg!(windows) {
        (format!("Format {}?", t.model), "Continue to Windows' Format…".into())
    } else {
        (format!("Erase {}?", t.model), format!("Erase {}", t.model))
    }
}

/// Big, red and in words (not colour alone): the warning the dialog starts with, above the part that scrolls.
pub fn warning(ui: &mut Ui) {
    egui::Frame::new()
        // a light tint keeps the red text at 4.5:1 or better in both modes
        .fill(mix(pal().popup, pal().crit, 0.08))
        .stroke(Stroke::new(1.5, pal().crit))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).font(regular(30.0)).color(pal().crit));
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.add(egui::Label::new(RichText::new("Formatting deletes everything on this drive").font(semibold(19.0)).color(pal().crit)).wrap());
                    ui.add(egui::Label::new(RichText::new("This can't be undone. Copy anything you want to keep first.").font(medium(BODY)).color(pal().text)).wrap());
                });
            });
        });
}

/// The dialog under its warning: what's on the drive and, on Linux, the new filesystem and the typed confirmation.
/// True when the red button may be pressed.
pub fn body(ui: &mut Ui, t: &mut Target, filesystems: &[&'static str]) -> bool {
    let mut rows = vec![("Drive".to_string(), format!("{} · {} GB", t.model, num(t.size_gb, 0)))];
    if t.parts.is_empty() {
        rows.push(("Partitions".into(), "None".into()));
    }
    rows.extend(t.parts.iter().cloned());
    if t.steam_games > 0 {
        rows.push(("Steam library".into(), format!("{} game{}", t.steam_games, if t.steam_games == 1 { "" } else { "s" })));
    }
    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (n, (k, v)) in rows.iter().enumerate() {
            kv(ui, k, v, n + 1 == rows.len());
        }
    });
    ui.add_space(12.0);
    if cfg!(windows) {
        ui.add(egui::Label::new(RichText::new("Windows' own Format window opens next: choose the file system there and press Start.").font(regular(BODY)).color(pal().text2)).wrap());
        return true;
    }
    if !filesystems.contains(&t.fs)
        && let Some(f) = filesystems.first()
    {
        t.fs = *f;
    }
    ui.label(RichText::new("New filesystem").font(medium(BODY)).color(pal().text));
    let names: Vec<&str> = filesystems.iter().map(|f| shown(f)).collect();
    let mut i = filesystems.iter().position(|f| *f == t.fs).unwrap_or(0);
    if segmented(ui, "format-fs", &mut i, &names) {
        t.fs = filesystems[i];
    }
    ui.label(RichText::new("exFAT also works on Windows and Mac. ext4 is for Linux only.").font(regular(SMALL)).color(pal().text3));
    ui.add_space(8.0);
    let name = ui.label(RichText::new("Name (optional)").font(medium(BODY)).color(pal().text));
    ui.add(field(&mut t.label).hint_text("Games")).labelled_by(name.id);
    let label = label_ok(t.fs, &t.label);
    if let Err(e) = label {
        ui.label(RichText::new(format!("{} {e}", icon::WARNING_CIRCLE)).font(regular(SMALL)).color(pal().crit));
    }
    ui.add_space(8.0);
    let word = ui.label(RichText::new(format!("Type {WORD} to confirm")).font(medium(BODY)).color(pal().text));
    ui.add(field(&mut t.typed)).labelled_by(word.id);
    filesystems.contains(&t.fs) && label.is_ok() && confirmed(&t.typed)
}

fn field(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).char_limit(16).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 8)).font(regular(BODY))
}

/// The red button's work, for a worker thread; made on the UI thread (Windows' Format window belongs to Cinder's).
pub fn job(t: &Target) -> impl FnOnce() -> Result<String, String> + Send + 'static {
    #[cfg(windows)]
    return win::job(t);
    #[cfg(target_os = "linux")]
    {
        let t = t.clone();
        move || linux::erase(&t)
    }
}

/// Made-up drives for the screenshots (Info::disks, their temperatures and details): a Steam drive and an empty one
/// that may be formatted, the system's drive, and a spinning hard drive with no temperature. Returns the Steam
/// drive's Format dialog.
#[cfg(test)]
pub fn sample(drives: &Drives, data: &mut crate::sampler::Shared) -> Target {
    let disk = |name: &str, model: &str, size_gb, warn_c| Disk { name: name.into(), model: model.into(), size_gb, warn_c, kind: "", key: format!("test-{name}") };
    let part = |label: &str, line: &str| (label.to_string(), line.to_string());
    let details = |kind, parts, steam_games, format| Details { kind, parts, steam_games, format };
    let games = vec![part("Games", "ext4 · /run/media/alex/Games · 960 of 1,968 GB used")];
    let system = vec![part("esp", "vfat · /esp · 3 of 268 MB used"), part("rootfs", "btrfs · / · 4 of 5 GB used"), part("home", "ext4 · /home · 412 of 1,968 GB used")];
    let seeded = [
        (disk("nvme0n1", "WD_BLACK SN850X 2000GB", 2000.4, Some(84.0)), 41.0, details("NVMe SSD", games.clone(), 16, Ok(()))),
        (disk("nvme1n1", "Samsung SSD 980 PRO 2TB", 2000.4, Some(82.0)), 47.0, details("NVMe SSD", system, 23, Err("The running system uses it"))),
        (disk("nvme2n1", "CT2000P5PSSD8", 2000.4, Some(70.0)), 38.0, details("NVMe SSD", Vec::new(), 0, Ok(()))),
        (disk("sda", "WDC WD40EFRX-68N32N0", 4000.8, None), f32::NAN, details("Hard drive", vec![part("Media", "ntfs · not mounted · 4,001 GB")], 0, Ok(()))),
    ];
    data.info.disks = seeded.iter().map(|s| s.0.clone()).collect();
    data.now.disk_temps = seeded.iter().map(|s| s.1).collect();
    let drives_found = seeded.into_iter().map(|(d, _, x)| (d.name, x)).collect();
    *drives.found.lock().unwrap() = Found { fs: Some(FS.iter().map(|f| f.1).collect()), drives: drives_found };
    Target { name: "nvme0n1".into(), model: "WD_BLACK SN850X 2000GB".into(), size_gb: 2000.4, parts: games, steam_games: 16, fs: "exfat", ..Default::default() }
}

#[cfg(target_os = "linux")]
pub use linux::drive_kind;
// (the benchmark reads the mount table the same way: sys/linux/volumes.rs)
#[cfg(target_os = "linux")]
pub(crate) use linux::{kernel_names, unescape};
#[cfg(windows)]
pub use win::bus_kind;

#[cfg(target_os = "linux")]
mod linux {
    use super::{Details, FS, Target, confirmed, label_ok, shown, space, steam_games, swapped};
    use crate::sampler::Disk;
    use crate::sys::sys;
    use std::fs;
    use std::path::Path;
    use std::process::{Command, Stdio};

    /// Lossy, so one odd byte (a FUSE mount's folder name, a Latin-1 comment in fstab) can't empty a whole file and
    /// turn its guard off: the device names, numbers and tags the checks read are ASCII.
    fn rd(p: impl AsRef<Path>) -> String {
        String::from_utf8_lossy(&fs::read(p).unwrap_or_default()).trim().to_string()
    }

    /// With a simulated PC the drives on screen aren't the real ones UDisks2 would erase.
    fn simulated() -> bool {
        std::env::var_os("CINDER_FAKE_ROOT").is_some()
    }

    /// A whole disk as /sys/block shows it.
    struct Tree {
        name: String,
        /// The disk's and its partitions' kernel names ("nvme0n1", "nvme0n1p1") and device numbers ("259:1")
        names: Vec<String>,
        devs: Vec<String>,
        /// Held by LVM, LUKS or RAID, or part of a ZFS pool or a RAID set
        pooled: bool,
        /// Why it's in use though no mount line may show it: Linux starts from it or mounts it at startup, or it holds
        /// part of a mounted Btrfs or bcachefs filesystem (their mount lines can name another member or /dev/root)
        busy: Option<&'static str>,
        read_only: bool,
        sectors: u64,
    }

    struct Mount {
        dev: String,
        point: String,
        /// The kernel names its source refers to
        names: Vec<String>,
        /// systemd's trigger for an fstab automount ("autofs systemd-1"), mounted for real on first use
        auto: bool,
    }

    /// The kernel names a source names: "/dev/sda1", a link to one (/dev/disk/by-uuid/…, /dev/root where it exists),
    /// or bcachefs's members joined by ':'.
    pub(crate) fn kernel_names(source: &str) -> Vec<String> {
        source
            .split(':')
            .filter(|s| s.starts_with("/dev/"))
            .filter_map(|s| fs::canonicalize(s).unwrap_or_else(|_| s.into()).strip_prefix("/dev").ok()?.to_str().map(String::from))
            .collect()
    }

    /// The kernel writes a space, tab, newline or backslash in a path as \040, \011, \012 or \134.
    pub(crate) fn unescape(s: &str) -> String {
        let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
        while i < b.len() {
            match b.get(i + 1..i + 4).filter(|d| b[i] == b'\\' && d.iter().all(|c| (b'0'..=b'7').contains(c))) {
                Some(d) => {
                    out.push((d.iter().fold(0u16, |n, c| n * 8 + (c - b'0') as u16)) as u8);
                    i += 4;
                }
                None => {
                    out.push(b[i]);
                    i += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// /proc/self/mountinfo: "36 35 98:0 /root /mnt/point rw,… shared:1 - ext4 /dev/sda1 rw".
    fn mounts(mountinfo: &str) -> Vec<Mount> {
        mountinfo
            .lines()
            .filter_map(|l| {
                let (a, b) = l.split_once(" - ")?;
                let a: Vec<&str> = a.split(' ').collect();
                let mut b = b.split(' ');
                let (kind, source) = (b.next()?, b.next()?);
                Some(Mount { dev: a.get(2)?.to_string(), point: unescape(a.get(4)?), names: kernel_names(&unescape(source)), auto: kind == "autofs" })
            })
            .collect()
    }

    /// Mount points of other filesystems (other drives, network shares, automount triggers), which a Steam count on `m`
    /// mustn't walk into. Subvolumes and bind mounts of `m`'s own filesystem share its dev and stay in.
    fn elsewhere<'a>(ms: &'a [Mount], m: &Mount) -> Vec<&'a Path> {
        ms.iter().filter(|a| a.dev != m.dev).map(|a| Path::new(a.point.as_str())).collect()
    }

    /// The mount a path is on: the longest mount point above it (the later one when two stack on one folder).
    fn holder<'a>(ms: &'a [Mount], p: &Path) -> Option<&'a Mount> {
        ms.iter().filter(|m| p.starts_with(&m.point)).max_by_key(|m| m.point.len())
    }

    /// The partitions /etc/fstab has Linux mount at startup (swap too), as /dev paths to resolve: "UUID=…" becomes
    /// /dev/disk/by-uuid/…. The desktop's own mount points and non-device sources (tmpfs, proc, a share) are skipped.
    fn fstab(text: &str) -> Vec<String> {
        // as udev names the links: characters other than these written as \xNN (a space in a label is \x20)
        let enc = |v: &str| v.trim_matches('"').chars().map(|c| if c.is_ascii_alphanumeric() || "#+-.:=@_".contains(c) || !c.is_ascii() { c.to_string() } else { format!("\\x{:02x}", c as u32) }).collect::<String>();
        text.lines()
            .filter_map(|l| {
                let mut f = l.split_whitespace();
                let (what, point) = (unescape(f.next().filter(|w| !w.starts_with('#'))?), unescape(f.next()?));
                if ["/run/media/", "/media/"].iter().any(|p| point.starts_with(p)) {
                    return None;
                }
                if what.starts_with("/dev/") {
                    return Some(what);
                }
                let (tag, v) = what.split_once('=')?;
                ["UUID", "PARTUUID", "LABEL", "PARTLABEL"].contains(&tag).then(|| format!("/dev/disk/by-{}/{}", tag.to_lowercase(), enc(v)))
            })
            .collect()
    }

    /// The partition the boot loader started Linux from (systemd-boot's LoaderDevicePartUUID EFI variable: 4 bytes of
    /// attributes, then the PARTUUID in UTF-16), as a /dev path to resolve.
    fn boot_partition(var: &[u8]) -> Option<String> {
        let text: Vec<u16> = var.get(4..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        let uuid = String::from_utf16(&text).ok()?.trim().to_lowercase();
        (!uuid.is_empty()).then(|| format!("/dev/disk/by-partuuid/{uuid}"))
    }

    /// Why a whole disk can't be formatted, if it can't. Whole disks only, so SteamOS's unmounted A/B slots go with
    /// the running ones.
    /// shortcut: a boot partition that is in no mount line, not in /etc/fstab and not systemd-boot's (GRUB's ESP left
    /// out of fstab) isn't found; ask the boot loader's own variables if one ever shows a Format button
    fn check(t: &Tree, mountinfo: &str, swaps: &str, exe: &Path) -> Result<(), &'static str> {
        // the drive list's kinds, no loop, zram or RAM disks; UDisks2's object path takes the name as it is
        let listed = crate::sys::is_drive(&t.name) && t.name.bytes().all(|c| c.is_ascii_alphanumeric());
        if !listed {
            return Err("It isn't a physical drive");
        }
        if t.sectors == 0 {
            return Err("No disk in the drive");
        }
        if t.read_only {
            return Err("The drive is read-only");
        }
        if t.pooled {
            return Err("It's part of an encrypted or combined volume (LUKS, LVM, RAID or ZFS)");
        }
        let ms = mounts(mountinfo);
        // by source: btrfs gives its mounts made-up device numbers (0:28), bcachefs the first member's
        let ours = |m: &Mount| t.devs.contains(&m.dev) || m.names.iter().any(|n| t.names.contains(n));
        // UDisks2 unmounts what the desktop mounted (/run/media, or /media on Debian and Ubuntu); the rest is the system's
        if ms.iter().any(|m| ours(m) && !["/run/media/", "/media/"].iter().any(|p| m.point.starts_with(p))) {
            return Err("The running system uses it");
        }
        // something is always mounted at /: without it the list couldn't be read, and says nothing about this drive
        if !ms.iter().any(|m| m.point == "/") {
            return Err("Linux doesn't say what is mounted right now");
        }
        for l in swaps.lines().skip(1) {
            let mut f = l.split_whitespace();
            let (Some(file), Some(kind)) = (f.next(), f.next()) else { continue };
            let file = unescape(file);
            let hit = if kind == "partition" { file.strip_prefix("/dev/").is_some_and(|n| t.names.iter().any(|x| x == n)) } else { holder(&ms, Path::new(&file)).is_some_and(ours) };
            if hit {
                return Err("Linux uses part of it as swap (overflow memory)");
            }
        }
        // made lossy like the mount points, so a folder name that isn't UTF-8 still matches
        if holder(&ms, Path::new(&*exe.to_string_lossy())).is_some_and(ours) {
            return Err("Cinder is running from it");
        }
        t.busy.map_or(Ok(()), Err)
    }

    /// A property udev recorded for a block device ("ID_FS_TYPE"…), from its database, which anyone can read.
    fn udev(root: &Path, dev: &str, key: &str) -> String {
        let data = rd(root.join(format!("run/udev/data/b{dev}")));
        data.lines().find_map(|l| l.strip_prefix("E:")?.strip_prefix(key)?.strip_prefix('=')).unwrap_or("").to_string()
    }

    /// The disk `name` as the system under `root` shows it ("/", or the tests' own).
    fn tree(root: &Path, name: &str) -> Tree {
        let sys = |p: &str| root.join(p.trim_start_matches('/'));
        let dir = sys("/sys/block").join(name);
        let mut parts: Vec<String> = fs::read_dir(&dir).into_iter().flatten().flatten()
            .filter(|e| e.path().join("partition").exists())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        parts.sort();
        let names: Vec<String> = std::iter::once(name.to_string()).chain(parts).collect();
        let path = |n: &String| if n == name { dir.clone() } else { dir.join(n) };
        let devs: Vec<String> = names.iter().map(|n| rd(path(n).join("dev"))).collect();
        let held = names.iter().any(|n| fs::read_dir(path(n).join("holders")).is_ok_and(|mut d| d.next().is_some()));
        // ZFS doesn't register holders
        let member = devs.iter().any(|d| udev(root, d, "ID_FS_TYPE").ends_with("_member"));
        let ls = |p: &Path| fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path());
        let has = |p: &Path| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| names.iter().any(|x| x == n));
        // what Linux starts from and mounts at startup, resolved through /dev/disk/by-*
        let efi = fs::read(sys("/sys/firmware/efi/efivars/LoaderDevicePartUUID-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f")).ok().and_then(|v| boot_partition(&v));
        let resolve = |p: String| fs::canonicalize(sys(&p)).ok();
        let boot = efi.and_then(resolve).is_some_and(|p| has(&p));
        let startup = fstab(&rd(sys("/etc/fstab"))).into_iter().filter_map(resolve).any(|p| has(&p));
        // a mounted Btrfs lists its members in /sys/fs/btrfs/<id>/devices, a bcachefs links each from dev-N/block
        let btrfs = ls(&sys("/sys/fs/btrfs")).flat_map(|v| ls(&v.join("devices"))).any(|p| has(&p));
        let bcachefs = ls(&sys("/sys/fs/bcachefs")).flat_map(|v| ls(&v)).filter_map(|d| fs::read_link(d.join("block")).ok()).any(|p| has(&p));
        let busy = [(boot, "Linux starts from it"), (startup, "Linux sets it up at every startup (in /etc/fstab)"), (btrfs || bcachefs, "A Btrfs or bcachefs volume on it is in use: unmount it first")];
        Tree {
            name: name.into(),
            devs,
            pooled: held || member,
            busy: busy.into_iter().find(|b| b.0).map(|b| b.1),
            read_only: rd(dir.join("ro")) == "1",
            sectors: rd(dir.join("size")).parse().unwrap_or(0),
            names,
        }
    }

    /// The checks for `t`, with the mounts as they are now; and those mounts.
    fn checked(root: &Path, t: &Tree) -> (Result<(), &'static str>, Vec<Mount>) {
        let mountinfo = rd(root.join("proc/self/mountinfo"));
        (check(t, &mountinfo, &rd(root.join("proc/swaps")), &std::env::current_exe().unwrap_or_default()), mounts(&mountinfo))
    }

    /// What the Drives page shows about `name`, and whether it may be formatted.
    pub fn details(name: &str) -> Details {
        let root = sys("/");
        let t = tree(&root, name);
        let (format, ms) = checked(&root, &t);
        let (parts, steam_games) = parts(&root, &t, &ms);
        Details { kind: drive_kind(name), parts, steam_games, format }
    }

    /// "NVMe SSD", "Hard drive"… for the drive `name`, from sysfs and udev only.
    pub fn drive_kind(name: &str) -> &'static str {
        let dir = sys("/sys/block").join(name);
        let spins = rd(dir.join("queue/rotational")) == "1";
        // an MMC device's type is "SD" for a memory card, "MMC" for built-in eMMC
        let bus = match name {
            n if n.starts_with("nvme") => "nvme".into(),
            n if n.starts_with("mmcblk") => String::from(if rd(dir.join("device/type")) == "MMC" { "mmc" } else { "sd" }),
            _ => udev(&sys("/"), &rd(dir.join("dev")), "ID_BUS"),
        };
        super::kind(&bus, spins)
    }

    /// Used and total GB of the filesystem mounted at `point`.
    fn usage(point: &str) -> Option<(f32, f32)> {
        let c = std::ffi::CString::new(point).ok()?;
        // SAFETY: statvfs fills the zeroed struct it's given
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
            return None;
        }
        let gb = |blocks: f64| (blocks * s.f_frsize as f64 / 1e9) as f32;
        Some((gb(s.f_blocks as f64 - s.f_bfree as f64), gb(s.f_blocks as f64)))
    }

    /// Each partition's line (its label or name, and "ext4 · /run/media/… · 960 of 1,968 GB used"), and the Steam games
    /// on the mounted ones.
    fn parts(root: &Path, t: &Tree, ms: &[Mount]) -> (Vec<(String, String)>, usize) {
        let dir = root.join("sys/block").join(&t.name);
        let (mut parts, mut steam) = (Vec::new(), 0);
        for (n, dev) in t.names.iter().zip(&t.devs) {
            let fs_type = udev(root, dev, "ID_FS_TYPE");
            // the disk itself only when it was formatted without partitions
            if *n == t.name && fs_type.is_empty() {
                continue;
            }
            let at = ms.iter().find(|m| m.dev == *dev || m.names.contains(n));
            // an automounted partition (SteamOS's /efi and /esp) is left alone: reading it every 5 s would keep it mounted
            // past its idle timeout
            let open = at.filter(|m| !ms.iter().any(|a| a.auto && a.point == m.point));
            let size = match open.and_then(|m| usage(&m.point)) {
                Some((used, total)) => space(Some(used), total),
                None => space(None, rd(if *n == t.name { dir.join("size") } else { dir.join(n).join("size") }).parse::<f32>().unwrap_or(f32::NAN) * 512.0 / 1e9),
            };
            steam += open.map_or(0, |m| steam_games(Path::new(&m.point), &elsewhere(ms, m)));
            let place = at.map_or("not mounted".into(), |m| crate::diag::scrub(&m.point));
            let label = udev(root, dev, "ID_FS_LABEL");
            let fs_type = if fs_type.is_empty() { "no filesystem".into() } else { fs_type };
            parts.push((if label.is_empty() { n.clone() } else { label }, format!("{fs_type} · {place} · {size}")));
        }
        (parts, steam)
    }

    /// The dialog's details for `name`, if it may be formatted.
    pub fn read(root: &Path, name: &str) -> Result<Target, String> {
        let t = tree(root, name);
        let (ok, ms) = checked(root, &t);
        ok.map_err(|e| format!("Can't format {name}: {e}"))?;
        let (parts, steam) = parts(root, &t, &ms);
        let dir = root.join("sys/block").join(name);
        let model = rd(dir.join("device/model"));
        let serial = ["ID_SERIAL", "ID_WWN"].map(|k| udev(root, &t.devs[0], k)).join("|");
        Ok(Target {
            name: name.into(),
            model: if model.is_empty() { name.into() } else { model },
            size_gb: t.sectors as f32 * 512.0 / 1e9,
            parts,
            steam_games: steam,
            fs: FS[0].1,
            // the sysfs path changes when a drive is unplugged and plugged back in
            id: format!("{}|{}|{serial}", fs::canonicalize(&dir).unwrap_or_default().display(), t.sectors),
            ..Default::default()
        })
    }

    /// `t`, read just now, when it is still the drive `d` on the card: the kernel gives a new drive an unplugged one's
    /// name.
    pub fn as_listed(d: &Disk, t: Target) -> Result<Target, String> {
        let was = if d.model.is_empty() { &d.name } else { &d.model };
        // an empty card reader was 0 GB when the drives were last found; its model still catches a different drive
        if t.model != *was || (d.size_gb > 0.0 && (t.size_gb - d.size_gb).abs() > 0.01) { Err(swapped(&d.name)) } else { Ok(t) }
    }

    /// The filesystems UDisks2 can make here (it needs each one's mkfs tool); none when it doesn't answer.
    pub fn filesystems() -> Vec<&'static str> {
        if simulated() {
            return Vec::new();
        }
        let can = |fs: &str| {
            let out = Command::new("busctl")
                .args(["--system", "--timeout=5", "call", "org.freedesktop.UDisks2", "/org/freedesktop/UDisks2/Manager", "org.freedesktop.UDisks2.Manager", "CanFormat", "s", fs])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output();
            // "bs true """
            out.is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).split_whitespace().nth(1) == Some("true"))
        };
        FS.iter().map(|f| f.1).filter(|f| can(*f)).collect()
    }

    /// One UDisks2 call on a block device. busctl lets polkit show its password prompt; every argument is its own.
    fn call(dev: &str, args: &[&str]) -> Result<(), String> {
        let obj = format!("/org/freedesktop/UDisks2/block_devices/{dev}");
        let run = || {
            Command::new("busctl")
                .args(["--system", "--timeout=600", "call", "org.freedesktop.UDisks2", obj.as_str()])
                .args(args)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("Couldn't start busctl: {e}"))
        };
        // what UDisks2 answers when polkit had no prompt to ask with
        let out = crate::setup::with_agent("Not authorized to perform operation", run)?;
        if out.status.success() {
            return Ok(());
        }
        Err(refusal(&String::from_utf8_lossy(&out.stderr)))
    }

    /// Why UDisks2 didn't do what it was asked, from what busctl printed. Both of `udisks_format`'s calls end up here,
    /// so it can't say what became of the drive.
    fn refusal(err: &str) -> String {
        let err = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("UDisks2 didn't say why").trim().trim_start_matches("Call failed: ");
        if err.contains("dismissed") {
            "the password prompt was cancelled".into()
        } else if err.contains("busy") {
            format!("{err}. Close anything using the drive (Steam, a file manager) and try again.")
        } else {
            err.to_string()
        }
    }

    /// A new GPT partition table, then one partition filling the drive with the new filesystem.
    fn udisks_format(dev: &str, fs: &str, label: &str) -> Result<(), String> {
        let &(_, fs, kind, _) = FS.iter().find(|f| f.1 == fs).ok_or("Unknown filesystem")?;
        call(dev, &["org.freedesktop.UDisks2.Block", "Format", "sa{sv}", "gpt", "1", "tear-down", "b", "true"]).map_err(|e| format!("Couldn't erase the drive: {e}"))?;
        let mut opts = Vec::new();
        if !label.is_empty() {
            opts.extend(["label", "s", label]);
        }
        if fs == "ext4" {
            opts.extend(["take-ownership", "b", "true"]); // the user owns the new filesystem, not root
        }
        let n = (opts.len() / 3).to_string();
        let mut args = vec!["org.freedesktop.UDisks2.PartitionTable", "CreatePartitionAndFormat", "ttssa{sv}sa{sv}", "0", "0", kind, "", "0", fs, n.as_str()];
        args.extend(opts);
        call(dev, &args).map_err(|e| format!("The drive was erased, but making its new partition failed: {e}"))
    }

    /// Checks the drive again, and that it is the one the dialog was about: a drive unplugged since can come back
    /// under the same name as another one.
    fn still_there(root: &Path, t: &Target) -> Result<(), String> {
        if read(root, &t.name)?.id != t.id {
            return Err(format!("{} changed since the dialog opened, so nothing was erased. Open it again to check.", t.model));
        }
        Ok(())
    }

    /// Blocking: checks the drive again and has UDisks2 erase and format it. Run on a worker thread.
    pub fn erase(t: &Target) -> Result<String, String> {
        if simulated() {
            return Err("Formatting is off while Cinder shows a simulated PC".into());
        }
        if !confirmed(&t.typed) {
            return Err("Type ERASE to confirm".into());
        }
        label_ok(t.fs, &t.label)?;
        still_there(&sys("/"), t)?;
        udisks_format(&t.name, t.fs, &t.label).inspect_err(|e| crate::diag::log(&format!("formatting a drive as {} failed: {e}", t.fs)))?;
        crate::diag::log(&format!("formatted a drive as {}", t.fs));
        Ok(format!("Erased {} and formatted it as {}", t.model, shown(t.fs)))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn automounts_are_marked() {
            let ms = mounts("40 1 0:44 / /efi rw,relatime shared:9 - autofs systemd-1 rw,fd=37\n41 40 259:5 / /efi rw,relatime shared:10 - vfat /dev/nvme9n1p3 rw\n");
            assert_eq!(ms.iter().map(|m| (m.point.as_str(), m.auto)).collect::<Vec<_>>(), [("/efi", true), ("/efi", false)]);
        }

        #[test]
        fn steam_count_skips_only_other_filesystems() {
            let ms = mounts("1 0 0:28 /@ / rw - btrfs /dev/nvme9n1p2 rw\n2 1 0:28 /@games /games rw - btrfs /dev/nvme9n1p2 rw\n3 1 0:44 / /efi rw - autofs systemd-1 rw\n4 1 259:7 / /home rw - ext4 /dev/nvme9n1p3 rw\n");
            assert_eq!(elsewhere(&ms, &ms[0]), [Path::new("/efi"), Path::new("/home")]);
        }

        // The owner's PC, with a made-up user: SteamOS on nvme2n1 (A/B slots, btrfs root), a Steam library drive the
        // desktop mounted, and an empty drive.
        const MOUNTINFO: &str = "24 1 0:28 /@ / ro,relatime shared:1 - btrfs /dev/nvme2n1p5 ro,ssd,subvol=/@
30 24 259:7 / /var rw,relatime shared:2 - ext4 /dev/nvme2n1p7 rw
31 24 259:3 / /efi rw,relatime shared:3 - vfat /dev/nvme2n1p3 rw
32 24 259:1 / /esp rw,relatime shared:4 - vfat /dev/nvme2n1p1 rw
33 24 259:8 / /home rw,relatime shared:5 - ext4 /dev/nvme2n1p8 rw
34 30 259:8 /lib/flatpak /var/lib/flatpak rw,relatime shared:6 - ext4 /dev/nvme2n1p8 rw
40 24 0:25 / /proc rw,nosuid shared:7 - proc proc rw
90 24 259:10 / /run/media/alex/Games rw,nosuid,nodev,relatime shared:40 - ext4 /dev/nvme0n1p1 rw";
        const SWAPS: &str = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority
/dev/zram0                              partition\t16252924\t0\t\t100
/home/swapfile                          file\t\t8388604\t\t0\t\t-2";
        const EXE: &str = "/home/alex/.local/share/cinder/cinder";

        /// A disk with `parts` partitions and device numbers 259:`minor` onwards.
        fn disk(name: &str, parts: usize, minor: usize) -> Tree {
            let p = if name.starts_with("nvme") { "p" } else { "" };
            let names: Vec<String> = std::iter::once(name.to_string()).chain((1..=parts).map(|i| format!("{name}{p}{i}"))).collect();
            let devs = (0..names.len()).map(|i| format!("259:{}", minor + i)).collect();
            Tree { name: name.into(), names, devs, pooled: false, busy: None, read_only: false, sectors: 3_907_029_168 }
        }

        fn pc() -> [Tree; 3] {
            [disk("nvme2n1", 8, 0), disk("nvme0n1", 1, 9), disk("nvme1n1", 0, 11)]
        }

        const SYSTEM: Result<(), &str> = Err("The running system uses it");

        #[test]
        fn only_spare_drives_are_offered() {
            let [system, games, empty] = pc();
            let exe = Path::new(EXE);
            assert_eq!(check(&system, MOUNTINFO, SWAPS, exe), SYSTEM);
            assert_eq!(check(&games, MOUNTINFO, SWAPS, exe), Ok(()));
            assert_eq!(check(&empty, MOUNTINFO, SWAPS, exe), Ok(()));
            // a mount list that couldn't be read says nothing is mounted: never taken for "not in use"
            assert_eq!(check(&games, "", SWAPS, exe), Err("Linux doesn't say what is mounted right now"));
        }

        #[test]
        fn odd_bytes_keep_the_guards() {
            use std::os::unix::ffi::OsStrExt;
            // folder names that aren't UTF-8 (the kernel escapes only space, tab, newline and backslash): the Steam
            // drive's, and an sshfs mount's
            let (head, tail) = MOUNTINFO.split_once("Games").unwrap();
            let bytes = [head.as_bytes(), b"Caf\xe9", tail.as_bytes(), b"\n91 24 0:60 / /home/alex/Caf\xe9 rw,nosuid shared:41 - fuse.sshfs alexpc:/ rw"].concat();
            let f = std::env::temp_dir().join(format!("cinder-mountinfo-{}", std::process::id()));
            fs::write(&f, bytes).unwrap();
            let mountinfo = rd(&f);
            let _ = fs::remove_file(&f);
            let [system, games, _] = pc();
            assert_eq!(check(&system, &mountinfo, SWAPS, Path::new(EXE)), SYSTEM);
            let exe = Path::new(std::ffi::OsStr::from_bytes(b"/run/media/alex/Caf\xe9/cinder"));
            assert_eq!(check(&games, &mountinfo, SWAPS, exe), Err("Cinder is running from it"));
        }

        #[test]
        fn btrfs_root_is_found_by_its_source() {
            // / alone, with btrfs's made-up device number
            let root = MOUNTINFO.lines().next().unwrap();
            assert_eq!(check(&pc()[0], root, "", Path::new("/usr/bin/cinder")), SYSTEM);
        }

        #[test]
        fn members_named_another_way_keep_a_drive() {
            let [mut system, _, empty] = pc();
            let exe = Path::new("/usr/bin/cinder");
            // a two-drive bcachefs /home: the first member's device number, both members in the source
            let home = "33 24 259:10 / /home rw,relatime shared:5 - bcachefs /dev/nvme0n1p1:/dev/nvme1n1 rw";
            assert_eq!(check(&empty, home, "", exe), SYSTEM);
            // btrfs root booted without an initramfs: "/dev/root" and a made-up device number, so only
            // /sys/fs/btrfs (what tree() reads into `busy`) tells
            let root = "24 1 0:30 / / rw,relatime shared:1 - btrfs /dev/root rw";
            let btrfs = Some("A Btrfs or bcachefs volume on it is in use: unmount it first");
            system.busy = btrfs;
            assert_eq!(check(&system, root, "", exe), Err(btrfs.unwrap()));
        }

        #[test]
        fn startup_partitions() {
            let tab = "# /etc/fstab
UUID=0A1B-2C3D /efi vfat noauto,x-systemd.automount 0 2
PARTUUID=\"6f1d2a3b-0000-4000-8000-00000000000a\" none swap sw 0 0
LABEL=My\\040Games /mnt/games ext4 defaults 0 0

/dev/sdb1 /run/media/alex/Stick exfat defaults 0 0
tmpfs /tmp tmpfs defaults 0 0
alexpc:/export /mnt/share nfs defaults 0 0
/dev/nvme0n1p2 /home ext4 defaults 0 2
PARTLABEL=data /data xfs defaults";
            let found = ["/dev/disk/by-uuid/0A1B-2C3D", "/dev/disk/by-partuuid/6f1d2a3b-0000-4000-8000-00000000000a", "/dev/disk/by-label/My\\x20Games", "/dev/nvme0n1p2", "/dev/disk/by-partlabel/data"];
            assert_eq!(fstab(tab), found);
            // systemd-boot's variable: attributes, then the PARTUUID in UTF-16 with a NUL
            let mut var = vec![6, 0, 0, 0];
            var.extend("6F1D2A3B-0000-4000-8000-00000000000A\0".encode_utf16().flat_map(u16::to_le_bytes));
            assert_eq!(boot_partition(&var).as_deref(), Some("/dev/disk/by-partuuid/6f1d2a3b-0000-4000-8000-00000000000a"));
            assert_eq!((boot_partition(&[6, 0, 0]), boot_partition(&[6, 0, 0, 0, 0, 0])), (None, None));
        }

        #[test]
        fn swap_and_cinder_itself_keep_a_drive() {
            let [_, games, empty] = pc();
            let swaps = format!("{SWAPS}\n/run/media/alex/Games/swapfile file 4194300 0 -3");
            assert_eq!(check(&games, MOUNTINFO, &swaps, Path::new(EXE)), Err("Linux uses part of it as swap (overflow memory)"));
            assert_eq!(check(&empty, MOUNTINFO, "Filename Type\n/dev/nvme1n1 partition 1 0 -2", Path::new(EXE)), Err("Linux uses part of it as swap (overflow memory)"));
            assert_eq!(check(&games, MOUNTINFO, SWAPS, Path::new("/run/media/alex/Games/cinder/cinder")), Err("Cinder is running from it"));
        }

        #[test]
        fn other_mounts_and_volumes_keep_a_drive() {
            let [_, games, mut empty] = pc();
            let exe = Path::new(EXE);
            // mounted from fstab rather than by the desktop
            assert_eq!(check(&games, &MOUNTINFO.replace("/run/media/alex/Games", "/mnt/games"), SWAPS, exe), SYSTEM);
            // a space in the folder's name, as the kernel writes it
            let spaced = MOUNTINFO.replace("/run/media/alex/Games", "/run/media/alex/My\\040Games");
            assert_eq!(check(&games, &spaced, SWAPS, Path::new("/run/media/alex/My Games/cinder")), Err("Cinder is running from it"));
            // an unlocked LUKS container holds it
            empty.pooled = true;
            assert_eq!(check(&empty, MOUNTINFO, SWAPS, exe), Err("It's part of an encrypted or combined volume (LUKS, LVM, RAID or ZFS)"));
            for name in ["loop0", "zram0", "ram0", "dm-0", "sd-a", "nvme0c0n1", "mmcblk0boot0"] {
                assert_eq!(check(&disk(name, 0, 50), MOUNTINFO, SWAPS, exe), Err("It isn't a physical drive"), "{name}");
            }
            let mut card = disk("mmcblk0", 1, 60);
            card.sectors = 0;
            assert_eq!(check(&card, MOUNTINFO, SWAPS, exe), Err("No disk in the drive"));
        }

        #[test]
        fn a_cancelled_password_never_says_the_drive_is_untouched() {
            // the second of the two calls runs into this as well, with the drive already erased
            let said = refusal("Call failed: The authentication dialog was dismissed\n");
            assert_eq!(said, "the password prompt was cancelled");
            assert_eq!(refusal("\nCall failed: Error synchronizing after partition creation\n\n"), "Error synchronizing after partition creation");
            assert!(refusal("Call failed: target is busy").ends_with("target is busy. Close anything using the drive (Steam, a file manager) and try again."));
            assert_eq!(refusal(""), "UDisks2 didn't say why");
        }

        fn put(root: &Path, p: &str, text: impl AsRef<[u8]>) {
            let p = root.join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }

        /// A made-up PC's files: Linux on another drive, and a spare one, sdy, with one partition that isn't mounted.
        fn spare(name: &str) -> std::path::PathBuf {
            let root = crate::settings::home().join(format!("format-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            for (p, text) in [
                ("proc/self/mountinfo", "24 1 259:902 / / rw,relatime shared:1 - ext4 /dev/nvme9n1p2 rw\n"),
                ("proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n"),
                ("sys/block/sdy/size", "1953525168\n"),
                ("sys/block/sdy/ro", "0\n"),
                ("sys/block/sdy/dev", "65:128\n"),
                ("sys/block/sdy/device/model", "Example SSD 1TB \n"),
                ("sys/block/sdy/sdy1/partition", "1\n"),
                ("sys/block/sdy/sdy1/dev", "65:129\n"),
                ("sys/block/sdy/sdy1/size", "1953521664\n"),
                ("run/udev/data/b65:128", "E:ID_SERIAL=example-1\n"),
                ("run/udev/data/b65:129", "E:ID_FS_TYPE=ext4\nE:ID_FS_LABEL=Games\n"),
                ("dev/sdy1", ""),
            ] {
                put(&root, p, text);
            }
            root
        }

        #[test]
        fn what_uses_a_drive_is_found_in_the_systems_files() {
            const POOLED: &str = "It's part of an encrypted or combined volume (LUKS, LVM, RAID or ZFS)";
            let var = [&[6, 0, 0, 0][..], &"6F1D2A3B-0000-4000-8000-00000000000A\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()].concat();
            let link = |root: &Path, p: &str| {
                fs::create_dir_all(root.join(p).parent().unwrap()).unwrap();
                std::os::unix::fs::symlink("../../sdy1", root.join(p)).unwrap();
            };
            type Case<'a> = (&'a str, &'a dyn Fn(&Path), Result<(), &'a str>);
            let cases: [Case; 11] = [
                ("nothing", &|_| {}, Ok(())),
                ("held", &|r| put(r, "sys/block/sdy/sdy1/holders/dm-0", ""), Err(POOLED)),
                ("held whole", &|r| put(r, "sys/block/sdy/holders/md0", ""), Err(POOLED)),
                ("member", &|r| put(r, "run/udev/data/b65:129", "E:ID_FS_TYPE=LVM2_member\n"), Err(POOLED)),
                ("read-only", &|r| put(r, "sys/block/sdy/ro", "1\n"), Err("The drive is read-only")),
                ("no card", &|r| put(r, "sys/block/sdy/size", "0\n"), Err("No disk in the drive")),
                ("mounted", &|r| put(r, "proc/self/mountinfo", "24 1 259:902 / / rw - ext4 /dev/nvme9n1p2 rw\n30 24 65:129 / /mnt/games rw - ext4 /dev/example rw\n"), SYSTEM),
                ("no mount list", &|r| fs::remove_file(r.join("proc/self/mountinfo")).unwrap(), Err("Linux doesn't say what is mounted right now")),
                (
                    "fstab",
                    &|r| {
                        put(r, "etc/fstab", "UUID=0a1b2c3d /mnt/games ext4 noauto 0 0\n");
                        link(r, "dev/disk/by-uuid/0a1b2c3d");
                    },
                    Err("Linux sets it up at every startup (in /etc/fstab)"),
                ),
                (
                    "boot loader",
                    &|r| {
                        put(r, "sys/firmware/efi/efivars/LoaderDevicePartUUID-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f", &var);
                        link(r, "dev/disk/by-partuuid/6f1d2a3b-0000-4000-8000-00000000000a");
                    },
                    Err("Linux starts from it"),
                ),
                ("btrfs", &|r| put(r, "sys/fs/btrfs/example/devices/sdy1/dev", ""), Err("A Btrfs or bcachefs volume on it is in use: unmount it first")),
            ];
            for (what, change, want) in cases {
                let root = spare("uses");
                change(&root);
                assert_eq!(checked(&root, &tree(&root, "sdy")).0, want, "{what}");
                assert_eq!(read(&root, "sdy").is_ok(), want.is_ok(), "{what}");
                let _ = fs::remove_dir_all(&root);
            }
        }

        #[test]
        fn a_drive_swapped_for_another_is_never_erased() {
            let root = spare("swap");
            let t = read(&root, "sdy").unwrap();
            assert_eq!((t.model.as_str(), t.parts.as_slice(), t.steam_games), ("Example SSD 1TB", &[("Games".to_string(), "ext4 · not mounted · 1,000 GB".to_string())][..], 0));
            // the drive on the card: the same one, a card reader that was empty then, and others under its name
            let listed = |model: &str, size_gb: f32| as_listed(&Disk { name: "sdy".into(), model: model.into(), size_gb, ..Default::default() }, t.clone()).map(drop);
            assert_eq!((listed("Example SSD 1TB", t.size_gb), listed("Example SSD 1TB", 0.0)), (Ok(()), Ok(())));
            for other in [listed("Example HDD 4TB", t.size_gb), listed("Example SSD 1TB", 500.1), listed("", t.size_gb)] {
                assert_eq!(other.unwrap_err(), "sdy isn't the drive Cinder last found there. Wait half a minute and try again. If it still says this, restart Cinder.");
            }
            // since the dialog opened: the same model and size, but another serial number
            assert_eq!(still_there(&root, &t), Ok(()));
            put(&root, "run/udev/data/b65:128", "E:ID_SERIAL=example-2\n");
            assert!(still_there(&root, &t).unwrap_err().contains("changed since the dialog opened, so nothing was erased"));
            // or something started to use it
            put(&root, "run/udev/data/b65:128", "E:ID_SERIAL=example-1\n");
            put(&root, "sys/block/sdy/sdy1/holders/dm-0", "");
            assert!(still_there(&root, &t).unwrap_err().starts_with("Can't format sdy: "));
            let _ = fs::remove_dir_all(&root);
            // the word and the label are checked before the drive is looked at (this name is never a drive's)
            let ask = |typed: &str, label: &str| erase(&Target { name: "no-drive".into(), fs: "exfat", typed: typed.into(), label: label.into(), ..Default::default() }).unwrap_err();
            assert_eq!((ask("erse", "").as_str(), ask("ERASE", "TwelveCharsX").as_str()), ("Type ERASE to confirm", "Up to 11 characters for exFAT"));
            assert_eq!(ask("ERASE", ""), "Can't format no-drive: It isn't a physical drive");
        }

        /// Formats a loop device made for the test, through UDisks2, end to end. By hand only, from a terminal in the
        /// desktop session (not over SSH, where polkit asks for an admin password):
        ///   cargo test --release format_loop_device -- --ignored
        #[test]
        #[ignore]
        fn format_loop_device() {
            let img = std::env::temp_dir().join(format!("cinder-format-{}.img", std::process::id()));
            assert!(Command::new("truncate").args(["-s", "256M"]).arg(&img).status().unwrap().success());
            let out = Command::new("udisksctl").args(["loop-setup", "-f"]).arg(&img).output().unwrap();
            // "Mapped file /tmp/cinder-format-1.img as /dev/loop7."
            let dev = String::from_utf8_lossy(&out.stdout).split_whitespace().last().unwrap_or("").trim_end_matches('.').trim_start_matches("/dev/").to_string();
            assert!(dev.starts_with("loop"), "{out:?}");
            assert!(read(&sys("/"), &dev).is_err(), "the drive list never offers a loop device");
            let result = udisks_format(&dev, "exfat", "CINDERTEST");
            let _ = Command::new("udevadm").arg("settle").status();
            let made = Command::new("lsblk").args(["-no", "FSTYPE,LABEL"]).arg(format!("/dev/{dev}p1")).output().unwrap();
            let _ = Command::new("udisksctl").args(["loop-delete", "-b"]).arg(format!("/dev/{dev}")).status();
            let _ = fs::remove_file(&img);
            result.unwrap();
            assert_eq!(String::from_utf8_lossy(&made.stdout).split_whitespace().collect::<Vec<_>>(), ["exfat", "CINDERTEST"]);
        }
    }
}

#[cfg(windows)]
mod win {
    use super::{Details, Target, steam_games};
    use crate::sampler::Disk;
    use crate::widgets::num;
    use std::path::{Component, Path, Prefix};
    use std::sync::OnceLock;

    /// The drive letter of a path on a lettered drive, in upper case.
    fn drive_of(p: &Path) -> Option<u8> {
        match p.components().next()? {
            Component::Prefix(x) => match x.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => Some(d.to_ascii_uppercase()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Why a volume can't be formatted: it isn't a whole lettered volume (D:\), or Windows or Cinder runs from it.
    fn refused(name: &str) -> Option<&'static str> {
        static KEEP: OnceLock<[Option<u8>; 2]> = OnceLock::new();
        let keep = KEEP.get_or_init(|| {
            let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            [drive_of(Path::new(&format!("{system}\\"))), std::env::current_exe().ok().and_then(|e| drive_of(&e))]
        });
        let p = Path::new(name);
        match drive_of(p).filter(|_| p.parent().is_none()) {
            None => Some(NO_LETTER),
            d if d == keep[0] => Some("Windows runs from it"),
            d if d == keep[1] => Some("Cinder is running from it"),
            _ => None,
        }
    }

    fn offered(name: &str) -> bool {
        refused(name).is_none()
    }

    const NO_LETTER: &str = "It has no drive letter: Windows' Disk Management can format it";

    /// A physical drive's ("Drive 1") one lettered volume, which Windows' Format window erases.
    /// shortcut: a drive with no letter (blank) or several gets no button; Disk Management does those
    pub fn volume(drive: &str) -> Option<String> {
        only(crate::sys::drive_letters(drive)).ok()
    }

    /// The one letter of a drive, or why it can't be formatted (Windows' or Cinder's own drive first).
    fn only(letters: Vec<String>) -> Result<String, &'static str> {
        if let Some(why) = letters.iter().find_map(|l| refused(l)) {
            return Err(why);
        }
        match &letters[..] {
            [one] => Ok(one.clone()),
            [] => Err(NO_LETTER),
            _ => Err("It has more than one drive letter: Windows' Disk Management can format it"),
        }
    }

    /// What the Drives page shows about "Drive N": its letters with their space used, its Steam games, its kind, and
    /// whether it may be formatted. Property queries only, never the drive's temperature.
    pub fn details(drive: &str) -> Details {
        let letters = crate::sys::drive_letters(drive);
        let used = |l: &String| crate::sys::space(l).map_or("—".into(), |(used, total)| super::space(Some(used), total));
        let parts = letters.iter().map(|l| (l.clone(), used(l))).collect();
        let steam_games = letters.iter().map(|l| steam_games(Path::new(l), &[])).sum();
        let kind = bus_kind(crate::sys::drive_bus(drive).unwrap_or((0, false)));
        Details { kind, parts, steam_games, format: only(letters).map(drop) }
    }

    /// "NVMe SSD", "Hard drive"… from `sys::drive_bus`'s bus (STORAGE_BUS_TYPE) and whether the drive spins.
    pub fn bus_kind((bus, spins): (u32, bool)) -> &'static str {
        let bus = match bus {
            17 => "nvme",
            3 | 11 => "ata",
            7 => "usb",
            12 => "sd",
            13 => "mmc",
            _ => "",
        };
        super::kind(bus, spins)
    }

    /// What must still hold when Windows' Format window opens, as one string, and the drive as it is now: its number,
    /// model and size, and the GUID path of its one volume. Windows gives an unplugged drive's number to the next one
    /// plugged in, and a letter can move to another volume.
    fn identity(drive: &str, letter: &str) -> Option<(String, Disk)> {
        let (d, _) = crate::sys::physical_drive(drive.strip_prefix("Drive ")?.parse().ok()?)?;
        let guid = crate::sys::volume_guid(letter)?;
        (volume(drive).as_deref() == Some(letter)).then(|| (format!("{drive}|{}|{}|{guid}", d.model, d.size_gb.to_bits()), d))
    }

    pub fn read(d: &Disk) -> Result<Target, String> {
        let name = volume(&d.name).ok_or_else(|| format!("Can't format {}", d.name))?;
        let (id, now) = identity(&d.name, &name).ok_or_else(|| format!("Can't format {}", d.name))?;
        // the row names the drive as it was when the drives were last found
        if now.model != d.model || now.size_gb.to_bits() != d.size_gb.to_bits() {
            return Err(super::swapped(&d.name));
        }
        let disks = sysinfo::Disks::new_with_refreshed_list();
        let v = disks.list().iter().find(|v| v.mount_point() == Path::new(&name)).ok_or_else(|| format!("{name} isn't there any more"))?;
        let (total, free) = (v.total_space() as f32 / 1e9, v.available_space() as f32 / 1e9);
        // the file system, not the volume label, which is often the owner's name
        let part = format!("{} · {} of {} GB used", v.file_system().to_string_lossy(), num(total - free, 0), num(total, 0));
        Ok(Target {
            model: if d.model.is_empty() { d.name.clone() } else { d.model.clone() },
            size_gb: d.size_gb,
            parts: vec![(name.clone(), part)],
            steam_games: steam_games(Path::new(&name), &[]),
            name,
            id,
            ..Default::default()
        })
    }

    /// Opens Windows' Format window for the drive, owned by Cinder's window, which is in front now (on the UI thread).
    pub fn job(t: &Target) -> impl FnOnce() -> Result<String, String> + Send + 'static {
        use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        use windows_sys::Win32::UI::Shell::{SHFMT_CANCEL, SHFMT_ERROR, SHFMT_ID_DEFAULT, SHFMT_NOFORMAT, SHFMT_OPT_NONE, SHFormatDrive};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetDesktopWindow, GetForegroundWindow};
        // SAFETY: plain query; the handle crosses threads as a number and only goes back to Windows
        let owner = unsafe { GetForegroundWindow() } as usize;
        let (name, id, model) = (t.name.clone(), t.id.clone(), t.model.clone());
        move || {
            let drive = drive_of(Path::new(&name)).filter(|_| offered(&name)).ok_or_else(|| format!("Can't format {name}"))?;
            // the same drive and volume as in the dialog, and still the drive's only letter
            let number = id.split_once('|').map_or("", |x| x.0);
            if identity(number, &name).map(|x| x.0) != Some(id) {
                return Err(format!("{model} changed since the dialog opened, so nothing was formatted. Open it again to check."));
            }
            // SAFETY: COM for the shell's window on this thread; the Format window needs an owner, so the desktop
            // stands in when nothing was in front. Modal: returns when the Format window closes.
            let r = unsafe {
                CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
                let owner = if owner == 0 { GetDesktopWindow() } else { owner as _ };
                SHFormatDrive(owner, (drive - b'A') as u32, SHFMT_ID_DEFAULT, SHFMT_OPT_NONE as u32)
            };
            match r {
                SHFMT_NOFORMAT => Err(format!("Windows can't format {name}")),
                // ERROR also when the window was closed without formatting
                SHFMT_ERROR | SHFMT_CANCEL => Err(format!("{name} wasn't formatted")),
                _ => Ok(format!("Windows formatted {name}")),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn system_and_own_drive_are_kept() {
            assert_eq!(drive_of(Path::new("d:\\")), Some(b'D'));
            assert_eq!(drive_of(Path::new(r"\\?\E:\Games")), Some(b'E'));
            assert_eq!(drive_of(Path::new(r"\\alexpc\share")), None);
            let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            assert!(!offered(&format!("{system}\\")));
            let own = drive_of(&std::env::current_exe().unwrap()).unwrap() as char;
            assert!(!offered(&format!("{own}:\\")));
            let spare = (b'A'..=b'Z').map(|c| c as char).find(|c| ![system.chars().next(), Some(own)].contains(&Some(*c))).unwrap();
            assert!(offered(&format!("{spare}:\\")));
            assert!(!offered(&format!("{spare}:\\Mounted")));
            // a drive's one letter, never the system's or a second one, and why not
            assert_eq!(only(vec![format!("{spare}:\\")]), Ok(format!("{spare}:\\")));
            assert_eq!(only(vec![format!("{system}\\")]), Err("Windows runs from it"));
            assert_eq!(only(vec![format!("{spare}:\\"), format!("{system}\\")]), Err("Windows runs from it"));
            assert_eq!(only(vec![format!("{own}:\\")]).err(), refused(&format!("{own}:\\")));
            assert_eq!(only(Vec::new()), Err(NO_LETTER));
            let other = (b'A'..=b'Z').map(|c| c as char).find(|c| ![system.chars().next(), Some(own), Some(spare)].contains(&Some(*c))).unwrap();
            assert!(only(vec![format!("{spare}:\\"), format!("{other}:\\")]).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        for ok in ["", "Games", "Gm 2.0_x-y", "ElevenChars"] {
            assert_eq!(label_ok("exfat", ok), Ok(()), "{ok:?}");
        }
        assert!(label_ok("exfat", "TwelveCharsX").is_err());
        assert_eq!(label_ok("ext4", "SixteenCharsLong"), Ok(()));
        assert!(label_ok("ext4", "SeventeenCharsLng").is_err());
        // busctl would take it for an option
        assert!(label_ok("ext4", "-q").is_err());
        for bad in ["a/b", "a\"b", "a\nb", "Spiele·", "a;b", "a$b"] {
            assert!(label_ok("ext4", bad).is_err(), "{bad:?}");
        }
        assert!(label_ok("ntfs", "Games").is_err());
    }

    #[test]
    fn drive_kinds() {
        assert_eq!(kind("nvme", false), "NVMe SSD");
        assert_eq!(kind("ata", false), "SATA SSD");
        assert_eq!(kind("ata", true), "Hard drive");
        assert_eq!(kind("scsi", true), "Hard drive");
        // a USB hard drive is a USB drive first
        assert_eq!((kind("usb", true), kind("sd", false), kind("mmc", false)), ("USB drive", "SD card", "eMMC"));
        // a bus Cinder doesn't name, on a drive that doesn't spin
        assert_eq!(kind("", false), "");
    }

    #[test]
    fn partition_sizes() {
        assert_eq!(space(Some(960.4), 1968.0), "960 of 1,968 GB used");
        // SteamOS's small boot partitions
        assert_eq!(space(Some(0.021), 0.064), "21 of 64 MB used");
        assert_eq!((space(None, 5.4), space(None, 0.25)), ("5 GB".to_string(), "250 MB".to_string()));
    }

    #[test]
    fn erasing_needs_the_word() {
        assert!(confirmed("ERASE"));
        assert!(confirmed(" ERASE "));
        for no in ["", "erase", "Erase", "ERASED", "ERAS", "E R A S E"] {
            assert!(!confirmed(no), "{no:?}");
        }
    }

    #[test]
    fn counts_steam_games() {
        let root = std::env::temp_dir().join(format!("cinder-steam-{}", std::process::id()));
        let lib = root.join("SteamLibrary").join("steamapps");
        fs::create_dir_all(&lib).unwrap();
        fs::create_dir_all(root.join("steamapps")).unwrap();
        fs::create_dir_all(root.join("Movies")).unwrap();
        for f in ["appmanifest_10.acf", "appmanifest_20.acf", "libraryfolders.vdf", "appmanifest_30.acf.tmp"] {
            fs::write(lib.join(f), "").unwrap();
        }
        fs::write(root.join("steamapps").join("appmanifest_40.acf"), "").unwrap();
        assert_eq!(steam_games(&root, &[]), 3);
        assert_eq!(steam_games(&root.join("missing"), &[]), 0);
        // another mount point under the root isn't walked into
        assert_eq!(steam_games(&root, &[root.join("SteamLibrary").as_path()]), 1);
        let _ = fs::remove_dir_all(&root);
    }
}
