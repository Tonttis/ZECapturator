//! Reuses the memory of shown frames for the next ones, and caps how much is
//! kept.

use std::sync::{Arc, Mutex};

use egui::{Color32, ColorImage};

#[derive(Default)]
struct Kept {
    free: Vec<Vec<Color32>>,
    /// Smaller ones are not worth keeping.
    pixels: usize,
    most: usize,
}

#[derive(Clone, Default)]
pub(super) struct FrameBufferPool(Arc<Mutex<Kept>>);

impl FrameBufferPool {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Gets memory for `count` frames ready, so that playing does not have to.
    pub(super) fn preallocate(&self, pixels: usize, count: usize) {
        if let Ok(mut kept) = self.0.lock() {
            let free = (0..count).map(|_| vec![Color32::BLACK; pixels]).collect();
            *kept = Kept { free, pixels, most: count.max(4) };
        }
    }

    /// Memory for a frame. What is in it is left over from an older one.
    pub(super) fn take(&self, pixels: usize) -> Vec<Color32> {
        let old = self.0.lock().ok().and_then(|mut kept| {
            std::iter::from_fn(|| kept.free.pop()).find(|old| old.capacity() >= pixels)
        });
        let mut frame = old.unwrap_or_default();
        frame.resize(pixels, Color32::BLACK);
        frame
    }

    pub(super) fn recycle(&self, frame: Vec<Color32>) {
        if let Ok(mut kept) = self.0.lock() {
            if frame.capacity() >= kept.pixels.max(1) && kept.free.len() < kept.most {
                kept.free.push(frame);
            }
        }
    }

    pub(super) fn recycle_image(&self, frame: ColorImage) {
        self.recycle(frame.pixels);
    }
}

/// How many frames of this size may wait to be shown.
/// Small ones are kept few: going to fullscreen, those that wait are still
/// small and look blurry there.
pub(super) fn buffer_capacity_for_dims(w: u32, h: u32) -> usize {
    const BUDGET: u64 = 96 * 1024 * 1024;
    let frame = u64::from(w.max(1)) * u64::from(h.max(1)) * 4;
    let most = if frame < 1920 * 1080 * 4 { 6 } else { 12 };
    (BUDGET / frame).clamp(2, most) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_goes_round() {
        let pool = FrameBufferPool::new();
        pool.preallocate(100, 2);
        let a = pool.take(100);
        let at = a.as_ptr();
        pool.recycle(a);
        let b = pool.take(50);
        assert_eq!(b.as_ptr(), at, "also good for a smaller frame");
        assert_eq!(pool.take(200).len(), 200);
        pool.recycle(Vec::new());
        assert_eq!(buffer_capacity_for_dims(1920, 1080), 12);
        assert_eq!(buffer_capacity_for_dims(64, 64), 6);
    }
}
