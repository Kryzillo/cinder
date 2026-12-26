//! EDID, the bytes a monitor describes itself with: maker, name, size, native mode and refresh range, plus HDR, HDMI
//! link and variable refresh support from its CTA-861 and DisplayID extensions. Serial numbers (the ID serial and
//! the 0xFF descriptor) are never read, so they can't reach the screen, a report or the clipboard.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edid {
    /// Three-letter PNP maker code ("GSM").
    pub maker: String,
    /// The monitor's own name (descriptor 0xFC).
    pub name: Option<String>,
    /// Year made (or the model year).
    pub year: Option<u16>,
    /// Width and height in cm.
    pub size_cm: Option<(u8, u8)>,
    /// The preferred mode (the first detailed timing): width, height, refresh in Hz.
    pub native: Option<(u32, u32, f64)>,
    /// Vertical refresh range in Hz and the highest pixel clock in MHz (range limits descriptor).
    pub v_range: Option<(u16, u16)>,
    pub max_pclk_mhz: Option<u32>,
    pub version: (u8, u8),
    /// EDID 1.4 digital input: bits per colour and the interface it names.
    pub bpc: Option<u8>,
    pub interface: Option<&'static str>,
    pub hdr: Option<Hdr>,
    pub bt2020: bool,
    /// HDMI: the highest TMDS clock in MHz, and FRL as (lanes, Gbit/s per lane).
    pub max_tmds_mhz: Option<u32>,
    pub frl: Option<(u8, u8)>,
    /// HDMI Forum variable refresh range in Hz (a max of 0: none stated).
    pub hdmi_vrr: Option<(u16, u16)>,
    /// HDMI auto low latency mode, and Display Stream Compression 1.2.
    pub allm: bool,
    pub dsc: bool,
    /// AMD FreeSync range in Hz, and the version of the block that states it (0: no block).
    pub freesync: Option<(u16, u16)>,
    pub freesync_version: u8,
    /// The monitor takes any rate inside `v_range` ("continuous frequency", EDID 1.4), and its range descriptor is
    /// the plain "range limits only" kind. Linux's drivers want both before they use a DisplayPort monitor's range
    /// for variable refresh (drm_get_monitor_range in drm_edid.c); amdgpu up to 6.12 makes do with the second.
    pub continuous: bool,
    pub range_only: bool,
    /// VESA Adaptive-Sync range in Hz (DisplayID 2.x Adaptive-Sync block).
    pub adaptive_sync: Option<(u16, u16)>,
}

/// CTA-861 HDR static metadata: the HDR transfer functions taken, and brightness in nits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hdr {
    pub pq: bool,
    pub hlg: bool,
    pub max_nits: Option<f32>,
    pub avg_nits: Option<f32>,
    pub min_nits: Option<f32>,
}

const HEADER: [u8; 8] = [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0];

fn sums_to_zero(block: &[u8]) -> bool {
    block.iter().fold(0u8, |s, b| s.wrapping_add(*b)) == 0
}

/// None when `b` isn't an EDID (too short, wrong header, or a base block that fails its checksum). A damaged
/// extension block is skipped rather than trusted.
pub fn parse(b: &[u8]) -> Option<Edid> {
    let base = b.get(..128)?;
    if base[..8] != HEADER || !sums_to_zero(base) {
        return None;
    }
    let id = u16::from_be_bytes([base[8], base[9]]);
    let letter = |shift: u16| char::from(b'@' + (id >> shift & 0x1F) as u8);
    let mut e = Edid {
        maker: [10, 5, 0].map(letter).iter().collect(),
        // bytes 12-15 (the ID serial number) are skipped on purpose
        year: (base[17] > 0).then(|| 1990 + base[17] as u16),
        size_cm: (base[21] > 0 && base[22] > 0).then_some((base[21], base[22])),
        native: timing(&base[54..72]),
        version: (base[18], base[19]),
        // before EDID 1.4 this bit meant something else (default GTF)
        continuous: (base[18], base[19]) >= (1, 4) && base[24] & 1 != 0,
        ..Default::default()
    };
    if base[20] & 0x80 != 0 && e.version >= (1, 4) {
        e.bpc = [None, Some(6), Some(8), Some(10), Some(12), Some(14), Some(16), None][(base[20] >> 4 & 7) as usize];
        e.interface = match base[20] & 0x0F {
            1 => Some("DVI"),
            2 | 3 => Some("HDMI"),
            5 => Some("DisplayPort"),
            _ => None,
        };
    }
    for d in base[54..126].chunks_exact(18).filter(|d| d[..3] == [0, 0, 0]) {
        match d[3] {
            // a long name can carry on in a second name descriptor
            0xFC => e.name.get_or_insert_default().push_str(&text(&d[5..])),
            0xFD => {
                // EDID 1.4 can add 255 to the vertical limits
                let lo = d[5] as u16 + if d[4] & 3 == 3 { 255 } else { 0 };
                let hi = d[6] as u16 + if d[4] & 2 != 0 { 255 } else { 0 };
                e.v_range = (lo > 0 && hi >= lo).then_some((lo, hi));
                e.max_pclk_mhz = (d[9] > 0).then(|| d[9] as u32 * 10);
                e.range_only = d[10] == 0x01;
            }
            _ => {} // 0xFF is the serial number: left alone
        }
    }
    e.name = e.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    // shortcut: a DisplayID extension's timing blocks are skipped, so a mode listed only there (some 240 Hz and
    // faster monitors) doesn't show; read them if testers miss them
    for block in b[128..].chunks_exact(128).take(base[126] as usize).filter(|block| sums_to_zero(block)) {
        match block[0] {
            0x02 => cta(&mut e, block),
            0x70 => displayid(&mut e, block),
            _ => {}
        }
    }
    Some(e)
}

/// Width, height and refresh rate of an 18-byte detailed timing; None for a display descriptor.
/// shortcut: an interlaced preferred mode (old 1080i TVs) reads as half its height; handle bit 7 of byte 17 if one shows up
fn timing(d: &[u8]) -> Option<(u32, u32, f64)> {
    let clock_hz = u16::from_le_bytes([d[0], d[1]]) as f64 * 10_000.0;
    let (w, h_blank) = (d[2] as u32 | (d[4] as u32 & 0xF0) << 4, d[3] as u32 | (d[4] as u32 & 0x0F) << 8);
    let (h, v_blank) = (d[5] as u32 | (d[7] as u32 & 0xF0) << 4, d[6] as u32 | (d[7] as u32 & 0x0F) << 8);
    let total = ((w + h_blank) * (h + v_blank)) as f64;
    (clock_hz > 0.0 && total > 0.0 && w > 0 && h > 0).then(|| (w, h, clock_hz / total))
}

/// A descriptor's text: up to a line feed, printable ASCII only.
fn text(b: &[u8]) -> String {
    b.iter().take_while(|c| **c != 0x0A).filter(|c| c.is_ascii_graphic() || **c == b' ').map(|c| *c as char).collect()
}

const HDMI_LLC: u32 = 0x000C03;
const HDMI_FORUM: u32 = 0xC45DD8;
const AMD: u32 = 0x00001A;

/// A CTA-861 extension's data blocks (each starts with a tag and length byte).
fn cta(e: &mut Edid, b: &[u8]) {
    // byte 2: where detailed timings start, so data blocks end
    let end = (b[2] as usize).clamp(4, 127);
    let mut i = 4;
    while i < end {
        let len = (b[i] & 0x1F) as usize;
        if i + len >= end {
            break;
        }
        let d = &b[i..=i + len];
        let byte = |n: usize| d.get(n).copied().unwrap_or(0);
        match (b[i] >> 5, byte(1)) {
            (3, _) if len >= 3 => match u32::from_le_bytes([d[1], d[2], d[3], 0]) {
                HDMI_LLC => tmds(e, byte(7)),
                HDMI_FORUM => forum(e, d),
                AMD => amd(e, d),
                _ => {}
            },
            (7, 5) => e.bt2020 |= byte(2) & 0xE0 != 0, // BT.2020 cYCC, YCC or RGB
            (7, 6) => e.hdr = Some(hdr(d)),
            (7, 0x79) => forum(e, d), // HDMI Forum's sink capability block
            _ => {}
        }
        i += len + 1;
    }
}

/// AMD's FreeSync block, laid out as Linux reads it (struct amd_vsdb_v1/v2/v3_payload in drm_edid.c): version,
/// feature flags, lowest rate, highest rate. Version 3 states the highest rate again in ten bits (twelve in its
/// longest form), since one byte stops at 255 Hz.
fn amd(e: &mut Edid, d: &[u8]) {
    let byte = |n: usize| d.get(n).copied().unwrap_or(0) as u16;
    let wide = byte(14) | (byte(15) & 3) << 8 | (byte(21) & 3) << 10;
    let (lo, hi) = (byte(6), if byte(4) >= 3 && wide > 0 { wide } else { byte(7) });
    if lo > 0 && hi > lo {
        (e.freesync, e.freesync_version) = (Some((lo, hi)), byte(4) as u8);
    }
}

/// A DisplayID extension: [0x70, version, section length, product type, extension count], then data blocks of
/// [tag, revision, length, payload…]. Only DisplayID 2.x's Adaptive-Sync block (tag 0x2B) is read, as edid-decode
/// reads it: descriptors of 6 bytes or more, each [flags, .., lowest rate, highest rate − 1 in ten bits, ..].
/// shortcut: the first descriptor is taken as the range; a monitor with several (rare) may list a narrower one first
fn displayid(e: &mut Edid, b: &[u8]) {
    let end = (5 + b[2] as usize).min(126);
    let mut i = 5;
    while i + 3 <= end {
        let len = b[i + 2] as usize;
        if i + 3 + len > end {
            break;
        }
        let d = &b[i..i + 3 + len];
        if b[1] >> 4 == 2 && d[0] == 0x2B && len >= 6 {
            let (lo, hi) = (d[5] as u16, 1 + (d[6] as u16 | (d[7] as u16 & 3) << 8));
            if lo > 0 && hi > lo {
                e.adaptive_sync = Some((lo, hi));
            }
        }
        i += 3 + len;
    }
}

/// A TMDS character rate in 5 MHz steps; the HDMI and HDMI Forum blocks can both state one.
fn tmds(e: &mut Edid, step: u8) {
    let mhz = step as u32 * 5;
    if mhz > 0 {
        e.max_tmds_mhz = Some(e.max_tmds_mhz.map_or(mhz, |m| m.max(mhz)));
    }
}

/// HDMI Forum's block (the vendor-specific HF-VSDB or the HF-SCDB, laid out the same from byte 4): HDMI 2.x link
/// speed and gaming features.
fn forum(e: &mut Edid, d: &[u8]) {
    let byte = |n: usize| d.get(n).copied().unwrap_or(0);
    tmds(e, byte(5));
    e.frl = match byte(7) >> 4 {
        1 => Some((3, 3)),
        2 => Some((3, 6)),
        3 => Some((4, 6)),
        4 => Some((4, 8)),
        5 => Some((4, 10)),
        6 => Some((4, 12)),
        _ => e.frl,
    };
    e.allm |= byte(8) & 0x02 != 0;
    let (lo, hi) = ((byte(9) & 0x3F) as u16, (byte(9) as u16 >> 6) << 8 | byte(10) as u16);
    if lo > 0 {
        e.hdmi_vrr = Some((lo, hi));
    }
    e.dsc |= byte(11) & 0x80 != 0;
}

/// HDR static metadata: [tag, 6, EOTFs, metadata types, max, max frame average, min luminance codes].
fn hdr(d: &[u8]) -> Hdr {
    let code = |n: usize| d.get(n).copied().filter(|c| *c > 0);
    let nits = |c: u8| 50.0 * 2f32.powf(c as f32 / 32.0);
    let max = code(4).map(nits);
    let eotf = d.get(2).copied().unwrap_or(0);
    Hdr {
        pq: eotf & 4 != 0,
        hlg: eotf & 8 != 0,
        max_nits: max,
        avg_nits: code(5).map(nits),
        min_nits: max.zip(d.get(6)).map(|(m, c)| m * (*c as f32 / 255.0).powi(2) / 100.0),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Puts each block's checksum right (its last byte).
    pub fn seal(b: &mut [u8]) {
        for block in b.chunks_exact_mut(128) {
            block[127] = 0;
            block[127] = 0u8.wrapping_sub(block.iter().fold(0u8, |s, x| s.wrapping_add(*x)));
        }
    }

    /// `good` with a few places damaged: a byte changed or set to 0xFF, a piece repeated, the end cut off.
    pub fn damage(rng: &mut crate::bench::engine::Rng, good: &[u8]) -> Vec<u8> {
        let mut b = good.to_vec();
        for _ in 0..1 + rng.next() % 6 {
            let at = rng.next() as usize % b.len().max(1);
            match rng.next() % 16 {
                0 => b.truncate(at),
                1 => {
                    let piece = b[at..b.len().min(at + 40)].to_vec();
                    b.splice(at..at, piece);
                }
                2..5 if at < b.len() => b[at] = 0xFF,
                _ if at < b.len() => b[at] = rng.next() as u8,
                _ => {}
            }
        }
        b
    }

    /// What a monitor hands over is its own, and a panic here would close Cinder at every start on that PC.
    #[test]
    fn damaged_blocks_are_read_without_a_panic() {
        let hdr: &[u8] = &[0xE6, 0x06, 0x0D, 0x01, 138, 115, 20];
        let hdmi: &[u8] = &[0x67, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x38, 68];
        let forum: &[u8] = &[0x6B, 0xD8, 0x5D, 0xC4, 0x01, 120, 0x80, 0x60, 0x02, 0x40 | 40, 0x20, 0x80];
        let amd: &[u8] = &[0x6F, 0x1A, 0x00, 0x00, 0x03, 0x01, 48, 255, 0x00, 0x00, 0, 0, 0, 0, 0x68, 0x01];
        let mut good = sample("Example 27A", &[hdr, hdmi, forum, amd]);
        good.extend(displayid_block(&[&[0x20, 0x00, 4, 1, 2, 3, 4], &[0x2B, 0x00, 6, 0x01, 0, 48, 239, 0, 0]]));
        good[126] = 2;
        seal(&mut good);
        let e = parse(&good).unwrap();
        assert!(e.hdr.is_some() && e.freesync.is_some() && e.adaptive_sync.is_some(), "both extensions are read");
        let (mut rng, mut read) = (crate::bench::engine::Rng::new(1), 0);
        for _ in 0..5_000 {
            let mut b = damage(&mut rng, &good);
            // the header and the checksums are put right, or nearly all of it would stop at those checks
            let n = b.len().min(8);
            b[..n].copy_from_slice(&HEADER[..n]);
            seal(&mut b);
            let Some(e) = parse(&b) else { continue };
            read += 1;
            let hdr = e.hdr.map_or([None; 3], |h| [h.max_nits, h.avg_nits, h.min_nits]);
            assert!(e.native.is_none_or(|n| n.2.is_finite()) && hdr.iter().flatten().all(|n| n.is_finite()), "{b:?}");
        }
        assert!(read > 3_000, "most got past the checks: {read}");
    }

    fn descriptor(tag: u8, body: &[u8]) -> [u8; 18] {
        let mut d = [0u8; 18];
        d[3] = tag;
        d[5..5 + body.len()].copy_from_slice(body);
        d
    }

    /// A made-up monitor from maker "XYZ": 60 × 34 cm, 2560×1440 at 59.95 Hz preferred, 48–165 Hz, EDID 1.4
    /// DisplayPort at 10 bits, an ID serial and a serial descriptor that must never come out, and `blocks` as
    /// CTA-861 data blocks in one extension (none when empty).
    pub fn sample(name: &str, blocks: &[&[u8]]) -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b[..8].copy_from_slice(&HEADER);
        let l = |c: u8| (c - b'@') as u16;
        b[8..10].copy_from_slice(&(l(b'X') << 10 | l(b'Y') << 5 | l(b'Z')).to_be_bytes());
        b[10..16].copy_from_slice(&[0x34, 0x12, 0x78, 0x56, 0x34, 0x12]); // product code, then the ID serial
        (b[16], b[17], b[18], b[19], b[20], b[21], b[22]) = (10, 32, 1, 4, 0x80 | 0x30 | 0x05, 60, 34);
        // CVT reduced blanking 2560×1440: 241.5 MHz, 2720 × 1481 total
        b[54..72].copy_from_slice(&[0x56, 0x5E, 0x00, 0xA0, 0xA0, 0xA0, 0x29, 0x50, 0x30, 0x20, 0x35, 0x00, 0x58, 0x54, 0x21, 0x00, 0x00, 0x1A]);
        b[72..90].copy_from_slice(&descriptor(0xFD, &[48, 165, 30, 250, 60, 0x01, 0x0A, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20]));
        let mut n = name.as_bytes().to_vec();
        n.push(0x0A);
        n.resize(13, 0x20);
        b[90..108].copy_from_slice(&descriptor(0xFC, &n));
        b[108..126].copy_from_slice(&descriptor(0xFF, b"SERIAL12345\x0A\x20"));
        if !blocks.is_empty() {
            b[126] = 1;
            let mut c = vec![0u8; 128];
            (c[0], c[1]) = (0x02, 3);
            let mut i = 4;
            for d in blocks {
                c[i..i + d.len()].copy_from_slice(d);
                i += d.len();
            }
            c[2] = i as u8;
            b.extend(c);
        }
        seal(&mut b);
        b
    }

    #[test]
    fn base_block() {
        let e = parse(&sample("Example 27Q", &[])).unwrap();
        assert_eq!(e.maker, "XYZ");
        assert_eq!(e.name.as_deref(), Some("Example 27Q"));
        assert_eq!((e.year, e.size_cm, e.version), (Some(2022), Some((60, 34)), (1, 4)));
        let (w, h, hz) = e.native.unwrap();
        assert_eq!((w, h), (2560, 1440));
        assert!((hz - 59.95).abs() < 0.01, "{hz}");
        assert_eq!((e.v_range, e.max_pclk_mhz), (Some((48, 165)), Some(600)));
        assert_eq!((e.bpc, e.interface), (Some(10), Some("DisplayPort")));
        assert_eq!((e.hdr.is_none(), e.frl, e.freesync), (true, None, None));
    }

    #[test]
    fn serial_numbers_never_come_out() {
        let e = parse(&sample("Example 27Q", &[])).unwrap();
        let seen = format!("{e:?}");
        // the descriptor's text, and the ID serial as a number either way round
        for s in ["SERIAL", "12345", "305419896", "2018915346"] {
            assert!(!seen.contains(s), "{s} in {seen}");
        }
    }

    #[test]
    fn range_limits_above_255_hz() {
        let mut b = sample("Fast", &[]);
        (b[72 + 4], b[72 + 6]) = (0x02, 105); // max + 255
        seal(&mut b);
        assert_eq!(parse(&b).unwrap().v_range, Some((48, 360)));
    }

    #[test]
    fn hdr_and_hdmi_2_1() {
        let hdr: &[u8] = &[0xE6, 0x06, 0x0D, 0x01, 138, 115, 20]; // SDR, PQ, HLG; ~993 / ~604 nits
        let colorimetry: &[u8] = &[0xE3, 0x05, 0xC0, 0x00];
        let hdmi: &[u8] = &[0x67, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x38, 68]; // 340 MHz
        // HF-VSDB: 600 MHz, FRL 4 × 12 Gbit/s, ALLM, VRR 40–288 Hz (the max needs its two upper bits), DSC 1.2
        let forum: &[u8] = &[0x6B, 0xD8, 0x5D, 0xC4, 0x01, 120, 0x80, 0x60, 0x02, 0x40 | 40, 0x20, 0x80];
        let e = parse(&sample("Example TV", &[hdr, colorimetry, hdmi, forum])).unwrap();
        let h = e.hdr.unwrap();
        assert!(h.pq && h.hlg);
        assert!((h.max_nits.unwrap() - 993.5).abs() < 0.5, "{:?}", h.max_nits);
        assert!((h.avg_nits.unwrap() - 603.7).abs() < 0.5, "{:?}", h.avg_nits);
        assert!((h.min_nits.unwrap() - 0.0611).abs() < 0.001, "{:?}", h.min_nits);
        assert!(e.bt2020 && e.allm && e.dsc);
        assert_eq!((e.max_tmds_mhz, e.frl, e.hdmi_vrr), (Some(600), Some((4, 12)), Some((40, 288))));
    }

    #[test]
    fn freesync_range() {
        let amd: &[u8] = &[0x68, 0x1A, 0x00, 0x00, 0x01, 0x01, 48, 144, 0x00];
        let e = parse(&sample("Example 24F", &[amd])).unwrap();
        assert_eq!((e.freesync, e.freesync_version), (Some((48, 144)), 1));
        // version 3: the top rate moves to ten bits at bytes 14-15 (360 Hz here), and to twelve with byte 21
        let v3: &[u8] = &[0x6F, 0x1A, 0x00, 0x00, 0x03, 0x01, 48, 255, 0x00, 0x00, 0, 0, 0, 0, 0x68, 0x01];
        let e = parse(&sample("Example 25X", &[v3])).unwrap();
        assert_eq!((e.freesync, e.freesync_version), (Some((48, 360)), 3));
        let mut long = v3.to_vec();
        long.extend([0, 0, 0, 0, 0, 0x01]);
        long[0] = 0x60 | 21;
        assert_eq!(parse(&sample("Example 25X", &[&long])).unwrap().freesync, Some((48, 360 + 1024)));
        // a version 3 block that leaves the wide field empty still has the old byte; hostile ranges are dropped
        let narrow: &[u8] = &[0x6F, 0x1A, 0x00, 0x00, 0x03, 0x01, 40, 144, 0x00, 0x00, 0, 0, 0, 0, 0, 0];
        assert_eq!(parse(&sample("Example", &[narrow])).unwrap().freesync, Some((40, 144)));
        for bad in [&[0x68, 0x1A, 0x00, 0x00, 0x01, 0x01, 0, 144, 0x00][..], &[0x68, 0x1A, 0x00, 0x00, 0x01, 0x01, 144, 48, 0x00], &[0x63, 0x1A, 0x00, 0x00]] {
            let e = parse(&sample("Example", &[bad])).unwrap();
            assert_eq!((e.freesync, e.freesync_version), (None, 0), "{bad:?}");
        }
    }

    #[test]
    fn continuous_range_flags() {
        // the sample's range descriptor is the "range limits only" kind; its base block doesn't claim continuous frequency
        let mut b = sample("Example 27Q", &[]);
        let e = parse(&b).unwrap();
        assert_eq!((e.continuous, e.range_only), (false, true));
        (b[24], b[72 + 10]) = (b[24] | 1, 0x04); // continuous, but a CVT range descriptor
        seal(&mut b);
        let e = parse(&b).unwrap();
        assert_eq!((e.continuous, e.range_only), (true, false));
        // EDID 1.3 uses the same bit for something else
        b[19] = 3;
        seal(&mut b);
        assert!(!parse(&b).unwrap().continuous);
    }

    /// A DisplayID 2.0 extension block holding `blocks` (each [tag, revision, length, payload…]).
    pub fn displayid_block(blocks: &[&[u8]]) -> Vec<u8> {
        let mut x = vec![0u8; 128];
        (x[0], x[1]) = (0x70, 0x20);
        let mut i = 5;
        for d in blocks {
            x[i..i + d.len()].copy_from_slice(d);
            i += d.len();
        }
        x[2] = (i - 5) as u8;
        x
    }

    #[test]
    fn displayid_adaptive_sync_block() {
        // a product ID block first, then Adaptive-Sync: native range, 48 Hz to 240 Hz (stored as 239)
        let product: &[u8] = &[0x20, 0x00, 4, 1, 2, 3, 4];
        let sync: &[u8] = &[0x2B, 0x00, 6, 0x01, 0, 48, 239, 0, 0];
        let with = |ext: Vec<u8>| {
            let mut b = sample("Example 27A", &[]);
            b[126] = 1;
            b.extend(ext);
            seal(&mut b);
            b
        };
        assert_eq!(parse(&with(displayid_block(&[product, sync]))).unwrap().adaptive_sync, Some((48, 240)));
        // above 256 Hz the top two bits are in the next byte: 360 Hz is stored as 359 = 0x167
        let fast: &[u8] = &[0x2B, 0x00, 6, 0x01, 0, 48, 0x67, 0x01, 0];
        assert_eq!(parse(&with(displayid_block(&[fast]))).unwrap().adaptive_sync, Some((48, 360)));
        // DisplayID 1.x has no such tag; a block that claims more bytes than the section holds, a short one and
        // an empty range are all left alone
        let mut v1 = displayid_block(&[sync]);
        v1[1] = 0x13;
        let mut overrun = displayid_block(&[sync]);
        overrun[5 + 2] = 200;
        let short: &[u8] = &[0x2B, 0x00, 3, 0x01, 0, 48];
        let empty: &[u8] = &[0x2B, 0x00, 6, 0x01, 0, 0, 239, 0, 0];
        for bad in [v1, overrun, displayid_block(&[short]), displayid_block(&[empty]), displayid_block(&[])] {
            assert_eq!(parse(&with(bad)).unwrap().adaptive_sync, None);
        }
        // a section length past the block's end can't read outside it
        let mut wild = displayid_block(&[sync]);
        wild[2] = 255;
        assert_eq!(parse(&with(wild)).unwrap().adaptive_sync, Some((48, 240)));
    }

    #[test]
    fn checksums_are_checked() {
        let hdr: &[u8] = &[0xE3, 0x06, 0x05, 0x01];
        let good = sample("Example", &[hdr]);
        let mut bad = good.clone();
        bad[20] ^= 1;
        assert_eq!(parse(&bad), None);
        // a damaged extension is skipped, the base block still read
        let mut bad = good.clone();
        bad[128 + 6] ^= 1;
        let e = parse(&bad).unwrap();
        assert_eq!((e.name.as_deref(), e.hdr), (Some("Example"), None));
        assert!(parse(&good).unwrap().hdr.is_some_and(|h| h.pq && h.max_nits.is_none()));
        assert_eq!(parse(&good[..100]), None);
        assert_eq!(parse(&[0u8; 128]), None);
    }
}
