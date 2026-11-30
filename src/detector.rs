//! Is there a picture? Watches the preview frames to tell when a tape has ended.
//!
//! When a tape ends the video does not simply stop: the VCR shows a blue (or black) screen, the card may
//! repeat its last frame, or the frames stop arriving altogether. All of those are "no picture". A change
//! only counts once it has lasted a while (`hold`), so a short fade to black in the middle of a tape is
//! not taken for the end.
//!
//! The detector reports changes both ways. The recorder uses "no picture" to stop at the end of a tape;
//! "picture" is there for starting a recording on its own when a tape begins to play.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Signal {
    Picture,
    NoPicture,
}

/// The signal changed to `to`, and has been like that since `since`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Transition {
    pub to: Signal,
    pub since: Instant,
}

/// No frame for this long means the frames stopped (signal lost, or ffmpeg stuck).
pub const NO_FRAMES: Duration = Duration::from_secs(2);
/// Every how many pixels a sample is taken, across and down.
const STEP: usize = 4;
/// How far (0-255, per channel) a pixel can be from the main colour and still count as that colour.
/// Analog noise on a flat screen stays well within it.
const NEAR: i32 = 24;
/// The share of the picture that must be one colour for it to be a flat screen. Not 100%: a VCR writes
/// its messages ("STOP", the counter) on the blue screen.
const DOMINANT: f32 = 0.95;
/// Mean change in brightness (0-255) between two frames below which the picture is frozen. Real analog
/// video always moves more than this, even a still shot, because of the noise; a card repeating its last
/// frame does not move at all.
const FROZEN: f32 = 0.3;

/// The middle of the frame, where the sampled pixels come from: the edges have black borders (overscan)
/// and, at the bottom, the noise of the VCR's head switching.
fn centre(w: usize, h: usize) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
    (w / 10..w - w / 10, h / 10..h - h / 10)
}

/// Whether an RGB frame is one flat colour (blue screen, black...), allowing for a little text on it.
pub fn is_flat(rgb: &[u8], w: usize, h: usize) -> bool {
    let (xs, ys) = centre(w, h);
    let mut samples: Vec<[u8; 3]> = Vec::with_capacity(xs.len() / STEP * ys.len() / STEP + 1);
    for y in ys.step_by(STEP) {
        for x in xs.clone().step_by(STEP) {
            let i = (y * w + x) * 3;
            if let Some(p) = rgb.get(i..i + 3) {
                samples.push([p[0], p[1], p[2]]);
            }
        }
    }
    if samples.is_empty() {
        return false;
    }
    // the main colour: the fullest bin of a coarse histogram (16 levels per channel), averaged
    let bin = |p: &[u8; 3]| (p[0] as usize >> 4) << 8 | (p[1] as usize >> 4) << 4 | (p[2] as usize >> 4);
    let mut hist = vec![0u32; 4096];
    for p in &samples {
        hist[bin(p)] += 1;
    }
    let top = (0..hist.len()).max_by_key(|i| hist[*i]).unwrap_or(0);
    let mut sum = [0u64; 3];
    for p in samples.iter().filter(|p| bin(p) == top) {
        for c in 0..3 {
            sum[c] += p[c] as u64;
        }
    }
    let n = hist[top].max(1) as u64;
    let main = sum.map(|s| (s / n) as i32);
    let near = samples.iter().filter(|p| (0..3).all(|c| (p[c] as i32 - main[c]).abs() <= NEAR)).count();
    near as f32 >= DOMINANT * samples.len() as f32
}

/// The brightness of the sampled pixels, to compare one frame with the next.
fn luma_samples(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (xs, ys) = centre(w, h);
    let mut out = vec![];
    for y in ys.step_by(STEP) {
        for x in xs.clone().step_by(STEP) {
            let i = (y * w + x) * 3;
            if let Some(p) = rgb.get(i..i + 3) {
                out.push(((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8);
            }
        }
    }
    out
}

fn mean_difference(a: &[u8], b: &[u8]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return f32::MAX;
    }
    a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs()).sum::<u32>() as f32 / a.len() as f32
}

pub struct Detector {
    /// how long "no picture" must last to count
    hold_no_picture: Duration,
    /// how long a picture must last to count
    hold_picture: Duration,
    current: Option<Signal>,
    /// a different signal seen since this moment, not yet held long enough
    candidate: Option<(Signal, Instant)>,
    previous: Option<Vec<u8>>,
    /// the last frame, or the reset if there was none since
    last_frame: Instant,
}

impl Detector {
    pub fn new(hold_no_picture: Duration, hold_picture: Duration, now: Instant) -> Self {
        Detector { hold_no_picture, hold_picture, current: None, candidate: None, previous: None, last_frame: now }
    }

    #[cfg(test)]
    pub fn current(&self) -> Option<Signal> {
        self.current
    }

    /// A signal different from the current one that has not lasted long enough yet: which, and for how long.
    pub fn pending(&self, now: Instant) -> Option<(Signal, Duration)> {
        self.candidate.map(|(s, since)| (s, now.saturating_duration_since(since)))
    }

    pub fn hold(&self, s: Signal) -> Duration {
        match s {
            Signal::Picture => self.hold_picture,
            Signal::NoPicture => self.hold_no_picture,
        }
    }

    /// A new frame arrived at `now`.
    pub fn frame(&mut self, rgb: &[u8], w: usize, h: usize, now: Instant) -> Option<Transition> {
        let luma = luma_samples(rgb, w, h);
        let frozen = self.previous.as_ref().map(|p| mean_difference(p, &luma) < FROZEN).unwrap_or(false);
        self.previous = Some(luma);
        self.last_frame = now;
        let signal = if frozen || is_flat(rgb, w, h) { Signal::NoPicture } else { Signal::Picture };
        self.observe(signal, now, now)
    }

    /// Call regularly: notices when frames stop arriving.
    pub fn check(&mut self, now: Instant) -> Option<Transition> {
        if now.saturating_duration_since(self.last_frame) >= NO_FRAMES {
            return self.observe(Signal::NoPicture, self.last_frame, now);
        }
        None
    }

    fn observe(&mut self, signal: Signal, at: Instant, now: Instant) -> Option<Transition> {
        if self.current == Some(signal) {
            self.candidate = None;
            return None;
        }
        let since = match self.candidate {
            Some((s, since)) if s == signal => since,
            _ => {
                self.candidate = Some((signal, at));
                at
            }
        };
        if now.saturating_duration_since(since) >= self.hold(signal) {
            self.current = Some(signal);
            self.candidate = None;
            return Some(Transition { to: signal, since });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 640;
    const H: usize = 480;

    fn flat(rgb: [u8; 3]) -> Vec<u8> {
        rgb.repeat(W * H)
    }

    /// A busy picture: a pattern that changes with `seed`, so consecutive frames differ like real video.
    fn picture(seed: u32) -> Vec<u8> {
        let mut v = Vec::with_capacity(W * H * 3);
        let mut x = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        for _ in 0..W * H * 3 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            v.push((x >> 24) as u8);
        }
        v
    }

    /// Analog-like noise on top of a frame.
    fn noisy(mut v: Vec<u8>, amount: i32, seed: u32) -> Vec<u8> {
        let n = picture(seed);
        for (p, r) in v.iter_mut().zip(n) {
            *p = (*p as i32 + (r as i32 * amount * 2 / 255 - amount)).clamp(0, 255) as u8;
        }
        v
    }

    /// Text on a blue screen, like a VCR's "STOP" and counter: a white block covering ~2% of the frame.
    fn blue_with_text() -> Vec<u8> {
        let mut v = flat([16, 32, 200]);
        for y in 200..240 {
            for x in 250..400 {
                let i = (y * W + x) * 3;
                v[i..i + 3].copy_from_slice(&[235, 235, 235]);
            }
        }
        v
    }

    #[test]
    fn flat_screens_are_flat_and_pictures_are_not() {
        assert!(is_flat(&flat([16, 32, 200]), W, H), "blue screen");
        assert!(is_flat(&flat([0, 0, 0]), W, H), "black");
        assert!(is_flat(&noisy(flat([16, 32, 200]), 8, 1), W, H), "blue with analog noise");
        assert!(is_flat(&blue_with_text(), W, H), "blue with the VCR's messages on it");
        assert!(!is_flat(&picture(1), W, H), "a busy picture");
        // half the picture one colour and half another is a picture, not a flat screen
        let mut half = flat([16, 32, 200]);
        half[..W * H * 3 / 2].fill(120);
        assert!(!is_flat(&half, W, H));
    }

    #[test]
    fn the_black_borders_of_a_capture_do_not_matter() {
        let mut v = flat([16, 32, 200]);
        for y in 0..H {
            for x in (0..16).chain(W - 16..W) {
                let i = (y * W + x) * 3;
                v[i..i + 3].copy_from_slice(&[0, 0, 0]);
            }
        }
        assert!(is_flat(&v, W, H));
    }

    fn feed(d: &mut Detector, frame: &[u8], from: Instant, secs: f32, fps: f32) -> Vec<Transition> {
        let mut out = vec![];
        let n = (secs * fps) as u32;
        for i in 0..n {
            let t = from + Duration::from_secs_f32(i as f32 / fps);
            out.extend(d.frame(frame, W, H, t));
            out.extend(d.check(t));
        }
        out
    }

    #[test]
    fn a_blue_screen_counts_only_after_the_hold_time() {
        let t0 = Instant::now();
        let mut d = Detector::new(Duration::from_secs(10), Duration::from_secs(2), t0);
        // a moving picture: after 2 s it is known to be a picture
        let mut seen = vec![];
        for i in 0..60u32 {
            let t = t0 + Duration::from_millis(i as u64 * 83);
            seen.extend(d.frame(&picture(i), W, H, t));
        }
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].to, Signal::Picture);
        // then a blue screen: nothing for 9 s, then "no picture" dated from when it began
        let blue_at = t0 + Duration::from_secs(5);
        let early = feed(&mut d, &blue_with_text(), blue_at, 9.0, 12.0);
        assert!(early.is_empty(), "{early:?}");
        assert_eq!(d.pending(blue_at + Duration::from_secs(9)).map(|p| p.0), Some(Signal::NoPicture));
        let late = feed(&mut d, &blue_with_text(), blue_at + Duration::from_secs(9), 2.0, 12.0);
        assert_eq!(late, [Transition { to: Signal::NoPicture, since: blue_at }]);
        assert_eq!(d.current(), Some(Signal::NoPicture));
    }

    #[test]
    fn a_short_fade_to_black_is_not_the_end() {
        let t0 = Instant::now();
        let mut d = Detector::new(Duration::from_secs(10), Duration::from_secs(2), t0);
        let mut t = t0;
        let mut all = vec![];
        for i in 0..36u32 {
            all.extend(d.frame(&picture(i), W, H, t));
            t += Duration::from_millis(83);
        }
        all.extend(feed(&mut d, &flat([0, 0, 0]), t, 5.0, 12.0));
        t += Duration::from_secs(5);
        for i in 0..36u32 {
            all.extend(d.frame(&picture(100 + i), W, H, t));
            t += Duration::from_millis(83);
        }
        assert!(all.iter().all(|x| x.to == Signal::Picture), "{all:?}");
        assert!(d.pending(t).is_none(), "the black was forgotten when the picture came back");
    }

    #[test]
    fn a_frozen_frame_and_frames_that_stop_are_no_picture() {
        let t0 = Instant::now();
        let mut d = Detector::new(Duration::from_secs(5), Duration::from_secs(1), t0);
        let still = picture(7);
        let frozen = feed(&mut d, &still, t0, 6.0, 12.0);
        assert_eq!(frozen.last().map(|t| t.to), Some(Signal::NoPicture), "the same frame over and over");

        let mut d = Detector::new(Duration::from_secs(5), Duration::from_secs(1), t0);
        assert!(d.frame(&picture(1), W, H, t0).is_none());
        // nothing more arrives: after the hold, "no picture" since the last frame
        let mut got = None;
        for s in 1..=8 {
            got = got.or(d.check(t0 + Duration::from_secs(s)));
        }
        assert_eq!(got, Some(Transition { to: Signal::NoPicture, since: t0 }));
    }

    #[test]
    fn a_still_shot_with_analog_noise_is_a_picture() {
        let t0 = Instant::now();
        let mut d = Detector::new(Duration::from_secs(3), Duration::from_secs(1), t0);
        let still = picture(3);
        let mut all = vec![];
        for i in 0..60u32 {
            all.extend(d.frame(&noisy(still.clone(), 3, i), W, H, t0 + Duration::from_millis(i as u64 * 83)));
        }
        assert_eq!(all.iter().map(|t| t.to).collect::<Vec<_>>(), [Signal::Picture]);
    }
}
