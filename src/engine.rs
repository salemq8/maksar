//! Connects everything. There are sources (the microphone with its effects, the other programs, a console, the line in and
//! the pads) and outputs (the headphones, and what the stream and the chat hear), and a table that says which output gets
//! which source.
//!
//! The other programs play on the headphones by themselves. For every other output they are listened to.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use crate::chain::Chain;
use crate::dsp::*;
use crate::listen::{self, listen};
use crate::pipe::{Input, Output, pipe};
use crate::samples::Sound;
use crate::settings::*;
use crate::wasapi::{Kind, State, Stream, hurry, open, start_com};

/// A program which isn't on the headphones is turned down to this instead of being muted: nobody hears that, but it's still
/// there for the other outputs, which turn it up again. It's -80 dB, and nothing gets lost as it's all floating point.
pub const HIDDEN: f32 = 1e-4;

/// The clock every audio thread uses, in seconds
pub fn now() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// The loudest value since it has been looked at
#[derive(Default)]
pub struct Meter(AtomicU32);

impl Meter {
    fn add(&self, level: f32) {
        if level > f32::from_bits(self.0.load(Relaxed)) {
            self.0.store(level.to_bits(), Relaxed);
        }
    }

    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Relaxed))
    }
}

#[derive(Default)]
pub struct Meters {
    pub microphone: Meter,
    pub console: Meter,
    pub line_in: Meter,
    pub outputs: [Meter; OUTPUTS.len()],
    /// How many dB the gate and the compressor take away
    pub gate: Meter,
    pub isolation: Meter,
    /// How loud it is at the gate, it opens once this is above its threshold
    pub gate_level: Meter,
    pub compressor: Meter,
    pub pads: [Meter; PADS],
}

#[derive(Default)]
struct PadState {
    sound: Mutex<Option<Arc<Sound>>>,
    /// Counts up with every start and stop, so all of the outputs notice it by themselves
    starts: AtomicU32,
    stops: AtomicU32,
}

pub struct Shared {
    settings: Mutex<Arc<Settings>>,
    version: AtomicU64,
    /// The button is down
    pub cough: AtomicBool,
    /// There's a beep instead of the voice, for as long as this one is held down
    pub bleep: AtomicBool,
    pub meters: Meters,
    pads: [PadState; PADS],
    /// Whether an output is in use, and what has been connected to it since it has looked the last time
    open: [AtomicBool; OUTPUTS.len()],
    new: [Mutex<Vec<Wire>>; OUTPUTS.len()],
}

/// The end of a source at an output
struct Wire {
    /// Which column of the table it is, a program can be moved to another one
    source: Arc<AtomicUsize>,
    sound: Output,
    level: Option<Smooth>,
}

/// The other end of these: a source, and all of the outputs it goes to
struct Tap {
    source: Arc<AtomicUsize>,
    rate: AtomicU32,
    to: RwLock<Vec<(usize, Input)>>,
}

impl Tap {
    fn new(source: usize) -> Arc<Self> {
        Arc::new(Self { source: Arc::new(AtomicUsize::new(source)), rate: AtomicU32::new(listen::RATE), to: RwLock::default() })
    }

    fn set_rate(&self, rate: u32) {
        self.rate.store(rate, Relaxed);
        self.to.read().unwrap().iter().for_each(|(_, input)| input.set_rate(rate));
    }

    fn write(&self, frames: &[[f32; 2]]) {
        // It's only taken while an output comes or goes
        if let Ok(to) = self.to.try_read() {
            let time = now();
            to.iter().for_each(|(_, input)| input.write(frames, time));
        }
    }

    /// Connects it to these outputs, and to no other one
    fn connect(&self, shared: &Shared, outputs: impl Fn(usize) -> bool) {
        let fine = |(output, input): &(usize, Input)| outputs(*output) && input.connected();
        let missing = |to: &[(usize, Input)], output: usize| outputs(output) && !to.iter().any(|(o, _)| *o == output);
        let to = self.to.read().unwrap();
        if to.iter().all(fine) && !(0..OUTPUTS.len()).any(|o| missing(&to, o)) { return }
        drop(to);
        let mut to = self.to.write().unwrap();
        to.retain(fine);
        for output in 0..OUTPUTS.len() {
            if missing(&to, output) {
                let (input, sound) = pipe();
                input.set_rate(self.rate.load(Relaxed));
                shared.new[output].lock().unwrap().push(Wire { source: self.source.clone(), sound, level: None });
                to.push((output, input));
            }
        }
    }
}

pub struct Engine {
    /// It has been started, so it follows when other devices are chosen
    running: AtomicBool,
    pub shared: Arc<Shared>,
    streams: Mutex<Streams>,
    ears: Mutex<HashMap<u32, Ear>>,
}

#[derive(Default)]
struct Streams {
    inputs: [Option<Stream>; 3],
    outputs: [Option<Stream>; OUTPUTS.len()],
    /// The microphone, the console and the line in
    taps: Vec<Arc<Tap>>,
}

/// Another program, for the sessions to tell what's there
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub process: u32,
    pub source: usize,
    /// It has been turned down to HIDDEN
    pub hidden: bool,
}

/// Listens to one of them
struct Ear {
    tap: Arc<Tap>,
    hidden: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    /// Since when it doesn't work
    failed: Arc<Mutex<Option<Instant>>>,
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

/// Turns a program up again which has been turned down
struct Lift {
    gain: f32,
}

impl Lift {
    fn run(&mut self, frames: &mut [[f32; 2]], hidden: bool) {
        let peak = frames.iter().fold(0f32, |p, f| p.max(f[0].abs()).max(f[1].abs()));
        // It can't be that loud if it has been turned down. Somebody else has turned it up again, and this would be a bang.
        let target = if hidden && peak < HIDDEN * 4.0 { 1.0 / HIDDEN } else { 1.0 };
        if target < self.gain { self.gain = target }
        let step = (target - self.gain) / frames.len().max(1) as f32;
        for frame in frames.iter_mut() {
            self.gain += step;
            *frame = frame.map(|x| x * self.gain);
        }
        self.gain = target;
    }
}

impl Ear {
    fn new(program: &Program) -> Self {
        let (tap, hidden, stop, failed) = (Tap::new(program.source), Arc::new(AtomicBool::new(program.hidden)), Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let (to, down, stopping, problem, process) = (tap.clone(), hidden.clone(), stop.clone(), failed.clone(), program.process);
        spawn(move || {
            start_com();
            hurry();
            let mut lift = Lift { gain: 1.0 };
            let result = listen(process, &stopping, |frames| {
                lift.run(frames, down.load(Relaxed));
                to.write(frames);
            });
            if let Err(e) = result { crate::log::note(format!("Can't listen to {process}: {e}")) }
            *problem.lock().unwrap() = Some(Instant::now());
        });
        Self { tap, hidden, stop, failed }
    }
}

/// Keeps a copy of the settings for a thread, and never waits for them
struct Copy {
    settings: Arc<Settings>,
    version: u64,
}

impl Copy {
    fn new(shared: &Shared) -> Self {
        Self { settings: shared.settings.lock().unwrap().clone(), version: shared.version.load(Acquire) }
    }

    fn refresh(&mut self, shared: &Shared) -> bool {
        let version = shared.version.load(Acquire);
        if version == self.version { return false }
        let Ok(settings) = shared.settings.try_lock() else { return false };
        (self.settings, self.version) = (settings.clone(), version);
        true
    }
}

/// One of the outputs: everything that's connected to it, with a volume for each, and the pads
struct Mixer {
    shared: Arc<Shared>,
    copy: Copy,
    output: usize,
    wires: Vec<Wire>,
    part: Vec<[f32; 2]>,
    limiter: Option<Limiter>,
    /// The sound of each pad, and where it's at
    playing: [Option<(Arc<Sound>, f64)>; PADS],
    seen: [(u32, u32); PADS],
    fading: [f32; PADS],
    pads: Option<Smooth>,
    beep: Option<Smooth>,
    beep_at: f32,
}

impl Mixer {
    fn new(shared: &Arc<Shared>, output: usize) -> Self {
        let seen = std::array::from_fn(|i| (shared.pads[i].starts.load(Relaxed), shared.pads[i].stops.load(Relaxed)));
        Self {
            copy: Copy::new(shared), shared: shared.clone(), output, wires: Vec::with_capacity(64), part: vec![[0.0; 2]; 4096], limiter: None,
            playing: Default::default(), seen, fading: [1.0; PADS], pads: None, beep: None, beep_at: 0.0,
        }
    }

    fn run(&mut self, out: &mut [[f32; 2]], rate: u32) {
        self.copy.refresh(&self.shared);
        let s = self.copy.settings.clone();
        let route = *s.routing.of(self.output);
        let bleep = self.shared.bleep.load(Relaxed);
        let quiet = s.mic.muted || bleep || self.shared.cough.load(Relaxed);
        let of = |l: &Loudness| if l.muted { 0.0 } else { l.volume };
        // These are faders, so the lower half has to go further down than half as loud
        let volume = |source: usize| match source {
            _ if !route.has(source) => 0.0,
            MIC if quiet => 0.0,
            MIC if self.output == HEADPHONES => s.mic.monitor,
            MIC => s.mic.volume,
            CONSOLE => of(&s.inputs.console),
            LINE_IN => of(&s.inputs.line_in),
            SAMPLES if s.samples_muted => 0.0,
            SAMPLES => s.samples,
            // The faders of the programs have moved their volume in Windows already
            _ => 1.0,
        }.powi(2);
        let limiter = self.limiter.get_or_insert_with(|| Limiter::new(rate as f32));

        if let Ok(mut new) = self.shared.new[self.output].try_lock() {
            self.wires.append(&mut new);
        }
        self.wires.retain(|w| w.sound.connected());
        out.fill([0.0; 2]);
        if self.part.len() < out.len() { self.part.resize(out.len(), [0.0; 2]) }
        let part = &mut self.part[..out.len()];
        for wire in &mut self.wires {
            let level = wire.level.get_or_insert_with(|| Smooth::new(0.0, rate as f32));
            level.target = volume(wire.source.load(Relaxed));
            wire.sound.read(part, rate, now());
            for (frame, more) in out.iter_mut().zip(part.iter()) {
                let level = level.next();
                *frame = [frame[0] + more[0] * level, frame[1] + more[1] * level];
            }
        }

        let all = self.pads.get_or_insert_with(|| Smooth::new(volume(SAMPLES), rate as f32));
        all.target = volume(SAMPLES);
        let pads_level = all.now;
        (0..out.len()).for_each(|_| _ = all.next());
        let pads_step = (all.now - pads_level) / out.len().max(1) as f32;
        for i in 0..PADS {
            let pad = &self.shared.pads[i];
            let (starts, stops) = (pad.starts.load(Acquire), pad.stops.load(Acquire));
            if starts != self.seen[i].0 && let Ok(sound) = pad.sound.try_lock() {
                self.playing[i] = sound.clone().map(|s| (s, 0.0));
                (self.seen[i], self.fading[i]) = ((starts, stops), 1.0);
            } else if stops != self.seen[i].1 {
                self.fading[i] = 0.995;
                self.seen[i].1 = stops;
            }
            let Some((sound, at)) = &mut self.playing[i] else { continue };
            let volume = s.pads[i].volume.powi(2);
            let step = sound.rate as f64 / rate as f64;
            let mut fade = self.fading[i];
            let mut peak = 0f32;
            for (n, frame) in out.iter_mut().enumerate() {
                let v = sound.at(*at);
                *at += step;
                if self.fading[i] < 1.0 { fade *= 0.997 }
                let level = volume * fade * (pads_level + pads_step * n as f32);
                for c in 0..2 {
                    frame[c] += v[c] * level;
                }
                peak = peak.max(v[0].abs().max(v[1].abs()) * fade);
            }
            self.fading[i] = fade;
            // A pad that's playing is always shown, even if it's at a silent part
            self.shared.meters.pads[i].add(peak.max(0.001));
            if *at >= sound.frames.len() as f64 || fade < 0.001 {
                self.playing[i] = None;
            }
        }

        // It covers the voice wherever that would be, and you hear it as well
        let covers = bleep && (route.has(MIC) || self.output == HEADPHONES);
        let beep = self.beep.get_or_insert_with(|| Smooth::new(0.0, rate as f32));
        beep.target = if covers { s.bleep * s.bleep * 0.4 } else { 0.0 };
        if covers || beep.now > 1e-4 {
            for frame in out.iter_mut() {
                self.beep_at = (self.beep_at + 1000.0 / rate as f32).fract();
                let v = (self.beep_at * std::f32::consts::TAU).sin() * beep.next();
                *frame = frame.map(|x| x + v);
            }
        }

        let mut peak = 0f32;
        for frame in out.iter_mut() {
            *frame = limiter.run(*frame);
            peak = peak.max(frame[0].abs().max(frame[1].abs()));
        }
        self.shared.meters.outputs[self.output].add(peak);
    }
}

impl Engine {
    pub fn new(settings: Settings) -> Self {
        let shared = Arc::new(Shared {
            settings: Mutex::new(Arc::new(settings)), version: AtomicU64::new(1), cough: AtomicBool::new(false), bleep: AtomicBool::new(false),
            meters: Meters::default(), pads: Default::default(), open: Default::default(), new: Default::default(),
        });
        Self { shared, running: AtomicBool::new(false), streams: Mutex::default(), ears: Mutex::default() }
    }

    pub fn settings(&self) -> Arc<Settings> {
        self.shared.settings.lock().unwrap().clone()
    }

    pub fn change(&self, settings: Settings) {
        let old = std::mem::replace(&mut *self.shared.settings.lock().unwrap(), Arc::new(settings.clone()));
        self.shared.version.fetch_add(1, Release);
        if old.devices != settings.devices && self.running.load(Relaxed) {
            self.start();
        }
    }

    /// Opens the devices, or opens them again
    pub fn start(&self) {
        self.running.store(true, Relaxed);
        let mut streams = self.streams.lock().unwrap();
        let mut ears = self.ears.lock().unwrap();
        ears.clear();
        *streams = Streams::default();
        let d = self.settings().devices.clone();
        let outputs = [Some(d.headphones), d.stream.map(Some), d.cable.map(Some), None, d.line_out.map(Some)];
        streams.taps = [MIC, CONSOLE, LINE_IN].map(Tap::new).to_vec();
        for (i, device) in outputs.into_iter().enumerate() {
            // A pad might be recorded at the moment
            if i != SAMPLER {
                self.shared.open[i].store(device.is_some(), Relaxed);
                self.shared.new[i].lock().unwrap().clear();
            }
            streams.outputs[i] = device.map(|device| {
                let mut mixer = Mixer::new(&self.shared, i);
                open(Kind::Speaker, device, move |out: &mut [[f32; 2]], rate| mixer.run(out, rate))
            });
        }
        streams.taps.iter().for_each(|tap| tap.connect(&self.shared, |o| self.shared.open[o].load(Relaxed)));

        let (shared, tap) = (self.shared.clone(), streams.taps[0].clone());
        let mut copy = Copy::new(&shared);
        let mut chain: Option<Chain> = None;
        streams.inputs[0] = Some(open(Kind::Microphone, d.microphone, move |frames: &mut [[f32; 2]], rate| {
            let changed = copy.refresh(&shared);
            if chain.as_ref().is_none_or(|c| c.rate != rate as f32) {
                chain = Some(Chain::new(&copy.settings, rate));
                tap.set_rate(rate);
            }
            let chain = chain.as_mut().unwrap();
            if changed {
                chain.set(&copy.settings);
            }
            for frame in frames.iter_mut() {
                // Most microphones are the same on both sides, and some are only on the first one
                let x = if frame[1] == 0.0 { frame[0] } else { (frame[0] + frame[1]) / 2.0 };
                *frame = chain.run(x);
            }
            tap.write(frames);
            let [isolation, gate, compressor] = chain.reductions();
            shared.meters.microphone.add(std::mem::take(&mut chain.peak));
            shared.meters.gate_level.add(std::mem::take(&mut chain.gate_peak));
            shared.meters.isolation.add(isolation);
            shared.meters.gate.add(gate);
            shared.meters.compressor.add(compressor);
        }));
        for (i, device) in [(1, d.console), (2, d.line_in)] {
            let (shared, tap, mut known) = (self.shared.clone(), streams.taps[i].clone(), 0);
            streams.inputs[i] = device.map(|device| open(Kind::Microphone, Some(device), move |frames: &mut [[f32; 2]], rate| {
                if known != rate {
                    known = rate;
                    tap.set_rate(rate);
                }
                tap.write(frames);
                let peak = frames.iter().fold(0f32, |p, f| p.max(f[0].abs()).max(f[1].abs()));
                if i == 1 { &shared.meters.console } else { &shared.meters.line_in }.add(peak);
            }));
        }
    }

    pub fn stop(&self) {
        self.ears.lock().unwrap().clear();
        *self.streams.lock().unwrap() = Streams::default();
    }

    /// Listens to those of these programs which are needed for an output other than the headphones
    pub fn programs(&self, programs: &[Program]) {
        // Without sound it doesn't listen either
        if !self.running.load(Relaxed) { return }
        let settings = self.settings();
        let mut ears = self.ears.lock().unwrap();
        let open = |output: usize| output != HEADPHONES && self.shared.open[output].load(Relaxed);
        let needed = |source: usize| (0..OUTPUTS.len()).any(|o| open(o) && settings.routing.of(o).has(source));
        ears.retain(|process, ear| {
            programs.iter().any(|p| p.process == *process && needed(p.source)) && ear.failed.lock().unwrap().is_none_or(|t| t.elapsed().as_secs() < 5)
        });
        for program in programs.iter().filter(|p| needed(p.source)) {
            let ear = ears.entry(program.process).or_insert_with(|| Ear::new(program));
            ear.tap.source.store(program.source, Relaxed);
            ear.hidden.store(program.hidden, Relaxed);
            ear.tap.connect(&self.shared, open);
        }
    }

    /// Records what the sampler gets, until it's told to stop
    pub fn record(&self, stop: &AtomicBool, longest: f32) -> Sound {
        let mut mixer = Mixer::new(&self.shared, SAMPLER);
        self.shared.new[SAMPLER].lock().unwrap().clear();
        self.shared.open[SAMPLER].store(true, Relaxed);
        let connect = || self.streams.lock().unwrap().taps.iter().for_each(|tap| tap.connect(&self.shared, |o| self.shared.open[o].load(Relaxed)));
        connect();
        let (mut frames, mut part, start) = (vec![], vec![[0.0; 2]; 480], now());
        while !stop.load(Relaxed) && (frames.len() as f32) < longest * 48000.0 {
            mixer.run(&mut part, 48000);
            frames.extend_from_slice(&part);
            sleep(Duration::from_secs_f64((frames.len() as f64 / 48000.0 - (now() - start)).max(0.0)));
        }
        self.shared.open[SAMPLER].store(false, Relaxed);
        connect();
        // It takes a moment until everything is connected, and to get to the button
        let loud = |f: &[f32; 2]| f[0].abs().max(f[1].abs()) > 0.0005;
        let (from, to) = (frames.iter().position(loud).unwrap_or(0), frames.iter().rposition(loud).map_or(0, |i| i + 1));
        Sound { rate: 48000, frames: frames[from..to.max(from)].to_vec() }
    }

    /// What the devices are doing: the inputs (microphone, console and line in), and the outputs
    pub fn states(&self) -> ([State; 3], [State; OUTPUTS.len()]) {
        let streams = self.streams.lock().unwrap();
        let state = |s: &Option<Stream>| s.as_ref().map(|s| s.state.lock().unwrap().clone()).unwrap_or_default();
        (streams.inputs.each_ref().map(state), streams.outputs.each_ref().map(state))
    }

    /// From the voice to an output
    fn voice_to<T>(&self, output: usize, what: impl Fn(&Input) -> T) -> Option<T> {
        self.streams.lock().unwrap().taps.first()?.to.read().unwrap().iter().find(|(o, _)| *o == output).map(|(_, input)| what(input))
    }

    /// How often there was a hole in the voice, at the headphones and at the chat, and in what the other programs play
    pub fn breaks(&self) -> [u32; 3] {
        let voice = |o| self.voice_to(o, |i| i.breaks()).unwrap_or(0);
        let programs = self.ears.lock().unwrap().values().map(|e| e.tap.to.read().unwrap().iter().map(|(_, i)| i.breaks()).sum::<u32>()).sum();
        [voice(HEADPHONES), voice(CHAT_MIC), programs]
    }

    /// How long a word takes until it's heard, in milliseconds: at the headphones, and at the chat
    pub fn delays(&self) -> [f32; 2] {
        let (inputs, outputs) = self.states();
        let settings = self.settings();
        let changed = if settings.voice.changes_pitch() { 20.0 } else { 0.0 } + if settings.isolation.enabled { 10.7 } else { 0.0 };
        // The device plays what it got the last time first
        [HEADPHONES, CHAT_MIC].map(|o| {
            let pipe = self.voice_to(o, |i| i.delay()).unwrap_or(0.0);
            if outputs[o].running && inputs[0].running { inputs[0].period + pipe + 1.5 + outputs[o].period * 2.0 + changed } else { 0.0 }
        })
    }

    pub fn load_pad(&self, pad: usize, sound: Option<Sound>) {
        *self.shared.pads[pad].sound.lock().unwrap() = sound.map(Arc::new);
    }

    pub fn play_pad(&self, pad: usize) {
        self.shared.pads[pad].starts.fetch_add(1, Release);
    }

    pub fn stop_pad(&self, pad: usize) {
        self.shared.pads[pad].stops.fetch_add(1, Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an output gets from a source that's always at 0.5
    struct Test {
        engine: Engine,
        tap: Arc<Tap>,
        mixer: Mixer,
        out: Vec<[f32; 2]>,
    }

    impl Test {
        fn new(source: usize, output: usize) -> Self {
            let engine = Engine::new(Settings::default());
            let (tap, mixer) = (Tap::new(source), Mixer::new(&engine.shared, output));
            tap.connect(&engine.shared, |o| o == output);
            Self { engine, tap, mixer, out: vec![[0.0; 2]; 480] }
        }

        fn change(&self, change: impl Fn(&mut Settings)) {
            let mut s = (*self.engine.settings()).clone();
            change(&mut s);
            self.engine.change(s);
        }

        /// The lowest and the highest value, after half a second
        fn hear(&mut self) -> (f32, f32) {
            for _ in 0..50 {
                self.tap.write(&[[0.5; 2]; 480]);
                self.mixer.run(&mut self.out, 48000);
            }
            self.out.iter().fold((f32::MAX, f32::MIN), |(a, b), f| (a.min(f[0]), b.max(f[0])))
        }
    }

    #[test]
    fn every_cell_of_the_table_does_something() {
        for output in 0..OUTPUTS.len() {
            for source in 0..SAMPLES {
                if (output, source) == (CHAT_MIC, 1) { continue }
                let mut t = Test::new(source, output);
                for on in [true, false, true] {
                    let path = format!("/routing/{}/{}", OUTPUTS[output], SOURCES[source]);
                    let changes = serde_json::json!({path: on});
                    t.change(|s| *s = s.patched(changes.as_object().unwrap()).unwrap());
                    let expected = if !on { 0.0 } else if (source, output) == (MIC, HEADPHONES) { 0.5 * 0.7 * 0.7 } else { 0.5 };
                    let (low, high) = t.hear();
                    assert!((low - expected).abs() < 2e-3 && (high - expected).abs() < 2e-3, "{} to {}: {low} {high}", SOURCES[source], OUTPUTS[output]);
                }
            }
        }
    }

    #[test]
    fn a_muted_microphone_is_silent_everywhere() {
        for output in 0..OUTPUTS.len() {
            let mut t = Test::new(MIC, output);
            t.change(|s| (s.mic.muted, s.routing.headphones.mic, s.routing.line_out.mic) = (true, true, true));
            assert_eq!(t.hear(), (0.0, 0.0));
            // And it's there again once it isn't muted
            t.change(|s| s.mic.muted = false);
            assert!(t.hear().0 > 0.2);
            t.engine.shared.cough.store(true, Relaxed);
            assert!(t.hear().1 < 1e-3);
        }
    }

    #[test]
    fn a_bleep_covers_the_voice() {
        let mut t = Test::new(MIC, CHAT_MIC);
        t.change(|s| s.bleep = 1.0);
        assert!(t.hear().0 > 0.2);
        // Only the beep, which is as far above zero as it's below
        t.engine.shared.bleep.store(true, Relaxed);
        let (low, high) = t.hear();
        assert!((low + high).abs() < 0.02 && high > 0.35, "{low} {high}");
        // And it isn't where the voice isn't
        t.change(|s| s.routing.chat_mic.mic = false);
        assert!(t.hear().1 < 1e-3);
        t.change(|s| s.routing.chat_mic.mic = true);
        t.engine.shared.bleep.store(false, Relaxed);
        assert!(t.hear().0 > 0.2);
    }

    #[test]
    fn a_pad_plays_once_wherever_it_should() {
        let engine = Engine::new(Settings::default());
        engine.load_pad(1, Some(Sound { rate: 48000, frames: vec![[0.5; 2]; 4800] }));
        let mut mixers = [HEADPHONES, CHAT_MIC, SAMPLER].map(|output| Mixer::new(&engine.shared, output));
        engine.play_pad(1);
        for (mixer, plays) in mixers.iter_mut().zip([true, true, false]) {
            let mut out = vec![[0.0; 2]; 24000];
            out.chunks_mut(480).for_each(|c| mixer.run(c, 48000));
            let heard = out.iter().filter(|f| f[0] > 0.1).count();
            assert!(if plays { (4700..4900).contains(&heard) } else { heard == 0 }, "{heard}");
        }
    }

    #[test]
    fn a_source_which_is_gone_is_forgotten() {
        let mut t = Test::new(CONSOLE, STREAM_MIX);
        assert!(t.hear().0 > 0.4 && t.mixer.wires.len() == 1);
        t.tap.connect(&t.engine.shared, |_| false);
        assert!(t.hear().1 == 0.0 && t.mixer.wires.is_empty());
    }

    #[test]
    fn a_hidden_program_is_never_a_bang() {
        let mut lift = Lift { gain: 1.0 };
        let mut run = |level: f32, hidden: bool| {
            let mut frames = [[level; 2]; 480];
            lift.run(&mut frames, hidden);
            frames.iter().fold(0f32, |p, f| p.max(f[0]))
        };
        assert_eq!(run(0.5, false), 0.5);
        // It has been told too early, or somebody has turned the program up again
        assert_eq!(run(0.5, true), 0.5);
        assert!((run(0.5 * HIDDEN, true) - 0.5).abs() < 0.01);
        assert!((run(0.5 * HIDDEN, true) - 0.5).abs() < 1e-4);
        assert_eq!(run(0.5, true), 0.5);
        run(0.5 * HIDDEN, true);
        assert_eq!(run(0.5, false), 0.5);
    }
}
