//! Plays an edit. Sound is the clock: one thread mixes it a moment ahead, a
//! second one hands out the picture that belongs to what is being heard. Two
//! reels take turns, the idle one already waiting at the next cut, so cuts
//! play without a hitch. Every track above has a reel of its own while it
//! shows. While paused, exact stills come from `Scrubber`s.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use egui::ColorImage;

use super::look;
use super::mix::Mixer;
use super::model::{Look, Project};
use crate::audio_out::PcmOut;
use crate::player::{Reel, Scrubber};
use crate::video_out::MediaFoundation;

/// Sound mixed ahead of what is heard.
const SOUND_AHEAD: f64 = 0.18;
/// The next cut is prepared this long before it comes.
const PREPARE: f64 = 1.5;
const BYTES_PER_SEC: f64 = 48_000.0 * 4.0;

/// One run of playback; a new one starts with every play, jump or edit.
#[derive(Clone)]
struct Run {
    no: u64,
    from: f64,
    project: Arc<Project>,
    size: (u32, u32),
    /// When the sound thread began pushing; `None` until then.
    began: Option<Instant>,
    /// The first picture is there, the sound may start.
    picture: bool,
}

/// A new picture to show.
pub struct Shot {
    /// [`MAIN`], or the id of the part on a track above.
    pub slot: u64,
    pub media: usize,
    pub img: Arc<ColorImage>,
}

/// The main track among the [`Shot`]s.
pub const MAIN: u64 = 0;

/// In its colours, and shared.
fn finished(mut img: ColorImage, l: &Look) -> Arc<ColorImage> {
    look::on_rgb(&mut img.pixels, l);
    Arc::new(img)
}

#[derive(Default)]
struct State {
    run: Option<Run>,
    runs: u64,
    /// The newest picture of every track that has one.
    out: Vec<Shot>,
    /// Played to the end.
    ended: bool,
    pos: f64,
}

struct Shared {
    st: Mutex<State>,
    wake: Condvar,
    quit: AtomicBool,
    sound: PcmOut,
    ctx: egui::Context,
}

impl Shared {
    /// Time on the timeline being heard.
    fn clock(&self, run: &Run) -> Option<f64> {
        let began = run.began?.elapsed().as_secs_f64();
        let heard = self.sound.played_bytes() as f64 / BYTES_PER_SEC;
        // No sound device: go by the wall clock.
        let t = if heard <= 0.0 && began > 0.8 { began - 0.1 } else { heard };
        Some((run.from + t).min(run.project.total()))
    }

    /// Waits for a run other than `seen`; `None` = quit.
    fn next_run(&self, seen: u64) -> Option<Run> {
        let mut g = self.st.lock().ok()?;
        loop {
            if self.quit.load(Ordering::Acquire) {
                return None;
            }
            match &g.run {
                Some(r) if r.no != seen => return Some(r.clone()),
                _ => g = self.wake.wait(g).ok()?,
            }
        }
    }

    /// The run if it is still the current one.
    fn still(&self, no: u64) -> Option<Run> {
        let g = self.st.lock().ok()?;
        (!self.quit.load(Ordering::Acquire)).then(|| g.run.clone().filter(|r| r.no == no)).flatten()
    }
}

pub struct Preview {
    s: Arc<Shared>,
    project: Arc<Project>,
    size: (u32, u32),
    gain: Arc<AtomicU32>,
    pos: f64,
    playing: bool,
    stills: HashMap<usize, Scrubber>,
    /// The media and time last asked of the stills.
    still: Option<(usize, f64)>,
    /// The same for the parts above, by their ids.
    above: HashMap<u64, (Scrubber, f64)>,
}

impl Preview {
    /// `size`: the box in pixels the picture is shown in.
    pub fn open(project: Arc<Project>, size: (u32, u32), ctx: egui::Context) -> Self {
        let gain = Arc::new(AtomicU32::new(1.0_f32.to_bits()));
        let s = Arc::new(Shared {
            st: Mutex::default(),
            wake: Condvar::new(),
            quit: AtomicBool::new(false),
            sound: PcmOut::open(gain.clone()),
            ctx,
        });
        let (a, b) = (s.clone(), s.clone());
        thread::spawn(move || sound_loop(&a));
        thread::spawn(move || picture_loop(&b));
        let mut me = Self { s, project, size, gain, pos: 0.0, playing: false, stills: HashMap::new(), still: None, above: HashMap::new() };
        me.show_still();
        me
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn pos(&self) -> f64 {
        self.pos
    }

    /// Volume of the preview only, 0 to 1.
    pub fn set_gain(&self, gain: f32) {
        self.gain.store(gain.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    /// The edit changed.
    pub fn set_project(&mut self, project: Arc<Project>) {
        let kept: Vec<u64> = project.layers.iter().map(|l| l.part.id).collect();
        self.above.retain(|id, _| kept.contains(id));
        self.above.values_mut().for_each(|s| s.1 = -1.0);
        self.project = project;
        self.pos = self.pos.min(self.project.total());
        self.still = None;
        self.restart();
    }

    pub fn set_size(&mut self, size: (u32, u32)) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.stills.values().for_each(|s| s.resize(size));
        self.above.values_mut().for_each(|s| {
            s.0.resize(size);
            s.1 = -1.0;
        });
        self.still = None;
        self.restart();
    }

    pub fn play(&mut self) {
        if self.pos >= self.project.total() - 0.05 {
            self.pos = 0.0;
        }
        self.playing = true;
        self.restart();
    }

    pub fn pause(&mut self) {
        if self.playing {
            self.playing = false;
            self.restart();
        }
    }

    pub fn seek(&mut self, t: f64) {
        self.pos = t.clamp(0.0, self.project.total());
        self.restart();
    }

    /// Starts a new run from here, or shows the still.
    fn restart(&mut self) {
        if let Ok(mut g) = self.s.st.lock() {
            g.runs += 1;
            g.ended = false;
            g.out.clear();
            g.pos = self.pos;
            let no = g.runs;
            g.run = self.playing.then(|| Run { no, from: self.pos, project: self.project.clone(), size: self.size, began: None, picture: false });
            self.s.sound.flush();
        }
        self.s.wake.notify_all();
        if !self.playing {
            self.show_still();
        }
    }

    fn show_still(&mut self) {
        self.stills_above();
        let Some((media, t)) = self.project.source_at(self.pos).filter(|s| !self.project.media[s.0].still) else { return };
        if self.still == Some((media, t)) {
            return;
        }
        if let Some((old, _)) = self.still.filter(|s| s.0 != media) {
            if let Some(s) = self.stills.get(&old) {
                s.forget();
            }
        }
        self.still = Some((media, t));
        let m = &self.project.media[media];
        let (size, ctx) = (self.size, self.s.ctx.clone());
        self.stills.entry(media).or_insert_with(|| Scrubber::open(Path::new(&m.path), m.fps, size, ctx)).want(t as f32);
    }

    fn stills_above(&mut self) {
        let p = self.project.clone();
        for l in p.layers.iter().filter(|l| !p.media[l.part.media].still && p.layer_shows(l, self.pos)) {
            let (m, t) = (&p.media[l.part.media], l.part.source_at(self.pos - l.at).min((l.part.end - 0.004).max(l.part.start)));
            let (size, ctx) = (self.size, self.s.ctx.clone());
            let s = self.above.entry(l.part.id).or_insert_with(|| (Scrubber::open(Path::new(&m.path), m.fps, size, ctx), -1.0));
            if s.1 != t {
                s.1 = t;
                s.0.want(t as f32);
            }
        }
    }

    /// Call every frame: moves the position along and returns the new
    /// pictures.
    pub fn update(&mut self) -> Vec<Shot> {
        if !self.playing {
            let mut out = Vec::new();
            let own = |img: Arc<ColorImage>, l: Look| if l.is_plain() { img } else { finished((*img).clone(), &l) };
            if let Some((media, _)) = self.still {
                if let Some(f) = self.stills.get(&media).and_then(Scrubber::take) {
                    let l = self.project.part_at(self.pos).map_or_else(Look::default, |(i, _)| self.project.parts[i].look);
                    out.push(Shot { slot: MAIN, media, img: own(f.1, l) });
                }
            }
            for (id, (s, _)) in &self.above {
                if let (Some(f), Some(p)) = (s.take(), self.project.any(*id)) {
                    out.push(Shot { slot: *id, media: p.media, img: own(f.1, p.look) });
                }
            }
            return out;
        }
        let (out, pos, ended) = {
            let Ok(mut g) = self.s.st.lock() else { return Vec::new() };
            (std::mem::take(&mut g.out), g.pos, g.ended)
        };
        self.pos = pos;
        if ended {
            self.pos = self.project.total();
            self.playing = false;
            self.restart();
        }
        out
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        {
            // Without a run both threads leave their loops and see `quit`.
            let mut g = self.s.st.lock().unwrap_or_else(|e| e.into_inner());
            self.s.quit.store(true, Ordering::Release);
            g.run = None;
            self.s.sound.flush();
        }
        self.s.wake.notify_all();
    }
}

fn sound_loop(s: &Shared) {
    let _mf = MediaFoundation::start();
    let mut seen = 0;
    while let Some(run) = s.next_run(seen) {
        seen = run.no;
        let mut mixer = Mixer::new(run.project.clone(), run.from);
        // Ready to go before the clock starts.
        let mut first = mixer.read(960);
        let asked = Instant::now();
        while s.still(seen).is_some_and(|r| !r.picture) && asked.elapsed() < Duration::from_millis(600) {
            thread::sleep(Duration::from_millis(2));
        }
        let mut sent = 0.0;
        loop {
            let Some(now) = s.st.lock().ok().and_then(|mut g| {
                let r = g.run.as_mut().filter(|r| r.no == seen)?;
                r.began.get_or_insert_with(Instant::now);
                Some(r.clone())
            }) else {
                break;
            };
            let heard = s.clock(&now).unwrap_or(run.from) - run.from;
            if sent - heard >= SOUND_AHEAD {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            // Silence past the end keeps the clock going up to it.
            let pcm = first.take().or_else(|| mixer.read(960)).unwrap_or_else(|| vec![0; 960 * 4]);
            // Under the lock, so nothing of this run follows the flush that
            // starts the next one.
            let Ok(g) = s.st.lock() else { return };
            if g.run.as_ref().is_none_or(|r| r.no != seen) {
                break;
            }
            s.sound.push_pcm(&pcm);
            sent += pcm.len() as f64 / BYTES_PER_SEC;
        }
    }
}

/// A reel and the part it was set up for.
struct Slot {
    reel: Reel,
    part: Option<u64>,
}

impl Shared {
    /// Hands out a picture of run `no`, in place of an older one.
    fn show(&self, no: u64, shot: Shot) {
        let Ok(mut g) = self.st.lock() else { return };
        if g.run.as_ref().is_some_and(|r| r.no == no) {
            g.out.retain(|s| s.slot != shot.slot);
            g.out.push(shot);
        }
        drop(g);
        self.ctx.request_repaint();
    }
}

/// Frames closer than a 60th of a second on screen are not shown.
fn step(speed: f32) -> f64 {
    if speed > 1.0 { f64::from(speed) / 60.0 * 0.75 } else { 0.0 }
}

/// The tracks above at `t`: reels are set up a little early and let go when
/// their part is over.
fn play_above(s: &Shared, run: &Run, size: (u32, u32), t: f64, reels: &mut Vec<(u64, Reel)>) {
    let p = &run.project;
    reels.retain(|(id, _)| p.layer(*id).is_some_and(|l| t < l.end()));
    for l in p.layers.iter().filter(|l| !p.media[l.part.media].still && t > l.at - PREPARE && t < l.end()) {
        let src = l.part.source_at((t - l.at).max(0.0));
        let k = reels.iter().position(|r| r.0 == l.part.id).unwrap_or_else(|| {
            let reel = Reel::new();
            reel.start(Path::new(&p.media[l.part.media].path), src, step(l.part.speed), size);
            reels.push((l.part.id, reel));
            reels.len() - 1
        });
        if t >= l.at {
            if let Some(img) = reels[k].1.due(src + 0.002) {
                s.show(run.no, Shot { slot: l.part.id, media: l.part.media, img: finished(img, &l.part.look) });
            }
        }
    }
}

fn picture_loop(s: &Shared) {
    let mut slots = [Slot { reel: Reel::new(), part: None }, Slot { reel: Reel::new(), part: None }];
    let mut seen = 0;
    while let Some(run) = s.next_run(seen) {
        seen = run.no;
        let p = &run.project;
        slots.iter_mut().for_each(|s| s.part = None);
        let mut on = 0;
        let total = p.total();
        let mut shown = false;
        let mut above: Vec<(u64, Reel)> = Vec::new();
        while let Some(now) = s.still(seen) {
            let t = s.clock(&now).unwrap_or(run.from);
            play_above(s, &run, now.size, t, &mut above);
            // Nothing, or a picture that just stays, on the main track.
            let Some((i, at)) = p.part_at(t).filter(|(i, _)| !p.media[p.parts[*i].media].still) else {
                shown = true;
                let next = p.part_at(t).map(|(i, at)| (i + 1, at + p.parts[i].len() - t));
                if let Some(n) = next.filter(|n| n.1 < PREPARE).and_then(|n| p.parts.get(n.0)).filter(|n| !p.media[n.media].still) {
                    if slots[on].part != Some(n.id) {
                        slots[on].reel.start(Path::new(&p.media[n.media].path), n.start, step(n.speed), now.size);
                        slots[on].part = Some(n.id);
                    }
                }
                if !keep_time(s, seen, t, total, true) {
                    break;
                }
                thread::sleep(Duration::from_millis(8));
                continue;
            };
            let part = &p.parts[i];
            let path = Path::new(&p.media[part.media].path);
            if slots[on].part != Some(part.id) {
                let other = 1 - on;
                if slots[other].part == Some(part.id) {
                    on = other;
                } else if shown && slots[on].part.is_some() && i > 0 && p.joined(i) && slots[on].part == Some(p.parts[i - 1].id) && p.parts[i - 1].speed == part.speed {
                    // Split but not moved: just read on.
                    slots[on].part = Some(part.id);
                } else {
                    slots[on].reel.start(path, part.source_at(t - at), step(part.speed), now.size);
                    slots[on].part = Some(part.id);
                }
            }
            let src = part.source_at(t - at);
            let due = slots[on].reel.due(src + 0.002);
            if due.is_some() || (!shown && slots[on].reel.ready()) {
                // The first picture may lie a little ahead of the start.
                let img = due.or_else(|| slots[on].reel.due(f64::MAX));
                if let Some(img) = img {
                    s.show(seen, Shot { slot: MAIN, media: part.media, img: finished(img, &part.look) });
                }
                shown = true;
            }
            // Set up the next cut on the idle reel.
            let left = at + part.len() - t;
            if let Some(next) = p.parts.get(i + 1).filter(|n| left < PREPARE && !p.media[n.media].still && (!p.joined(i + 1) || n.speed != part.speed)) {
                let idle = &mut slots[1 - on];
                if idle.part != Some(next.id) {
                    idle.reel.start(Path::new(&p.media[next.media].path), next.start, step(next.speed), now.size);
                    idle.part = Some(next.id);
                }
            }
            if !keep_time(s, seen, t, total, shown) {
                break;
            }
            let wait = slots[on].reel.next_at().map_or(0.004, |n| (n - src) / f64::from(part.speed)).min(left);
            let wait = if above.is_empty() { wait } else { wait.min(0.006) };
            thread::sleep(Duration::from_secs_f64(wait.clamp(0.001, 0.012)));
        }
    }
}

/// Writes down how far run `no` is. False when it is over.
fn keep_time(s: &Shared, no: u64, t: f64, total: f64, shown: bool) -> bool {
    let Ok(mut g) = s.st.lock() else { return false };
    let Some(r) = g.run.as_mut().filter(|r| r.no == no) else { return true };
    r.picture |= shown;
    g.pos = t;
    if t >= total - 0.004 {
        g.ended = true;
        s.ctx.request_repaint();
        return false;
    }
    true
}
