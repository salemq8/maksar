//! Everything which can be changed. The interface sends changes as JSON pointers ("/gate/threshold"), so this is also the
//! list of what it's able to set.

use serde::{Deserialize, Serialize};

pub const CHANNELS: [&str; 4] = ["Chat", "Game", "Music", "System"];
/// What a fader is able to move, on top of the channels: the microphone comes before them, and the others after
pub const FADERS: usize = CHANNELS.len() + 5;
/// Everything there is to hear, in the order of the table: these are the columns, and OUTPUTS are the rows
#[cfg(test)]
pub const SOURCES: [&str; 8] = ["mic", "chat", "music", "game", "console", "line_in", "system", "samples"];
pub const MIC: usize = 0;
pub const CONSOLE: usize = 4;
pub const LINE_IN: usize = 5;
pub const SAMPLES: usize = 7;
/// Which one of them each of the channels is
pub const SOURCE_OF_CHANNEL: [usize; CHANNELS.len()] = [1, 3, 2, 6];
pub const OUTPUTS: [&str; 5] = ["headphones", "stream_mix", "chat_mic", "sampler", "line_out"];
pub const HEADPHONES: usize = 0;
pub const STREAM_MIX: usize = 1;
pub const CHAT_MIC: usize = 2;
pub const SAMPLER: usize = 3;
pub const LINE_OUT: usize = 4;
/// Three banks of four
pub const PADS: usize = 12;
pub const EQ_FREQUENCIES: [f32; 10] = [31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub devices: Devices,
    pub mic: Mic,
    pub isolation: Isolation,
    pub gate: Gate,
    /// In dB, for each one of EQ_FREQUENCIES
    pub equaliser: [f32; 10],
    pub compressor: Compressor,
    pub voice: Voice,
    pub channels: [Channel; 4],
    pub inputs: Inputs,
    pub routing: Routing,
    pub pads: [Pad; PADS],
    /// The bank which is on the buttons
    pub bank: usize,
    /// How loud all of the pads are, and the beep which covers a word, from 0 to 1
    pub samples: f32,
    pub samples_muted: bool,
    pub bleep: f32,
    /// What the four faders of the mixer move: the microphone, one of the channels, the samples, your own voice, the
    /// console, or the line in
    pub faders: [usize; 4],
    /// The cough button stays down until it's pressed again
    pub cough_toggle: bool,
    /// The colour of the lights
    pub light: String,
    /// The profile these came from
    pub profile: Option<String>,
    /// How many of the profiles which come with it have been put into the folder, so a deleted one doesn't come back
    pub given: usize,
}

/// These are the IDs Windows uses. The microphone and the headphones follow what's set in Windows if there isn't any, and
/// there's nothing on the others if they aren't set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Devices {
    pub microphone: Option<String>,
    pub headphones: Option<String>,
    /// What the other people in a chat hear
    pub cable: Option<String>,
    pub stream: Option<String>,
    pub line_out: Option<String>,
    /// Two more things to listen to, such as a capture card
    pub console: Option<String>,
    pub line_in: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Loudness {
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inputs {
    pub console: Loudness,
    pub line_in: Loudness,
}

/// Which of the sources an output gets
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Route {
    pub mic: bool,
    pub chat: bool,
    pub music: bool,
    pub game: bool,
    pub console: bool,
    pub line_in: bool,
    pub system: bool,
    pub samples: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Routing {
    /// The microphone is part of this one if you'd like to hear yourself
    pub headphones: Route,
    pub stream_mix: Route,
    /// Never the chat, everybody would hear themselves
    pub chat_mic: Route,
    /// What's recorded for a pad
    pub sampler: Route,
    pub line_out: Route,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mic {
    /// In dB, before anything else happens
    pub gain: f32,
    /// What the other apps get, from 0 to 1
    pub volume: f32,
    pub muted: bool,
    /// How loud you hear yourself, from 0 to 1
    pub monitor: f32,
    /// Removes rumble
    pub low_cut: bool,
    /// From 0 to 1, how much sharp S sounds are lowered
    pub de_esser: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Isolation {
    pub enabled: bool,
    /// From 0 to 1. From the middle on it's closed while nobody is talking.
    pub amount: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gate {
    pub enabled: bool,
    pub threshold: f32,
    pub attack: f32,
    pub release: f32,
    /// How many dB it's lowered by when it's closed
    pub range: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Compressor {
    pub enabled: bool,
    pub threshold: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
    pub makeup: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    pub enabled: bool,
    /// In semitones
    pub pitch: f32,
    /// How large the speaker sounds, in semitones as well
    pub gender: f32,
    /// From 0 to 1
    pub reverb: f32,
    /// In seconds
    pub decay: f32,
    /// From 0 to 1
    pub echo: f32,
    /// In milliseconds
    pub echo_time: f32,
    /// From 0 to 1
    pub echo_feedback: f32,
    pub robot: bool,
    pub megaphone: bool,
    /// Every note is exactly in tune
    pub hard_tune: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Channel {
    /// Apps are left alone until their fader has been moved
    pub volume: Option<f32>,
    pub muted: bool,
    /// The names of the programs, in lower case. Everything that isn't in any of the lists is part of the last channel.
    pub apps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pad {
    pub name: String,
    pub file: Option<String>,
    pub volume: f32,
}

impl Default for Settings {
    fn default() -> Self {
        let apps = |names: &[&str]| Channel { volume: None, muted: false, apps: names.iter().map(|n| n.to_string()).collect() };
        Self {
            devices: Devices::default(),
            mic: Mic::default(),
            isolation: Isolation::default(),
            gate: Gate::default(),
            equaliser: [0.0; 10],
            compressor: Compressor::default(),
            voice: Voice::default(),
            channels: [
                apps(&["discord.exe", "discordcanary.exe", "ts3client_win64.exe", "teams.exe", "ms-teams.exe", "zoom.exe", "skype.exe", "telegram.exe", "whatsapp.exe"]),
                apps(&[]),
                apps(&["spotify.exe", "vlc.exe", "itunes.exe", "applemusic.exe", "foobar2000.exe", "aimp.exe", "music.ui.exe", "wmplayer.exe"]),
                apps(&[]),
            ],
            inputs: Inputs::default(),
            routing: Routing::default(),
            pads: Default::default(),
            bank: 0,
            samples: 0.8,
            samples_muted: false,
            bleep: 0.5,
            faders: [0, 1, 3, 4],
            cough_toggle: false,
            light: "#2fd3dc".into(),
            profile: None,
            given: 0,
        }
    }
}

impl Default for Mic {
    fn default() -> Self {
        Self { gain: 0.0, volume: 1.0, muted: false, monitor: 0.7, low_cut: true, de_esser: 0.0 }
    }
}

impl Default for Isolation {
    fn default() -> Self {
        Self { enabled: false, amount: 0.8 }
    }
}

impl Default for Gate {
    fn default() -> Self {
        Self { enabled: true, threshold: -50.0, attack: 2.0, release: 180.0, range: 40.0 }
    }
}

impl Default for Compressor {
    fn default() -> Self {
        Self { enabled: true, threshold: -20.0, ratio: 2.5, attack: 8.0, release: 120.0, makeup: 3.0 }
    }
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            enabled: false, pitch: 0.0, gender: 0.0, reverb: 0.0, decay: 1.2, echo: 0.0, echo_time: 320.0,
            echo_feedback: 0.35, robot: false, megaphone: false, hard_tune: false,
        }
    }
}

impl Default for Channel {
    fn default() -> Self {
        Self { volume: None, muted: false, apps: vec![] }
    }
}

impl Default for Loudness {
    fn default() -> Self {
        Self { volume: 1.0, muted: false }
    }
}

impl Route {
    pub fn has(&self, source: usize) -> bool {
        [self.mic, self.chat, self.music, self.game, self.console, self.line_in, self.system, self.samples][source]
    }
}

impl Default for Routing {
    fn default() -> Self {
        let all = Route { mic: true, chat: true, music: true, game: true, console: true, line_in: true, system: true, samples: true };
        Self {
            headphones: Route { mic: false, ..all }, stream_mix: all, chat_mic: Route { mic: true, samples: true, ..Default::default() },
            sampler: Route { samples: false, ..all }, line_out: Route { mic: false, ..all },
        }
    }
}

impl Routing {
    pub fn of(&self, output: usize) -> &Route {
        [&self.headphones, &self.stream_mix, &self.chat_mic, &self.sampler, &self.line_out][output]
    }
}

impl Default for Pad {
    fn default() -> Self {
        Self { name: String::new(), file: None, volume: 0.8 }
    }
}

impl Voice {
    /// This is the part which takes 20 ms
    pub fn changes_pitch(&self) -> bool {
        self.enabled && (self.pitch != 0.0 || self.gender != 0.0 || self.robot || self.hard_tune)
    }
}

impl Settings {
    /// Brings everything back to what the audio threads are able to deal with, no matter where it came from.
    pub fn clean(mut self) -> Self {
        fn fit(value: &mut f32, min: f32, max: f32) {
            *value = if value.is_finite() { value.clamp(min, max) } else { min };
        }
        let m = &mut self.mic;
        fit(&mut m.gain, -20.0, 40.0);
        fit(&mut m.volume, 0.0, 1.0);
        fit(&mut m.monitor, 0.0, 1.0);
        fit(&mut m.de_esser, 0.0, 1.0);
        fit(&mut self.isolation.amount, 0.0, 1.0);
        let g = &mut self.gate;
        fit(&mut g.threshold, -80.0, -10.0);
        fit(&mut g.attack, 0.5, 100.0);
        fit(&mut g.release, 20.0, 2000.0);
        fit(&mut g.range, 0.0, 80.0);
        self.equaliser.iter_mut().for_each(|b| fit(b, -12.0, 12.0));
        let c = &mut self.compressor;
        fit(&mut c.threshold, -60.0, 0.0);
        fit(&mut c.ratio, 1.0, 20.0);
        fit(&mut c.attack, 0.5, 100.0);
        fit(&mut c.release, 20.0, 1000.0);
        fit(&mut c.makeup, 0.0, 24.0);
        let v = &mut self.voice;
        fit(&mut v.pitch, -12.0, 12.0);
        fit(&mut v.gender, -12.0, 12.0);
        fit(&mut v.reverb, 0.0, 1.0);
        fit(&mut v.decay, 0.2, 6.0);
        fit(&mut v.echo, 0.0, 1.0);
        fit(&mut v.echo_time, 40.0, 1000.0);
        fit(&mut v.echo_feedback, 0.0, 0.85);
        for channel in &mut self.channels {
            if let Some(volume) = &mut channel.volume {
                fit(volume, 0.0, 1.0);
            }
            channel.apps.iter_mut().for_each(|a| *a = a.to_lowercase());
        }
        for input in [&mut self.inputs.console, &mut self.inputs.line_in] {
            fit(&mut input.volume, 0.0, 1.0);
        }
        self.routing.chat_mic.chat = false;
        self.pads.iter_mut().for_each(|p| fit(&mut p.volume, 0.0, 1.0));
        fit(&mut self.samples, 0.0, 1.0);
        fit(&mut self.bleep, 0.0, 1.0);
        self.bank = self.bank.min(PADS / 4 - 1);
        self.faders.iter_mut().for_each(|f| *f = (*f).min(FADERS - 1));
        if self.light.len() != 7 || !self.light.starts_with('#') || !self.light[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
            self.light = Settings::default().light;
        }
        self
    }

    /// Changes a couple of values at once: either all of them, or none.
    pub fn patched(&self, changes: &serde_json::Map<String, serde_json::Value>) -> anyhow::Result<Self> {
        let mut all = serde_json::to_value(self)?;
        for (path, value) in changes {
            let place = all.pointer_mut(path).ok_or_else(|| anyhow::anyhow!("There's no setting called {path}"))?;
            *place = value.clone();
        }
        Ok(serde_json::from_value::<Settings>(all)?.clean())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_applied_and_limited() {
        let changes = serde_json::json!({"/gate/threshold": -300.0, "/equaliser/3": 4.0, "/channels/1/volume": 0.5});
        let s = Settings::default().patched(changes.as_object().unwrap()).unwrap();
        assert_eq!((s.gate.threshold, s.equaliser[3], s.channels[1].volume), (-80.0, 4.0, Some(0.5)));
    }

    #[test]
    fn nobody_in_the_chat_hears_themselves() {
        let changes = serde_json::json!({"/routing/chat_mic/chat": true, "/routing/chat_mic/music": true});
        let s = Settings::default().patched(changes.as_object().unwrap()).unwrap();
        assert_eq!(s.routing.chat_mic, Route { mic: true, music: true, samples: true, ..Default::default() });
        // The names and the order of the fields are the same everywhere
        let all = serde_json::to_value(&s.routing).unwrap();
        for (o, output) in OUTPUTS.iter().enumerate() {
            for (i, source) in SOURCES.iter().enumerate() { assert_eq!(all[output][source], s.routing.of(o).has(i)) }
        }
    }

    #[test]
    fn a_wrong_change_is_refused() {
        for changes in [serde_json::json!({"/nothing": 1}), serde_json::json!({"/voice/pitch": "high"}), serde_json::json!({"/equaliser": [1, 2]})] {
            assert!(Settings::default().patched(changes.as_object().unwrap()).is_err());
        }
    }

    #[test]
    fn old_files_get_the_new_settings() {
        let s: Settings = serde_json::from_str(r#"{"voice": {"pitch": -3}}"#).unwrap();
        assert_eq!((s.voice.pitch, s.voice.decay, s.pads.len()), (-3.0, 1.2, PADS));
    }
}
