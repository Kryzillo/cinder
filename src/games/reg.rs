//! The little of Windows' registry the launchers' records need: a text value, and the names of a key's sub-keys.

use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Registry::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// A text value of `key` under `root`; none when the key or the value isn't there, isn't text, or is empty.
pub fn string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    // a path can be long: ask how long first
    let mut size = 0u32;
    // SAFETY: no buffer is given, so only the size (in bytes) is written
    if unsafe { RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), &mut size) } != 0 {
        return None;
    }
    let mut buf = vec![0u16; size as usize / 2 + 1];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: the buffer and its size in bytes match
    let r = unsafe { RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr().cast(), &mut size) };
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (r == 0).then(|| String::from_utf16_lossy(&buf[..end]).trim().to_string()).filter(|s| !s.is_empty())
}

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
        string(self.0, key, value)
    }
}
