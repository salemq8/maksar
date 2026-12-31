//! Brings sound from one audio thread to another one. Every device has a clock of its own, so two of them never agree on how
//! long a second is: what comes out is played a tiny bit faster or slower, to keep the same amount of sound on its way.

use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

const SIZE: usize = 1 << 15;
const TAPS: usize = 24;
const PHASES: usize = 128;

struct Shared {
    frames: Vec<[AtomicU32; 2]>,
    written: AtomicUsize,
    rate: AtomicU32,
    /// When the last packet came in, and how long it was
    stamp: AtomicU64,
    packet: AtomicUsize,
    /// How often a packet was too late, which can be heard
    breaks: AtomicU32,
    /// How long the sound takes from one side to the other, in microseconds
    delay: AtomicU64,
}

pub struct Input(Arc<Shared>);

pub struct Output {
    shared: Arc<Shared>,
    read: usize,
    /// The last couple of frames, the newest one is at the end
    recent: [[f32; 2]; TAPS],
    phase: f64,
    table: Vec<f32>,
    table_for: (u32, u32),
    playing: bool,
    /// How late a packet is allowed to be, in seconds
    margin: f32,
    /// How far the other side is ahead, summed up until there's enough for an average
    ahead: f64,
    counted: (u32, u32),
    speed: f64,
    /// The speed is changed bit by bit, or it would be heard on a long note
    wanted: f64,
    fade: f32,
}

pub fn pipe() -> (Input, Output) {
    let shared = Arc::new(Shared {
        frames: (0..SIZE).map(|_| [AtomicU32::new(0), AtomicU32::new(0)]).collect(),
        written: AtomicUsize::new(0), rate: AtomicU32::new(48000), stamp: AtomicU64::new(0), packet: AtomicUsize::new(0), breaks: AtomicU32::new(0),
        delay: AtomicU64::new(0),
    });
    let output = Output {
        shared: shared.clone(), read: 0, recent: [[0.0; 2]; TAPS], phase: 0.0, table: vec![], table_for: (0, 0), playing: false,
        margin: 0.002, ahead: 0.0, counted: (0, 0), speed: 1.0, wanted: 1.0, fade: 0.0,
    };
    (Input(shared), output)
}

impl Input {
    /// Whether there's still somebody at the other end
    pub fn connected(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }

    pub fn set_rate(&self, rate: u32) {
        self.0.rate.store(rate, Relaxed);
    }

    pub fn breaks(&self) -> u32 {
        self.0.breaks.load(Relaxed)
    }

    pub fn delay(&self) -> f32 {
        self.0.delay.load(Relaxed) as f32 / 1000.0
    }

    /// `now` is in seconds, from the same clock as for reading
    pub fn write(&self, frames: &[[f32; 2]], now: f64) {
        let at = self.0.written.load(Relaxed);
        for (i, frame) in frames.iter().enumerate() {
            let place = &self.0.frames[(at + i) % SIZE];
            place[0].store(frame[0].to_bits(), Relaxed);
            place[1].store(frame[1].to_bits(), Relaxed);
        }
        self.0.packet.store(frames.len(), Relaxed);
        self.0.stamp.store(now.to_bits(), Relaxed);
        self.0.written.store(at + frames.len(), Release);
    }
}

impl Output {
    /// Whether there's still somebody at the other end
    pub fn connected(&self) -> bool {
        Arc::strong_count(&self.shared) > 1
    }

    /// Fills in what the device needs, and silence if there's nothing
    pub fn read(&mut self, out: &mut [[f32; 2]], rate: u32, now: f64) {
        let from = self.shared.rate.load(Relaxed);
        if self.table_for != (from, rate) {
            self.build_table(from, rate);
        }
        let written = self.shared.written.load(Acquire);
        let mut there = written.wrapping_sub(self.read);
        let packet = self.shared.packet.load(Relaxed);
        let margin = (self.margin * from as f32) as usize;
        let needed = (out.len() as f64 * from as f64 / rate as f64).ceil() as usize + 1;
        // The next packet could arrive right after this, so all of that has to be there already
        let wanted = needed + packet + margin;

        if there > SIZE / 2 {
            // Nobody listened for a while
            self.playing = false;
            self.read = written;
            there = 0;
        }
        if !self.playing {
            if there < wanted {
                out.fill([0.0; 2]);
                return;
            }
            // Only the newest part, anything older would just be late
            self.read = written - wanted;
            there = wanted;
            (self.playing, self.fade, self.ahead, self.counted) = (true, 0.0, 0.0, (0, 0));
            self.recent = [[0.0; 2]; TAPS];
        }
        if there < needed {
            // A packet is late, so there has to be more in reserve from now on
            self.playing = false;
            self.shared.breaks.fetch_add(1, Relaxed);
            self.margin = (self.margin + 0.0015).min(0.020);
            out.fill([0.0; 2]);
            return;
        }

        // Packets arrive in steps, but the clock of the other side doesn't: this is how far it really is
        let since = (now - f64::from_bits(self.shared.stamp.load(Relaxed))).clamp(0.0, 0.1);
        self.ahead += there as f64 + since * from as f64 - wanted as f64;
        self.counted = (self.counted.0 + out.len() as u32, self.counted.1 + 1);
        if self.counted.0 >= rate / 4 {
            let spare = self.ahead / self.counted.1 as f64;
            if spare > from as f64 * 0.030 {
                // Far too much, which would take minutes to catch up with
                self.read += (spare as usize).min(there - needed);
                self.fade = 0.0;
            }
            // At the most half a percent faster or slower, nobody is able to hear that
            self.wanted = 1.0 + (spare / from as f64 * 0.5).clamp(-0.005, 0.005);
            (self.ahead, self.counted) = (0.0, (0, 0));
        }
        let delay = (there + TAPS / 2) as f32 / from as f32 * 1e6;
        self.shared.delay.store(delay as u64, Relaxed);

        self.speed += (self.wanted - self.speed) * (out.len() as f64 / rate as f64 / 0.8).min(1.0);
        let step = from as f64 / rate as f64 * self.speed;
        let rise = 1.0 / (rate as f32 * 0.005);
        for frame in out {
            self.phase += step;
            while self.phase >= 1.0 {
                self.phase -= 1.0;
                self.recent.copy_within(1.., 0);
                self.recent[TAPS - 1] = if self.read != written {
                    let place = &self.shared.frames[self.read % SIZE];
                    self.read += 1;
                    [f32::from_bits(place[0].load(Relaxed)), f32::from_bits(place[1].load(Relaxed))]
                } else {
                    [0.0; 2]
                };
            }
            let place = self.phase * PHASES as f64;
            let row = place as usize;
            let part = (place - row as f64) as f32;
            let (a, b) = (&self.table[row * TAPS..][..TAPS], &self.table[(row + 1) * TAPS..][..TAPS]);
            let mut sum = [0.0f32; 2];
            for i in 0..TAPS {
                let weight = a[i] + (b[i] - a[i]) * part;
                sum[0] += self.recent[i][0] * weight;
                sum[1] += self.recent[i][1] * weight;
            }
            self.fade = (self.fade + rise).min(1.0);
            *frame = sum.map(|s| s * self.fade);
        }
    }

    /// The weights of the frames around a point in between of two of them: a sinc with a Blackman window
    fn build_table(&mut self, from: u32, to: u32) {
        self.table_for = (from, to);
        let cut = (to as f32 / from as f32).min(1.0) * 0.96;
        self.table = Vec::with_capacity((PHASES + 1) * TAPS);
        for phase in 0..=PHASES {
            let point = phase as f32 / PHASES as f32 + TAPS as f32 / 2.0 - 1.0;
            let row: Vec<f32> = (0..TAPS).map(|i| {
                let x = i as f32 - point;
                let sinc = if x.abs() < 1e-6 { cut } else { (PI * x * cut).sin() / (PI * x) };
                let w = (x / (TAPS as f32 / 2.0)).clamp(-1.0, 1.0);
                sinc * (0.42 + 0.5 * (PI * w).cos() + 0.08 * (2.0 * PI * w).cos())
            }).collect();
            let sum: f32 = row.iter().sum();
            self.table.extend(row.iter().map(|v| v / sum));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two devices with their own clocks: `from` and `to` are the real rates, the others are what they claim
    fn play(from: f64, claimed: u32, to: f64, packets: (usize, usize), seconds: f64) -> (Vec<f32>, f32) {
        let (input, mut output) = pipe();
        input.set_rate(claimed);
        let (mut sent, mut heard, mut sound) = (0usize, 0usize, vec![]);
        while heard as f64 / to < seconds {
            if (sent + packets.0) as f64 / from <= (heard + packets.1) as f64 / to {
                let frames: Vec<[f32; 2]> = (sent..sent + packets.0).map(|i| [(i as f64 * 440.0 / claimed as f64 * std::f64::consts::TAU).sin() as f32 * 0.5; 2]).collect();
                input.write(&frames, (sent + packets.0) as f64 / from);
                sent += packets.0;
            } else {
                let mut out = vec![[0.0; 2]; packets.1];
                output.read(&mut out, 48000, (heard + packets.1) as f64 / to);
                sound.extend(out.iter().map(|f| f[0]));
                heard += packets.1;
            }
        }
        (sound, input.delay())
    }

    /// What's left of a 440 Hz sine once the closest one has been taken away, in dB
    fn noise(sound: &[f32]) -> f32 {
        let mut worst = f32::MIN;
        for part in sound.chunks_exact(1200) {
            // The speed changes a little, so the frequency has to be looked for
            let best = (-20..=20).map(|c| {
                let w = 440.0 * (1.0 + c as f64 * 0.0004) / 48000.0 * std::f64::consts::TAU;
                let (mut s, mut c, mut p) = (0.0, 0.0, 0.0);
                for (i, x) in part.iter().enumerate() { let a = w * i as f64; s += *x as f64 * a.sin(); c += *x as f64 * a.cos(); p += (*x as f64).powi(2) }
                1.0 - (s * s + c * c) * 2.0 / part.len() as f64 / p.max(1e-9)
            }).fold(1.0, f64::min);
            worst = worst.max(10.0 * best.max(1e-9).log10() as f32);
        }
        worst
    }

    #[test]
    fn two_clocks_which_do_not_agree() {
        for (from, claimed, to, packets) in [(48000.0, 48000, 48000.0, (480, 480)), (48012.0, 48000, 47995.0, (480, 480)), (47990.0, 48000, 48010.0, (128, 480)),
                                             (44103.0, 44100, 48000.0, (441, 480)), (96000.0, 96000, 48001.0, (960, 128))] {
            let (sound, delay) = play(from, claimed, to, packets, 30.0);
            let settled = &sound[sound.len() / 3..];
            assert!(settled.iter().fold(0f32, |a, b| a.max(b.abs())) < 0.51);
            let n = noise(settled);
            assert!(n < -38.0, "{from} -> {to}: {n} dB of noise, {delay} ms");
            println!("{from} -> {to}: {n} dB, {delay} ms");
            assert!(delay < 30.0, "{from} -> {to}: {delay} ms");
            assert!(settled.chunks(480).all(|c| c.iter().any(|x| x.abs() > 0.1)), "{from} -> {to}: there's a hole");
        }
    }

    #[test]
    fn it_comes_back_after_a_break() {
        let (input, mut output) = pipe();
        let mut out = vec![[0.0; 2]; 480];
        for i in 0..200 {
            if !(50..150).contains(&i) { input.write(&[[0.5; 2]; 480], i as f64 * 0.01) }
            output.read(&mut out, 48000, i as f64 * 0.01);
            if i == 149 { assert!(out.iter().all(|f| f[0].abs() < 1e-6)) }
        }
        assert!(out.iter().all(|f| (f[0] - 0.5).abs() < 1e-3), "{:?}", out[0]);
    }
}
