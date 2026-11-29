//! Zero-injection global hotkey watcher using Win32 `GetAsyncKeyState` polling.
//! Strictly runs on a `THREAD_PRIORITY_BELOW_NORMAL` background thread with 0 MB VRAM.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Map friendly hotkey name to Win32 Virtual-Key code (`None` disables the binding).
pub fn parse_hotkey_vk(name: &str) -> Option<i32> {
    let norm = name.trim().to_ascii_lowercase();
    match norm.as_str() {
        "" | "none" | "off" | "disabled" => None,
        "f8" => Some(0x77),
        "f9" => Some(0x78),
        "f10" => Some(0x79),
        "f11" => Some(0x7A),
        "f12" => Some(0x7B),
        "rightalt" | "ralt" => Some(0xA5),
        "leftalt" | "lalt" => Some(0xA4),
        "capslock" | "caps" => Some(0x14),
        "mouse4" | "xbutton1" => Some(0x05),
        "mouse5" | "xbutton2" => Some(0x06),
        "pause" => Some(0x13),
        _ => None,
    }
}

/// Shared lock-free hotkey virtual-key configuration updated live from UI/config commands.
#[derive(Debug)]
pub struct HotkeyConfigState {
    ptt_vk: AtomicI32,
    stop_vk: AtomicI32,
}

impl Default for HotkeyConfigState {
    fn default() -> Self {
        Self::new("F8", "F9")
    }
}

impl HotkeyConfigState {
    pub fn new(ptt_name: &str, stop_name: &str) -> Self {
        Self {
            ptt_vk: AtomicI32::new(parse_hotkey_vk(ptt_name).unwrap_or(0)),
            stop_vk: AtomicI32::new(parse_hotkey_vk(stop_name).unwrap_or(0)),
        }
    }

    pub fn update(&self, ptt_name: &str, stop_name: &str) {
        self.ptt_vk
            .store(parse_hotkey_vk(ptt_name).unwrap_or(0), Ordering::Relaxed);
        self.stop_vk
            .store(parse_hotkey_vk(stop_name).unwrap_or(0), Ordering::Relaxed);
    }
}

pub struct HotkeyMonitorHandle {
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
}

impl HotkeyMonitorHandle {
    pub fn start<F1, F2>(
        config: Arc<HotkeyConfigState>,
        on_ptt_change: F1,
        on_stop_pressed: F2,
    ) -> Result<Self, String>
    where
        F1: Fn(bool) + Send + 'static,
        F2: Fn() + Send + 'static,
    {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop_flag);

        let join_handle = std::thread::Builder::new()
            .name("jarvis-hotkey-poll".to_string())
            .spawn(move || {
                run_hotkey_loop(thread_stop, config, on_ptt_change, on_stop_pressed);
            })
            .map_err(|e| format!("spawn hotkey watcher failed: {e}"))?;

        Ok(Self {
            stop_flag,
            join_handle: Some(join_handle),
        })
    }
}

impl Drop for HotkeyMonitorHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(windows)]
fn is_vk_down(vk: i32) -> bool {
    if vk <= 0 {
        return false;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(vKey: i32) -> i16;
    }
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

#[cfg(windows)]
fn run_hotkey_loop<F1, F2>(
    stop_flag: Arc<AtomicBool>,
    config: Arc<HotkeyConfigState>,
    on_ptt_change: F1,
    on_stop_pressed: F2,
) where
    F1: Fn(bool),
    F2: Fn(),
{
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };

    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }

    let mut prev_ptt_down = false;
    let mut prev_stop_down = false;

    while !stop_flag.load(Ordering::Relaxed) {
        let ptt_vk = config.ptt_vk.load(Ordering::Relaxed);
        let ptt_down = is_vk_down(ptt_vk);
        if ptt_down != prev_ptt_down {
            prev_ptt_down = ptt_down;
            on_ptt_change(ptt_down);
        }

        let stop_vk = config.stop_vk.load(Ordering::Relaxed);
        let stop_down = is_vk_down(stop_vk);
        if stop_down && !prev_stop_down {
            on_stop_pressed();
        }
        prev_stop_down = stop_down;

        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(not(windows))]
fn run_hotkey_loop<F1, F2>(
    stop_flag: Arc<AtomicBool>,
    _config: Arc<HotkeyConfigState>,
    _on_ptt_change: F1,
    _on_stop_pressed: F2,
) where
    F1: Fn(bool),
    F2: Fn(),
{
    while !stop_flag.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_hotkey_labels_to_win32_vk() {
        assert_eq!(parse_hotkey_vk("F8"), Some(0x77));
        assert_eq!(parse_hotkey_vk("F9"), Some(0x78));
        assert_eq!(parse_hotkey_vk("RightAlt"), Some(0xA5));
        assert_eq!(parse_hotkey_vk("Mouse5"), Some(0x06));
        assert_eq!(parse_hotkey_vk("None"), None);
        assert_eq!(parse_hotkey_vk(""), None);
    }
}
