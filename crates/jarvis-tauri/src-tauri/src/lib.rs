use jarvis_core::{CoreCommand, CoreEvent, JarvisRuntime, SnapshotStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    utils::{config::WindowEffectsConfig, WindowEffect},
    Emitter, Manager, Theme,
};

mod custom_companion;

fn open_external_link(url: &str) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let target: Vec<u16> = url.encode_utf16().chain([0]).collect();
        let result = unsafe {
            ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), target.as_ptr(),
                std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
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
async fn open_news_article(url: String, state: tauri::State<'_, JarvisRuntime>) -> Result<(), String> {
    if !jarvis_core::brain::search::is_news_article_url(&url) {
        let is_returned_source = jarvis_core::brain::web_lookup::is_public_search_url(&url)
            && state.handle_command(CoreCommand::GetSnapshotStatus).await.is_ok_and(|snapshot| {
                snapshot.recent_qa.iter().any(|turn| turn.news_references.iter().any(|source| source.url == url))
            });
        if !is_returned_source {
            return Err("原文地址不在本次对话的资讯来源中。".to_string());
        }
    }
    if open_external_link(&url) { Ok(()) } else { Err("无法在浏览器打开原文。".to_string()) }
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
    let package = exe.with_file_name("GameMate-EldenRing-Offline-Mod.zip");
    if !package.is_file() {
        return Err("请获取 GameMate 发布包附带的法环离线伴随 Mod 压缩包。");
    }
    if open_external_link(&package.to_string_lossy()) {
        Ok(())
    } else {
        Err("请在 GameMate 所在的文件夹手动打开 Mod 压缩包。")
    }
}

#[tauri::command]
async fn select_elden_ring_mod_launcher(window: tauri::Window) -> Result<Option<String>, &'static str> {
    #[cfg(windows)]
    {
        let owner = window.hwnd().map_err(|_| "无法打开文件选择器。")?.0 as usize;
        tauri::async_runtime::spawn_blocking(move || {
            use windows_sys::Win32::UI::Controls::Dialogs::{
                CommDlgExtendedError, GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
                OFN_PATHMUSTEXIST, OPENFILENAMEW,
            };
            let title: Vec<u16> = "选择法环离线启动脚本\0".encode_utf16().collect();
            let filter: Vec<u16> = "法环启动脚本\0launchmod_eldenring.bat\0\0".encode_utf16().collect();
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
            let end = path.iter().position(|&unit| unit == 0).unwrap_or(path.len());
            Ok(Some(String::from_utf16_lossy(&path[..end])))
        }).await.map_err(|_| "无法打开文件选择器。")?
    }
    #[cfg(not(windows))]
    {
        let _ = window;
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
    std::fs::write(path, serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

/// 切换原生窗口材质。"system" = 亚克力（真·毛玻璃，Win10+）/ 云母兜底；"none" = 关闭。
#[tauri::command]
fn apply_window_material(
    window: tauri::WebviewWindow,
    material: String,
) -> Result<bool, String> {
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
async fn dispatch_core_command(
    state: tauri::State<'_, JarvisRuntime>,
    cmd: CoreCommand,
) -> Result<SnapshotStatus, &'static str> {
    state.handle_command(cmd).await
}

#[tauri::command]
fn hide_to_tray(window: tauri::Window) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

fn configure_subtitle_overlay_window(sub_win: &tauri::WebviewWindow) {
    let _ = sub_win.set_always_on_top(true);
    let _ = sub_win.set_ignore_cursor_events(true);
}

fn compute_subtitle_bounds(
    app: &tauri::AppHandle,
    bottom_offset: f64,
) -> (f64, f64, Option<(f64, f64)>) {
    let clamped_offset = bottom_offset.clamp(8.0, 420.0);
    let win_h = 180.0_f64;
    match app.primary_monitor() {
        Ok(Some(monitor)) => {
            let scale = monitor.scale_factor().max(1.0);
            let mon_w = monitor.size().width as f64 / scale;
            let mon_h = monitor.size().height as f64 / scale;
            let mon_x = monitor.position().x as f64 / scale;
            let mon_y = monitor.position().y as f64 / scale;
            let w = 960.0_f64.min((mon_w - 80.0).max(480.0));
            let x = mon_x + (mon_w - w) / 2.0;
            let y = mon_y + mon_h - win_h - clamped_offset;
            (w, win_h, Some((x, y)))
        }
        _ => (960.0_f64, win_h, None),
    }
}

fn position_subtitle_window(
    app: &tauri::AppHandle,
    sub_win: &tauri::WebviewWindow,
    bottom_offset: f64,
) {
    let (_, _, pos_xy) = compute_subtitle_bounds(app, bottom_offset);
    if let Some((x, y)) = pos_xy {
        let _ = sub_win.set_position(tauri::LogicalPosition::new(x, y));
    }
}

fn show_subtitle_overlay_window(sub_win: &tauri::WebviewWindow) -> Result<(), String> {
    configure_subtitle_overlay_window(sub_win);
    sub_win.show().map_err(|e| e.to_string())?;
    configure_subtitle_overlay_window(sub_win);
    let _ = sub_win.emit("subtitle-preview", ());
    Ok(())
}

#[tauri::command]
fn set_subtitle_overlay_enabled(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    if let Some(sub_win) = app.get_webview_window("subtitle") {
        if enabled {
            show_subtitle_overlay_window(&sub_win)?;
        } else {
            sub_win.hide().map_err(|e| e.to_string())?;
        }
        return Ok(sub_win.is_visible().unwrap_or(enabled));
    }
    Ok(false)
}

#[tauri::command]
fn get_subtitle_overlay_enabled(app: tauri::AppHandle) -> Result<bool, String> {
    Ok(app
        .get_webview_window("subtitle")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false))
}

#[tauri::command]
fn update_subtitle_overlay_style(
    app: tauri::AppHandle,
    bottom_offset: f64,
    style_json: String,
    show_preview: bool,
) -> Result<(), String> {
    if let Some(sub_win) = app.get_webview_window("subtitle") {
        position_subtitle_window(&app, &sub_win, bottom_offset);
        let _ = sub_win.emit("subtitle-style-updated", style_json);
        if show_preview && sub_win.is_visible().unwrap_or(false) {
            configure_subtitle_overlay_window(&sub_win);
            let _ = sub_win.emit("subtitle-preview", ());
        }
    }
    Ok(())
}

#[tauri::command]
fn preview_subtitle_overlay(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(sub_win) = app.get_webview_window("subtitle") {
        show_subtitle_overlay_window(&sub_win)?;
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let runtime = JarvisRuntime::new();

    tauri::Builder::default()
        .manage(runtime.clone())
        .setup(move |app| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title(&format!("GameMate v{}", app.package_info().version));
            }
            let show_item = MenuItem::with_id(app, "show", "显示控制台", true, None::<&str>)?;
            let toggle_subtitle_item =
                MenuItem::with_id(app, "toggle_subtitle", "切换电影字幕", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出 GameMate", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &toggle_subtitle_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("GameMate · 游戏语音伴随待命中")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                    "toggle_subtitle" => {
                        if let Some(sub_win) = app.get_webview_window("subtitle") {
                            let visible = sub_win.is_visible().unwrap_or(false);
                            if visible {
                                let _ = sub_win.hide();
                            } else {
                                let _ = show_subtitle_overlay_window(&sub_win);
                            }
                        }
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

            let mut sub_builder = tauri::WebviewWindowBuilder::new(
                app,
                "subtitle",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("GameMate Subtitle")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .visible(true);

            let (win_w, win_h, pos_xy) = compute_subtitle_bounds(app.handle(), 46.0);
            sub_builder = sub_builder.inner_size(win_w, win_h);
            if let Some((x, y)) = pos_xy {
                sub_builder = sub_builder.position(x, y);
            }
            if let Ok(sub_win) = sub_builder.build() {
                configure_subtitle_overlay_window(&sub_win);
            }

            // 兜底：前端 5 秒内未主动显示（异常/崩溃）则强制显示，避免"启动了却看不到窗口"。
            {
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

            let runtime_bg = runtime.clone();
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                runtime_bg.spawn_background_tasks().await;
                let mut rx = runtime_bg.subscribe();
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            if matches!(ev, CoreEvent::QaCompleted(_)) {
                                if let Some(sub_win) = app_handle.get_webview_window("subtitle") {
                                    if sub_win.is_visible().unwrap_or(false) {
                                        configure_subtitle_overlay_window(&sub_win);
                                    }
                                }
                            }
                            let _ = app_handle.emit("jarvis-core-event", &ev);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::Destroyed = event {
                    window.app_handle().exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            dispatch_core_command,
            custom_companion::save_custom_companion,
            custom_companion::load_companion_artwork,
            custom_companion::open_fish_voice_library,
            open_news_article,
            open_elden_ring_in_steam,
            open_mod_engine_download,
            open_elden_ring_mod_package,
            select_elden_ring_mod_launcher,
            hide_to_tray,
            set_subtitle_overlay_enabled,
            get_subtitle_overlay_enabled,
            update_subtitle_overlay_style,
            preview_subtitle_overlay,
            get_appearance,
            save_appearance,
            apply_window_material,
            set_window_theme,
            show_main_window
        ])
        .run(tauri::generate_context!())
        .expect("error while running GameMate tauri application");
}
