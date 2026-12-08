//! Pure-CPU Direct2D + DirectWrite + WIC layered-surface renderer for GameMate subtitles & lyrics.
//!
//! Architecture contract:
//! - Runs strictly on CPU via `ID2D1Factory::CreateWicBitmapRenderTarget` (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`):
//!   zero D3D11 device, zero VRAM/GPU queue contention with games, zero WebView2 overhead.
//! - Uses DirectWrite (`IDWriteTextLayout`) for crisp CJK anti-aliased layout & measurement,
//!   and Direct2D linear gradient brushes + multi-pass soft feathered drop shadows + sleek glass pill borders.
//! - Returns premultiplied 32-bit BGRA (`GUID_WICPixelFormat32bppPBGRA`) directly consumable by `UpdateLayeredWindow`.

use crate::subtitle_native::{RenderContent, RenderMode, SubtitleStylePayload};

#[derive(Debug, Clone, Copy)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn from_u8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }
}

/// Pure-data visual theme definition so UI / downstream contributors can easily tune or add palettes
/// without touching Direct2D / DirectWrite COM code.
#[derive(Debug, Clone, Copy)]
pub struct SubtitleVisualTheme {
    pub header_dialogue: Rgba,
    pub header_lyrics: Rgba,
    pub main_grad_top: Rgba,
    pub main_grad_bottom: Rgba,
    pub sub_line: Rgba,
    pub pill_top: Rgba,
    pub pill_bottom: Rgba,
    pub pill_rim: Rgba,
    pub unlock_rim: Rgba,
    pub shadow_color: Rgba,
}

impl SubtitleVisualTheme {
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "qq_green" | "emerald" => Self {
                header_dialogue: Rgba::from_u8(236, 220, 176, 0.92),
                header_lyrics: Rgba::from_u8(134, 239, 172, 0.92),
                main_grad_top: Rgba::from_u8(240, 255, 248, 1.0),
                main_grad_bottom: Rgba::from_u8(110, 231, 183, 1.0),
                sub_line: Rgba::from_u8(216, 230, 224, 0.72),
                pill_top: Rgba::from_u8(14, 22, 20, 1.0),
                pill_bottom: Rgba::from_u8(8, 14, 13, 1.0),
                pill_rim: Rgba::from_u8(167, 243, 208, 0.20),
                unlock_rim: Rgba::from_u8(110, 231, 183, 0.85),
                shadow_color: Rgba::from_u8(0, 6, 4, 1.0),
            },
            "sky_glow" | "cyber_blue" => Self {
                header_dialogue: Rgba::from_u8(236, 220, 176, 0.92),
                header_lyrics: Rgba::from_u8(147, 197, 253, 0.94),
                main_grad_top: Rgba::from_u8(248, 252, 255, 1.0),
                main_grad_bottom: Rgba::from_u8(147, 197, 253, 1.0),
                sub_line: Rgba::from_u8(214, 226, 242, 0.72),
                pill_top: Rgba::from_u8(14, 19, 30, 1.0),
                pill_bottom: Rgba::from_u8(9, 12, 20, 1.0),
                pill_rim: Rgba::from_u8(191, 219, 254, 0.20),
                unlock_rim: Rgba::from_u8(125, 211, 252, 0.85),
                shadow_color: Rgba::from_u8(2, 6, 16, 1.0),
            },
            // Default: "cinema" (clean film warm-white + refined charcoal glass)
            _ => Self {
                header_dialogue: Rgba::from_u8(245, 222, 170, 0.92),
                header_lyrics: Rgba::from_u8(186, 230, 253, 0.92),
                main_grad_top: Rgba::from_u8(255, 255, 255, 1.0),
                main_grad_bottom: Rgba::from_u8(232, 238, 246, 1.0),
                sub_line: Rgba::from_u8(218, 226, 236, 0.70),
                pill_top: Rgba::from_u8(18, 21, 28, 1.0),
                pill_bottom: Rgba::from_u8(10, 12, 17, 1.0),
                pill_rim: Rgba::from_u8(255, 255, 255, 0.16),
                unlock_rim: Rgba::from_u8(125, 211, 252, 0.85),
                shadow_color: Rgba::from_u8(0, 0, 0, 1.0),
            },
        }
    }
}

pub struct RenderedSurface {
    pub width: i32,
    pub height: i32,
    /// Premultiplied 32-bit BGRA pixels (top-down, stride = width * 4).
    pub bgra: Vec<u8>,
}

#[cfg(windows)]
pub use win32_d2d::D2dSubtitleRenderer;

#[cfg(windows)]
mod win32_d2d {
    use super::*;
    use windows_numerics::Vector2;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
        D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_TYPE_SINGLE_THREADED,
        D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
        D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
        D2D1CreateFactory, ID2D1Factory, ID2D1RenderTarget,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_WEIGHT, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
        IDWriteTextFormat, IDWriteTextLayout,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
        WICBitmapCacheOnLoad, WICRect,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::core::HSTRING;

    fn d2d_color(c: Rgba, alpha_mul: f32) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: c.r,
            g: c.g,
            b: c.b,
            a: (c.a * alpha_mul).clamp(0.0, 1.0),
        }
    }

    struct ComGuard(bool);

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    pub struct D2dSubtitleRenderer {
        // Declared BEFORE `_com_guard` so Rust drops all COM interfaces before `CoUninitialize()`.
        d2d: ID2D1Factory,
        dwrite: IDWriteFactory,
        wic: IWICImagingFactory,
        _com_guard: ComGuard,
    }

    impl D2dSubtitleRenderer {
        pub fn new() -> Result<Self, String> {
            unsafe {
                let com_guard = ComGuard(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok());
                let d2d: ID2D1Factory =
                    D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                        .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
                let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                    .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;
                let wic: IWICImagingFactory =
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                        .map_err(|e| format!("WIC factory failed: {e}"))?;
                Ok(Self {
                    d2d,
                    dwrite,
                    wic,
                    _com_guard: com_guard,
                })
            }
        }

        fn create_format(&self, size: f32, weight: i32) -> Result<IDWriteTextFormat, String> {
            let family = HSTRING::from("Microsoft YaHei UI");
            let locale = HSTRING::from("zh-CN");
            unsafe {
                let fmt = self
                    .dwrite
                    .CreateTextFormat(
                        &family,
                        None,
                        DWRITE_FONT_WEIGHT(weight),
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        &locale,
                    )
                    .map_err(|e| format!("CreateTextFormat failed: {e}"))?;
                let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
                Ok(fmt)
            }
        }

        fn create_layout(
            &self,
            text: &str,
            fmt: &IDWriteTextFormat,
            max_w: f32,
            max_h: f32,
        ) -> Result<Option<(IDWriteTextLayout, f32, f32)>, String> {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            let wide: Vec<u16> = trimmed.encode_utf16().collect();
            unsafe {
                let layout = self
                    .dwrite
                    .CreateTextLayout(&wide, fmt, max_w, max_h)
                    .map_err(|e| format!("CreateTextLayout failed: {e}"))?;
                let mut metrics = DWRITE_TEXT_METRICS::default();
                layout
                    .GetMetrics(&mut metrics)
                    .map_err(|e| format!("GetMetrics failed: {e}"))?;
                let w = metrics.widthIncludingTrailingWhitespace.max(metrics.width).ceil();
                let h = metrics.height.ceil();
                Ok(Some((layout, w, h)))
            }
        }

        pub fn render(
            &self,
            unlocked: bool,
            style: &SubtitleStylePayload,
            content: &RenderContent,
        ) -> Result<RenderedSurface, String> {
            let theme = SubtitleVisualTheme::from_name(&style.theme);
            let max_box_w: f32 = 920.0;
            let pad_x: f32 = 28.0;
            let pad_y: f32 = 16.0;
            let text_max_w = max_box_w - pad_x * 2.0;

            let main_size = style.font_size.clamp(14.0, 36.0);
            let header_size = (main_size * 0.56).clamp(11.5, 16.5);
            let sub_size = (main_size * 0.76).clamp(12.5, 23.0);
            let main_weight = match style.font_weight {
                w if w <= 350 => 300,
                w if w >= 450 => 600,
                _ => 500,
            };

            let fmt_header = self.create_format(header_size, 500)?;
            let fmt_main = self.create_format(main_size, main_weight)?;
            let fmt_sub = self.create_format(sub_size, 400)?;

            let header_l = self.create_layout(&content.header, &fmt_header, text_max_w, 60.0)?;
            let main_l = self.create_layout(&content.main_line, &fmt_main, text_max_w, 260.0)?;
            let sub_l = self.create_layout(&content.sub_line, &fmt_sub, text_max_w, 120.0)?;

            let (hw, hh) = header_l.as_ref().map_or((0.0, 0.0), |(_, w, h)| (*w, *h));
            let (mw, mh) = main_l.as_ref().map_or((0.0, 0.0), |(_, w, h)| (*w, *h));
            let (sw, sh) = sub_l.as_ref().map_or((0.0, 0.0), |(_, w, h)| (*w, *h));

            let gap_hm = if hh > 0.0 && mh > 0.0 { 5.0 } else { 0.0 };
            let gap_ms = if mh > 0.0 && sh > 0.0 { 6.0 } else { 0.0 };

            let content_w = hw.max(mw).max(sw).max(180.0);
            let width = ((content_w + pad_x * 2.0).ceil() as i32).clamp(240, max_box_w as i32);
            let height = ((hh + gap_hm + mh + gap_ms + sh + pad_y * 2.0).ceil() as i32).max(56);
            let draw_text_w = (width as f32) - pad_x * 2.0;

            // Recreate layouts matched to the exact final inner width so centered alignment sits dead-center.
            let header_l = self.create_layout(&content.header, &fmt_header, draw_text_w, 60.0)?;
            let main_l = self.create_layout(&content.main_line, &fmt_main, draw_text_w, 260.0)?;
            let sub_l = self.create_layout(&content.sub_line, &fmt_sub, draw_text_w, 120.0)?;

            unsafe {
                let wic_bmp = self
                    .wic
                    .CreateBitmap(
                        width as u32,
                        height as u32,
                        &GUID_WICPixelFormat32bppPBGRA,
                        WICBitmapCacheOnLoad,
                    )
                    .map_err(|e| format!("WIC CreateBitmap failed: {e}"))?;

                let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                };
                let rt: ID2D1RenderTarget = self
                    .d2d
                    .CreateWicBitmapRenderTarget(&wic_bmp, &rt_props)
                    .map_err(|e| format!("CreateWicBitmapRenderTarget failed: {e}"))?;
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

                rt.BeginDraw();
                rt.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));

                // 1. Sleek dark glass rounded pill (if bgOpacity > 0 or unlocked drag mode).
                let bg_alpha = if unlocked {
                    (style.bg_opacity.max(42) as f32) / 100.0
                } else {
                    (style.bg_opacity as f32) / 100.0
                };
                if bg_alpha > 0.0 || unlocked {
                    let pill = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 1.5,
                            top: 1.5,
                            right: (width as f32) - 1.5,
                            bottom: (height as f32) - 1.5,
                        },
                        radiusX: 16.0_f32.min((height as f32) * 0.42),
                        radiusY: 16.0_f32.min((height as f32) * 0.42),
                    };
                    if bg_alpha > 0.0 {
                        let stops = [
                            D2D1_GRADIENT_STOP {
                                position: 0.0,
                                color: d2d_color(theme.pill_top, bg_alpha),
                            },
                            D2D1_GRADIENT_STOP {
                                position: 1.0,
                                color: d2d_color(theme.pill_bottom, (bg_alpha * 1.12).min(0.92)),
                            },
                        ];
                        if let Ok(stop_col) = rt.CreateGradientStopCollection(&stops, Default::default(), Default::default()) {
                            let grad_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                                startPoint: Vector2 { X: 0.0, Y: 0.0 },
                                endPoint: Vector2 { X: 0.0, Y: height as f32 },
                            };
                            if let Ok(pill_brush) = rt.CreateLinearGradientBrush(&grad_props, None, &stop_col) {
                                rt.FillRoundedRectangle(&pill, &pill_brush);
                            }
                        }
                    }
                    let rim_color = if unlocked {
                        d2d_color(theme.unlock_rim, 1.0)
                    } else {
                        d2d_color(theme.pill_rim, (bg_alpha * 1.6).min(1.0))
                    };
                    if let Ok(rim_brush) = rt.CreateSolidColorBrush(&rim_color, None) {
                        rt.DrawRoundedRectangle(&pill, &rim_brush, if unlocked { 1.6 } else { 1.0 }, None);
                    }
                }

                let text_alpha = (style.opacity.clamp(35, 100) as f32) / 100.0;

                // Soft multi-pass shadow helper (smooth cinema drop-shadow instead of harsh jagged stroke).
                let draw_soft_shadow = |layout: &IDWriteTextLayout, y: f32, strength: f32| {
                    let passes: &[(f32, f32, f32)] = &[
                        (0.0, 2.6, 0.28),
                        (0.0, 1.4, 0.48),
                        (-1.0, 0.8, 0.34),
                        (1.0, 0.8, 0.34),
                        (0.0, -0.7, 0.24),
                    ];
                    for &(dx, dy, a) in passes {
                        let col = d2d_color(theme.shadow_color, a * strength * text_alpha);
                        if let Ok(brush) = rt.CreateSolidColorBrush(&col, None) {
                            rt.DrawTextLayout(
                                Vector2 { X: pad_x + dx, Y: y + dy },
                                layout,
                                &brush,
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                    }
                };

                let mut cursor_y = pad_y;

                // 2. Header line (speaker or ♪ song - artist).
                if let Some((ref layout, _, h)) = header_l {
                    draw_soft_shadow(layout, cursor_y, 0.85);
                    let hdr_rgba = match content.mode {
                        RenderMode::Lyrics => theme.header_lyrics,
                        RenderMode::UnlockGuide => theme.unlock_rim,
                        RenderMode::Dialogue => theme.header_dialogue,
                    };
                    let col = d2d_color(hdr_rgba, text_alpha);
                    if let Ok(brush) = rt.CreateSolidColorBrush(&col, None) {
                        rt.DrawTextLayout(
                            Vector2 { X: pad_x, Y: cursor_y },
                            layout,
                            &brush,
                            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                    }
                    cursor_y += h + gap_hm;
                }

                // 3. Main line with vertical Direct2D linear gradient highlight.
                if let Some((ref layout, _, h)) = main_l {
                    draw_soft_shadow(layout, cursor_y, 1.0);
                    let stops = [
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: d2d_color(theme.main_grad_top, text_alpha),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: d2d_color(theme.main_grad_bottom, text_alpha),
                        },
                    ];
                    let drawn_grad = rt
                        .CreateGradientStopCollection(&stops, Default::default(), Default::default())
                        .ok()
                        .and_then(|stop_col| {
                            let grad_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                                startPoint: Vector2 { X: 0.0, Y: cursor_y },
                                endPoint: Vector2 { X: 0.0, Y: cursor_y + h.max(1.0) },
                            };
                            rt.CreateLinearGradientBrush(&grad_props, None, &stop_col).ok()
                        });
                    if let Some(brush) = drawn_grad {
                        rt.DrawTextLayout(
                            Vector2 { X: pad_x, Y: cursor_y },
                            layout,
                            &brush,
                            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                    } else if let Ok(fallback) =
                        rt.CreateSolidColorBrush(&d2d_color(theme.main_grad_top, text_alpha), None)
                    {
                        rt.DrawTextLayout(
                            Vector2 { X: pad_x, Y: cursor_y },
                            layout,
                            &fallback,
                            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                    }
                    cursor_y += h + gap_ms;
                }

                // 4. Secondary preview line (next lyric line / unlock hint).
                if let Some((ref layout, _, _)) = sub_l {
                    draw_soft_shadow(layout, cursor_y, 0.78);
                    let col = d2d_color(theme.sub_line, text_alpha);
                    if let Ok(brush) = rt.CreateSolidColorBrush(&col, None) {
                        rt.DrawTextLayout(
                            Vector2 { X: pad_x, Y: cursor_y },
                            layout,
                            &brush,
                            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                    }
                }

                rt.EndDraw(None, None)
                    .map_err(|e| format!("Direct2D EndDraw failed: {e}"))?;

                let stride = (width as u32) * 4;
                let mut bgra = vec![0u8; (stride as usize) * (height as usize)];
                let copy_rect = WICRect {
                    X: 0,
                    Y: 0,
                    Width: width,
                    Height: height,
                };
                wic_bmp
                    .CopyPixels(&copy_rect, stride, &mut bgra)
                    .map_err(|e| format!("WIC CopyPixels failed: {e}"))?;

                Ok(RenderedSurface { width, height, bgra })
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn d2d_renderer_draws_visible_premultiplied_chinese_lyrics() {
        let renderer = D2dSubtitleRenderer::new().expect("Direct2D/DirectWrite init");
        let content = RenderContent {
            mode: RenderMode::Lyrics,
            header: "♪ 晴天 - 周杰伦".into(),
            main_line: "故事的小黄花".into(),
            sub_line: "从出生那年就飘着".into(),
        };
        for theme in ["cinema", "qq_green", "sky_glow"] {
            let style = SubtitleStylePayload {
                theme: theme.into(),
                ..Default::default()
            };
            let surface = renderer.render(false, &style, &content).expect("render surface");
            assert!(surface.width >= 240 && surface.height >= 56);
            assert_eq!(surface.bgra.len(), (surface.width * surface.height * 4) as usize);
            let non_transparent = surface.bgra.chunks_exact(4).filter(|px| px[3] > 0).count();
            assert!(non_transparent > 100, "theme {theme} produced blank bitmap");
        }
    }
}
