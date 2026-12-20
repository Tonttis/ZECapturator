//! The logo, drawn at any size.

use std::io::Cursor;

use image::{ImageFormat, RgbaImage};

// Accumulate the exact horizontal overlap of a span with each pixel.
fn add_span(row: &mut [f32], left: f32, right: f32) {
    let scale = row.len() as f32 / 64.0;
    let (left, right) = (left * scale, right * scale);
    let start = left.floor() as usize;
    for (i, coverage) in row[start..right.ceil() as usize].iter_mut().enumerate() {
        let x = (start + i) as f32;
        *coverage += right.min(x + 1.0) - left.max(x);
    }
}

// Cross sections of assets/logo/rewarp-mark.svg in its 64-unit viewBox.
fn add_mark(row: &mut [f32], y: f32) {
    if !(12.0..52.0).contains(&y) {
        return;
    }
    let shift = (y - 32.0).abs() * 0.75;
    add_span(row, 4.0 + shift, 16.0 + shift);

    // The second chevron shares its upper stroke with the bowl of the R.
    // The outer arc meets the diagonal leg at x = 48.
    let dy = y - 26.0;
    let join = (14.0_f32.powi(2) - 4.0_f32.powi(2)).sqrt();
    let right = if dy <= join {
        44.0 + (14.0 * 14.0 - dy * dy).sqrt()
    } else {
        48.0 + (dy - join) * 0.75
    };
    if dy.abs() < 5.0 {
        add_span(row, 22.0 + shift, 33.25 + (31.0 - y) * 0.75);
        add_span(row, 44.0 + (25.0 - dy * dy).sqrt(), right);
    } else {
        add_span(row, 22.0 + shift, right);
    }
}

/// The logo on its dark tile, `size` pixels wide, as RGBA.
pub fn render_icon_rgba(size: u32) -> Vec<u8> {
    const SAMPLES: usize = 16;
    let size = size.max(1) as usize;
    let mut rgba = Vec::with_capacity(size * size * 4);
    let mut tile = vec![0.0; size];
    let mut mark = vec![0.0; size];
    for row in 0..size {
        tile.fill(0.0);
        mark.fill(0.0);
        for sample in 0..SAMPLES {
            let y = (row as f32 + (sample as f32 + 0.5) / SAMPLES as f32) * 64.0 / size as f32;
            let dy = ((y - 32.0).abs() - 18.0).max(0.0);
            let inset = 14.0 - (14.0 * 14.0 - dy * dy).sqrt();
            add_span(&mut tile, inset, 64.0 - inset);
            add_mark(&mut mark, y);
        }
        for (&alpha, &ink) in tile.iter().zip(&mark) {
            let t = if alpha > 0.0 { ink / alpha } else { 0.0 };
            let rg = (12.0 + 224.0 * t).round() as u8;
            let b = (13.0 + 226.0 * t).round() as u8;
            let a = (255.0 * alpha / SAMPLES as f32).round() as u8;
            rgba.extend_from_slice(&[rg, rg, b, a]);
        }
    }
    rgba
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
    fn small_icon_preserves_the_chevrons_and_counter() {
        let icon = RgbaImage::from_raw(16, 16, render_icon_rgba(16)).unwrap();
        assert_eq!(icon[(0, 0)][3], 0);
        assert_eq!(icon[(2, 7)].0, [236, 236, 239, 255]);
        // The narrow diagonal gap includes partial coverage at 16px.
        assert!(icon[(5, 7)][0] < 64);
        assert_eq!(icon[(7, 7)].0, [236, 236, 239, 255]);
        assert_eq!(icon[(10, 6)].0, [12, 12, 13, 255]);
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
