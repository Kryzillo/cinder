//! The firmware's SMBIOS tables, which Windows hands over raw: the installed memory modules and the board's slots.

use crate::sampler::{Dimm, unset};

/// Installed memory modules (type 17 structures) and the slots of the system memory arrays (type 16), from a raw
/// SMBIOS table. Serial numbers and asset tags are never read.
pub fn memory(t: &[u8]) -> (Vec<Dimm>, u32) {
    let (mut dimms, mut slots) = (Vec::new(), 0);
    let mut i = 0;
    while i + 4 <= t.len() {
        let (ty, len) = (t[i], t[i + 1] as usize);
        if len < 4 || i + len > t.len() {
            break; // a broken table: stop rather than read garbage
        }
        let s = &t[i..i + len];
        // its strings follow the formatted area, each ending in a NUL, the set in a second NUL
        let rest = &t[i + len..];
        let end = rest.windows(2).position(|w| w == [0, 0]).map_or(rest.len(), |p| p + 2);
        let strings: Vec<&[u8]> = rest[..end].split(|c| *c == 0).collect();
        let byte = |o: usize| s.get(o).copied().unwrap_or(0);
        let word = |o: usize| s.get(o..o + 2).map_or(0, |x| u16::from_le_bytes([x[0], x[1]]));
        let dword = |o: usize| s.get(o..o + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
        let text = |o: usize| {
            let n = byte(o) as usize;
            let v = if n == 0 { String::new() } else { strings.get(n - 1).map_or(String::new(), |x| String::from_utf8_lossy(x).trim().to_string()) };
            if unset(&v) { String::new() } else { v }
        };
        match ty {
            // a physical memory array used for system memory (not flash or video memory)
            16 if byte(0x05) == 3 => slots += word(0x0D) as u32,
            17 => {
                let mb = match word(0x0C) {
                    0 | 0xFFFF => 0.0,
                    0x7FFF => (dword(0x1C) & 0x7FFF_FFFF) as f32, // Extended Size, in MB
                    x if x & 0x8000 != 0 => (x & 0x7FFF) as f32 / 1024.0, // in KB
                    x => x as f32,
                };
                // 0xFFFF: the real value is in the extended field (SMBIOS 3.3)
                let speed = |o: usize, ext: usize| if word(o) == 0xFFFF { dword(ext) } else { word(o) as u32 };
                if mb > 0.0 {
                    dimms.push(Dimm {
                        locator: text(0x10),
                        name: [text(0x17), text(0x1A)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "),
                        size_gb: mb / 1024.0,
                        kind: kind(byte(0x12)).into(),
                        mts: speed(0x20, 0x58),
                        rated_mts: speed(0x15, 0x54),
                        volts: word(0x26) as f32 / 1000.0,
                        form: form(byte(0x0E)).into(),
                        rank: (byte(0x1B) & 0x0F) as u32,
                    });
                }
            }
            127 => break, // end of table
            _ => {}
        }
        i += len + end;
    }
    (dimms, slots)
}

/// The error-correction code of the system memory array (type 16, byte 6: see `health::ECC_KINDS`); None when the
/// table has no such array.
pub fn ecc(t: &[u8]) -> Option<u8> {
    let mut i = 0;
    while i + 4 <= t.len() {
        let (ty, len) = (t[i], t[i + 1] as usize);
        if len < 4 || i + len > t.len() || ty == 127 {
            break;
        }
        // an array used for system memory (not flash or video memory), as `memory` counts them
        if ty == 16 && len > 6 && t[i + 5] == 3 {
            return Some(t[i + 6]);
        }
        let rest = &t[i + len..];
        i += len + rest.windows(2).position(|w| w == [0, 0]).map_or(rest.len(), |p| p + 2);
    }
    None
}

/// SMBIOS memory type, by the names Linux's udev uses.
fn kind(code: u8) -> &'static str {
    match code {
        0x0F => "SDRAM",
        0x12 => "DDR",
        0x13 => "DDR2",
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => "",
    }
}

/// SMBIOS form factor, by the names Linux's udev uses.
fn form(code: u8) -> &'static str {
    match code {
        0x05 => "Chip",
        0x09 => "DIMM",
        0x0B => "Row Of Chips",
        0x0C => "RIMM",
        0x0D => "SODIMM",
        0x0F => "FB-DIMM",
        0x10 => "Die",
        0x11 => "CAMM",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A structure: its formatted area (type, length and handle added) and strings.
    fn structure(ty: u8, fields: &[(usize, &[u8])], len: usize, strings: &[&str]) -> Vec<u8> {
        let mut s = vec![0u8; len];
        s[0] = ty;
        s[1] = len as u8;
        for (o, bytes) in fields {
            s[*o..*o + bytes.len()].copy_from_slice(bytes);
        }
        for t in strings {
            s.extend_from_slice(t.as_bytes());
            s.push(0);
        }
        if strings.is_empty() {
            s.push(0);
        }
        s.push(0);
        s
    }

    #[test]
    fn memory_modules_from_smbios() {
        let mut t = structure(0, &[], 0x18, &["American Megatrends Inc."]); // BIOS: skipped
        t.extend(structure(16, &[(0x05, &[3]), (0x0D, &4u16.to_le_bytes())], 0x17, &[]));
        t.extend(structure(16, &[(0x05, &[4]), (0x0D, &1u16.to_le_bytes())], 0x17, &[])); // video memory: not slots
        // an empty slot
        t.extend(structure(17, &[(0x10, &[1]), (0x17, &[2])], 0x28, &["DIMM_A1", "Not Specified"]));
        // DDR4, 16 GB, 3200 rated, running at 2133, 1.2 V, dual rank; its serial number and asset tag must stay out
        let ddr4: &[(usize, &[u8])] = &[
            (0x0C, &16384u16.to_le_bytes()), (0x0E, &[0x09]), (0x10, &[1]), (0x12, &[0x1A]), (0x15, &3200u16.to_le_bytes()),
            (0x17, &[2]), (0x18, &[3]), (0x19, &[4]), (0x1A, &[5]), (0x1B, &[2]), (0x20, &2133u16.to_le_bytes()), (0x26, &1200u16.to_le_bytes()),
        ];
        t.extend(structure(17, ddr4, 0x28, &["DIMM_A2", "Team Group Inc", "TEST0001", "TESTASSET1", "TEAMGROUP-UD4-3600 "]));
        // DDR5 sized and clocked in the extended fields, its strings unset
        let ddr5: &[(usize, &[u8])] = &[
            (0x0C, &0x7FFFu16.to_le_bytes()), (0x1C, &65536u32.to_le_bytes()), (0x0E, &[0x0D]), (0x12, &[0x22]),
            (0x15, &0xFFFFu16.to_le_bytes()), (0x54, &8000u32.to_le_bytes()), (0x20, &0xFFFFu16.to_le_bytes()), (0x58, &6400u32.to_le_bytes()), (0x17, &[1]),
        ];
        t.extend(structure(17, ddr5, 0x5C, &["Unknown"]));
        t.extend(structure(127, &[], 4, &[]));
        t.extend(structure(17, ddr4, 0x28, &["after the end"]));
        let (dimms, slots) = memory(&t);
        assert_eq!(slots, 4);
        let want = Dimm {
            locator: "DIMM_A2".into(),
            name: "Team Group Inc TEAMGROUP-UD4-3600".into(),
            size_gb: 16.0,
            kind: "DDR4".into(),
            mts: 2133,
            rated_mts: 3200,
            volts: 1.2,
            form: "DIMM".into(),
            rank: 2,
        };
        let ddr5 = Dimm { size_gb: 64.0, kind: "DDR5".into(), mts: 6400, rated_mts: 8000, form: "SODIMM".into(), ..Default::default() };
        assert_eq!(dimms, [want, ddr5]);
    }

    #[test]
    fn error_correction_of_the_system_memory_array() {
        let bios = structure(0, &[], 0x18, &["Example Firmware Inc."]);
        let array = |usage: u8, ec: u8| structure(16, &[(0x05, &[usage]), (0x06, &[ec]), (0x0D, &4u16.to_le_bytes())], 0x17, &[]);
        // video memory's array comes first and isn't the answer; the system memory's is
        let table = |ec: u8| [bios.clone(), array(4, 6), array(3, ec), structure(127, &[], 4, &[])].concat();
        assert_eq!([ecc(&table(3)), ecc(&table(6)), ecc(&table(5)), ecc(&table(2))], [Some(3), Some(6), Some(5), Some(2)]);
        assert_eq!(crate::health::ECC_KINDS[ecc(&table(6)).unwrap() as usize], "Multi-bit ECC");
        // no system memory array, an array after the end marker, a broken table: not known
        assert_eq!(ecc(&[bios.clone(), array(4, 6)].concat()), None);
        assert_eq!(ecc(&[structure(127, &[], 4, &[]), array(3, 6)].concat()), None);
        assert_eq!(ecc(&[]), None);
        assert_eq!(ecc(&[16, 2, 0, 0, 0, 3, 6]), None);
        assert_eq!(ecc(&[16, 0x17, 0, 0, 0, 3, 6]), None);
        assert_eq!(ecc(&structure(16, &[(0x05, &[3])], 6, &[])), None, "an array too short to say");
    }

    #[test]
    fn damaged_tables_are_read_without_a_panic() {
        let module: &[(usize, &[u8])] = &[(0x0C, &16384u16.to_le_bytes()), (0x10, &[1]), (0x12, &[0x1A]), (0x15, &3200u16.to_le_bytes()), (0x17, &[2]), (0x1A, &[3])];
        let good = [
            structure(0, &[], 0x18, &["Example Firmware Inc."]),
            structure(16, &[(0x05, &[3]), (0x06, &[6]), (0x0D, &4u16.to_le_bytes())], 0x17, &[]),
            structure(17, module, 0x28, &["DIMM_A2", "Example", "EXAMPLE-3600"]),
            structure(17, module, 0x5C, &["DIMM_B2", "Example", "EXAMPLE-3600"]),
            structure(127, &[], 4, &[]),
        ].concat();
        assert_eq!((memory(&good).0.len(), ecc(&good)), (2, Some(6)));
        let mut rng = crate::bench::engine::Rng::new(1);
        for _ in 0..5_000 {
            let b = crate::edid::tests::damage(&mut rng, &good);
            assert!(memory(&b).0.iter().all(|d| d.size_gb.is_finite() && d.volts.is_finite()), "{b:?}");
            ecc(&b);
        }
    }

    #[test]
    fn broken_tables_stop() {
        assert_eq!(memory(&[]), (Vec::new(), 0));
        assert_eq!(memory(&[17, 2, 0, 0, 0, 0]), (Vec::new(), 0)); // a length under 4
        assert_eq!(memory(&[17, 0x28, 0, 0]), (Vec::new(), 0)); // cut short
        // a module whose strings never end
        let mut t = structure(17, &[(0x0C, &1024u16.to_le_bytes()), (0x10, &[1])], 0x28, &[]);
        t.truncate(0x28);
        t.extend_from_slice(b"DIMM");
        assert_eq!(memory(&t).0[0].locator, "DIMM");
    }
}
