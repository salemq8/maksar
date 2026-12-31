//! Looks for a newer version on GitHub, and replaces this one with it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::core::{HSTRING, PCWSTR, w};

/// One that's only built to try this out says that it's a different one
pub const VERSION: &str = match option_env!("MAKSAR_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
pub const PLACE: &str = "https://github.com/salemq8/maksar/releases/latest/download/";
pub const AFTER: &str = "--after-update";

/// What's written down next to the newest version
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Newest {
    pub version: String,
    file: String,
    sha256: String,
    #[serde(default)]
    pub notes: Vec<String>,
}

/// For the interface
#[derive(Clone, Debug, Default, Serialize)]
pub struct State {
    /// Nothing, or one of: looking, newest, there, loading, problem
    pub status: &'static str,
    pub newest: Option<Newest>,
    pub problem: String,
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

pub fn is_newer(version: &str, than: &str) -> bool {
    matches!((numbers(version), numbers(than)), (Some(a), Some(b)) if a > b)
}

/// Closes it, no matter what happens in between
struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn new(handle: *mut core::ffi::c_void) -> Result<Self> {
        if handle.is_null() { return Err(windows::core::Error::from_thread().into()) }
        Ok(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn get(address: &str, most: usize) -> Result<Vec<u8>> {
    let (safe, rest) = match address.split_once("://") {
        Some(("https", rest)) => (true, rest),
        // Only to try it out, on this computer
        Some(("http", rest)) if rest.starts_with("127.0.0.1:") => (false, rest),
        _ => bail!("{address} isn't a safe address"),
    };
    let (host, path) = rest.split_once('/').context("That isn't an address")?;
    let (host, port) = match host.split_once(':') {
        Some((host, port)) => (host, port.parse()?),
        None => (host, if safe { 443 } else { 80 }),
    };
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Maksar"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10000, 10000, 15000, 30000)?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        let flags = if safe { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        // It goes on to where GitHub keeps its files, but never to an address without encryption
        let request = Handle::new(WinHttpOpenRequest(connection.0, w!("GET"), &HSTRING::from(format!("/{path}")), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut _ as _), &mut size, std::ptr::null_mut())?;
        ensure!(status == 200, "GitHub answers with {status}");
        let (mut all, mut part) = (vec![], vec![0u8; 1 << 16]);
        loop {
            let mut count = 0;
            WinHttpReadData(request.0, part.as_mut_ptr() as _, part.len() as u32, &mut count)?;
            if count == 0 { return Ok(all) }
            all.extend_from_slice(&part[..count as usize]);
            ensure!(all.len() <= most, "It's far too large");
        }
    }
}

fn sha256(data: &[u8]) -> Result<String> {
    let mut hash = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash).ok()? };
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn look(place: &str) -> Result<Newest> {
    let newest: Newest = serde_json::from_slice(&get(&format!("{place}update.json"), 100_000)?).context("The answer can't be read")?;
    ensure!(numbers(&newest.version).is_some() && newest.file.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)), "The answer can't be read");
    Ok(newest)
}

/// Asks a program which version it is, which also shows that it's able to run here
fn version_of(program: &Path) -> Result<String> {
    let mut child = Command::new(program).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > Duration::from_secs(20) {
            _ = child.kill();
            bail!("The new version doesn't start");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    Ok(String::from_utf8_lossy(&child.wait_with_output()?.stdout).trim().to_string())
}

fn beside(program: &Path, what: &str) -> PathBuf {
    program.with_extension(format!("{what}.exe"))
}

/// Gets the new version and starts it. This one has to close right after, the other one waits for that.
pub fn install(place: &str, newest: &Newest) -> Result<()> {
    let program = std::env::current_exe()?;
    let (new, old) = (beside(&program, "new"), beside(&program, "old"));
    let data = get(&format!("{place}{}", newest.file), 100 << 20)?;
    ensure!(sha256(&data)? == newest.sha256.to_lowercase(), "The download is damaged");
    std::fs::write(&new, &data).with_context(|| format!("It can't be written to {}", new.display()))?;
    let ready = version_of(&new).and_then(|version| {
        ensure!(version == newest.version, "The new version says that it's {version}");
        _ = std::fs::remove_file(&old);
        // Windows allows this while it's running, but not to delete it
        Ok(std::fs::rename(&program, &old)?)
    });
    if let Err(e) = ready {
        _ = std::fs::remove_file(&new);
        return Err(e);
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let after = args.iter().position(|a| a == AFTER);
    let args = args.iter().enumerate().filter(|(i, _)| after.is_none_or(|a| *i != a && *i != a + 1)).map(|(_, a)| a);
    let started = std::fs::rename(&new, &program).and_then(|_| Command::new(&program).args(args).arg(AFTER).arg(std::process::id().to_string()).spawn());
    if let Err(e) = started {
        // Everything is as it was
        _ = std::fs::remove_file(&program);
        _ = std::fs::rename(&old, &program);
        return Err(e.into());
    }
    Ok(())
}

/// The old version gives the devices and the volumes back first
pub fn wait_for(process: u32) {
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) {
            WaitForSingleObject(handle, 20000);
            _ = CloseHandle(handle);
        }
    }
}

pub fn clean_up() {
    if let Ok(program) = std::env::current_exe() {
        for what in ["old", "new"] { _ = std::fs::remove_file(beside(&program, what)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_numbers() {
        assert!(is_newer("0.1.10", "0.1.9") && is_newer("1.0.0", "0.9.9") && !is_newer("0.1.1", "0.1.1") && !is_newer("0.1.0", "0.1.1"));
        assert!(!is_newer("new", "0.1.1") && !is_newer("0.2", "0.1.1") && !is_newer("", "0.1.1"));
    }

    #[test]
    fn only_safe_addresses() {
        for address in ["http://github.com/x", "ftp://a/b", "file:///c:/x", "http://127.0.0.1.example.com:80/x"] {
            assert!(get(address, 10).unwrap_err().to_string().contains("safe"), "{address}");
        }
    }

    #[test]
    fn the_hash_is_right() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
