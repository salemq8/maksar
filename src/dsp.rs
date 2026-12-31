//! The building blocks of the sound. Nothing in here allocates memory or waits once it's made, as it runs on the audio
//! threads.

use std::f32::consts::PI;

pub fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn to_db(level: f32) -> f32 {
    20.0 * level.max(1e-6).log10()
}

/// How much of the distance to a target is left after a sample, for something that takes about this long
fn slowness(milliseconds: f32, rate: f32) -> f32 {
    (-1.0 / (milliseconds.max(0.01) * 0.001 * rate)).exp()
}

/// A value which moves to its target instead of jumping, a jump is heard as a click
#[derive(Clone, Copy)]
pub struct Smooth {
    pub now: f32,
    pub target: f32,
    keep: f32,
}

impl Smooth {
    pub fn new(value: f32, rate: f32) -> Self {
        Self { now: value, target: value, keep: slowness(12.0, rate) }
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        self.now = self.target + (self.now - self.target) * self.keep;
        self.now
    }
}

/// The filters from Robert Bristow-Johnson's cookbook
#[derive(Clone, Copy, Default)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn set(&mut self, b: [f32; 3], a: [f32; 3]) {
        self.b = b.map(|v| v / a[0]);
        self.a = [a[1] / a[0], a[2] / a[0]];
    }

    fn angle(frequency: f32, q: f32, rate: f32) -> (f32, f32) {
        let w = 2.0 * PI * frequency.min(rate * 0.45) / rate;
        (w.cos(), w.sin() / (2.0 * q))
    }

    pub fn low_pass(frequency: f32, q: f32, rate: f32) -> Self {
        let (c, alpha) = Self::angle(frequency, q, rate);
        let mut f = Self::default();
        f.set([(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0], [1.0 + alpha, -2.0 * c, 1.0 - alpha]);
        f
    }

    pub fn high_pass(frequency: f32, q: f32, rate: f32) -> Self {
        let (c, alpha) = Self::angle(frequency, q, rate);
        let mut f = Self::default();
        f.set([(1.0 + c) / 2.0, -1.0 - c, (1.0 + c) / 2.0], [1.0 + alpha, -2.0 * c, 1.0 - alpha]);
        f
    }

    /// Changes the gain around a frequency, and keeps what's going through the filter at the moment
    pub fn set_peak(&mut self, frequency: f32, q: f32, gain: f32, rate: f32) {
        let (c, alpha) = Self::angle(frequency, q, rate);
        let a = 10f32.powf(gain / 40.0);
        self.set([1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a], [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a]);
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        // Numbers which are nearly zero are slow to calculate with
        if self.z[0].abs() < 1e-15 {
            self.z[0] = 0.0;
        }
        y
    }
}

pub struct Equaliser {
    bands: [Biquad; 10],
    gains: [Smooth; 10],
    rate: f32,
    count: u32,
}

impl Equaliser {
    pub fn new(gains: &[f32; 10], rate: f32) -> Self {
        // It's only calculated again every 16 samples
        let mut e = Self { bands: [Biquad::default(); 10], gains: gains.map(|g| Smooth::new(g, rate / 16.0)), rate, count: 0 };
        for i in 0..10 {
            e.bands[i].set_peak(crate::settings::EQ_FREQUENCIES[i], 1.2, gains[i], rate);
        }
        e
    }

    pub fn set(&mut self, gains: &[f32; 10]) {
        self.gains.iter_mut().zip(gains).for_each(|(s, g)| s.target = *g);
    }

    #[inline]
    pub fn run(&mut self, mut x: f32) -> f32 {
        self.count = (self.count + 1) % 16;
        for (i, (band, gain)) in self.bands.iter_mut().zip(&mut self.gains).enumerate() {
            if self.count == 0 && (gain.now - gain.target).abs() > 0.001 {
                let g = gain.next();
                band.set_peak(crate::settings::EQ_FREQUENCIES[i], 1.2, g, self.rate);
            }
            if gain.now.abs() > 0.01 {
                x = band.run(x);
            }
        }
        x
    }
}

/// Closes when nobody is talking
pub struct Gate {
    level: f32,
    pub gain: f32,
    open: bool,
    hold: u32,
    rate: f32,
    fall: f32,
}

impl Gate {
    pub fn new(rate: f32) -> Self {
        Self { level: 0.0, gain: 1.0, open: true, hold: 0, rate, fall: slowness(12.0, rate) }
    }

    #[inline]
    pub fn run(&mut self, x: f32, s: &GateValues) -> f32 {
        self.level = x.abs().max(self.level * self.fall);
        if self.level > s.open {
            self.open = true;
            self.hold = (self.rate * 0.08) as u32;
        } else if self.level < s.close {
            // Words end quietly, so it waits for a moment
            if self.hold > 0 { self.hold -= 1 } else { self.open = false }
        }
        let (target, keep) = if self.open { (1.0, s.attack) } else { (s.floor, s.release) };
        self.gain = target + (self.gain - target) * keep;
        x * self.gain
    }
}

/// These take a while to calculate, so it's done once for every change
#[derive(Clone, Copy)]
pub struct GateValues {
    open: f32,
    close: f32,
    floor: f32,
    attack: f32,
    release: f32,
}

impl GateValues {
    pub fn new(s: &crate::settings::Gate, rate: f32) -> Self {
        if !s.enabled {
            return Self { open: -1.0, close: -1.0, floor: 1.0, attack: slowness(5.0, rate), release: 0.0 };
        }
        // It closes at a lower level than it opens at, or it would flutter in between
        Self {
            open: from_db(s.threshold), close: from_db(s.threshold - 5.0), floor: from_db(-s.range),
            attack: slowness(s.attack / 2.0, rate), release: slowness(s.release / 2.0, rate),
        }
    }
}

pub struct Compressor {
    /// How many dB it takes away at the moment
    pub reduction: f32,
    makeup: Smooth,
}

#[derive(Clone, Copy)]
pub struct CompressorValues {
    threshold: f32,
    slope: f32,
    attack: f32,
    release: f32,
    makeup: f32,
}

impl CompressorValues {
    pub fn new(s: &crate::settings::Compressor, rate: f32) -> Self {
        let slope = if s.enabled { 1.0 - 1.0 / s.ratio } else { 0.0 };
        Self {
            threshold: s.threshold, slope, attack: slowness(s.attack, rate), release: slowness(s.release, rate),
            makeup: if s.enabled { from_db(s.makeup) } else { 1.0 },
        }
    }
}

impl Compressor {
    pub fn new(rate: f32) -> Self {
        Self { reduction: 0.0, makeup: Smooth::new(1.0, rate) }
    }

    #[inline]
    pub fn run(&mut self, x: f32, s: &CompressorValues) -> f32 {
        const KNEE: f32 = 6.0;
        let over = to_db(x.abs()) - s.threshold;
        let over = if over <= -KNEE / 2.0 { 0.0 } else if over >= KNEE / 2.0 { over } else { (over + KNEE / 2.0).powi(2) / (2.0 * KNEE) };
        let target = over * s.slope;
        let keep = if target > self.reduction { s.attack } else { s.release };
        self.reduction = target + (self.reduction - target) * keep;
        self.makeup.target = s.makeup;
        x * from_db(-self.reduction) * self.makeup.next()
    }
}

/// Lowers the voice while there's a sharp S. There isn't anything else to hear at that moment.
pub struct DeEsser {
    split: Biquad,
    high: f32,
    all: f32,
    gain: f32,
    fall: f32,
    glide: f32,
}

impl DeEsser {
    pub fn new(rate: f32) -> Self {
        Self { split: Biquad::high_pass(5200.0, 0.7, rate), high: 0.0, all: 0.0, gain: 1.0, fall: slowness(8.0, rate), glide: slowness(1.5, rate) }
    }

    #[inline]
    pub fn run(&mut self, x: f32, amount: f32) -> f32 {
        let high = self.split.run(x);
        self.high = high.abs().max(self.high * self.fall);
        self.all = x.abs().max(self.all * self.fall);
        // A vowel has nearly nothing up there, no matter how loud it is
        let share = self.high / self.all.max(1e-4);
        let target = 1.0 - amount * ((share - 0.35) / 0.4).clamp(0.0, 1.0) * 0.7;
        self.gain = target + (self.gain - target) * self.glide;
        x * self.gain
    }
}

struct Delay {
    line: Vec<f32>,
    at: usize,
}

impl Delay {
    fn new(length: usize) -> Self {
        Self { line: vec![0.0; length.max(1)], at: 0 }
    }

    #[inline]
    fn swap(&mut self, x: f32) -> f32 {
        let y = std::mem::replace(&mut self.line[self.at], x);
        self.at = (self.at + 1) % self.line.len();
        y
    }

    #[inline]
    fn last(&self) -> f32 {
        self.line[self.at]
    }

    /// Spreads a sound over time without changing its colour
    #[inline]
    fn all_pass(&mut self, x: f32, amount: f32) -> f32 {
        let stored = self.last();
        let input = x - amount * stored;
        self.swap(input);
        stored + amount * input
    }
}

/// Eight delays which feed each other: a room
pub struct Reverb {
    wait: Delay,
    spread: [Delay; 4],
    lines: [Delay; 8],
    dark: [f32; 8],
    feedback: [f32; 8],
    decay: f32,
    rate: f32,
    low_cut: Biquad,
}

impl Reverb {
    pub fn new(rate: f32) -> Self {
        let k = rate / 48000.0;
        let line = |n: usize| Delay::new((n as f32 * k) as usize);
        // None of these are a multiple of another one, so the echoes never land on top of each other
        let lengths = [1433, 1601, 1867, 2053, 2251, 2399, 2617, 2797];
        Self {
            wait: line(720), spread: [142, 107, 379, 277].map(line), lines: lengths.map(line), dark: [0.0; 8], feedback: [0.0; 8],
            decay: 0.0, rate, low_cut: Biquad::high_pass(180.0, 0.7, rate),
        }
    }

    pub fn set_decay(&mut self, seconds: f32) {
        if seconds != self.decay {
            self.decay = seconds;
            for (feedback, line) in self.feedback.iter_mut().zip(&self.lines) {
                // It's 60 dB quieter once the time is over
                *feedback = 10f32.powf(-3.0 * line.line.len() as f32 / (seconds * self.rate));
            }
        }
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> [f32; 2] {
        let mut x = self.wait.swap(self.low_cut.run(x));
        for (delay, amount) in self.spread.iter_mut().zip([0.72, 0.72, 0.6, 0.6]) {
            x = delay.all_pass(x, amount);
        }
        let mut v = [0.0f32; 8];
        for i in 0..8 {
            // The walls take the top end away
            self.dark[i] += (self.lines[i].last() - self.dark[i]) * 0.55;
            v[i] = self.dark[i] * self.feedback[i];
        }
        let out = [v[0] - v[2] + v[4] - v[6], v[1] - v[3] + v[5] - v[7]];
        // Every line gets a part of all of the others: a Hadamard matrix, which keeps the energy the same
        for step in [1, 2, 4] {
            for i in 0..8 {
                if i & step == 0 {
                    (v[i], v[i | step]) = (v[i] + v[i | step], v[i] - v[i | step]);
                }
            }
        }
        for i in 0..8 {
            self.lines[i].swap(x * 0.5 + v[i] * 0.353_553_4 + 1e-18);
        }
        out.map(|y| y * 0.7)
    }
}

pub struct Echo {
    line: Vec<f32>,
    at: usize,
    time: Smooth,
    dark: f32,
}

impl Echo {
    pub fn new(rate: f32) -> Self {
        let mut time = Smooth::new(0.3 * rate, rate);
        time.keep = slowness(120.0, rate);
        Self { line: vec![0.0; (rate * 1.1) as usize], at: 0, time, dark: 0.0 }
    }

    pub fn set_time(&mut self, samples: f32) {
        self.time.target = samples.min(self.line.len() as f32 - 4.0);
    }

    #[inline]
    pub fn run(&mut self, x: f32, feedback: f32) -> f32 {
        let back = self.time.next();
        let whole = back as usize;
        let part = back - whole as f32;
        let n = self.line.len();
        let (a, b) = (self.line[(self.at + n - whole) % n], self.line[(self.at + n - whole - 1) % n]);
        let y = a + (b - a) * part;
        // Each one of them is a bit darker than the one before
        self.dark += (y - self.dark) * 0.45;
        self.line[self.at] = x + self.dark * feedback;
        self.at = (self.at + 1) % n;
        self.dark
    }
}

pub struct Megaphone {
    low: [Biquad; 2],
    high: [Biquad; 2],
    mix: Smooth,
}

impl Megaphone {
    pub fn new(rate: f32) -> Self {
        Self { low: [Biquad::high_pass(520.0, 0.8, rate); 2], high: [Biquad::low_pass(3100.0, 1.1, rate); 2], mix: Smooth::new(0.0, rate) }
    }

    #[inline]
    pub fn run(&mut self, x: f32, on: bool) -> f32 {
        self.mix.target = on as u8 as f32;
        let mix = self.mix.next();
        if mix < 0.001 {
            return x;
        }
        let y = self.low.iter_mut().fold(x, |v, f| f.run(v));
        let y = (y * 7.0).tanh() * 0.42;
        let y = self.high.iter_mut().fold(y, |v, f| f.run(v));
        x + (y - x) * mix
    }
}

/// Nothing gets louder than this, and it knows about it a moment before it happens
pub struct Limiter {
    ahead: Vec<[f32; 2]>,
    at: usize,
    gain: f32,
    hold: u32,
    fast: f32,
    slow: f32,
}

impl Limiter {
    pub const CEILING: f32 = 0.89;

    pub fn new(rate: f32) -> Self {
        let length = (rate * 0.0015) as usize;
        Self { ahead: vec![[0.0; 2]; length], at: 0, gain: 1.0, hold: 0, fast: slowness(0.3, rate), slow: slowness(80.0, rate) }
    }

    #[inline]
    pub fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let peak = x[0].abs().max(x[1].abs());
        let target = if peak > Self::CEILING { Self::CEILING / peak } else { 1.0 };
        if target < self.gain {
            self.gain = target + (self.gain - target) * self.fast;
            self.hold = self.ahead.len() as u32 * 2;
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            self.gain = target + (self.gain - target) * self.slow;
        }
        let y = std::mem::replace(&mut self.ahead[self.at], x);
        self.at = (self.at + 1) % self.ahead.len();
        y.map(|v| (v * self.gain).clamp(-0.98, 0.98))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;

    const RATE: f32 = 48000.0;

    fn sine(frequency: f32, level: f32) -> impl Iterator<Item = f32> {
        (0..48000).map(move |i| level * (2.0 * PI * frequency * i as f32 / RATE).sin())
    }

    /// The level of the second half, once everything has settled
    fn level(sound: impl Iterator<Item = f32>) -> f32 {
        let all: Vec<f32> = sound.skip(24000).collect();
        to_db((all.iter().map(|x| x * x).sum::<f32>() / all.len() as f32).sqrt() * 2f32.sqrt())
    }

    #[test]
    fn the_equaliser_does_what_it_says() {
        for (band, frequency) in settings::EQ_FREQUENCIES.into_iter().enumerate() {
            let mut gains = [0.0; 10];
            gains[band] = 6.0;
            let mut e = Equaliser::new(&gains, RATE);
            let got = level(sine(frequency, 0.1).map(|x| e.run(x))) + 20.0;
            assert!((got - 6.0).abs() < 0.3, "{frequency} Hz: {got} dB");
        }
    }

    #[test]
    fn the_equaliser_glides_to_a_new_value() {
        let mut e = Equaliser::new(&[0.0; 10], RATE);
        let mut gains = [0.0; 10];
        gains[5] = -9.0;
        e.set(&gains);
        let got = level(sine(1000.0, 0.1).map(|x| e.run(x))) + 20.0;
        assert!((got + 9.0).abs() < 0.3, "{got}");
    }

    #[test]
    fn the_gate_opens_and_closes() {
        let s = GateValues::new(&settings::Gate { threshold: -40.0, range: 40.0, ..Default::default() }, RATE);
        for (input, output) in [(-20.0, -20.0), (-55.0, -95.0)] {
            let mut g = Gate::new(RATE);
            let got = level(sine(200.0, from_db(input)).map(|x| g.run(x, &s)));
            assert!((got - output).abs() < 1.0, "{input} -> {got}");
        }
    }

    #[test]
    fn a_gate_that_is_off_does_nothing() {
        let s = GateValues::new(&settings::Gate { enabled: false, ..Default::default() }, RATE);
        let mut g = Gate::new(RATE);
        assert!((level(sine(200.0, from_db(-70.0)).map(|x| g.run(x, &s))) + 70.0).abs() < 0.1);
    }

    #[test]
    fn the_compressor_follows_its_ratio() {
        let s = CompressorValues::new(&settings::Compressor { enabled: true, threshold: -30.0, ratio: 4.0, attack: 1.0, release: 300.0, makeup: 0.0 }, RATE);
        let mut c = Compressor::new(RATE);
        // 20 dB above the threshold are 5 dB after it
        let got = level(sine(500.0, from_db(-10.0)).map(|x| c.run(x, &s)));
        assert!((got + 25.0).abs() < 1.5, "{got}");
        let mut c = Compressor::new(RATE);
        assert!((level(sine(500.0, from_db(-40.0)).map(|x| c.run(x, &s))) + 40.0).abs() < 0.2);
    }

    #[test]
    fn the_de_esser_only_touches_the_top() {
        let mut d = DeEsser::new(RATE);
        assert!((level(sine(300.0, 0.3).map(|x| d.run(x, 1.0))) - to_db(0.3)).abs() < 0.3);
        let mut d = DeEsser::new(RATE);
        assert!(level(sine(8000.0, 0.3).map(|x| d.run(x, 1.0))) - to_db(0.3) < -8.0);
    }

    #[test]
    fn nothing_gets_past_the_limiter() {
        let mut l = Limiter::new(RATE);
        let loudest = sine(150.0, 4.0).map(|x| l.run([x, -x])).flatten().fold(0f32, |a, b| a.max(b.abs()));
        assert!(loudest <= 0.98, "{loudest}");
        let mut l = Limiter::new(RATE);
        assert!((level(sine(150.0, 0.5).map(|x| l.run([x, x])[0])) - to_db(0.5)).abs() < 0.05);
    }

    #[test]
    fn a_room_fades_away_in_time() {
        let mut r = Reverb::new(RATE);
        r.set_decay(1.0);
        let sound: Vec<f32> = (0..96000).map(|i| r.run(if i == 0 { 1.0 } else { 0.0 })[0]).collect();
        let power = |a: usize, b: usize| 10.0 * (sound[a..b].iter().map(|x| x * x).sum::<f32>() / (b - a) as f32).log10();
        let fall = power(9600, 14400) - power(33600, 38400); // Half a second
        assert!((22.0..45.0).contains(&fall), "{fall} dB in half a second");
        assert!(sound.iter().all(|x| x.abs() < 1.0));
    }

    #[test]
    fn an_echo_comes_back_when_it_should() {
        let mut e = Echo::new(RATE);
        e.set_time(9600.0);
        (0..48000).for_each(|_| { e.run(0.0, 0.5); });
        let sound: Vec<f32> = (0..24000).map(|i| e.run(if i < 48 { 0.5 } else { 0.0 }, 0.5)).collect();
        let first = sound.iter().position(|x| x.abs() > 0.1).unwrap();
        assert!((9590..9620).contains(&first), "{first}");
        assert!(sound[19200..19300].iter().any(|x| x.abs() > 0.05));
    }
}
