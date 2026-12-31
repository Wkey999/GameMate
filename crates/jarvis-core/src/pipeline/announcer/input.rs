//! 桌面活跃与锁屏检测：`GetLastInputInfo` + 输入桌面句柄（锁屏时打开失败）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopInput {
    /// 距离最后一次键鼠输入的毫秒数。
    pub idle_ms: u64,
    /// 当前是否处于锁屏 / 安全桌面。
    pub locked: bool,
}

impl Default for DesktopInput {
    fn default() -> Self {
        Self {
            idle_ms: 60_000,
            locked: false,
        }
    }
}

impl DesktopInput {
    /// 持续活动（停顿不足 `idle_pause_ms`）为 true。
    pub fn user_active(&self, idle_pause_ms: i64) -> bool {
        (self.idle_ms as i64) < idle_pause_ms
    }
}

#[cfg(windows)]
pub fn probe() -> DesktopInput {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, DESKTOP_READOBJECTS, OpenInputDesktop};

    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: 标准 Win32 查询，结构体大小由 cbSize 声明。
    let idle_ms = unsafe {
        if GetLastInputInfo(&mut info) != 0 {
            GetTickCount().wrapping_sub(info.dwTime) as u64
        } else {
            60_000
        }
    };
    // SAFETY: 锁屏/安全桌面下 OpenInputDesktop 返回空句柄；成功时负责关闭。
    let locked = unsafe {
        let desk = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desk.is_null() {
            true
        } else {
            CloseDesktop(desk);
            false
        }
    };
    DesktopInput { idle_ms, locked }
}

#[cfg(not(windows))]
pub fn probe() -> DesktopInput {
    DesktopInput::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_threshold_matches_idle_pause() {
        let idle = DesktopInput { idle_ms: 4_999, locked: false };
        assert!(idle.user_active(5_000));
        let paused = DesktopInput { idle_ms: 5_000, locked: false };
        assert!(!paused.user_active(5_000));
    }
}
