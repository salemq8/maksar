// There's a window of its own, so no black one next to it
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chain;
mod dsp;
mod engine;
mod listen;
mod log;
mod noise;
mod pipe;
mod samples;
mod server;
mod sessions;
mod settings;
mod tray;
mod update;
mod voice;
mod wasapi;

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_SETFOREGROUND, MessageBoxW};
use windows::core::{HSTRING, w};

fn open_window(port: u16) {
    // Not localhost: Windows tries that with IPv6 first, where nobody answers
    let page = format!("http://127.0.0.1:{port}/");
    let edge = ["ProgramFiles(x86)", "ProgramFiles"].iter().filter_map(std::env::var_os)
        .map(|p| PathBuf::from(p).join("Microsoft/Edge/Application/msedge.exe")).find(|p| p.exists());
    log::note(format!("Opens the window with {}", if edge.is_some() { "Edge" } else { "the usual browser" }));
    let result = match edge {
        Some(edge) => Command::new(edge).args([format!("--app={page}"), "--window-size=1440,930".into()]).spawn(),
        None => Command::new("explorer").arg(page).spawn(),
    };
    if let Err(e) = result {
        log::note(format!("The window can't be opened: {e}"));
    }
}

/// Does the same to a file as to the microphone, to hear or measure what the settings do
fn render(from: &str, to: &str, settings: &str) -> Result<()> {
    let settings: settings::Settings = serde_json::from_str(&std::fs::read_to_string(settings)?)?;
    let sound = samples::Sound::load(from.as_ref())?;
    let mut chain = chain::Chain::new(&settings.clean(), sound.rate);
    let mut limiter = dsp::Limiter::new(sound.rate as f32);
    let spec = hound::WavSpec { channels: 2, sample_rate: sound.rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut file = hound::WavWriter::create(to, spec)?;
    let start = std::time::Instant::now();
    let frames: Vec<[f32; 2]> = sound.frames.iter().map(|f| limiter.run(chain.run((f[0] + f[1]) / 2.0))).collect();
    let took = start.elapsed().as_secs_f32();
    for frame in frames {
        file.write_sample(frame[0])?;
        file.write_sample(frame[1])?;
    }
    file.finalize()?;
    println!("{:.1} s of sound in {took:.2} s", sound.frames.len() as f32 / sound.rate as f32);
    Ok(())
}

fn main() {
    if let Err(e) = start() {
        log::note(format!("It can't be used: {e:#}"));
        // Nobody would know why nothing happens
        if !std::env::args().any(|a| a == "--no-window") {
            unsafe { MessageBoxW(None, &HSTRING::from(format!("Maksar can't be started.\n\n{e:#}")), w!("Maksar"), MB_ICONERROR | MB_SETFOREGROUND) };
        }
        std::process::exit(1);
    }
}

fn start() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1));
    if let Some(i) = args.iter().position(|a| a == "--render") {
        let [from, to, settings] = args.get(i + 1..i + 4).context("--render <from> <to.wav> <settings.json>")? else { unreachable!() };
        return render(from, to, settings);
    }

    if args.iter().any(|a| a == "--version") {
        println!("{}", update::VERSION);
        return Ok(());
    }
    let updated = value(update::AFTER).and_then(|p| p.parse().ok());
    if let Some(old) = updated { update::wait_for(old) }

    let port = value("--port").map_or(Ok(14700), |p| p.parse())?;
    // The window of the old version is still there, and finds the new one by itself
    let window = updated.is_none() && !args.iter().any(|a| a == "--no-window");
    // Only one of them is able to have it, even if somebody clicks twice
    let listener = match std::net::TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        // It's already open, so this is only about its window
        Err(_) if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_millis(1000)).is_ok() => {
            if window { open_window(port) }
            return Ok(());
        }
        Err(e) => return Err(e).context(format!("Another program or Windows itself keeps port {port}")),
    };

    wasapi::start_com();
    let folder = value("--data").map(PathBuf::from).unwrap_or(std::env::current_exe()?.with_file_name("data"));
    std::fs::create_dir_all(&folder).with_context(|| format!("Its settings can't be kept in {}", folder.display()))?;
    log::start(&folder);
    update::clean_up();
    // Only the interface, for working on it: no device is opened, and no other program is changed
    let sound = !args.iter().any(|a| a == "--no-sound");
    let place = value("--updates").cloned();
    let look = sound || place.is_some();
    let maksar = server::Maksar::new(folder, sound, place.unwrap_or(update::PLACE.into()))?;
    maksar.give_profiles()?;
    maksar.load_pads();
    if sound {
        maksar.engine.start();
    }
    if look { maksar.clone().look_for_update() }
    let events = std::sync::Arc::downgrade(&maksar);
    let tray = tray::Tray::show(move |event| match (event, events.upgrade()) {
        (tray::Event::Open, _) => open_window(port),
        (tray::Event::Close, Some(maksar)) => maksar.quit.notify_one(),
        (tray::Event::End, Some(maksar)) => maksar.close(),
        _ => {}
    });
    let result = server::run(maksar.clone(), listener, || if window { open_window(port) });
    drop(tray);
    maksar.close();
    result?;
    log::closed();
    Ok(())
}
