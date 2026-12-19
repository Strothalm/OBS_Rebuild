//! Anwendungs-Audio (wie „Anwendungsaudioaufnahme“ in OBS): nur den Ton eines Programms
//! aufnehmen, z. B. Discord oder ein Spiel. Nutzt die Prozess-Loopback-Schnittstelle von Windows
//! (ab Windows 10 Build 20348 bzw. Windows 11).

use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Startet die Aufnahme für ein Programm (Prozessname, z. B. „Discord.exe“).
/// `push` bekommt Stereo-PCM mit 48 kHz. Fehler und Zustand landen in `status`.
pub fn start(exe: String, stop: Arc<AtomicBool>, status: Arc<Mutex<String>>, push: impl FnMut(&[f32]) + Send + 'static) {
    #[cfg(windows)]
    {
        std::thread::Builder::new().name("app-audio".into()).spawn(move || win::run(exe, stop, status, push)).ok();
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, stop, push);
        *status.lock() = "Anwendungs-Audio gibt es nur unter Windows".into();
    }
}

/// Programme mit Fenster (zur Auswahl), nach Name sortiert, ohne Doppelte.
pub fn list_programs() -> Vec<String> {
    let mut v: Vec<String> = crate::sources::list_windows()
        .into_iter()
        .filter_map(|c| match c.kind {
            crate::model::SourceKind::Window { process, .. } if !process.is_empty() => Some(process),
            _ => None,
        })
        .collect();
    v.sort_by_key(|p| p.to_lowercase());
    v.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    v
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::time::Duration;
    use windows::core::{implement, Interface, Ref, HRESULT};
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CoInitializeEx, BLOB, COINIT_MULTITHREADED};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::Win32::System::Variant::VT_BLOB;

    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct Done {
        tx: std::sync::mpsc::Sender<()>,
    }

    impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
        fn ActivateCompleted(&self, _op: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
            let _ = self.tx.send(());
            Ok(())
        }
    }

    /// Hauptprozess eines Programms (dessen Elternprozess nicht dasselbe Programm ist).
    fn find_root_pid(exe: &str) -> Option<u32> {
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
        let mut list: Vec<(u32, u32, String)> = vec![];
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap as isize == -1 {
                return None;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut e) != 0 {
                loop {
                    let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                    list.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..n])));
                    if Process32NextW(snap, &mut e) == 0 {
                        break;
                    }
                }
            }
            windows_sys::Win32::Foundation::CloseHandle(snap);
        }
        let same: Vec<&(u32, u32, String)> = list.iter().filter(|p| p.2.eq_ignore_ascii_case(exe)).collect();
        same.iter().find(|p| !same.iter().any(|q| q.0 == p.1)).or(same.first()).map(|p| p.0)
    }

    fn capture(pid: u32, stop: &AtomicBool, status: &Mutex<String>, push: &mut impl FnMut(&[f32])) -> Result<(), String> {
        unsafe {
            let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
                ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
                Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                    ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE },
                },
            };
            let mut pv = PROPVARIANT::default();
            {
                let inner = &mut *pv.Anonymous.Anonymous;
                inner.vt = VT_BLOB;
                inner.Anonymous.blob = BLOB { cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32, pBlobData: &mut params as *mut _ as *mut u8 };
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let handler: IActivateAudioInterfaceCompletionHandler = Done { tx }.into();
            let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&pv), &handler)
                .map_err(|e| format!("Anwendungs-Audio nicht verfügbar (braucht Windows 11): {e}"))?;
            rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "Windows antwortet nicht (Zeitüberschreitung)".to_string())?;
            let mut hr = HRESULT(0);
            let mut unk: Option<windows::core::IUnknown> = None;
            op.GetActivateResult(&mut hr, &mut unk).map_err(|e| e.to_string())?;
            hr.ok().map_err(|e| format!("Anwendungs-Audio abgelehnt: {e}"))?;
            let client: IAudioClient = unk.ok_or("Kein Audio-Client")?.cast().map_err(|e| e.to_string())?;
            // Prozess-Loopback kennt kein eigenes Format: wir wünschen 48 kHz Stereo Float.
            let fmt = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: 48_000, nAvgBytesPerSec: 48_000 * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, 2_000_000, 0, &fmt, None)
                .map_err(|e| format!("Audio-Client: {e}"))?;
            let event = CreateEventW(None, false, false, None).map_err(|e| e.to_string())?;
            client.SetEventHandle(event).map_err(|e| e.to_string())?;
            let cap: IAudioCaptureClient = client.GetService().map_err(|e| e.to_string())?;
            client.Start().map_err(|e| e.to_string())?;
            status.lock().clear();
            let mut silence = vec![];
            let result = loop {
                if stop.load(Ordering::Relaxed) {
                    break Ok(());
                }
                if WaitForSingleObject(event, 200) != WAIT_OBJECT_0 {
                    continue;
                }
                loop {
                    let n = match cap.GetNextPacketSize() {
                        Ok(n) => n,
                        Err(e) => return Err(format!("Ton-Verbindung beendet: {e}")),
                    };
                    if n == 0 {
                        break;
                    }
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    if let Err(e) = cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None) {
                        return Err(e.to_string());
                    }
                    if frames > 0 {
                        if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                            silence.resize(frames as usize * 2, 0.0f32);
                            push(&silence);
                        } else {
                            push(std::slice::from_raw_parts(data as *const f32, frames as usize * 2));
                        }
                    }
                    let _ = cap.ReleaseBuffer(frames);
                }
            };
            let _ = client.Stop();
            let _ = CloseHandle(event);
            result
        }
    }

    pub fn run(exe: String, stop: Arc<AtomicBool>, status: Arc<Mutex<String>>, mut push: impl FnMut(&[f32]) + Send + 'static) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        while !stop.load(Ordering::Relaxed) {
            match find_root_pid(&exe) {
                None => *status.lock() = format!("Warte auf „{exe}“ (Programm läuft nicht)"),
                Some(pid) => {
                    if let Err(e) = capture(pid, &stop, &status, &mut push) {
                        *status.lock() = e;
                    }
                }
            }
            // Programm beendet oder Fehler: nach kurzer Pause neu versuchen.
            for _ in 0..30 {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}
