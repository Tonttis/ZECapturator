//! Reading our own footage to tell the special kills apart. The kill feed is
//! the game's own ground truth for what GSI cannot see — no-scope, wallbang,
//! through smoke, jump-shot: a row that belongs to the player is outlined in
//! red, so the own-kill rows are found by their outline, not by reading names.
//! The sniper scope is read off the view itself — its black housing darkens the
//! corners while the lens stays clear. Passive: we only look at frames we
//! recorded ourselves.

use std::sync::OnceLock;

use image::RgbaImage;

use crate::clip_event::EventKind;

/// A kill-feed row that belongs to the player, marked by its red outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OwnKillRow {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl OwnKillRow {
    pub fn width(&self) -> u32 {
        self.x1 - self.x0 + 1
    }
    pub fn height(&self) -> u32 {
        self.y1 - self.y0 + 1
    }
}

/// Whether a pixel is the red own-kill outline: red, and clearly above green
/// and blue. Tolerant to the shades CS2 renders and to scaling, so it holds at
/// any resolution.
fn is_red(p: &image::Rgba<u8>) -> bool {
    let r = p[0] as i32;
    let g = p[1] as i32;
    let b = p[2] as i32;
    r > 100 && r > g + 40 && r > b + 40
}

/// Every connected red region in the frame: its box and pixel count.
fn red_components(frame: &RgbaImage) -> Vec<(u32, u32, u32, u32, u64)> {
    let (w, h) = frame.dimensions();
    let (wu, hu) = (w as usize, h as usize);
    let mut seen = vec![false; wu * hu];
    let mut comps: Vec<(u32, u32, u32, u32, u64)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let at = (y as usize) * wu + (x as usize);
            if seen[at] || !is_red(frame.get_pixel(x, y)) {
                continue;
            }
            // Flood fill the connected red region (8-way, so a thin outline stays
            // in one piece where it can).
            let mut stack = vec![(x, y)];
            seen[at] = true;
            let (mut x0, mut x1, mut y0, mut y1) = (x, x, y, y);
            let mut count = 0_u64;
            while let Some((cx, cy)) = stack.pop() {
                x0 = x0.min(cx);
                x1 = x1.max(cx);
                y0 = y0.min(cy);
                y1 = y1.max(cy);
                count += 1;
                for (dx, dy) in [
                    (1_i64, 0), (0, 1), (0, -1), (-1, 0), (1, 1), (1, -1), (-1, 1), (-1, -1),
                ] {
                    let (nx, ny) = (cx as i64 + dx, cy as i64 + dy);
                    if nx < 0 || ny < 0 || (nx as u32) >= w || (ny as u32) >= h {
                        continue;
                    }
                    let next = (ny as usize) * wu + (nx as usize);
                    if !seen[next] && is_red(frame.get_pixel(nx as u32, ny as u32)) {
                        seen[next] = true;
                        stack.push((nx as u32, ny as u32));
                    }
                }
            }
            comps.push((x0, y0, x1, y1, count));
        }
    }
    comps
}

/// Find the red-outlined (own-kill) rows in a frame. A thin outline can break
/// into pieces at some scales, so connected red regions are first collected,
/// then pieces sharing a horizontal band are merged into one row. Stray red
/// blobs that are not row-shaped are dropped.
pub fn own_kill_rows(frame: &RgbaImage) -> Vec<OwnKillRow> {
    let mut comps = red_components(frame);

    // Merge pieces whose rows overlap into one band; distinct kills sit in
    // separate bands and stay apart.
    comps.sort_by(|a, b| a.1.cmp(&b.1));
    let mut bands: Vec<(u32, u32, u32, u32, u64)> = Vec::new();
    for c in comps {
        if let Some(last) = bands.last_mut() {
            if c.1 <= last.3 {
                last.0 = last.0.min(c.0);
                last.2 = last.2.max(c.2);
                last.3 = last.3.max(c.3);
                last.4 += c.4;
                continue;
            }
        }
        bands.push(c);
    }

    // Keep the row-shaped bands.
    bands
        .into_iter()
        .filter(|c| {
            let width = (c.2 - c.0 + 1) as u64;
            let height = (c.3 - c.1 + 1) as u64;
            width >= 8 && width > height * 2 && c.4 >= 16
        })
        .map(|c| OwnKillRow { x0: c.0, y0: c.1, x1: c.2, y1: c.3 })
        .collect()
}

/// The corner-versus-centre black difference must exceed this for the frame to
/// count as scoped. Measured on real frames: 0.01 unscoped, 0.91 scoped; the
/// middle is safe on bright and dark maps alike.
const SCOPED_GAP: f32 = 0.4;

/// Whether a pixel is dark enough to be the scope housing.
fn is_black(p: &image::Rgba<u8>) -> bool {
    let lum = (p[0] as u32 + p[1] as u32 + p[2] as u32) / 3;
    lum < 40
}

/// The fraction of black pixels in a square region, sampled a few pixels apart
/// so it stays cheap at any resolution.
fn black_fraction(frame: &RgbaImage, x0: u32, y0: u32, side: u32) -> f32 {
    let (w, h) = frame.dimensions();
    let x1 = (x0 + side).min(w);
    let y1 = (y0 + side).min(h);
    let mut black = 0_u32;
    let mut total = 0_u32;
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            if is_black(frame.get_pixel(x, y)) {
                black += 1;
            }
            total += 1;
            x += 3;
        }
        y += 3;
    }
    if total == 0 {
        return 0.0;
    }
    black as f32 / total as f32
}

/// Whether the frame shows a sniper scope: the black housing darkens the four
/// corners while the lens in the middle stays clear. The corner-versus-centre
/// black difference tells scoped from hip-fire at any resolution and on any
/// map — a dark map is dark everywhere, so the difference stays small.
pub fn is_scoped(frame: &RgbaImage) -> bool {
    let (w, h) = frame.dimensions();
    if w == 0 || h == 0 {
        return false;
    }
    let side = (h as f32 * 0.07).max(8.0) as u32;
    let right = w.saturating_sub(side);
    let bottom = h.saturating_sub(side);
    let corner = (black_fraction(frame, 0, 0, side)
        + black_fraction(frame, right, 0, side)
        + black_fraction(frame, 0, bottom, side)
        + black_fraction(frame, right, bottom, side))
        / 4.0;
    let centre_side = (h as f32 * 0.37).max(16.0) as u32;
    let centre = black_fraction(
        frame,
        (w / 2).saturating_sub(centre_side / 2),
        (h / 2).saturating_sub(centre_side / 2),
        centre_side,
    );
    corner - centre > SCOPED_GAP
}

/// Whether a pixel is a white kill-feed glyph: bright and colourless. Names are
/// yellow or blue and the outline is red, so all of them stay out.
fn is_glyph(p: &image::Rgba<u8>) -> bool {
    let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
    let lum = (r + g + b) / 3;
    let chroma = r.max(g).max(b) - r.min(g).min(b);
    lum >= 160 && chroma <= 60
}

/// One white glyph inside a row: the tight box of its white pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphCell {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl GlyphCell {
    pub fn width(&self) -> u32 {
        self.x1 - self.x0 + 1
    }
    pub fn height(&self) -> u32 {
        self.y1 - self.y0 + 1
    }
}

/// The eight directions a glyph pixel connects to.
const GLYPH_DIRECTIONS: [(i64, i64); 8] = [
    (1, 0), (0, 1), (0, -1), (-1, 0), (1, 1), (1, -1), (-1, 1), (-1, -1),
];

/// The glyph cells of a row, left to right: every connected piece of white
/// pixels, cut to its tight box. Pieces are connected, not column runs, so two
/// glyphs that touch in a column (the jump-shot wing against the rifle) stay
/// apart. Pieces too small to be a glyph are dropped.
pub fn glyph_cells(frame: &RgbaImage, row: &OwnKillRow) -> Vec<GlyphCell> {
    let wu = (row.x1 - row.x0 + 1) as usize;
    let hu = (row.y1 - row.y0 + 1) as usize;
    let min_h = (row.height() / 4).max(4);
    let mut seen = vec![false; wu * hu];
    let mut cells: Vec<GlyphCell> = Vec::new();
    for sy in 0..hu {
        for sx in 0..wu {
            if seen[sy * wu + sx] {
                continue;
            }
            if !is_glyph(frame.get_pixel(row.x0 + sx as u32, row.y0 + sy as u32)) {
                continue;
            }
            // Flood fill the connected white piece (8-way, so a diagonal stroke
            // stays in one piece).
            let mut stack = vec![(sx, sy)];
            seen[sy * wu + sx] = true;
            let (mut x0, mut x1, mut y0, mut y1) = (sx, sx, sy, sy);
            let mut count = 0_usize;
            while let Some((cx, cy)) = stack.pop() {
                x0 = x0.min(cx);
                x1 = x1.max(cx);
                y0 = y0.min(cy);
                y1 = y1.max(cy);
                count += 1;
                for (dx, dy) in GLYPH_DIRECTIONS {
                    let (nx, ny) = (cx as i64 + dx, cy as i64 + dy);
                    if nx < 0 || ny < 0 || (nx as usize) >= wu || (ny as usize) >= hu {
                        continue;
                    }
                    let next = ny as usize * wu + nx as usize;
                    if !seen[next] && is_glyph(frame.get_pixel(row.x0 + nx as u32, row.y0 + ny as u32)) {
                        seen[next] = true;
                        stack.push((nx as usize, ny as usize));
                    }
                }
            }
            let cw = (x1 - x0 + 1) as u32;
            let ch = (y1 - y0 + 1) as u32;
            if ch >= min_h && cw >= 4 && count >= 30 {
                cells.push(GlyphCell {
                    x0: row.x0 + x0 as u32,
                    y0: row.y0 + y0 as u32,
                    x1: row.x0 + x1 as u32,
                    y1: row.y0 + y1 as u32,
                });
            }
        }
    }
    // A glyph can come apart into pieces (the crossed circle of the no-scope is
    // a ring and a stroke). A piece wholly inside another is part of the same
    // glyph and joins its box; pieces that only overlap side by side (the wing
    // against the rifle) stay their own glyph.
    let mut parent: Vec<Option<usize>> = vec![None; cells.len()];
    let area = |c: &GlyphCell| (c.width() as u64) * (c.height() as u64);
    for (i, a) in cells.iter().enumerate() {
        for (j, b) in cells.iter().enumerate() {
            if i == j {
                continue;
            }
            let inside = a.x0 >= b.x0 && a.x1 <= b.x1 && a.y0 >= b.y0 && a.y1 <= b.y1;
            // The innermost container wins, whichever side it is seen on.
            if inside && parent[i].is_none_or(|p| area(b) < area(&cells[p])) {
                parent[i] = Some(j);
            }
        }
    }
    let mut merged: Vec<GlyphCell> = Vec::new();
    for (i, cell) in cells.iter().enumerate() {
        if parent[i].is_some() {
            continue;
        }
        let mut box_ = *cell;
        for (j, other) in cells.iter().enumerate() {
            let joins = parent[j] == Some(i)
                || cells.iter().enumerate().any(|(k, _)| parent[k] == Some(i) && parent[j] == Some(k));
            if joins {
                box_.x0 = box_.x0.min(other.x0);
                box_.y0 = box_.y0.min(other.y0);
                box_.x1 = box_.x1.max(other.x1);
                box_.y1 = box_.y1.max(other.y1);
            }
        }
        merged.push(box_);
    }
    merged.sort_by_key(|c| c.x0);
    merged
}

/// One detection template: a kill-feed glyph as a grid of brightness.
struct Template {
    name: &'static str,
    kind: EventKind,
    width: u32,
    height: u32,
    lum: Vec<u8>,
}

/// The glyphs the kill feed marks, cut from the labelled grab and kept in
/// `ui_kit/kill_icons.png` — real game pixels, so they match at any resolution
/// once resized to the cell they are read in.
const TEMPLATE_BYTES: &[u8] = include_bytes!("ui_kit/kill_icons.png");

const TEMPLATE_NAMES: [&str; 4] = ["noscope", "jumpshot", "thru_smoke", "wallbang"];

fn templates() -> &'static [Template] {
    static TEMPLATES: OnceLock<Vec<Template>> = OnceLock::new();
    TEMPLATES.get_or_init(|| parse_templates(TEMPLATE_BYTES).unwrap_or_default())
}

/// Reads the template sheet: one row of glyphs on black, each cut to its tight
/// box into a brightness grid.
fn parse_templates(png: &[u8]) -> Result<Vec<Template>, String> {
    let rgba = image::load_from_memory(png).map_err(|e| e.to_string())?.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut col_occ = vec![0_u32; w as usize];
    for x in 0..w {
        for y in 0..h {
            let p = rgba.get_pixel(x, y);
            if p[0] as i32 + p[1] as i32 + p[2] as i32 >= 300 {
                col_occ[x as usize] += 1;
            }
        }
    }
    let mut runs: Vec<(u32, u32)> = Vec::new();
    let mut run: Option<(u32, u32)> = None;
    for x in 0..w {
        if col_occ[x as usize] > 0 {
            match run {
                Some((first, _)) => run = Some((first, x)),
                None => run = Some((x, x)),
            }
        } else if let Some((first, last)) = run.take() {
            runs.push((first, last));
        }
    }
    if let Some((first, last)) = run {
        runs.push((first, last));
    }
    let mut out: Vec<Template> = Vec::new();
    for (x0, x1) in runs {
        push_template(&rgba, &mut out, (x0, x1));
    }
    if out.len() != TEMPLATE_NAMES.len() {
        return Err(format!("the kill icons hold {} glyphs, expected {}", out.len(), TEMPLATE_NAMES.len()));
    }
    Ok(out)
}

fn push_template(rgba: &image::RgbaImage, out: &mut Vec<Template>, (x0, x1): (u32, u32)) {
    let (_, h) = rgba.dimensions();
    let (mut by0, mut by1) = (u32::MAX, 0);
    for y in 0..h {
        for x in x0..=x1 {
            let p = rgba.get_pixel(x, y);
            if p[0] as i32 + p[1] as i32 + p[2] as i32 >= 300 {
                by0 = by0.min(y);
                by1 = by1.max(y);
            }
        }
    }
    if by1 < by0 {
        return;
    }
    let w = (x1 - x0 + 1) as usize;
    let ht = (by1 - by0 + 1) as usize;
    let mut lum = vec![0_u8; w * ht];
    for y in by0..=by1 {
        for x in x0..=x1 {
            let p = rgba.get_pixel(x, y);
            lum[((y - by0) as usize) * w + (x - x0) as usize] =
                ((p[0] as u32 + p[1] as u32 + p[2] as u32) / 3) as u8;
        }
    }
    let name = TEMPLATE_NAMES[out.len()];
    let kind = match name {
        "noscope" => EventKind::NoScope,
        "jumpshot" => EventKind::Jumpshot,
        "thru_smoke" => EventKind::ThruSmoke,
        _ => EventKind::Wallbang,
    };
    out.push(Template { name, kind, width: x1 - x0 + 1, height: by1 - by0 + 1, lum });
}

/// How alike two brightness grids are, from -1 to 1: the template resized to
/// the cell's box, so the match holds at any recording resolution.
fn likeness(template: &Template, cell: &[u8], cw: usize, ch: usize) -> f32 {
    if template.width == 0 || template.height == 0 || cw == 0 || ch == 0 {
        return -1.0;
    }
    let n = cw * ch;
    let mut t = vec![0_f32; n];
    for y in 0..ch {
        let sy = (y as u32 * template.height / ch as u32).min(template.height - 1);
        for x in 0..cw {
            let sx = (x as u32 * template.width / cw as u32).min(template.width - 1);
            let at = (sy as usize) * (template.width as usize) + (sx as usize);
            t[y * cw + x] = template.lum[at] as f32;
        }
    }
    let mean_t: f32 = t.iter().sum::<f32>() / n as f32;
    let mean_c: f32 = cell.iter().map(|&v| v as f32).sum::<f32>() / n as f32;
    let mut cov = 0_f32;
    let mut var_t = 0_f32;
    let mut var_c = 0_f32;
    for i in 0..n {
        let dt = t[i] - mean_t;
        let dc = cell[i] as f32 - mean_c;
        cov += dt * dc;
        var_t += dt * dt;
        var_c += dc * dc;
    }
    if var_t <= 0.0 || var_c <= 0.0 {
        return -1.0;
    }
    cov / (var_t.sqrt() * var_c.sqrt())
}

/// The likeness of the best template for a cell, and its score.
fn best_template(frame: &RgbaImage, cell: &GlyphCell) -> (Option<&'static Template>, f32) {
    let (w, h) = (cell.width() as usize, cell.height() as usize);
    let mut grid = vec![0_u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let p = frame.get_pixel(cell.x0 + x as u32, cell.y0 + y as u32);
            grid[y * w + x] = ((p[0] as u32 + p[1] as u32 + p[2] as u32) / 3) as u8;
        }
    }
    let mut best: Option<&'static Template> = None;
    let mut score = f32::MIN;
    for t in templates() {
        let s = likeness(t, &grid, w, h);
        if s > score {
            score = s;
            best = Some(t);
        }
    }
    (best, score)
}

/// The score of every template for a cell, best first — for tests and tuning.
pub fn template_scores(frame: &RgbaImage, cell: &GlyphCell) -> Vec<(&'static str, f32)> {
    let (w, h) = (cell.width() as usize, cell.height() as usize);
    let mut grid = vec![0_u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let p = frame.get_pixel(cell.x0 + x as u32, cell.y0 + y as u32);
            grid[y * w + x] = ((p[0] as u32 + p[1] as u32 + p[2] as u32) / 3) as u8;
        }
    }
    let mut scored: Vec<(&'static str, f32)> = templates()
        .iter()
        .map(|t| (t.name, likeness(t, &grid, w, h)))
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored
}

/// The likeness a cell must reach to be taken for its template. Measured on the
/// labelled grab: the same glyph reads far above it, another glyph far below.
const MATCH_MIN: f32 = 0.62;

/// The special kills a frame's kill feed shows: the glyphs of the own-kill rows,
/// read by their shapes. Empty when no own-kill row or no glyph matches.
pub fn special_kills(frame: &RgbaImage) -> Vec<EventKind> {
    let mut kinds: Vec<EventKind> = Vec::new();
    for row in own_kill_rows(frame) {
        for cell in glyph_cells(frame, &row) {
            let (best, score) = best_template(frame, &cell);
            if score >= MATCH_MIN {
                if let Some(t) = best {
                    if !kinds.contains(&t.kind) {
                        kinds.push(t.kind);
                    }
                }
            }
        }
    }
    kinds
}

/// Cuts the four special glyphs out of the labelled grab and writes them as the
/// template sheet: no-scope, jump-shot, through-smoke, wallbang, in reading
/// order. A development tool: run with `--ignored` after a new grab.
#[test]
#[ignore]
fn write_the_kill_icons() {
    let frame = image::open(
        "assets/killfeed/flashed, jumpshot, no scope, through smoke, wallbang, headshot with a scout rifle.png",
    )
    .unwrap()
    .to_rgba8();
    let rows = own_kill_rows(&frame);
    assert!(!rows.is_empty(), "the labelled grab holds an own-kill row");
    let row = rows.iter().max_by_key(|r| r.width()).unwrap();
    let cells = glyph_cells(&frame, row);
    for (i, c) in cells.iter().enumerate() {
        println!("cell {i}: {}x{} at ({},{})", c.width(), c.height(), c.x0, c.y0);
    }
    // Where each special glyph sits in this grab, by its left edge: the wing of
    // the jump-shot, the crossed circle of the no-scope, the cloud of the
    // through-smoke, the panel of the wallbang.
    let pick = |lo: u32, hi: u32| {
        cells
            .iter()
            .find(|c| c.x0 >= lo && c.x0 <= hi)
            .copied()
            .unwrap_or_else(|| panic!("no glyph between {lo} and {hi}"))
    };
    let picks: [(&str, GlyphCell); 4] = [
        ("noscope", pick(1140, 1225)),
        ("jumpshot", pick(750, 845)),
        ("thru_smoke", pick(1250, 1340)),
        ("wallbang", pick(1360, 1400)),
    ];

    let gap = 8_u32;
    let width: u32 = picks.iter().map(|(_, c)| c.width()).sum::<u32>() + gap * (picks.len() as u32 - 1);
    let height: u32 = picks.iter().map(|(_, c)| c.height()).max().unwrap();
    let mut sheet = image::RgbaImage::new(width, height);
    let mut x = 0_u32;
    for (_, cell) in &picks {
        for y in 0..cell.height() {
            for gx in 0..cell.width() {
                let p = frame.get_pixel(cell.x0 + gx, cell.y0 + y);
                let v = if is_glyph(p) { 255 } else { 0 };
                sheet.put_pixel(x + gx, y, image::Rgba([v, v, v, 255]));
            }
        }
        x += cell.width() + gap;
    }
    sheet.save("target/kill_icons.png").unwrap();
    println!("wrote target/kill_icons.png {width}x{height}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_red_outline_marks_the_own_kill_row() {
        let frame = image::open("assets/killfeed/headshot with desert eagle.png")
            .unwrap()
            .to_rgba8();
        let rows = own_kill_rows(&frame);
        assert_eq!(rows.len(), 1, "exactly one own-kill row, not a broken border");
        let row = rows[0];
        assert!(row.width() > 100, "the row spans the feed width: {}", row.width());
        assert!(row.height() < row.width() / 2, "the row is short and wide");
    }

    #[test]
    fn the_red_outline_is_found_in_a_scaled_capture_too() {
        // A scaled grab fragments the thin outline, so this only checks the row
        // is found and row-shaped; the exact count is tuned on real recordings.
        let frame = image::open(
            "assets/killfeed/flashed, jumpshot, no scope, through smoke, wallbang, headshot with a scout rifle.png",
        )
        .unwrap()
        .to_rgba8();
        let rows = own_kill_rows(&frame);
        assert!(!rows.is_empty(), "the own-kill row is found at any scale");
        let widest = rows.iter().max_by_key(|r| r.width()).unwrap();
        assert!(widest.width() > widest.height() * 2, "the row is wide and short");
    }

    #[test]
    fn the_scope_is_told_from_hip_fire() {
        let scoped = image::open("assets/scope/scoped.png").unwrap().to_rgba8();
        let unscoped = image::open("assets/scope/unscoped.png").unwrap().to_rgba8();
        assert!(is_scoped(&scoped), "the scoped frame is recognised");
        assert!(!is_scoped(&unscoped), "hip-fire is not scoped");
    }

    #[test]
    fn the_special_icons_are_read_from_the_kill_feed() {
        let frame = image::open(
            "assets/killfeed/flashed, jumpshot, no scope, through smoke, wallbang, headshot with a scout rifle.png",
        )
        .unwrap()
        .to_rgba8();
        for row in own_kill_rows(&frame) {
            for cell in glyph_cells(&frame, &row) {
                println!(
                    "cell {}x{} @({},{}) -> {:?}",
                    cell.width(), cell.height(), cell.x0, cell.y0, template_scores(&frame, &cell)
                );
            }
        }
        let kinds = special_kills(&frame);
        println!("kinds: {kinds:?}");
        assert!(kinds.contains(&EventKind::NoScope), "the crossed circle reads as no-scope");
        assert!(kinds.contains(&EventKind::Jumpshot), "the wing reads as a jump-shot");
        assert!(kinds.contains(&EventKind::ThruSmoke), "the cloud reads as through smoke");
        assert!(kinds.contains(&EventKind::Wallbang), "the panel reads as a wallbang");
    }

    #[test]
    fn a_plain_row_finds_no_special_icons() {
        let frame = image::open("assets/killfeed/headshot with desert eagle.png").unwrap().to_rgba8();
        let kinds = special_kills(&frame);
        assert!(kinds.is_empty(), "a pistol kill and a headshot mark nothing special: {kinds:?}");
    }
}