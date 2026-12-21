//! The clip-event icons, parsed from the sheet in `event_icons.png`: white
//! icons, one per kind, in reading order (left to right, top to bottom). They
//! are parsed once into `ColorImage`s, so the player draws them by name
//! instead of with a font glyph. A new sheet replaces the file and keeps the
//! same order.
//!
//! The sheet is white icons on black; an older style was white icons on a
//! transparent background with a soft glow. Both are read: a pixel counts as an
//! icon only when it is bright *and* opaque, so the glow never bridges two
//! icons, and each icon's opacity is the product of its brightness and alpha.

use std::sync::OnceLock;

use egui::{Color32, ColorImage, Context, TextureHandle, TextureId};

/// The icon names in the sheet's reading order.
const NAMES: [&str; 14] = [
    "kill",
    "noscope",
    "death",
    "flash",
    "headshot",
    "mvp",
    "ace",
    "sniper",
    "sniper_rifle",
    "knife",
    "flashed_kill",
    "smoked_kill",
    "bomb_planted",
    "bomb_exploded",
];

/// The names in the kill-feed sheet's reading order: the glyphs the kill feed
/// itself carries, cut from a real row. They serve the marks the game state
/// cannot see and the templates the kill-feed reader matches against.
const KILL_NAMES: [&str; 4] = ["noscope", "jumpshot", "thru_smoke", "wallbang"];

/// Brightness above which a pixel is part of an icon (white on black).
const LUM_MIN: u8 = 100;
/// Opacity above which a pixel is part of an icon (excludes a transparent glow).
const ALPHA_MIN: u8 = 64;

/// One parsed icon.
pub struct SheetIcon {
    pub name: &'static str,
    pub image: ColorImage,
}

/// The parsed sheet, in reading order. Parsed once; empty when the sheet cannot
/// be read, so the player simply draws nothing.
fn sheet() -> &'static [SheetIcon] {
    static SHEET: OnceLock<Vec<SheetIcon>> = OnceLock::new();
    SHEET.get_or_init(|| parse(include_bytes!("event_icons.png")).unwrap_or_default())
}

/// The parsed kill-feed sheet, in its reading order. Same parsing, its own
/// names and its own texture keys.
fn kill_sheet() -> &'static [SheetIcon] {
    static SHEET: OnceLock<Vec<SheetIcon>> = OnceLock::new();
    SHEET.get_or_init(|| parse_kill(include_bytes!("kill_icons.png")).unwrap_or_default())
}

/// The icon for a name, when the sheet has it.
pub fn lookup(name: &str) -> Option<&'static ColorImage> {
    sheet().iter().find(|i| i.name == name).map(|i| &i.image)
}

/// The icon for a name in the kill-feed sheet, when it has it.
pub fn lookup_kill(name: &str) -> Option<&'static ColorImage> {
    kill_sheet().iter().find(|i| i.name == name).map(|i| &i.image)
}

/// The texture for an icon in `ctx`, loaded once per context and kept there —
/// the handle stays in the context's memory so the texture is not freed. `key`
/// is the icon's full name, so the same word in both sheets gets its own
/// texture.
pub fn texture(ctx: &Context, key: &str, image: &ColorImage) -> TextureId {
    let id = egui::Id::new(("zec_event_icon", key));
    if let Some(handle) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return handle.id();
    }
    let handle = ctx.load_texture(format!("zec_event_icon:{key}"), image.clone(), egui::TextureOptions::LINEAR);
    let tex = handle.id();
    ctx.data_mut(|d| d.insert_temp(id, handle));
    tex
}

/// Whether a pixel is part of an icon: bright enough and opaque enough. The
/// glow of the older sheet style is bright but fully transparent, so it never
/// counts and two icons never merge through it.
fn is_icon(p: &image::Rgba<u8>) -> bool {
    let lum = (p[0] as u32 + p[1] as u32 + p[2] as u32) / 3;
    lum >= LUM_MIN as u32 && p[3] >= ALPHA_MIN
}

/// Runs of occupied rows or columns: `(first, last)` inclusive.
fn bands(occupancy: &[u32]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut start: Option<u32> = None;
    for (i, &count) in occupancy.iter().enumerate() {
        if count > 0 {
            if start.is_none() {
                start = Some(i as u32);
            }
        } else if let Some(first) = start.take() {
            out.push((first, i as u32 - 1));
        }
    }
    if let Some(first) = start {
        out.push((first, occupancy.len() as u32 - 1));
    }
    out
}

/// Reads the sheet: splits it into row bands, then each row into column bands
/// of its own icon pixels (icons in different rows sit at different x positions,
/// so columns must be found per row), and cuts every non-empty cell into a
/// white image.
fn parse_cells(png: &[u8]) -> Result<Vec<ColorImage>, String> {
    let img = image::load_from_memory(png).map_err(|e| e.to_string())?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();

    let mut row_occupancy = vec![0_u32; h as usize];
    for y in 0..h {
        for x in 0..w {
            if is_icon(rgba.get_pixel(x, y)) {
                row_occupancy[y as usize] += 1;
            }
        }
    }
    let rows = bands(&row_occupancy);
    if rows.is_empty() {
        return Err("the icon sheet holds no icons".to_string());
    }

    // Reading order: row by row, left to right within a row. Empty cells hold
    // nothing and are skipped.
    let mut cells: Vec<ColorImage> = Vec::new();
    for &(y0, y1) in &rows {
        let mut col_occupancy = vec![0_u32; w as usize];
        for y in y0..=y1 {
            for x in 0..w {
                if is_icon(rgba.get_pixel(x, y)) {
                    col_occupancy[x as usize] += 1;
                }
            }
        }
        for &(x0, x1) in &bands(&col_occupancy) {
            if let Some(image) = cell(&rgba, x0, y0, x1, y1) {
                cells.push(image);
            }
        }
    }
    Ok(cells)
}

/// The cells with their names, in order. A sheet whose cells and names do not
/// match is refused: a wrong sheet would draw the wrong icon.
fn zip_names(cells: Vec<ColorImage>, names: &'static [&'static str]) -> Result<Vec<SheetIcon>, String> {
    if cells.len() != names.len() {
        return Err(format!("the sheet holds {} icons, expected {}", cells.len(), names.len()));
    }
    Ok(cells.into_iter().zip(names).map(|(image, name)| SheetIcon { name, image }).collect())
}

fn parse(png: &[u8]) -> Result<Vec<SheetIcon>, String> {
    zip_names(parse_cells(png)?, &NAMES)
}

fn parse_kill(png: &[u8]) -> Result<Vec<SheetIcon>, String> {
    zip_names(parse_cells(png)?, &KILL_NAMES)
}

/// Cuts one box down to its icon: the box of its icon pixels, into a white
/// image whose opacity is the pixel's brightness times its alpha. `None` when
/// the box holds nothing.
fn cell(rgba: &image::RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<ColorImage> {
    let (mut bx0, mut by0, mut bx1, mut by1) = (u32::MAX, u32::MAX, 0, 0);
    let mut any = false;
    for yy in y0..=y1 {
        for xx in x0..=x1 {
            if is_icon(rgba.get_pixel(xx, yy)) {
                any = true;
                bx0 = bx0.min(xx);
                bx1 = bx1.max(xx);
                by0 = by0.min(yy);
                by1 = by1.max(yy);
            }
        }
    }
    if !any {
        return None;
    }
    let cw = (bx1 - bx0 + 1) as usize;
    let ch = (by1 - by0 + 1) as usize;
    let mut pixels = vec![Color32::TRANSPARENT; cw * ch];
    for yy in by0..=by1 {
        for xx in bx0..=bx1 {
            let p = rgba.get_pixel(xx, yy);
            if !is_icon(p) {
                continue;
            }
            let lum = (p[0] as u32 + p[1] as u32 + p[2] as u32) / 3;
            let a = (p[3] as u32 * lum) / 255;
            pixels[((yy - by0) as usize) * cw + (xx - bx0) as usize] =
                Color32::from_rgba_unmultiplied(255, 255, 255, a.min(255) as u8);
        }
    }
    Some(ColorImage { size: [cw, ch], pixels })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheet_parses_into_every_icon() {
        let sheet = sheet();
        assert_eq!(sheet.len(), NAMES.len(), "every icon of the sheet is parsed");
        let names: Vec<&str> = sheet.iter().map(|i| i.name).collect();
        let mut uniq = names.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(names.len(), uniq.len(), "every icon has its own name");
        for icon in sheet {
            let (w, h) = (icon.image.size[0], icon.image.size[1]);
            assert!(w > 8 && h > 8, "{} is too small: {w}x{h}", icon.name);
            // The icon has a bright core, not just glow.
            let brightest = icon.image.pixels.iter().map(|c| c.r()).max().unwrap_or(0);
            assert!(brightest > 200, "{} has no bright core", icon.name);
        }
        assert!(lookup("kill").is_some());
        assert!(lookup("noscope").is_some());
        assert!(lookup("knife").is_some());
        assert!(lookup("sniper_rifle").is_some());
        assert!(lookup("no_such_icon").is_none());
    }
}