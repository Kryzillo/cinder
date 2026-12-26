//! The little of Windows' registry the launchers' records need beside `sys::reg_str`: a key as 32-bit programs see it,
//! and the names of its sub-keys.

use crate::sys::{reg_str, wide};
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Registry::*;

/// An open key, closed when dropped.
pub struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from RegOpenKeyExW and is closed once
        unsafe { RegCloseKey(self.0) };
    }
}

/// Opens a key for reading as 32-bit programs see the registry, which is where the older launchers write.
/// `Ok(None)` when the key isn't there; the error is Windows' code.
pub fn open32(root: HKEY, key: &str) -> Result<Option<Key>, u32> {
    let mut handle: HKEY = null_mut();
    // SAFETY: a NUL-terminated name and a place for the handle
    match unsafe { RegOpenKeyExW(root, wide(key).as_ptr(), 0, KEY_READ | KEY_WOW64_32KEY, &mut handle) } {
        0 => Ok(Some(Key(handle))),
        2 | 3 => Ok(None), // file or path not found
        e => Err(e),
    }
}

impl Key {
    /// The names of the keys directly under this one.
    pub fn subkeys(&self) -> Vec<String> {
        let mut out = Vec::new();
        for i in 0..10_000 {
            // a key's name is at most 255 characters
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            // SAFETY: the buffer and its length in characters match; the optional outputs are left out
            if unsafe { RegEnumKeyExW(self.0, i, name.as_mut_ptr(), &mut len, null(), null_mut(), null_mut(), null_mut()) } != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..(len as usize).min(name.len())]));
        }
        out
    }

    /// A text value of the sub-key `key`.
    pub fn string(&self, key: &str, value: &str) -> Option<String> {
        reg_str(self.0, key, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keys that every Windows has, in both views of the registry. They are only read.
    #[test]
    fn windows_own_keys_are_read() {
        let number = |s: Option<String>| s.is_some_and(|s| s.chars().all(|c| c.is_ascii_digit()));
        let version = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        assert!(number(reg_str(HKEY_LOCAL_MACHINE, version, "CurrentBuild")));
        assert_eq!((reg_str(HKEY_LOCAL_MACHINE, version, "CinderExampleMissing"), reg_str(HKEY_LOCAL_MACHINE, r"SOFTWARE\CinderExampleMissing", "x")), (None, None));
        assert!(matches!(open32(HKEY_LOCAL_MACHINE, r"SOFTWARE\CinderExampleMissing"), Ok(None)));
        let microsoft = open32(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft").ok().flatten().unwrap();
        let names = microsoft.subkeys();
        assert!(names.len() > 1 && names.iter().any(|n| n == "Windows NT"), "{} names", names.len());
        assert!(number(microsoft.string(r"Windows NT\CurrentVersion", "CurrentBuild")));
    }
}
