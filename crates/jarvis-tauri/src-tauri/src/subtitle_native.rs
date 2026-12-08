//! Pure native Win32 layered overlay for movie subtitles and synced desktop lyrics.
//! Renders static 32-bit premultiplied-alpha bitmaps on CPU via Direct2D + DirectWrite + WIC
//! (`subtitle_d2d`) and presents via `UpdateLayeredWindow` only when text/style/lock state changes
//! (zero per-frame redraw, zero D3D11/WebView2 GPU contention).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jarvis_core::protocol::MusicLyricSnapshot;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, Deserialize)]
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
        if now < dlg.expires_at && (state.subtitle_enabled || dlg.speaker == "效果预览") {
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
            (format!("♪ {credit}"), state.lyrics.next_line.clone().unwrap_or_default())
        } else {
            (state.lyrics.current_line.clone(), state.lyrics.next_line.clone().unwrap_or_default())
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

#[derive(Clone)]
pub struct SubtitleOverlayController {
    inner: Arc<ControllerInner>,
}

struct ControllerInner {
    state: Mutex<OverlayState>,
    #[cfg(windows)]
    hwnd: std::sync::atomic::AtomicIsize,
}

impl SubtitleOverlayController {
    pub fn start(app: AppHandle) -> Self {
        let inner = Arc::new(ControllerInner {
            state: Mutex::new(OverlayState::default()),
            #[cfg(windows)]
            hwnd: std::sync::atomic::AtomicIsize::new(0),
        });
        let controller = Self { inner: inner.clone() };
        #[cfg(windows)]
        win32::spawn_window_thread(inner, app);
        #[cfg(not(windows))]
        let _ = app;
        controller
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
        let mut parsed = serde_json::from_str::<SubtitleStylePayload>(style_json).unwrap_or_default();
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
        }
        self.notify_refresh();
    }

    fn notify_refresh(&self) {
        #[cfg(windows)]
        {
            let raw = self.inner.hwnd.load(std::sync::atomic::Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                        raw as windows_sys::Win32::Foundation::HWND,
                        win32::WM_SUBTITLE_REFRESH,
                        0,
                        0,
                    );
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
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW,
        GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, HTCAPTION, HWND_TOPMOST, KillTimer,
        MSG, RegisterClassExW, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowLongPtrW,
        SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_APP,
        WM_DESTROY, WM_EXITSIZEMOVE, WM_NCHITTEST, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
        GWL_EXSTYLE,
    };

    pub const WM_SUBTITLE_REFRESH: u32 = WM_APP + 101;
    const TIMER_EXPIRE_ID: usize = 1;

    struct WindowContext {
        inner: Arc<ControllerInner>,
        app: AppHandle,
        renderer: crate::subtitle_d2d::D2dSubtitleRenderer,
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn spawn_window_thread(inner: Arc<ControllerInner>, app: AppHandle) {
        std::thread::Builder::new()
            .name("gamemate-subtitle-win32".into())
            .spawn(move || unsafe {
                let Ok(renderer) = crate::subtitle_d2d::D2dSubtitleRenderer::new() else {
                    return;
                };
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
                RegisterClassExW(&wc);
                let ctx = Box::into_raw(Box::new(WindowContext {
                    inner: inner.clone(),
                    app,
                    renderer,
                }));
                let ex_style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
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

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let ctx_ptr = unsafe { GetWindowLongPtrW(hwnd, -21 /* GWLP_USERDATA */) as *mut WindowContext };
        match msg {
            WM_SUBTITLE_REFRESH if !ctx_ptr.is_null() => {
                unsafe { refresh_window(hwnd, ctx_ptr) };
                0
            }
            WM_TIMER if wparam == TIMER_EXPIRE_ID && !ctx_ptr.is_null() => {
                unsafe {
                    let ctx = &*ctx_ptr;
                    KillTimer(hwnd, TIMER_EXPIRE_ID);
                    {
                        let mut st = ctx.inner.state.lock().unwrap();
                        if st.dialogue.as_ref().is_some_and(|d| Instant::now() >= d.expires_at) {
                            st.dialogue = None;
                        }
                    }
                    refresh_window(hwnd, ctx_ptr);
                }
                0
            }
            WM_NCHITTEST if !ctx_ptr.is_null() => {
                let unlocked = unsafe { (&*ctx_ptr).inner.state.lock().unwrap().unlocked };
                if unlocked { HTCAPTION as LRESULT } else { unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) } }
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

    unsafe fn refresh_window(hwnd: HWND, ctx: *mut WindowContext) {
        let (unlocked, style, content, next_expire_ms) = {
            let ctx_ref = unsafe { &*ctx };
            let mut st = ctx_ref.inner.state.lock().unwrap();
            let now = Instant::now();
            if st.dialogue.as_ref().is_some_and(|d| now >= d.expires_at) {
                st.dialogue = None;
            }
            let content = resolve_render_content(&st, now);
            let expire_ms = st.dialogue.as_ref().map(|d| {
                d.expires_at.saturating_duration_since(now).as_millis().clamp(50, 30_000) as u32
            });
            (st.unlocked, st.style.clone(), content, expire_ms)
        };

        unsafe {
            KillTimer(hwnd, TIMER_EXPIRE_ID);
            if let Some(ms) = next_expire_ms {
                SetTimer(hwnd, TIMER_EXPIRE_ID, ms, None);
            }

            let cur_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let want_ex = if unlocked {
                (cur_ex & !WS_EX_TRANSPARENT) | WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
            } else {
                cur_ex | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
            };
            if cur_ex != want_ex {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want_ex as isize);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }

        let Some(content) = content else {
            unsafe { ShowWindow(hwnd, SW_HIDE) };
            return;
        };

        unsafe {
            let ctx_ref = &*ctx;
            render_and_present(hwnd, &ctx_ref.renderer, unlocked, &style, &content);
        }
    }

    unsafe fn render_and_present(
        hwnd: HWND,
        renderer: &crate::subtitle_d2d::D2dSubtitleRenderer,
        unlocked: bool,
        style: &SubtitleStylePayload,
        content: &RenderContent,
    ) {
        let Ok(surface) = renderer.render(unlocked, style, content) else {
            return;
        };
        let width = surface.width;
        let height = surface.height;
        if width <= 0 || height <= 0 {
            return;
        }
        let hdc_screen = unsafe { GetDC(null_mut()) };
        if hdc_screen.is_null() {
            return;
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
        let mem_dc = unsafe { CreateCompatibleDC(hdc_screen) };
        let hbmp = unsafe { CreateDIBSection(hdc_screen, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if mem_dc.is_null() || hbmp.is_null() || bits.is_null() {
            unsafe {
                if !hbmp.is_null() { DeleteObject(hbmp); }
                if !mem_dc.is_null() { DeleteDC(mem_dc); }
                ReleaseDC(null_mut(), hdc_screen);
            }
            return;
        }
        let old_bmp = unsafe { SelectObject(mem_dc, hbmp) };
        unsafe {
            std::ptr::copy_nonoverlapping(
                surface.bgra.as_ptr(),
                bits as *mut u8,
                surface.bgra.len(),
            );
        }

        // Compute destination position: custom dragged pos (validated against virtual desktop) or primary bottom-center.
        let (dst_x, dst_y) = unsafe {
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
        };

        unsafe {
            let pt_dst = POINT { x: dst_x, y: dst_y };
            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE { cx: width, cy: height };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                hdc_screen,
                &pt_dst,
                &sz,
                mem_dc,
                &pt_src,
                0,
                &blend,
                ULW_ALPHA,
            );
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );

            SelectObject(mem_dc, old_bmp);
            DeleteObject(hbmp);
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), hdc_screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_performance_tags_and_clamp_virtual_desktop_pos() {
        assert_eq!(strip_performance_tags("[叹气] 小心前面 [笑]  有埋伏"), "小心前面 有埋伏");
        // Multi-monitor virtual desktop spanning (-1920..1920, 0..1080)
        assert_eq!(clamp_virtual_desktop_pos(-800, 900, 400, 80, -1920, 0, 3840, 1080), Some((-800, 900)));
        // Horizontal center anchor keeps center_x fixed across short/long lyric width changes
        let (left_short, _) = resolve_centered_virtual_desktop_pos(960, 900, 240, 80, 0, 0, 1920, 1080).unwrap();
        let (left_long, _) = resolve_centered_virtual_desktop_pos(960, 900, 600, 80, 0, 0, 1920, 1080).unwrap();
        assert_eq!(left_short + 240 / 2, 960);
        assert_eq!(left_long + 600 / 2, 960);
        // Completely off-screen falls back to None
        assert_eq!(clamp_virtual_desktop_pos(5000, 5000, 400, 80, 0, 0, 1920, 1080), None);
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
        assert_eq!(resolve_render_content(&st, now).unwrap().mode, RenderMode::UnlockGuide);
    }
}
