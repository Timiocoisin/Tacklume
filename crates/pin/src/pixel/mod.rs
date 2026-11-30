//! Synthetic pin pixel asserts + ownership checks.

use crate::pin::{make_pattern, PinImage};

#[derive(Clone, Debug)]
pub struct AssertResult {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

pub fn run_synthetic_suite() -> Vec<AssertResult> {
    let mut out = Vec::new();
    let px = make_pattern("rgb_blocks", 64, 64);
    let img = PinImage::from_bgra(64, 64, px.clone(), 10, 10);
    out.push(check(
        "bgra_order",
        sample(&img.pixels, 64, 0, 0) == (0, 0, 255, 255),
        "red block BGRA",
    ));
    out.push(check(
        "no_vflip_top_left",
        sample(&img.pixels, 64, 0, 0).2 == 255,
        "top-left is red band",
    ));
    let mut scaled = img.clone();
    scaled.current_scale = 2.0;
    let (dw, dh) = scaled.display_size();
    out.push(check("scale_aspect", dw == 128 && dh == 128, "2x size"));
    scaled.reset_scale();
    out.push(check(
        "reset_keeps_pixels",
        scaled.pixels == px && scaled.current_scale == 1.0,
        "opacity/scale must not mutate buffer",
    ));
    let mut op = scaled.clone();
    op.opacity = 0.5;
    out.push(check(
        "opacity_no_mutate",
        op.pixels == px,
        "window opacity independent of pixels",
    ));
    let border = make_pattern("border1", 32, 32);
    out.push(check(
        "border_corners",
        sample(&border, 32, 0, 0) == (0, 0, 0, 255)
            && sample(&border, 32, 31, 31) == (0, 0, 0, 255),
        "1px border",
    ));
    // Ownership: pin buffer size == crop only
    out.push(check(
        "owned_bytes_eq_wh",
        img.pixels.len() == 64 * 64 * 4,
        "no full-desktop buffer",
    ));
    out
}

fn sample(px: &[u8], w: u32, x: u32, y: u32) -> (u8, u8, u8, u8) {
    let i = ((y * w + x) * 4) as usize;
    (px[i], px[i + 1], px[i + 2], px[i + 3])
}

fn check(name: &'static str, ok: bool, detail: &str) -> AssertResult {
    AssertResult {
        name,
        ok,
        detail: detail.into(),
    }
}

pub fn format_report(results: &[AssertResult]) -> String {
    let pass = results.iter().filter(|r| r.ok).count();
    let mut s = format!(
        "synthetic_pin_pixel pass={pass} fail={}\n",
        results.len() - pass
    );
    for r in results {
        s.push_str(&format!(
            "{} {} — {}\n",
            if r.ok { "PASS" } else { "FAIL" },
            r.name,
            r.detail
        ));
    }
    s
}
