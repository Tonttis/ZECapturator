//! Where the pictures sit in the frame.

use super::*;

impl Project {
    /// Width of the finished picture by its height.
    pub fn aspect(&self) -> f32 {
        let (w, h) = self.canvas();
        w as f32 / h as f32
    }

    // --- picture ---------------------------------------------------------

    /// Size of the finished video before any scaling, both even.
    pub fn canvas(&self) -> (u32, u32) {
        // The first video decides; a picture only when there is nothing else.
        let first = self.all_parts().find(|p| !self.media[p.media].still).or_else(|| self.all_parts().next());
        let (w, h) = first.map_or((1920, 1080), |p| {
            let m = &self.media[p.media];
            (m.width.max(16), m.height.max(16))
        });
        let short = w.min(h);
        let long = |a: u32, b: u32| short * a / b;
        let (w, h) = match self.shape {
            Shape::Original => (w, h),
            Shape::Wide => (long(16, 9), short),
            Shape::Tall => (short, long(16, 9)),
            Shape::Square => (short, short),
            Shape::Portrait => (short, long(5, 4)),
        };
        (w & !1, h & !1)
    }

    /// Size of a part's picture as shares of a frame, before its own zoom.
    pub fn base_size(&self, p: &Part, shape: f32) -> (f32, f32) {
        let m = &self.media[p.media];
        let own = m.width.max(1) as f32 / m.height.max(1) as f32;
        let wider = own > shape;
        // What lies on top of something is never cut to fill.
        let fill = self.edges == Edges::Fill && (self.parts.is_empty() || self.layer(p.id).is_none());
        let (w, h) = if fill == wider { (own / shape, 1.0) } else { (1.0, shape / own) };
        // Nearly the same shape: no hairline bars.
        let near = (own / shape - 1.0).abs() < 0.01;
        if near { (1.0, 1.0) } else { (w, h) }
    }

    /// The zooms at which a part shows whole, and fills the frame.
    pub fn fit_and_fill(&self, p: &Part) -> (f32, f32) {
        let (w, h) = self.base_size(p, self.aspect());
        (1.0 / w.max(h), 1.0 / w.min(h))
    }

    /// The whole picture of a part in a frame, not cut and not turned.
    pub fn whole(&self, p: &Part, shape: f32) -> [f32; 4] {
        let (w, h) = self.base_size(p, shape);
        let zoom = p.zoom.clamp(ZOOM.0, ZOOM.1);
        let (w, h) = (w * zoom, h * zoom);
        // A bit of it always stays in the frame.
        let keep = |at: f32, size: f32| at.clamp(0.05 - size / 2.0, 0.95 + size / 2.0);
        [keep(p.pos.0, w) - w / 2.0, keep(p.pos.1, h) - h / 2.0, w, h]
    }

    /// Where a part goes in a picture of the given shape (width / height).
    pub fn place(&self, p: &Part, shape: f32) -> Placed {
        let [x, y, w, h] = self.whole(p, shape);
        let turn = p.turn;
        if turn != 0.0 {
            return Placed { from: [0.0, 0.0, 1.0, 1.0], to: [x, y, w, h], turn };
        }
        // What reaches beyond the frame is cut off.
        let axis = |at: f32, size: f32| {
            let (a, b) = (at.max(0.0), (at + size).min(1.0));
            ((a - at) / size, (b - a) / size, a, b - a)
        };
        let (fx, fw, tx, tw) = axis(x, w);
        let (fy, fh, ty, th) = axis(y, h);
        Placed { from: [fx, fy, fw, fh], to: [tx, ty, tw, th], turn }
    }

    /// The highest frame rate among the clips used.
    pub fn top_fps(&self) -> u32 {
        self.all_parts().map(|p| self.media[p.media].fps).max().unwrap_or(60).clamp(10, 240)
    }
}
