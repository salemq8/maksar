//! Talks to the audio devices of Windows, with the shortest delay the driver is able to do while other programs are still
//! able to use the device as well.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::{JoinHandle, sleep, spawn};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde::Serialize;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ};
use windows::Win32::System::Threading::{AvSetMmThreadCharacteristicsW, CreateEventW, WaitForSingleObject};
use windows::core::{HSTRING, PWSTR, w};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Microphone,
    Speaker,
}

impl Kind {
    fn flow(self) -> EDataFlow {
        if self == Kind::Microphone { eCapture } else { eRender }
    }
}

#[derive(Clone, Serialize, PartialEq, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// The one that's used by programs which don't ask for a specific one
    pub default: bool,
}

/// Every thread that talks to COM has to do this first
pub fn start_com() {
    unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// Tells Windows that this thread is about sound, and may never have to wait for anything else
pub fn hurry() {
    let mut task = 0;
    _ = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) };
}

pub fn devices() -> Result<IMMDeviceEnumerator> {
    Ok(unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? })
}

fn text(from: PWSTR) -> String {
    unsafe {
        let text = from.to_string().unwrap_or_default();
        CoTaskMemFree(Some(from.0 as _));
        text
    }
}

fn id_of(device: &IMMDevice) -> Result<String> {
    Ok(text(unsafe { device.GetId()? }))
}

fn name_of(device: &IMMDevice) -> Result<String> {
    Ok(unsafe { device.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string() })
}

pub fn list(kind: Kind) -> Result<Vec<Device>> {
    unsafe {
        let all = devices()?;
        let default = all.GetDefaultAudioEndpoint(kind.flow(), eConsole).and_then(|d| Ok(id_of(&d).unwrap_or_default())).unwrap_or_default();
        let found = all.EnumAudioEndpoints(kind.flow(), DEVICE_STATE_ACTIVE)?;
        let mut list = vec![];
        for i in 0..found.GetCount()? {
            let device = found.Item(i)?;
            let id = id_of(&device)?;
            list.push(Device { name: name_of(&device).unwrap_or_else(|_| "Unknown".into()), default: id == default, id });
        }
        Ok(list)
    }
}

/// What a device is doing, for the interface
#[derive(Clone, Default, Serialize, Debug, PartialEq)]
pub struct State {
    pub running: bool,
    pub name: String,
    pub rate: u32,
    /// How often Windows asks for sound, in milliseconds
    pub period: f32,
    pub problem: Option<String>,
}

/// A device that's in use. It's started again whenever it disappears, and stops once this is dropped.
pub struct Stream {
    stop: Arc<AtomicBool>,
    pub state: Arc<Mutex<State>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            _ = thread.join();
        }
    }
}

/// Gets the frames of a device, always as stereo, together with its rate. A speaker has to fill them in.
pub trait Callback: FnMut(&mut [[f32; 2]], u32) + Send + 'static {}
impl<T: FnMut(&mut [[f32; 2]], u32) + Send + 'static> Callback for T {}

pub fn open(kind: Kind, id: Option<String>, mut callback: impl Callback) -> Stream {
    let (stop, state) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(State::default())));
    let (stopping, shown) = (stop.clone(), state.clone());
    let thread = spawn(move || {
        start_com();
        hurry();
        let mut told = String::new();
        while !stopping.load(Relaxed) {
            let result = run(kind, id.as_deref(), &mut callback, &stopping, &shown);
            let mut state = shown.lock().unwrap();
            state.running = false;
            state.problem = result.err().map(|e| e.to_string());
            let problem = state.problem.clone().unwrap_or_default();
            drop(state);
            // It's tried again every second
            if problem != told && !problem.is_empty() { crate::log::note(format!("{kind:?}: {problem}")) }
            told = problem;
            for _ in 0..10 {
                if !stopping.load(Relaxed) { sleep(Duration::from_millis(100)) }
            }
        }
    });
    Stream { stop, state, thread: Some(thread) }
}

pub struct Event(pub HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        _ = unsafe { CloseHandle(self.0) };
    }
}

/// Returns once the device is gone, or when Windows has been set to a different one
fn run(kind: Kind, id: Option<&str>, callback: &mut impl Callback, stop: &AtomicBool, shown: &Mutex<State>) -> Result<()> {
    unsafe {
        let all = devices()?;
        let device = match id {
            Some(id) => all.GetDevice(&HSTRING::from(id))?,
            None => all.GetDefaultAudioEndpoint(kind.flow(), eConsole)?,
        };
        let (name, own_id) = (name_of(&device)?, id_of(&device)?);
        let mut client: IAudioClient3 = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let (rate, channels, bits) = ((*format).nSamplesPerSec, (*format).nChannels as usize, (*format).wBitsPerSample);
        if bits != 32 {
            CoTaskMemFree(Some(format as _));
            bail!("{name} uses a format which isn't known");
        }

        // The short period is something newer drivers are able to do, everything else works in steps of 10 ms
        let (mut usual, mut unit, mut shortest, mut longest) = (0, 0, 0, 0);
        let quick = client.GetSharedModeEnginePeriod(format, &mut usual, &mut unit, &mut shortest, &mut longest)
            .and_then(|_| client.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, shortest, format, None));
        let period = match quick {
            Ok(()) => shortest as f32 / rate as f32 * 1000.0,
            Err(_) => {
                client = device.Activate(CLSCTX_ALL, None)?;
                let result = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, 0, format, None);
                if let Err(e) = result {
                    CoTaskMemFree(Some(format as _));
                    return Err(e.into());
                }
                let mut period = 0;
                client.GetDevicePeriod(Some(&mut period), None)?;
                period as f32 / 10000.0
            }
        };
        CoTaskMemFree(Some(format as _));

        let event = Event(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        let own_name = name.clone();
        crate::log::note(format!("{kind:?}: {name}, {rate} Hz, {channels} channels, every {period:.1} ms"));
        *shown.lock().unwrap() = State { running: true, name, rate, period, problem: None };
        let mut frames = vec![[0f32; 2]; client.GetBufferSize()? as usize];
        let mut checked = Instant::now();

        // Another device was chosen in Windows
        let moved = |checked: &mut Instant| {
            if id.is_some() || checked.elapsed() < Duration::from_secs(1) { return false }
            *checked = Instant::now();
            all.GetDefaultAudioEndpoint(kind.flow(), eConsole).is_ok_and(|d| id_of(&d).is_ok_and(|id| id != own_id))
        };
        let wait = || WaitForSingleObject(event.0, 2000) == WAIT_OBJECT_0;

        if kind == Kind::Microphone {
            let service: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            while !stop.load(Relaxed) && !moved(&mut checked) {
                if !wait() { bail!("{own_name} doesn't send anything") }
                while service.GetNextPacketSize()? > 0 {
                    let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                    service.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                    let frames = &mut frames[..count as usize];
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                        frames.fill([0.0; 2]);
                    } else {
                        let data = std::slice::from_raw_parts(data as *const f32, count as usize * channels);
                        for (frame, from) in frames.iter_mut().zip(data.chunks_exact(channels)) {
                            *frame = [from[0], from[1.min(channels - 1)]];
                        }
                    }
                    service.ReleaseBuffer(count)?;
                    callback(frames, rate);
                }
            }
        } else {
            let service: IAudioRenderClient = client.GetService()?;
            let size = client.GetBufferSize()?;
            // No more than what's needed until the next time, a full buffer would only make it later
            let aim = ((period / 1000.0 * rate as f32).round() as u32 * 2).min(size);
            let data = service.GetBuffer(aim)?;
            _ = data;
            service.ReleaseBuffer(aim, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            client.Start()?;
            while !stop.load(Relaxed) && !moved(&mut checked) {
                if !wait() { bail!("{own_name} doesn't ask for anything") }
                let count = aim.saturating_sub(client.GetCurrentPadding()?);
                if count == 0 { continue }
                let frames = &mut frames[..count as usize];
                callback(frames, rate);
                let data = std::slice::from_raw_parts_mut(service.GetBuffer(count)? as *mut f32, count as usize * channels);
                for (to, frame) in data.chunks_exact_mut(channels).zip(frames.iter()) {
                    if channels == 1 {
                        to[0] = (frame[0] + frame[1]) / 2.0;
                    } else {
                        to.fill(0.0);
                        to[..2].copy_from_slice(frame);
                    }
                }
                service.ReleaseBuffer(count, 0)?;
            }
        }
        _ = client.Stop();
        Ok(())
    }
}
