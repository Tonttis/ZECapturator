//! Icons: Phosphor Fill glyphs, rendered through the font set up in
//! [`super::fonts`]. Use the names below rather than raw glyph strings so the
//! whole app can swap an icon in one place.

use egui::{Color32, FontFamily, FontId, Pos2, Rect, RichText, Vec2};

pub use egui_phosphor::fill as glyph;
use egui_phosphor::bold;

/// Font family holding Phosphor Bold. Plain line symbols (check, x, plus,
/// caret, dots) come from Bold because the Fill style draws them as filled
/// squares. Both fonts use the same code points, so always paint icons
/// through [`paint`] / [`text`] / [`font`], which pick the right family.
pub const BOLD_FAMILY: &str = "phosphor-bold";

pub const HOME: &str = glyph::HOUSE;
pub const CLIPS: &str = glyph::FILM_STRIP;
pub const ALL_CLIPS: &str = glyph::SQUARES_FOUR;
pub const FOLDER: &str = glyph::FOLDER_SIMPLE;
pub const FOLDER_NEW: &str = glyph::FOLDER_SIMPLE_PLUS;
pub const FOLDER_OPEN: &str = glyph::FOLDER_OPEN;
pub const FOLDER_REMOVE: &str = glyph::FOLDER_SIMPLE_MINUS;
pub const COPY: &str = glyph::COPY;
pub const OPEN: &str = glyph::PLAY_CIRCLE;
pub const GAMES: &str = glyph::GAME_CONTROLLER;
pub const DESKTOP: &str = glyph::MONITOR;
pub const CAMERA: &str = glyph::CAMERA;
pub const CHAT: &str = glyph::CHAT_CIRCLE;
pub const COLORS: &str = glyph::PALETTE;
pub const PROJECTS: &str = glyph::FILM_SLATE;
pub const TRASH: &str = glyph::TRASH;
pub const FAVORITE: &str = glyph::STAR;
/// The outlined star. Fill and Bold share code points, so the "line:" prefix
/// asks [`paint`] for the Bold (outlined) drawing.
pub const FAVORITE_OUTLINE: &str = "line:\u{E46A}";
pub const RECORDING: &str = glyph::RECORD;
pub const REPLAY: &str = bold::CLOCK_COUNTER_CLOCKWISE;
pub const STOP: &str = glyph::STOP;
pub const STORAGE: &str = glyph::HARD_DRIVES;
pub const SETTINGS: &str = glyph::GEAR_SIX;
pub const SEARCH: &str = bold::MAGNIFYING_GLASS;
pub const NOTIFICATIONS: &str = glyph::BELL;
pub const CLOSE: &str = bold::X;
pub const ADD: &str = bold::PLUS;
pub const MINUS: &str = bold::MINUS;
pub const EDIT: &str = glyph::PENCIL_SIMPLE;
pub const TRIM: &str = glyph::SCISSORS;
pub const AUDIO: &str = glyph::SPEAKER_HIGH;
pub const MUTED: &str = glyph::SPEAKER_SLASH;
pub const SPEED: &str = glyph::GAUGE;
pub const MIC: &str = glyph::MICROPHONE;
pub const EXPORT: &str = glyph::EXPORT;
pub const UPLOAD: &str = glyph::CLOUD_ARROW_UP;
pub const COMPRESS: &str = glyph::FILE_ARCHIVE;
pub const MORE: &str = bold::DOTS_THREE;
pub const WARNING: &str = glyph::WARNING;
pub const CHECK: &str = bold::CHECK;
pub const CHEVRON_DOWN: &str = bold::CARET_DOWN;
pub const CHEVRON_UP: &str = bold::CARET_UP;
pub const PLAY: &str = glyph::PLAY;
pub const PAUSE: &str = glyph::PAUSE;
pub const QUALITY: &str = glyph::SPARKLE;
pub const INFO: &str = glyph::INFO;
pub const RESTORE: &str = glyph::ARROW_COUNTER_CLOCKWISE;
pub const GRID_LARGE: &str = glyph::SQUARES_FOUR;
pub const GRID_SMALL: &str = glyph::GRID_NINE;
pub const BACK: &str = bold::CARET_LEFT;
pub const FORWARD: &str = bold::CARET_RIGHT;
pub const GO: &str = bold::ARROW_RIGHT;

pub const UNDO: &str = bold::ARROW_U_UP_LEFT;
pub const REDO: &str = bold::ARROW_U_UP_RIGHT;
pub const FRAME_BACK: &str = glyph::SKIP_BACK;
pub const FRAME_ON: &str = glyph::SKIP_FORWARD;
/// The timeline icons, drawn from the sheet in [`super::event_icons`] rather
/// than from a font, so they look the way the sheet was drawn.
pub const KILL: &str = "clip:kill";
pub const DEATH: &str = "clip:death";
pub const FLASH: &str = "clip:flash";
pub const HEADSHOT: &str = "clip:headshot";
pub const MVP: &str = "clip:mvp";
pub const ACE: &str = "clip:ace";
pub const SNIPER: &str = "clip:sniper";
pub const KNIFE: &str = "clip:knife";
pub const FLASHED_KILL: &str = "clip:flashed_kill";
pub const SMOKED_KILL: &str = "clip:smoked_kill";
/// No-scope and knife come from the kill feed and our own footage, not from GSI:
/// the game never reports the scope state.
pub const NOSCOPE: &str = "clip:noscope";
/// The kill-feed sheet: glyphs cut from a real kill-feed row, drawn for the
/// marks the game state cannot see.
pub const WALLBANG: &str = "kill:wallbang";
pub const JUMPSHOT: &str = "kill:jumpshot";
pub const THRU_SMOKE: &str = "kill:thru_smoke";
pub const BOMB_PLANTED: &str = "clip:bomb_planted";
pub const BOMB_EXPLODED: &str = "clip:bomb_exploded";
/// What stays is solid, what goes is faint, with the playhead between.
pub const TRIM_START: &str = "shape:trim-start";
pub const TRIM_END: &str = "shape:trim-end";
pub const SNAP: &str = bold::MAGNET;
pub const DETACH: &str = bold::LINK_BREAK;
pub const TURN: &str = bold::ARROW_CLOCKWISE;
pub const FIT: &str = bold::ARROWS_OUT_LINE_HORIZONTAL;
pub const TEXT: &str = bold::TEXT_T;
pub const MUSIC: &str = glyph::MUSIC_NOTES;
pub const FRAME: &str = bold::CROP;

const LINE_ICONS: [&str; 19] = [SNAP, DETACH, UNDO, REDO, TURN, FIT, TEXT, FRAME, CLOSE, ADD, MINUS, MORE, CHECK, CHEVRON_DOWN, CHEVRON_UP, BACK, FORWARD, GO, SEARCH];

/// The font an icon must be drawn with.
pub fn font(icon: &str, size: f32) -> FontId {
    if LINE_ICONS.contains(&icon) {
        FontId::new(size, FontFamily::Name(BOLD_FAMILY.into()))
    } else {
        FontId::new(size, FontFamily::Proportional)
    }
}

/// An icon as rich text, for use inside labels and buttons.
pub fn text(icon: &str, size: f32, color: Color32) -> RichText {
    RichText::new(icon).font(font(icon, size)).color(color)
}



/// Fullscreen and back: four round-cornered brackets, drawn as shapes so
/// they stay crisp and even at any size.
pub const FULLSCREEN: &str = "shape:fullscreen";
pub const FULLSCREEN_EXIT: &str = "shape:fullscreen-exit";

/// One icon of an event sheet, fitted into a `size` box and tinted. The sheets
/// are parsed once (see [`super::event_icons`]); `key` is the icon's full name,
/// so a word in both sheets keeps its own texture.
fn paint_icon_image(painter: &egui::Painter, center: Pos2, key: &str, image: &egui::ColorImage, size: f32, color: Color32) -> Rect {
    let tex = super::event_icons::texture(painter.ctx(), key, image);
    let (iw, ih) = (image.size[0] as f32, image.size[1] as f32);
    let scale = size / iw.max(ih).max(1.0);
    let rect = Rect::from_center_size(center, Vec2::new(iw * scale, ih * scale));
    painter.image(tex, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), color);
    rect
}

fn paint_brackets(p: &egui::Painter, center: Pos2, size: f32, out: bool, color: Color32) -> Rect {
    let half = size * 0.40;
    let arm = size * 0.26;
    let bend = size * 0.10;
    let w = (size * 0.105).max(1.5);
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        // Outwards the bracket turns at the far corner, inwards near the middle.
        let (corner, dir) = if out { (half, -1.0) } else { (size * 0.15, 1.0) };
        let at = |x: f32, y: f32| center + egui::vec2(sx * (corner + dir * x), sy * (corner + dir * y));
        let mut pts = vec![at(arm, 0.0)];
        for i in 0..=5 {
            let a = i as f32 / 5.0 * std::f32::consts::FRAC_PI_2;
            pts.push(at(bend * (1.0 - a.sin()), bend * (1.0 - a.cos())));
        }
        pts.push(at(0.0, arm));
        for end in [pts[0], pts[pts.len() - 1]] {
            p.circle_filled(end, w / 2.0, color);
        }
        p.add(egui::Shape::line(pts, egui::Stroke::new(w, color)));
    }
    Rect::from_center_size(center, egui::Vec2::splat(size))
}

fn paint_trim(p: &egui::Painter, center: Pos2, size: f32, start: bool, color: Color32) -> Rect {
    let all = Rect::from_center_size(center, egui::Vec2::splat(size));
    let side = if start { 1.0 } else { -1.0 };
    let line = center.x - side * size * 0.06;
    p.vline(line, all.y_range(), egui::Stroke::new((size * 0.11).max(1.5), color));
    let block = |from: f32, to: f32, c: Color32| {
        let (a, b) = (line + side * size * from, line + side * size * to);
        let r = Rect::from_x_y_ranges(a.min(b)..=a.max(b), center.y - size * 0.27..=center.y + size * 0.27);
        p.rect_filled(r, egui::Rounding::same(size * 0.1), c);
    };
    block(0.16, 0.56, color);
    block(-0.16, -0.46, color.gamma_multiply(0.35));
    all
}

/// Paints an icon centred on `center`. Returns the painted rect.
pub fn paint(painter: &egui::Painter, center: Pos2, icon: &str, size: f32, color: Color32) -> Rect {
    if let Some(name) = icon.strip_prefix("clip:") {
        let Some(image) = super::event_icons::lookup(name) else {
            // Nothing to draw: an empty rect at the center.
            return Rect::from_center_size(center, Vec2::ZERO);
        };
        return paint_icon_image(painter, center, icon, image, size, color);
    }
    if let Some(name) = icon.strip_prefix("kill:") {
        let Some(image) = super::event_icons::lookup_kill(name) else {
            // Nothing to draw: an empty rect at the center.
            return Rect::from_center_size(center, Vec2::ZERO);
        };
        return paint_icon_image(painter, center, icon, image, size, color);
    }
    if let Some(line) = icon.strip_prefix("line:") {
        let font = FontId::new(size, FontFamily::Name(BOLD_FAMILY.into()));
        return painter.text(center, egui::Align2::CENTER_CENTER, line, font, color);
    }
    if icon == FULLSCREEN || icon == FULLSCREEN_EXIT {
        return paint_brackets(painter, center, size, icon == FULLSCREEN, color);
    }
    if icon == TRIM_START || icon == TRIM_END {
        return paint_trim(painter, center, size, icon == TRIM_START, color);
    }
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        icon,
        font(icon, size),
        color,
    )
}
