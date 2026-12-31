//! What has happened, in a file next to the settings. There's no window for errors, so without this nobody could tell why it
//! was gone on somebody else's computer.

use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::{PCWSTR, w};

const LONGEST: u64 = 200_000;
const CLOSED: &str = "Closed";

static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);
static START: OnceLock<Instant> = OnceLock::new();

pub fn note(text: impl AsRef<str>) {
    let text = text.as_ref();
    eprintln!("{text}");
    let t = unsafe { GetLocalTime() };
    let line = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}  {}\n", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, text.replace('\n', " "));
    // A crash may happen while somebody else writes
    if let Ok(mut file) = FILE.try_lock().or_else(|_| { std::thread::sleep(std::time::Duration::from_millis(20)); FILE.try_lock() }) && let Some(file) = &mut *file {
        _ = file.write_all(line.as_bytes());
    }
}

/// How long it has been running, in milliseconds
pub fn since_start() -> u128 {
    START.get_or_init(Instant::now).elapsed().as_millis()
}

fn windows() -> String {
    let (mut build, mut size) = ([0u16; 32], 64u32);
    let result = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"), w!("CurrentBuild"), RRF_RT_REG_SZ, None, Some(build.as_mut_ptr() as _), Some(&mut size)) };
    if result.is_err() { return "unknown".into() }
    String::from_utf16_lossy(&build[..(size as usize / 2).saturating_sub(1)])
}

/// Something that isn't Rust has crashed, or one of the drivers inside of this process
unsafe extern "system" fn crashed(about: *const EXCEPTION_POINTERS) -> i32 {
    unsafe {
        if let Some(record) = about.as_ref().and_then(|a| a.ExceptionRecord.as_ref()) {
            let (mut module, mut name) = (HMODULE::default(), [0u16; 260]);
            let address = record.ExceptionAddress as usize;
            let known = GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR(address as _), &mut module).is_ok();
            let length = if known { GetModuleFileNameW(Some(module), &mut name) as usize } else { 0 };
            let file = String::from_utf16_lossy(&name[..length]).rsplit('\\').next().unwrap_or_default().to_string();
            note(format!("CRASH {:#010x} in {} at {:#x}", record.ExceptionCode.0 as u32, if file.is_empty() { "?" } else { &file }, address.wrapping_sub(module.0 as usize)));
        }
    }
    // Windows does what it always does
    0
}

pub fn start(folder: &Path) {
    since_start();
    let path = folder.join("log.txt");
    let before = std::fs::read_to_string(&path).unwrap_or_default();
    if before.len() as u64 > LONGEST { _ = std::fs::rename(&path, folder.join("log.old.txt")) }
    *FILE.lock().unwrap() = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok();
    // Each start is a part of its own
    if let Some(last) = before.lines().rfind(|l| !l.is_empty()) && !last.ends_with(CLOSED) {
        note("The last time it was ended by somebody else, or it crashed");
    }
    note(format!("Maksar {}, Windows build {}, {} threads", crate::update::VERSION, windows(), std::thread::available_parallelism().map_or(0, |n| n.get())));
    std::panic::set_hook(Box::new(|about| note(format!("PANIC {about}"))));
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
}

pub fn closed() {
    note(CLOSED);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Crashes on purpose, in a process of its own
    #[test]
    fn a_crash_is_written_down() {
        const FOLDER: &str = "MAKSAR_TEST_CRASH";
        if let Some(folder) = std::env::var_os(FOLDER) {
            start(Path::new(&folder));
            _ = std::thread::spawn(|| panic!("on purpose")).join();
            unsafe { std::ptr::write_volatile(std::hint::black_box(16usize) as *mut u32, 1) };
        }
        let folder = std::env::temp_dir().join(format!("maksar-crash-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for _ in 0..2 {
            let status = std::process::Command::new(std::env::current_exe().unwrap()).args(["log::tests::a_crash_is_written_down", "--exact"])
                .env(FOLDER, &folder).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().unwrap();
            assert!(!status.success());
        }
        let text = std::fs::read_to_string(folder.join("log.txt")).unwrap();
        _ = std::fs::remove_dir_all(&folder);
        assert!(text.contains("PANIC") && text.contains("on purpose") && text.contains("CRASH 0xc0000005 in Maksar"), "{text}");
        assert_eq!(text.matches("The last time it was ended").count(), 1, "{text}");
    }
}
