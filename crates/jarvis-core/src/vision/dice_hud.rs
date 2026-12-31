//! Read the stable CN action HUD, never the tumbling cubes or the locked pile.
#[path = "dice_features.rs"]
mod features;
use features::*;
#[path = "dice_compact.rs"]
mod compact;
use compact::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rules {
    Unknown,
    Ladder,
    Pairs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Scene {
    Away,
    Rolling,
    Unclear,
    Selected,
    // One obscured label corroborated by the cube. Never actionable alone.
    Tentative(String, Option<u32>, Option<u32>, Option<u32>, Rules),
    Ready(String, Option<u32>, Option<u32>, Option<u32>, Rules),
}
struct View<'a> {
    pixels: &'a [u8],
    stride_w: usize,
    ox: usize,
    oy: usize,
    w: usize,
    h: usize,
    bgra: bool,
}
impl View<'_> {
    // Sample pixel centres with bilinear weights inside the centered 16:9 HUD viewport.
    // Avoids subpixel drift at fractional scales and supports 16:10 / 21:9 displays.
    #[inline]
    fn sample(&self, x: i32, y: i32, green: bool) -> u8 {
        let u = ((x as usize * 2 + 1) * self.w * 8 / 960).saturating_sub(8);
        let v = ((y as usize * 2 + 1) * self.h * 8 / 540).saturating_sub(8);
        let total_h = self.pixels.len() / (self.stride_w * 4);
        let px = (self.ox + u / 16).min(self.stride_w.saturating_sub(2));
        let py = (self.oy + v / 16).min(total_h.saturating_sub(2));
        let i = (py * self.stride_w + px) * 4;
        let j = i + self.stride_w * 4;
        let lum = |k: usize| {
            if green {
                4 * self.pixels[k + 1] as usize
            } else {
                self.pixels[k] as usize
                    + 2 * self.pixels[k + 1] as usize
                    + self.pixels[k + 2] as usize
            }
        };
        let a = u % 16;
        let b = v % 16;
        (((lum(i) * (16 - a) + lum(i + 4) * a) * (16 - b)
            + (lum(j) * (16 - a) + lum(j + 4) * a) * b)
            / 32768) as u8
    }
    fn l(&self, x: i32, y: i32) -> u8 {
        self.sample(x, y, false)
    }
    fn g(&self, x: i32, y: i32) -> u8 {
        self.sample(x, y, true)
    }

    fn matches(&self, a: &[u8], x: i32, y: i32, w: i32, step: i32, limit: usize) -> bool {
        let mut sum = 0;
        for (i, &v) in a.iter().enumerate() {
            sum += self
                .l(x + i as i32 % w * step, y + i as i32 / w * step)
                .abs_diff(v) as usize;
            if sum > limit {
                return false;
            }
        }
        true
    }
    fn ring(&self, x: i32, y: i32) -> usize {
        let mut n = 0;
        for sx in [-1, 1] {
            for sy in [-1, 1] {
                for k in 3..=10 {
                    let xx = x + sx * k;
                    let yy = y + sy * (13 - k);
                    if self.l(xx, yy - 3 * sy) <= 1 && (0..=2).any(|j| self.l(xx, yy + sy * j) >= 4)
                    {
                        n += 1
                    }
                }
            }
        }
        n
    }
    // Only support a single central pip, light or dark, surrounded on all
    // sides by an unmarked face. Five and three also have occupied corners.
    fn central_pip(&self, x: i32, y: i32) -> bool {
        let center = y - 48;
        let mean = |xx, yy| -> i32 {
            let mut v = 0;
            for i in -1..=1 {
                for j in -1..=1 {
                    v += self.l(xx + i, yy + j) as i32;
                }
            }
            v
        };
        let pip = mean(x - 1, center);
        let mut low = 64;
        let mut high = 0;
        for dx in [-9, 0, 9] {
            for dy in [-9, 0, 9] {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let value = mean(x - 1 + dx, center + dy);
                low = low.min(value);
                high = high.max(value);
            }
        }
        high - low <= 24 && (pip + 17 <= low || pip >= high + 17)
    }
    fn digit(&self, x: i32, y: i32, shifted: bool) -> Option<char> {
        let mut errors = [usize::MAX; 6];
        for dx in -2..=2 {
            for dy in -2..=2 {
                let mut patch = [0u8; 117];
                for (i, v) in patch.iter_mut().enumerate() {
                    *v = self.l(x + dx + i as i32 % 9 - 4, y + dy + i as i32 / 9 - 6);
                }
                for (id, a) in
                    DIGITS
                        .iter()
                        .chain(EXTRA.iter().take(if shifted { EXTRA.len() } else { 0 }))
                {
                    let err = &mut errors[*id];
                    *err = (*err).min(
                        a.iter()
                            .zip(patch)
                            .map(|(a, b)| a.abs_diff(b) as usize)
                            .sum(),
                    );
                }
            }
        }
        let best = *errors.iter().min()?;
        let i = errors.iter().position(|&v| v == best)?;
        errors[i] = usize::MAX;
        (best < 100 && *errors.iter().min()? > best + 7).then_some((b'1' + i as u8) as char)
    }
    fn number(&self, cx: i32, cy: i32, n: i32, bank: bool) -> Option<u32> {
        let (refs, scale, pitch) = if bank { (BANK, 2, 21.) } else { (HP, 1, 9.4) };
        let mut value = 0;
        for i in 0..n {
            let x = cx + (pitch * i as f32).round() as i32;
            let mut costs = [usize::MAX; 10];
            for dx in -1..=1 {
                let mut patch = [0; 117];
                for (j, v) in patch.iter_mut().enumerate() {
                    *v = self.g(
                        x + dx + (j as i32 % 9 - 4) * scale,
                        cy + (j as i32 / 9 - 6) * scale,
                    );
                }
                for (d, a) in refs {
                    let v = &mut costs[*d as usize];
                    *v = (*v).min(
                        patch
                            .iter()
                            .zip(a)
                            .map(|(a, b)| a.abs_diff(*b) as usize)
                            .sum(),
                    );
                }
            }
            let best = *costs.iter().min()?;
            let digit = costs.iter().position(|v| *v == best)?;
            costs[digit] = usize::MAX;
            if best > if bank { 105 } else { 87 }
                || *costs.iter().min()? <= best + 10
                || (digit == 0 && i == 0 && n > 1)
            {
                return None;
            }
            value = value * 10 + digit as u32;
        }
        Some(value)
    }
    fn bank(&self) -> Option<u32> {
        for y in [423, 438, 439, 427, 443] {
            if (420..540).any(|x| self.g(x, y - 18) >= 4)
                || (420..540).any(|x| self.g(x, y + 17) >= 4)
            {
                continue;
            }
            let edge = (420..540).find(|&x| (y - 14..y + 14).any(|yy| self.g(x, yy) >= 4))?;
            let center = if y == 427 || y == 443 { 475 } else { 477 };
            let n = (2 * (center - edge) + 13) / 21;
            if (1..=5).contains(&n)
                && let Some(v) = self.number(center - (n - 1) * 21 / 2, y, n, true)
            {
                return Some(v);
            }
        }
        None
    }
    fn hp(&self, own: bool) -> Option<u32> {
        for (x, y) in if own {
            [(254, 477), (251, 477), (250, 482)]
        } else {
            [(698, 148), (699, 144), (699, 149)]
        } {
            let bright = |xx: i32| (y - 5..=y + 5).any(|yy| self.g(xx, yy) >= 4);
            let n = if (x + 24..x + 32).any(bright) { 4 } else { 3 };
            if (x + 33..x + 35).any(bright) {
                continue;
            }
            if let Some(v) = self.number(x, y, n, false) {
                return Some(v);
            }
        }
        None
    }
    fn read(&self) -> Scene {
        // Both action icons and the scoring instruction must be present. Opponent
        // rolls, score popups, other screens and disabled overlays cannot arm speech.
        let mut base = None;
        for (dx, dy) in [
            (0, 0),
            (1, 2),
            (-5, -7),
            (0, 1),
            (-1, -1),
            (2, 1),
            (2, 5),
            (3, 6),
            (1, 4),
        ] {
            if self.matches(&ROLL, 650 + dx, 429 + dy, 20, 3, 400)
                && self.matches(&STOP, 758 + dx, 429 + dy, 20, 3, 400)
                || (dy >= 4
                    && self.matches(&ROLL[..160], 650 + dx, 429 + dy, 20, 3, 177)
                    && self.matches(&STOP[..160], 758 + dx, 429 + dy, 20, 3, 177))
            {
                base = Some((dx, dy));
                break;
            }
        }
        let Some((dx, dy)) = base else {
            return Scene::Away;
        };
        if !(113..=124).any(|y| (-2..=2).any(|x| self.matches(&TURN, 408 + x, y - 7, 72, 2, 595))) {
            // A tooltip hiding only the instruction must not re-arm the same hand.
            for x in [454, 480, 506] {
                for y in 289..=297 {
                    if self.ring(x, y) >= 14 {
                        return Scene::Unclear;
                    }
                }
            }
            return Scene::Rolling;
        }
        let spacing = if dx == -5 {
            51.2
        } else if dy >= 4 {
            52.6
        } else {
            52.3
        };
        let mut slots = [None; 13];
        for k in -6i32..=6 {
            let x = (if dy >= 4 { 479 } else { 480 }) + (k as f32 * spacing / 2.).round() as i32;
            let mut best = (0, x, 0);
            for y in 288..=300 {
                for xx in x - 3..=x + 3 {
                    let n = self.ring(xx, y);
                    if n > best.0 {
                        best = (n, xx, y)
                    }
                }
            }
            if best.0 >= 20 {
                let (_, xx, y) = best;
                slots[(k + 6) as usize] = Some((xx, y));
            }
        }
        let Some(i) = slots.iter().position(Option::is_some) else {
            return Scene::Unclear;
        };
        if i > 6
            || slots
                .iter()
                .enumerate()
                .any(|(j, s)| s.is_some() != (j >= i && j <= 12 - i && (j - i) % 2 == 0))
        {
            return Scene::Unclear;
        }
        let mut faces = String::new();
        let mut tentative = false;
        for (x, y) in slots.into_iter().flatten() {
            // Highlight changes the outline to mint and lifts the cube, not its index.
            let mut green = 0;
            for xx in x - 14..=x + 14 {
                for yy in y - 14..=y + 14 {
                    let py = self.oy + yy as usize * self.h / 540;
                    let px = self.ox + xx as usize * self.w / 960;
                    let j = (py * self.stride_w + px) * 4;
                    let p = &self.pixels[j..j + 3];
                    if p[1] > 145
                        && p[if self.bgra { 2 } else { 0 }] < p[1] - 45
                        && p[if self.bgra { 0 } else { 2 }] > 100
                    {
                        green += 1
                    }
                }
            }
            if green > 7 {
                return Scene::Selected;
            }
            let v = match self.digit(x, y, dy >= 4) {
                Some(v) => v,
                None if !tentative && self.ring(x, y) >= 22 && self.central_pip(x, y) => {
                    tentative = true;
                    '1'
                }
                None => return Scene::Unclear,
            };
            if faces.ends_with(|c: char| c > v) {
                return Scene::Unclear;
            }
            faces.push(v);
        }

        let rules = if self.matches(&LADDER, 126, 166, 78, 2, 1150)
            || self.matches(&COMPACT_STRAIGHTS, 64, 157, 61, 2, 590)
        {
            Rules::Ladder
        } else if self.matches(&PAIR_TABLE, 32, 211, 65, 2, 980) {
            Rules::Pairs
        } else {
            Rules::Unknown
        };
        if tentative {
            return Scene::Tentative(faces, self.bank(), self.hp(false), self.hp(true), rules);
        }
        Scene::Ready(faces, self.bank(), self.hp(false), self.hp(true), rules)
    }
}
/// Computes the centered 16:9 HUD viewport `(ox, oy, vw, vh)` inside an arbitrary display frame.
/// Exact 16:9 frames yield `(0, 0, w, h)` with zero shift; ultrawide (21:9) crops horizontal pillarboxes;
/// taller displays (16:10) crop vertical letterboxes.
fn centered_16_9_viewport(w: u32, h: u32) -> Option<(usize, usize, usize, usize)> {
    if w < 800 || h < 450 || w > 8192 || h > 4608 {
        return None;
    }
    if w.abs_diff(h * 16 / 9) <= w / 100 {
        return Some((0, 0, w as usize, h as usize));
    }
    let (vw, vh) = if u64::from(w) * 9 > u64::from(h) * 16 {
        // Wider than 16:9 (e.g. 21:9 ultrawide): fit height, center horizontally.
        ((u64::from(h) * 16 / 9) as usize, h as usize)
    } else {
        // Taller than 16:9 (e.g. 16:10 laptop): fit width, center vertically.
        (w as usize, (u64::from(w) * 9 / 16) as usize)
    };
    if vw < 800 || vh < 450 || vw > w as usize || vh > h as usize {
        return None;
    }
    let ox = (w as usize - vw) / 2;
    let oy = (h as usize - vh) / 2;
    Some((ox, oy, vw, vh))
}

#[cfg(test)]
pub(crate) fn read(w: u32, h: u32, pixels: &[u8]) -> Scene {
    decode(w, h, pixels, false)
}
pub(crate) fn read_rgba(w: u32, h: u32, pixels: &[u8]) -> Scene {
    decode(w, h, pixels, false)
}
pub(crate) fn read_bgra(w: u32, h: u32, pixels: &[u8]) -> Scene {
    decode(w, h, pixels, true)
}
pub(crate) fn decode(w: u32, h: u32, pixels: &[u8], bgra: bool) -> Scene {
    if pixels.len() != w as usize * h as usize * 4 {
        return Scene::Away;
    }
    let Some((ox, oy, vw, vh)) = centered_16_9_viewport(w, h) else {
        return Scene::Away;
    };
    View {
        pixels,
        stride_w: w as usize,
        ox,
        oy,
        w: vw,
        h: vh,
        bgra,
    }
    .read()
}

#[cfg(test)]
mod viewport_tests {
    use super::*;

    #[test]
    fn centered_16_9_maps_standard_ultrawide_and_16_10() {
        assert_eq!(centered_16_9_viewport(1920, 1080), Some((0, 0, 1920, 1080)));
        assert_eq!(centered_16_9_viewport(2560, 1440), Some((0, 0, 2560, 1440)));
        assert_eq!(centered_16_9_viewport(3840, 2160), Some((0, 0, 3840, 2160)));
        // 21:9 ultrawide 3440x1440 -> centered 2560x1440 with ox=440
        assert_eq!(
            centered_16_9_viewport(3440, 1440),
            Some((440, 0, 2560, 1440))
        );
        // 16:10 laptop 2560x1600 -> centered 2560x1440 with oy=80
        assert_eq!(
            centered_16_9_viewport(2560, 1600),
            Some((0, 80, 2560, 1440))
        );
        assert_eq!(centered_16_9_viewport(640, 360), None);
    }

    #[test]
    fn sample_reads_centered_viewport_without_oob_on_ultrawide_and_16_10() {
        // 21:9 synthetic buffer 1280x540 -> ox=160, oy=0, vw=960, vh=540
        let mut uw = vec![0u8; 1280 * 540 * 4];
        let target_x = 160 + 480;
        let target_y = 270;
        let idx = (target_y * 1280 + target_x) * 4;
        uw[idx..idx + 4].copy_from_slice(&[200, 200, 200, 255]);
        let view = View {
            pixels: &uw,
            stride_w: 1280,
            ox: 160,
            oy: 0,
            w: 960,
            h: 540,
            bgra: true,
        };
        assert!(view.l(480, 270) >= 5 && view.l(0, 0) == 0);
        assert_eq!(read_rgba(1280, 540, &uw), Scene::Away);

        // 16:10 synthetic buffer 960x600 -> ox=0, oy=30, vw=960, vh=540
        let mut tall = vec![0u8; 960 * 600 * 4];
        let idx_t = ((30 + 270) * 960 + 480) * 4;
        tall[idx_t..idx_t + 4].copy_from_slice(&[200, 200, 200, 255]);
        let view_t = View {
            pixels: &tall,
            stride_w: 960,
            ox: 0,
            oy: 30,
            w: 960,
            h: 540,
            bgra: false,
        };
        assert!(view_t.l(480, 270) >= 5 && view_t.l(0, 0) == 0);
        assert_eq!(read_rgba(960, 600, &tall), Scene::Away);
    }
}
