//! The icon next to the clock. Closing the window doesn't stop the mixer, so there has to be something that shows it's on.

use std::sync::OnceLock;

use anyhow::Result;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const CLICKED: u32 = WM_APP + 1;
const OPEN: usize = 1;
const CLOSE: usize = 2;

pub enum Event {
    Open,
    Close,
    /// Windows shuts down, and doesn't wait for long
    End,
}

type Handler = Box<dyn Fn(Event) + Send + Sync>;
static HANDLER: OnceLock<Handler> = OnceLock::new();
/// Explorer tells everyone when it was started again, all of the icons are gone then
static RESTARTED: OnceLock<u32> = OnceLock::new();

/// Three faders, the same as in the window
fn picture() -> Vec<u8> {
    let mut pixels = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32i32 {
        for x in 0..32i32 {
            let corner = (x.min(31 - x), y.min(31 - y));
            let outside = corner.0 + corner.1 < 5 && (6 - corner.0).pow(2) + (6 - corner.1).pow(2) > 40;
            let fader = [(8, 20), (15, 11), (22, 16)].iter().find(|f| (f.0 - 2..=f.0 + 3).contains(&x));
            let [r, g, b, a] = match fader {
                _ if outside => [0, 0, 0, 0],
                Some(f) if (y - f.1).abs() <= 2 => [0x5f, 0xbc, 0xc1, 0xff],
                Some(f) if (6..26).contains(&y) && (x == f.0 || x == f.0 + 1) => [0x7b, 0x86, 0x82, 0xff],
                _ => [0x2b, 0x30, 0x2e, 0xff],
            };
            pixels.extend([b, g, r, a]);
        }
    }
    pixels
}

unsafe fn icon(window: HWND) -> Result<NOTIFYICONDATAW> {
    let mask = [0u8; 32 * 4];
    let icon = unsafe { CreateIcon(None, 32, 32, 1, 32, mask.as_ptr(), picture().as_ptr())? };
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: CLICKED, hIcon: icon, ..Default::default()
    };
    "Maksar".encode_utf16().enumerate().for_each(|(i, c)| data.szTip[i] = c);
    Ok(data)
}

extern "system" fn happened(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let tell = |event| if let Some(handler) = HANDLER.get() { handler(event) };
    unsafe {
        match message {
            CLICKED if l.0 as u32 == WM_LBUTTONUP => tell(Event::Open),
            CLICKED if l.0 as u32 == WM_RBUTTONUP => {
                if let Ok(menu) = CreatePopupMenu() {
                    _ = AppendMenuW(menu, MF_STRING, OPEN, w!("Open Maksar"));
                    _ = AppendMenuW(menu, MF_STRING, CLOSE, w!("Close Maksar"));
                    let mut at = POINT::default();
                    _ = GetCursorPos(&mut at);
                    // It wouldn't close by itself otherwise
                    _ = SetForegroundWindow(window);
                    let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, None, window, None);
                    _ = DestroyMenu(menu);
                    match chosen.0 as usize {
                        OPEN => tell(Event::Open),
                        CLOSE => tell(Event::Close),
                        _ => {}
                    }
                }
            }
            WM_ENDSESSION if w.0 != 0 => tell(Event::End),
            _ if RESTARTED.get() == Some(&message) => {
                if let Ok(data) = icon(window) { _ = Shell_NotifyIconW(NIM_ADD, &data) }
            }
            _ => return DefWindowProcW(window, message, w, l),
        }
    }
    LRESULT(0)
}

/// Explorer may take its time, and nothing has to wait for the icon
pub struct Tray(std::sync::mpsc::Receiver<isize>);

impl Tray {
    pub fn show(handler: impl Fn(Event) + Send + Sync + 'static) -> Self {
        _ = HANDLER.set(Box::new(handler));
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let make = || -> Result<HWND> {
                let instance = GetModuleHandleW(None)?;
                let class = WNDCLASSW { lpfnWndProc: Some(happened), hInstance: instance.into(), lpszClassName: w!("MaksarTray"), ..Default::default() };
                RegisterClassW(&class);
                _ = RESTARTED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
                let window = CreateWindowExW(WINDOW_EX_STYLE(0), w!("MaksarTray"), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(instance.into()), None)?;
                _ = Shell_NotifyIconW(NIM_ADD, &icon(window)?);
                Ok(window)
            };
            let window = make();
            _ = send.send(window.as_ref().map_or(0, |w| w.0 as isize));
            let mut message = MSG::default();
            while window.is_ok() && GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        });
        Self(receive)
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // The icon would stay there until somebody moves the mouse over it
        let window = self.0.recv_timeout(std::time::Duration::from_millis(200)).unwrap_or(0);
        let data = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: HWND(window as _), uID: 1, ..Default::default() };
        unsafe { _ = Shell_NotifyIconW(NIM_DELETE, &data) }
    }
}
