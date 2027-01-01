//! A game's cover as pixels: read and shrunk on a worker thread, never by the window.

use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};
use std::path::Path;

/// A cover is a few hundred KB; a file far larger is not one.
pub const MAX_FILE: u64 = 8 << 20;
/// Twice a tile's size on screen, so a cover stays sharp on a high-DPI display.
const MAX_W: u32 = 300;
const MAX_H: u32 = 450;

/// The picture in a JPEG or PNG file, shrunk to a tile's size and upright. `crop`: a wide drawing without a title in it,
/// cut to its middle. None for anything else: the tile shows the name.
pub fn decode(path: &Path, crop: bool) -> Option<egui::ColorImage> {
    let bytes = super::read_small(path, MAX_FILE).filter(|b| !torn_palette(b))?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    // a file that claims to be huge is refused before anything is allocated for it
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(4096), Some(4096), Some(128 << 20));
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let img = match img.width() > MAX_W || img.height() > MAX_H {
        _ if crop => img.resize_to_fill(MAX_W, MAX_H, FilterType::Triangle),
        true => img.thumbnail(MAX_W, MAX_H),
        false => img,
    };
    let rgba = upright(img.to_rgba8());
    Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

/// A cover out of focus, for what is written over it: small, as it is drawn stretched.
pub fn blurred(cover: &egui::ColorImage) -> egui::ColorImage {
    let [w, h] = cover.size();
    let bytes = cover.pixels().iter().flat_map(|p| p.to_array()).collect();
    let Some(img) = RgbaImage::from_raw(w as u32, h as u32, bytes) else { return cover.clone() };
    let soft = imageops::blur(&imageops::resize(&img, 40, 60, FilterType::Triangle), 3.0);
    let soft = imageops::resize(&soft, 120, 180, FilterType::CatmullRom);
    egui::ColorImage::from_rgba_premultiplied([120, 180], soft.as_raw())
}

/// A square or wide picture in the middle of a cover's 2:3, whole: on its own color when its edge is all one, on a dark
/// shade of itself when it has no background, else on a blurred copy of itself.
fn upright(img: RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w * 5 <= h * 4 {
        return img;
    }
    let edge = || img.enumerate_pixels().filter(|(x, y, _)| *x == 0 || *y == 0 || *x == w - 1 || *y == h - 1).map(|(_, _, p)| p.0);
    let first = img.get_pixel(0, 0).0;
    let clear = edge().any(|p| p[3] < 250);
    // room around an icon without a background
    let width = if clear { w * 10 / 7 } else { w };
    let size = (width, (width * 3 / 2).max(h));
    let mut cover = if clear {
        let (sum, n) = img.pixels().filter(|p| p[3] > 127).fold(([0u64; 3], 0u64), |(s, n), p| ([s[0] + p[0] as u64, s[1] + p[1] as u64, s[2] + p[2] as u64], n + 1));
        let [r, g, b] = sum.map(|c| (c / n.max(1) / 4) as u8);
        RgbaImage::from_pixel(size.0, size.1, Rgba([r, g, b, 255]))
    } else if edge().all(|p| p.iter().zip(first).all(|(a, b)| a.abs_diff(b) < 12)) {
        RgbaImage::from_pixel(size.0, size.1, Rgba(first))
    } else {
        let tiny = image::DynamicImage::from(img.clone()).resize_to_fill(8, 12, FilterType::Triangle);
        tiny.resize_exact(size.0, size.1, FilterType::CatmullRom).to_rgba8()
    };
    imageops::overlay(&mut cover, &img, (size.0 - w) as i64 / 2, (size.1 - h) as i64 / 2);
    cover
}

/// Whether this is a PNG whose palette isn't whole colors of 3 bytes: png 0.18.1 panics on one, which closes Cinder.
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
    fn square_and_wide_pictures_become_upright_covers() {
        const BLUE: Rgba<u8> = Rgba([39, 65, 255, 255]);
        const WHITE: Rgba<u8> = Rgba([255; 4]);
        // a logo on one color: the color goes on above and below, and the logo stays whole in the middle
        let logo = RgbaImage::from_fn(90, 90, |x, y| if (30..60).contains(&x) && (30..60).contains(&y) { WHITE } else { BLUE });
        let cover = upright(logo);
        assert_eq!((cover.dimensions(), *cover.get_pixel(0, 0), *cover.get_pixel(45, 134), *cover.get_pixel(45, 67)), ((90, 135), BLUE, BLUE, WHITE));
        // an icon without a background: on a dark shade of itself, with room around it
        let icon = RgbaImage::from_fn(70, 70, |x, y| if (5..65).contains(&x) && (5..65).contains(&y) { Rgba([80, 200, 100, 255]) } else { Rgba([0; 4]) });
        let cover = upright(icon);
        assert_eq!((cover.dimensions(), *cover.get_pixel(0, 0), *cover.get_pixel(50, 75)), ((100, 150), Rgba([20, 50, 25, 255]), Rgba([80, 200, 100, 255])));
        // one with nothing in it, and pictures of a pixel or a line, don't stop it
        for (w, h) in [(1, 1), (300, 1), (3, 3)] {
            upright(RgbaImage::new(w, h));
        }
        // a drawing: whole in the middle, no part of the tile left empty; asked to, its middle fills the cover
        let halves = RgbaImage::from_fn(300, 150, |x, _| if x < 150 { BLUE } else { WHITE });
        let cover = upright(halves.clone());
        assert_eq!((cover.dimensions(), *cover.get_pixel(0, 225), *cover.get_pixel(299, 225)), ((300, 450), BLUE, WHITE));
        assert!(cover.pixels().all(|p| p[3] == 255));
        // an upright one stays as it is
        let tall = RgbaImage::from_pixel(60, 80, BLUE);
        assert_eq!(upright(tall.clone()), tall);
        let tmp = scratch("upright");
        let wide = RgbaImage::from_fn(1200, 750, |x, _| if (330..870).contains(&x) { BLUE } else { WHITE });
        std::fs::create_dir_all(&tmp).unwrap();
        wide.save(tmp.join("art.png")).unwrap();
        let cut = decode(&tmp.join("art.png"), true).unwrap();
        assert_eq!((cut.resolution(), cut.pixels()[0].to_array(), cut.pixels()[300 * 450 - 1].to_array()), ([300, 450], BLUE.0, BLUE.0));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_blurred_cover_keeps_its_colors_and_loses_its_edges() {
        let halves = egui::ColorImage::new([300, 450], (0..300 * 450).map(|i| if i % 300 < 150 { egui::Color32::BLACK } else { egui::Color32::WHITE }).collect());
        let soft = blurred(&halves);
        let row: Vec<u8> = soft.pixels()[90 * 120..91 * 120].iter().map(|p| p.r()).collect();
        assert!(row[0] < 12 && row[119] > 243 && (60..200).contains(&row[60]), "{row:?}");
        assert!(row.windows(2).all(|w| w[0].abs_diff(w[1]) < 20), "no edge: {row:?}");
    }

    #[test]
    fn covers_decode_and_shrink() {
        let tmp = scratch("art");
        let picture = |w: u32, h: u32| [40u8, 90, 200].repeat((w * h) as usize);
        let (mut jpeg, mut png, mut small) = (Vec::new(), Vec::new(), Vec::new());
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).write_image(&picture(600, 900), 600, 900, ExtendedColorType::Rgb8).unwrap();
        image::codecs::png::PngEncoder::new(&mut png).write_image(&picture(920, 430), 920, 430, ExtendedColorType::Rgb8).unwrap();
        image::codecs::png::PngEncoder::new(&mut small).write_image(&picture(150, 150), 150, 150, ExtendedColorType::Rgb8).unwrap();
        // the name says nothing: the content does
        for (name, bytes, size) in [("cover.jpg", &jpeg, [300, 450]), ("header.jpg", &png, [300, 450]), ("logo.png", &small, [150, 225])] {
            put(&tmp.join(name), bytes);
            let img = decode(&tmp.join(name), false).unwrap_or_else(|| panic!("{name} didn't decode"));
            assert_eq!(img.resolution(), size, "{name}");
            let p = img.pixels()[img.pixels().len() / 2];
            assert!(p.r().abs_diff(40) < 12 && p.g().abs_diff(90) < 12 && p.b().abs_diff(200) < 12 && p.a() == 255, "{name}: {p:?}");
        }
        // no picture: a missing file, an empty one, text, a file cut off in its header, a format Cinder doesn't read, a folder
        put(&tmp.join("empty.jpg"), "");
        put(&tmp.join("text.png"), "not a picture");
        put(&tmp.join("cut.jpg"), &jpeg[..40]);
        put(&tmp.join("icon.ico"), [0u8, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 22, 0, 0, 0]);
        // a palette that isn't whole colors (4 bytes): the png crate panics on it, which would close Cinder. The same
        // 1×1 picture with a whole one decodes
        let indexed = |palette: &[u8]| [&[137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 3, 0, 0, 0, 40, 203, 52, 187], palette, &[0, 0, 0, 13, 73, 68, 65, 84, 120, 1, 1, 2, 0, 253, 255, 0, 0, 0, 2, 0, 1, 126, 5, 13, 210, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130]].concat();
        put(&tmp.join("torn.png"), indexed(&[0, 0, 0, 4, 80, 76, 84, 69, 255, 0, 0, 7, 244, 194, 61, 40]));
        put(&tmp.join("whole.png"), indexed(&[0, 0, 0, 3, 80, 76, 84, 69, 255, 0, 0, 25, 226, 9, 55]));
        assert_eq!(decode(&tmp.join("whole.png"), false).map(|i| (i.resolution(), i.pixels()[0].to_array())), Some(([1, 1], [255, 0, 0, 255])));
        for name in ["missing.jpg", "empty.jpg", "text.png", "cut.jpg", "icon.ico", "torn.png", "."] {
            assert!(decode(&tmp.join(name), false).is_none(), "{name}");
        }
        // a header that claims a picture far too large is refused, not allocated
        let mut huge = small.clone();
        huge[16..24].copy_from_slice(&[0, 0, 0x80, 0, 0, 0, 0x80, 0]);
        put(&tmp.join("huge.png"), &huge);
        assert!(decode(&tmp.join("huge.png"), false).is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
