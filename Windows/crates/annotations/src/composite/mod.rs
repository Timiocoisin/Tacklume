//! CompositeImage: original + annotations → independent BGRA output.

use crate::doc::{AnnotationDocument, AnnotationObject, AnnotationType};
use crate::timing::{qpc, qpc_freq, qpc_ms};

pub struct CompositeImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>, // BGRA
}

/// Software composite (authoritative for pixel asserts). D2D path measured separately.
pub fn composite_cpu(doc: &AnnotationDocument) -> Result<(CompositeImage, f64), String> {
    let t0 = qpc();
    if !doc.verify_original_intact() {
        return Err("original image mutated".into());
    }
    let w = doc.image_width;
    let h = doc.image_height;
    let mut out = doc.original_image.clone();
    let mut anns: Vec<&AnnotationObject> = doc.annotations.iter().collect();
    anns.sort_by_key(|a| a.z_order);
    for a in anns {
        if a.annotation_type == AnnotationType::Eraser {
            apply_eraser(&mut out, &doc.original_image, w, h, a);
        } else {
            apply_annotation(&mut out, w, h, a);
        }
    }
    let ms = qpc_ms(t0, qpc(), qpc_freq());
    Ok((
        CompositeImage {
            width: w,
            height: h,
            pixels: out,
        },
        ms,
    ))
}

/// Apply a transient object to a caller-owned copy of the committed image.
pub fn composite_preview_object(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    draft: &AnnotationObject,
) {
    debug_assert_eq!(pixels.len(), width as usize * height as usize * 4);
    apply_annotation(pixels, width, height, draft);
}

fn put(px: &mut [u8], w: u32, x: i32, y: i32, c: [u8; 4], opacity: f32) {
    if x < 0 || y < 0 || x >= w as i32 {
        return;
    }
    let h = (px.len() / 4) / w as usize;
    if y >= h as i32 {
        return;
    }
    let i = ((y as u32 * w + x as u32) * 4) as usize;
    let a = (c[3] as f32 / 255.0) * opacity.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    for k in 0..3 {
        let src = c[k] as f32;
        let dst = px[i + k] as f32;
        px[i + k] = (src * a + dst * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
    }
    px[i + 3] = 255;
}

fn apply_annotation(px: &mut [u8], w: u32, h: u32, a: &AnnotationObject) {
    match a.annotation_type {
        AnnotationType::Rect => {
            let (l, t, r, b) = a.geometry.normalized();
            stroke_rect(
                px,
                w,
                h,
                l,
                t,
                r,
                b,
                a.stroke_color,
                a.stroke_width,
                a.opacity,
            );
        }
        AnnotationType::Ellipse => {
            let (l, t, r, b) = a.geometry.normalized();
            stroke_ellipse(
                px,
                w,
                h,
                l,
                t,
                r,
                b,
                a.stroke_color,
                a.stroke_width,
                a.opacity,
            );
        }
        AnnotationType::Line | AnnotationType::Arrow => {
            stroke_line(
                px,
                w,
                h,
                a.geometry.x0,
                a.geometry.y0,
                a.geometry.x1,
                a.geometry.y1,
                a.stroke_color,
                a.stroke_width,
                a.opacity,
            );
            if a.annotation_type == AnnotationType::Arrow {
                draw_arrow_head(px, w, h, a);
            }
        }
        AnnotationType::Pen | AnnotationType::Highlighter => {
            let col = if a.annotation_type == AnnotationType::Highlighter {
                let mut c = a.stroke_color;
                c[3] = ((c[3] as f32) * 0.35).round() as u8;
                c
            } else {
                a.stroke_color
            };
            let pts = simplify_points(&a.points, 1.5);
            for win in pts.windows(2) {
                stroke_line(
                    px,
                    w,
                    h,
                    win[0].0,
                    win[0].1,
                    win[1].0,
                    win[1].1,
                    col,
                    a.stroke_width,
                    a.opacity,
                );
            }
        }
        AnnotationType::Serial => {} // Desktop serial glyphs are rendered through DirectWrite.
        AnnotationType::Text => {
            if let Some(t) = &a.text {
                // Minimal glyph: draw text as filled rects per char cell (placeholder for layout)
                // Real DWrite path used in render::d2d_text_probe; CPU composite stamps readable blocks.
                stamp_text_blocks(px, w, h, t);
            }
        }
        AnnotationType::Mosaic => {
            if let Some(m) = &a.mosaic {
                apply_redaction(px, w, h, a, m);
            } else {
                let (l, t, r, b) = a.geometry.normalized();
                apply_mosaic_xy(px, w, h, l, t, r, b, 8);
            }
        }
        AnnotationType::Eraser => {}
        AnnotationType::SolidBlock => {
            let (l, t, r, b) = a.geometry.normalized();
            fill_rect(px, w, h, l, t, r, b, a.fill_color, a.opacity);
        }
    }
}

pub fn simplify_points(pts: &[(f32, f32)], min_dist: f32) -> Vec<(f32, f32)> {
    if pts.is_empty() {
        return Vec::new();
    }
    let mut out = vec![pts[0]];
    for &p in pts.iter().skip(1) {
        let last = *out.last().unwrap();
        let dx = p.0 - last.0;
        let dy = p.1 - last.1;
        if (dx * dx + dy * dy).sqrt() >= min_dist {
            out.push(p);
        }
    }
    if out.last() != pts.last() {
        out.push(*pts.last().unwrap());
    }
    out
}

fn stroke_rect(
    px: &mut [u8],
    w: u32,
    h: u32,
    l: f32,
    t: f32,
    r: f32,
    b: f32,
    c: [u8; 4],
    width: f32,
    opacity: f32,
) {
    let wi = width.max(1.0).round() as i32;
    for i in 0..wi {
        let lf = l + i as f32;
        let rf = r - i as f32;
        let tf = t + i as f32;
        let bf = b - i as f32;
        stroke_line(px, w, h, lf, tf, rf, tf, c, 1.0, opacity);
        stroke_line(px, w, h, lf, bf, rf, bf, c, 1.0, opacity);
        stroke_line(px, w, h, lf, tf, lf, bf, c, 1.0, opacity);
        stroke_line(px, w, h, rf, tf, rf, bf, c, 1.0, opacity);
    }
}

fn fill_rect(
    px: &mut [u8],
    w: u32,
    h: u32,
    l: f32,
    t: f32,
    r: f32,
    b: f32,
    c: [u8; 4],
    opacity: f32,
) {
    let x0 = l.round().max(0.0) as i32;
    let y0 = t.round().max(0.0) as i32;
    let x1 = r.round().min(w as f32) as i32;
    let y1 = b.round().min(h as f32) as i32;
    for y in y0..y1 {
        for x in x0..x1 {
            put(px, w, x, y, c, opacity);
        }
    }
}

fn stroke_ellipse(
    px: &mut [u8],
    w: u32,
    h: u32,
    l: f32,
    t: f32,
    r: f32,
    b: f32,
    c: [u8; 4],
    width: f32,
    opacity: f32,
) {
    let cx = (l + r) * 0.5;
    let cy = (t + b) * 0.5;
    let rx = ((r - l) * 0.5).abs().max(1.0);
    let ry = ((b - t) * 0.5).abs().max(1.0);
    let steps = ((rx + ry) as i32 * 4).max(32);
    let mut prev = (cx + rx, cy);
    for i in 1..=steps {
        let ang = std::f32::consts::TAU * (i as f32) / (steps as f32);
        let p = (cx + rx * ang.cos(), cy + ry * ang.sin());
        stroke_line(px, w, h, prev.0, prev.1, p.0, p.1, c, width, opacity);
        prev = p;
    }
}

fn stroke_line(
    px: &mut [u8],
    w: u32,
    h: u32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    c: [u8; 4],
    width: f32,
    opacity: f32,
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let n = ((dx.abs() + dy.abs()).max(1.0)) as i32;
    let rad = (width * 0.5).max(0.5);
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let x = x0 + dx * t;
        let y = y0 + dy * t;
        let x0i = (x - rad).floor() as i32;
        let y0i = (y - rad).floor() as i32;
        let x1i = (x + rad).ceil() as i32;
        let y1i = (y + rad).ceil() as i32;
        for yy in y0i..=y1i {
            for xx in x0i..=x1i {
                let ddx = xx as f32 - x;
                let ddy = yy as f32 - y;
                if ddx * ddx + ddy * ddy <= rad * rad {
                    if xx >= 0 && yy >= 0 && xx < w as i32 && yy < h as i32 {
                        put(px, w, xx, yy, c, opacity);
                    }
                }
            }
        }
    }
    let _ = h;
}

fn draw_arrow_head(px: &mut [u8], w: u32, h: u32, a: &AnnotationObject) {
    let dx = a.geometry.x1 - a.geometry.x0;
    let dy = a.geometry.y1 - a.geometry.y0;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ux = dx / len;
    let uy = dy / len;
    let head = (a.stroke_width * 4.0).max(8.0);
    let bx = a.geometry.x1 - ux * head;
    let by = a.geometry.y1 - uy * head;
    let px_ = -uy;
    let py_ = ux;
    let wing = head * 0.5;
    stroke_line(
        px,
        w,
        h,
        a.geometry.x1,
        a.geometry.y1,
        bx + px_ * wing,
        by + py_ * wing,
        a.stroke_color,
        a.stroke_width,
        a.opacity,
    );
    stroke_line(
        px,
        w,
        h,
        a.geometry.x1,
        a.geometry.y1,
        bx - px_ * wing,
        by - py_ * wing,
        a.stroke_color,
        a.stroke_width,
        a.opacity,
    );
}

fn stamp_text_blocks(px: &mut [u8], w: u32, h: u32, t: &crate::doc::TextProps) {
    let (l, top, _, _) = t.text_bounds.normalized();
    let mut x = l.round() as i32;
    let mut y = top.round() as i32;
    let fs = t.font_size.max(8.0) as i32;
    for ch in t.text.chars() {
        if ch == '\n' {
            y += fs + 2;
            x = l.round() as i32;
            continue;
        }
        // 字格：画一个 fs×fs 的色块，保证中英位置可测
        for yy in 0..fs {
            for xx in 0..(fs / 2).max(4) {
                put(px, w, x + xx, y + yy, t.text_color, 1.0);
            }
        }
        x += (fs / 2).max(4) + 1;
        if x >= w as i32 {
            break;
        }
    }
    let _ = h;
}

fn apply_redaction(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    object: &crate::doc::AnnotationObject,
    style: &crate::doc::MosaicProps,
) {
    use crate::doc::MosaicEffect;
    let Some((x0, y0, x1, y1, mask)) = annotation_mask(width, height, &style.region, object) else {
        return;
    };
    let (w, h) = (x1 - x0, y1 - y0);
    let stride = width as usize * 4;
    if mask.is_empty() && style.effect == MosaicEffect::Pixelate {
        apply_mosaic_xy(
            pixels,
            width,
            height,
            x0 as f32,
            y0 as f32,
            x1 as f32,
            y1 as f32,
            style.block_size,
        );
        return;
    }
    let mut patch = Vec::with_capacity(w * h * 4);
    for y in y0..y1 {
        patch.extend_from_slice(&pixels[y * stride + x0 * 4..y * stride + x1 * 4]);
    }
    match style.effect {
        MosaicEffect::Pixelate => apply_mosaic_xy(
            &mut patch,
            w as u32,
            h as u32,
            0.0,
            0.0,
            w as f32,
            h as f32,
            style.block_size,
        ),
        MosaicEffect::Blur => {
            blur_redaction(&mut patch, w, h, style.blur_radius.clamp(1, 64) as usize)
        }
    }
    for y in 0..h {
        let dst = ((y + y0) * width as usize + x0) * 4;
        if mask.is_empty() {
            pixels[dst..dst + w * 4].copy_from_slice(&patch[y * w * 4..(y + 1) * w * 4]);
        } else {
            for x in 0..w {
                let i = y * w + x;
                if mask[i] {
                    pixels[dst + x * 4..dst + x * 4 + 4].copy_from_slice(&patch[i * 4..i * 4 + 4]);
                }
            }
        }
    }
}

pub fn apply_eraser(
    pixels: &mut [u8],
    original: &[u8],
    width: u32,
    height: u32,
    object: &AnnotationObject,
) {
    let Some((x0, y0, x1, y1, mask)) = annotation_mask(width, height, &object.geometry, object)
    else {
        return;
    };
    let (w, h) = (x1 - x0, y1 - y0);
    for y in 0..h {
        let dst = ((y + y0) * width as usize + x0) * 4;
        if mask.is_empty() {
            pixels[dst..dst + w * 4].copy_from_slice(&original[dst..dst + w * 4]);
        } else {
            for x in 0..w {
                if mask[y * w + x] {
                    let i = dst + x * 4;
                    pixels[i..i + 4].copy_from_slice(&original[i..i + 4]);
                }
            }
        }
    }
}

fn annotation_mask(
    width: u32,
    height: u32,
    region: &crate::doc::Geometry,
    object: &AnnotationObject,
) -> Option<(usize, usize, usize, usize, Vec<bool>)> {
    let (mut left, mut top, mut right, mut bottom) = region.normalized();
    let radius = object.stroke_width.clamp(1.0, 100.0) * 0.5;
    let brush = !object.points.is_empty();
    if brush {
        left = f32::INFINITY;
        top = f32::INFINITY;
        right = f32::NEG_INFINITY;
        bottom = f32::NEG_INFINITY;
        for &(x, y) in &object.points {
            left = left.min(x - radius);
            top = top.min(y - radius);
            right = right.max(x + radius);
            bottom = bottom.max(y + radius);
        }
    }
    let x0 = left.floor().clamp(0.0, width as f32) as usize;
    let y0 = top.floor().clamp(0.0, height as f32) as usize;
    let x1 = right.ceil().clamp(0.0, width as f32) as usize;
    let y1 = bottom.ceil().clamp(0.0, height as f32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return None;
    }

    let (w, h) = (x1 - x0, y1 - y0);
    let mut mask = if brush {
        vec![false; w * h]
    } else {
        Vec::new()
    };
    if brush {
        for segment in object.points.windows(2) {
            let [(ax, ay), (bx, by)] = segment else {
                continue;
            };
            let dx = bx - ax;
            let dy = by - ay;
            let length = dx.hypot(dy);
            // Split long segments so a diagonal doesn't scan its entire bounding box.
            let steps = (length / radius.max(8.0)).ceil().max(1.0) as usize;
            for step in 0..steps {
                let start = step as f32 / steps as f32;
                let end = (step + 1) as f32 / steps as f32;
                let (ax, ay, bx, by) = (
                    ax + dx * start,
                    ay + dy * start,
                    ax + dx * end,
                    ay + dy * end,
                );
                let (dx, dy) = (bx - ax, by - ay);
                let length2 = (dx * dx + dy * dy).max(f32::EPSILON);
                let l = ((ax.min(bx) - radius).floor() as i32).max(x0 as i32) as usize;
                let t = ((ay.min(by) - radius).floor() as i32).max(y0 as i32) as usize;
                let r = ((ax.max(bx) + radius).ceil().max(0.0) as usize).min(x1);
                let b = ((ay.max(by) + radius).ceil().max(0.0) as usize).min(y1);
                for y in t..b {
                    for x in l..r {
                        let ox = x as f32 + 0.5 - ax;
                        let oy = y as f32 + 0.5 - ay;
                        let f = ((ox * dx + oy * dy) / length2).clamp(0.0, 1.0);
                        if (ox - f * dx).powi(2) + (oy - f * dy).powi(2) <= radius * radius {
                            mask[(y - y0) * w + (x - x0)] = true;
                        }
                    }
                }
            }
        }
    }
    Some((x0, y0, x1, y1, mask))
}

fn blur_redaction(pixels: &mut [u8], width: usize, height: usize, radius: usize) {
    let mut temp = vec![0; pixels.len()];
    let pass = |source: &[u8], output: &mut [u8], horizontal: bool| {
        let (lines, length, stride, jump) = if horizontal {
            (height, width, 4, width * 4)
        } else {
            (width, height, width * 4, 4)
        };
        for line in 0..lines {
            let base = line * jump;
            let mut sum = [0u32; 3];
            let mut left = 0;
            let mut right = 0;
            for center in 0..length {
                let first = center.saturating_sub(radius);
                let last = (center + radius + 1).min(length);
                while right < last {
                    for c in 0..3 {
                        sum[c] += u32::from(source[base + right * stride + c]);
                    }
                    right += 1;
                }
                while left < first {
                    for c in 0..3 {
                        sum[c] -= u32::from(source[base + left * stride + c]);
                    }
                    left += 1;
                }
                for c in 0..3 {
                    output[base + center * stride + c] = (sum[c] / (right - left) as u32) as u8;
                }
                output[base + center * stride + 3] = 255;
            }
        }
    };
    pass(pixels, &mut temp, true);
    pass(&temp, pixels, false);
}

fn apply_mosaic_xy(px: &mut [u8], w: u32, h: u32, l: f32, t: f32, r: f32, b: f32, block: u32) {
    let x0 = l.round().max(0.0) as u32;
    let y0 = t.round().max(0.0) as u32;
    let x1 = r.round().min(w as f32).max(0.0) as u32;
    let y1 = b.round().min(h as f32).max(0.0) as u32;
    let bs = block.max(2);
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let xe = (x + bs).min(x1);
            let ye = (y + bs).min(y1);
            // average block from current buffer (includes prior draws — mosaic of visible)
            let mut sum = [0u32; 4];
            let mut n = 0u32;
            for yy in y..ye {
                for xx in x..xe {
                    let i = ((yy * w + xx) * 4) as usize;
                    for k in 0..4 {
                        sum[k] += px[i + k] as u32;
                    }
                    n += 1;
                }
            }
            if n > 0 {
                let avg = [
                    (sum[0] / n) as u8,
                    (sum[1] / n) as u8,
                    (sum[2] / n) as u8,
                    255u8,
                ];
                for yy in y..ye {
                    for xx in x..xe {
                        let i = ((yy * w + xx) * 4) as usize;
                        px[i..i + 4].copy_from_slice(&avg);
                    }
                }
            }
            x += bs;
        }
        y += bs;
    }
    let _ = h;
}
