//! Desktop utility & entertainment plugin bridges (wttr.in, yt-dlp/mpv/BBDown/Kazumi, Everything/ShareX/Pot).
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fmt::Write as _,
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopPluginsConfig {
    pub enabled: bool,
    pub weather_enabled: bool,
    pub weather_city: String,
    pub pot_port: u16,
}

impl Default for DesktopPluginsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            weather_enabled: true,
            weather_city: String::new(),
            pot_port: 60828,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopPluginDetection {
    #[serde(default)]
    pub process_running: bool,
    pub id: String,
    pub name: String,
    pub available: bool,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopToolAction {
    SharexRecord,
    SharexGif,
    SharexRegion,
    OpenKazumi,
}

impl DesktopToolAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::SharexRecord => "ShareX 录屏",
            Self::SharexGif => "ShareX 录制 GIF",
            Self::SharexRegion => "ShareX 区域截图",
            Self::OpenKazumi => "打开 Kazumi 追番",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoPlatform {
    Auto,
    Bilibili,
    Youtube,
}

impl Default for VideoPlatform {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoDownloadTool {
    Auto,
    Bbdown,
    YtDlp,
}

impl Default for VideoDownloadTool {
    fn default() -> Self {
        Self::Auto
    }
}

pub const PLUGIN_OFFICIAL_URLS: [(&str, &str); 7] = [
    ("yt-dlp", "https://github.com/yt-dlp/yt-dlp/releases"),
    ("mpv", "https://github.com/mpv-player/mpv/releases"),
    ("bbdown", "https://github.com/nilaoda/BBDown/releases"),
    ("kazumi", "https://github.com/Predidit/Kazumi/releases"),
    ("everything", "https://www.voidtools.com/downloads/"),
    ("sharex", "https://github.com/ShareX/ShareX/releases"),
    ("pot", "https://github.com/pot-app/pot-desktop/releases"),
];

pub fn official_plugin_url(plugin_id: &str) -> Option<&'static str> {
    PLUGIN_OFFICIAL_URLS
        .iter()
        .find(|(id, _)| *id == plugin_id)
        .map(|(_, url)| *url)
}

/// 严格写死的 winget 白名单：键为前端插件标识，值为 winget 包 ID 列表。
/// 绝不接受任意外部包名或 shell 拼接，未知/注入 ID 一律返回 None。
const WINGET_PLUGIN_PACKAGES: [(&str, &[&str]); 8] = [
    ("video_play", &["yt-dlp.yt-dlp", "shinchiro.mpv"]),
    ("yt-dlp", &["yt-dlp.yt-dlp"]),
    ("mpv", &["shinchiro.mpv"]),
    ("bbdown", &["nilaoda.BBDown"]),
    ("kazumi", &["Predidit.Kazumi"]),
    ("everything", &["voidtools.Everything", "voidtools.Everything.Cli"]),
    ("sharex", &["ShareX.ShareX"]),
    ("pot", &["Pylogmon.pot"]),
];

pub fn winget_packages_for_plugin(plugin_id: &str) -> Option<&'static [&'static str]> {
    let key = plugin_id.trim().to_ascii_lowercase();
    WINGET_PLUGIN_PACKAGES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, pkgs)| *pkgs)
}

const WINGET_UNAVAILABLE_HINT: &str =
    "未检测到 Windows 应用安装器（winget），请点击右侧「手动下载」前往官网安装。";

fn winget_command() -> Command {
    let mut cmd = Command::new("winget");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// winget 一键安装：白名单校验 → 逐包 `winget install --exact`（180 秒单包上限，
/// 已安装/无需升级均视为成功），返回人话结果说明。
pub fn install_desktop_plugin_via_winget(plugin_id: &str, stage: impl Fn(&str)) -> Result<String, String> {
    let packages = winget_packages_for_plugin(plugin_id)
        .ok_or_else(|| "未知的插件，无法提供一键安装。".to_owned())?;
    stage("winget");
    let mut probe = winget_command().arg("--version")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|_| WINGET_UNAVAILABLE_HINT.to_owned())?;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        match probe.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            Ok(None) => {
                let _ = probe.kill();
                let _ = probe.wait();
                return Err("检查 WinGet 超过 8 秒".into());
            }
            _ => return Err(WINGET_UNAVAILABLE_HINT.into()),
        }
    }

    let mut installed = Vec::new();
    let mut already = Vec::new();
    for pkg in packages {
        stage(pkg);
        let mut child = winget_command()
            .args([
                "install",
                "--id",
                pkg,
                "--exact",
                "--source",
                "winget",
                "--accept-package-agreements",
                "--accept-source-agreements",
                "--disable-interactivity",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("启动 winget 失败：{e}"))?;
        let deadline = Instant::now() + Duration::from_secs(180);
        let outcome = loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let output = child
                        .wait_with_output()
                        .map_err(|e| format!("读取 winget 输出失败：{e}"))?;
                    break Ok((status, output));
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!(
                        "安装 {pkg} 超过 180 秒未完成，请稍后重试或点「手动 ↗」手动安装。"
                    ));
                }
                Err(e) => break Err(format!("winget 进程异常：{e}")),
            }
        };
        let (status, output) = outcome.map_err(|e| e)?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if status.success() {
            installed.push(*pkg);
        } else if text.contains("already installed")
            || text.contains("已安装")
            || text.contains("-1978335189")
        {
            already.push(*pkg);
        } else {
            return Err(format!(
                "安装 {pkg} 失败（winget 退出码 {:?}），可点「手动 ↗」前往官网安装。",
                status.code()
            ));
        }
    }

    if already.is_empty() {
        Ok(format!("安装完成：{}", installed.join("、")))
    } else {
        Ok(format!(
            "已就绪（{} 个新装，{} 个此前已装）。",
            installed.len(),
            already.len()
        ))
    }
}

fn find_exe_in_dirs(exe_name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in dirs {
        if !dir.is_absolute() || !dir.is_dir() {
            continue;
        }
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn collect_search_dirs(extra_patterns: &[&str]) -> Vec<PathBuf> {
    let lookup = |k: &str| std::env::var(k).ok();
    let mut dirs = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        for raw in std::env::split_paths(&path) {
            let expanded = super::expand_env_path(&raw, &lookup);
            if expanded.is_absolute() && expanded.is_dir() {
                dirs.push(expanded);
            }
        }
    }
    for pattern in extra_patterns {
        let expanded = super::expand_env_path(Path::new(pattern), &lookup);
        if expanded.is_absolute() && expanded.is_dir() {
            dirs.push(expanded);
        }
    }
    dirs
}

/// 各插件对应的 winget 便携包目录名令牌（小写匹配）。
fn winget_dir_tokens(plugin_id: &str) -> &'static [&'static str] {
    match plugin_id {
        "yt-dlp" => &["yt-dlp"],
        "mpv" => &["mpv"],
        "bbdown" => &["bbdown"],
        "kazumi" => &["kazumi"],
        "everything" => &["voidtools", "everything"],
        "sharex" => &["sharex"],
        "pot" => &["pot"],
        _ => &[],
    }
}

/// winget 便携包安装后 exe 位于 `%LOCALAPPDATA%\Microsoft\WinGet\Packages`
/// 的 `<包名>_<版本>` 子目录里，运行中进程的 PATH 不会自动刷新。这里在传入的
/// 目录（含 WinGet Packages 根）下做最多 3 层、仅限目录名命中插件令牌的
/// 定向扫描（毫秒级，不扫全盘），保证刚装完不重启即可检出。
fn find_exe_in_winget_packages_dirs(
    exe_name: &str,
    tokens: &[&str],
    dirs: &[PathBuf],
) -> Option<PathBuf> {
    if tokens.is_empty() {
        return None;
    }
    let exe_lower = exe_name.to_ascii_lowercase();
    for dir in dirs {
        if !dir.is_absolute() || !dir.is_dir() {
            continue;
        }
        let mut stack = vec![(dir.clone(), 0u8)];
        while let Some((cur, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&cur) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let name_lower = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.to_ascii_lowercase())
                    .unwrap_or_default();
                if path.is_file() && name_lower == exe_lower {
                    return Some(path);
                }
                if depth < 3
                    && path.is_dir()
                    && tokens.iter().any(|t| name_lower.contains(t))
                {
                    stack.push((path, depth + 1));
                }
            }
        }
    }
    None
}

// Only a known publisher may supply the AppsFolder target.
const KAZUMI_FAMILY: &str = "com.flutter.kazumi_wbnnev551gwxy";

fn kazumi_target(marker: &str) -> Option<String> {
    let id = marker.strip_prefix("msix:")?;
    (id == format!("{KAZUMI_FAMILY}!kazumi")).then(|| format!(r"shell:AppsFolder\{id}"))
}

fn local_unlinked(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return false;
        };
        let Prefix::Disk(letter) = prefix.kind() else {
            return false;
        };
        let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // Removable or fixed disk only. Reject mapped shares before probing files.
        if !matches!(
            unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) },
            2 | 3
        ) {
            return false;
        }
    }
    // Check parents first so a junction cannot redirect even the metadata probe.
    path.ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .all(|part| {
            let Ok(meta) = part.symlink_metadata() else {
                return false;
            };
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            }
            #[cfg(not(windows))]
            {
                !meta.is_symlink()
            }
        })
}

fn kazumi_package(packages: &Path) -> Option<String> {
    let dir = packages.join(KAZUMI_FAMILY);
    (local_unlinked(&dir) && dir.is_dir()).then(|| format!("msix:{KAZUMI_FAMILY}!kazumi"))
}

#[cfg(windows)]
mod uninstall {
    use super::*;
    use windows::{
        Win32::{Foundation::ERROR_SUCCESS, System::Registry::*},
        core::{PCWSTR, PWSTR, w},
    };

    // Never interpret registry strings as commands. Only take a directory and
    // append our own executable name (Everything's CLI lives beside the GUI).
    pub(super) fn candidate(raw: &str, icon: bool, key: &str) -> Option<(&'static str, PathBuf)> {
        let mut value = raw.trim();
        if icon
            && let Some((file, index)) = value.rsplit_once(',')
            && index.trim().parse::<i32>().is_ok()
        {
            value = file.trim();
        }
        if let Some(quoted) = value.strip_prefix('"') {
            value = quoted.strip_suffix('"')?;
        }
        let bytes = value.as_bytes();
        if bytes.len() < 4
            || !bytes[0].is_ascii_alphabetic()
            || &bytes[1..3] != b":\\"
            || value[3..].contains([':', '"', '/', '|', '<', '>', '*', '?'])
            || value.chars().any(char::is_control)
            || value.split('\\').any(|part| part.ends_with(['.', ' ']))
        {
            return None;
        }
        let path = Path::new(value);
        let dir = if icon { path.parent()? } else { path };
        let leaf = dir.file_name()?.to_str()?;
        for (id, exe) in [
            ("sharex", "ShareX.exe"),
            ("everything", "es.exe"),
            ("pot", "pot.exe"),
            ("kazumi", "kazumi.exe"),
            ("mpv", "mpv.exe"),
            ("yt-dlp", "yt-dlp.exe"),
            ("bbdown", "BBDown.exe"),
        ] {
            let matches = if icon {
                let name = path.file_name()?.to_str()?;
                name.eq_ignore_ascii_case(exe)
                    || (id == "everything" && name.eq_ignore_ascii_case("Everything.exe"))
            } else {
                leaf.eq_ignore_ascii_case(id)
                    || key
                        .split(['_', ' ', '.'])
                        .any(|token| token.eq_ignore_ascii_case(id))
            };
            if matches {
                return Some((id, dir.join(exe)));
            }
        }
        None
    }

    pub(super) fn probe(mut results: Vec<DesktopPluginDetection>) -> Vec<DesktopPluginDetection> {
        if results.iter().all(|row| row.available) {
            return results;
        }
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for root in [
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
                w!("Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
            ] {
                let mut handle = HKEY::default();
                if unsafe {
                    RegOpenKeyExW(hive, root, None, KEY_READ | KEY_WOW64_64KEY, &mut handle)
                } != ERROR_SUCCESS
                {
                    continue;
                }
                let mut name = [0u16; 256];
                let mut data = [0u16; 4096];
                for index in 0.. {
                    let mut len = name.len() as u32;
                    if unsafe {
                        RegEnumKeyExW(
                            handle,
                            index,
                            Some(PWSTR(name.as_mut_ptr())),
                            &mut len,
                            None,
                            None,
                            None,
                            None,
                        )
                    } != ERROR_SUCCESS
                    {
                        break;
                    }
                    let key = String::from_utf16_lossy(&name[..len as usize]);
                    for (field, icon) in [(w!("InstallLocation"), false), (w!("DisplayIcon"), true)]
                    {
                        let mut size = std::mem::size_of_val(&data) as u32;
                        if unsafe {
                            RegGetValueW(
                                handle,
                                PCWSTR(name.as_ptr()),
                                field,
                                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                                None,
                                Some(data.as_mut_ptr().cast()),
                                Some(&mut size),
                            )
                        } != ERROR_SUCCESS
                            || size < 2
                        {
                            continue;
                        }
                        let Ok(raw) = String::from_utf16(&data[..size as usize / 2 - 1]) else {
                            continue;
                        };
                        let Some((id, file)) = candidate(&raw, icon, &key) else {
                            continue;
                        };
                        if let Some(row) = results.iter_mut().find(|r| r.id == id && !r.available)
                            && local_unlinked(&file)
                            && file.is_file()
                        {
                            row.available = id != "pot";
                            row.path = Some(file.to_string_lossy().into_owned());
                        }
                    }
                }
                let _ = unsafe { RegCloseKey(handle) };
            }
        }
        results
    }
}

fn probe_pot_loopback(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

pub fn detect_desktop_plugins(pot_port: u16) -> Vec<DesktopPluginDetection> {
    let mut common_dirs = collect_search_dirs(&[
        "%LOCALAPPDATA%\\Microsoft\\WinGet\\Links",
        "%LOCALAPPDATA%\\Microsoft\\WinGet\\Packages",
        "%USERPROFILE%\\scoop\\shims",
        "%LOCALAPPDATA%\\Programs\\yt-dlp",
        "%LOCALAPPDATA%\\Programs\\mpv",
        "%ProgramFiles%\\mpv",
        "%LOCALAPPDATA%\\Programs\\BBDown",
        "%LOCALAPPDATA%\\Programs\\Kazumi",
        "%ProgramFiles%\\Kazumi",
        "%ProgramFiles%\\Everything",
        "%ProgramFiles(x86)%\\Everything",
        "%ProgramFiles%\\ShareX",
        "%ProgramFiles(x86)%\\ShareX",
        "%LOCALAPPDATA%\\Programs\\ShareX",
        "%LOCALAPPDATA%\\Programs\\pot",
        "%ProgramFiles%\\Pot",
    ]);

    if let Some(root) = std::env::var_os("LOCALAPPDATA") {
        common_dirs.push(PathBuf::from(root).join("Packages"));
    }
    let results = detect_desktop_plugins_in_dirs(&common_dirs, pot_port, probe_pot_loopback);
    #[cfg(windows)]
    let results = {
        let mut rows = uninstall::probe(results);
        if let Some(pot) = rows.iter_mut().find(|r| r.id == "pot" && !r.available) {
            pot.process_running = crate::watcher::enumerate_processes().iter()
                .any(|(_, name)| name.eq_ignore_ascii_case("pot.exe"));
        }
        rows
    };
    results
}

pub(crate) fn detect_desktop_plugins_in_dirs(
    dirs: &[PathBuf],
    pot_port: u16,
    pot_probe: impl FnOnce(u16) -> bool,
) -> Vec<DesktopPluginDetection> {
    // App data is not an executable search path. Never descend into an MSIX
    // package (or a lookalike) while scanning portable WinGet packages.
    let (packages, search): (Vec<_>, Vec<_>) = dirs.iter().cloned().partition(|dir| {
        dir.ends_with("Packages") && !dir.ends_with(Path::new("WinGet").join("Packages"))
    });
    let dirs = &search;
    let specs = [
        ("yt-dlp", "yt-dlp", "yt-dlp.exe"),
        ("mpv", "mpv", "mpv.exe"),
        ("bbdown", "BBDown", "BBDown.exe"),
        ("kazumi", "Kazumi", "kazumi.exe"),
        ("everything", "Everything (es)", "es.exe"),
        ("sharex", "ShareX", "ShareX.exe"),
    ];
    let mut out: Vec<DesktopPluginDetection> = specs
        .into_iter()
        .map(|(id, name, exe)| {
            let found = find_exe_in_dirs(exe, dirs)
                .or_else(|| find_exe_in_winget_packages_dirs(exe, winget_dir_tokens(id), dirs))
                .filter(|path| id != "kazumi" || local_unlinked(path))
                .map(|p| p.to_string_lossy().into_owned())
                .or_else(|| {
                    if id != "kazumi" {
                        return None;
                    }
                    packages.iter().find_map(|dir| kazumi_package(dir))
                });
            DesktopPluginDetection {
                id: id.into(),
                name: name.into(),
                process_running: false,
                available: found.is_some(),
                path: found,
            }
        })
        .collect();

    let pot_exe = find_exe_in_dirs("pot.exe", dirs)
        .or_else(|| find_exe_in_winget_packages_dirs("pot.exe", &["pot"], dirs));
    let pot_running = pot_probe(pot_port);
    out.push(DesktopPluginDetection {
        id: "pot".into(),
        name: "Pot".into(),
        process_running: false,
        available: pot_running,
        path: pot_exe
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| pot_running.then(|| format!("http://127.0.0.1:{pot_port}"))),
    });
    out
}

pub fn percent_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 3);
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn sanitize_city(city: &str) -> Result<String, &'static str> {
    let trimmed = city.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.chars().count() > 60
        || trimmed
            .chars()
            .any(|c| c.is_control() || "/\\?#&=;<>|$\"'`".contains(c))
    {
        return Err("invalid_weather_city");
    }
    Ok(trimmed.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeatherSummary {
    pub city: String,
    pub condition: String,
    pub temp_c: String,
    pub feels_like_c: String,
    pub high_c: String,
    pub low_c: String,
    pub rain_chance: u8,
}

impl WeatherSummary {
    pub fn format_zh(&self) -> String {
        let rain = if self.rain_chance >= 40 {
            format!("，降水概率 {}%（建议备伞）", self.rain_chance)
        } else {
            String::new()
        };
        format!(
            "{}当前 {} {}°C（体感 {}°C），今日 {}~{}°C{}。",
            self.city, self.condition, self.temp_c, self.feels_like_c, self.low_c, self.high_c, rain
        )
    }

    pub fn short_chime_hint(&self) -> String {
        if self.rain_chance >= 45 {
            format!("{}现在 {} {}°C，降水概率 {}%，出门记得带伞。", self.city, self.condition, self.temp_c, self.rain_chance)
        } else {
            format!("{}现在 {} {}°C（{}~{}°C）。", self.city, self.condition, self.temp_c, self.low_c, self.high_c)
        }
    }
}

pub fn parse_wttr_json(body: &str, requested_city: &str) -> Result<WeatherSummary, &'static str> {
    let v: Value = serde_json::from_str(body).map_err(|_| "weather_json_invalid")?;
    let current = v["current_condition"]
        .as_array()
        .and_then(|a| a.first())
        .ok_or("weather_missing_current")?;
    let temp_c = current["temp_C"].as_str().unwrap_or("?").to_owned();
    let feels_like_c = current["FeelsLikeC"].as_str().unwrap_or(&temp_c).to_owned();
    let condition = current["lang_zh"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|o| o["value"].as_str())
        .or_else(|| {
            current["weatherDesc"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|o| o["value"].as_str())
        })
        .unwrap_or("晴")
        .trim()
        .to_owned();

    let day = v["weather"].as_array().and_then(|a| a.first());
    let high_c = day.and_then(|d| d["maxtempC"].as_str()).unwrap_or(&temp_c).to_owned();
    let low_c = day.and_then(|d| d["mintempC"].as_str()).unwrap_or(&temp_c).to_owned();
    let rain_chance = day
        .and_then(|d| d["hourly"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|h| h["chanceofrain"].as_str()?.parse::<u8>().ok())
        .max()
        .unwrap_or(0);

    let area = v["nearest_area"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|a| a["areaName"].as_array())
        .and_then(|a| a.first())
        .and_then(|a| a["value"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let city = if !requested_city.trim().is_empty() {
        requested_city.trim().to_owned()
    } else {
        area.unwrap_or("本地").to_owned()
    };

    Ok(WeatherSummary {
        city,
        condition,
        temp_c,
        feels_like_c,
        high_c,
        low_c,
        rain_chance,
    })
}

const WEATHER_CACHE_TTL: Duration = Duration::from_secs(30 * 60);

fn weather_cache() -> &'static Mutex<Option<(String, Instant, WeatherSummary)>> {
    static CACHE: OnceLock<Mutex<Option<(String, Instant, WeatherSummary)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub fn get_cached_weather(city: &str) -> Option<WeatherSummary> {
    let key = city.trim().to_ascii_lowercase();
    let guard = weather_cache().lock().ok()?;
    let (cached_key, at, summary) = guard.as_ref()?;
    if *cached_key == key && at.elapsed() < WEATHER_CACHE_TTL {
        Some(summary.clone())
    } else {
        None
    }
}

pub fn store_weather_cache(city: &str, summary: WeatherSummary) {
    let key = city.trim().to_ascii_lowercase();
    if let Ok(mut guard) = weather_cache().lock() {
        *guard = Some((key, Instant::now(), summary));
    }
}

pub async fn fetch_weather(city: &str) -> Result<WeatherSummary, String> {
    let clean_city = sanitize_city(city).map_err(|_| "城市名称包含不支持的字符。".to_owned())?;
    if let Some(hit) = get_cached_weather(&clean_city) {
        return Ok(hit);
    }
    let url = if clean_city.is_empty() {
        "https://wttr.in/?format=j1&lang=zh".to_owned()
    } else {
        format!(
            "https://wttr.in/{}?format=j1&lang=zh",
            percent_encode_component(&clean_city)
        )
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .user_agent("GameMate/2.2")
        .build()
        .map_err(|_| "无法初始化天气查询客户端。".to_owned())?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|_| "天气服务连接超时，请稍后再试。".to_owned())?;
    if !resp.status().is_success() {
        return Err("天气服务暂时不可用。".to_owned());
    }
    let body = resp
        .text()
        .await
        .map_err(|_| "天气数据读取失败。".to_owned())?;
    let summary = parse_wttr_json(&body, &clean_city)
        .map_err(|_| "天气数据格式解析失败。".to_owned())?;
    store_weather_cache(&clean_city, summary.clone());
    Ok(summary)
}

pub fn validate_search_query(query: &str, limit: usize) -> Result<String, &'static str> {
    let trimmed = query.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > limit
        || trimmed.starts_with('-')
        || trimmed
            .chars()
            .any(|c| c.is_control() || ";|&<>`$".contains(c))
    {
        return Err("invalid_plugin_query");
    }
    Ok(trimmed.to_owned())
}

pub fn build_video_fallback_url(query: &str, platform: VideoPlatform) -> Result<String, &'static str> {
    let clean = validate_search_query(query, 120)?;
    let use_bili = match platform {
        VideoPlatform::Bilibili => true,
        VideoPlatform::Youtube => false,
        VideoPlatform::Auto => !clean.is_ascii(),
    };
    let encoded = percent_encode_component(&clean);
    if use_bili {
        Ok(format!("https://search.bilibili.com/all?keyword={encoded}"))
    } else {
        Ok(format!("https://www.youtube.com/results?search_query={encoded}"))
    }
}

pub fn validate_video_download_target(target: &str) -> Result<String, &'static str> {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 240
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || ";|&<>`$'\"".contains(c))
    {
        return Err("invalid_video_target");
    }
    if trimmed.starts_with("BV")
        && trimmed.len() == 12
        && trimmed[2..].bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Ok(format!("https://www.bilibili.com/video/{trimmed}"));
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return Err("invalid_video_target");
    };
    if parsed.scheme() != "https" {
        return Err("invalid_video_target");
    }
    let Some(host) = parsed.host_str() else {
        return Err("invalid_video_target");
    };
    let host_ok = matches!(
        host,
        "www.bilibili.com"
            | "bilibili.com"
            | "b23.tv"
            | "www.youtube.com"
            | "youtube.com"
            | "youtu.be"
    );
    if !host_ok {
        return Err("invalid_video_target");
    }
    Ok(parsed.to_string())
}

pub fn open_url_in_browser(url: &str) -> Result<(), &'static str> {
    shell_open(url)
}

fn shell_open(url: &str) -> Result<(), &'static str> {
    #[cfg(windows)]
    {
        use windows::{
            Win32::{Foundation::HWND, UI::Shell::ShellExecuteW, UI::WindowsAndMessaging::SW_SHOWNORMAL},
            core::{PCWSTR, w},
        };
        let wide: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
        let res = unsafe {
            ShellExecuteW(
                Some(HWND::default()),
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if res.0 as isize > 32 {
            Ok(())
        } else {
            Err("open_browser_failed")
        }
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Err("unsupported_platform")
    }
}

pub fn execute_video_search_play(
    query: &str,
    platform: VideoPlatform,
    pot_port: u16,
    valid: impl Fn()->bool,
) -> Result<String, String> {
    let check=|| if valid(){Ok(())}else{Err("游戏或会话已切换，已取消视频请求。".to_owned())};
    check()?;
    let clean = validate_search_query(query, 120)
        .map_err(|_| "视频搜索词包含不支持的字符。".to_owned())?;
    let detections = detect_desktop_plugins(pot_port);
    let ytdlp = detections
        .iter()
        .find(|d| d.id == "yt-dlp" && d.available)
        .and_then(|d| d.path.clone());
    let mpv = detections
        .iter()
        .find(|d| d.id == "mpv" && d.available)
        .and_then(|d| d.path.clone());

    if let (Some(ytdlp_exe), Some(mpv_exe)) = (ytdlp, mpv) {
        let target = if clean.starts_with("https://") {
            clean.clone()
        } else {
            let prefix = match platform {
                VideoPlatform::Youtube => "ytsearch1:",
                VideoPlatform::Bilibili | VideoPlatform::Auto => "bilisearch1:",
            };
            format!("{prefix}{clean}")
        };
        check()?;
        if let Ok(stream_url) = resolve_ytdlp_stream_url(&ytdlp_exe, &target) {
            check()?;
            if Command::new(&mpv_exe)
                .args(["--force-window=yes", "--title=GameMate 视频", &stream_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
            {
                return Ok(format!("已启动 mpv，等待播放器加载视频：{clean}"));
            }
        }
    }

    let fallback_url = build_video_fallback_url(&clean, platform)
        .map_err(|_| "无法构造安全的视频搜索链接。".to_owned())?;
    check()?;
    open_url_in_browser(&fallback_url)
        .map_err(|_| "无法打开浏览器播放视频。".to_owned())?;
    Ok(format!("已为你打开浏览器搜索视频：{clean}"))
}

fn resolve_ytdlp_stream_url(ytdlp_exe: &str, target: &str) -> Result<String, &'static str> {
    let mut child = Command::new(ytdlp_exe)
        .args(["--get-url", "--no-playlist", "-f", "best[height<=1080]/best", target])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "ytdlp_spawn_failed")?;

    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Err("ytdlp_failed");
                }
                let out = child.wait_with_output().map_err(|_| "ytdlp_read_failed")?;
                let text = String::from_utf8_lossy(&out.stdout);
                let first = text
                    .lines()
                    .map(str::trim)
                    .find(|l| l.starts_with("https://") || l.starts_with("http://"))
                    .ok_or("ytdlp_empty")?;
                return Ok(first.to_owned());
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("ytdlp_timeout");
            }
        }
    }
}

pub fn execute_video_download(
    target: &str,
    tool: VideoDownloadTool,
    pot_port: u16,
) -> Result<String, String> {
    let url = validate_video_download_target(target)
        .map_err(|_| "仅支持合法的 B 站/YouTube HTTPS 链接或 BV 号。".to_owned())?;
    let downloads = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .ok_or_else(|| "无法定位用户下载目录。".to_owned())?;
    let detections = detect_desktop_plugins(pot_port);
    let bbdown = detections
        .iter()
        .find(|d| d.id == "bbdown" && d.available)
        .and_then(|d| d.path.clone());
    let ytdlp = detections
        .iter()
        .find(|d| d.id == "yt-dlp" && d.available)
        .and_then(|d| d.path.clone());

    let is_bili = url.contains("bilibili.com") || url.contains("b23.tv");
    let chosen = match tool {
        VideoDownloadTool::Bbdown => bbdown.map(|p| ("BBDown", p)),
        VideoDownloadTool::YtDlp => ytdlp.map(|p| ("yt-dlp", p)),
        VideoDownloadTool::Auto => {
            if is_bili {
                bbdown.map(|p| ("BBDown", p)).or_else(|| ytdlp.map(|p| ("yt-dlp", p)))
            } else {
                ytdlp.map(|p| ("yt-dlp", p)).or_else(|| bbdown.map(|p| ("BBDown", p)))
            }
        }
    };
    let Some((name, exe)) = chosen else {
        return Err("本机尚未安装 BBDown 或 yt-dlp，可在「扩展与插件」查看官方下载链接。".to_owned());
    };
    let mut cmd = Command::new(&exe);
    if name == "BBDown" {
        cmd.args(["--work-dir", &downloads.to_string_lossy(), &url]);
    } else {
        cmd.args(["-P", &downloads.to_string_lossy(), "--no-playlist", &url]);
    }
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| format!("启动 {name} 下载失败。"))?;
    if status.success() {
        Ok(format!("已用 {name} 下载完成并保存到下载目录。"))
    } else {
        Err(format!("{name} 下载失败，请检查链接权限或登录态。"))
    }
}

pub fn execute_search_local_files(query: &str, pot_port: u16) -> Result<String, String> {
    let clean = validate_search_query(query, 120)
        .map_err(|_| "文件搜索词不合法（不能以 - 开头或包含控制字符）。".to_owned())?;
    let detections = detect_desktop_plugins(pot_port);
    let Some(es_exe) = detections
        .iter()
        .find(|d| d.id == "everything" && d.available)
        .and_then(|d| d.path.clone())
    else {
        return Ok("本机尚未安装 Everything 命令行 es.exe，可在扩展与插件里点官方链接安装。".to_owned());
    };
    let mut child = Command::new(&es_exe)
        .args(["-n", "8", "--", &clean])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "无法启动 es.exe 搜索本机文件。".to_owned())?;

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Ok("Everything 未能返回搜索结果，请确认 Everything 主程序已运行。".to_owned());
                }
                let out = child.wait_with_output().map_err(|_| "读取 es.exe 输出失败。".to_owned())?;
                let lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .take(8)
                    .map(ToOwned::to_owned)
                    .collect();
                if lines.is_empty() {
                    return Ok(format!("未找到匹配「{clean}」的本机文件。"));
                }
                return Ok(format!("找到以下文件：\n{}", lines.join("\n")));
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(40));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok("Everything 文件搜索超时。".to_owned());
            }
        }
    }
}

pub fn execute_trigger_desktop_tool(action: DesktopToolAction, pot_port: u16) -> Result<String, String> {
    let detections = detect_desktop_plugins(pot_port);
    match action {
        DesktopToolAction::SharexRecord
        | DesktopToolAction::SharexGif
        | DesktopToolAction::SharexRegion => {
            let Some(exe) = detections
                .iter()
                .find(|d| d.id == "sharex" && d.available)
                .and_then(|d| d.path.clone())
            else {
                return Err("本机尚未安装 ShareX，可在「扩展与插件」点官方链接安装。".to_owned());
            };
            let arg = match action {
                DesktopToolAction::SharexRecord => "-ScreenRecorder",
                DesktopToolAction::SharexGif => "-ScreenRecorderGIF",
                DesktopToolAction::SharexRegion => "-RectangleRegion",
                DesktopToolAction::OpenKazumi => unreachable!(),
            };
            Command::new(&exe)
                .arg(arg)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| "无法拉起 ShareX。".to_owned())?;
            Ok(format!("已触发 {}。", action.label()))
        }
        DesktopToolAction::OpenKazumi => {
            let Some(exe) = detections
                .iter()
                .find(|d| d.id == "kazumi" && d.available)
                .and_then(|d| d.path.clone())
            else {
                return Err("本机尚未安装 Kazumi，可在「扩展与插件」点官方链接安装。".to_owned());
            };
            if exe.starts_with("msix:") {
                let target = kazumi_target(&exe).ok_or("无效的 Kazumi 包标识。")?;
                shell_open(&target).map_err(|_| "无法启动 Kazumi。")?;
                return Ok("已启动 Kazumi。".to_owned());
            }
            Command::new(&exe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| "无法启动 Kazumi。".to_owned())?;
            Ok("已启动 Kazumi。".to_owned())
        }
    }
}

pub async fn execute_pot_translate(text: &str, pot_port: u16) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 1000 || trimmed.chars().any(char::is_control) {
        return "翻译文本长度需在 1 到 1000 字之间，且不能包含控制字符。".into();
    }
    if pot_port == 0 {
        return "Pot 本地端口配置无效。".into();
    }
    let url = format!("http://127.0.0.1:{pot_port}/");
    let Ok(client) = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(3)).build() else {
        return "无法初始化 Pot 翻译请求。".into();
    };
    let Ok(resp) = client.post(&url).body(trimmed.to_owned()).send().await else {
        return "请先打开本机 Pot 划词翻译软件。".into();
    };
    if !resp.status().is_success() {
        return "请先打开本机 Pot 划词翻译软件。".into();
    }
    match resp.text().await {
        Ok(body) if !body.trim().is_empty() => body.trim().to_owned(),
        _ => "Pot 已接收文本，请在 Pot 浮窗查看翻译结果。".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn kazumi_msix_detection_and_strict_launch_target() {
        let root = std::env::temp_dir().join(format!("gm-kazumi-{}", std::process::id()));
        let packages = root.join("Packages");
        fs::create_dir_all(packages.join(format!("{KAZUMI_FAMILY}.fake"))).unwrap();
        fs::write(
            packages
                .join(format!("{KAZUMI_FAMILY}.fake"))
                .join("kazumi.exe"),
            b"",
        )
        .unwrap();
        let detect = || {
            detect_desktop_plugins_in_dirs(std::slice::from_ref(&packages), 0, |_| false)
                .into_iter()
                .find(|r| r.id == "kazumi")
                .unwrap()
        };
        assert!(!detect().available);
        fs::create_dir(packages.join(KAZUMI_FAMILY)).unwrap();
        let row = detect();
        assert!(row.available);
        let marker = row.path.unwrap();
        assert_eq!(
            kazumi_target(&marker).unwrap(),
            r"shell:AppsFolder\com.flutter.kazumi_wbnnev551gwxy!kazumi"
        );
        for bad in [
            "msix:other!kazumi",
            "msix:com.flutter.kazumi_other!kazumi",
            &marker.replace("!kazumi", "!other"),
            &format!("{marker} & calc"),
            &format!("{marker}\0"),
            &format!("{marker}\\.."),
        ] {
            assert!(kazumi_target(bad).is_none());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn uninstall_candidates_are_app_specific_local_paths() {
        use uninstall::candidate;
        assert_eq!(
            candidate(r#""D:\My Tools\ShareX\ShareX.exe", -1"#, true, "").unwrap(),
            ("sharex", PathBuf::from(r"D:\My Tools\ShareX\ShareX.exe"))
        );
        assert_eq!(
            candidate(r"D:\Apps\Everything\Everything.exe,0", true, "")
                .unwrap()
                .1,
            PathBuf::from(r"D:\Apps\Everything\es.exe")
        );
        assert_eq!(candidate(r#""D:\Apps\Pot\""#, false, "").unwrap().0, "pot");
        for bad in [
            r"\\server\share\pot.exe",
            r"D:\Apps\..\pot.exe",
            r"D:\apps\other.exe",
            r"D:\Apps\pot.exe --x",
            r"D:\Apps\pot.exe,0 & calc",
            r"D:\Apps\pot.exe:pot.exe",
        ] {
            assert!(candidate(bad, true, "Pot").is_none());
        }
        assert!(candidate(r"D:\Apps\Spotify", false, "Spotify").is_none());
    }

    #[test]
    fn wttr_json_parse_cache_and_city_validation() {
        let sample = r#"{
          "current_condition": [{
            "temp_C": "18",
            "FeelsLikeC": "17",
            "lang_zh": [{"value": "多云"}],
            "weatherDesc": [{"value": "Partly cloudy"}]
          }],
          "nearest_area": [{"areaName": [{"value": "Shanghai"}]}],
          "weather": [{
            "maxtempC": "22",
            "mintempC": "12",
            "hourly": [{"chanceofrain": "10"}, {"chanceofrain": "65"}]
          }]
        }"#;
        let parsed = parse_wttr_json(sample, "").unwrap();
        assert_eq!(parsed.city, "Shanghai");
        assert_eq!(parsed.condition, "多云");
        assert_eq!(parsed.rain_chance, 65);
        assert!(parsed.format_zh().contains("建议备伞"));

        store_weather_cache("上海测试", parsed.clone());
        assert_eq!(get_cached_weather("上海测试"), Some(parsed));

        assert_eq!(sanitize_city("  北京  ").unwrap(), "北京");
        assert!(sanitize_city("北京;whoami").is_err());
        assert!(sanitize_city("北京/../../etc").is_err());
    }

    #[test]
    fn cancelled_video_does_not_start_a_player() {
        assert!(execute_video_search_play("fixture",VideoPlatform::Auto,0,|| false).unwrap_err().contains("取消"));
        assert!(execute_video_search_play("",VideoPlatform::Auto,0,|| true).is_err());
    }

    #[test]
    fn video_search_url_encoding_and_download_target_validation() {
        let bili = build_video_fallback_url("艾尔登法环 攻略", VideoPlatform::Auto).unwrap();
        assert!(bili.starts_with("https://search.bilibili.com/all?keyword="));
        assert!(!bili.contains(' '));

        let yt = build_video_fallback_url("Elden Ring boss", VideoPlatform::Youtube).unwrap();
        assert_eq!(yt, "https://www.youtube.com/results?search_query=Elden%20Ring%20boss");

        assert_eq!(
            validate_video_download_target("BV1xx411c7mD").unwrap(),
            "https://www.bilibili.com/video/BV1xx411c7mD"
        );
        assert!(validate_video_download_target("https://www.bilibili.com/video/BV1xx411c7mD").is_ok());
        assert!(validate_video_download_target("file:///C:/Windows/win.ini").is_err());
        assert!(validate_video_download_target("https://example.com/evil").is_err());
        assert!(validate_video_download_target("https://www.bilibili.com/video/BV1xx;calc").is_err());
    }

    #[test]
    fn pot_executable_does_not_imply_service_readiness() {
        let dir = std::env::temp_dir().join(format!("gm-pot-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("pot.exe"), b"").unwrap();
        let rows = detect_desktop_plugins_in_dirs(std::slice::from_ref(&dir), 60999, |port| {
            assert_eq!(port, 60999);
            false
        });
        let pot = rows.iter().find(|r| r.id == "pot").unwrap();
        assert!(pot.path.is_some() && !pot.available);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn search_query_rejects_flag_injection_and_detects_plugins_in_dir() {
        assert!(validate_search_query("-rf", 120).is_err());
        assert!(validate_search_query("test\nwhoami", 120).is_err());
        assert!(validate_search_query("hello|calc", 120).is_err());
        assert_eq!(validate_search_query("法环 存档", 120).unwrap(), "法环 存档");

        let dir = std::env::temp_dir().join(format!("gamemate-plugin-detect-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("es.exe"), b"").unwrap();
        fs::write(dir.join("ShareX.exe"), b"").unwrap();

        let det = detect_desktop_plugins_in_dirs(&[dir.clone()], 60828, |_| true);
        assert!(det.iter().find(|d| d.id == "everything").unwrap().available);
        assert!(det.iter().find(|d| d.id == "sharex").unwrap().available);
        assert!(det.iter().find(|d| d.id == "pot").unwrap().available);
        assert!(!det.iter().find(|d| d.id == "mpv").unwrap().available);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn winget_whitelist_covers_all_plugins_and_rejects_injection() {
        assert_eq!(
            winget_packages_for_plugin("video_play"),
            Some(&["yt-dlp.yt-dlp", "shinchiro.mpv"][..])
        );
        assert_eq!(winget_packages_for_plugin("bbdown"), Some(&["nilaoda.BBDown"][..]));
        assert_eq!(winget_packages_for_plugin("kazumi"), Some(&["Predidit.Kazumi"][..]));
        assert_eq!(
            winget_packages_for_plugin("everything"),
            Some(&["voidtools.Everything", "voidtools.Everything.Cli"][..])
        );
        assert_eq!(winget_packages_for_plugin("sharex"), Some(&["ShareX.ShareX"][..]));
        assert_eq!(winget_packages_for_plugin("pot"), Some(&["Pylogmon.pot"][..]));
        assert_eq!(winget_packages_for_plugin("yt-dlp"), Some(&["yt-dlp.yt-dlp"][..]));
        assert_eq!(winget_packages_for_plugin("mpv"), Some(&["shinchiro.mpv"][..]));
        assert_eq!(winget_packages_for_plugin("foo; calc"), None);
        assert_eq!(winget_packages_for_plugin("video_play; calc"), None);
        assert_eq!(winget_packages_for_plugin("../evil"), None);
        assert_eq!(winget_packages_for_plugin(""), None);
        assert_eq!(winget_packages_for_plugin("everything_cli"), None);
    }

    #[test]
    fn winget_packages_nested_dirs_detected_without_restart() {
        let root = std::env::temp_dir().join(format!("gamemate-winget-pkg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mpv_dir = root.join("shinchiro.mpv_2.0.0");
        fs::create_dir_all(&mpv_dir).unwrap();
        fs::write(mpv_dir.join("mpv.exe"), b"").unwrap();
        let es_dir = root.join("voidtools.Everything.Cli_1.0.0");
        fs::create_dir_all(&es_dir).unwrap();
        fs::write(es_dir.join("es.exe"), b"").unwrap();
        let bb_dir = root.join("nilaoda.BBDown_1.0.0");
        fs::create_dir_all(&bb_dir).unwrap();
        fs::write(bb_dir.join("BBDown.exe"), b"").unwrap();

        let det = detect_desktop_plugins_in_dirs(&[root.clone()], 60828, |_| false);
        assert!(det.iter().find(|d| d.id == "mpv").unwrap().available);
        assert!(det.iter().find(|d| d.id == "everything").unwrap().available);
        assert!(det.iter().find(|d| d.id == "bbdown").unwrap().available);
        assert!(!det.iter().find(|d| d.id == "sharex").unwrap().available);
        assert!(!det.iter().find(|d| d.id == "pot").unwrap().available);
        let _ = fs::remove_dir_all(&root);
    }
}
