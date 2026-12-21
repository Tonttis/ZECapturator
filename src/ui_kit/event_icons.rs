//! The clip-event icons, parsed from the sheets in `event_icons.png` and
//! `noscope.png`: white icons, one per kind, in reading order (left to right,
//! top to bottom). They are parsed once into `ColorImage`s, so the player draws
//! them by name instead of with a font glyph. A new sheet replaces the file and
//! keeps the same order.

use std::sync::OnceLock;

use egui::{Color32, ColorImage, Context, TextureHandle, TextureId};

/// The icon names in the sheet's reading order. The sheet holds one icon per
/// name; the rifle (index 7) is spare — no kind uses it yet.
const NAMES: [&str; 12] = [
    "kill",
    "death",
    "flash",
    "headshot",
    "mvp",
    "ace",
    "sniper",
    "sniper_rifle",
    "flashed_kill",
    "smoked_kill",
    "bomb_planted",
    "bomb_exploded",
];

/// The no-scope icon: parsed from its own file and kept after the sheet. It is
/// the icon a no-scope kill would draw once demos are parsed — GSI never
/// reports the scope state.
const NOSCOPE: &str = "noscope";

/// Alpha above which a pixel is part of an icon. The glow around every icon is
/// fully transparent, so the alpha mask never bridges two icons.
const ALPHA: u8 = 64;

/// One parsed icon.
pub struct SheetIcon {
    pub name: &'static str,
    pub image: ColorImage,
}

/// The parsed icons: the sheet in reading order, then the no-scope icon.
/// Parsed once; empty when the sheets cannot be read, so the player simply
/// draws nothing.
fn sheet() -> &'static [SheetIcon] {
    static SHEET: OnceLock<Vec<SheetIcon>> = OnceLock::new();
    SHEET.get_or_init(|| {
        let mut icons = parse(include_bytes!("event_icons.png")).unwrap_or_default();
        if let Some(icon) = parse_single(include_bytes!("noscope.png"), NOSCOPE) {
            icons.push(icon);
        }
        icons
    })
}

/// The icon for a name, when the sheets have it.
pub fn lookup(name: &str) -> Option<&'static ColorImage> {
    sheet().iter().find(|i| i.name == name).map(|i| &i.image)
}

/// The texture for a name in `ctx`, loaded once per context and kept there —
/// the handle stays in the context's memory so the texture is not freed.
pub fn texture(ctx: &Context, name: &str, image: &ColorImage) -> TextureId {
    let id = egui::Id::new(("zec_event_icon", name));
    if let Some(handle) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return handle.id();
    }
    let handle = ctx.load_texture(format!("zec_event_icon:{name}"), image.clone(), egui::TextureOptions::LINEAR);
    let tex = handle.id();
    ctx.data_mut(|d| d.insert_temp(id, handle));
    tex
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

/// Reads the sheet: splits it on empty rows and columns of the alpha mask, so
/// every non-empty cell is one icon, and cuts each cell into a white image
/// whose opacity is the sheet's alpha.
fn parse(png: &[u8]) -> Result<Vec<SheetIcon>, String> {
    let img = image::load_from_memory(png).map_err(|e| e.to_string())?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();

    let mut row_occupancy = vec![0_u32; h as usize];
    let mut col_occupancy = vec![0_u32; w as usize];
    for y in 0..h {
        for x in 0..w {
            if rgba.get_pixel(x, y)[3] >= ALPHA {
                row_occupancy[y as usize] += 1;
                col_occupancy[x as usize] += 1;
            }
        }
    }
    let rows = bands(&row_occupancy);
    let cols = bands(&col_occupancy);
    if rows.is_empty() || cols.is_empty() {
        return Err("the icon sheet holds no icons".to_string());
    }

    // Reading order: row by row, left to right within a row. Empty cells hold
    // nothing and are skipped.
    let mut cells: Vec<ColorImage> = Vec::new();
    for &(y0, y1) in &rows {
        for &(x0, x1) in &cols {
            if let Some(image) = cell(&rgba, x0, y0, x1, y1) {
                cells.push(image);
            }
        }
    }
    if cells.len() != NAMES.len() {
        return Err(format!("the icon sheet holds {} icons, expected {}", cells.len(), NAMES.len()));
    }
    Ok(cells.into_iter().zip(NAMES).map(|(image, name)| SheetIcon { name, image }).collect())
}

/// Reads a single-icon file: the box of its opaque pixels, cut into a white
/// image whose opacity is the file's alpha. `None` when the file holds nothing.
fn parse_single(png: &[u8], name: &'static str) -> Option<SheetIcon> {
    let img = image::load_from_memory(png).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let image = cell(&rgba, 0, 0, w - 1, h - 1)?;
    Some(SheetIcon { name, image })
}

/// Cuts one box down to its icon: the box of its opaque pixels, into a white
/// image whose opacity is the sheet's alpha. `None` when the box holds nothing.
fn cell(rgba: &image::RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<ColorImage> {
    let (mut bx0, mut by0, mut bx1, mut by1) = (u32::MAX, u32::MAX, 0, 0);
    let mut any = false;
    for yy in y0..=y1 {
        for xx in x0..=x1 {
            if rgba.get_pixel(xx, yy)[3] >= ALPHA {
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
            let a = rgba.get_pixel(xx, yy)[3];
            if a >= ALPHA {
                pixels[((yy - by0) as usize) * cw + (xx - bx0) as usize] =
                    Color32::from_rgba_unmultiplied(255, 255, 255, a);
            }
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
        assert_eq!(sheet.len(), NAMES.len() + 1, "every icon of the sheet is parsed");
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
        assert!(lookup("sniper_rifle").is_some());
        assert!(lookup("noscope").is_some());
        assert!(lookup("no_such_icon").is_none());
    }
}