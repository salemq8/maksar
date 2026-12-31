//! Takes the noise of the room out of the voice: fans, air conditioning, hiss and hum all of the time, and keys, clicks and
//! everything else which isn't a voice while nobody is talking.
//!
//! The sound is taken apart into frequencies every 5 ms. For each one there's an estimate of how loud the room is, which
//! follows whatever isn't a voice (Gerkmann and Hendriks, 2012), and what's as loud as that is lowered (Ephraim and Malah,
//! 1985). The long window it looks through and the short one it's put together with keep the delay at 11 ms.

use std::f32::consts::PI;

use crate::dsp::{from_db, to_db};

/// A fast Fourier transform for a power of two. The numbers are pairs of a real and an imaginary part.
struct Fourier {
    turns: Vec<[f32; 2]>,
}

impl Fourier {
    fn new(size: usize) -> Self {
        Self { turns: (0..size / 2).map(|i| { let a = -2.0 * PI * i as f32 / size as f32; [a.cos(), a.sin()] }).collect() }
    }

    /// There's no scaling, so it's `size` times as large after going there and back
    fn run(&self, x: &mut [[f32; 2]], back: bool) {
        let n = x.len();
        let shift = usize::BITS - n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> shift;
            if i < j { x.swap(i, j) }
        }
        let mut half = 1;
        while half < n {
            let step = n / (half * 2);
            for block in x.chunks_exact_mut(half * 2) {
                let (low, high) = block.split_at_mut(half);
                for (i, (a, b)) in low.iter_mut().zip(high).enumerate() {
                    let [c, s] = self.turns[i * step];
                    let s = if back { -s } else { s };
                    let v = [b[0] * c - b[1] * s, b[0] * s + b[1] * c];
                    (*a, *b) = ([a[0] + v[0], a[1] + v[1]], [a[0] - v[0], a[1] - v[1]]);
                }
            }
            half *= 2;
        }
    }
}

/// The integral of exp(-t)/t from x on (Abramowitz and Stegun, 5.1.53 and 5.1.56)
fn exponential_integral(x: f32) -> f32 {
    if x < 1.0 {
        let x = x.max(1e-6);
        -x.ln() - 0.577_215_7 + x * (0.999_991_9 + x * (-0.249_910_6 + x * (0.055_199_7 + x * (-0.009_760_0 + x * 0.001_078_6))))
    } else {
        let top = x * (x * (x * (x + 8.573_329) + 18.059_017) + 8.634_761) + 0.267_773_7;
        let bottom = x * (x * (x * (x + 9.573_322) + 25.632_956) + 21.099_653) + 3.958_497;
        (-x).exp() / x * top / bottom
    }
}

/// How many dB louder than the room a voice is expected to be, for deciding whether something is one
const EXPECTED: f32 = 15.0;

pub struct Isolation {
    size: usize,
    /// How many samples there are from one frame to the next one
    hop: usize,
    fourier: Fourier,
    look: Vec<f32>,
    build: Vec<f32>,
    input: Vec<f32>,
    output: Vec<f32>,
    at: usize,
    frame: Vec<[f32; 2]>,
    work: Vec<[f32; 2]>,
    power: Vec<f32>,
    /// What the room sounds like
    room: Vec<f32>,
    /// What was left of the frame before
    before: Vec<f32>,
    presence: Vec<f32>,
    stuck: Vec<f32>,
    gains: Vec<f32>,
    frames: u32,
    bin: f32,
    rate: f32,
    shape: Vec<f32>,
    talk: Talk,
    amount: f32,
    lowered: f32,
    /// There's never less noise than this in a room, only a gate somewhere before us which is closed
    quietest: f32,
}

/// Finds out whether somebody is talking
#[derive(Default)]
struct Talk {
    voiced: u32,
    clear: u32,
    steady: u32,
    hissing: u32,
    /// How loud the lower and the upper part have been a moment ago
    recent: [f32; 2],
    hold: u32,
    gain: f32,
    /// How much of the sound repeats itself
    harmonic: f32,
}

impl Isolation {
    pub fn new(rate: f32) -> Self {
        let size = ((rate * 0.019) as usize).next_power_of_two();
        let hop = size / 4;
        // It rises over three quarters, and falls over the last one
        let rise = size - hop;
        let look: Vec<f32> = (0..size).map(|i| {
            if i < rise { (PI * (i as f32 + 0.5) / (2 * rise) as f32).sin() } else { (PI * ((i - rise) as f32 + 0.5) / (2 * hop) as f32).cos() }
        }).collect();
        // Together they are a Hann window over the last half, and two of those next to each other add up to one
        let build = (0..size).map(|i| {
            let Some(i) = i.checked_sub(size - 2 * hop) else { return 0.0 };
            (PI * (i as f32 + 0.5) / (2 * hop) as f32).sin().powi(2) / look[size - 2 * hop + i] / size as f32
        }).collect();
        let bins = size / 2 + 1;
        let bin = rate / size as f32;
        // The part of a sound a window that long would still find similar to itself, for each distance
        let mut shape: Vec<f32> = (0..size / 2).map(|lag| (0..size - lag).map(|i| look[i] * look[i + lag]).sum()).collect();
        let whole = shape[0];
        // -78 dB, for a sound which is spread over all of the frequencies
        let quietest = from_db(-78.0).powi(2) * look.iter().map(|w| w * w).sum::<f32>();
        shape.iter_mut().for_each(|s| *s /= whole);
        Self {
            size, hop, fourier: Fourier::new(size), look, build, input: vec![0.0; size], output: vec![0.0; size], at: 0,
            frame: vec![[0.0; 2]; size], work: vec![[0.0; 2]; size], power: vec![0.0; bins], room: vec![0.0; bins], before: vec![0.0; bins],
            presence: vec![0.0; bins], stuck: vec![0.0; bins], gains: vec![1.0; bins], frames: 0, bin, rate, shape,
            talk: Talk { gain: 1.0, ..Default::default() }, amount: 0.5, lowered: 0.0, quietest,
        }
    }

    /// In samples
    pub fn latency(&self) -> usize {
        self.hop * 2
    }

    /// From 0 to 1. The upper half also closes while nobody is talking.
    pub fn set(&mut self, amount: f32) {
        self.amount = amount;
    }

    /// How many dB it takes away at the moment
    pub fn lowered(&self) -> f32 {
        self.lowered
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        self.input[self.size - self.hop + self.at] = x;
        let y = self.output[self.at];
        self.at += 1;
        if self.at == self.hop {
            self.at = 0;
            self.next();
        }
        y
    }

    fn next(&mut self) {
        for ((f, x), w) in self.frame.iter_mut().zip(&self.input).zip(&self.look) {
            *f = [x * w, 0.0];
        }
        self.fourier.run(&mut self.frame, false);
        let bins = self.power.len();
        for (p, f) in self.power.iter_mut().zip(&self.frame) {
            *p = f[0] * f[0] + f[1] * f[1] + 1e-9;
        }
        self.harmonic();
        self.follow_room();
        self.find_gains();
        let talking = self.is_talking();

        // Up to the middle it only gets stronger, and from there on it closes as well
        let closed = from_db(-36.0 * ((self.amount - 0.5) * 2.0).clamp(0.0, 1.0));
        let target = if talking { 1.0 } else { closed };
        self.talk.gain += (target - self.talk.gain) * if target > self.talk.gain { 0.7 } else { 0.09 };

        let (mut whole, mut left) = (1e-9, 1e-9);
        for i in 0..bins {
            let gain = self.gains[i] * self.talk.gain;
            whole += self.power[i];
            left += self.power[i] * gain * gain;
            self.frame[i] = self.frame[i].map(|v| v * gain);
            if i > 0 && i < bins - 1 {
                self.frame[self.size - i] = [self.frame[i][0], -self.frame[i][1]];
            }
        }
        self.lowered += (to_db((whole / left).sqrt()) - self.lowered) * 0.15;
        self.fourier.run(&mut self.frame, true);

        self.output.copy_within(self.hop.., 0);
        self.output[self.size - self.hop..].fill(0.0);
        // Everything which is put together starts at the last half
        let start = self.size - 2 * self.hop;
        for i in 0..2 * self.hop {
            self.output[i] += self.frame[start + i][0] * self.build[start + i];
        }
        self.input.copy_within(self.hop.., 0);
        self.frames = self.frames.saturating_add(1);
    }

    /// How much of the sound repeats itself like a voice does, from 0 to 1
    fn harmonic(&mut self) {
        // Only what's above the room counts, and only where a voice has most of its power
        for i in 0..self.size {
            let k = i.min(self.size - i);
            let f = k as f32 * self.bin;
            let above = (self.power[k] - 2.0 * self.room[k]).max(0.0);
            self.work[i] = [if (80.0..1800.0).contains(&f) { above } else { 0.0 }, 0.0];
        }
        self.fourier.run(&mut self.work, false);
        let whole = self.work[0][0];
        let (from, to) = ((self.rate / 420.0) as usize, (self.rate / 75.0) as usize);
        self.talk.harmonic = 0.0;
        if whole > 1e-6 {
            // It has to come back after having been away, otherwise it's only a slow wave
            let mut lowest = 1f32;
            for lag in from / 3..to.min(self.shape.len()) {
                let r = self.work[lag][0] / whole / self.shape[lag].max(0.15);
                lowest = lowest.min(r);
                if lag >= from && lowest < 0.3 { self.talk.harmonic = self.talk.harmonic.max(r.min(1.0)) }
            }
        }
    }

    fn follow_room(&mut self) {
        let expected = 10f32.powf(EXPECTED / 10.0);
        let steep = expected / (1.0 + expected);
        let first = self.frames < 12;
        let voice = self.talk.harmonic > 0.6;
        for i in 0..self.power.len() {
            let (p, room) = (self.power[i], self.room[i].max(1e-9));
            if first {
                // It's nothing but the room, or a voice which it finds its way down from
                self.room[i] += (p - self.room[i]) / (self.frames + 1) as f32;
                continue;
            }
            let mut presence = 1.0 / (1.0 + (1.0 + expected) * (-(p / room).min(200.0) * steep).exp());
            self.stuck[i] = 0.97 * self.stuck[i] + 0.03 * presence;
            // Nobody talks for that long at one frequency, so it got louder in here
            if self.stuck[i] > 0.985 && !voice { presence = presence.min(0.985) }
            let heard = presence * room + (1.0 - presence) * p;
            self.room[i] = 0.94 * room + 0.06 * heard;
            self.presence[i] = presence;
        }
    }

    fn find_gains(&mut self) {
        // A voice covers what's behind it, and suffers when too much of it is taken away. So it's from 6 to 18 dB while
        // somebody is talking, and up to 30 in between.
        let floor = from_db(-6.0 - self.amount * (12.0 + 12.0 * (1.0 - self.talk.gain)));
        let bins = self.power.len();
        for i in 0..bins {
            let room = self.room[i].max(1e-9);
            let loud = (self.power[i] / room).min(1e4);
            let likely = (0.95 * self.before[i] / room + 0.05 * (loud - 1.0).max(0.0)).max(0.003);
            let part = likely / (1.0 + likely);
            let gain = (part * (0.5 * exponential_integral(part * loud)).exp()).min(1.0);
            self.before[i] = gain * gain * self.power[i];
            // The ones next to it know something about it as well
            let (a, b) = (i.saturating_sub(2), (i + 3).min(bins));
            let presence = self.presence[a..b].iter().sum::<f32>() / (b - a) as f32;
            let sure = (presence * 4.0).min(1.0);
            self.gains[i] = (gain.max(1e-4).powf(sure) * floor.powf(1.0 - sure)).clamp(floor, 1.0);
        }
    }

    fn is_talking(&mut self) -> bool {
        let range = |a: f32, b: f32| (a / self.bin) as usize..(b / self.bin) as usize;
        let above = |range: std::ops::Range<usize>| {
            let (p, r) = range.fold((0.0, 0.0), |(p, r), i| (p + self.power[i], r + self.room[i].max(self.quietest)));
            10.0 * (p / r).log10()
        };
        let (low, high) = (above(range(100.0, 1500.0)), above(range(2500.0, 7500.0)));
        let t = &mut self.talk;
        let frames = |ms: f32| (ms * 0.001 * self.rate / self.hop as f32).round() as u32;
        t.recent = [low.max(t.recent[0] - 0.3), high.max(t.recent[1] - 0.3)];
        // A vowel repeats itself, and it keeps going. The sound of a key is gone by then, and so it is for an S or SH.
        t.voiced = if t.harmonic > 0.75 && low > 7.0 { t.voiced + 1 } else { t.voiced.saturating_sub(2) }.min(frames(64.0));
        // There's no need to wait for that long if it's a loud and clear one
        t.clear = if t.harmonic > 0.85 && low > 12.0 && low > high { t.clear + 1 } else { 0 };
        t.steady = if low > 4.0 && low > t.recent[0] - 5.0 { t.steady + 1 } else { 0 };
        t.hissing = if high > 8.0 && high > t.recent[1] - 5.0 { t.hissing + 1 } else { 0 };
        if t.voiced >= frames(32.0) || t.clear >= frames(16.0) || t.steady >= frames(53.0) {
            t.hold = frames(320.0);
        } else if t.hissing >= frames(48.0) {
            t.hold = t.hold.max(frames(128.0));
        } else {
            t.hold = t.hold.saturating_sub(1);
        }
        t.hold > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;

    /// The same noise every time
    fn noise() -> impl FnMut() -> f32 {
        let mut seed = 1u32;
        move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        }
    }

    fn loudness(sound: &[f32]) -> f32 {
        to_db((sound.iter().map(|x| x * x).sum::<f32>() / sound.len() as f32).sqrt())
    }

    /// Like a vowel, with a melody
    fn vowel(i: usize, phase: &mut f32) -> f32 {
        let t = i as f32 / RATE;
        *phase += (130.0 + 15.0 * (t * 9.0).sin()) / RATE;
        (1..20).map(|h| (*phase * h as f32 * 2.0 * PI).sin() / h as f32).sum::<f32>() * 0.12
    }

    #[test]
    fn a_transform_there_and_back_is_the_same() {
        let f = Fourier::new(256);
        let mut random = noise();
        let x: Vec<[f32; 2]> = (0..256).map(|_| [random(), random()]).collect();
        let mut y = x.clone();
        f.run(&mut y, false);
        // One of them, calculated the slow way
        let slow = x.iter().enumerate().fold([0.0; 2], |s, (i, v)| {
            let (sin, cos) = (-2.0 * PI * 5.0 * i as f32 / 256.0).sin_cos();
            [s[0] + v[0] * cos - v[1] * sin, s[1] + v[0] * sin + v[1] * cos]
        });
        assert!((slow[0] - y[5][0]).abs() < 1e-2 && (slow[1] - y[5][1]).abs() < 1e-2);
        f.run(&mut y, true);
        assert!(x.iter().zip(&y).all(|(a, b)| (a[0] - b[0] / 256.0).abs() < 1e-5));
    }

    #[test]
    fn the_windows_fit_together() {
        for rate in [44100.0, 48000.0, 96000.0] {
            let i = Isolation::new(rate);
            for k in 0..i.hop {
                let at = |k: usize| i.look[k] * i.build[k] * i.size as f32;
                let sum = at(i.size - 2 * i.hop + k) + at(i.size - i.hop + k);
                assert!((sum - 1.0).abs() < 1e-4, "{sum}");
            }
            assert!(i.latency() as f32 / rate < 0.013);
        }
    }

    #[test]
    fn a_fan_goes_away() {
        for (amount, expected) in [(0.5, 11.0), (1.0, 40.0)] {
            let (mut i, mut random) = (Isolation::new(RATE), noise());
            i.set(amount);
            let x: Vec<f32> = (0..144_000).map(|_| random() * 0.02).collect();
            let y: Vec<f32> = x.iter().map(|x| i.run(*x)).collect();
            let less = loudness(&x[96_000..]) - loudness(&y[96_000..]);
            assert!(less > expected, "{less} dB at {amount}");
        }
    }

    #[test]
    fn a_voice_stays_as_it_is() {
        for amount in [0.5, 1.0] {
            let (mut i, mut random, mut phase) = (Isolation::new(RATE), noise(), 0.0);
            i.set(amount);
            let delay = i.latency();
            let x: Vec<f32> = (0..192_000).map(|k| random() * 0.001 + if k > 48_000 { vowel(k, &mut phase) } else { 0.0 }).collect();
            let y: Vec<f32> = x.iter().map(|x| i.run(*x)).collect();
            let wrong: Vec<f32> = (60_000..190_000).map(|k| y[k] - x[k - delay]).collect();
            let far = loudness(&x[60_000..190_000]) - loudness(&wrong);
            assert!(far > 16.0, "{far} dB at {amount}");
        }
    }

    #[test]
    fn clicks_in_a_pause_go_away() {
        let (mut i, mut random) = (Isolation::new(RATE), noise());
        i.set(1.0);
        // 6 ms of noise, seven times a second
        let x: Vec<f32> = (0..144_000).map(|k| random() * if k % 6800 < 300 { 0.2 } else { 0.0005 }).collect();
        let y: Vec<f32> = x.iter().map(|x| i.run(*x)).collect();
        let less = loudness(&x[48_000..]) - loudness(&y[48_000..]);
        assert!(less > 25.0, "{less}");
    }
}
