//! The other programs which are playing something. Windows has a volume for each one of them, and that's what the faders
//! move. A program is left alone until somebody moves its fader or takes it off the headphones, and gets its old volume back
//! when Maksar is closed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::{Arc, Mutex};
use std::thread::{JoinHandle, sleep, spawn};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::Serialize;
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::core::{Interface, PWSTR};

use crate::engine::{HIDDEN, Program};
use crate::settings::{CHANNELS, Channel, SOURCE_OF_CHANNEL, Settings};
use crate::wasapi::{devices, start_com};

#[derive(Clone, Serialize, Debug, PartialEq)]
pub struct App {
    /// In lower case
    pub name: String,
    pub channel: usize,
    pub volume: f32,
    pub playing: bool,
}

struct Session {
    id: String,
    process: u32,
    name: String,
    volume: ISimpleAudioVolume,
    meter: IAudioMeterInformation,
    control: IAudioSessionControl2,
}

#[derive(Default)]
pub struct Found {
    pub apps: Vec<App>,
    /// How loud each channel has been since the last time
    pub levels: [f32; CHANNELS.len()],
}

pub struct Sessions {
    pub found: Arc<Mutex<Found>>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// Where a program belongs, the last channel is for everything else
pub fn channel_of(channels: &[Channel], app: &str) -> usize {
    channels.iter().position(|c| c.apps.iter().any(|a| a == app)).unwrap_or(channels.len() - 1)
}

fn program(process: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let (mut path, mut length) = ([0u16; 1024], 1024);
        let result = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length);
        _ = CloseHandle(handle);
        result.ok()?;
        String::from_utf16_lossy(&path[..length as usize]).rsplit('\\').next().map(str::to_lowercase)
    }
}

/// When a process was started
fn started(process: u32) -> Option<u64> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let [mut start, mut a, mut b, mut c] = [FILETIME::default(); 4];
        let result = GetProcessTimes(handle, &mut start, &mut a, &mut b, &mut c);
        _ = CloseHandle(handle);
        result.ok()?;
        Some((start.dwHighDateTime as u64) << 32 | start.dwLowDateTime as u64)
    }
}

/// Who has started whom
fn parents() -> HashMap<u32, u32> {
    let mut all = HashMap::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            all.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        _ = CloseHandle(snapshot);
    }
    all
}

/// Everything above a process. A number is used again once a process is gone, so a parent has to be the older one.
fn above(process: u32, parents: &HashMap<u32, u32>, started: &dyn Fn(u32) -> Option<u64>) -> Vec<u32> {
    let mut found = vec![];
    let mut at = process;
    while let Some(&parent) = parents.get(&at) {
        let younger = matches!((started(parent), started(at)), (Some(p), Some(c)) if p > c);
        if parent == 0 || parent == process || younger || found.contains(&parent) { break }
        found.push(parent);
        at = parent;
    }
    found
}

/// Which processes to listen to. That always includes everything they have started, so nothing may be there twice: Steam has
/// started the game, but the game has a fader of its own. And never ourselves, that would go round in circles.
fn heard(programs: &[(u32, &str)], own: u32, above: impl Fn(u32) -> Vec<u32>) -> Vec<u32> {
    let mut lines: HashMap<u32, Vec<u32>> = programs.iter().map(|p| (p.0, above(p.0))).collect();
    lines.insert(own, above(own));
    let blocked = |process: u32, name: &str| {
        process == 0 || lines[&own].contains(&process) || programs.iter().any(|(p, n)| *n != name && lines[p].contains(&process))
    };
    let mut found: Vec<u32> = programs.iter().filter(|(p, n)| {
        !blocked(*p, n) && !programs.iter().any(|(q, m)| lines[p].contains(q) && !blocked(*q, m))
    }).map(|p| p.0).collect();
    found.sort();
    found.dedup();
    found
}

fn look() -> Result<Vec<Session>> {
    let mut list = vec![];
    unsafe {
        let speakers = devices()?.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..speakers.GetCount()? {
            // One which doesn't work isn't a reason to miss the others
            let Ok(manager) = speakers.Item(i).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)) else { continue };
            let Ok(sessions) = manager.GetSessionEnumerator() else { continue };
            for s in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(control) = sessions.GetSession(s).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
                let process = control.GetProcessId().unwrap_or(0);
                if process == std::process::id() || control.GetState().is_ok_and(|s| s == AudioSessionStateExpired) { continue }
                let name = if process == 0 { Some("windows".to_string()) } else { program(process) };
                let (Some(name), Ok(volume), Ok(meter)) = (name, control.cast(), control.cast()) else { continue };
                let Ok(id) = control.GetSessionInstanceIdentifier() else { continue };
                let text = id.to_string().unwrap_or_default();
                CoTaskMemFree(Some(id.0 as _));
                list.push(Session { id: text, process, name, volume, meter, control });
            }
        }
    }
    Ok(list)
}

type Level = (f32, bool);

/// The original volume of every session that has been changed, and what it was changed to
#[derive(Default)]
struct Changed {
    sessions: HashMap<String, (Level, Level)>,
    /// The original volumes by program. They're in a file as well, as Windows remembers a volume even if Maksar never got
    /// to give the old one back.
    originals: HashMap<String, Level>,
    file: PathBuf,
}

impl Changed {
    fn load(file: PathBuf) -> Self {
        let originals = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Self { sessions: HashMap::new(), originals, file }
    }

    fn original(&mut self, name: &str, now: Level) -> Level {
        if let Some(level) = self.originals.get(name) { return *level }
        self.originals.insert(name.to_string(), now);
        if let Err(e) = serde_json::to_string(&self.originals).map_err(Into::into).and_then(|t| std::fs::write(&self.file, t)) {
            crate::log::note(format!("The old volumes can't be saved: {e}"));
        }
        now
    }
}

fn apply(sessions: &[Session], channels: &[Channel], hide: &[bool; CHANNELS.len()], changed: &mut Changed) {
    for session in sessions {
        let number = channel_of(channels, &session.name);
        let (channel, part) = (&channels[number], if hide[number] { HIDDEN } else { 1.0 });
        unsafe {
            let (Ok(volume), Ok(muted)) = (session.volume.GetMasterVolume(), session.volume.GetMute()) else { continue };
            let now = (volume, muted.as_bool());
            let known = changed.sessions.get(&session.id).copied();
            let original = known.map(|k| k.0).or_else(|| changed.originals.get(&session.name).copied()).unwrap_or(now);
            // Nobody has touched this fader so far, or its app has been moved to one like that
            let wanted = (channel.volume.map_or(original.0, |v| v * v) * part, channel.muted || original.1);
            if known.is_none() && wanted == now {
                // It's fine already, and from now on somebody else is allowed to change it
                if channel.volume.is_some() || channel.muted || hide[number] { changed.sessions.insert(session.id.clone(), (original, wanted)); }
                continue;
            }
            // Somebody else is allowed to change it, for as long as the fader stays where it is
            if known.is_none_or(|k| k.1 != wanted) {
                _ = session.volume.SetMasterVolume(wanted.0, std::ptr::null());
                _ = session.volume.SetMute(wanted.1, std::ptr::null());
                let original = changed.original(&session.name, original);
                changed.sessions.insert(session.id.clone(), (original, wanted));
            }
        }
    }
}

fn restore(changed: &Changed) {
    for session in look().unwrap_or_default() {
        if let Some(original) = changed.originals.get(&session.name) {
            unsafe {
                _ = session.volume.SetMasterVolume(original.0, std::ptr::null());
                _ = session.volume.SetMute(original.1, std::ptr::null());
            }
        }
    }
    _ = std::fs::remove_file(&changed.file);
}

impl Sessions {
    /// Without a file for the old volumes it only looks at the programs, and never changes them. `listen` gets to know which
    /// ones there are, over and over again.
    pub fn start(volumes: Option<PathBuf>, settings: impl Fn() -> Arc<Settings> + Send + 'static, listen: impl Fn(&[Program]) + Send + 'static) -> Self {
        let (found, stop) = (Arc::new(Mutex::new(Found::default())), Arc::new(AtomicBool::new(false)));
        let (shown, stopping) = (found.clone(), stop.clone());
        let thread = spawn(move || {
            start_com();
            let (mut sessions, mut changed, mut used) = (vec![], volumes.map(Changed::load), None);
            let mut ears = vec![];
            // Since when the programs of a channel are turned down
            let mut hidden = [None::<Instant>; CHANNELS.len()];
            for round in 0u64.. {
                if stopping.load(Relaxed) { break }
                let settings = settings();
                let new = round % 25 == 0;
                if new {
                    sessions = look().unwrap_or_default();
                    let parents = parents();
                    let programs: Vec<(u32, &str)> = sessions.iter().map(|s: &Session| (s.process, s.name.as_str())).collect();
                    ears = heard(&programs, std::process::id(), |p| above(p, &parents, &started));
                }
                let hide = SOURCE_OF_CHANNEL.map(|source| changed.is_some() && !settings.routing.headphones.has(source));
                let tell = |sessions: &[Session], hidden: &[Option<Instant>; CHANNELS.len()]| {
                    let list: Vec<Program> = sessions.iter().filter(|s| ears.contains(&s.process)).map(|s| {
                        let channel = channel_of(&settings.channels, &s.name);
                        let down = unsafe { s.volume.GetMasterVolume() }.is_ok_and(|v| v <= HIDDEN * 1.001);
                        // What's on its way was played before that
                        let since = hidden[channel].is_some_and(|t| t.elapsed() > Duration::from_millis(120));
                        Program { process: s.process, source: SOURCE_OF_CHANNEL[channel], hidden: down && since }
                    }).collect();
                    listen(&list);
                };
                if (0..CHANNELS.len()).any(|c| hidden[c].is_some() && !hide[c]) {
                    // These come back, so nobody may turn them up anymore by then
                    (0..CHANNELS.len()).filter(|c| !hide[*c]).for_each(|c| hidden[c] = None);
                    tell(&sessions, &hidden);
                    sleep(Duration::from_millis(80));
                }
                // As if it were on the headphones
                let loudness = |s: &Session| if hide[channel_of(&settings.channels, &s.name)] { 1.0 / HIDDEN } else { 1.0 };
                // Only the faders matter here, the rest changes far more often
                if new || used.as_ref() != Some(&(settings.channels.clone(), hide)) {
                    if let Some(changed) = &mut changed { apply(&sessions, &settings.channels, &hide, changed) }
                    used = Some((settings.channels.clone(), hide));
                    (0..CHANNELS.len()).filter(|c| hide[*c]).for_each(|c| _ = hidden[c].get_or_insert_with(Instant::now));
                    let mut apps: Vec<App> = vec![];
                    for s in &sessions {
                        let volume = (unsafe { s.volume.GetMasterVolume().unwrap_or(0.0) } * loudness(s)).sqrt();
                        let playing = unsafe { s.control.GetState().is_ok_and(|s| s == AudioSessionStateActive) };
                        match apps.iter_mut().find(|a| a.name == s.name) {
                            Some(app) => (app.volume, app.playing) = (app.volume.max(volume), app.playing || playing),
                            None => apps.push(App { name: s.name.clone(), channel: channel_of(&settings.channels, &s.name), volume, playing }),
                        }
                    }
                    apps.sort_by(|a, b| a.name.cmp(&b.name));
                    shown.lock().unwrap().apps = apps;
                }
                let mut levels = [0f32; CHANNELS.len()];
                for s in &sessions {
                    let channel = channel_of(&settings.channels, &s.name);
                    let volume = unsafe { s.volume.GetMasterVolume().unwrap_or(1.0) * !s.volume.GetMute().is_ok_and(|m| m.as_bool()) as u8 as f32 };
                    levels[channel] = levels[channel].max(unsafe { s.meter.GetPeakValue().unwrap_or(0.0) } * (volume * loudness(s)).min(1.0));
                }
                tell(&sessions, &hidden);
                let mut found = shown.lock().unwrap();
                found.levels.iter_mut().zip(levels).for_each(|(a, b)| *a = a.max(b));
                drop(found);
                sleep(Duration::from_millis(40));
            }
            if let Some(changed) = changed { restore(&changed) }
        });
        Self { found, stop, thread: Mutex::new(Some(thread)) }
    }

    /// Gives the programs their own volumes back
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.lock().unwrap().take() {
            _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_programs_are_part_of_the_last_channel() {
        let channels = Settings::default().channels;
        assert_eq!(channel_of(&channels, "discord.exe"), 0);
        assert_eq!(channel_of(&channels, "spotify.exe"), 2);
        assert_eq!(channel_of(&channels, "something.exe"), 3);
    }

    #[test]
    fn nothing_is_heard_twice() {
        // Explorer has started Steam, Chrome and us. Steam has started a game, which has started a helper of its own.
        let parents = HashMap::from([(10, 1), (20, 1), (99, 1), (11, 10), (12, 11), (21, 20), (22, 20), (30, 77)]);
        let line = |p: u32| above(p, &parents, &|_| None);
        let all = [(1, "explorer.exe"), (10, "steam.exe"), (11, "game.exe"), (12, "game.exe"), (20, "chrome.exe"), (21, "chrome.exe"), (0, "windows")];
        assert_eq!(heard(&all, 99, line), [11, 20]);
        // Without the game it's only Steam, and the parts of Chrome are found without the one above them
        assert_eq!(heard(&[(1, "explorer.exe"), (10, "steam.exe"), (21, "chrome.exe"), (22, "chrome.exe")], 99, line), [10, 21, 22]);
        // Whoever has started us isn't listened to
        assert!(heard(&[(1, "explorer.exe")], 99, line).is_empty());
    }

    #[test]
    fn a_number_that_is_used_again_is_not_a_parent() {
        let parents = HashMap::from([(5, 4), (4, 3)]);
        assert_eq!(above(5, &parents, &|p| Some(p as u64)), [4, 3]);
        assert!(above(5, &parents, &|p| Some(100 - p as u64)).is_empty());
    }
}
