//! Listens to a single program, without a driver or a cable: Windows hands out a copy of what it plays, together with what
//! the programs play which it has started.

use std::mem::{ManuallyDrop, size_of};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::BLOB;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{IUnknown, Interface, Ref, implement};

use crate::wasapi::Event;

/// It's up to us, Windows converts everything else
pub const RATE: u32 = 48000;

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Ready(Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Ready_Impl {
    fn ActivateCompleted(&self, _: Ref<'_, IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        _ = self.0.send(());
        Ok(())
    }
}

fn client(process: u32) -> Result<IAudioClient> {
    let mut about = Box::new(AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: process, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE },
        },
    });
    let blob = BLOB { cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32, pBlobData: &mut *about as *mut _ as *mut u8 };
    // It would try to free what it points to
    let variant = ManuallyDrop::new(Box::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 { Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 { vt: VT_BLOB, wReserved1: 0, wReserved2: 0, wReserved3: 0, Anonymous: PROPVARIANT_0_0_0 { blob } }) },
    }));
    let (ready, wait) = channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Ready(ready).into();
    unsafe {
        let doing = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&**variant), &handler)?;
        if wait.recv_timeout(Duration::from_secs(3)).is_err() {
            // Windows may still look at it later on, on a computer which is that busy
            std::mem::forget(about);
            bail!("Windows doesn't answer");
        }
        let (mut result, mut found) = (windows::core::HRESULT(0), None::<IUnknown>);
        doing.GetActivateResult(&mut result, &mut found)?;
        result.ok()?;
        Ok(found.context("Windows doesn't let us listen to this program")?.cast()?)
    }
}

/// Goes on until it's told to stop. It gets frames all of the time, silent ones as well.
pub fn listen(process: u32, stop: &AtomicBool, mut callback: impl FnMut(&mut [[f32; 2]])) -> Result<()> {
    unsafe {
        let client = client(process)?;
        let format = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, 0, &format, None)?;
        let event = Event(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        let service: IAudioCaptureClient = client.GetService()?;
        let mut own = Vec::with_capacity(RATE as usize / 10);
        client.Start()?;
        while !stop.load(Relaxed) {
            if WaitForSingleObject(event.0, 200) != WAIT_OBJECT_0 { continue }
            while service.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                service.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                own.clear();
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    own.resize(count as usize, [0.0; 2]);
                } else {
                    own.extend_from_slice(std::slice::from_raw_parts(data as *const [f32; 2], count as usize));
                }
                service.ReleaseBuffer(count)?;
                callback(&mut own);
            }
        }
        _ = client.Stop();
        Ok(())
    }
}
