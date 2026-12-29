//! A game's cover as pixels: read and shrunk on a worker thread, never by the window.

use std::path::Path;

/// A cover is a few hundred KB; a file far larger is not one.
pub const MAX_FILE: u64 = 8 << 20;
/// Twice a tile's size on screen, so a cover stays sharp on a high-DPI display.
const MAX_W: u32 = 300;
const MAX_H: u32 = 450;

/// The picture in a JPEG or PNG file, shrunk to a tile's size. None for anything else: the tile shows the name.
pub fn decode(path: &Path) -> Option<egui::ColorImage> {
    let bytes = super::read_small(path, MAX_FILE).filter(|b| !torn_palette(b))?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    // a file that claims to be huge is refused before anything is allocated for it
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(4096), Some(4096), Some(128 << 20));
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let img = if img.width() > MAX_W || img.height() > MAX_H { img.thumbnail(MAX_W, MAX_H) } else { img };
    let rgba = img.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

/// Whether this is a PNG whose palette isn't whole colours of 3 bytes: png 0.18.1 panics on one, which closes Cinder.
/// shortcut: only for that panic, drop it once a png release has image-png's fix #682.
fn torn_palette(b: &[u8]) -> bool {
    let mut rest = b.strip_prefix(b"\x89PNG\r\n\x1a\n").unwrap_or_default();
    // chunks: the data's length, a name, the data, a checksum of 4 bytes
    while let Some((head, data)) = rest.split_first_chunk::<8>() {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if head[4..] == *b"PLTE" {
            return !len.is_multiple_of(3);
        }
        rest = data.get(len.saturating_add(4)..).unwrap_or_default();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::tests::{put, scratch};
    use image::{ExtendedColorType, ImageEncoder};

    #[test]
    fn covers_decode_and_shrink() {
        let tmp = scratch("art");
        let picture = |w: u32, h: u32| [40u8, 90, 200].repeat((w * h) as usize);
        let (mut jpeg, mut png, mut small) = (Vec::new(), Vec::new(), Vec::new());
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).write_image(&picture(600, 900), 600, 900, ExtendedColorType::Rgb8).unwrap();
        image::codecs::png::PngEncoder::new(&mut png).write_image(&picture(920, 430), 920, 430, ExtendedColorType::Rgb8).unwrap();
        image::codecs::png::PngEncoder::new(&mut small).write_image(&picture(150, 150), 150, 150, ExtendedColorType::Rgb8).unwrap();
        // the name says nothing: the content does
        for (name, bytes, size) in [("cover.jpg", &jpeg, [300, 450]), ("header.jpg", &png, [300, 140]), ("logo.png", &small, [150, 150])] {
            put(&tmp.join(name), bytes);
            let img = decode(&tmp.join(name)).unwrap_or_else(|| panic!("{name} didn't decode"));
            assert_eq!(img.resolution(), size, "{name}");
            let p = img.pixels()[img.pixels().len() / 2];
            assert!(p.r().abs_diff(40) < 12 && p.g().abs_diff(90) < 12 && p.b().abs_diff(200) < 12 && p.a() == 255, "{name}: {p:?}");
        }
        // no picture: a missing file, an empty one, text, a file cut off in its header, a format Cinder doesn't read, a folder
        put(&tmp.join("empty.jpg"), "");
        put(&tmp.join("text.png"), "not a picture");
        put(&tmp.join("cut.jpg"), &jpeg[..40]);
        put(&tmp.join("icon.ico"), [0u8, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 22, 0, 0, 0]);
        // a palette that isn't whole colours (4 bytes): the png crate panics on it, which would close Cinder. The same
        // 1×1 picture with a whole one decodes
        let indexed = |palette: &[u8]| [&[137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 3, 0, 0, 0, 40, 203, 52, 187], palette, &[0, 0, 0, 13, 73, 68, 65, 84, 120, 1, 1, 2, 0, 253, 255, 0, 0, 0, 2, 0, 1, 126, 5, 13, 210, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130]].concat();
        put(&tmp.join("torn.png"), indexed(&[0, 0, 0, 4, 80, 76, 84, 69, 255, 0, 0, 7, 244, 194, 61, 40]));
        put(&tmp.join("whole.png"), indexed(&[0, 0, 0, 3, 80, 76, 84, 69, 255, 0, 0, 25, 226, 9, 55]));
        assert_eq!(decode(&tmp.join("whole.png")).map(|i| (i.resolution(), i.pixels()[0].to_array())), Some(([1, 1], [255, 0, 0, 255])));
        for name in ["missing.jpg", "empty.jpg", "text.png", "cut.jpg", "icon.ico", "torn.png", "."] {
            assert!(decode(&tmp.join(name)).is_none(), "{name}");
        }
        // a header that claims a picture far too large is refused, not allocated
        let mut huge = small.clone();
        huge[16..24].copy_from_slice(&[0, 0, 0x80, 0, 0, 0, 0x80, 0]);
        put(&tmp.join("huge.png"), &huge);
        assert!(decode(&tmp.join("huge.png")).is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
