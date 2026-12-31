//! What happens to the voice on its way from the microphone to everybody who hears it.

use crate::dsp::*;
use crate::noise::Isolation;
use crate::settings::Settings;
use crate::voice::{Tune, Voice};

/// Everything that happens to a voice, for one rate
pub struct Chain {
    pub rate: f32,
    gain: Smooth,
    low_cut: [Biquad; 2],
    low_cut_on: bool,
    isolation: Isolation,
    isolation_on: bool,
    isolation_mix: Smooth,
    isolation_warm: u32,
    gate: Gate,
    gate_values: GateValues,
    de_esser: DeEsser,
    de_esser_amount: f32,
    equaliser: Equaliser,
    compressor: Compressor,
    compressor_values: CompressorValues,
    voice: Voice,
    voice_on: bool,
    voice_mix: Smooth,
    /// It has to hear something before it's able to say something
    voice_warm: u32,
    pitch: f32,
    size: f32,
    tune: Tune,
    megaphone: Megaphone,
    megaphone_on: bool,
    reverb: Reverb,
    reverb_level: Smooth,
    echo: Echo,
    echo_level: Smooth,
    echo_feedback: f32,
    pub peak: f32,
    pub gate_peak: f32,
}

impl Chain {
    pub fn new(settings: &Settings, rate: u32) -> Self {
        let rate = rate as f32;
        let mut chain = Self {
            rate, gain: Smooth::new(from_db(settings.mic.gain), rate), low_cut: [Biquad::high_pass(80.0, 0.7, rate); 2], low_cut_on: true,
            isolation: Isolation::new(rate), isolation_on: false, isolation_mix: Smooth::new(0.0, rate), isolation_warm: 0,
            gate: Gate::new(rate), gate_values: GateValues::new(&settings.gate, rate), de_esser: DeEsser::new(rate), de_esser_amount: 0.0,
            equaliser: Equaliser::new(&settings.equaliser, rate), compressor: Compressor::new(rate),
            compressor_values: CompressorValues::new(&settings.compressor, rate), voice: Voice::new(rate), voice_on: false,
            voice_mix: Smooth::new(0.0, rate), voice_warm: 0, pitch: 1.0, size: 1.0, tune: Tune::Free, megaphone: Megaphone::new(rate),
            megaphone_on: false, reverb: Reverb::new(rate), reverb_level: Smooth::new(0.0, rate), echo: Echo::new(rate),
            echo_level: Smooth::new(0.0, rate), echo_feedback: 0.0, peak: 0.0, gate_peak: 0.0,
        };
        chain.set(settings);
        chain
    }

    pub fn set(&mut self, s: &Settings) {
        self.gain.target = from_db(s.mic.gain);
        self.low_cut_on = s.mic.low_cut;
        self.isolation_on = s.isolation.enabled;
        self.isolation.set(s.isolation.amount);
        self.de_esser_amount = s.mic.de_esser;
        self.gate_values = GateValues::new(&s.gate, self.rate);
        self.equaliser.set(&s.equaliser);
        self.compressor_values = CompressorValues::new(&s.compressor, self.rate);
        let v = &s.voice;
        self.voice_on = v.changes_pitch();
        self.pitch = 2f32.powf(v.pitch / 12.0);
        self.size = 2f32.powf(v.gender / 12.0);
        self.tune = if v.robot { Tune::Fixed(115.0) } else if v.hard_tune { Tune::Notes } else { Tune::Free };
        self.megaphone_on = v.enabled && v.megaphone;
        // It's squared, as the quiet half is the interesting one
        self.reverb_level.target = if v.enabled { v.reverb * v.reverb * 1.2 } else { 0.0 };
        self.reverb.set_decay(v.decay);
        self.echo_level.target = if v.enabled { v.echo * v.echo } else { 0.0 };
        self.echo.set_time(v.echo_time * 0.001 * self.rate);
        self.echo_feedback = v.echo_feedback;
    }

    /// In dB: what the isolation, the gate and the compressor take away
    pub fn reductions(&self) -> [f32; 3] {
        [if self.isolation_on { self.isolation.lowered() } else { 0.0 }, -to_db(self.gate.gain), self.compressor.reduction]
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> [f32; 2] {
        let mut x = x * self.gain.next();
        self.peak = self.peak.max(x.abs());
        if self.low_cut_on {
            x = self.low_cut.iter_mut().fold(x, |v, f| f.run(v));
        }
        if self.isolation_on || self.isolation_mix.now > 0.001 {
            let clean = self.isolation.run(x);
            self.isolation_warm += 1;
            self.isolation_mix.target = (self.isolation_on && self.isolation_warm > self.isolation.latency() as u32 * 2) as u8 as f32;
            x += (clean - x) * self.isolation_mix.next();
        } else {
            self.isolation_warm = 0;
        }
        self.gate_peak = self.gate_peak.max(x.abs());
        x = self.gate.run(x, &self.gate_values);
        if self.de_esser_amount > 0.0 {
            x = self.de_esser.run(x, self.de_esser_amount);
        }
        x = self.equaliser.run(x);
        x = self.compressor.run(x, &self.compressor_values);

        if self.voice_on || self.voice_mix.now > 0.001 {
            let changed = self.voice.run(x, self.pitch, self.size, self.tune);
            self.voice_warm += 1;
            let ready = self.voice_on && self.voice_warm > self.voice.latency() as u32 * 2;
            self.voice_mix.target = ready as u8 as f32;
            let mix = self.voice_mix.next();
            x += (changed - x) * mix;
        } else {
            self.voice_warm = 0;
        }
        x = self.megaphone.run(x, self.megaphone_on);

        let mut out = [x; 2];
        let (reverb, echo) = (self.reverb_level.next(), self.echo_level.next());
        if echo > 1e-5 {
            let y = self.echo.run(x, self.echo_feedback) * echo;
            out = out.map(|v| v + y);
        }
        if reverb > 1e-5 {
            let y = self.reverb.run(x);
            out = [out[0] + y[0] * reverb, out[1] + y[1] * reverb];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neutral() -> Settings {
        let mut s = Settings::default();
        (s.gate.enabled, s.compressor.enabled, s.mic.low_cut) = (false, false, false);
        s
    }

    fn sine(i: usize) -> f32 {
        (i as f32 * 220.0 / 48000.0 * std::f32::consts::TAU).sin() * 0.2
    }

    #[test]
    fn a_voice_without_effects_is_the_same_voice() {
        let mut chain = Chain::new(&neutral(), 48000);
        for i in 0..48000 {
            let y = chain.run(sine(i));
            assert!((y[0] - sine(i)).abs() < 1e-5 && y[0] == y[1]);
        }
    }

    #[test]
    fn effects_are_switched_without_a_click() {
        let (off, mut on) = (neutral(), neutral());
        on.voice = crate::settings::Voice { enabled: true, pitch: -3.0, gender: -2.0, reverb: 0.4, echo: 0.4, ..Default::default() };
        let mut chain = Chain::new(&off, 48000);
        let (mut last, mut jump) = (0.0, 0f32);
        for i in 0..240_000 {
            if i % 24_000 == 0 { chain.set(if i / 24_000 % 2 == 0 { &off } else { &on }) }
            let y = chain.run(sine(i))[0];
            jump = jump.max((y - last).abs());
            last = y;
        }
        // The steepest part of the sine itself is 0.006
        assert!(jump < 0.03, "{jump}");
    }
}
