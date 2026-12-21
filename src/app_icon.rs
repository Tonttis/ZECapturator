//! The logo: the picture in `assets/icon.png`, scaled to any size and given
//! rounded corners, so the tile matches the app's dark surfaces.

use std::io::Cursor;

use image::{imageops, ImageFormat, RgbaImage};

const ICON: &[u8] = include_bytes!("../assets/icon.png");

/// The logo on its dark tile, `size` pixels wide, as RGBA.
pub fn render_icon_rgba(size: u32) -> Vec<u8> {
    let side = size.max(1) as u32;
    let base = image::load(Cursor::new(ICON), ImageFormat::Png)
        .expect("assets/icon.png is a PNG")
        .to_rgba8();
    let mut picture = if base.width() == side && base.height() == side {
        base
    } else {
        imageops::resize(&base, side, side, imageops::FilterType::Lanczos3)
    };
    round_corners(&mut picture);
    picture.into_raw()
}

/// The tile is a rounded square, like the window's own surfaces: the pixels
/// outside the corner circles go transparent.
fn round_corners(picture: &mut RgbaImage) {
    let (w, h) = picture.dimensions();
    let r = ((w.min(h) as f32) * 0.18).ceil() as u32;
    if r == 0 {
        return;
    }
    for y in 0..h {
        for x in 0..w {
            let corner = |cx: u32, cy: u32| {
                let d = ((x as i64 - cx as i64).pow(2) + (y as i64 - cy as i64).pow(2)) as f32;
                d > (r * r) as f32
            };
            let outside = (x < r && y < r && corner(r, r))
                || (x + r >= w && y < r && corner(w - 1 - r, r))
                || (x < r && y + r >= h && corner(r, h - 1 - r))
                || (x + r >= w && y + r >= h && corner(w - 1 - r, h - 1 - r));
            if outside {
                picture.get_pixel_mut(x, y)[3] = 0;
            }
        }
    }
}

/// The logo as an .ico file, for shortcuts.
pub fn ico_bytes() -> Vec<u8> {
    let png = |size: u32| {
        let mut png = Cursor::new(Vec::new());
        let picture = RgbaImage::from_raw(size, size, render_icon_rgba(size))?;
        picture.write_to(&mut png, ImageFormat::Png).ok()?;
        Some((size, png.into_inner()))
    };
    let pictures: Vec<(u32, Vec<u8>)> = [256, 64, 48, 32, 16].into_iter().filter_map(png).collect();

    let mut ico = vec![0, 0, 1, 0];
    ico.extend((pictures.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * pictures.len() as u32;
    for (size, png) in &pictures {
        // 256 is written as 0; then one plane of 32 bits per pixel.
        ico.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    pictures.iter().for_each(|(_, png)| ico.extend(png));
    ico
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_the_logo_on_its_rounded_tile() {
        let icon = RgbaImage::from_raw(16, 16, render_icon_rgba(16)).unwrap();
        // The corner of a rounded tile is transparent.
        assert_eq!(icon[(0, 0)].0[3], 0);
        // The middle of the logo is the violet mark, not the dark tile.
        let center = icon[(8, 8)].0;
        assert!(center[2] > center[1] && center[0] > 60, "violet mark in the middle");
    }

    #[test]
    fn the_ico_file_holds_every_size() {
        let ico = ico_bytes();
        let sizes: Vec<u8> = (0..5).map(|i| ico[6 + 16 * i]).collect();
        assert_eq!(sizes, [0, 64, 48, 32, 16]);
        let last = u32::from_le_bytes(ico[6 + 16 * 4 + 12..][..4].try_into().unwrap()) as usize;
        assert_eq!(&ico[last + 1..last + 4], b"PNG");
    }

    // cargo test --lib app_icon::tests::write_logo_previews -- --ignored
    #[test]
    #[ignore = "writes PNGs to target"]
    fn write_logo_previews() {
        std::fs::create_dir_all("target").unwrap();
        for (size, path) in [
            (256, "target/logo-preview.png"),
            (32, "target/logo-preview-32.png"),
        ] {
            let rgba = render_icon_rgba(size);
            RgbaImage::from_raw(size, size, rgba)
                .unwrap()
                .save(path)
                .unwrap();
        }
    }
}