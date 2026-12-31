//! In-memory only. Never infer a board from generic red icons alone.
#[cfg(windows)]
pub(crate) fn recognize(w: u32, h: u32, rgba: &[u8]) -> Result<(String, String), &'static str> {
    use windows::{
        Graphics::Imaging::BitmapDecoder,
        Media::Ocr::OcrEngine,
        Storage::Streams::{DataWriter, InMemoryRandomAccessStream},
    };
    let (w, h, rgba) = super::downsample_rgba_max_width(rgba, w, h, 1280);
    let pips = pips(&rgba, w as usize, h as usize);
    let png = crate::vision::encode_rgba_as_rgb_png(&rgba, w, h).map_err(|_| "无法读取该帧")?;
    let ocr = || -> windows::core::Result<String> {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(&png)?;
        writer.StoreAsync()?.join()?;
        writer.FlushAsync()?.join()?;
        stream.Seek(0)?;
        let bitmap = BitmapDecoder::CreateAsync(&stream)?
            .join()?
            .GetSoftwareBitmapAsync()?
            .join()?;
        let result = OcrEngine::TryCreateFromUserProfileLanguages()?
            .RecognizeAsync(&bitmap)?
            .join()?;
        let mut lines = Vec::new();
        for line in result.Lines()? {
            lines.push(
                line.Text()?
                    .to_string()
                    .split_whitespace()
                    .collect::<String>(),
            );
        }
        Ok(lines.join("，"))
    };
    let text = ocr().map_err(|_| "本机文字识别不可用，请手填点数或检查 Windows 中文 OCR 语言包")?;
    if ![
        "方块对决",
        "场内",
        "回合累分",
        "回合分",
        "场外",
        "剩余点数",
        "选择方块",
        "重投",
        "点数",
        "对手血量",
    ]
    .iter()
    .any(|tag| text.contains(tag))
    {
        return Err("没看清方块对决标签，请切回对局或手填点数");
    }
    Ok((text, pips))
}
// Conservative preview for separated red faces with light pips. No raw crop leaves this call.
pub(crate) fn pips(rgba: &[u8], w: usize, h: usize) -> String {
    if w < 32 || h < 32 || w > 8192 || h > 8192 || rgba.len() != 4 * w * h {
        return String::new();
    }
    let step = (w / 960).max(1);
    let (nx, ny) = (w / step, h / step);
    let mut mask = vec![0u8; nx * ny];
    for (i, c) in mask.iter_mut().enumerate() {
        let j = 4 * step * (i / nx * w + i % nx);
        let (r, g, b) = (rgba[j], rgba[j + 1], rgba[j + 2]);
        if r > 100 && r.saturating_sub(g) > 55 && r.saturating_sub(b) > 50 {
            *c = 1
        } else if r > 190 && g > 160 && b > 90 {
            *c = 2
        }
    }
    let mut blobs = vec![];
    let mut dots = vec![];
    let mut stack = Vec::new();
    for i in 0..mask.len() {
        let color = mask[i];
        if color == 0 {
            continue;
        }
        let (mut l, mut r, mut t, mut b, mut n) = (nx, 0, ny, 0, 0);
        stack.push(i);
        mask[i] = 0;
        while let Some(k) = stack.pop() {
            let (x, y) = (k % nx, k / nx);
            l = l.min(x);
            r = r.max(x);
            t = t.min(y);
            b = b.max(y);
            n += 1;
            for j in [
                if x > 0 { k - 1 } else { k },
                if x + 1 < nx { k + 1 } else { k },
                k.saturating_sub(nx),
                k + nx,
            ] {
                if mask.get(j) == Some(&color) {
                    mask[j] = 0;
                    stack.push(j)
                }
            }
        }
        let (a, d) = (r - l + 1, b - t + 1);
        if a * 4 < d * 3 || d * 4 < a * 3 || n * 2 < a * d {
            continue;
        }
        if color == 1 && (14..=nx / 4).contains(&a) {
            blobs.push((l, r, t, b))
        }
        if color == 2 && a >= 2 {
            dots.push((l, r, t, b))
        }
    }
    if !(1..=6).contains(&blobs.len()) || dots.len() > 3000 {
        return String::new();
    }
    blobs.sort_unstable();
    let mut result = String::new();
    for &(l, r, t, b) in &blobs {
        let size = r - l + 1;
        if t.abs_diff(blobs[0].2) > size / 3
            || size.abs_diff(blobs[0].1 - blobs[0].0 + 1) > size / 4
        {
            return String::new();
        }
        let mut pattern = 0u16;
        let selected = dots.iter().filter(|&&(x, y, u, v)| {
            x > l && y < r && u > t && v < b && (y - x + 1) * 20 >= size && (y - x + 1) * 3 <= size
        });
        // A missing corner on a five must not become a legitimate four.
        for &(x, y, u, v) in selected {
            let cell = |twice: usize, span: usize| match twice * 50 / span {
                10..=34 => Some(0usize),
                39..=61 => Some(1),
                66..=90 => Some(2),
                _ => None,
            };
            let (Some(col), Some(row)) =
                (cell(x + y - 2 * l, size), cell(u + v - 2 * t, b - t + 1))
            else {
                return String::new();
            };
            let bit = 1 << (row * 3 + col);
            if pattern & bit != 0 {
                return String::new();
            }
            pattern |= bit;
        }
        if !matches!(
            pattern,
            0b000_010_000
                | 0b100_000_001
                | 0b001_000_100
                | 0b100_010_001
                | 0b001_010_100
                | 0b101_000_101
                | 0b101_010_101
                | 0b101_101_101
                | 0b111_000_111
        ) {
            return String::new();
        }
        let count = pattern.count_ones();
        if !(1..=6).contains(&count) {
            return String::new();
        }
        result.push((48 + count as u8) as char)
    }
    result
}
pub(crate) fn reconcile(
    label: &str,
    dots: &str,
    outside: Option<u32>,
) -> Result<String, &'static str> {
    let faces = if label.is_empty() { dots } else { label };
    if (!label.is_empty() && !dots.is_empty() && label != dots)
        || faces.len() > 6
        || !faces.bytes().all(|b| matches!(b, b'1'..=b'6'))
        || outside.is_some_and(|n| n > 6 || (!faces.is_empty() && n as usize + faces.len() != 6))
    {
        return Err("点数或场内外数量不一致，请手填核对");
    }
    Ok(faces.to_owned())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_inconsistent_evidence() {
        for (label, dots, outside) in [
            ("15", "11", None),
            ("1770", "", None),
            ("1153", "", Some(2000)),
            ("", "15", Some(2)),
        ] {
            assert!(reconcile(label, dots, outside).is_err());
        }
        assert_eq!(reconcile("", "1153", Some(2)).unwrap(), "1153");
    }
}
