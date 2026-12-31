//! What the interface talks to. It only answers this computer, and only pages it has made itself: any website which is open
//! in a browser would be able to reach it otherwise.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use actix_web::body::MessageBody;
use actix_web::dev::{ServiceRequest, ServiceResponse};
use actix_web::http::header;
use actix_web::middleware::{Next, from_fn};
use actix_web::web::{self, Bytes, Data, Json, Payload, Query};
use actix_web::{App, Error, HttpRequest, HttpResponse, HttpServer, Responder, error, rt};
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use crate::engine::Engine;
use crate::samples::Sound;
use crate::sessions::Sessions;
use crate::settings::{CHANNELS, CHAT_MIC, EQ_FREQUENCIES, HEADPHONES, LINE_OUT, PADS, STREAM_MIX, Settings};
use crate::wasapi::{Device, Kind, list};

const PAGE: &str = include_str!("../ui/index.html");
const STYLE: &str = include_str!("../ui/style.css");
const SCRIPT: &str = include_str!("../ui/app.js");

pub struct Maksar {
    pub engine: Engine,
    pub sessions: Sessions,
    folder: PathBuf,
    /// Goes up with every change, so each page knows when it has to look again
    version: AtomicU64,
    unsaved: AtomicBool,
    changing: Mutex<()>,
    levels: RwLock<Value>,
    pub quit: Notify,
    devices: Mutex<(Vec<Device>, Vec<Device>)>,
    /// The pad something is recorded for, and how to stop that
    recording: Mutex<Option<(usize, Arc<AtomicBool>)>>,
    /// The last thing to tell on every page, and how many there have been
    notice: Mutex<(u32, String)>,
}

impl Maksar {
    pub fn new(folder: PathBuf, touch: bool) -> Result<Arc<Self>> {
        for part in ["profiles", "sounds"] {
            std::fs::create_dir_all(folder.join(part))?;
        }
        let file = folder.join("settings.json");
        let settings = match std::fs::read_to_string(&file) {
            Ok(text) => match serde_json::from_str::<Settings>(&text) {
                Ok(settings) => settings.clean(),
                Err(e) => {
                    // It's kept, somebody may want to have a look at it
                    eprintln!("The settings can't be read: {e}");
                    _ = std::fs::rename(&file, folder.join("settings.broken.json"));
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        };
        Ok(Arc::new_cyclic(|me: &std::sync::Weak<Self>| {
            let (me, other) = (me.clone(), me.clone());
            let fallback = Arc::new(Settings::default());
            Self {
                engine: Engine::new(settings), version: AtomicU64::new(1), unsaved: AtomicBool::new(false),
                changing: Mutex::default(), levels: RwLock::new(Value::Null), quit: Notify::new(), devices: Mutex::default(), recording: Mutex::default(), notice: Mutex::default(),
                sessions: Sessions::start(
                    touch.then(|| folder.join("volumes.json")), move || me.upgrade().map_or_else(|| fallback.clone(), |m| m.engine.settings()),
                    move |programs| if let Some(m) = other.upgrade() { m.engine.programs(programs) },
                ),
                folder,
            }
        }))
    }

    pub fn load_pads(&self) {
        for (i, pad) in self.engine.settings().pads.iter().enumerate() {
            let Some(file) = &pad.file else { continue };
            match Sound::load(&self.folder.join("sounds").join(file)) {
                Ok(sound) => self.engine.load_pad(i, Some(sound)),
                Err(e) => eprintln!("Pad {}: {e}", i + 1),
            }
        }
    }

    /// Says which change it was. They're made one after the other, or one of two at the same time would get lost.
    fn change(&self, change: impl FnOnce(&Settings) -> Result<Settings>) -> Result<u64> {
        let _alone = self.changing.lock().unwrap();
        self.engine.change(change(&self.engine.settings())?);
        self.unsaved.store(true, Relaxed);
        Ok(self.version.fetch_add(1, Relaxed) + 1)
    }

    pub fn save(&self) -> Result<()> {
        if self.unsaved.swap(false, Relaxed) {
            write(&self.folder.join("settings.json"), &*self.engine.settings())?;
        }
        Ok(())
    }

    fn profiles(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.folder.join("profiles")).into_iter().flatten().flatten()
            .filter_map(|f| f.file_name().to_str()?.strip_suffix(".json").map(String::from)).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    fn profile(&self, name: &str) -> Result<PathBuf> {
        let allowed = |c: char| c.is_alphanumeric() || " -_()".contains(c);
        if name.trim() != name || name.is_empty() || name.chars().count() > 40 || !name.chars().all(allowed) {
            bail!("A name has up to 40 letters and numbers");
        }
        Ok(self.folder.join("profiles").join(format!("{name}.json")))
    }

    /// Everything a page needs
    fn state(&self) -> Value {
        let devices = self.devices.lock().unwrap().clone();
        json!({
            "settings": *self.engine.settings(), "channels": CHANNELS, "frequencies": EQ_FREQUENCIES, "profiles": self.profiles(),
            "devices": {"microphones": devices.0, "speakers": devices.1}, "version": self.version.load(Relaxed),
        })
    }

    /// Looks at the meters, there's only one who's allowed to do this as it sets them back
    fn measure(&self) {
        let m = &self.engine.shared.meters;
        let ([microphone, console, line_in], [headphones, stream, cable, _, line_out]) = self.engine.states();
        let outputs = m.outputs.each_ref().map(|m| m.take());
        let mut found = self.sessions.found.lock().unwrap();
        let channels = std::mem::take(&mut found.levels);
        let apps = found.apps.clone();
        drop(found);
        *self.levels.write().unwrap() = json!({
            "microphone": m.microphone.take(), "console": m.console.take(), "line_in": m.line_in.take(),
            "headphones": outputs[HEADPHONES], "stream": outputs[STREAM_MIX], "cable": outputs[CHAT_MIC], "line_out": outputs[LINE_OUT],
            "recording": self.recording.lock().unwrap().as_ref().map(|r| r.0), "notice": *self.notice.lock().unwrap(), "isolation": m.isolation.take(), "gate_level": m.gate_level.take(), "gate": m.gate.take(),
            "compressor": m.compressor.take(), "pads": m.pads.each_ref().map(|p| p.take()), "cough": self.engine.shared.cough.load(Relaxed), "channels": channels, "apps": apps,
            "states": {"microphone": microphone, "console": console, "line_in": line_in, "headphones": headphones, "stream": stream, "cable": cable, "line_out": line_out}, "delays": self.engine.delays(), "breaks": self.engine.breaks(),
            "version": self.version.load(Relaxed),
        });
    }

    fn find_devices(&self) {
        let found = (list(Kind::Microphone).unwrap_or_default(), list(Kind::Speaker).unwrap_or_default());
        let mut known = self.devices.lock().unwrap();
        if *known != found {
            *known = found;
            self.version.fetch_add(1, Relaxed);
        }
    }

    /// Puts a new sound on a pad, which is in this file of the folder
    fn put(&self, pad: usize, new: &Path, title: String) -> Result<()> {
        let sound = Sound::load(new).inspect_err(|_| _ = std::fs::remove_file(new))?;
        let file = format!("pad{}.{}", pad + 1, new.extension().and_then(|e| e.to_str()).unwrap_or_default());
        std::fs::rename(new, new.with_file_name(&file))?;
        self.engine.load_pad(pad, Some(sound));
        self.change(move |s| {
            let mut s = s.clone();
            (s.pads[pad].file, s.pads[pad].name) = (Some(file), title);
            Ok(s)
        })?;
        Ok(())
    }

    /// Records what the sampler gets, until the button is pressed again
    fn record(self: Arc<Self>, pad: usize) -> Result<()> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut recording = self.recording.lock().unwrap();
        if recording.is_some() { bail!("There's something being recorded already") }
        *recording = Some((pad, stop.clone()));
        drop(recording);
        std::thread::spawn(move || {
            let sound = self.engine.record(&stop, 60.0);
            let file = self.folder.join("sounds").join("new.wav");
            // An empty one leaves the pad as it was
            let result = if sound.frames.is_empty() { Err(anyhow!("There was nothing to hear")) } else { sound.save(&file).and_then(|_| self.put(pad, &file, "Recording".into())) };
            if let Err(e) = result {
                let mut notice = self.notice.lock().unwrap();
                *notice = (notice.0 + 1, format!("Nothing was recorded. {e}."));
            }
            *self.recording.lock().unwrap() = None;
        });
        Ok(())
    }

    pub fn close(&self) {
        _ = self.save();
        self.engine.stop();
        self.sessions.stop();
    }
}

/// It's written next to the old file first, which is only replaced once everything is there
fn write(path: &Path, settings: &impl serde::Serialize) -> Result<()> {
    let new = path.with_extension("new");
    std::fs::write(&new, serde_json::to_string_pretty(settings)?)?;
    Ok(std::fs::rename(&new, path)?)
}

type App_ = Data<Maksar>;

fn answer(result: Result<()>) -> HttpResponse {
    match result {
        Ok(()) => HttpResponse::Ok().json(json!({"ok": true})),
        Err(e) => HttpResponse::BadRequest().json(json!({"error": e.to_string()})),
    }
}

async fn state(maksar: App_) -> impl Responder {
    HttpResponse::Ok().json(maksar.state())
}

async fn set(maksar: App_, changes: Json<Map<String, Value>>) -> impl Responder {
    match maksar.change(|s| s.patched(&changes)) {
        Ok(version) => HttpResponse::Ok().json(json!({"ok": true, "version": version})),
        Err(e) => answer(Err(e)),
    }
}

#[derive(Deserialize)]
struct Button {
    name: String,
    /// The pad it's about, or whether the button is down
    #[serde(default)]
    value: usize,
}

async fn press(maksar: App_, button: Json<Button>) -> impl Responder {
    match (button.name.as_str(), button.value) {
        ("cough", down) => maksar.engine.shared.cough.store(down != 0, Relaxed),
        ("bleep", down) => maksar.engine.shared.bleep.store(down != 0, Relaxed),
        ("clear", pad) if pad < PADS => {
            maksar.engine.stop_pad(pad);
            maksar.engine.load_pad(pad, None);
            // The file stays in the folder until there's another one for this pad
            return answer(maksar.change(|s| {
                let mut s = s.clone();
                s.pads[pad] = Default::default();
                Ok(s)
            }).map(|_| ()));
        }
        ("folder", _) => {
            return answer(std::process::Command::new("explorer").arg(&maksar.folder).spawn().map(|_| ()).map_err(Into::into));
        }
        ("record", pad) if pad < PADS => return answer(maksar.into_inner().record(pad)),
        ("finish", _) => if let Some((_, stop)) = &*maksar.recording.lock().unwrap() { stop.store(true, Relaxed) },
        ("play", pad) if pad < PADS => maksar.engine.play_pad(pad),
        ("stop", pad) if pad < PADS => maksar.engine.stop_pad(pad),
        _ => return answer(Err(anyhow::anyhow!("There's no button like that"))),
    }
    answer(Ok(()))
}

#[derive(Deserialize)]
struct Upload {
    pad: usize,
    name: String,
}

async fn upload(maksar: App_, about: Query<Upload>, body: Bytes) -> impl Responder {
    let result = web::block(move || -> Result<()> {
        if about.pad >= PADS { bail!("There's no pad like that") }
        let name = Path::new(&about.name);
        let extension = name.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
        if !["wav", "mp3", "ogg", "flac"].contains(&extension.as_str()) { bail!("Only WAV, MP3, OGG and FLAC") }
        let folder = maksar.folder.join("sounds");
        let new = folder.join(format!("new.{extension}"));
        std::fs::write(&new, &body)?;
        let title: String = name.file_stem().and_then(|s| s.to_str()).unwrap_or("Sound").chars().take(24).collect();
        maksar.put(about.pad, &new, title)
    }).await;
    answer(result.unwrap_or_else(|e| Err(e.into())))
}

#[derive(Deserialize)]
struct Profile {
    action: String,
    name: String,
}

/// Everything a profile remembers. It's about the voice and the table: the devices belong to the computer, and how the
/// microphone is set up stays the same with each of them. So does whether it's on, and whether you hear yourself.
fn sound_of(mut all: Value) -> Value {
    for path in ["devices", "pads", "profile", "isolation", "gate", "mic/gain", "mic/muted", "mic/low_cut", "routing/headphones/mic"] {
        let (parent, name) = path.rsplit_once('/').map_or((String::new(), path), |(p, n)| (format!("/{p}"), n));
        if let Some(Value::Object(object)) = all.pointer_mut(&parent) { object.remove(name); }
    }
    all
}

/// What isn't in an old profile stays as it is
fn lay_over(under: &mut Value, over: Value) {
    match (under, over) {
        (Value::Object(under), Value::Object(over)) => over.into_iter().for_each(|(k, v)| lay_over(under.entry(k).or_insert(Value::Null), v)),
        (under, over) => *under = over,
    }
}

fn with_sound(now: &Settings, profile: Value) -> Result<Settings> {
    let mut all = serde_json::to_value(now)?;
    lay_over(&mut all, sound_of(profile));
    Ok(serde_json::from_value::<Settings>(all)?.clean())
}

async fn profile(maksar: App_, request: Json<Profile>) -> impl Responder {
    let act = || -> Result<()> {
        let path = maksar.profile(&request.name)?;
        // The profile which is on now has this name
        let used = |name: Option<String>| maksar.change(|s| Ok(Settings { profile: name, ..s.clone() })).map(|_| ());
        match request.action.as_str() {
            "new" => {
                if path.exists() { bail!("There's a profile with this name already") }
                maksar.change(|s| with_sound(s, serde_json::to_value(Settings { channels: s.channels.clone(), light: s.light.clone(), ..Default::default() })?))?;
                write(&path, &sound_of(serde_json::to_value(&*maksar.engine.settings())?))?;
                used(Some(request.name.clone()))?;
            }
            "save" => {
                write(&path, &sound_of(serde_json::to_value(&*maksar.engine.settings())?))?;
                used(Some(request.name.clone()))?;
            }
            "load" => {
                let text = std::fs::read_to_string(&path).context("There's no profile like that")?;
                let profile: Value = serde_json::from_str(&text)?;
                maksar.change(|s| Ok(Settings { profile: Some(request.name.clone()), ..with_sound(s, profile)? }))?;
            }
            "delete" => {
                std::fs::remove_file(&path).context("There's no profile like that")?;
                if maksar.engine.settings().profile.as_ref() == Some(&request.name) { used(None)? }
            }
            _ => bail!("Nobody knows how to do that"),
        }
        maksar.version.fetch_add(1, Relaxed);
        Ok(())
    };
    answer(act())
}

async fn quit(maksar: App_) -> impl Responder {
    maksar.quit.notify_one();
    answer(Ok(()))
}

/// Sends the meters, 25 times a second
async fn live(request: HttpRequest, body: Payload, maksar: App_) -> Result<HttpResponse, Error> {
    let (response, mut session, mut messages) = actix_ws::handle(&request, body)?;
    rt::spawn(async move {
        let mut timer = rt::time::interval(Duration::from_millis(40));
        loop {
            timer.tick().await;
            let text = maksar.levels.read().unwrap().to_string();
            if session.text(text).await.is_err() { break }
        }
    });
    // The other direction isn't used, but it's how a page says that it's gone
    rt::spawn(async move { while let Some(Ok(_)) = messages.recv().await {} });
    Ok(response)
}

/// Whether a request comes from this computer, and from our own page
fn trusted(host: Option<&str>, origin: Option<&str>, port: u16) -> bool {
    let own = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    host.is_some_and(|h| own.iter().any(|o| o == h)) && origin.is_none_or(|o| own.iter().any(|own| o == format!("http://{own}")))
}

async fn guard(request: ServiceRequest, next: Next<impl MessageBody>) -> Result<ServiceResponse<impl MessageBody>, Error> {
    let get = |name| request.headers().get(name).and_then(|v| v.to_str().ok());
    let port = request.app_config().local_addr().port();
    if !trusted(get(header::HOST), get(header::ORIGIN), port) {
        return Err(error::ErrorForbidden("This is only for Maksar"));
    }
    next.call(request).await
}

pub fn run(maksar: Arc<Maksar>, port: u16, ready: impl FnOnce()) -> std::io::Result<()> {
    let page = |kind: &'static str, text: &'static str| {
        web::get().to(move || async move { HttpResponse::Ok().content_type(kind).insert_header((header::CACHE_CONTROL, "no-cache")).body(text) })
    };
    rt::System::new().block_on(async move {
        let app = Data::from(maksar.clone());
        let server = HttpServer::new(move || {
            App::new().app_data(app.clone()).app_data(web::PayloadConfig::new(80 << 20)).wrap(from_fn(guard))
                .route("/", page("text/html; charset=utf-8", PAGE)).route("/style.css", page("text/css; charset=utf-8", STYLE))
                .route("/app.js", page("text/javascript; charset=utf-8", SCRIPT))
                .route("/api/state", web::get().to(state)).route("/api/set", web::post().to(set)).route("/api/press", web::post().to(press))
                .route("/api/upload", web::post().to(upload)).route("/api/profile", web::post().to(profile))
                .route("/api/quit", web::post().to(quit)).route("/api/live", web::get().to(live))
        }).workers(2).shutdown_timeout(1).bind(("127.0.0.1", port))?;
        ready();

        let looking = maksar.clone();
        std::thread::spawn(move || {
            crate::wasapi::start_com();
            for round in 0u64.. {
                if round % 75 == 0 { looking.find_devices() }
                // Moving a fader makes hundreds of changes
                if round % 50 == 0 && let Err(e) = looking.save() { eprintln!("The settings can't be saved: {e}") }
                looking.measure();
                std::thread::sleep(Duration::from_millis(40));
            }
        });
        let server = server.disable_signals().run();
        let handle = server.handle();
        rt::spawn(async move {
            maksar.quit.notified().await;
            // The page still gets its answer, but the live connections would keep it open forever
            _ = rt::time::timeout(Duration::from_millis(300), handle.stop(true)).await;
            handle.stop(false).await;
        });
        server.await
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_leaves_the_microphone_alone() {
        let mut now = Settings::default();
        (now.gate.threshold, now.isolation.enabled, now.mic.muted, now.mic.gain) = (-33.0, true, true, 12.0);
        let mut profile = Settings::default();
        (profile.voice.pitch, profile.mic.de_esser) = (-3.0, 0.5);
        now.routing.headphones.mic = true;
        let mut profile = serde_json::to_value(profile).unwrap();
        // It's from before there was a table
        profile.as_object_mut().unwrap().remove("routing");
        now.routing.stream_mix.music = false;
        let s = with_sound(&now, profile.clone()).unwrap();
        assert_eq!(s.routing, now.routing);
        profile["routing"] = serde_json::to_value(crate::settings::Routing::default()).unwrap();
        assert!(with_sound(&now, profile).unwrap().routing.stream_mix.music);
        assert_eq!((s.gate, s.isolation, s.mic.muted, s.mic.gain), (now.gate, now.isolation, true, 12.0));
        assert_eq!((s.voice.pitch, s.mic.de_esser), (-3.0, 0.5));
    }

    #[test]
    fn websites_are_not_able_to_reach_it() {
        assert!(trusted(Some("127.0.0.1:14700"), None, 14700));
        assert!(trusted(Some("localhost:14700"), Some("http://localhost:14700"), 14700));
        assert!(!trusted(Some("localhost:14700"), Some("https://example.com"), 14700));
        assert!(!trusted(Some("example.com:14700"), None, 14700));
        assert!(!trusted(None, None, 14700));
    }
}
