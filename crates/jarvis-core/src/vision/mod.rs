//! Vision pipeline: zero-injection DXGI Desktop Duplication (+ GDI fallback),
//! DXGI HDR display detection, real IEEE-754 f16 scRGB -> ACES HDR->SDR tone mapping,
//! 1280px smart downscaling, Boss HP bar detection, and Level 1 low-res death matching.

pub mod combat;
pub mod death;
#[cfg(any(windows, test))]
pub(crate) mod dice_frame;
pub(crate) mod dice_hud;
pub(crate) mod ring_buffer;

pub(crate) use ring_buffer::{BufferedKeyframe, FrameRingBuffer};

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_CAPTURE_WIDTH: u32 = 864;
const FALLBACK_COMPACT_WIDTH: u32 = 640;
const MAX_CAPTURE_PNG_BYTES: usize = 850_000;
const MAX_KEPT_CAPTURES: usize = 12;

#[derive(Debug, Clone)]
pub struct CaptureResult {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub elapsed_ms: u64,
    pub hdr_detected: bool,
    pub capture_backend: String,
    pub in_boss_combat: bool,
    pub(crate) thumb: Option<GrayThumb>,
}

#[cfg(any(windows, test))]
fn is_wuthering_cloud_title(title: &str) -> bool {
    const TITLES: [&str; 3] = ["云·鸣潮 - Wuthering Waves", "云·鸣潮", "云鸣潮 - Wuthering Waves"];
    const BROWSERS: [&str; 3] = [" - Microsoft Edge", " - Google Chrome", " — Mozilla Firefox"];
    let title = title.trim().trim_end_matches('。');
    TITLES.contains(&title)
        || BROWSERS.iter().any(|suffix| title.strip_suffix(suffix).is_some_and(|text| TITLES.contains(&text.trim())))
}

#[cfg(windows)]
pub(crate) fn foreground_wuthering_cloud_pid() -> Option<u32> {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};
    let window = unsafe { GetForegroundWindow() };
    if window.is_invalid() {
        return None;
    }
    let mut buffer = [0u16; 160];
    let length = unsafe { GetWindowTextW(window, &mut buffer) };
    if length <= 0 || !is_wuthering_cloud_title(&String::from_utf16_lossy(&buffer[..length as usize])) {
        return None;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

#[cfg(not(windows))]
pub(crate) fn foreground_wuthering_cloud_pid() -> Option<u32> {
    None
}

/// In-memory only. The right-side detail card excludes animated character previews.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GrayThumb(pub(crate) Vec<u8>);

pub(crate) fn gray_thumb(rgba: &[u8], width: u32, height: u32) -> Option<GrayThumb> {
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4
        || is_frame_all_black(rgba) { return None; }
    let mut gray = Vec::with_capacity(160 * 90);
    for y in 0..90u32 {
        for x in 0..160u32 {
            let i = ((y * height / 90) * width + x * width / 160) as usize * 4;
            gray.push(((rgba[i] as u32 * 77 + rgba[i + 1] as u32 * 150 + rgba[i + 2] as u32 * 29) >> 8) as u8);
        }
    }
    Some(GrayThumb(gray))
}

/// None is untrusted, never evidence that the page is unchanged.
pub(crate) fn detail_changed(a: &GrayThumb, b: &GrayThumb) -> Option<bool> {
    if a.0.len() != 160 * 90 || b.0.len() != 160 * 90 { return None; }
    let mut sum = 0u64;
    let mut changed = 0usize;
    let mut count = 0usize;
    for y in 7..83 { // y=.08-.92
        for x in 88..157 { // x=.55-.98
            let d = a.0[y * 160 + x].abs_diff(b.0[y * 160 + x]);
            sum += d as u64;
            changed += usize::from(d >= 18);
            count += 1;
        }
    }
    Some(sum as f64 / count as f64 >= 2.0 || changed as f64 / count as f64 >= 0.015)
}

/// Full-frame change detector for modals and page switches that may sit outside the right-hand card.
pub(crate) fn frame_changed(a: &GrayThumb, b: &GrayThumb) -> Option<bool> {
    const TOTAL: usize = 160 * 90;
    if a.0.len() != TOTAL || b.0.len() != TOTAL {
        return None;
    }
    let mut sum = 0u64;
    let mut changed = 0usize;
    for (pa, pb) in a.0.iter().zip(b.0.iter()) {
        let d = pa.abs_diff(*pb);
        sum += d as u64;
        changed += usize::from(d >= 18);
    }
    Some(sum as f64 / TOTAL as f64 >= 3.5 || changed as f64 / TOTAL as f64 >= 0.035)
}

#[cfg(windows)]
fn build_keyframe(
    raw_rgba: &[u8],
    raw_w: u32,
    raw_h: u32,
    hdr: bool,
    target: (u32, bool),
    thumb: GrayThumb,
    now_ms: u64,
) -> Result<BufferedKeyframe, String> {
    let (w, h, rgba) = downsample_rgba_max_width(raw_rgba, raw_w, raw_h, 1920);
    let png = encode_rgba_as_rgb_png(&rgba, w, h)?;
    Ok(BufferedKeyframe {
        captured_at_ms: now_ms,
        target,
        thumb,
        png: Arc::from(png),
        width: w,
        height: h,
        hdr,
    })
}

#[cfg(windows)]
pub(crate) fn sample_foreground_to_ring_buffer(
    pid: u32,
    cloud_tab: bool,
    buffer: &std::sync::Mutex<FrameRingBuffer>,
    now_ms: u64,
) -> Option<GrayThumb> {
    let ((raw_w, raw_h, raw_rgba, _), hdr) = capture_foreground_pixels(pid, cloud_tab).ok()?;
    let thumb = gray_thumb(&raw_rgba, raw_w, raw_h)?;
    let target = (pid, cloud_tab);
    let expected_gen = buffer
        .lock()
        .ok()
        .and_then(|mut guard| guard.begin_sample(target, thumb.clone(), now_ms));
    if let Some(expected_gen) = expected_gen
        && let Ok(keyframe) = build_keyframe(&raw_rgba, raw_w, raw_h, hdr, target, thumb.clone(), now_ms)
        && let Ok(mut guard) = buffer.lock()
    {
        guard.commit_keyframe(expected_gen, keyframe);
    }
    Some(thumb)
}

#[cfg(not(windows))]
pub(crate) fn sample_foreground_to_ring_buffer(
    _pid: u32,
    _cloud_tab: bool,
    _buffer: &std::sync::Mutex<FrameRingBuffer>,
    _now_ms: u64,
) -> Option<GrayThumb> {
    None
}

#[cfg(windows)]
pub(crate) fn capture_foreground_thumb(pid: u32, cloud_tab: bool) -> Result<GrayThumb, String> {
    let ((w, h, rgba, _), _) = capture_foreground_pixels(pid, cloud_tab)?;
    gray_thumb(&rgba, w, h).ok_or_else(|| "untrusted game frame".into())
}

#[cfg(not(windows))]
pub(crate) fn capture_foreground_thumb(_pid: u32, _cloud_tab: bool) -> Result<GrayThumb, String> {
    Err("Screen capture is only implemented on Windows".into())
}

#[cfg(windows)]
pub(crate) fn capture_foreground_keyframe(
    pid: u32,
    cloud_tab: bool,
    now_ms: u64,
) -> Result<BufferedKeyframe, String> {
    let ((w, h, rgba, _), hdr) = capture_foreground_pixels(pid, cloud_tab)?;
    let thumb = gray_thumb(&rgba, w, h).ok_or("untrusted game frame")?;
    build_keyframe(&rgba, w, h, hdr, (pid, cloud_tab), thumb, now_ms)
}

#[cfg(not(windows))]
pub(crate) fn capture_foreground_keyframe(
    _pid: u32,
    _cloud_tab: bool,
    _now_ms: u64,
) -> Result<BufferedKeyframe, String> {
    Err("Screen capture is only implemented on Windows".into())
}

pub fn default_capture_dir() -> Result<PathBuf, String> {
    let base =
        dirs::data_local_dir().ok_or_else(|| "Unable to resolve local data dir".to_string())?;
    Ok(base.join("GameJarvis").join("captures"))
}

/// Convert IEEE-754 binary16 (half-precision float) to f32 for `DXGI_FORMAT_R16G16B16A16_FLOAT` HDR frames.
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) as u32) << 31;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let frac = (bits & 0x03FF) as u32;

    if exp == 0 {
        if frac == 0 {
            return f32::from_bits(sign);
        }
        // Subnormal half-float
        let val = (frac as f32) * (2.0_f32.powi(-24));
        return if sign != 0 { -val } else { val };
    }
    if exp == 31 {
        let f_bits = sign | 0x7F80_0000 | (frac << 13);
        return f32::from_bits(f_bits);
    }

    let f_exp = (exp + (127 - 15)) << 23;
    let f_frac = frac << 13;
    f32::from_bits(sign | f_exp | f_frac)
}

/// ACES filmic approximation + sRGB transfer curve to compress wide-luminance HDR
/// linear RGB values (>1.0) into crisp, readable 8-bit sRGB without clipping UI text.
pub fn tone_map_hdr_linear_to_srgb8(r: f32, g: f32, b: f32) -> [u8; 3] {
    fn map_channel(x: f32) -> u8 {
        let clamped = x.max(0.0);
        // ACES filmic tone map
        let a = 2.51_f32;
        let b = 0.03_f32;
        let c = 2.43_f32;
        let d = 0.59_f32;
        let e = 0.14_f32;
        let mapped = ((clamped * (a * clamped + b)) / (clamped * (c * clamped + d) + e))
            .clamp(0.0, 1.0);
        // Linear -> sRGB gamma
        let srgb = if mapped <= 0.0031308 {
            mapped * 12.92
        } else {
            1.055 * mapped.powf(1.0 / 2.4) - 0.055
        };
        (srgb.clamp(0.0, 1.0) * 255.0).round() as u8
    }
    [map_channel(r), map_channel(g), map_channel(b)]
}

/// Gentle highlight shoulder compression for 8-bit buffers captured while Windows HDR is enabled.
fn compress_sdr_hdr_highlights(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        for ch in &mut px[0..3] {
            let v = *ch as f32 / 255.0;
            // Compress over-bright top 25% gently to keep crisp white UI text readable
            let out = if v > 0.72 {
                0.72 + (v - 0.72) * 0.68
            } else {
                v
            };
            *ch = (out.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
}

/// Downsample RGBA frame to `<= max_width` preserving aspect ratio (fast 2x2/area box sampling).
pub fn downsample_rgba_max_width(
    rgba: &[u8],
    width: u32,
    height: u32,
    max_width: u32,
) -> (u32, u32, Vec<u8>) {
    if width <= max_width || width == 0 || height == 0 || max_width == 0 {
        return (width, height, rgba.to_vec());
    }

    let dst_w = max_width;
    let dst_h = (((height as u64) * (dst_w as u64)) / (width as u64)).max(1) as u32;
    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];

    for dy in 0..dst_h {
        let sy0 = ((dy as u64) * (height as u64) / (dst_h as u64)) as u32;
        let sy1 = ((((dy + 1) as u64) * (height as u64) / (dst_h as u64)) as u32)
            .max(sy0 + 1)
            .min(height);
        for dx in 0..dst_w {
            let sx0 = ((dx as u64) * (width as u64) / (dst_w as u64)) as u32;
            let sx1 = ((((dx + 1) as u64) * (width as u64) / (dst_w as u64)) as u32)
                .max(sx0 + 1)
                .min(width);

            let mut r_sum = 0u32;
            let mut g_sum = 0u32;
            let mut b_sum = 0u32;
            let mut count = 0u32;

            for sy in sy0..sy1 {
                let row_off = (sy * width) as usize;
                for sx in sx0..sx1 {
                    let idx = (row_off + sx as usize) * 4;
                    r_sum += rgba[idx] as u32;
                    g_sum += rgba[idx + 1] as u32;
                    b_sum += rgba[idx + 2] as u32;
                    count += 1;
                }
            }

            let dst_idx = ((dy * dst_w + dx) * 4) as usize;
            let c = count.max(1);
            out[dst_idx] = (r_sum / c) as u8;
            out[dst_idx + 1] = (g_sum / c) as u8;
            out[dst_idx + 2] = (b_sum / c) as u8;
            out[dst_idx + 3] = 255;
        }
    }

    (dst_w, dst_h, out)
}

#[cfg(windows)]
pub fn detect_display_hdr() -> bool {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    };
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory6, IDXGIOutput6};

    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory6>() else {
            return false;
        };
        let mut adapter_idx = 0;
        while let Ok(adapter) = factory.EnumAdapters1(adapter_idx) {
            let mut output_idx = 0;
            while let Ok(output) = adapter.EnumOutputs(output_idx) {
                if let Ok(output6) = output.cast::<IDXGIOutput6>() {
                    if let Ok(desc) = output6.GetDesc1() {
                        if desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                            || desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709
                        {
                            return true;
                        }
                    }
                }
                output_idx += 1;
            }
            adapter_idx += 1;
        }
    }
    false
}

#[cfg(not(windows))]
pub fn detect_display_hdr() -> bool {
    false
}

pub fn is_frame_all_black(rgba: &[u8]) -> bool {
    if rgba.len() < 4 {
        return true;
    }
    let pixel_count = rgba.len() / 4;
    let step = (pixel_count / 256).max(1);
    for idx in (0..pixel_count).step_by(step) {
        let off = idx * 4;
        if rgba[off] > 1 || rgba[off + 1] > 1 || rgba[off + 2] > 1 {
            return false;
        }
    }
    true
}

#[cfg(windows)]
fn capture_via_dxgi_duplication(
    hdr_detected: bool,
) -> Result<(u32, u32, Vec<u8>, &'static str), String> {
    use windows::core::Interface;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
        D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM,
    };
    use windows::Win32::Graphics::Dxgi::{
        IDXGIDevice, IDXGIOutput1, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    };

    unsafe {
        let mut device_opt: Option<ID3D11Device> = None;
        let mut context_opt: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device_opt),
            None,
            Some(&mut context_opt),
        )
        .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;

        let device = device_opt.ok_or_else(|| "D3D11 device missing".to_string())?;
        let context = context_opt.ok_or_else(|| "D3D11 context missing".to_string())?;

        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|e| format!("cast IDXGIDevice failed: {e}"))?;
        let adapter = dxgi_device
            .GetAdapter()
            .map_err(|e| format!("GetAdapter failed: {e}"))?;
        let output = adapter
            .EnumOutputs(0)
            .map_err(|e| format!("EnumOutputs(0) failed: {e}"))?;
        let output1: IDXGIOutput1 = output
            .cast()
            .map_err(|e| format!("cast IDXGIOutput1 failed: {e}"))?;
        let duplication = output1
            .DuplicateOutput(&device)
            .map_err(|e| format!("DuplicateOutput failed: {e}"))?;

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource_opt: Option<IDXGIResource> = None;
        let mut acquired = false;
        for attempt in 0..6 {
            match duplication.AcquireNextFrame(120, &mut frame_info, &mut resource_opt) {
                Ok(()) => {
                    if frame_info.LastPresentTime == 0 && attempt < 5 {
                        let _ = duplication.ReleaseFrame();
                        resource_opt = None;
                        std::thread::sleep(std::time::Duration::from_millis(35));
                        continue;
                    }
                    acquired = true;
                    break;
                }
                Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(err) => {
                    return Err(format!("AcquireNextFrame failed: {err}"));
                }
            }
        }
        if !acquired {
            return Err("DXGI AcquireNextFrame timed out on static desktop".to_string());
        }

        let decode_result = (|| -> Result<(u32, u32, Vec<u8>, &'static str), String> {
            let resource = resource_opt.ok_or_else(|| "DXGI resource missing".to_string())?;
            let tex: ID3D11Texture2D = resource
                .cast()
                .map_err(|e| format!("cast ID3D11Texture2D failed: {e}"))?;

            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let width = desc.Width;
            let height = desc.Height;
            if width == 0 || height == 0 {
                return Err("DXGI frame has zero dimension".to_string());
            }

            let mut staging_desc = desc;
            staging_desc.Usage = D3D11_USAGE_STAGING;
            staging_desc.BindFlags = 0;
            staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            staging_desc.MiscFlags = 0;

            let mut staging_opt: Option<ID3D11Texture2D> = None;
            device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging_opt))
                .map_err(|e| format!("CreateTexture2D staging failed: {e}"))?;
            let staging = staging_opt.ok_or_else(|| "Staging texture missing".to_string())?;

            context.CopyResource(&staging, &tex);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| format!("Map staging texture failed: {e}"))?;

            let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
            let pitch = mapped.RowPitch as usize;
            let src_base = mapped.pData as *const u8;

            let backend_label = if desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
                for y in 0..height as usize {
                    let row_ptr = src_base.add(y * pitch);
                    let row_slice = std::slice::from_raw_parts(row_ptr, (width as usize) * 8);
                    let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
                    for x in 0..width as usize {
                        let o = x * 8;
                        let r = f16_to_f32(u16::from_le_bytes([row_slice[o], row_slice[o + 1]]));
                        let g =
                            f16_to_f32(u16::from_le_bytes([row_slice[o + 2], row_slice[o + 3]]));
                        let b =
                            f16_to_f32(u16::from_le_bytes([row_slice[o + 4], row_slice[o + 5]]));
                        let mapped_rgb = tone_map_hdr_linear_to_srgb8(r, g, b);
                        let d = x * 4;
                        dst_row[d] = mapped_rgb[0];
                        dst_row[d + 1] = mapped_rgb[1];
                        dst_row[d + 2] = mapped_rgb[2];
                        dst_row[d + 3] = 255;
                    }
                }
                "DXGI HDR->SDR(f16 ACES)"
            } else if desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
                || desc.Format == DXGI_FORMAT_R8G8B8A8_UNORM
            {
                let swap_br = desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM;
                for y in 0..height as usize {
                    let row_ptr = src_base.add(y * pitch);
                    let row_slice = std::slice::from_raw_parts(row_ptr, (width as usize) * 4);
                    let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
                    for x in 0..width as usize {
                        let o = x * 4;
                        if swap_br {
                            dst_row[o] = row_slice[o + 2];
                            dst_row[o + 1] = row_slice[o + 1];
                            dst_row[o + 2] = row_slice[o];
                        } else {
                            dst_row[o] = row_slice[o];
                            dst_row[o + 1] = row_slice[o + 1];
                            dst_row[o + 2] = row_slice[o + 2];
                        }
                        dst_row[o + 3] = 255;
                    }
                }
                if hdr_detected {
                    compress_sdr_hdr_highlights(&mut rgba);
                    "DXGI HDR校准"
                } else {
                    "DXGI 抓帧"
                }
            } else {
                context.Unmap(&staging, 0);
                return Err(format!("Unsupported DXGI format: {:?}", desc.Format));
            };

            context.Unmap(&staging, 0);
            if is_frame_all_black(&rgba) {
                return Err("DXGI frame is completely black; falling back to GDI".to_string());
            }
            Ok((width, height, rgba, backend_label))
        })();

        let _ = duplication.ReleaseFrame();
        decode_result
    }
}

#[cfg(windows)]
fn capture_via_gdi_fallback(hdr_detected: bool) -> Result<(u32, u32, Vec<u8>, &'static str), String> {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    capture_gdi_region(0, 0, width, height, hdr_detected)
}

#[cfg(windows)]
fn capture_gdi_region(x: i32, y: i32, width: i32, height: i32, hdr_detected: bool)
    -> Result<(u32, u32, Vec<u8>, &'static str), String>
{
    capture_dc(None, x, y, width, height, hdr_detected)
}

// Strict single-window path. Never retry with a display DC or DXGI desktop duplication.
#[cfg(windows)]
fn verified_window_pixels(pid:u32, hwnd:usize, raw:bool) -> Option<(u32,u32,Vec<u8>)> {
    use windows::Win32::{Foundation::{HWND, RECT}, UI::WindowsAndMessaging::{GetForegroundWindow,GetWindowThreadProcessId,GetClientRect,IsIconic}};
    let window=HWND(hwnd as _);
    let bounds=|| unsafe {
        let mut owner=0;
        let mut rect=RECT::default();
        GetWindowThreadProcessId(window,Some(&mut owner));
        GetClientRect(window,&mut rect).ok()?;
        (owner==pid && !window.is_invalid() && GetForegroundWindow()==window && !IsIconic(window).as_bool()
            && rect.right>=480 && rect.bottom>=270 && i64::from(rect.right)*i64::from(rect.bottom)<=34_000_000)
            .then_some((rect.right,rect.bottom))
    };
    let (width,height)=bounds()?;
    let (w,h,rgba,_)=capture_dc_inner(Some(window),0,0,width,height,false,raw).ok()?;
    if bounds()? != (width,height) {return None}
    Some((w,h,rgba))
}

#[cfg(windows)]
pub(crate) fn auto_dice_scene(pid: u32) -> dice_hud::Scene {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let hwnd = unsafe { GetForegroundWindow() }.0 as usize;
    let hdr = detect_display_hdr();
    // On HDR displays, prefer DXGI Desktop Duplication + ACES HDR->SDR tone mapping cropped strictly
    // to the verified foreground game window so bright dice HUD glyphs do not clip or wash out.
    if hdr
        && let Ok(((w, h, rgba, _), _)) = foreground_pixels(pid, false, true)
    {
        return dice_hud::read_rgba(w, h, &rgba);
    }
    // Fast SDR path: single-window GDI DC in BGRA (~1-3 ms). If exclusive fullscreen / DX12 flip
    // yields an all-black frame or fails, automatically fall back to DXGI cropped to the game window.
    if let Some((w, h, bgra)) = verified_window_pixels(pid, hwnd, true)
        && !is_frame_all_black(&bgra)
    {
        return dice_hud::read_bgra(w, h, &bgra);
    }
    if let Ok(((w, h, rgba, _), _)) = foreground_pixels(pid, false, true) {
        return dice_hud::read_rgba(w, h, &rgba);
    }
    dice_hud::Scene::Away
}

#[cfg(windows)]
pub(crate) fn single_game_frame(pid:u32, hwnd:usize) -> Option<BufferedKeyframe> {
    let (w,h,rgba)=verified_window_pixels(pid,hwnd,false)?;
    let thumb=gray_thumb(&rgba,w,h)?;
    build_keyframe(&rgba,w,h,false,(pid,false),thumb,0).ok()
}
#[cfg(not(windows))]
pub(crate) fn single_game_frame(_:u32,_:usize)->Option<BufferedKeyframe>{None}

#[cfg(windows)]
fn capture_dc(window:Option<windows::Win32::Foundation::HWND>, x: i32, y: i32, width: i32, height: i32, hdr_detected: bool)
    -> Result<(u32, u32, Vec<u8>, &'static str), String>
{
    capture_dc_inner(window,x,y,width,height,hdr_detected,false)
}

#[cfg(windows)]
fn capture_dc_inner(window:Option<windows::Win32::Foundation::HWND>, x: i32, y: i32, width: i32, height: i32, hdr_detected: bool, raw:bool)
    -> Result<(u32, u32, Vec<u8>, &'static str), String>
{
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    unsafe {
        if width <= 0 || height <= 0 {
            return Err("Invalid primary screen dimensions".to_string());
        }

        let hdc_screen = GetDC(window);
        if hdc_screen.is_invalid() {
            return Err("GetDC(None) failed".to_string());
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        let hbm = CreateCompatibleBitmap(hdc_screen, width, height);
        if hdc_mem.is_invalid() || hbm.is_invalid() {
            if !hbm.is_invalid() {
                let _ = DeleteObject(hbm.into());
            }
            if !hdc_mem.is_invalid() {
                let _ = DeleteDC(hdc_mem);
            }
            let _ = ReleaseDC(window, hdc_screen);
            return Err("CreateCompatibleDC / Bitmap failed".to_string());
        }

        let old_obj = SelectObject(hdc_mem, hbm.into());
        let blt_res = BitBlt(hdc_mem, 0, 0, width, height, Some(hdc_screen), x, y, SRCCOPY);
        if let Err(err) = blt_res {
            SelectObject(hdc_mem, old_obj);
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(hdc_mem);
            let _ = ReleaseDC(window, hdc_screen);
            return Err(format!("BitBlt failed: {err}"));
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = GetDIBits(
            hdc_mem,
            hbm,
            0,
            height as u32,
            Some(buf.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(hdc_mem, old_obj);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc_mem);
        let _ = ReleaseDC(window, hdc_screen);

        if lines == 0 {
            return Err("GetDIBits failed".to_string());
        }

        if raw { return Ok((width as u32,height as u32,buf,"GDI BGRA")); }
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        if hdr_detected {
            compress_sdr_hdr_highlights(&mut buf);
        }
        let label = if hdr_detected {
            "GDI HDR兜底"
        } else {
            "GDI 兜底"
        };
        Ok((width as u32, height as u32, buf, label))
    }
}

fn cleanup_old_captures(output_dir: &Path, keep_path: &Path) {
    let Ok(entries) = fs::read_dir(output_dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file() {
                return None;
            }
            let name = p.file_name()?.to_str()?;
            if !name.starts_with("capture_") || !name.ends_with(".png") {
                return None;
            }
            let mtime = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            Some((mtime, p))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in files.into_iter().skip(MAX_KEPT_CAPTURES) {
        if p != keep_path {
            let _ = fs::remove_file(p);
        }
    }
}

pub fn encode_rgba_as_rgb_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let pixel_count = (width as usize).saturating_mul(height as usize);
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    for px in rgba.chunks_exact(4).take(pixel_count) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("png header error: {e}"))?;
        writer
            .write_image_data(&rgb)
            .map_err(|e| format!("png encode error: {e}"))?;
    }
    Ok(out)
}

#[cfg(windows)]
pub fn capture_primary_screen_png(output_dir: &Path) -> Result<CaptureResult, String> {
    let started = Instant::now();
    let hdr_detected = detect_display_hdr();

    let pixels = capture_via_dxgi_duplication(hdr_detected)
        .or_else(|_| capture_via_gdi_fallback(hdr_detected))?;
    save_capture(output_dir, pixels, hdr_detected, false, started)
}

#[cfg(windows)]
pub(crate) fn capture_foreground_game_detail(output_dir: &Path, pid: u32, cloud_tab: bool)
    -> Result<CaptureResult, String>
{
    let started = Instant::now();
    let (pixels, hdr) = capture_foreground_pixels(pid, cloud_tab)?;
    save_capture(output_dir, pixels, hdr, true, started)
}

// Keep the combat detector and compact encoding, but never substitute the
// desktop or a cached frame when a voice question targets the running game.
#[cfg(windows)]
pub(crate) fn capture_foreground_game_scene(output_dir: &Path, pid: u32) -> Result<CaptureResult, String> {
    let started = Instant::now();
    let (pixels, hdr) = capture_foreground_pixels(pid, false)?;
    save_capture(output_dir, pixels, hdr, false, started)
}

#[cfg(not(windows))]
pub(crate) fn capture_foreground_game_scene(_: &Path, _: u32) -> Result<CaptureResult, String> {
    Err("foreground capture requires Windows".into())
}

#[cfg(windows)]
pub(crate) fn dice_pixels(pid:u32)->Result<(u32,u32,Vec<u8>),String>{
    let ((w,h,pixels,_),_)=foreground_pixels(pid,false,false)?;
    Ok((w,h,pixels))
}
#[cfg(windows)]
fn capture_foreground_pixels(pid:u32,cloud_tab:bool)->Result<((u32,u32,Vec<u8>,&'static str),bool),String>{
    foreground_pixels(pid,cloud_tab,true)
}
#[cfg(windows)]
fn foreground_pixels(pid: u32, cloud_tab: bool, allow_desktop:bool)
    -> Result<((u32, u32, Vec<u8>, &'static str), bool), String>
{
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetClientRect, GetForegroundWindow,
        GetWindowLongW, GetWindowThreadProcessId, WS_CAPTION};

    if cloud_tab && foreground_wuthering_cloud_pid() != Some(pid) {
        return Err("the cloud game tab is no longer in the foreground".into());
    }
    let (window, region, primary) = unsafe {
        let window = GetForegroundWindow();
        let mut foreground_pid = 0;
        if window.is_invalid() || GetWindowThreadProcessId(window, Some(&mut foreground_pid)) == 0
            || foreground_pid != pid
        {
            return Err("game is not in the foreground".into());
        }
        let mut client = RECT::default();
        GetClientRect(window, &mut client).map_err(|error| format!("read game bounds: {error}"))?;
        let mut top_left = POINT { x: client.left, y: client.top };
        let mut bottom_right = POINT { x: client.right, y: client.bottom };
        let mut monitor = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !ClientToScreen(window, &mut top_left).as_bool() || !ClientToScreen(window, &mut bottom_right).as_bool()
            || !GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONULL), &mut monitor).as_bool()
        {
            return Err("cannot locate game on its display".into());
        }
        let bounds = monitor.rcMonitor;
        if cloud_tab && (GetWindowLongW(window, GWL_STYLE) as u32 & WS_CAPTION.0 != 0
            || top_left.x > bounds.left || top_left.y > bounds.top
            || bottom_right.x < bounds.right || bottom_right.y < bounds.bottom)
        {
            return Err("the cloud game tab is not fullscreen".into());
        }
        let region = RECT {
            left: top_left.x.max(bounds.left), top: top_left.y.max(bounds.top),
            right: bottom_right.x.min(bounds.right), bottom: bottom_right.y.min(bounds.bottom),
        };
        (window, region, monitor.dwFlags & 1 != 0)
    };
    let width = region.right - region.left;
    let height = region.bottom - region.top;
    if width < 320 || height < 180 {
        return Err("game window is too small to read".into());
    }
    let hdr = primary && detect_display_hdr();
    let mut pixels = if allow_desktop && hdr {
        // On HDR monitors, capture via DXGI f16 scRGB + ACES tone mapping first to avoid washed-out GDI pixels.
        match capture_via_dxgi_duplication(true) {
            Ok((w, h, rgba, backend))
                if region.left >= 0
                    && region.top >= 0
                    && region.right as u32 <= w
                    && region.bottom as u32 <= h =>
            {
                let crop = rgba
                    .chunks_exact(w as usize * 4)
                    .skip(region.top as usize)
                    .take(height as usize)
                    .flat_map(|row| &row[region.left as usize * 4..region.right as usize * 4])
                    .copied()
                    .collect();
                (width as u32, height as u32, crop, backend)
            }
            _ => capture_gdi_region(region.left, region.top, width, height, hdr)?,
        }
    } else {
        capture_gdi_region(region.left, region.top, width, height, hdr)?
    };
    // Exclusive fullscreen can produce a blank GDI frame.
    if allow_desktop && primary && pixels.2.chunks_exact(4).all(|p| p[..3] == [0, 0, 0]) {
        pixels = capture_via_dxgi_duplication(hdr)?;
        let (w, h, rgba, backend) = pixels;
        if region.left < 0 || region.top < 0 || region.right as u32 > w || region.bottom as u32 > h {
            return Err("game bounds exceed the captured display".into());
        }
        let crop = rgba.chunks_exact(w as usize * 4)
            .skip(region.top as usize).take(height as usize)
            .flat_map(|row| &row[region.left as usize * 4..region.right as usize * 4])
            .copied().collect();
        pixels = (width as u32, height as u32, crop, backend);
    }
    if unsafe { GetForegroundWindow() } != window
        || (cloud_tab && foreground_wuthering_cloud_pid() != Some(pid))
        || !pixels.2.chunks_exact(4).any(|p| p[..3] != [0, 0, 0])
    {
        return Err("game focus changed or the captured frame is blank".into());
    }
    Ok((pixels, hdr))
}

#[cfg(not(windows))]
pub(crate) fn capture_foreground_game_detail(_output_dir: &Path, _pid: u32, _cloud_tab: bool) -> Result<CaptureResult, String> {
    Err("Screen capture is only implemented on Windows".to_string())
}

#[cfg(windows)]
fn save_capture(
    output_dir: &Path, pixels: (u32, u32, Vec<u8>, &'static str),
    hdr_detected: bool, detail: bool, started: Instant,
) -> Result<CaptureResult, String> {
    fs::create_dir_all(output_dir).map_err(|e| format!("create capture dir failed: {e}"))?;
    let (raw_w, raw_h, raw_rgba, backend_label) = pixels;
    let in_boss_combat = !detail && combat::detect_boss_health_bar_rgba(&raw_rgba, raw_w, raw_h).in_boss_combat;
    let max_width = if detail { 1920 } else { MAX_CAPTURE_WIDTH };
    let (mut width, mut height, rgba) =
        downsample_rgba_max_width(&raw_rgba, raw_w, raw_h, max_width);
    let mut png_bytes = encode_rgba_as_rgb_png(&rgba, width, height)?;

    if !detail && png_bytes.len() > MAX_CAPTURE_PNG_BYTES && width > FALLBACK_COMPACT_WIDTH {
        let (cw, ch, c_rgba) =
            downsample_rgba_max_width(&raw_rgba, raw_w, raw_h, FALLBACK_COMPACT_WIDTH);
        if let Ok(compact_png) = encode_rgba_as_rgb_png(&c_rgba, cw, ch) {
            width = cw;
            height = ch;
            png_bytes = compact_png;
        }
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let file_path = output_dir.join(format!("capture_{ts}.png"));
    fs::write(&file_path, &png_bytes).map_err(|e| format!("write capture png failed: {e}"))?;
    cleanup_old_captures(output_dir, &file_path);

    Ok(CaptureResult {
        path: file_path,
        width,
        height,
        elapsed_ms: started.elapsed().as_millis() as u64,
        hdr_detected,
        capture_backend: backend_label.to_string(),
        in_boss_combat,
        thumb: gray_thumb(&raw_rgba, raw_w, raw_h),
    })
}

#[cfg(not(windows))]
pub fn capture_primary_screen_png(_output_dir: &Path) -> Result<CaptureResult, String> {
    Err("Screen capture is only implemented on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_is_small_and_rejects_black_or_malformed_frames() {
        assert!(gray_thumb(&[], 0, 0).is_none());
        assert!(gray_thumb(&[0; 16], 2, 2).is_none());
        assert!(gray_thumb(&[20; 15], 2, 2).is_none());
        let thumb = gray_thumb(&vec![100; 640 * 360 * 4], 640, 360).unwrap();
        assert_eq!(thumb.0.len(), 160 * 90);
        assert!(thumb.0.iter().all(|v| *v == 100));
    }

    #[test]
    fn right_detail_roi_ignores_left_animation_but_detects_card_change() {
        let base = GrayThumb(vec![20; 160 * 90]);
        let mut left = base.clone();
        for y in 0..90 { for x in 0..85 { left.0[y * 160 + x] = 200; } }
        assert_eq!(detail_changed(&base, &left), Some(false));
        for y in 30..35 { for x in 100..125 { left.0[y * 160 + x] = 200; } }
        assert_eq!(detail_changed(&base, &left), Some(true));
        assert_eq!(detail_changed(&base, &GrayThumb(vec![])), None);
        assert_eq!(detail_changed(&base, &GrayThumb(vec![21; 160 * 90])), Some(false));
    }

    #[test]
    fn full_frame_detector_catches_centered_modals_and_ignores_minor_jitter() {
        let base = GrayThumb(vec![30; 160 * 90]);
        assert_eq!(frame_changed(&base, &base), Some(false));
        assert_eq!(frame_changed(&base, &GrayThumb(vec![31; 160 * 90])), Some(false));
        assert_eq!(frame_changed(&base, &GrayThumb(vec![])), None);

        // Small 2% localized HUD badge flicker stays below threshold
        let mut minor = base.clone();
        for y in 0..18 {
            for x in 0..15 {
                minor.0[y * 160 + x] = 200;
            }
        }
        assert_eq!(frame_changed(&base, &minor), Some(false));

        // Centered modal (like 更多属性) triggers frame_changed even when right-hand ROI stays dark
        let mut center_modal = base.clone();
        for y in 15..75 {
            for x in 30..85 {
                center_modal.0[y * 160 + x] = 200;
            }
        }
        assert_eq!(detail_changed(&base, &center_modal), Some(false));
        assert_eq!(frame_changed(&base, &center_modal), Some(true));
    }

    #[test]
    fn matches_the_official_cloud_game_tab_without_matching_guide_pages() {
        assert!(is_wuthering_cloud_title("云·鸣潮 - Wuthering Waves - Google Chrome"));
        assert!(is_wuthering_cloud_title("云·鸣潮 - Microsoft Edge"));
        assert!(!is_wuthering_cloud_title("云·鸣潮下载攻略 - Google Chrome"));
        assert!(!is_wuthering_cloud_title("鸣潮贴吧 - Microsoft Edge"));
    }

    #[test]
    fn hdr_tone_mapping_compresses_highlights_without_clipping_darks() {
        let dark = tone_map_hdr_linear_to_srgb8(0.0, 0.0, 0.0);
        assert_eq!(dark, [0, 0, 0]);

        let mid = tone_map_hdr_linear_to_srgb8(0.5, 0.5, 0.5);
        assert!(mid[0] > 120 && mid[0] < 230);

        let bright = tone_map_hdr_linear_to_srgb8(6.0, 3.0, 1.5);
        assert!(bright[0] > bright[1] && bright[1] > bright[2]);
        assert!(bright[2] > 180);
    }

    #[test]
    fn converts_ieee754_half_float_values() {
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert!((f16_to_f32(0x3C00) - 1.0).abs() < 1e-6);
        assert!((f16_to_f32(0x4000) - 2.0).abs() < 1e-6);
        assert!((f16_to_f32(0xBC00) + 1.0).abs() < 1e-6);
        assert!((f16_to_f32(0x3800) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn downsamples_wide_frame_preserving_aspect_ratio() {
        let (w, h) = (2560u32, 1440u32);
        let rgba = vec![120u8; (w * h * 4) as usize];
        let (dw, dh, out) = downsample_rgba_max_width(&rgba, w, h, 1280);
        assert_eq!((dw, dh), (1280, 720));
        assert_eq!(out.len(), (1280 * 720 * 4) as usize);
        assert_eq!(out[0], 120);
        assert_eq!(out[3], 255);
    }

    #[test]
    fn detects_all_black_rgba_frames() {
        let mut black = vec![0u8; 640 * 360 * 4];
        for px in black.chunks_exact_mut(4) {
            px[3] = 255;
        }
        assert!(is_frame_all_black(&black));

        let mid = 320 * 180 * 4;
        black[mid] = 120;
        black[mid + 1] = 80;
        assert!(!is_frame_all_black(&black));
    }

    #[test]
    fn encodes_rgb_png_smaller_than_raw_rgba() {
        let rgba = vec![96u8; 64 * 36 * 4];
        let png = encode_rgba_as_rgb_png(&rgba, 64, 36).expect("encode RGB png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() < rgba.len() / 2);
    }
}
