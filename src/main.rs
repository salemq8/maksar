// There's a window of its own, so no black one next to it
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chain;
mod dsp;
mod engine;
mod listen;
mod noise;
mod pipe;
mod samples;
mod server;
mod sessions;
mod settings;
mod tray;
mod voice;
mod wasapi;

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result};

fn open_window(port: u16) {
    let page = format!("http://localhost:{port}/");
    let edge = ["ProgramFiles(x86)", "ProgramFiles"].iter().filter_map(std::env::var_os)
        .map(|p| PathBuf::from(p).join("Microsoft/Edge/Application/msedge.exe")).find(|p| p.exists());
    let result = match edge {
        Some(edge) => Command::new(edge).args([format!("--app={page}"), "--window-size=1440,930".into()]).spawn(),
        None => Command::new("explorer").arg(page).spawn(),
    };
    if let Err(e) = result {
        eprintln!("The window can't be opened: {e}");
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

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1));
    if let Some(i) = args.iter().position(|a| a == "--render") {
        let [from, to, settings] = args.get(i + 1..i + 4).context("--render <from> <to.wav> <settings.json>")? else { unreachable!() };
        return render(from, to, settings);
    }

    let port = value("--port").map_or(Ok(14700), |p| p.parse())?;
    let window = !args.iter().any(|a| a == "--no-window");
    // It's already open, so this is only about its window
    if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_millis(300)).is_ok() {
        if window { open_window(port) }
        return Ok(());
    }

    wasapi::start_com();
    let folder = value("--data").map(PathBuf::from).unwrap_or(std::env::current_exe()?.with_file_name("data"));
    // Only the interface, for working on it: no device is opened, and no other program is changed
    let sound = !args.iter().any(|a| a == "--no-sound");
    let maksar = server::Maksar::new(folder, sound)?;
    maksar.load_pads();
    if sound {
        maksar.engine.start();
    }
    let events = std::sync::Arc::downgrade(&maksar);
    let tray = tray::Tray::show(move |event| match (event, events.upgrade()) {
        (tray::Event::Open, _) => open_window(port),
        (tray::Event::Close, Some(maksar)) => maksar.quit.notify_one(),
        (tray::Event::End, Some(maksar)) => maksar.close(),
        _ => {}
    });
    let result = server::run(maksar.clone(), port, || if window { open_window(port) });
    drop(tray);
    maksar.close();
    Ok(result?)
}
