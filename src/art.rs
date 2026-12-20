use egui::{
    Color32, Mesh, Painter, Pos2, Rect, Rounding, TextureId,
};
use rewind::ui_kit::{icons, theme::color as theme};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

pub fn paint_empty_thumb_surface(painter: &Painter, rect: Rect, rounding: Rounding) {
    painter.rect_filled(rect, rounding, theme::SURFACE);
    let c = rect.center();
    let r = (rect.height() * 0.16).clamp(10.0, 20.0);
    icons::paint(painter, c, icons::PLAY, r * 1.4, theme::TEXT_DIM);
}

/// Badge for a game with no icon of its own: a plain controller, never a
/// letter.
pub fn paint_game_badge_initial(painter: &Painter, rect: Rect, _game_name: &str, _accent: Color32) {
    let size = rect.width().min(rect.height()) * 0.95;
    icons::paint(painter, rect.center(), icons::GAMES, size, Color32::from_rgb(150, 150, 158));
}

pub fn paint_rounded_image(
    painter: &Painter,
    tex_id: TextureId,
    rect: Rect,
    rounding: Rounding,
    uv: Rect,
    tint: Color32,
) {
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let max_r = (w * 0.5).min(h * 0.5);
    let corners = [
        (rounding.nw.min(max_r), Pos2::new(rect.left() + rounding.nw.min(max_r), rect.top() + rounding.nw.min(max_r)), PI, PI * 1.5),
        (rounding.ne.min(max_r), Pos2::new(rect.right() - rounding.ne.min(max_r), rect.top() + rounding.ne.min(max_r)), PI * 1.5, TAU),
        (rounding.se.min(max_r), Pos2::new(rect.right() - rounding.se.min(max_r), rect.bottom() - rounding.se.min(max_r)), 0.0, FRAC_PI_2),
        (rounding.sw.min(max_r), Pos2::new(rect.left() + rounding.sw.min(max_r), rect.bottom() - rounding.sw.min(max_r)), FRAC_PI_2, PI),
    ];

    // The rim is one physical pixel wide and fades out, so corners and edges
    // look smooth instead of stepped.
    let half = 0.5 / painter.ctx().pixels_per_point();
    let mut rim: Vec<(Pos2, Pos2)> = Vec::with_capacity(96);
    for (r, center, a0, a1) in corners {
        let steps = if r <= 0.5 { 1 } else { (r * 1.6).ceil().clamp(8.0, 32.0) as usize };
        for i in 0..=steps {
            let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
            let dir = egui::Vec2::angled(a);
            rim.push((center + dir * (r - half).max(0.0), center + dir * (r + half)));
        }
    }
    let mut mesh = Mesh::with_texture(tex_id);
    let uv_at = |p: Pos2| {
        Pos2::new(
            uv.left() + ((p.x - rect.left()) / w).clamp(0.0, 1.0) * uv.width(),
            uv.top() + ((p.y - rect.top()) / h).clamp(0.0, 1.0) * uv.height(),
        )
    };
    let mut add = |pos: Pos2, color: Color32| mesh.vertices.push(egui::epaint::Vertex { pos, uv: uv_at(pos), color });
    add(rect.center(), tint);
    for &(inner, outer) in &rim {
        add(inner, tint);
        add(outer, Color32::TRANSPARENT);
    }
    let n = rim.len() as u32;
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b, c, d) = (1 + i * 2, 2 + i * 2, 1 + j * 2, 2 + j * 2);
        mesh.add_triangle(0, a, c);
        mesh.add_triangle(a, b, d);
        mesh.add_triangle(a, d, c);
    }
    painter.add(mesh);
}
