//! Level 1 ultra-low-overhead local death screen detector (`320x180`, 0 MB VRAM, no cloud VLM).
//! Matches dark horizontal death banners with crimson lettering (`YOU DIED` / `你死了` / `死亡`).

pub const LOW_RES_W: u32 = 320;
pub const LOW_RES_H: u32 = 180;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeathMatchResult {
    pub matched: bool,
    pub dark_ratio: f32,
    pub crimson_ratio: f32,
    pub edge_density: f32,
}

fn is_dark_pixel(r: u8, g: u8, b: u8) -> bool {
    let luma = (0.299 * r as f32) + (0.587 * g as f32) + (0.114 * b as f32);
    luma < 42.0
}

fn is_crimson_text(r: u8, g: u8, b: u8) -> bool {
    r >= 115 && (r as f32) > (g as f32) * 1.75 && (r as f32) > (b as f32) * 1.75
}

/// Analyze the central horizontal banner band (`y: 38%..62%`, `x: 25%..75%`)
/// for dark overlay + crimson lettering + dark/crimson edge transitions.
pub fn detect_death_banner_rgba(rgba: &[u8], width: u32, height: u32) -> DeathMatchResult {
    let expected = (width as usize) * (height as usize) * 4;
    if width < 16 || height < 16 || rgba.len() < expected {
        return DeathMatchResult {
            matched: false,
            dark_ratio: 0.0,
            crimson_ratio: 0.0,
            edge_density: 0.0,
        };
    }

    let x_start = (width as f32 * 0.25) as u32;
    let x_end = (width as f32 * 0.75) as u32;
    let y_start = (height as f32 * 0.38) as u32;
    let y_end = (height as f32 * 0.62) as u32;

    let mut total = 0u32;
    let mut dark = 0u32;
    let mut crimson = 0u32;
    let mut edges = 0u32;

    for y in y_start..y_end {
        let mut prev_crimson = false;
        let mut prev_dark = false;
        for x in x_start..x_end {
            let idx = ((y * width + x) * 4) as usize;
            let r = rgba[idx];
            let g = rgba[idx + 1];
            let b = rgba[idx + 2];

            let d = is_dark_pixel(r, g, b);
            let c = is_crimson_text(r, g, b);
            total += 1;
            if d {
                dark += 1;
            }
            if c {
                crimson += 1;
            }
            if x > x_start && ((c && prev_dark) || (d && prev_crimson)) {
                edges += 1;
            }
            prev_crimson = c;
            prev_dark = d;
        }
    }

    let denom = total.max(1) as f32;
    let dark_ratio = dark as f32 / denom;
    let crimson_ratio = crimson as f32 / denom;
    let edge_density = edges as f32 / denom;

    let matched =
        dark_ratio >= 0.45 && (0.008..=0.22).contains(&crimson_ratio) && edge_density >= 0.004;

    DeathMatchResult {
        matched,
        dark_ratio,
        crimson_ratio,
        edge_density,
    }
}

#[cfg(windows)]
pub fn capture_downsampled_320x180_rgba() -> Result<Vec<u8>, String> {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
        ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, DIB_RGB_COLORS, HALFTONE, SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    unsafe {
        let src_w = GetSystemMetrics(SM_CXSCREEN);
        let src_h = GetSystemMetrics(SM_CYSCREEN);
        if src_w <= 0 || src_h <= 0 {
            return Err("Invalid screen metrics".to_string());
        }

        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return Err("GetDC(None) failed".to_string());
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        let hbm = CreateCompatibleBitmap(hdc_screen, LOW_RES_W as i32, LOW_RES_H as i32);
        if hdc_mem.is_invalid() || hbm.is_invalid() {
            if !hbm.is_invalid() {
                let _ = DeleteObject(hbm.into());
            }
            if !hdc_mem.is_invalid() {
                let _ = DeleteDC(hdc_mem);
            }
            let _ = ReleaseDC(None, hdc_screen);
            return Err("CreateCompatibleDC / Bitmap failed".to_string());
        }

        let old_obj = SelectObject(hdc_mem, hbm.into());
        let _ = SetStretchBltMode(hdc_mem, HALFTONE);
        let ok = StretchBlt(
            hdc_mem,
            0,
            0,
            LOW_RES_W as i32,
            LOW_RES_H as i32,
            Some(hdc_screen),
            0,
            0,
            src_w,
            src_h,
            SRCCOPY,
        );

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: LOW_RES_W as i32,
                biHeight: -(LOW_RES_H as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut buf = vec![0u8; (LOW_RES_W as usize) * (LOW_RES_H as usize) * 4];
        let lines = if ok.as_bool() {
            GetDIBits(
                hdc_mem,
                hbm,
                0,
                LOW_RES_H,
                Some(buf.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(hdc_mem, old_obj);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc_mem);
        let _ = ReleaseDC(None, hdc_screen);

        if lines == 0 {
            return Err("Downsampled GetDIBits failed".to_string());
        }

        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        Ok(buf)
    }
}

#[cfg(not(windows))]
pub fn capture_downsampled_320x180_rgba() -> Result<Vec<u8>, String> {
    Err("Screen capture is only implemented on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_synthetic_dark_banner_with_crimson_text() {
        let mut rgba = vec![80u8; (LOW_RES_W as usize) * (LOW_RES_H as usize) * 4];
        // Paint dark central band + vertical crimson glyph strokes
        for y in 72..108 {
            for x in 80..240 {
                let idx = ((y * LOW_RES_W + x) * 4) as usize;
                let is_letter_stroke = (84..102).contains(&y) && (x % 6 < 2) && (110..210).contains(&x);
                if is_letter_stroke {
                    rgba[idx] = 175;
                    rgba[idx + 1] = 22;
                    rgba[idx + 2] = 24;
                    rgba[idx + 3] = 255;
                } else {
                    rgba[idx] = 8;
                    rgba[idx + 1] = 8;
                    rgba[idx + 2] = 10;
                    rgba[idx + 3] = 255;
                }
            }
        }
        let res = detect_death_banner_rgba(&rgba, LOW_RES_W, LOW_RES_H);
        assert!(res.matched, "expected death match, got {res:?}");
    }

    #[test]
    fn rejects_bright_gameplay_and_solid_red_lava() {
        let bright = vec![140u8; (LOW_RES_W as usize) * (LOW_RES_H as usize) * 4];
        assert!(!detect_death_banner_rgba(&bright, LOW_RES_W, LOW_RES_H).matched);

        let mut solid_red = vec![0u8; (LOW_RES_W as usize) * (LOW_RES_H as usize) * 4];
        for px in solid_red.chunks_exact_mut(4) {
            px[0] = 210;
            px[1] = 20;
            px[2] = 20;
            px[3] = 255;
        }
        assert!(!detect_death_banner_rgba(&solid_red, LOW_RES_W, LOW_RES_H).matched);
    }
}
