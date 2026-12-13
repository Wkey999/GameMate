//! Ultra-low-overhead local Boss HP bar detector (0 MB VRAM, CPU-only RGBA scan).
//! Triggers wartime 10~15 char ultra-short tactical callouts when a Boss fight UI is visible.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatUiMatch {
    pub in_boss_combat: bool,
    pub zone: Option<&'static str>,
    pub bar_width_ratio: f32,
}

fn is_boss_bar_pixel(r: u8, g: u8, b: u8) -> bool {
    let crimson = r >= 120 && (r as f32) > (g as f32) * 1.65 && (r as f32) > (b as f32) * 1.65;
    let amber = r >= 180 && g >= 125 && b <= 75 && (r as f32) > (b as f32) * 2.2;
    crimson || amber
}

fn pixel_luma(r: u8, g: u8, b: u8) -> f32 {
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
}

fn scan_zone_for_boss_bar(
    rgba: &[u8],
    width: u32,
    height: u32,
    zone_name: &'static str,
    y_start_pct: f32,
    y_end_pct: f32,
    x_start_pct: f32,
    x_end_pct: f32,
) -> Option<CombatUiMatch> {
    let x0 = (width as f32 * x_start_pct) as u32;
    let x1 = ((width as f32 * x_end_pct) as u32).min(width);
    let y0 = (height as f32 * y_start_pct) as u32;
    let y1 = ((height as f32 * y_end_pct) as u32).min(height);
    if x1 <= x0 + 16 || y1 <= y0 + 2 {
        return None;
    }

    let min_bar_width = ((width as f32) * 0.26).max(24.0) as u32;
    let max_bar_thickness = (height / 24).clamp(6, 18);

    // Record longest bar run `(start_x, run_len)` per row.
    let mut row_runs: Vec<(u32, u32, u32)> = Vec::new();
    for y in y0..y1 {
        let mut best_len = 0u32;
        let mut best_start = x0;
        let mut cur_len = 0u32;
        let mut cur_start = x0;
        let mut gap = 0u32;

        for x in x0..x1 {
            let idx = ((y * width + x) * 4) as usize;
            // The Elden Ring bottom HUD has a very dark red fill at night.
            // Only widen the color gate in that narrow strip. Keep the long,
            // thin band and the contrast checks for scenery and red overlays.
            let (r, g, b) = (rgba[idx], rgba[idx + 1], rgba[idx + 2]);
            let dark_hud = (height * 78 / 100..=height * 84 / 100).contains(&y)
                && (52..120).contains(&r)
                && g <= r / 4
                && b <= r / 4;
            if is_boss_bar_pixel(r, g, b) || dark_hud {
                if cur_len == 0 {
                    cur_start = x;
                }
                cur_len += 1 + gap;
                gap = 0;
                if cur_len > best_len {
                    best_len = cur_len;
                    best_start = cur_start;
                }
            } else if cur_len > 0 && gap < 2 {
                gap += 1;
            } else {
                cur_len = 0;
                gap = 0;
            }
        }

        if best_len >= min_bar_width {
            row_runs.push((y, best_start, best_len));
        }
    }

    if row_runs.len() < 2 {
        return None;
    }

    // Group contiguous vertical rows into thin horizontal bar bands.
    let mut band_start = 0usize;
    while band_start < row_runs.len() {
        let mut band_end = band_start;
        while band_end + 1 < row_runs.len() && row_runs[band_end + 1].0 == row_runs[band_end].0 + 1
        {
            band_end += 1;
        }
        let thickness = (band_end - band_start + 1) as u32;
        if (2..=max_bar_thickness).contains(&thickness) {
            let top_y = row_runs[band_start].0;
            let bot_y = row_runs[band_end].0;
            let mid = &row_runs[(band_start + band_end) / 2];
            let bar_x0 = mid.1;
            let bar_len = mid.2;
            let bar_x1 = (bar_x0 + bar_len).min(width);

            // Reject uniform red screens (e.g. lava/fire): require non-bar contrast above & below.
            let sample_step = (bar_len / 12).max(1);
            let above_y = top_y.saturating_sub(3);
            let below_y = (bot_y + 3).min(height - 1);
            let mut non_bar_border = 0u32;
            let mut border_samples = 0u32;
            let mut x = bar_x0;
            while x < bar_x1 {
                for cy in [above_y, below_y] {
                    let idx = ((cy * width + x) * 4) as usize;
                    let (r, g, b) = (rgba[idx], rgba[idx + 1], rgba[idx + 2]);
                    if !is_boss_bar_pixel(r, g, b) && pixel_luma(r, g, b) < 170.0 {
                        non_bar_border += 1;
                    }
                    border_samples += 1;
                }
                x += sample_step;
            }

            if border_samples > 0 && (non_bar_border as f32 / border_samples as f32) >= 0.65 {
                return Some(CombatUiMatch {
                    in_boss_combat: true,
                    zone: Some(zone_name),
                    bar_width_ratio: bar_len as f32 / width as f32,
                });
            }
        }
        band_start = band_end + 1;
    }

    None
}

/// Detect canonical Soulslike / Action-RPG Boss HP bars in bottom or top HUD zones.
pub fn detect_boss_health_bar_rgba(rgba: &[u8], width: u32, height: u32) -> CombatUiMatch {
    let expected = (width as usize) * (height as usize) * 4;
    if width < 64 || height < 64 || rgba.len() < expected {
        return CombatUiMatch {
            in_boss_combat: false,
            zone: None,
            bar_width_ratio: 0.0,
        };
    }

    if let Some(m) = scan_zone_for_boss_bar(
        rgba,
        width,
        height,
        "bottom_boss_bar",
        0.74,
        0.91,
        0.18,
        0.82,
    ) {
        return m;
    }
    if let Some(m) =
        scan_zone_for_boss_bar(rgba, width, height, "top_boss_bar", 0.04, 0.16, 0.20, 0.80)
    {
        return m;
    }

    CombatUiMatch {
        in_boss_combat: false,
        zone: None,
        bar_width_ratio: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dim_bar_is_limited_to_the_lower_hud() {
        let mut pixels = vec![30; 864 * 486 * 4];
        for y in 390..395 {
            for x in 210..655 {
                let i = (y * 864 + x) * 4;
                pixels[i..i + 4].copy_from_slice(&[69, 0, 0, 255]);
            }
        }
        assert!(detect_boss_health_bar_rgba(&pixels, 864, 486).in_boss_combat);
        pixels.rotate_left(864 * 4 * 350);
        assert!(!detect_boss_health_bar_rgba(&pixels, 864, 486).in_boss_combat);
    }

    #[test]
    fn detects_bottom_soulslike_boss_bar() {
        let (w, h) = (320u32, 180u32);
        let mut rgba = vec![32u8; (w * h * 4) as usize];
        // Elden Ring style bottom crimson boss bar: y=148..153, x=72..248 (55% width)
        for y in 148..153 {
            for x in 72..248 {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = 175;
                rgba[idx + 1] = 28;
                rgba[idx + 2] = 26;
                rgba[idx + 3] = 255;
            }
        }
        let res = detect_boss_health_bar_rgba(&rgba, w, h);
        assert!(res.in_boss_combat);
        assert_eq!(res.zone, Some("bottom_boss_bar"));
        assert!(res.bar_width_ratio >= 0.50);
    }

    #[test]
    fn detects_top_action_rpg_boss_bar() {
        let (w, h) = (320u32, 180u32);
        let mut rgba = vec![24u8; (w * h * 4) as usize];
        // Top crimson/amber boss bar: y=14..18, x=80..220 (43% width)
        for y in 14..18 {
            for x in 80..220 {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = 205;
                rgba[idx + 1] = 140;
                rgba[idx + 2] = 35;
                rgba[idx + 3] = 255;
            }
        }
        let res = detect_boss_health_bar_rgba(&rgba, w, h);
        assert!(res.in_boss_combat);
        assert_eq!(res.zone, Some("top_boss_bar"));
    }

    #[test]
    fn rejects_uniform_red_lava_and_normal_exploration() {
        let (w, h) = (320u32, 180u32);
        // Solid red lava screen must NOT trigger
        let mut lava = vec![0u8; (w * h * 4) as usize];
        for px in lava.chunks_exact_mut(4) {
            px[0] = 200;
            px[1] = 35;
            px[2] = 20;
            px[3] = 255;
        }
        assert!(!detect_boss_health_bar_rgba(&lava, w, h).in_boss_combat);

        // Normal forest exploration
        let mut forest = vec![0u8; (w * h * 4) as usize];
        for px in forest.chunks_exact_mut(4) {
            px[0] = 70;
            px[1] = 115;
            px[2] = 65;
            px[3] = 255;
        }
        assert!(!detect_boss_health_bar_rgba(&forest, w, h).in_boss_combat);
    }
}
