//! Zero-injection Windows Core Audio per-process audio ducking via `ISimpleAudioVolume`.

#[derive(Debug, Default)]
pub struct AudioDucker {
    active: Option<(u32, f32)>,
}

impl AudioDucker {
    pub fn duck_pid(&mut self, pid: u32, duck_percent: u8) -> Result<(), String> {
        #[cfg(windows)]
        {
            if let Some((prev_pid, _)) = self.active {
                if prev_pid != pid {
                    self.restore();
                }
            }
            let clamped = (duck_percent.min(80) as f32) / 100.0;
            let factor = (1.0 - clamped).clamp(0.15, 1.0);
            if let Some(orig) = set_pid_volume_scaled(pid, factor, self.active.map(|(_, v)| v))? {
                self.active = Some((pid, orig));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (pid, duck_percent);
            Ok(())
        }
    }

    pub fn restore(&mut self) {
        #[cfg(windows)]
        if let Some((pid, orig)) = self.active.take() {
            let _ = set_pid_volume_exact(pid, orig);
        }
    }
}

impl Drop for AudioDucker {
    fn drop(&mut self) {
        self.restore();
    }
}

#[cfg(windows)]
fn set_pid_volume_scaled(
    target_pid: u32,
    factor: f32,
    known_orig: Option<f32>,
) -> Result<Option<f32>, String> {
    with_pid_session_volume(target_pid, |vol| unsafe {
        let orig = match known_orig {
            Some(v) => v,
            None => vol.GetMasterVolume().map_err(|e| e.to_string())?,
        };
        let next = (orig * factor).clamp(0.0, 1.0);
        vol.SetMasterVolume(next, std::ptr::null())
            .map_err(|e| e.to_string())?;
        Ok(orig)
    })
}

#[cfg(windows)]
fn set_pid_volume_exact(target_pid: u32, volume: f32) -> Result<(), String> {
    let _ = with_pid_session_volume(target_pid, |vol| unsafe {
        vol.SetMasterVolume(volume.clamp(0.0, 1.0), std::ptr::null())
            .map_err(|e| e.to_string())
    })?;
    Ok(())
}

#[cfg(windows)]
fn with_pid_session_volume<R>(
    target_pid: u32,
    mut f: impl FnMut(&windows::Win32::Media::Audio::ISimpleAudioVolume) -> Result<R, String>,
) -> Result<Option<R>, String> {
    use windows::core::Interface;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    unsafe {
        let init_res = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = init_res.is_ok();
        if init_res.is_err() && init_res != RPC_E_CHANGED_MODE {
            return Err(format!("CoInitializeEx failed: {init_res:?}"));
        }

        let res = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;

            let mgr: IAudioSessionManager2 = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("Activate IAudioSessionManager2 failed: {e}"))?;

            let session_enum = mgr
                .GetSessionEnumerator()
                .map_err(|e| format!("GetSessionEnumerator failed: {e}"))?;
            let count = session_enum.GetCount().map_err(|e| e.to_string())?;

            for idx in 0..count {
                let Ok(ctrl) = session_enum.GetSession(idx) else {
                    continue;
                };
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(pid) = ctrl2.GetProcessId() else {
                    continue;
                };
                if pid == target_pid {
                    if let Ok(simple_vol) = ctrl.cast::<ISimpleAudioVolume>() {
                        return Ok(Some(f(&simple_vol)?));
                    }
                }
            }
            Ok(None)
        })();

        if should_uninit {
            CoUninitialize();
        }
        res
    }
}
