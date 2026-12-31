//! Changes how high a voice is, and how large the person sounds, one without the other.
//!
//! The vocal cords make a pulse, and the throat gives that pulse its sound. So the voice is cut into one piece for every
//! pulse: moving the pieces closer together or further apart changes the pitch, and playing every piece slower or faster
//! changes the size of the throat. This is known as PSOLA. It doesn't smear consonants like a phase vocoder, and it's
//! done after 20 ms.

const HISTORY: usize = 1 << 14;
const LOWEST: f32 = 75.0;
const HIGHEST: f32 = 500.0;

/// What happens to the melody of the voice
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tune {
    /// It's still the same one
    Free,
    /// It always stays at this pitch, in Hz
    Fixed(f32),
    /// It jumps from one note to the next, with nothing in between
    Notes,
}

pub struct Voice {
    rate: f32,
    input: Vec<f32>,
    /// Without the top end, so there's one clear peak for each pulse
    smooth: Vec<f32>,
    smoother: [f32; 2],
    output: Vec<f32>,
    /// How many samples came in so far
    now: usize,
    latency: usize,

    /// The distance between two pulses, and whether there are any
    period: f32,
    voiced: bool,
    recent: [f32; 3],
    /// Where the last pulse was which has been found
    mark: usize,
    before: usize,
    /// The one which is sung with Tune::Notes, counted from the A at 440 Hz
    note: f32,
    /// Where the next piece goes
    next: f64,

    low: Vec<f32>,
    low_sum: f32,
    low_count: usize,
    low_at: usize,
    scores: Vec<f32>,
}

/// The voice is only analysed at a fourth of the rate, which is plenty for finding its pitch
const FOURTH: usize = 4;
const LOW_LENGTH: usize = 1024;

impl Voice {
    pub fn new(rate: f32) -> Self {
        let latency = (rate * 0.020) as usize;
        Self {
            rate, input: vec![0.0; HISTORY], smooth: vec![0.0; HISTORY], smoother: [0.0; 2], output: vec![0.0; HISTORY],
            now: HISTORY, latency, period: rate / 200.0, voiced: false, recent: [0.0; 3], mark: HISTORY, before: HISTORY,
            note: 0.0, next: HISTORY as f64, low: vec![0.0; LOW_LENGTH], low_sum: 0.0, low_count: 0, low_at: 0,
            scores: vec![0.0; (rate / FOURTH as f32 / LOWEST) as usize + 2],
        }
    }

    pub fn latency(&self) -> usize {
        self.latency
    }

    /// Both of them are factors: 0.5 is an octave down
    #[inline]
    pub fn run(&mut self, x: f32, pitch: f32, size: f32, tune: Tune) -> f32 {
        self.input[self.now % HISTORY] = x;
        let k = 1.0 - (-2.0 * std::f32::consts::PI * 900.0 / self.rate).exp();
        self.smoother[0] += (x - self.smoother[0]) * k;
        self.smoother[1] += (self.smoother[0] - self.smoother[1]) * k;
        self.smooth[self.now % HISTORY] = self.smoother[1];
        self.now += 1;

        self.low_sum += self.smoother[1];
        self.low_count += 1;
        if self.low_count == FOURTH {
            self.low[self.low_at % LOW_LENGTH] = self.low_sum / FOURTH as f32;
            (self.low_sum, self.low_count) = (0.0, 0);
            self.low_at += 1;
            if self.low_at % 64 == 0 && self.low_at >= LOW_LENGTH {
                self.find_pitch();
            }
        }
        self.find_marks();

        // Every piece which reaches as far as the sample that's next has to be there
        let out = self.now - self.latency;
        while self.next < out as f64 + self.reach(size) as f64 {
            self.add_piece(pitch, size, tune);
        }
        std::mem::take(&mut self.output[out % HISTORY])
    }

    fn period_now(&self) -> f32 {
        if self.voiced { self.period } else { self.rate * 0.005 }
    }

    /// Half of the length of a piece
    fn reach(&self, size: f32) -> f32 {
        let size = if self.voiced { size } else { 1.0 };
        (self.period_now() / size).min(self.latency as f32 - 2.0)
    }

    fn add_piece(&mut self, pitch: f32, size: f32, tune: Tune) {
        let period = self.period_now();
        let reach = self.reach(size);
        let sung = self.rate / period;
        let (pitch, size) = match tune {
            _ if !self.voiced => (1.0, 1.0),
            Tune::Free => (pitch, size),
            Tune::Fixed(wanted) => (wanted / sung, size),
            Tune::Notes => {
                let exact = (sung * pitch / 440.0).log2() * 12.0;
                // It has to be clearly another one, or a voice right between two notes would tremble
                if (exact - self.note).abs() > 0.7 { self.note = exact.round() }
                (440.0 * 2f32.powf(self.note / 12.0) / sung, size)
            }
        };
        let step = period / pitch;

        // The last pulse which is there as a whole
        let limit = self.now as f64 - (reach * size) as f64 - 3.0;
        let center = if self.voiced {
            let mut center = self.mark as f64;
            while center > limit || center > self.next {
                center -= period as f64;
            }
            // The one before it has been found as well, so there's no need to guess
            if (center - self.before as f64).abs() < period as f64 * 0.3 { self.before as f64 } else { center }
        } else {
            // It's further back by the same time for every piece, which gives back exactly what came in
            self.next - (self.next + (reach * size) as f64 + 3.0 - self.now as f64).max(0.0)
        };

        // Fewer pulses are quieter, and pieces with different content only add up by their power
        let gain = if self.voiced { (1.0 / pitch).sqrt().clamp(0.6, 1.5) } else { 1.0 };
        let first = (self.next - reach as f64).ceil() as i64;
        let last = (self.next + reach as f64).floor() as i64;
        for i in first..=last {
            let offset = i as f64 - self.next;
            let window = 0.5 + 0.5 * (std::f32::consts::PI * offset as f32 / reach).cos();
            let from = center + offset * size as f64;
            self.output[i as usize % HISTORY] += self.at(from) * window * gain;
        }
        self.next += step as f64;
    }

    /// The input in between of two samples
    #[inline]
    fn at(&self, position: f64) -> f32 {
        let whole = position.floor();
        let t = (position - whole) as f32;
        let i = whole as usize;
        let [a, b, c, d] = [i - 1, i, i + 1, i + 2].map(|i| self.input[i % HISTORY]);
        b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
    }

    /// Looks for the peak of the next pulse, close to where it has to be
    fn find_marks(&mut self) {
        let period = self.period_now();
        if !self.voiced {
            self.mark = self.now - 1;
            self.before = self.mark;
            return;
        }
        let expected = self.mark as f32 + period;
        let around = period * 0.25;
        if (self.now as f32) < expected + around + 1.0 {
            return;
        }
        let (from, to) = ((expected - around) as usize, (expected + around) as usize);
        let mut best = (f32::MIN, expected as usize);
        for i in from..=to {
            // The further away it is the higher it has to be
            let far = (i as f32 - expected) / around;
            let value = self.smooth[i % HISTORY] - far * far * 0.25 * self.smooth[i % HISTORY].abs();
            if value > best.0 {
                best = (value, i);
            }
        }
        self.before = self.mark;
        self.mark = best.1;
    }

    /// The McLeod pitch method: how much the sound looks like itself a bit earlier
    fn find_pitch(&mut self) {
        let rate = self.rate / FOURTH as f32;
        let (shortest, longest) = ((rate / HIGHEST) as usize, (rate / LOWEST) as usize);
        let window = longest + longest / 2;
        let end = self.low_at - 1;
        let at = |i: usize| self.low[(end - i) % LOW_LENGTH];

        let mut energy = 0.0;
        for i in 0..window {
            energy += at(i) * at(i);
        }
        if energy / (window as f32) < 1e-8 {
            self.voiced = false;
            self.recent = [0.0; 3];
            return;
        }
        let mut highest = 0f32;
        for lag in shortest - 1..=longest + 1 {
            let (mut same, mut power) = (0.0, 0.0);
            for i in 0..window {
                let (a, b) = (at(i), at(i + lag));
                same += a * b;
                power += a * a + b * b;
            }
            let score = 2.0 * same / power.max(1e-12);
            self.scores[lag] = score;
            if (shortest..=longest).contains(&lag) {
                highest = highest.max(score);
            }
        }

        // Twice the distance looks the same as well, so it's the first one that's nearly as good as the best one
        let limit = highest * 0.88;
        let found = (shortest..=longest).find(|&lag| {
            let s = &self.scores;
            s[lag] >= limit && s[lag] >= s[lag - 1] && s[lag] >= s[lag + 1]
        });
        // It takes less to keep going than to start
        let needed = if self.voiced { 0.5 } else { 0.68 };
        let Some(lag) = found.filter(|_| highest > needed) else {
            self.voiced = false;
            self.recent = [0.0; 3];
            return;
        };
        let (a, b, c) = (self.scores[lag - 1], self.scores[lag], self.scores[lag + 1]);
        let bend = a - 2.0 * b + c;
        let lag = lag as f32 + if bend.abs() > 1e-9 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };

        // A single wrong one is ignored
        self.recent.rotate_left(1);
        self.recent[2] = lag * FOURTH as f32;
        let mut sorted = self.recent;
        sorted.sort_by(f32::total_cmp);
        let period = if sorted[0] == 0.0 { self.recent[2] } else { sorted[1] };
        if self.voiced {
            self.period = period;
        } else {
            self.period = period;
            self.voiced = true;
            // Start from the highest peak of the last pulse
            let from = self.now - 1 - period as usize;
            self.mark = (from..self.now).max_by(|&a, &b| self.smooth[a % HISTORY].total_cmp(&self.smooth[b % HISTORY])).unwrap();
            self.before = self.mark;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::Biquad;
    use std::f32::consts::PI;

    const RATE: f32 = 48000.0;

    /// Something like an "ah": a pulse, and a throat with three resonances
    pub fn vowel(pitch: f32, seconds: f32) -> Vec<f32> {
        let mut phase = 0.0;
        let mut bank = [(700.0, 80.0, 1.0), (1220.0, 90.0, 0.5), (2600.0, 120.0, 0.25)].map(|(f, width, gain)| {
            let r = (-PI * width / RATE).exp();
            (2.0 * r * (2.0 * PI * f / RATE).cos(), -r * r, gain, 0.0f32, 0.0f32)
        });
        (0..(seconds * RATE) as usize).map(|i| {
            phase += pitch * (1.0 + 0.01 * (2.0 * PI * 5.0 * i as f32 / RATE).sin()) / RATE;
            let x = if phase >= 1.0 { phase -= 1.0; 1.0 } else { 0.0 };
            bank.iter_mut().map(|(a, b, gain, y1, y2)| { let y = x + *a * *y1 + *b * *y2; *y2 = *y1; *y1 = y; y * *gain }).sum::<f32>() * 0.05
        }).collect()
    }

    pub fn pitch_of(sound: &[f32]) -> f32 {
        let window = 4800;
        let mid = &sound[sound.len() / 2..];
        let score = |lag: usize| -> f32 {
            let (mut s, mut p) = (0.0, 0.0);
            for i in 0..window { s += mid[i] * mid[i + lag]; p += mid[i].powi(2) + mid[i + lag].powi(2) }
            2.0 * s / p
        };
        let scores: Vec<f32> = (0..1000).map(|l| if l < 90 { 0.0 } else { score(l) }).collect();
        let best = scores.iter().cloned().fold(0.0, f32::max);
        let lag = (91..999).find(|&l| scores[l] > best * 0.9 && scores[l] >= scores[l - 1] && scores[l] >= scores[l + 1]).unwrap();
        RATE / lag as f32
    }

    /// The strongest frequency between two others, of the shape of the spectrum and not of a single harmonic
    fn resonance(sound: &[f32], from: f32, to: f32) -> f32 {
        let mut best = (0.0, 0.0);
        let mut f = from;
        while f < to {
            let mut a = Biquad::high_pass(f * 0.93, 3.0, RATE);
            let mut b = Biquad::low_pass(f * 1.07, 3.0, RATE);
            let level: f32 = sound[sound.len() / 2..].iter().map(|x| b.run(a.run(*x)).powi(2)).sum();
            if level > best.0 { best = (level, f) }
            f *= 1.02;
        }
        best.1
    }

    fn change(sound: &[f32], pitch: f32, size: f32) -> Vec<f32> {
        let mut v = Voice::new(RATE);
        sound.iter().map(|x| v.run(*x, 2f32.powf(pitch / 12.0), 2f32.powf(size / 12.0), Tune::Free)).collect()
    }

    fn power(sound: &[f32]) -> f32 {
        10.0 * (sound[sound.len() / 2..].iter().map(|x| x * x).sum::<f32>() / (sound.len() / 2) as f32).log10()
    }

    #[test]
    fn the_pitch_is_what_was_asked_for() {
        for voice in [95.0, 120.0, 210.0] {
            let sound = vowel(voice, 1.5);
            for semitones in [-7.0, -3.0, 0.0, 4.0, 7.0] {
                let changed = change(&sound, semitones, 0.0);
                let (got, wanted) = (pitch_of(&changed), voice * 2f32.powf(semitones / 12.0));
                let cents = 1200.0 * (got / wanted).log2();
                assert!(cents.abs() < 35.0, "{voice} Hz by {semitones}: {got} instead of {wanted}");
                let louder = power(&changed) - power(&sound);
                assert!(louder.abs() < 3.0, "{voice} Hz by {semitones} is {louder} dB louder");
            }
        }
    }

    #[test]
    fn the_size_changes_the_throat_and_not_the_pitch() {
        let sound = vowel(120.0, 1.5);
        let before = resonance(&sound, 500.0, 1000.0);
        for semitones in [-4.0, -2.0, 3.0] {
            let changed = change(&sound, 0.0, semitones);
            let factor = 2f32.powf(semitones / 12.0);
            let after = resonance(&changed, 500.0 * factor, 1000.0 * factor);
            assert!((after / before / factor - 1.0).abs() < 0.08, "{before} -> {after}, expected {}", before * factor);
            assert!((pitch_of(&changed) / 120.0 - 1.0).abs() < 0.02);
        }
    }

    #[test]
    fn the_pitch_leaves_the_throat_alone() {
        let sound = vowel(120.0, 1.5);
        let (before, after) = (resonance(&sound, 500.0, 1000.0), resonance(&change(&sound, -4.0, 0.0), 500.0, 1000.0));
        assert!((after / before - 1.0).abs() < 0.08, "{before} -> {after}");
    }

    #[test]
    fn every_note_is_in_tune() {
        // All of them are between two notes
        for voice in [113.4, 151.0, 227.0] {
            let mut v = Voice::new(RATE);
            let changed: Vec<f32> = vowel(voice, 1.5).iter().map(|x| v.run(*x, 1.0, 1.0, Tune::Notes)).collect();
            let notes = (pitch_of(&changed) / 440.0).log2() * 12.0;
            assert!((notes - notes.round()).abs() < 0.15, "{voice} Hz is {notes}");
        }
    }

    #[test]
    fn noise_stays_as_it_is() {
        let mut seed = 1u32;
        let noise: Vec<f32> = (0..48000).map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 8) as f32 / (1 << 24) as f32 - 0.5 }).collect();
        let changed = change(&noise, -5.0, -3.0);
        assert!((power(&changed) - power(&noise)).abs() < 1.5, "{} {}", power(&noise), power(&changed));
    }

    #[test]
    fn it_never_breaks() {
        let mut v = Voice::new(44100.0);
        let mut seed = 7u32;
        for i in 0..400_000usize {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let random = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
            // Silence, noise, and voices which jump between all kinds of pitches
            let x = match (i / 9000) % 4 { 0 => 0.0, 1 => random, _ => (i as f32 * (0.005 + 0.0007 * ((i / 9000) % 97) as f32)).sin() };
            let y = v.run(x, if i % 20000 < 10000 { 0.5 } else { 2.0 }, if i % 30000 < 15000 { 0.5 } else { 2.0 }, [Tune::Free, Tune::Fixed(110.0), Tune::Notes][(i / 15000) % 3]);
            assert!(y.is_finite() && y.abs() < 8.0, "{y} at {i}");
        }
    }
}
