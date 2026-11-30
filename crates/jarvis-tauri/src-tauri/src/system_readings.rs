//! 系统读数（启动准备体检）：电源计划 / 供电方式 / 内存 / 磁盘 / 屏幕刷新率。
//! 全部走 Windows API 原生读取，不弹控制台窗、不依赖外部进程；
//! 任一项读不到就如实返回 skip，不在前端编数。

use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SystemReading {
    pub id: String,
    pub label: String,
    /// good | warn | fail | skip
    pub state: String,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 保存模型与语音母带的数据目录（与 jarvis-core 的 %LOCALAPPDATA%\GameJarvis 一致）。
fn data_dir_drive_root() -> Option<String> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let path = std::path::Path::new(&base).join("GameJarvis");
    // ancestors 最后一项是盘根，如 "C:\\"。
    let root = path.ancestors().last()?;
    let prefix = root.to_string_lossy().to_string();
    if prefix.len() == 3 && prefix.ends_with(':') {
        Some(prefix)
    } else {
        None
    }
}

/// 已知 Windows 内置电源方案 GUID（OEM 自定义方案按名称关键词兜底）。
const GUID_POWER_SAVER: &str = "a1841308-3541-4fab-bc81-f71556f20b4a";
const GUID_BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2a";
const GUID_HIGH_PERF: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
const GUID_ULTIMATE_PERF: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

/// 按 GUID + 名称关键词分类电源方案：返回 (显示名, 是否节能类)。
fn classify_power_plan(guid: &str, name: &str) -> (String, bool) {
    let guid = guid.to_lowercase();
    if guid == GUID_POWER_SAVER {
        return (name.to_string(), true);
    }
    if guid == GUID_BALANCED || guid == GUID_HIGH_PERF || guid == GUID_ULTIMATE_PERF {
        return (name.to_string(), false);
    }
    let lowered = name.to_lowercase();
    let power_saver =
        lowered.contains("节能") || lowered.contains("节电") || lowered.contains("省电");
    (name.to_string(), power_saver)
}

#[cfg(windows)]
fn windows_readings() -> Vec<SystemReading> {
    let mut out: Vec<SystemReading> = Vec::new();

    // ── 电源计划 ──
    out.push(power_plan_reading());

    // ── 供电方式 ──
    out.push(power_source_reading());

    // ── 内存 ──
    out.push(memory_reading());

    // ── 磁盘 ──
    out.push(disk_reading());

    // ── 屏幕 ──
    out.push(display_reading());

    out
}

#[cfg(windows)]
fn power_plan_reading() -> SystemReading {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::System::Power::{PowerGetActiveScheme, PowerReadFriendlyName};
    use windows_sys::core::GUID;

    let fail = SystemReading {
        id: "power_plan".into(),
        label: "电源计划".into(),
        state: "skip".into(),
        value: "未能读取".into(),
        detail: Some("请在 Windows 设置里确认电源计划不是节能模式".into()),
    };
    unsafe {
        let mut scheme: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(std::ptr::null_mut(), &mut scheme) != 0 || scheme.is_null() {
            return fail;
        }
        let guid = *scheme;
        CoTaskMemFree(scheme.cast());

        let mut size: u32 = 0;
        let ret = PowerReadFriendlyName(
            std::ptr::null_mut(),
            &guid,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut size,
        );
        if (ret != 0 && ret != 234) || size < 4 {
            return fail;
        }
        let mut buf = vec![0u16; (size as usize) / 2];
        if PowerReadFriendlyName(
            std::ptr::null_mut(),
            &guid,
            std::ptr::null(),
            std::ptr::null(),
            buf.as_mut_ptr().cast(),
            &mut size,
        ) != 0
        {
            return fail;
        }
        let name = String::from_utf16_lossy(&buf)
            .trim_end_matches('\0')
            .trim()
            .to_string();
        if name.is_empty() {
            return fail;
        }
        let guid_text = guid_text(&guid);
        let (display, power_saver) = classify_power_plan(&guid_text, &name);
        if power_saver {
            SystemReading {
                id: "power_plan".into(),
                label: "电源计划".into(),
                state: "warn".into(),
                value: format!("{display}（节能）"),
                detail: Some("节能模式会限频拖慢语音响应，建议切到平衡或高性能".into()),
            }
        } else {
            SystemReading {
                id: "power_plan".into(),
                label: "电源计划".into(),
                state: "good".into(),
                value: format!("{display}（适合游戏）"),
                detail: None,
            }
        }
    }
}

#[cfg(windows)]
fn power_source_reading() -> SystemReading {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    unsafe {
        let mut sps: SYSTEM_POWER_STATUS = std::mem::zeroed();
        if GetSystemPowerStatus(&mut sps) == 0 || sps.ACLineStatus == 255 {
            return SystemReading {
                id: "power_source".into(),
                label: "供电方式".into(),
                state: "skip".into(),
                value: "无法判断".into(),
                detail: None,
            };
        }
        if sps.ACLineStatus == 1 {
            SystemReading {
                id: "power_source".into(),
                label: "供电方式".into(),
                state: "good".into(),
                value: "交流电源".into(),
                detail: None,
            }
        } else {
            let percent = if sps.BatteryLifePercent != 255 && sps.BatteryLifePercent > 0 {
                format!(" · {}%", sps.BatteryLifePercent)
            } else {
                String::new()
            };
            SystemReading {
                id: "power_source".into(),
                label: "供电方式".into(),
                state: "warn".into(),
                value: format!("电池供电{percent}"),
                detail: Some("电池供电时系统可能限频，也更快没电，建议插电游玩".into()),
            }
        }
    }
}

#[cfg(windows)]
fn memory_reading() -> SystemReading {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut ms: MEMORYSTATUSEX = std::mem::zeroed();
        ms.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut ms) == 0 {
            return SystemReading {
                id: "memory".into(),
                label: "内存".into(),
                state: "skip".into(),
                value: "未能读取".into(),
                detail: None,
            };
        }
        let total_gb = ms.ullTotalPhys / (1024 * 1024 * 1024);
        let avail_gb = ms.ullAvailPhys / (1024 * 1024 * 1024);
        let tight = avail_gb < 4 && ms.ullTotalPhys >= (1024 * 1024 * 1024);
        SystemReading {
            id: "memory".into(),
            label: "内存".into(),
            state: if tight { "warn".into() } else { "good".into() },
            value: format!("{total_gb} GB（可用 {avail_gb} GB）"),
            detail: if tight {
                Some("当前可用内存偏少，游戏同时挂语音可能卡，建议关掉占内存的程序".into())
            } else {
                None
            },
        }
    }
}

#[cfg(windows)]
fn disk_reading() -> SystemReading {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let Some(root) = data_dir_drive_root() else {
        return SystemReading {
            id: "disk".into(),
            label: "磁盘空间".into(),
            state: "skip".into(),
            value: "未能定位数据盘".into(),
            detail: None,
        };
    };
    let root_utf16: Vec<u16> = root.encode_utf16().chain([0]).collect();
    unsafe {
        let mut free: u64 = 0;
        let mut total: u64 = 0;
        let mut total_free: u64 = 0;
        if GetDiskFreeSpaceExW(root_utf16.as_ptr(), &mut free, &mut total, &mut total_free) == 0 {
            return SystemReading {
                id: "disk".into(),
                label: "磁盘空间".into(),
                state: "skip".into(),
                value: "未能读取".into(),
                detail: None,
            };
        }
        let free_gb = free / (1024 * 1024 * 1024);
        let state = if free_gb < 2 {
            "fail"
        } else if free_gb < 10 {
            "warn"
        } else {
            "good"
        };
        let drive = root.trim_end_matches('\\');
        SystemReading {
            id: "disk".into(),
            label: "磁盘空间".into(),
            state: state.into(),
            value: format!("{drive} 盘剩余 {free_gb} GB"),
            detail: match state {
                "fail" => Some("数据盘快满了，语音模型可能下载不了，请先腾出空间".into()),
                "warn" => Some("剩余空间不多，下载大模型前注意清理".into()),
                _ => None,
            },
        }
    }
}

#[cfg(windows)]
fn display_reading() -> SystemReading {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
    };
    unsafe {
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut dm) == 0
            || dm.dmDisplayFrequency == 0
            || dm.dmDisplayFrequency == 1
        {
            return SystemReading {
                id: "display".into(),
                label: "屏幕与限帧".into(),
                state: "skip".into(),
                value: "未能读取刷新率".into(),
                detail: None,
            };
        }
        let hz = dm.dmDisplayFrequency;
        SystemReading {
            id: "display".into(),
            label: "屏幕与限帧".into(),
            state: "good".into(),
            value: format!("{hz} Hz 主屏"),
            detail: Some("游戏内帧率上限按喜好设置；高刷屏可以把上限调高换更顺滑的画面".into()),
        }
    }
}

#[cfg(windows)]
fn guid_text(g: &windows_sys::core::GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7],
    )
}

#[cfg(not(windows))]
fn windows_readings() -> Vec<SystemReading> {
    vec![]
}

#[tauri::command]
pub fn system_readings() -> Vec<SystemReading> {
    let mut readings = windows_readings();
    if readings.is_empty() {
        // 非 Windows 或全部失败：给出占位，前端按「未读取」显示。
        for (id, label) in [
            ("power_plan", "电源计划"),
            ("power_source", "供电方式"),
            ("memory", "内存"),
            ("disk", "磁盘空间"),
            ("display", "屏幕与限帧"),
        ] {
            readings.push(SystemReading {
                id: id.into(),
                label: label.into(),
                state: "skip".into(),
                value: "当前平台不支持".into(),
                detail: None,
            });
        }
    }
    readings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_builtin_power_plans() {
        let (name, saver) = classify_power_plan(GUID_HIGH_PERF, "高性能");
        assert_eq!(name, "高性能");
        assert!(!saver);
        let (_, saver) = classify_power_plan(GUID_POWER_SAVER, "节能");
        assert!(saver);
        let (_, saver) = classify_power_plan(GUID_BALANCED, "平衡");
        assert!(!saver);
        let (_, saver) = classify_power_plan(GUID_ULTIMATE_PERF, "卓越性能");
        assert!(!saver);
    }

    #[test]
    fn oem_plan_falls_back_to_name_keywords() {
        let (_, saver) =
            classify_power_plan("aabbccdd-1122-3344-5566-778899aabbcc", "Dell 节电方案");
        assert!(saver);
        let (_, saver) =
            classify_power_plan("aabbccdd-1122-3344-5566-778899aabbcc", "我的自定义高性能");
        assert!(!saver);
    }

    #[test]
    fn data_drive_root_starts_with_letter_and_backslash() {
        // 仅在设置了 LOCALAPPDATA 的机器上有意义；否则 None 也是合法结果。
        if let Some(root) = data_dir_drive_root() {
            let bytes = root.as_bytes();
            assert_eq!(bytes.len(), 3, "应为 `X:\\` 形式，实际：{root}");
            assert!(bytes[0].is_ascii_alphabetic());
            assert_eq!(&root[1..], ":\\");
        }
    }
}
