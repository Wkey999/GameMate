//! Event-driven native subtitles. A retained visual is used when locked.
//! Drag mode and systems without composition use the layered Win32 presenter.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jarvis_core::protocol::MusicLyricSnapshot;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SubtitleStylePayload {
    pub font_size: f32,
    pub font_weight: u32,
    pub opacity: u8,
    pub bg_opacity: u8,
    pub bottom_offset: f64,
    pub pos_x: Option<i32>,
    pub pos_y: Option<i32>,
    pub theme: String,
}

impl Default for SubtitleStylePayload {
    fn default() -> Self {
        Self {
            font_size: 22.0,
            font_weight: 400,
            opacity: 95,
            bg_opacity: 32,
            bottom_offset: 56.0,
            pos_x: None,
            pos_y: None,
            theme: "cinema".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogueSubtitle {
    pub speaker: String,
    pub body: String,
    pub expires_at: Instant,
}

#[derive(Debug, Clone)]
pub struct OverlayState {
    pub compatibility: bool,
    pub game_active: bool,
    pub subtitle_enabled: bool,
    pub lyrics_enabled: bool,
    pub unlocked: bool,
    pub style: SubtitleStylePayload,
    pub dialogue: Option<DialogueSubtitle>,
    pub lyrics: MusicLyricSnapshot,
}

impl Default for OverlayState {
    fn default() -> Self {
        Self {
            compatibility: false,
            game_active: false,
            subtitle_enabled: false,
            lyrics_enabled: false,
            unlocked: false,
            style: SubtitleStylePayload::default(),
            dialogue: None,
            lyrics: MusicLyricSnapshot::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderMode {
    Dialogue,
    Lyrics,
    UnlockGuide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderContent {
    pub mode: RenderMode,
    pub header: String,
    pub main_line: String,
    pub sub_line: String,
}

/// Strip `[sigh]` / `[laugh]` style performance tags before displaying subtitles.
pub fn strip_performance_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '[' => in_tag = true,
            ']' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Compute dialogue subtitle display duration from character count: 5s..=12s.
pub fn dialogue_duration_ms(text: &str) -> u64 {
    let chars = text.chars().count() as u64;
    (chars.saturating_mul(180).saturating_add(2_500)).clamp(5_000, 12_000)
}

/// Validate a saved custom position against the Win32 virtual desktop bounds.
/// Returns `None` if the window would be completely off-screen so caller can fall back to primary bottom-center.
pub fn clamp_virtual_desktop_pos(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
) -> Option<(i32, i32)> {
    if vw <= 0 || vh <= 0 {
        return None;
    }
    let vr = vx.saturating_add(vw);
    let vb = vy.saturating_add(vh);
    let r = x.saturating_add(width);
    let b = y.saturating_add(height);
    let margin = 48;
    if r < vx + margin || x > vr - margin || b < vy + margin || y > vb - margin {
        return None;
    }
    let max_x = (vr - width).max(vx);
    let max_y = (vb - height).max(vy);
    Some((x.clamp(vx, max_x), y.clamp(vy, max_y)))
}

/// Validate a saved custom center-top position against the Win32 virtual desktop bounds.
/// Converts `center_x` to window left (`center_x - width / 2`) so the horizontal center stays fixed
/// as line widths change.
pub fn resolve_centered_virtual_desktop_pos(
    center_x: i32,
    top_y: i32,
    width: i32,
    height: i32,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
) -> Option<(i32, i32)> {
    clamp_virtual_desktop_pos(center_x - width / 2, top_y, width, height, vx, vy, vw, vh)
}

/// Resolve what should currently be shown (Dialogue > Lyrics > UnlockGuide > Hidden).
pub fn resolve_render_content(state: &OverlayState, now: Instant) -> Option<RenderContent> {
    if let Some(ref dlg) = state.dialogue {
        if now < dlg.expires_at
            && (state.subtitle_enabled
                || dlg.speaker == "效果预览"
                || dlg.speaker == "GameMate 播报")
        {
            let header = if state.unlocked {
                format!("拖动调整位置 · 完成后点击锁定穿透 · {}", dlg.speaker)
            } else {
                dlg.speaker.clone()
            };
            return Some(RenderContent {
                mode: RenderMode::Dialogue,
                header,
                main_line: dlg.body.clone(),
                sub_line: String::new(),
            });
        }
    }
    if state.lyrics_enabled && state.lyrics.active && !state.lyrics.paused {
        let credit = if state.lyrics.artist.trim().is_empty() {
            state.lyrics.title.clone()
        } else {
            format!("{} - {}", state.lyrics.title, state.lyrics.artist)
        };
        let header = if state.unlocked {
            format!("拖动调整位置 · ♪ {credit}")
        } else {
            format!("♪ {credit}")
        };
        let (main_line, sub_line) = if state.lyrics.current_line.trim().is_empty() {
            (
                format!("♪ {credit}"),
                state.lyrics.next_line.clone().unwrap_or_default(),
            )
        } else {
            (
                state.lyrics.current_line.clone(),
                state.lyrics.next_line.clone().unwrap_or_default(),
            )
        };
        return Some(RenderContent {
            mode: RenderMode::Lyrics,
            header,
            main_line,
            sub_line,
        });
    }
    if state.unlocked {
        return Some(RenderContent {
            mode: RenderMode::UnlockGuide,
            header: "拖动调整位置 · 完成后点击锁定穿透".into(),
            main_line: "GameMate 电影字幕与桌面歌词定位框".into(),
            sub_line: "支持拖到主屏任意位置或副屏".into(),
        });
    }
    None
}

fn local_file(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| std::path::PathBuf::from(p).join("GameJarvis").join(name))
}

#[derive(PartialEq)]
struct FrameKey {
    content: RenderContent,
    style: SubtitleStylePayload,
    unlocked: bool,
    compatibility: bool,
}

impl OverlayState {
    fn keep_ready(&self) -> bool {
        self.game_active && !self.compatibility && self.subtitle_enabled
    }

    fn frame(&self, now: Instant) -> Option<FrameKey> {
        Some(FrameKey {
            content: resolve_render_content(self, now)?,
            style: self.style.clone(),
            unlocked: self.unlocked,
            compatibility: self.compatibility,
        })
    }
}

#[derive(Clone)]
pub struct SubtitleOverlayController {
    inner: Arc<ControllerInner>,
}

struct ControllerInner {
    state: Mutex<OverlayState>,
    #[cfg(windows)]
    hwnd: std::sync::atomic::AtomicIsize,
    #[cfg(windows)]
    pending: std::sync::atomic::AtomicBool,
}

impl SubtitleOverlayController {
    pub fn start(app: AppHandle) -> Self {
        let inner = Arc::new(ControllerInner {
            state: Mutex::new(OverlayState {
                compatibility: local_file("subtitle-compat").is_some_and(|p| p.is_file()),
                ..Default::default()
            }),
            #[cfg(windows)]
            pending: std::sync::atomic::AtomicBool::new(false),
            #[cfg(windows)]
            hwnd: std::sync::atomic::AtomicIsize::new(0),
        });
        let controller = Self {
            inner: inner.clone(),
        };
        #[cfg(windows)]
        win32::spawn_window_thread(inner, app);
        #[cfg(not(windows))]
        let _ = app;
        controller
    }

    pub fn compatibility(&self) -> bool {
        self.inner.state.lock().unwrap().compatibility
    }

    pub fn set_game_active(&self, active: bool) {
        let mut state = self.inner.state.lock().unwrap();
        if state.game_active == active {
            return;
        }
        state.game_active = active;
        drop(state);
        self.notify_refresh();
    }

    pub fn set_compatibility(&self, enabled: bool) {
        self.inner.state.lock().unwrap().compatibility = enabled;
        self.notify_refresh();
        if let Some(path) = local_file("subtitle-compat") {
            if enabled {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(path, "win32");
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    pub fn is_subtitle_enabled(&self) -> bool {
        self.inner.state.lock().unwrap().subtitle_enabled
    }

    pub fn set_subtitle_enabled(&self, enabled: bool) {
        {
            let mut st = self.inner.state.lock().unwrap();
            st.subtitle_enabled = enabled;
            if !enabled {
                st.dialogue = None;
            }
        }
        self.notify_refresh();
    }

    pub fn is_lyrics_enabled(&self) -> bool {
        self.inner.state.lock().unwrap().lyrics_enabled
    }

    pub fn set_lyrics_enabled(&self, enabled: bool) {
        {
            let mut st = self.inner.state.lock().unwrap();
            st.lyrics_enabled = enabled;
        }
        self.notify_refresh();
    }

    pub fn is_locked(&self) -> bool {
        !self.inner.state.lock().unwrap().unlocked
    }

    pub fn set_locked(&self, locked: bool) {
        {
            let mut st = self.inner.state.lock().unwrap();
            st.unlocked = !locked;
        }
        self.notify_refresh();
    }

    pub fn reset_position(&self) {
        {
            let mut st = self.inner.state.lock().unwrap();
            st.style.pos_x = None;
            st.style.pos_y = None;
        }
        self.notify_refresh();
    }

    pub fn update_style(&self, bottom_offset: f64, style_json: &str, show_preview: bool) {
        let mut parsed =
            serde_json::from_str::<SubtitleStylePayload>(style_json).unwrap_or_default();
        parsed.font_size = parsed.font_size.clamp(14.0, 36.0);
        parsed.font_weight = match parsed.font_weight {
            w if w <= 350 => 300,
            w if w >= 450 => 500,
            _ => 400,
        };
        parsed.opacity = parsed.opacity.clamp(35, 100);
        parsed.bg_opacity = parsed.bg_opacity.min(80);
        parsed.bottom_offset = bottom_offset.clamp(0.0, 400.0);
        {
            let mut st = self.inner.state.lock().unwrap();
            st.style = parsed;
            if show_preview {
                st.dialogue = Some(DialogueSubtitle {
                    speaker: "效果预览".into(),
                    body: "前方拐角有埋伏，先举盾看清楚再往前。".into(),
                    expires_at: Instant::now() + Duration::from_secs(3),
                });
            }
        }
        self.notify_refresh();
    }

    pub fn preview(&self) {
        {
            let mut st = self.inner.state.lock().unwrap();
            st.dialogue = Some(DialogueSubtitle {
                speaker: "效果预览".into(),
                body: "前方拐角有埋伏，先举盾看清楚再往前。".into(),
                expires_at: Instant::now() + Duration::from_secs(3),
            });
        }
        self.notify_refresh();
    }

    pub fn push_dialogue(&self, speaker: &str, raw_answer: &str) {
        let body = strip_performance_tags(raw_answer);
        if body.is_empty() {
            return;
        }
        let duration = Duration::from_millis(dialogue_duration_ms(&body));
        {
            let mut st = self.inner.state.lock().unwrap();
            if !st.subtitle_enabled {
                return;
            }
            st.dialogue = Some(DialogueSubtitle {
                speaker: speaker.trim().to_string(),
                body,
                expires_at: Instant::now() + duration,
            });
        }
        self.notify_refresh();
    }

    /// 播报官独立原生字幕：无需先开启游戏内字幕或启动主伴随会话，随播报起声显示、播完精准撤除。
    pub fn push_announcer_dialogue(&self, speaker: &str, raw_answer: &str) {
        let body = strip_performance_tags(raw_answer);
        if body.is_empty() {
            return;
        }
        let duration = Duration::from_millis(dialogue_duration_ms(&body));
        {
            let mut st = self.inner.state.lock().unwrap();
            st.dialogue = Some(DialogueSubtitle {
                speaker: speaker.trim().to_string(),
                body,
                expires_at: Instant::now() + duration,
            });
        }
        self.notify_refresh();
    }

    pub fn clear_dialogue(&self) {
        {
            let mut st = self.inner.state.lock().unwrap();
            if st.dialogue.is_none() {
                return;
            }
            st.dialogue = None;
        }
        self.notify_refresh();
    }

    pub fn update_lyrics(&self, snapshot: MusicLyricSnapshot) {
        {
            let mut st = self.inner.state.lock().unwrap();
            if st.lyrics == snapshot {
                return;
            }
            st.lyrics = snapshot;
            // Retain the latest lyric for dialogue expiry without waking the presenter.
            if !st.lyrics_enabled || st.dialogue.is_some() {
                return;
            }
        }
        self.notify_refresh();
    }

    fn notify_refresh(&self) {
        #[cfg(windows)]
        {
            let raw = self.inner.hwnd.load(std::sync::atomic::Ordering::Acquire);
            if raw != 0
                && !self
                    .inner
                    .pending
                    .swap(true, std::sync::atomic::Ordering::AcqRel)
            {
                unsafe {
                    if windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                        raw as windows_sys::Win32::Foundation::HWND,
                        win32::WM_SUBTITLE_REFRESH,
                        0,
                        0,
                    ) == 0
                    {
                        self.inner
                            .pending
                            .store(false, std::sync::atomic::Ordering::Release);
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
mod win32 {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DispatchMessageW, GWL_EXSTYLE,
        GWL_STYLE, GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
        GetWindowRect, HTCAPTION, HWND_TOPMOST, KillTimer, MA_NOACTIVATE, MSG, RegisterClassExW,
        SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, SW_HIDE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SWP_SHOWWINDOW, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
        TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_APP, WM_DESTROY, WM_DISPLAYCHANGE,
        WM_EXITSIZEMOVE, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_TIMER, WNDCLASSEXW, WS_DISABLED,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        WS_POPUP,
    };

    pub const WM_SUBTITLE_REFRESH: u32 = WM_APP + 101;
    const TIMER_EXPIRE_ID: usize = 1;
    const TIMER_RELEASE_ID: usize = 2;

    #[test]
    #[ignore = "requires an interactive Windows desktop, briefly displays test swatches"]
    fn subtitle_composition_pixel_and_passthrough_probe() {
        use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, WindowFromPoint,
        };
        let renderer = crate::subtitle_d2d::D2dSubtitleRenderer::new().unwrap();
        unsafe {
            let class = register_overlay_class();
            let initial = GetForegroundWindow();
            let (x, y) = (
                GetSystemMetrics(SM_CXSCREEN) / 2,
                GetSystemMetrics(SM_CYSCREEN) - 110,
            );
            let base = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!base.is_null());
            let backing = crate::subtitle_d2d::RenderedSurface {
                width: 74,
                height: 24,
                bgra: [51u8, 108, 190, 255].repeat(74 * 24),
            };
            assert!(present_layered(base, &backing, x, y, false, false).0);
            let cold = Instant::now();
            let (mut comp, _) = crate::subtitle_composition::Composition::new().unwrap();
            println!("device init {:?}", cold.elapsed());
            for (w, color) in [
                (52, [33u8, 177, 65, 255]),
                (52, [201, 88, 42, 255]),
                (74, [41, 170, 150, 255]),
            ] {
                let mut surface = crate::subtitle_d2d::RenderedSurface {
                    width: w,
                    height: 24,
                    bgra: color.repeat(w as usize * 24),
                };
                for row in surface.bgra.chunks_exact_mut(w as usize * 4) {
                    row[32 * 4..].fill(0);
                }
                comp.present(&surface, x, y).unwrap();
                let start = Instant::now();
                let pixel = loop {
                    std::thread::sleep(Duration::from_millis(40));
                    let dc = GetDC(null_mut());
                    let px = GetPixel(dc, x + 8, y + 8);
                    let clear = GetPixel(dc, x + 40, y + 8);
                    ReleaseDC(null_mut(), dc);
                    if [2u32, 1, 0]
                        .iter()
                        .enumerate()
                        .all(|(i, j)| ((px >> (8 * j)) as u8).abs_diff(color[i]) < 12)
                    {
                        assert!(
                            [2u32, 1, 0]
                                .iter()
                                .enumerate()
                                .all(
                                    |(i, j)| ((clear >> (8 * j)) as u8).abs_diff(backing.bgra[i])
                                        < 12
                                ),
                            "transparent pixel {clear:#x}"
                        );
                        break px;
                    }
                    assert!(
                        start.elapsed() < Duration::from_secs(1),
                        "pixel={px:#x} expected BGRA={color:?}"
                    );
                };
                assert_eq!(initial, GetForegroundWindow(), "overlay activated");
                let hit = WindowFromPoint(POINT { x: x + 8, y: y + 8 });
                let mut class = [0u16; 128];
                let len = GetClassNameW(hit, class.as_mut_ptr(), 128);
                assert_ne!(
                    String::from_utf16_lossy(&class[..len as usize]),
                    "GameMateNativeSubtitleWindow"
                );
                println!("width={w} pixel={pixel:#x} visible, nonactivating, passthrough");
            }
            comp.hide();
            ShowWindow(base, SW_HIDE);
            drop(comp);
            let mut presenter = Presenter::default();
            presenter.prepare(base, true, true, true);
            assert!(presenter.composition.is_some() && !presenter.fallback);
            let mut st = OverlayState {
                subtitle_enabled: true,
                ..Default::default()
            };
            let mut samples = Vec::new();
            let now = Instant::now();
            for n in 0..30 {
                st.dialogue = Some(DialogueSubtitle {
                    speaker: "GameMate".into(),
                    body: format!("电影字幕连续换句测试 {n} {}", "静态".repeat(n % 6)),
                    expires_at: now + Duration::from_secs(5),
                });
                let start = Instant::now();
                presenter.update(base, &renderer, st.frame(now), None);
                assert!(presenter.last.is_some() && !presenter.legacy_visible);
                samples.push(start.elapsed().as_micros());
            }
            samples.sort_unstable();
            println!(
                "desktop render+submit us median={} p95={} max={}",
                samples[15], samples[28], samples[29]
            );
            for (compat, unlocked) in [(true, false), (false, true), (false, false)] {
                st.compatibility = compat;
                st.unlocked = unlocked;
                presenter.update(base, &renderer, st.frame(now), None);
                assert_eq!(presenter.legacy_visible, compat || unlocked);
                assert!(presenter.last.is_some());
            }
            presenter.update(base, &renderer, None, None);
            assert!(presenter.last.is_none());
            presenter.prepare(base, false, false, true);
            assert!(presenter.composition.is_none());
            presenter.fallback = true;
            presenter.update(base, &renderer, st.frame(now), None);
            assert!(presenter.legacy_visible && presenter.composition.is_none());
            presenter.reset(base);
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(base);
        }
    }

    struct WindowContext {
        inner: Arc<ControllerInner>,
        app: AppHandle,
        presenter: std::cell::RefCell<Presenter>,
        renderer: crate::subtitle_d2d::D2dSubtitleRenderer,
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn register_overlay_class() -> Vec<u16> {
        let class_name = to_wide("GameMateNativeSubtitleWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: null_mut(),
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: null_mut(),
        };
        unsafe {
            RegisterClassExW(&wc);
        }
        class_name
    }

    pub fn spawn_window_thread(inner: Arc<ControllerInner>, app: AppHandle) {
        std::thread::Builder::new()
            .name("gamemate-subtitle-win32".into())
            .spawn(move || unsafe {
                let Ok(renderer) = crate::subtitle_d2d::D2dSubtitleRenderer::new() else {
                    return;
                };
                let class_name = register_overlay_class();
                let ctx = Box::into_raw(Box::new(WindowContext {
                    inner: inner.clone(),
                    app,
                    presenter: Default::default(),
                    renderer,
                }));
                let ex_style = WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW;
                let hwnd = CreateWindowExW(
                    ex_style,
                    class_name.as_ptr(),
                    null(),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    ctx as *const c_void,
                );
                if hwnd.is_null() {
                    drop(Box::from_raw(ctx));
                    return;
                }
                SetWindowLongPtrW(hwnd, -21 /* GWLP_USERDATA */, ctx as isize);
                inner.hwnd.store(hwnd as isize, Ordering::Release);
                refresh_window(hwnd, ctx);

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                inner.hwnd.store(0, Ordering::Release);
                drop(Box::from_raw(ctx));
            })
            .ok();
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ctx_ptr = unsafe {
            GetWindowLongPtrW(hwnd, -21 /* GWLP_USERDATA */) as *mut WindowContext
        };
        match msg {
            WM_SUBTITLE_REFRESH if !ctx_ptr.is_null() => {
                unsafe {
                    (&*ctx_ptr).inner.pending.store(false, Ordering::Release);
                }
                unsafe { refresh_window(hwnd, ctx_ptr) };
                0
            }
            WM_DISPLAYCHANGE if !ctx_ptr.is_null() => {
                unsafe {
                    if let Ok(mut p) = (&*ctx_ptr).presenter.try_borrow_mut() {
                        p.reset(hwnd);
                    }
                    windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                        hwnd,
                        WM_SUBTITLE_REFRESH,
                        0,
                        0,
                    );
                }
                0
            }
            WM_TIMER if wparam == TIMER_RELEASE_ID && !ctx_ptr.is_null() => {
                unsafe {
                    KillTimer(hwnd, TIMER_RELEASE_ID);
                    if let Ok(mut p) = (&*ctx_ptr).presenter.try_borrow_mut() {
                        if p.last.is_none() {
                            if let Some(c) = p.composition.as_mut() {
                                let fg_changed = c.hide_long();
                                trace_detailed(
                                    "long_idle_hide",
                                    0,
                                    0,
                                    0,
                                    0,
                                    crate::subtitle_composition::PresentTiming {
                                        fg_changed,
                                        ..Default::default()
                                    },
                                );
                            }
                        }
                    }
                }
                0
            }
            WM_TIMER if wparam == TIMER_EXPIRE_ID && !ctx_ptr.is_null() => {
                unsafe {
                    let ctx = &*ctx_ptr;
                    KillTimer(hwnd, TIMER_EXPIRE_ID);
                    // A timer may arrive slightly early or be queued from the previous reply.
                    if let Ok(mut p) = ctx.presenter.try_borrow_mut() {
                        p.deadline = None;
                    }
                    {
                        let mut st = ctx.inner.state.lock().unwrap();
                        if st
                            .dialogue
                            .as_ref()
                            .is_some_and(|d| Instant::now() >= d.expires_at)
                        {
                            st.dialogue = None;
                        }
                    }
                    refresh_window(hwnd, ctx_ptr);
                }
                0
            }
            WM_MOUSEACTIVATE => {
                let unlocked = if ctx_ptr.is_null() {
                    false
                } else {
                    unsafe { (&*ctx_ptr).inner.state.lock().unwrap().unlocked }
                };
                if let Some(res) = mouse_activate_result(!ctx_ptr.is_null(), unlocked) {
                    res
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_NCHITTEST if !ctx_ptr.is_null() => {
                let unlocked = unsafe { (&*ctx_ptr).inner.state.lock().unwrap().unlocked };
                if unlocked {
                    HTCAPTION as LRESULT
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_EXITSIZEMOVE if !ctx_ptr.is_null() => {
                unsafe {
                    let ctx = &*ctx_ptr;
                    let mut rect = std::mem::zeroed();
                    if GetWindowRect(hwnd, &mut rect) != 0 {
                        let center_x = (rect.left + rect.right) / 2;
                        {
                            let mut st = ctx.inner.state.lock().unwrap();
                            st.style.pos_x = Some(center_x);
                            st.style.pos_y = Some(rect.top);
                        }
                        let _ = ctx.app.emit(
                            "subtitle-position-changed",
                            serde_json::json!({ "x": center_x, "y": rect.top }),
                        );
                    }
                }
                0
            }
            WM_DESTROY => 0,
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    #[derive(Default)]
    struct Presenter {
        keep_ready: bool,
        last: Option<FrameKey>,
        composition: Option<crate::subtitle_composition::Composition>,
        fallback: bool,
        legacy_visible: bool,
        deadline: Option<Instant>,
    }

    // One bounded diagnostic entry per visible change, no spoken text, screenshots or audio.
    pub(super) fn locked_mouse_activate_result(unlocked: bool) -> Option<LRESULT> {
        (!unlocked).then_some(MA_NOACTIVATE as LRESULT)
    }

    pub(super) fn mouse_activate_result(has_ctx: bool, unlocked: bool) -> Option<LRESULT> {
        if !has_ctx {
            Some(MA_NOACTIVATE as LRESULT)
        } else {
            locked_mouse_activate_result(unlocked)
        }
    }

    fn trace(event: &str, draw_us: u128, submit_us: u128, error: i32) {
        trace_detailed(
            event,
            draw_us,
            submit_us,
            error,
            0,
            crate::subtitle_composition::PresentTiming::default(),
        );
    }

    fn trace_detailed(
        event: &str,
        draw_us: u128,
        submit_us: u128,
        error: i32,
        device_us: u128,
        timing: crate::subtitle_composition::PresentTiming,
    ) {
        if cfg!(test) {
            return;
        }
        use std::io::Write;
        let Some(path) = local_file("subtitle-timing.log") else {
            return;
        };
        if std::fs::metadata(&path).is_ok_and(|m| m.len() >= 128 * 1024) {
            let _ = std::fs::rename(&path, path.with_extension("previous.log"));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            let _ = writeln!(
                f,
                "{} {event} draw_us={draw_us} submit_us={submit_us} error={error:#x} device_us={device_us} surface_us={} upload_us={} commit_us={} swp_us={} fg_changed={}",
                now.as_millis(),
                timing.surface_us,
                timing.upload_us,
                timing.commit_us,
                timing.swp_us,
                u8::from(timing.fg_changed)
            );
        }
    }

    impl Presenter {
        // Initialize away from the first spoken reply. Never create a device for
        // disabled subtitles, compatibility mode or a desktop-only idle session.
        fn prepare(&mut self, hwnd: HWND, ready: bool, enabled: bool, idle: bool) {
            self.keep_ready = ready;
            if !enabled {
                self.fallback = false;
                if idle {
                    self.composition = None;
                }
            }
            if !idle || !ready {
                return;
            }
            unsafe {
                KillTimer(hwnd, TIMER_RELEASE_ID);
            }
            if self.composition.is_none() && !self.fallback {
                let start = Instant::now();
                match crate::subtitle_composition::Composition::new() {
                    Ok((c, device_us)) => {
                        self.composition = Some(c);
                        trace_detailed(
                            "ready",
                            0,
                            start.elapsed().as_micros(),
                            0,
                            device_us,
                            crate::subtitle_composition::PresentTiming::default(),
                        );
                    }
                    Err(e) => {
                        self.fallback = true;
                        trace("unavailable", 0, start.elapsed().as_micros(), e.code().0);
                    }
                }
            }
        }

        fn reset(&mut self, hwnd: HWND) {
            if self.legacy_visible {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
            self.legacy_visible = false;
            self.composition = None;
            self.last = None;
            self.fallback = false;
        }

        fn update(
            &mut self,
            hwnd: HWND,
            renderer: &crate::subtitle_d2d::D2dSubtitleRenderer,
            key: Option<FrameKey>,
            deadline: Option<Instant>,
        ) {
            // Timer and pixels are independent: an identical reply may extend its lifetime.
            if self.deadline != deadline {
                unsafe {
                    KillTimer(hwnd, TIMER_EXPIRE_ID);
                    if let Some(end) = deadline {
                        let ms = end
                            .saturating_duration_since(Instant::now())
                            .as_millis()
                            .clamp(1, 30_000) as u32;
                        SetTimer(hwnd, TIMER_EXPIRE_ID, ms, None);
                    }
                }
                self.deadline = deadline;
            }
            if key == self.last {
                return;
            }
            let Some(frame) = key else {
                let mut hide_fg_changed = false;
                if let Some(c) = self.composition.as_mut() {
                    match c.hide_short() {
                        Ok(fg_changed) => {
                            hide_fg_changed = fg_changed;
                            unsafe {
                                SetTimer(hwnd, TIMER_RELEASE_ID, 45_000, None);
                            }
                        }
                        Err(_) => {
                            self.composition = None;
                            self.fallback = true;
                        }
                    }
                }
                if self.legacy_visible {
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                }
                self.legacy_visible = false;
                self.last = None;
                trace_detailed(
                    "hide",
                    0,
                    0,
                    0,
                    0,
                    crate::subtitle_composition::PresentTiming {
                        fg_changed: hide_fg_changed,
                        ..Default::default()
                    },
                );
                return;
            };
            unsafe {
                KillTimer(hwnd, TIMER_RELEASE_ID);
            }
            let start = Instant::now();
            let Ok(surface) = renderer.render(frame.unlocked, &frame.style, &frame.content) else {
                self.reset(hwnd);
                trace("render_failed", start.elapsed().as_micros(), 0, 0);
                return;
            };
            let draw = start.elapsed().as_micros();
            let submit = Instant::now();
            let (x, y) = destination(&frame.style, surface.width, surface.height);
            let mut error = 0;
            if frame.compatibility {
                self.composition = None;
                self.fallback = false;
            }
            if !frame.compatibility && !frame.unlocked && !self.fallback {
                let mut device_us = 0;
                let result = (|| -> windows::core::Result<crate::subtitle_composition::PresentTiming> {
                    if self.composition.is_none() {
                        let (c, dus) = crate::subtitle_composition::Composition::new()?;
                        device_us = dus;
                        self.composition = Some(c);
                    }
                    self.composition.as_mut().unwrap().present(&surface, x, y)
                })();
                match result {
                    Ok(timing) => {
                        if self.legacy_visible {
                            unsafe {
                                ShowWindow(hwnd, SW_HIDE);
                            }
                        }
                        self.legacy_visible = false;
                        self.last = Some(frame);
                        trace_detailed(
                            "composition",
                            draw,
                            submit.elapsed().as_micros(),
                            0,
                            device_us,
                            timing,
                        );
                        return;
                    }
                    Err(e) => {
                        error = e.code().0;
                        self.composition = None;
                        self.fallback = true;
                    }
                }
            }
            if let Some(c) = self.composition.as_mut() {
                c.hide();
            }
            let (ok, fg_changed) = unsafe {
                present_layered(hwnd, &surface, x, y, frame.unlocked, self.legacy_visible)
            };
            let timing = crate::subtitle_composition::PresentTiming {
                fg_changed,
                ..Default::default()
            };
            if ok {
                self.legacy_visible = true;
                let mode = if frame.unlocked {
                    "drag"
                } else if self.fallback {
                    "fallback"
                } else {
                    "win32"
                };
                self.last = Some(frame);
                trace_detailed(mode, draw, submit.elapsed().as_micros(), error, 0, timing);
            } else {
                self.reset(hwnd);
                trace_detailed(
                    "win32_failed",
                    draw,
                    submit.elapsed().as_micros(),
                    error,
                    0,
                    timing,
                );
            }
        }
    }

    unsafe fn refresh_window(hwnd: HWND, ctx: *mut WindowContext) {
        let ctx = unsafe { &*ctx };
        let (frame, deadline, ready, enabled) = {
            let mut st = ctx.inner.state.lock().unwrap();
            let now = Instant::now();
            if st.dialogue.as_ref().is_some_and(|d| now >= d.expires_at) {
                st.dialogue = None;
            }
            (
                st.frame(now),
                st.dialogue.as_ref().map(|d| d.expires_at),
                st.keep_ready(),
                !st.compatibility && (st.subtitle_enabled || st.lyrics_enabled),
            )
        };
        if let Ok(mut presenter) = ctx.presenter.try_borrow_mut() {
            presenter.prepare(hwnd, ready, enabled, frame.is_none());
            presenter.update(hwnd, &ctx.renderer, frame, deadline);
        }
    }

    fn destination(style: &SubtitleStylePayload, width: i32, height: i32) -> (i32, i32) {
        unsafe {
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            let custom = match (style.pos_x, style.pos_y) {
                (Some(cx), Some(py)) => {
                    resolve_centered_virtual_desktop_pos(cx, py, width, height, vx, vy, vw, vh)
                }
                _ => None,
            };
            custom.unwrap_or_else(|| {
                let sw = GetSystemMetrics(SM_CXSCREEN).max(width);
                let sh = GetSystemMetrics(SM_CYSCREEN).max(height);
                let x = (sw - width) / 2;
                let y = (sh - height - (style.bottom_offset as i32)).clamp(0, sh - height);
                (x, y)
            })
        }
    }

    unsafe fn present_layered(
        hwnd: HWND,
        surface: &crate::subtitle_d2d::RenderedSurface,
        dst_x: i32,
        dst_y: i32,
        unlocked: bool,
        visible: bool,
    ) -> (bool, bool) {
        let (width, height) = (surface.width, surface.height);
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let want_ex = if unlocked {
                ex & !WS_EX_TRANSPARENT
            } else {
                ex | WS_EX_TRANSPARENT
            };
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let want_style = if unlocked {
                style & !WS_DISABLED
            } else {
                style | WS_DISABLED
            };
            if ex != want_ex || style != want_style {
                if ex != want_ex {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want_ex as isize);
                }
                if style != want_style {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, want_style as isize);
                }
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_NOZORDER,
                );
            }
        }
        let mut bits: *mut c_void = null_mut();
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [unsafe { std::mem::zeroed() }],
        };
        let mem_dc = unsafe { CreateCompatibleDC(null_mut()) };
        let hbmp =
            unsafe { CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if mem_dc.is_null() || hbmp.is_null() || bits.is_null() {
            unsafe {
                if !hbmp.is_null() {
                    DeleteObject(hbmp);
                }
                if !mem_dc.is_null() {
                    DeleteDC(mem_dc);
                }
            }
            return (false, false);
        }
        let old_bmp = unsafe { SelectObject(mem_dc, hbmp) };
        unsafe {
            std::ptr::copy_nonoverlapping(
                surface.bgra.as_ptr(),
                bits as *mut u8,
                surface.bgra.len(),
            );
        }

        unsafe {
            let pt_dst = POINT { x: dst_x, y: dst_y };
            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: width,
                cy: height,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let fg_before = GetForegroundWindow();
            let ok = UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &pt_dst,
                &sz,
                mem_dc,
                &pt_src,
                0,
                &blend,
                ULW_ALPHA,
            ) != 0;
            SelectObject(mem_dc, old_bmp);
            DeleteObject(hbmp);
            DeleteDC(mem_dc);
            let shown = ok
                && (visible
                    || SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    ) != 0);
            let fg_changed = fg_before != GetForegroundWindow();
            (shown, fg_changed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_warmup_requires_enabled_game_and_modern_mode() {
        let mut st = OverlayState::default();
        assert!(!st.keep_ready());
        st.game_active = true;
        assert!(!st.keep_ready());
        st.subtitle_enabled = true;
        assert!(st.keep_ready());
        st.compatibility = true;
        assert!(!st.keep_ready());
        st.compatibility = false;
        st.game_active = false;
        assert!(!st.keep_ready());
    }

    #[test]
    fn subtitle_expiry_and_invisible_lyric_changes_dont_invalidate_pixels() {
        let now = Instant::now();
        let mut st = OverlayState {
            subtitle_enabled: true,
            lyrics_enabled: true,
            dialogue: Some(DialogueSubtitle {
                speaker: "test".into(),
                body: "字幕".into(),
                expires_at: now + Duration::from_secs(5),
            }),
            ..Default::default()
        };
        let first = st.frame(now);
        st.lyrics.active = true;
        st.dialogue.as_mut().unwrap().expires_at += Duration::from_secs(2);
        for i in 0..1000 {
            st.lyrics.current_line = i.to_string();
            assert!(st.frame(now + Duration::from_secs(6)) == first);
        }
        assert_eq!(
            st.frame(now + Duration::from_secs(7))
                .unwrap()
                .content
                .main_line,
            "999"
        );
        st.compatibility = true;
        assert!(st.frame(now) != first);
        st.compatibility = false;
        st.style.pos_x = Some(100);
        assert!(st.frame(now) != first);
        st.style.pos_x = None;
        st.style.font_size += 1.0;
        assert!(st.frame(now) != first);
    }

    #[test]
    fn strip_performance_tags_and_clamp_virtual_desktop_pos() {
        assert_eq!(
            strip_performance_tags("[叹气] 小心前面 [笑]  有埋伏"),
            "小心前面 有埋伏"
        );
        // Multi-monitor virtual desktop spanning (-1920..1920, 0..1080)
        assert_eq!(
            clamp_virtual_desktop_pos(-800, 900, 400, 80, -1920, 0, 3840, 1080),
            Some((-800, 900))
        );
        // Horizontal center anchor keeps center_x fixed across short/long lyric width changes
        let (left_short, _) =
            resolve_centered_virtual_desktop_pos(960, 900, 240, 80, 0, 0, 1920, 1080).unwrap();
        let (left_long, _) =
            resolve_centered_virtual_desktop_pos(960, 900, 600, 80, 0, 0, 1920, 1080).unwrap();
        assert_eq!(left_short + 240 / 2, 960);
        assert_eq!(left_long + 600 / 2, 960);
        // Completely off-screen falls back to None
        assert_eq!(
            clamp_virtual_desktop_pos(5000, 5000, 400, 80, 0, 0, 1920, 1080),
            None
        );
    }

    #[test]
    fn dialogue_takes_priority_over_lyrics_and_unlocked_shows_guide() {
        let now = Instant::now();
        let mut st = OverlayState {
            subtitle_enabled: true,
            lyrics_enabled: true,
            unlocked: false,
            lyrics: MusicLyricSnapshot {
                active: true,
                paused: false,
                title: "晴天".into(),
                artist: "周杰伦".into(),
                current_line: "故事的小黄花".into(),
                next_line: Some("从出生那年就飘着".into()),
            },
            dialogue: Some(DialogueSubtitle {
                speaker: "Gemini".into(),
                body: "先举盾看清楚".into(),
                expires_at: now + Duration::from_secs(5),
            }),
            ..Default::default()
        };
        let dlg = resolve_render_content(&st, now).unwrap();
        assert_eq!(dlg.mode, RenderMode::Dialogue);
        assert_eq!(dlg.main_line, "先举盾看清楚");

        // Dialogue expires -> falls back to lyrics
        st.dialogue = None;
        let lyr = resolve_render_content(&st, now).unwrap();
        assert_eq!(lyr.mode, RenderMode::Lyrics);
        assert_eq!(lyr.main_line, "故事的小黄花");
        assert_eq!(lyr.sub_line, "从出生那年就飘着");

        // Paused lyrics + locked -> hidden; unlocked -> guide box
        st.lyrics.paused = true;
        assert!(resolve_render_content(&st, now).is_none());
        st.unlocked = true;
        assert_eq!(
            resolve_render_content(&st, now).unwrap().mode,
            RenderMode::UnlockGuide
        );
    }

    #[test]
    fn composition_lifecycle_reuses_surface_rebinds_after_short_idle_and_keeps_device_on_long_idle() {
        let mut lc = crate::subtitle_composition::CompositionLifecycle::default();
        // First present allocates bucketed surface (400x80 -> 512x128) and attaches content
        let (resized, rebind, cap) = lc.plan_present(400, 80, 1920, 1080);
        assert!(resized && rebind);
        assert_eq!(cap, (512, 128));
        assert!(lc.device_ready && lc.content_attached && lc.window_visible);

        // Smaller or same-size next line reuses surface without resize or rebind
        let (resized2, rebind2, cap2) = lc.plan_present(320, 80, 1920, 1080);
        assert!(!resized2 && !rebind2);
        assert_eq!(cap2, (512, 128));

        // Short idle detaches content but keeps device and window visible
        lc.on_short_idle();
        assert!(lc.device_ready && !lc.content_attached && lc.window_visible);

        // Same-size resume after short idle MUST rebind content even without resize!
        let (resized3, rebind3, _) = lc.plan_present(320, 80, 1920, 1080);
        assert!(!resized3 && rebind3);
        assert!(lc.content_attached && lc.window_visible);

        // Long idle hides window but STILL keeps device_ready = true
        lc.on_long_idle();
        assert!(lc.device_ready && !lc.content_attached && !lc.window_visible);

        // Only disable/compat/device-loss releases device
        lc.on_release(false);
        assert!(!lc.device_ready && lc.surface_cap.is_none() && !lc.window_visible);
    }

    #[cfg(windows)]
    #[test]
    fn locked_mouse_activate_returns_ma_noactivate() {
        let ma = windows_sys::Win32::UI::WindowsAndMessaging::MA_NOACTIVATE as isize;
        assert_eq!(win32::locked_mouse_activate_result(false), Some(ma));
        assert_eq!(win32::locked_mouse_activate_result(true), None);
        assert_eq!(win32::mouse_activate_result(false, false), Some(ma));
        assert_eq!(win32::mouse_activate_result(false, true), Some(ma));
        assert_eq!(win32::mouse_activate_result(true, false), Some(ma));
        assert_eq!(win32::mouse_activate_result(true, true), None);
    }

    #[test]
    fn canvas_placement_avoids_swp_for_centered_subtitles_and_clamps_right_edge() {
        use crate::subtitle_composition::CompositionLifecycle;
        let mut lc = CompositionLifecycle::default();
        let vs = (0, 0, 1920, 1080);

        // First frame (400x80) centered at x=960-200=760, y=900
        let (resized, _, cap) = lc.plan_present_canvas(400, 80, vs.2, vs.3);
        assert!(resized);
        assert_eq!(cap, (1024, 192));
        let p1 = CompositionLifecycle::plan_canvas_placement(
            false,
            resized,
            None,
            (760, 900, 400, 80),
            cap,
            vs,
        );
        assert!(p1.needs_set_window_pos);
        assert_eq!(p1.bounds, (448, 788, 1024, 192));
        assert_eq!((p1.bounds.0 + p1.dst_x, p1.bounds.1 + p1.dst_y), (760, 900));

        // Second frame (640x80) centered at x=960-320=640, y=900: inside same canvas -> ZERO SetWindowPos
        let (resized2, _, cap2) = lc.plan_present_canvas(640, 80, vs.2, vs.3);
        assert!(!resized2);
        let p2 = CompositionLifecycle::plan_canvas_placement(
            true,
            resized2,
            Some(p1.bounds),
            (640, 900, 640, 80),
            cap2,
            vs,
        );
        assert!(!p2.needs_set_window_pos);
        assert_eq!(p2.bounds, p1.bounds);
        assert_eq!((p2.bounds.0 + p2.dst_x, p2.bounds.1 + p2.dst_y), (640, 900));

        // Third frame (300x80) centered at x=960-150=810, y=900: still ZERO SetWindowPos
        let (resized3, _, cap3) = lc.plan_present_canvas(300, 80, vs.2, vs.3);
        assert!(!resized3);
        let p3 = CompositionLifecycle::plan_canvas_placement(
            true,
            resized3,
            Some(p2.bounds),
            (810, 900, 300, 80),
            cap3,
            vs,
        );
        assert!(!p3.needs_set_window_pos);
        assert_eq!((p3.bounds.0 + p3.dst_x, p3.bounds.1 + p3.dst_y), (810, 900));

        // Near right edge: must clamp bounds within [0, 1920] and never overflow
        let p_right = CompositionLifecycle::plan_canvas_placement(
            false,
            false,
            None,
            (1500, 900, 400, 80),
            cap,
            vs,
        );
        assert!(p_right.bounds.0 + p_right.bounds.2 <= vs.0 + vs.2);
        assert_eq!(
            (p_right.bounds.0 + p_right.dst_x, p_right.bounds.1 + p_right.dst_y),
            (1500, 900)
        );
    }
}
