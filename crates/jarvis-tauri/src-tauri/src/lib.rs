#[cfg(all(test, target_env = "msvc"))]
#[link(name = "resource", kind = "static", modifiers = "-bundle")]
unsafe extern "C" {}

use jarvis_core::{CoreCommand, JarvisRuntime, SnapshotStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    Emitter, Manager, Theme,
    menu::{CheckMenuItem, Menu, MenuItem},
    tray::TrayIconBuilder,
    utils::{WindowEffect, config::WindowEffectsConfig},
};

mod custom_companion;
mod heybox_companion;
mod heybox_rpc;
#[cfg(windows)]
mod subtitle_composition;
mod subtitle_d2d;
mod subtitle_native;
mod system_readings;
#[cfg(windows)]
mod windows_notifications;

fn trusted_result_target(label: &str, url: &tauri::Url) -> bool {
    let packaged = (url.scheme() == "tauri" && url.host_str() == Some("localhost"))
        || (matches!(url.scheme(), "http" | "https") && url.host_str() == Some("tauri.localhost") && url.port().is_none());
    let development = cfg!(debug_assertions) && url.scheme() == "http"
        && url.host_str() == Some("127.0.0.1") && url.port() == Some(1420);
    label == "main" && (packaged || development)
}

fn trusted_result_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    let url = window.url().map_err(|_| "无法确认本机应用窗口。")?;
    if trusted_result_target(window.label(), &url) { Ok(()) }
    else { Err("帮手结果仅供本机应用主窗口使用。".into()) }
}

#[tauri::command]
async fn get_agent_task_output(window: tauri::WebviewWindow, state: tauri::State<'_, JarvisRuntime>, task_id: String) -> Result<Option<String>, String> {
    trusted_result_window(&window)?;
    Ok(state.agent_task_output(&task_id).await)
}

#[tauri::command]
async fn save_agent_task_to_desktop(window: tauri::WebviewWindow, state: tauri::State<'_, JarvisRuntime>, task_id: String) -> Result<String, String> {
    trusted_result_window(&window)?;
    state.save_agent_task_to_desktop(&task_id).await
}

#[tauri::command]
async fn open_agent_saved_file(window: tauri::WebviewWindow, state: tauri::State<'_, JarvisRuntime>, task_id: String) -> Result<(), String> {
    trusted_result_window(&window)?;
    state.open_agent_saved_file_with(&task_id, |path| {
        if open_external_link(&path.to_string_lossy()) { Ok(()) }
        else { Err("无法打开文件，请检查 Markdown 默认应用和文件是否仍存在。".into()) }
    }).await
}

#[tauri::command]
async fn pick_and_import_local_song_audio(window: tauri::Window) -> Result<Option<String>, String> {
    let owner = window_owner(&window)?;
    pick_and_import_local_song_audio_with_owner(owner).await
}

pub(crate) async fn pick_and_import_local_song_audio_with_owner(
    owner: usize,
) -> Result<Option<String>, String> {
    let picked = select_file_dialog_with_owner(
        owner,
        "选择本地歌曲（MP3 / WAV / FLAC / OGG）",
        "本地音频\0*.mp3;*.wav;*.flac;*.ogg\0\0",
    ).await?;
    let Some(path) = picked else { return Ok(None); };
    tauri::async_runtime::spawn_blocking(move || {
        jarvis_core::audio::import_local_song_audio_file(std::path::Path::new(&path)).map(Some)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn save_local_song_entry(
    state: tauri::State<'_, JarvisRuntime>,
    entry: jarvis_core::protocol::LocalSongUpsertRequest,
) -> Result<jarvis_core::protocol::LocalSongLibraryInfo, String> {
    let tone = state.handle_command(CoreCommand::GetSnapshotStatus).await?.persona_config.tone;
    tauri::async_runtime::spawn_blocking(move || jarvis_core::audio::upsert_local_song_entry(entry, &tone))
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn delete_local_song_entry(
    state: tauri::State<'_, JarvisRuntime>, song_id: String,
) -> Result<jarvis_core::protocol::LocalSongLibraryInfo, String> {
    let tone = state.handle_command(CoreCommand::GetSnapshotStatus).await?.persona_config.tone;
    tauri::async_runtime::spawn_blocking(move || jarvis_core::audio::delete_local_song_entry(&song_id, &tone))
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn inspect_musicdl_cache(state: tauri::State<'_, JarvisRuntime>) -> Result<jarvis_core::protocol::LocalSongLibraryInfo, String> {
    let tone = state.handle_command(CoreCommand::GetSnapshotStatus).await?.persona_config.tone;
    tauri::async_runtime::spawn_blocking(move || jarvis_core::audio::songs::inspect_musicdl_cache(&tone))
        .await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn delete_cached_musicdl_song(
    window: tauri::WebviewWindow,
    song_id: String,
    state: tauri::State<'_, JarvisRuntime>,
) -> Result<jarvis_core::protocol::LocalSongLibraryInfo, String> {
    trusted_result_window(&window).map_err(|_| "仅应用主窗口可删除缓存歌曲。".to_owned())?;
    delete_cached_musicdl_song_impl(&state, song_id).await
}

pub(crate) async fn delete_cached_musicdl_song_impl(
    state: &JarvisRuntime,
    song_id: String,
) -> Result<jarvis_core::protocol::LocalSongLibraryInfo, String> {
    let tone = state.handle_command(CoreCommand::GetSnapshotStatus).await?.persona_config.tone;
    tauri::async_runtime::spawn_blocking(move || jarvis_core::audio::songs::delete_cached_musicdl_song(&song_id, &tone))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn inspect_local_songs(state: tauri::State<'_, JarvisRuntime>) -> Result<jarvis_core::protocol::LocalSongLibraryInfo, String> {
    let tone = state.handle_command(CoreCommand::GetSnapshotStatus).await?.persona_config.tone;
    tauri::async_runtime::spawn_blocking(move || jarvis_core::audio::inspect_local_song_library(&tone))
        .await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn init_local_songs_template(state: tauri::State<'_, JarvisRuntime>) -> Result<jarvis_core::protocol::LocalSongLibraryInfo, String> {
    let tone = state.handle_command(CoreCommand::GetSnapshotStatus).await?.persona_config.tone;
    tauri::async_runtime::spawn_blocking(move || {
        jarvis_core::audio::ensure_default_song_dir_and_template()?;
        Ok(jarvis_core::audio::inspect_local_song_library(&tone))
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn open_local_songs_dir(state: tauri::State<'_, JarvisRuntime>) -> Result<String, String> {
    let info = inspect_local_songs(state).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = match info.active_dir {
            Some(dir) => std::path::PathBuf::from(dir),
            None => jarvis_core::audio::default_user_song_dir().ok_or("无法定位本地歌单目录")?,
        };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let dir = std::path::absolute(dir).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        {
            std::process::Command::new("explorer").arg(&dir).spawn().map_err(|e| e.to_string())?;
        }
        #[cfg(not(windows))]
        return Err("当前平台不支持打开歌单目录".to_string());
        #[cfg(windows)]
        Ok(dir.to_string_lossy().into_owned())
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn check_app_update(app: tauri::AppHandle) -> Result<jarvis_core::AppUpdateInfo, String> {
    let current = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || jarvis_core::check_github_release_update(&current))
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn open_release_page(url: String) -> Result<(), String> {
    if !jarvis_core::update::is_release_link(&url) {
        return Err("发布地址不属于 GameMate 官方仓库".into());
    }
    if open_external_link(&url) { Ok(()) } else { Err("无法打开 GitHub 发布页面".into()) }
}

fn open_external_link(url: &str) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let target: Vec<u16> = url.encode_utf16().chain([0]).collect();
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                [b'o' as u16, b'p' as u16, b'e' as u16, b'n' as u16, 0].as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        result as isize > 32
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        false
    }
}

#[tauri::command]
async fn open_news_article(
    url: String,
    state: tauri::State<'_, JarvisRuntime>,
) -> Result<(), String> {
    if !jarvis_core::brain::search::is_news_article_url(&url) {
        let is_returned_source = jarvis_core::brain::web_lookup::is_public_search_url(&url)
            && state
                .handle_command(CoreCommand::GetSnapshotStatus)
                .await
                .is_ok_and(|snapshot| {
                    snapshot
                        .recent_qa
                        .iter()
                        .any(|turn| turn.news_references.iter().any(|source| source.url == url))
                });
        if !is_returned_source {
            return Err("原文地址不在本次对话的资讯来源中。".to_string());
        }
    }
    if open_external_link(&url) {
        Ok(())
    } else {
        Err("无法在浏览器打开原文。".to_string())
    }
}

#[tauri::command]
fn open_elden_ring_in_steam() -> Result<(), &'static str> {
    if open_external_link("steam://rungameid/1245620") {
        Ok(())
    } else {
        Err("无法打开 Steam。请安装或登录 Steam 后，从游戏库启动《艾尔登法环》。")
    }
}

#[tauri::command]
fn open_mod_engine_download() -> Result<(), &'static str> {
    if open_external_link("https://github.com/soulsmods/ModEngine2/releases") {
        Ok(())
    } else {
        Err("无法打开 Mod Engine 2 发布页。")
    }
}

#[tauri::command]
fn open_elden_ring_mod_package() -> Result<(), &'static str> {
    let exe = std::env::current_exe().map_err(|_| "找不到 GameMate 所在的文件夹。")?;
    let name = "GameMate-EldenRing-Offline-Mod.zip";
    let dir = exe.parent().ok_or("找不到 GameMate 所在的文件夹。")?;
    // 便携版放 exe 同级，NSIS 安装版放 resources\。
    let candidates = [dir.join(name), dir.join("resources").join(name)];
    let Some(package) = candidates.iter().find(|p| p.is_file()) else {
        return Err("请获取 GameMate 发布包附带的法环离线伴随 Mod 压缩包。");
    };
    if open_external_link(&package.to_string_lossy()) {
        Ok(())
    } else {
        Err("请在 GameMate 所在的文件夹手动打开 Mod 压缩包。")
    }
}

/// 一键跳到各家 API Key 页面。用 provider 白名单而不是接收任意 URL，避免被当成任意链接跳板。
#[tauri::command]
fn open_api_key_page(provider: String) -> Result<(), String> {
    let url = match provider.as_str() {
        // DeepSeek：登录后直接落在「API keys」页
        "deepseek" => "https://platform.deepseek.com/api_keys",
        // 硅基流动：账号 → API 密钥（含免费 SenseVoice / 小模型额度）
        "siliconflow" => "https://cloud.siliconflow.cn/account/ak",
        // Fish Audio：控制台 → API 密钥（角色声线用）
        "bailian" => "https://bailian.console.aliyun.com/cn-beijing/model/settings/api-key",
        "fishaudio" => "https://fish.audio/zh-CN/app/api-keys/",
        other => return Err(format!("未知的服务商：{other}")),
    };
    if open_external_link(url) {
        Ok(())
    } else {
        Err("无法打开浏览器，请手动访问服务商官网。".to_string())
    }
}

#[derive(serde::Serialize)]
pub struct TelemetryPrep {
    pub launcher_path: String,
    pub notice: String,
}

#[derive(serde::Serialize, Clone)]
struct ModelDownloadFinished {
    ok: bool,
    message: String,
}

/// 统一事件出口：桥接态改道到 NDJSON 事件流，桌面/受管 v1 走 Tauri 事件。
fn emit_shell_event<T: serde::Serialize>(app: &tauri::AppHandle, event: &str, payload: T) {
    let Ok(value) = serde_json::to_value(payload) else {
        return;
    };
    if heybox_rpc::is_bridge_mode() {
        heybox_rpc::emit_bridge_event(event, value);
    } else {
        let _ = app.emit(event, value);
    }
}

/// 首启模型下载（P0-4）：立即返回，进度通过 `model-download-progress` 事件推送，前端不轮询。
#[tauri::command]
fn start_model_download(app: tauri::AppHandle) -> Result<(), String> {
    let progress_app = app.clone();
    let done_app = app.clone();
    jarvis_core::start_model_download(
        move |progress| {
            emit_shell_event(&progress_app, "model-download-progress", progress);
        },
        move |result| {
            let payload = match result {
                Ok(message) => ModelDownloadFinished { ok: true, message },
                Err(message) => ModelDownloadFinished { ok: false, message },
            };
            emit_shell_event(&done_app, "model-download-finished", payload);
        },
    )
}

#[tauri::command]
fn pause_model_download() {
    jarvis_core::pause_model_download();
}

#[tauri::command]
fn model_download_active() -> bool {
    jarvis_core::model_download_running()
}

/// 离线导入：选 `model.int8.onnx`、含两文件的目录内任意文件、或 `sensevoice-model.zip`。
#[tauri::command]
async fn pick_and_import_model(window: tauri::Window) -> Result<Option<String>, String> {
    let owner = window_owner(&window)?;
    pick_and_import_model_with_owner(owner).await
}

pub(crate) async fn pick_and_import_model_with_owner(owner: usize) -> Result<Option<String>, String> {
    let picked = select_file_dialog_with_owner(
        owner,
        "选择语音模型（model.int8.onnx 或 sensevoice-model.zip）",
        "语音模型\0model.int8.onnx;*.zip\0所有文件\0*.*\0\0",
    )
    .await?;
    let Some(path) = picked else {
        return Ok(None);
    };
    jarvis_core::import_local_model(std::path::Path::new(&path)).map(Some)
}

/// 取窗口 HWND 作为原生对话框 owner；桥接态无窗口时传 0（NULL parent）。
fn window_owner(window: &tauri::Window) -> Result<usize, String> {
    #[cfg(windows)]
    {
        window.hwnd().map(|hwnd| hwnd.0 as usize).map_err(|_| "窗口不可用".to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        Ok(0)
    }
}

/// 通用单文件选择器（windows-sys GetOpenFileNameW）。
#[tauri::command]
async fn pick_directory_dialog(window: tauri::Window) -> Result<Option<String>, String> {
    let owner = window_owner(&window)?;
    pick_directory_dialog_with_owner(owner).await
}

pub(crate) async fn pick_directory_dialog_with_owner(owner: usize) -> Result<Option<String>, String> {
    #[cfg(not(windows))]
    {
        let _ = owner;
        Err("请手动输入目录。".into())
    }
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(move || {
            use windows::Win32::{
                Foundation::{ERROR_CANCELLED, HWND},
                System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
                    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED},
                UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM,
                    FOS_NOCHANGEDIR, FOS_PICKFOLDERS, SIGDN_FILESYSPATH},
            };
            // Own the STA for the duration of the dialog and release COM objects first.
            unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|_| "无法初始化选择器")?;
                let result = (|| -> windows::core::Result<Option<String>> {
                    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
                    dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)?;
                    if let Err(err) = dialog.Show(Some(HWND(owner as _))) {
                        if err.code() == ERROR_CANCELLED.to_hresult() {
                            return Ok(None);
                        }
                        return Err(err);
                    }
                    let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
                    let value = path.to_string();
                    CoTaskMemFree(Some(path.0.cast()));
                    Ok(Some(value?))
                })();
                CoUninitialize();
                result.map_err(|_| "无法选择目录，请手动输入。".to_string())
            }
        }).await.map_err(|_| "无法打开目录选择器")?
    }
}

#[cfg(windows)]
async fn select_file_dialog_with_owner(
    owner: usize,
    title: &str,
    filter: &str,
) -> Result<Option<String>, String> {
    let title: String = title.to_string();
    let filter: String = filter.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        use windows_sys::Win32::UI::Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
            OFN_PATHMUSTEXIST, OPENFILENAMEW,
        };
        let title_w: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let filter_w: Vec<u16> = filter.encode_utf16().collect();
        let mut path = vec![0u16; 32_768];
        let mut picker = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner as _,
            lpstrFilter: filter_w.as_ptr(),
            lpstrFile: path.as_mut_ptr(),
            nMaxFile: path.len() as u32,
            lpstrTitle: title_w.as_ptr(),
            Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            ..Default::default()
        };
        if unsafe { GetOpenFileNameW(&mut picker) } == 0 {
            return if unsafe { CommDlgExtendedError() } == 0 {
                Ok(None)
            } else {
                Err("无法打开文件选择器。".to_string())
            };
        }
        let end = path
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(path.len());
        Ok(Some(String::from_utf16_lossy(&path[..end])))
    })
    .await
    .map_err(|_| "无法打开文件选择器。".to_string())?
}

#[cfg(not(windows))]
async fn select_file_dialog_with_owner(
    _owner: usize,
    _title: &str,
    _filter: &str,
) -> Result<Option<String>, String> {
    Err("请在 Windows 桌面版选择文件。".to_string())
}

fn exe_dir() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|_| "找不到 GameMate 所在的文件夹。".to_string())?;
    exe.parent()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| "找不到 GameMate 所在的文件夹。".to_string())
}

/// 在盘符根目录找用户自己解压的 `ModEngine-*`（只查一层，几十毫秒级）。
/// 覆盖「用户从官网下了解压到 D:\ 但没告诉过我们」这种最常见的情况，避免重复下一份。
fn scan_drive_roots_for_mod_engine() -> Option<std::path::PathBuf> {
    for letter in b'C'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if !name.starts_with("modengine") {
                continue;
            }
            let launcher = entry.path().join("launchmod_eldenring.bat");
            if launcher.is_file() {
                return Some(launcher);
            }
        }
    }
    None
}

/// 在候选目录里找法环离线启动脚本（用户已配置的优先）。
fn find_mod_launcher(configured: &str) -> Option<std::path::PathBuf> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        candidates.push(std::path::PathBuf::from(trimmed));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            std::path::PathBuf::from(local).join("GameJarvis/modengine/launchmod_eldenring.bat"),
        );
    }
    if let Ok(dir) = exe_dir() {
        candidates.push(dir.join("modengine/launchmod_eldenring.bat"));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .or_else(scan_drive_roots_for_mod_engine)
}

/// 在 toml 的 `external_dlls` 数组末尾追加一行，保留其余内容与注释。
fn ensure_external_dll(toml_text: &str, dll: &str) -> String {
    if toml_text.contains(dll) {
        return toml_text.to_string();
    }
    let Some(key_pos) = toml_text.find("external_dlls") else {
        // 没有该字段：追加到文件末尾，Mod Engine 2 会按 TOML 顶层键解析。
        let mut out = toml_text.trim_end().to_string();
        out.push_str(&format!("\nexternal_dlls = [\"{dll}\"]\n"));
        return out;
    };
    let Some(open_rel) = toml_text[key_pos..].find('[') else {
        return toml_text.to_string();
    };
    let open = key_pos + open_rel;
    let Some(close_rel) = toml_text[open..].find(']') else {
        return toml_text.to_string();
    };
    let close = open + close_rel;
    let body = &toml_text[open + 1..close];
    let trailing_comma = if body.trim().is_empty() || body.trim_end().ends_with(',') {
        ""
    } else {
        ","
    };
    // 缩进跟随上一行，保持文件观感一致。
    let indent = toml_text[..key_pos]
        .rsplit('\n')
        .next()
        .map(|line| {
            line.chars()
                .take_while(|c| c.is_whitespace())
                .collect::<String>()
        })
        .unwrap_or_default();
    format!(
        "{}{}{} \"{dll}\",\n{}{}",
        &toml_text[..close],
        body,
        trailing_comma,
        indent,
        &toml_text[close..]
    )
}

/// 随包遥测 DLL：便携版放 exe 同级，NSIS 安装版放 resources\。
fn find_telemetry_dll(dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let dll_name = "gamemate_er_telemetry.dll";
    [dir.join(dll_name), dir.join("resources").join(dll_name)]
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| "安装包里的遥测组件缺失，请重新安装 GameMate。".to_string())
}

/// 把 DLL 放进 Mod 目录并注册到 config_eldenring.toml，返回是否改写过配置。
fn apply_telemetry(
    launcher: &std::path::Path,
    dll_source: &std::path::Path,
) -> Result<bool, String> {
    let dll_name = "gamemate_er_telemetry.dll";
    let mod_dir = launcher
        .parent()
        .ok_or_else(|| "启动脚本文档路径异常。".to_string())?
        .to_path_buf();

    let dll_target = mod_dir.join(dll_name);
    let same_size = std::fs::metadata(&dll_target).map(|m| m.len()).unwrap_or(0)
        == std::fs::metadata(dll_source).map(|m| m.len()).unwrap_or(1);
    if !dll_target.is_file() || !same_size {
        std::fs::copy(dll_source, &dll_target)
            .map_err(|e| format!("无法把遥测组件放进 Mod 目录：{e}"))?;
    }

    let config_path = mod_dir.join("config_eldenring.toml");
    let mut patched = false;
    if config_path.is_file() {
        let raw = std::fs::read_to_string(&config_path)
            .map_err(|e| format!("无法读取 config_eldenring.toml：{e}"))?;
        let next = ensure_external_dll(&raw, dll_name);
        if next != raw {
            std::fs::write(&config_path, next)
                .map_err(|e| format!("无法写入 config_eldenring.toml：{e}"))?;
            patched = true;
        }
    } else {
        std::fs::write(
            &config_path,
            format!("[modengine]\nexternal_dlls = [\"{dll_name}\"]\n"),
        )
        .map_err(|e| format!("无法创建 config_eldenring.toml：{e}"))?;
        patched = true;
    }
    Ok(patched)
}

fn telemetry_notice(patched: bool) -> String {
    if patched {
        "遥测组件已注册到 config_eldenring.toml。进入游戏后主台显示绿色「实时遥测」即接通。仅限离线单机，联机请用 Steam 正常启动。"
            .to_string()
    } else {
        "遥测组件已就位（配置里原本就有），可以直接离线启动。仅限离线单机，联机请用 Steam 正常启动。"
            .to_string()
    }
}

/// 只做 DLL 落位与配置补丁，不下载、不启动游戏。用户自己装好 Mod Engine 2 时走这条。
#[tauri::command]
fn prepare_elden_ring_telemetry(
    configured_launcher: Option<String>,
) -> Result<TelemetryPrep, String> {
    let dll_source = find_telemetry_dll(&exe_dir()?)?;
    let launcher = find_mod_launcher(configured_launcher.as_deref().unwrap_or("")).ok_or_else(|| {
        "还没有找到法环离线启动脚本。点「一键配置」会自动装好 Mod Engine 2，或手动选择 launchmod_eldenring.bat。".to_string()
    })?;
    let patched = apply_telemetry(&launcher, &dll_source)?;
    Ok(TelemetryPrep {
        launcher_path: launcher.to_string_lossy().to_string(),
        notice: telemetry_notice(patched),
    })
}

/// Mod Engine 2 发布包（soulsmods 官方 release-2.1.0，24.3 KiB 级配置 + 6 MB 二进制）。
/// 体积与哈希在下载端强校验，避免被中间人替换成别的二进制。
const MOD_ENGINE_ZIP: &str = "ModEngine-2.1.0.0-win64.zip";
const MOD_ENGINE_SIZE: u64 = 6_313_501;
const MOD_ENGINE_SHA256: &str = "8a5952453a8e3851247ed6a9dd8926ca638cf6135aa96c90298b63f15d8900ef";
/// 官方直连优先，其次两个 GitHub 加速镜像（国内网络常见）。
const MOD_ENGINE_URLS: [&str; 3] = [
    "https://github.com/soulsmods/ModEngine2/releases/download/release-2.1.0/ModEngine-2.1.0.0-win64.zip",
    "https://gh-proxy.com/https://github.com/soulsmods/ModEngine2/releases/download/release-2.1.0/ModEngine-2.1.0.0-win64.zip",
    "https://ghproxy.net/https://github.com/soulsmods/ModEngine2/releases/download/release-2.1.0/ModEngine-2.1.0.0-win64.zip",
];

#[derive(serde::Serialize, Clone)]
struct CompanionProgress {
    stage: &'static str,
    message: String,
    received: u64,
    total: u64,
}

/// 一键安装目录，与 `find_mod_launcher` 的候选路径保持一致。
fn mod_engine_install_dir() -> Result<std::path::PathBuf, String> {
    let local = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| "无法定位 LocalAppData 目录。".to_string())?;
    Ok(std::path::PathBuf::from(local)
        .join("GameJarvis")
        .join("modengine"))
}

fn fetch_mod_engine(
    on_progress: &mut impl FnMut(&'static str, String, u64, u64),
) -> Result<std::path::PathBuf, String> {
    let cache = mod_engine_install_dir()?.with_file_name("modengine-cache");
    std::fs::create_dir_all(&cache).map_err(|e| format!("无法创建下载缓存目录：{e}"))?;
    let zip = cache.join(MOD_ENGINE_ZIP);

    // 上次成功下载过的包直接复用（重装/修复时省一次 6 MB 流量）。
    if zip.is_file() {
        if jarvis_core::archive::sha256_file(&zip).is_ok_and(|hash| hash == MOD_ENGINE_SHA256) {
            return Ok(zip);
        }
        let _ = std::fs::remove_file(&zip);
    }

    let part = cache.join(format!("{MOD_ENGINE_ZIP}.part"));
    let mut last_error = String::new();
    for url in MOD_ENGINE_URLS {
        let _ = std::fs::remove_file(&part);
        let mut last_emit = std::time::Instant::now();
        let outcome =
            jarvis_core::brain::http::winhttp_get_to_file(url, &part, 0, |received, total| {
                if last_emit.elapsed() >= std::time::Duration::from_millis(200) {
                    let total = total.max(MOD_ENGINE_SIZE);
                    on_progress(
                        "downloading",
                        format!(
                            "正在下载 Mod Engine 2 · {:.1} / {:.1} MB",
                            received as f64 / 1_048_576.0,
                            total as f64 / 1_048_576.0
                        ),
                        received,
                        total,
                    );
                    last_emit = std::time::Instant::now();
                }
                true
            });

        if let Err(error) = outcome {
            last_error = error;
            continue;
        }
        let size = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if size != MOD_ENGINE_SIZE {
            last_error = format!("下载不完整（{size} / {MOD_ENGINE_SIZE} 字节）");
            continue;
        }
        match jarvis_core::archive::sha256_file(&part) {
            Ok(hash) if hash == MOD_ENGINE_SHA256 => {}
            Ok(_) => {
                last_error = "下载到的文件校验失败，已丢弃".to_string();
                continue;
            }
            Err(error) => {
                last_error = error;
                continue;
            }
        }
        std::fs::rename(&part, &zip).map_err(|e| format!("无法保存下载文件：{e}"))?;
        return Ok(zip);
    }

    Err(format!(
        "Mod Engine 2 下载失败：{last_error}。请检查网络后重试，或点「手动安装」自己下载压缩包。"
    ))
}

/// 一键装齐法环离线伴随的完整流程（与 GUI 无关，CLI 诊断也走这里）。
///
/// `on_progress(stage, message, received, total)` 上报阶段与下载字节数。
pub fn install_companion(
    configured: Option<String>,
    on_progress: &mut impl FnMut(&'static str, String, u64, u64),
) -> Result<TelemetryPrep, String> {
    let dll_source = find_telemetry_dll(&exe_dir()?)?;

    // 用户机器上已经有 Mod Engine 2（自己解压过 / 之前装过）：不重下，只补配置。
    on_progress("checking", "正在检查 Mod Engine 2…".to_string(), 0, 0);
    if let Some(launcher) = find_mod_launcher(configured.as_deref().unwrap_or("")) {
        on_progress("configuring", "正在写入遥测配置…".to_string(), 0, 0);
        let patched = apply_telemetry(&launcher, &dll_source)?;
        return Ok(TelemetryPrep {
            launcher_path: launcher.to_string_lossy().to_string(),
            notice: telemetry_notice(patched),
        });
    }

    on_progress(
        "downloading",
        "正在下载 Mod Engine 2（约 6 MB）…".to_string(),
        0,
        MOD_ENGINE_SIZE,
    );
    let zip = fetch_mod_engine(on_progress)?;

    let target = mod_engine_install_dir()?;
    on_progress("extracting", "正在解压 Mod Engine 2…".to_string(), 0, 0);
    // 重复安装时保留用户改过的配置：同名配置先备份，再让发布包覆盖。
    let config = target.join("config_eldenring.toml");
    if config.is_file() {
        let backup = target.join("config_eldenring.toml.bak");
        let _ = std::fs::copy(&config, backup);
    }
    jarvis_core::archive::extract_zip(&zip, &target, true)?;

    let launcher = target.join("launchmod_eldenring.bat");
    if !launcher.is_file() || !target.join("modengine2_launcher.exe").is_file() {
        return Err("解压完成但缺少 Mod Engine 2 启动文件，请重试或手动安装。".to_string());
    }

    on_progress("configuring", "正在写入遥测配置…".to_string(), 0, 0);
    let patched = apply_telemetry(&launcher, &dll_source)?;
    Ok(TelemetryPrep {
        launcher_path: launcher.to_string_lossy().to_string(),
        notice: if patched {
            "Mod Engine 2 已装好并配置完成。点「启动离线伴随」进游戏，主台出现绿色「实时遥测」即接通。仅限离线单机，联机请用 Steam 正常启动。".to_string()
        } else {
            telemetry_notice(patched)
        },
    })
}

/// 一键把法环离线伴随装齐：下载 Mod Engine 2 → 解压到用户目录 → 落遥测 DLL → 写配置。
///
/// 只落文件、不启动游戏；进度通过 `companion-install-progress` 事件推送。
#[tauri::command]
async fn install_elden_ring_companion(
    app: tauri::AppHandle,
    configured_launcher: Option<String>,
) -> Result<TelemetryPrep, String> {
    tauri::async_runtime::spawn_blocking(move || {
        install_companion(
            configured_launcher,
            &mut |stage, message, received, total| {
                let _ = app.emit(
                    "companion-install-progress",
                    CompanionProgress {
                        stage,
                        message,
                        received,
                        total,
                    },
                );
            },
        )
    })
    .await
    .map_err(|_| "安装流程异常中断，请重试。".to_string())?
}

#[tauri::command]
async fn select_elden_ring_mod_launcher(
    window: tauri::Window,
) -> Result<Option<String>, &'static str> {
    select_elden_ring_mod_launcher_with_owner(window_owner(&window).map_err(|_| "无法打开文件选择器。")?).await
}

#[tauri::command]
async fn select_offline_game(window: tauri::Window) -> Result<Option<String>, &'static str> {
    select_offline_game_with_owner(window_owner(&window).map_err(|_| "无法打开文件选择器。")?).await
}

pub(crate) async fn select_elden_ring_mod_launcher_with_owner(
    owner: usize,
) -> Result<Option<String>, &'static str> {
    choose_program_with_owner(owner, false).await
}

pub(crate) async fn select_offline_game_with_owner(
    owner: usize,
) -> Result<Option<String>, &'static str> {
    choose_program_with_owner(owner, true).await
}

async fn choose_program_with_owner(owner: usize, game: bool) -> Result<Option<String>, &'static str> {
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(move || {
            use windows_sys::Win32::UI::Controls::Dialogs::{
                CommDlgExtendedError, GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
                OFN_PATHMUSTEXIST, OPENFILENAMEW,
            };
            let title: Vec<u16> = (if game { "选择单机游戏主程序\0" } else { "选择法环离线启动脚本\0" }).encode_utf16().collect();
            let filter: Vec<u16> = (if game { "游戏程序\0*.exe\0\0" } else { "法环启动脚本\0launchmod_eldenring.bat\0\0" })
                .encode_utf16()
                .collect();
            let mut path = vec![0u16; 32_768];
            let mut picker = OPENFILENAMEW {
                lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
                hwndOwner: owner as _,
                lpstrFilter: filter.as_ptr(),
                lpstrFile: path.as_mut_ptr(),
                nMaxFile: path.len() as u32,
                lpstrTitle: title.as_ptr(),
                Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
                ..Default::default()
            };
            if unsafe { GetOpenFileNameW(&mut picker) } == 0 {
                return if unsafe { CommDlgExtendedError() } == 0 {
                    Ok(None)
                } else {
                    Err("无法打开文件选择器。")
                };
            }
            let end = path
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(path.len());
            Ok(Some(String::from_utf16_lossy(&path[..end])))
        })
        .await
        .map_err(|_| "无法打开文件选择器。")?
    }
    #[cfg(not(windows))]
    {
        let _ = owner;
        let _ = game;
        Err("请在 Windows 桌面版选择启动脚本。")
    }
}

/// 前端是否已主动显示主窗口；未显示时由兜底定时器强制显示。
static MAIN_WINDOW_SHOWN: AtomicBool = AtomicBool::new(false);

fn appearance_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("appearance.json"))
}

#[tauri::command]
fn get_appearance(app: tauri::AppHandle) -> Result<Option<serde_json::Value>, String> {
    let path = appearance_path(&app)?;
    match std::fs::read_to_string(path) {
        Ok(raw) => Ok(serde_json::from_str(&raw).ok()),
        Err(_) => Ok(None),
    }
}

/// 外观配置写入 config 目录的 appearance.json：清缓存不会丢，主窗/字幕窗同源可读。
#[tauri::command]
fn save_appearance(app: tauri::AppHandle, config: serde_json::Value) -> Result<(), String> {
    let path = appearance_path(&app)?;
    std::fs::write(
        path,
        serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

/// 切换原生窗口材质。"system" = 亚克力（真·毛玻璃，Win10+）/ 云母兜底；"none" = 关闭。
#[tauri::command]
fn apply_window_material(window: tauri::WebviewWindow, material: String) -> Result<bool, String> {
    let effects = if material == "system" {
        Some(WindowEffectsConfig {
            effects: vec![WindowEffect::Acrylic, WindowEffect::Mica],
            state: None,
            radius: None,
            color: None,
            interactive: false,
        })
    } else {
        None
    };
    window.set_effects(effects).map_err(|e| e.to_string())?;
    Ok(material == "system")
}

/// 让系统标题栏跟随应用明暗："light" / "dark" / 其他 = 跟随系统。
#[tauri::command]
fn set_window_theme(window: tauri::WebviewWindow, theme: Option<String>) -> Result<(), String> {
    let resolved = match theme.as_deref() {
        Some("light") => Some(Theme::Light),
        Some("dark") => Some(Theme::Dark),
        _ => None,
    };
    window.set_theme(resolved).map_err(|e| e.to_string())
}

/// 首绘完成后由前端调用显示窗口（防闪白/闪错主题）。
#[tauri::command]
fn show_main_window(window: tauri::WebviewWindow) -> Result<(), String> {
    MAIN_WINDOW_SHOWN.store(true, Ordering::SeqCst);
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}

#[tauri::command]
async fn manage_memories(
    state: tauri::State<'_, JarvisRuntime>, cmd: CoreCommand,
) -> Result<SnapshotStatus, &'static str> {
    match cmd {
        CoreCommand::ListMemories | CoreCommand::AddMemory { .. }
        | CoreCommand::UpdateMemory { .. } | CoreCommand::DeleteMemory { .. }
        | CoreCommand::PurgeMemories => state.handle_command(cmd).await,
        _ => Err("memory_invalid_command"),
    }
}

#[tauri::command]
async fn dispatch_core_command(
    state: tauri::State<'_, JarvisRuntime>,
    cmd: CoreCommand,
) -> Result<SnapshotStatus, &'static str> {
    #[cfg(windows)]
    match &cmd {
        CoreCommand::AnnouncerRequestWinNotifyAccess => {
            windows_notifications::request_access(state.inner()).await;
            return state.handle_command(CoreCommand::AnnouncerGetState).await;
        }
        CoreCommand::AnnouncerRunWinNotifyDiagnostics => {
            windows_notifications::run_diagnostics(state.inner()).await;
            return state.handle_command(CoreCommand::AnnouncerGetState).await;
        }
        _ => {}
    }
    state.handle_command(cmd).await
}

#[tauri::command]
async fn toggle_minecraft_mod(
    state: tauri::State<'_, JarvisRuntime>,
    file_name: String,
    enable: bool,
) -> Result<SnapshotStatus, &'static str> {
    state
        .handle_command(CoreCommand::ToggleMinecraftMod { file_name, enable })
        .await
}

const PREPARATION_REPORT_WINDOW: &str = "preparation-report";

#[tauri::command]
async fn open_preparation_report(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(PREPARATION_REPORT_WINDOW) {
        window.show().map_err(|err| err.to_string())?;
        window.unminimize().map_err(|err| err.to_string())?;
        return window.set_focus().map_err(|err| err.to_string());
    }

    let builder = tauri::WebviewWindowBuilder::new(
        &app,
        PREPARATION_REPORT_WINDOW,
        tauri::WebviewUrl::App("index.html".into()),
    )
    .title("GameMate · 启动准备报告")
    .inner_size(640.0, 620.0)
    .min_inner_size(440.0, 400.0)
    .center()
    .skip_taskbar(true);

    #[cfg(windows)]
    let builder = if let Some(main) = app.get_webview_window("main") {
        builder.owner(&main).map_err(|err| err.to_string())?
    } else {
        builder
    };

    builder.build().map(|_| ()).map_err(|err| err.to_string())
}

#[tauri::command]
fn show_main_model_settings(app: tauri::AppHandle) -> Result<(), String> {
    let window = app.get_webview_window("main").ok_or("主窗口已关闭。")?;
    window.show().map_err(|err| err.to_string())?;
    window.unminimize().map_err(|err| err.to_string())?;
    window.set_focus().map_err(|err| err.to_string())?;
    app.emit_to("main", "show-main-model-settings", ()).map_err(|err| err.to_string())
}

#[tauri::command]
fn hide_to_tray(window: tauri::Window) -> Result<(), String> {
    // 受管模式不得藏进托盘导致宿主误判退出；仅最小化，窗口仍可由 focus 恢复。
    if heybox_companion::is_companion_mode() {
        return window.minimize().map_err(|e| e.to_string());
    }
    window.hide().map_err(|e| e.to_string())
}

fn persona_display_name(tone: &jarvis_core::protocol::PersonaTone) -> &'static str {
    use jarvis_core::protocol::PersonaTone;
    match tone {
        PersonaTone::PureTool => "GameMate",
        PersonaTone::GentleBuddy => "温柔搭档",
        PersonaTone::TsundereTease => "傲娇毒舌",
        PersonaTone::SavageRoast => "毒舌损友",
        PersonaTone::ClaudeGentle => "Claude 搭档",
        PersonaTone::QwenLively => "通义千问",
        PersonaTone::GeminiQuirky => "Gemini 搭档",
        PersonaTone::GlmFox => "智谱清言",
        PersonaTone::KimiMoon => "Kimi 搭档",
        PersonaTone::LlamaSleepy => "Llama 搭档",
        PersonaTone::ThanosBro => "灭霸哥",
        PersonaTone::Custom => "自定义搭档",
    }
}

#[tauri::command]
fn set_subtitle_overlay_enabled(
    overlay: tauri::State<'_, subtitle_native::SubtitleOverlayController>,
    enabled: bool,
) -> Result<bool, String> {
    overlay.set_subtitle_enabled(enabled);
    Ok(enabled)
}

#[tauri::command]
fn get_subtitle_overlay_enabled(
    overlay: tauri::State<'_, subtitle_native::SubtitleOverlayController>,
) -> bool {
    overlay.is_subtitle_enabled()
}

#[tauri::command]
fn set_lyrics_overlay_enabled(
    overlay: tauri::State<'_, subtitle_native::SubtitleOverlayController>,
    enabled: bool,
) -> Result<bool, String> {
    overlay.set_lyrics_enabled(enabled);
    Ok(enabled)
}

#[tauri::command]
fn get_lyrics_overlay_enabled(
    overlay: tauri::State<'_, subtitle_native::SubtitleOverlayController>,
) -> bool {
    overlay.is_lyrics_enabled()
}

#[tauri::command]
fn set_subtitle_overlay_locked(
    overlay: tauri::State<'_, subtitle_native::SubtitleOverlayController>,
    locked: bool,
) -> Result<bool, String> {
    overlay.set_locked(locked);
    Ok(locked)
}

#[tauri::command]
fn get_subtitle_overlay_locked(
    overlay: tauri::State<'_, subtitle_native::SubtitleOverlayController>,
) -> bool {
    overlay.is_locked()
}

#[tauri::command]
fn reset_subtitle_overlay_position(
    app: tauri::AppHandle,
    overlay: tauri::State<'_, subtitle_native::SubtitleOverlayController>,
) -> Result<(), String> {
    overlay.reset_position();
    let _ = app.emit(
        "subtitle-position-changed",
        serde_json::json!({ "x": serde_json::Value::Null, "y": serde_json::Value::Null }),
    );
    Ok(())
}

#[tauri::command]
fn set_subtitle_overlay_visible(_visible: bool) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
fn update_subtitle_overlay_style(
    overlay: tauri::State<'_, subtitle_native::SubtitleOverlayController>,
    bottom_offset: f64,
    style_json: String,
    show_preview: bool,
) -> Result<(), String> {
    overlay.update_style(bottom_offset, &style_json, show_preview);
    Ok(())
}

#[tauri::command]
fn preview_subtitle_overlay(
    overlay: tauri::State<'_, subtitle_native::SubtitleOverlayController>,
) -> Result<(), String> {
    overlay.preview();
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    run_app(None, None, false);
}

/// 小黑盒受管模式入口：`GameMate.exe --heybox-companion`。
/// stdout 专供单行 NDJSON 协议帧，其它日志全部改道 stderr。
pub fn run_heybox_companion() {
    let sink = heybox_companion::prepare_companion_process();
    run_app(Some(sink), None, false);
}

/// 判定是否启动播报官后台管线与 Windows 通知监听：
/// 独立桌面版启用；小黑盒无头桥接模式（`--heybox-bridge`）严格停用，实现双向静默隔离。
fn should_start_announcer_services(bridge_enabled: bool) -> bool {
    !bridge_enabled
}

/// 纯 PC 一体化无头受管桥接引擎：`GameMate.exe --heybox-bridge`。
/// 在 `JarvisRuntime::new` 之前先抢按用户 SID 隔离的命名互斥体并排查旧版进程；冲突时输出错误帧后退出。
pub fn run_heybox_bridge() {
    let sink = heybox_companion::prepare_companion_process();
    heybox_rpc::mark_bridge_mode();
    match heybox_rpc::acquire_bridge_lock() {
        heybox_rpc::BridgeLockOutcome::AlreadyRunning => {
            heybox_rpc::write_already_running_frame(sink);
            std::process::exit(0);
        }
        heybox_rpc::BridgeLockOutcome::Failed(err) => {
            heybox_companion::log_stderr_safe(&format!(
                "[heybox] 无法获取实例互斥锁：error={err:?}，已拒绝启动。"
            ));
            heybox_rpc::write_lock_failed_frame(sink);
            std::process::exit(0);
        }
        heybox_rpc::BridgeLockOutcome::Acquired(lock) => run_app(Some(sink), Some(lock), true),
    }
}

fn run_app(
    companion_sink: Option<heybox_companion::StdoutSink>,
    bridge_lock: Option<heybox_companion::instance_lock::InstanceLock>,
    bridge_enabled: bool,
) {
    // 独立版与 --heybox-bridge 共用同一实例互斥体：已有实例运行时不再重复加载配置/SQLite/麦克风。
    let _standalone_lock = if companion_sink.is_none() {
        match heybox_companion::instance_lock::acquire() {
            heybox_companion::instance_lock::LockOutcome::Acquired(lock) => Some(lock),
            heybox_companion::instance_lock::LockOutcome::AlreadyRunning => {
                eprintln!("[GameMate] 检测到本机已有另一个 GameMate 实例正在运行，本次启动退出。");
                return;
            }
            heybox_companion::instance_lock::LockOutcome::Failed(err) => {
                eprintln!("[GameMate] 无法获取实例互斥锁（error={err:?}），本次启动退出。");
                return;
            }
        }
    } else {
        None
    };
    let runtime = JarvisRuntime::new();
    let companion_enabled = companion_sink.is_some();
    let mut bridge_lock = bridge_lock;
    let companion_slot: std::sync::Arc<
        std::sync::OnceLock<std::sync::Arc<heybox_companion::Companion>>,
    > = std::sync::Arc::new(std::sync::OnceLock::new());
    let companion_slot_setup = companion_slot.clone();
    let companion_slot_event = companion_slot.clone();
    // 桥接态跳过 main 窗口创建：保留 Tauri 主线程事件循环与原生电影字幕窗，绝不弹出重复桌面主窗。
    let mut context = tauri::generate_context!();
    if bridge_enabled {
        context.config_mut().app.windows.clear();
    }

    tauri::Builder::default()
        .manage(runtime.clone())
        .setup(move |app| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title(&format!("GameMate v{}", app.package_info().version));
            }
            let overlay = subtitle_native::SubtitleOverlayController::start(app.handle().clone());
            app.manage(overlay.clone());

            // 受管模式不创建托盘图标：避免退出后残留托盘或走托盘退出绕过受管清理。
            if !companion_enabled {
            let show_item = MenuItem::with_id(app, "show", "显示控制台", true, None::<&str>)?;
            let toggle_subtitle_item =
                MenuItem::with_id(app, "toggle_subtitle", "切换电影字幕", true, None::<&str>)?;
            let toggle_lyrics_item =
                MenuItem::with_id(app, "toggle_lyrics", "切换桌面歌词", true, None::<&str>)?;
            let toggle_lock_item =
                MenuItem::with_id(app, "toggle_subtitle_lock", "解锁/锁定字幕拖动", true, None::<&str>)?;
            let compatibility = CheckMenuItem::with_id(app, "subtitle_compat",
                "字幕兼容模式（传统 Win32）", true, overlay.compatibility(), None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出 GameMate", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[&show_item, &toggle_subtitle_item, &toggle_lyrics_item, &toggle_lock_item, &compatibility, &quit_item],
            )?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("GameMate · 游戏语音伴随待命中")
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "subtitle_compat" => {
                        if let Ok(enabled) = compatibility.is_checked() {
                            app.state::<subtitle_native::SubtitleOverlayController>().set_compatibility(enabled);
                        }
                    }
                    "show" => {
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                    "toggle_subtitle" => {
                        let ctl = app.state::<subtitle_native::SubtitleOverlayController>();
                        ctl.set_subtitle_enabled(!ctl.is_subtitle_enabled());
                        let _ = app.emit(
                            "subtitle-overlay-state-changed",
                            serde_json::json!({
                                "subtitleEnabled": ctl.is_subtitle_enabled(),
                                "lyricsEnabled": ctl.is_lyrics_enabled(),
                                "locked": ctl.is_locked(),
                            }),
                        );
                    }
                    "toggle_lyrics" => {
                        let ctl = app.state::<subtitle_native::SubtitleOverlayController>();
                        ctl.set_lyrics_enabled(!ctl.is_lyrics_enabled());
                        let _ = app.emit(
                            "subtitle-overlay-state-changed",
                            serde_json::json!({
                                "subtitleEnabled": ctl.is_subtitle_enabled(),
                                "lyricsEnabled": ctl.is_lyrics_enabled(),
                                "locked": ctl.is_locked(),
                            }),
                        );
                    }
                    "toggle_subtitle_lock" => {
                        let ctl = app.state::<subtitle_native::SubtitleOverlayController>();
                        ctl.set_locked(!ctl.is_locked());
                        let _ = app.emit(
                            "subtitle-overlay-state-changed",
                            serde_json::json!({
                                "subtitleEnabled": ctl.is_subtitle_enabled(),
                                "lyricsEnabled": ctl.is_lyrics_enabled(),
                                "locked": ctl.is_locked(),
                            }),
                        );
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            tray_builder.build(app)?;
            }

            // 兜底：仅独立版保留「前端 5 秒内未主动显示则强制显示」；受管/桥接态绝不自动弹出主窗。
            if !companion_enabled {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    if !MAIN_WINDOW_SHOWN.load(Ordering::SeqCst) {
                        if let Some(win) = handle.get_webview_window("main") {
                            let _ = win.show();
                        }
                    }
                });
            }

            let bridge_state: Option<std::sync::Arc<heybox_rpc::Bridge>> =
                if let Some(sink) = companion_sink {
                    if bridge_enabled {
                        let bridge = heybox_rpc::Bridge::start(
                            app.handle().clone(),
                            runtime.clone(),
                            overlay.clone(),
                            sink,
                            bridge_lock.take(),
                        );
                        Some(bridge)
                    } else {
                        // v1 受管模式：立即显示已有主窗并启动 companion 协议。
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.unminimize();
                            MAIN_WINDOW_SHOWN.store(true, Ordering::SeqCst);
                        }
                        let companion = heybox_companion::Companion::start(
                            app.handle().clone(),
                            runtime.clone(),
                            overlay.clone(),
                            sink,
                        );
                        let _ = companion_slot_setup.set(companion);
                        None
                    }
                } else {
                    None
                };

            let runtime_bg = runtime.clone();
            let app_handle = app.handle().clone();
            let overlay_bg = overlay.clone();
            let bridge_bg = bridge_state;
            let enable_announcer = should_start_announcer_services(bridge_bg.is_some());
            tauri::async_runtime::spawn(async move {
                let mut rx = runtime_bg.subscribe();
                runtime_bg
                    .spawn_background_tasks_with_announcer(enable_announcer)
                    .await;
                #[cfg(windows)]
                if enable_announcer {
                    windows_notifications::start(app_handle.clone(), runtime_bg.clone()).await;
                }
                let mut dice_subtitle_active = false;
                let mut active_announcer_playback_id: Option<String> = None;
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            match &ev {
                                jarvis_core::protocol::CoreEvent::GameStateChanged(status) => {
                                    overlay_bg.set_game_active(matches!(status,
                                        jarvis_core::protocol::GameAttachStatus::Attached { .. }));
                                }
                                jarvis_core::protocol::CoreEvent::QaCompleted(rec) => {
                                    let speaker = rec
                                        .persona_tone
                                        .as_ref()
                                        .map(persona_display_name)
                                        .unwrap_or("GameMate");
                                    overlay_bg.push_dialogue(speaker, &rec.answer);
                                    dice_subtitle_active = false;
                                    active_announcer_playback_id = None;
                                }
                                jarvis_core::protocol::CoreEvent::VoicePhaseChanged {
                                    phase: jarvis_core::protocol::VoicePhase::Interrupted,
                                    ..
                                } => {
                                    dice_subtitle_active = false;
                                    active_announcer_playback_id = None;
                                    overlay_bg.clear_dialogue();
                                }
                                jarvis_core::protocol::CoreEvent::MusicLyricChanged(snapshot) => {
                                    overlay_bg.update_lyrics(snapshot.clone());
                                }
                                jarvis_core::protocol::CoreEvent::DiceAutoChanged(status) => {
                                    if !status.cue.is_empty() {
                                        overlay_bg.push_dialogue("方块对决", &status.cue);
                                        dice_subtitle_active = true;
                                        active_announcer_playback_id = None;
                                    } else if dice_subtitle_active {
                                        overlay_bg.clear_dialogue();
                                        dice_subtitle_active = false;
                                    }
                                }
                                jarvis_core::protocol::CoreEvent::AnnouncerStateChanged(announcer_state) => {
                                    if enable_announcer {
                                        // 播报官字幕：按 playback_id 去重推原生字幕，播放结束或清空时精准撤除。
                                        match announcer_state.subtitle.as_ref() {
                                            Some(sub) if !sub.text.is_empty() => {
                                                if active_announcer_playback_id.as_deref()
                                                    != Some(sub.playback_id.as_str())
                                                {
                                                    overlay_bg.push_announcer_dialogue("GameMate 播报", &sub.text);
                                                    active_announcer_playback_id =
                                                        Some(sub.playback_id.clone());
                                                }
                                            }
                                            _ => {
                                                if active_announcer_playback_id.take().is_some() {
                                                    overlay_bg.clear_dialogue();
                                                }
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                            if let Some(bridge) = &bridge_bg {
                                bridge.forward_core_event(&ev);
                            } else {
                                let _ = app_handle.emit("jarvis-core-event", &ev);
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                            if let Some(bridge) = &bridge_bg {
                                bridge.emit_resync(skipped);
                            }
                            continue;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            Ok(())
        })
        .on_window_event(move |window, event| {
            if window.label() == "main" {
                if companion_enabled {
                    match event {
                        tauri::WindowEvent::CloseRequested { api, .. } => {
                            if let Some(companion) = companion_slot_event.get() {
                                companion.emit_bye("window-closed");
                                companion.shutdown();
                            } else {
                                window.app_handle().exit(0);
                            }
                            api.prevent_close();
                        }
                        tauri::WindowEvent::Destroyed => {
                            if let Some(companion) = companion_slot_event.get() {
                                companion.shutdown();
                            } else {
                                window.app_handle().exit(0);
                            }
                        }
                        _ => {}
                    }
                } else if let tauri::WindowEvent::Destroyed = event {
                    window.app_handle().exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_agent_task_output,
            save_agent_task_to_desktop,
            open_agent_saved_file,
            pick_and_import_local_song_audio,
            save_local_song_entry,
            delete_local_song_entry,
            inspect_musicdl_cache,
            delete_cached_musicdl_song,
            inspect_local_songs,
            open_local_songs_dir,
            init_local_songs_template,
            check_app_update,
            open_release_page,
            dispatch_core_command,
            toggle_minecraft_mod,
            manage_memories,
            open_preparation_report,
            show_main_model_settings,
            system_readings::system_readings,
            custom_companion::save_custom_companion,
            custom_companion::load_companion_artwork,
            custom_companion::open_fish_voice_library,
            open_news_article,
            open_elden_ring_in_steam,
            open_mod_engine_download,
            open_elden_ring_mod_package,
            select_elden_ring_mod_launcher,
            select_offline_game,
            prepare_elden_ring_telemetry,
            install_elden_ring_companion,
            open_api_key_page,
            start_model_download,
            pause_model_download,
            model_download_active,
            pick_directory_dialog,
            pick_and_import_model,
            hide_to_tray,
            set_subtitle_overlay_enabled,
            get_subtitle_overlay_enabled,
            set_lyrics_overlay_enabled,
            get_lyrics_overlay_enabled,
            set_subtitle_overlay_locked,
            get_subtitle_overlay_locked,
            reset_subtitle_overlay_position,
            set_subtitle_overlay_visible,
            update_subtitle_overlay_style,
            preview_subtitle_overlay,
            get_appearance,
            save_appearance,
            apply_window_material,
            set_window_theme,
            show_main_window
        ])
        .run(context)
        .expect("error while running GameMate tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_dll_into_existing_array_and_keeps_comments() {
        let raw = "[modengine]\n# 保留注释\nexternal_dlls = [\n  \"a.dll\",\n]\ndebug = true\n";
        let out = ensure_external_dll(raw, "gamemate_er_telemetry.dll");
        assert!(out.contains("# 保留注释"));
        assert!(out.contains("\"a.dll\","));
        assert!(out.contains("\"gamemate_er_telemetry.dll\","));
        assert!(out.contains("debug = true"));
        assert_eq!(out.matches("gamemate_er_telemetry.dll").count(), 1);
    }

    #[test]
    fn is_idempotent_when_dll_already_listed() {
        let raw = "[modengine]\nexternal_dlls = [\"gamemate_er_telemetry.dll\"]\n";
        assert_eq!(ensure_external_dll(raw, "gamemate_er_telemetry.dll"), raw);
    }

    #[test]
    fn adds_field_when_missing() {
        let out = ensure_external_dll("[modengine]\ndebug = true\n", "x.dll");
        assert!(out.contains("external_dlls = [\"x.dll\"]"));
    }

    #[test]
    fn creates_array_when_field_has_no_bracket() {
        let out = ensure_external_dll("external_dlls = 1\n", "x.dll");
        assert_eq!(out, "external_dlls = 1\n");
    }

    /// 发布包必须锁死 tag / 体积 / 哈希：改错任何一个，这里先红，不用等到用户机器上。
    #[test]
    fn mod_engine_artifact_is_pinned() {
        assert_eq!(MOD_ENGINE_ZIP, "ModEngine-2.1.0.0-win64.zip");
        assert_eq!(MOD_ENGINE_SIZE, 6_313_501);
        assert_eq!(
            MOD_ENGINE_SHA256,
            "8a5952453a8e3851247ed6a9dd8926ca638cf6135aa96c90298b63f15d8900ef"
        );
        // 三条源必须指向同一个 tag 与同一个文件名，否则镜像会 404。
        for url in MOD_ENGINE_URLS {
            assert!(url.contains("release-2.1.0"), "源未锁定 tag：{url}");
            assert!(url.ends_with(MOD_ENGINE_ZIP), "源文件名不一致：{url}");
        }
    }

    /// 端到端验证「干净机器」路径：真实下载 Mod Engine 2 → 哈希校验 → 解压（剥顶层目录）→ 落 DLL → 写配置。
    /// 手动跑：cargo test -p jarvis-tauri -- --ignored mod_engine
    #[test]
    #[ignore = "network"]
    fn mod_engine_download_extract_and_patch_end_to_end() {
        let mut stages: Vec<&'static str> = Vec::new();
        let zip = fetch_mod_engine(&mut |stage, _message, _received, _total| {
            if stages.last() != Some(&stage) {
                stages.push(stage);
            }
        })
        .expect("Mod Engine 2 下载失败");

        let size = std::fs::metadata(&zip).unwrap().len();
        assert_eq!(size, MOD_ENGINE_SIZE, "下载体积应与发布包一致");

        let dir = std::env::temp_dir().join("gm-modengine-e2e");
        let _ = std::fs::remove_dir_all(&dir);
        let written = jarvis_core::archive::extract_zip(&zip, &dir, true).expect("解压失败");
        assert!(written > 20, "解压文件数异常：{written}");

        // 顶层目录应被剥掉，三个关键文件直接落在目标目录。
        let launcher = dir.join("launchmod_eldenring.bat");
        assert!(launcher.is_file(), "缺少 launchmod_eldenring.bat");
        assert!(
            dir.join("modengine2_launcher.exe").is_file(),
            "缺少 modengine2_launcher.exe"
        );
        assert!(
            dir.join("config_eldenring.toml").is_file(),
            "缺少 config_eldenring.toml"
        );
        assert!(
            dir.join("modengine2/bin/modengine2.dll").is_file(),
            "缺少 modengine2.dll"
        );

        // DLL 落位 + 配置补丁（用假 DLL，只验证文件流转与 toml 改写）。
        let fake_dll = std::env::temp_dir().join("gm-fake-telemetry.dll");
        std::fs::write(&fake_dll, b"not-a-real-dll").unwrap();
        let patched = apply_telemetry(&launcher, &fake_dll).expect("写入遥测配置失败");
        assert!(patched, "首次配置应发生改写");
        assert!(dir.join("gamemate_er_telemetry.dll").is_file());

        let config = std::fs::read_to_string(dir.join("config_eldenring.toml")).unwrap();
        assert!(
            config.contains("external_dlls"),
            "config 应保留 external_dlls 字段"
        );
        assert!(
            config.contains("gamemate_er_telemetry.dll"),
            "config 应注册遥测 DLL"
        );
        assert_eq!(
            config.matches("gamemate_er_telemetry.dll").count(),
            1,
            "不应重复注册"
        );
        // 注释与其它键必须原样保留。
        assert!(config.contains("[extension.mod_loader]"));
        assert!(config.contains("mods = ["));

        // 幂等：再跑一次不应再改写。
        assert!(!apply_telemetry(&launcher, &fake_dll).expect("二次配置失败"));

        let _ = std::fs::remove_file(&fake_dll);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
#[test]
fn continuity_ipc_requires_current_game() {
    use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets};
    let app = mock_builder()
        .manage(JarvisRuntime::new_synthetic())
        .invoke_handler(tauri::generate_handler![dispatch_core_command])
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
    let result = get_ipc_response(&window, tauri::webview::InvokeRequest {
        cmd: "dispatch_core_command".into(),
        callback: tauri::ipc::CallbackFn(0),
        error: tauri::ipc::CallbackFn(1),
        url: "http://tauri.localhost".parse().unwrap(),
        body: tauri::ipc::InvokeBody::Json(serde_json::json!({"cmd":{"cmd":"dice",
            "payload":{"faces":"1153","bank":500,"enemy":750,"mode":"normal","settle":true}}})),
        headers: Default::default(),
        invoke_key: tauri::test::INVOKE_KEY.to_string(),
    }).unwrap().deserialize::<serde_json::Value>().unwrap();
    assert!(result["dice"]["text"].as_str().unwrap().contains("结算可斩杀"));
    for action in ["load", "save", "diagnose", "forget"] {
        let result = get_ipc_response(&window, tauri::webview::InvokeRequest {
            cmd: "dispatch_core_command".into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "http://tauri.localhost".parse().unwrap(),
            body: tauri::ipc::InvokeBody::Json(serde_json::json!({"cmd":{"cmd":"continuity",
                "payload":{"game_id":"elden_ring","revision":0,"action":action,"goal":"fixture"}}})),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        });
        assert_eq!(result.err(), Some(serde_json::json!("game_changed")));
    }
}

#[cfg(test)]
#[test]
fn heybox_bridge_disables_announcer_background_and_win_notify() {
    assert!(!should_start_announcer_services(true));
    assert!(should_start_announcer_services(false));
    // 确认小黑盒桥接态全部播报官核心命令同样被白名单拒绝。
    assert!(heybox_rpc::filter_core_command(CoreCommand::AnnouncerGetState).is_err());
    assert!(heybox_rpc::filter_core_command(CoreCommand::AnnouncerRequestWinNotifyAccess).is_err());
}
