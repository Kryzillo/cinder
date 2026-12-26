//! A drive's name across restarts: a salted hash of its model, size and serial number or WWID (`Disk::key`). The
//! system's own names ("nvme0n1", "Drive 1") move between drives from one start to the next, so every saved history
//! names a drive by this key. The serial number or WWID is read once at discovery, hashed and dropped: it is never
//! kept in a struct, logged, shown or saved, and the salt (random, made once for this install) keeps the key from
//! saying anything about it.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::OnceLock;

pub use crate::tune::fnv1a;

/// This install's salt: 16 random bytes as hex, made the first time it's asked for and kept in `drive-salt`.
pub fn salt() -> &'static str {
    &this_run().0
}

/// Set when this run's keys come from a throwaway salt and match no other run's: what Cinder couldn't do with the
/// salt's file, "read" or "write".
pub fn temporary() -> Option<&'static str> {
    this_run().1
}

fn this_run() -> &'static (String, Option<&'static str>) {
    static SALT: OnceLock<(String, Option<&'static str>)> = OnceLock::new();
    SALT.get_or_init(|| salt_at(&crate::settings::drive_salt_path()))
}

/// The salt saved at `path`, or a new one saved there when there is no file (or what's there isn't a salt). With one
/// for this run only, because the file couldn't be read or written, it says which.
fn salt_at(path: &Path) -> (String, Option<&'static str>) {
    // std's own source of randomness (no crate for it is built in): each RandomState is keyed from the system's
    let word = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let salt = format!("{:016x}{:016x}", word(), word());
    match std::fs::read(path) {
        Ok(saved) if saved.trim_ascii().len() == 32 && saved.trim_ascii().iter().all(u8::is_ascii_hexdigit) => return (String::from_utf8_lossy(saved.trim_ascii()).into_owned(), None),
        Ok(_) => crate::diag::log("drive keys: the saved salt isn't one, so a new one replaces it and the drives' saved histories start over"),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        // a file that's there but can't be read just now may hold the salt every saved history is keyed by: it is
        // left alone, and this run's keys (and what is saved under them) don't match any other's
        Err(e) => {
            crate::diag::log(&format!("drive keys: the salt couldn't be read ({e}), so this run's drive histories are kept apart from the saved ones"));
            return (salt, Some("read"));
        }
    }
    if let Err(e) = save_private(path, salt.as_bytes()) {
        crate::diag::log(&format!("drive keys: the salt couldn't be saved ({e}), so the drive histories start over at the next start"));
        return (salt, Some("write"));
    }
    (salt, None)
}

/// `settings::save_atomic`, for a file nobody else on the PC may read: it is the user's alone from the moment it
/// exists (unix; on Windows the profile folder it is in already is).
fn save_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    // a leftover would keep the mode it was made with, so the file is always made anew
    let _ = std::fs::remove_file(&tmp);
    let mut new = std::fs::OpenOptions::new();
    new.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
    let mut f = new.open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?; // before the rename, as there: an empty file after a power cut would be replaced by a new salt
    drop(f);
    std::fs::rename(&tmp, path)
}

/// The key of a drive: 16 hex digits. `ident` is its serial number or WWID, empty when it has none: the key then
/// comes from the model and size alone, and identical drives share it until `dedup` tells them apart.
pub fn key(salt: &str, model: &str, size_bytes: u64, ident: &str) -> String {
    format!("{:016x}", fnv1a(format!("{salt}{}\0{size_bytes}\0{}", model.trim(), ident.trim()).as_bytes()))
}

/// Attached drives that share a key (identical drives with no identifier) get "#2", "#3" in the order they're listed.
pub fn dedup<'a>(keys: impl Iterator<Item = &'a mut String>) {
    let mut seen: HashMap<String, u32> = HashMap::new();
    for k in keys {
        let n = seen.entry(k.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            k.push_str(&format!("#{n}"));
        }
    }
}

/// Linux: the key of /sys/block/`block` under `root`. Its identifier is what udev recorded (ID_SERIAL and ID_WWN),
/// else the kernel's wwid, else the device's serial: read here, hashed and dropped.
#[cfg(target_os = "linux")]
pub fn linux_key(root: &Path, salt: &str, block: &str, model: &str, size_bytes: u64) -> String {
    let rd = |p: std::path::PathBuf| std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default();
    let dir = root.join("sys/block").join(block);
    let udev = rd(root.join("run/udev/data").join(format!("b{}", rd(dir.join("dev")))));
    let prop = |key: &str| udev.lines().find_map(|l| l.strip_prefix("E:")?.strip_prefix(key)?.strip_prefix('=')).unwrap_or("");
    let mut ident = [prop("ID_SERIAL"), prop("ID_WWN")].join("|");
    if ident == "|" {
        ident = rd(dir.join("wwid"));
    }
    if ident.is_empty() {
        ident = rd(dir.join("device/serial"));
    }
    key(salt, model, size_bytes, &ident)
}

/// Windows: the key from a drive's STORAGE_DEVICE_DESCRIPTOR. Its identifier is the serial number text at
/// SerialNumberOffset (the u32 at byte 24; 0 = the drive gives none): read here, hashed and dropped.
#[cfg(any(windows, test))]
pub fn windows_key(salt: &str, desc: &[u8], model: &str, size_bytes: u64) -> String {
    let off = desc.get(24..28).map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap_or_default())) as usize;
    let text = if off == 0 { &[][..] } else { desc.get(off..).unwrap_or_default() };
    let serial = String::from_utf8_lossy(&text[..text.iter().position(|c| *c == 0).unwrap_or(text.len())]);
    key(salt, model, size_bytes, &serial)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SALT: &str = "000102030405060708090a0b0c0d0e0f";
    const TB: u64 = 1_000_204_886_016;

    #[test]
    fn keys_are_stable_salted_and_never_missing() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c); // the published test vector
        let k = key(SALT, "Example SSD 1TB", TB, "TEST0001");
        assert!(k.len() == 16 && k.bytes().all(|b| b.is_ascii_hexdigit()), "{k}");
        // the same drive gives the same key at every start, however the system pads its texts
        assert_eq!(k, key(SALT, " Example SSD 1TB ", TB, "TEST0001\n"));
        // another install (another salt) names the same drive differently
        assert_ne!(k, key("0f0e0d0c0b0a09080706050403020100", "Example SSD 1TB", TB, "TEST0001"));
        // another drive of the same model, a bigger one, another model: each its own
        let others = [key(SALT, "Example SSD 1TB", TB, "TEST0002"), key(SALT, "Example SSD 1TB", 2 * TB, "TEST0001"), key(SALT, "Example SSD 2TB", TB, "TEST0001")];
        assert!(others.iter().all(|o| *o != k) && others[0] != others[1] && others[1] != others[2], "{others:?}");
        // a drive with no identifier still gets a key, from its model and size
        let bare = key(SALT, "Example SSD 1TB", TB, "");
        assert!(bare.len() == 16 && bare != k && bare == key(SALT, "Example SSD 1TB", TB, " "), "{bare}");
        // the fields can't run into each other
        assert_ne!(key(SALT, "Example", 1, "23"), key(SALT, "Example", 12, "3"));
    }

    #[test]
    fn identical_drives_are_told_apart_by_their_order() {
        let twin = key(SALT, "Example SSD 1TB", TB, "");
        let mut keys = vec![twin.clone(), key(SALT, "Example HDD 4TB", 4 * TB, "TEST0003"), twin.clone(), twin.clone()];
        let other = keys[1].clone();
        dedup(keys.iter_mut());
        assert_eq!(keys, [twin.clone(), other, format!("{twin}#2"), format!("{twin}#3")]);
        let mut none: Vec<String> = Vec::new();
        dedup(none.iter_mut());
        assert!(none.is_empty());
    }

    #[test]
    fn the_salt_is_made_once() {
        let path = crate::settings::home().join(format!("drive-salt-test-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let (first, temporary) = salt_at(&path);
        assert!(temporary.is_none() && first.len() == 32 && first.bytes().all(|b| b.is_ascii_hexdigit()), "{first}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), first);
        assert_eq!(salt_at(&path), (first.clone(), None), "the next start reads it back");
        // nobody else on the PC can read it
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        // however an editor left it
        std::fs::write(&path, format!("  {first}\r\n")).unwrap();
        assert_eq!(salt_at(&path).0, first);
        // a damaged file is no salt (text, or bytes that aren't text): a new one replaces it, as private as the first
        for damaged in [&b"not a salt"[..], &[0xff; 32], b""] {
            std::fs::write(&path, damaged).unwrap();
            let (second, _) = salt_at(&path);
            assert!(second.len() == 32 && second != first && salt_at(&path) == (second.clone(), None), "{second}");
            #[cfg(unix)]
            assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_salt_that_cant_be_read_is_not_replaced() {
        // a folder in the salt's place stands in for a file that can't be read just now: every read fails, and not
        // with "no such file"
        let path = crate::settings::home().join(format!("drive-salt-unreadable-{}", std::process::id()));
        std::fs::create_dir_all(path.join("kept")).unwrap();
        let ((first, temporary), (second, _)) = (salt_at(&path), salt_at(&path));
        assert!(temporary == Some("read") && first.len() == 32 && first.bytes().all(|b| b.is_ascii_hexdigit()) && first != second, "a salt for this run only: {first} {second}");
        assert!(path.join("kept").is_dir() && !path.with_extension("tmp").exists(), "what's there is left alone");
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn a_salt_that_cant_be_saved_is_for_this_run_only() {
        // a folder stands where the new file is written first
        let dir = crate::tune::TestDir::new("drive-salt-unwritable");
        let path = dir.join("drive-salt");
        std::fs::create_dir_all(path.with_extension("tmp")).unwrap();
        let ((first, temporary), (second, _)) = (salt_at(&path), salt_at(&path));
        assert!(temporary == Some("write") && first.len() == 32 && first != second, "{temporary:?}: {first} {second}");
    }

    /// A fake root with four drives: one udev knows, one with only the kernel's wwid, one with only its device's
    /// serial, one with nothing. (Linux only: udev's file names have a colon in them.)
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_identifiers_from_sysfs() {
        let root = std::env::temp_dir().join(format!("cinder-test-{}-drivekey", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (file, text) in [
            ("sys/block/sda/dev", "8:0\n"),
            ("run/udev/data/b8:0", "S:disk/by-id/ata-Example\nE:ID_SERIAL_SHORT=TEST0001\nE:ID_SERIAL=Example_SSD_1TB_TEST0001\nE:ID_WWN=0x5000000000000001\n"),
            ("sys/block/sda/wwid", "naa.5000000000000001\n"),
            ("sys/block/nvme0n1/dev", "259:0\n"),
            ("run/udev/data/b259:0", "E:ID_MODEL=Example SSD 1TB\n"),
            ("sys/block/nvme0n1/wwid", "eui.0000000000000002\n"),
            ("sys/block/mmcblk0/device/serial", "0x00000003\n"),
            ("sys/block/vda/dev", "254:0\n"),
        ] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), text).unwrap();
        }
        let found: Vec<String> = ["sda", "nvme0n1", "mmcblk0", "vda"].iter().map(|b| linux_key(&root, SALT, b, "Example SSD 1TB", TB)).collect();
        let _ = std::fs::remove_dir_all(&root);
        let want = ["Example_SSD_1TB_TEST0001|0x5000000000000001", "eui.0000000000000002", "0x00000003", ""].map(|ident| key(SALT, "Example SSD 1TB", TB, ident));
        assert_eq!(found, want);
    }

    #[test]
    fn windows_serial_from_the_descriptor() {
        // a STORAGE_DEVICE_DESCRIPTOR: the offsets of its texts at 12, 16, 20 and 24, the texts after its 36 bytes
        let mut desc = vec![0u8; 36];
        for (at, text) in [(16, "Example SSD 1TB"), (24, "  TEST0001 ")] {
            let off = desc.len() as u32;
            desc[at..at + 4].copy_from_slice(&off.to_le_bytes());
            desc.extend_from_slice(text.as_bytes());
            desc.push(0);
        }
        assert_eq!(windows_key(SALT, &desc, "Example SSD 1TB", TB), key(SALT, "Example SSD 1TB", TB, "TEST0001"));
        // no serial number (offset 0), an offset past the end, a query that failed: the key comes from model and size
        let bare = key(SALT, "Example SSD 1TB", TB, "");
        desc[24..28].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(windows_key(SALT, &desc, "Example SSD 1TB", TB), bare);
        desc[24..28].copy_from_slice(&9000u32.to_le_bytes());
        assert_eq!(windows_key(SALT, &desc, "Example SSD 1TB", TB), bare);
        assert_eq!(windows_key(SALT, &[0; 1024], "Example SSD 1TB", TB), bare);
        assert_eq!(windows_key(SALT, &[], "Example SSD 1TB", TB), bare);
    }
}
