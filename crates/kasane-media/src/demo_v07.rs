//! v0.7 demo: 2.5D signboard cluster with a camera orbit.
//!
//! Recreates the *technique* of a reference frame (flat 2D
//! posters / logos / badges / cut-outs standing as planes in 3D
//! space while the camera swings around them, with one yellow
//! poster repeated three times receding in depth) using only
//! procedurally generated original artwork — no programme logos
//! or likenesses. Exercises the v0.7 features: Repeater
//! `Array3d` (keyframed fractional count, XYZ offset / rotation
//! increment, opacity decay) and plane back-face modes, plus an
//! extruded logo, a box-built van model, light + shadows.

use crate::tools::FfmpegTools;
use crate::MediaError;
use kasane_core::*;
use kasane_render::Frame;
use std::path::{Path, PathBuf};

// ---------- tiny procedural painting helpers ----------

type Rgba = [f32; 4];

fn blend(f: &mut Frame, x: i32, y: i32, c: Rgba) {
    if x < 0 || y < 0 || x >= f.width as i32 || y >= f.height as i32 || c[3] <= 0.0 {
        return;
    }
    let i = (y as usize * f.width as usize + x as usize) * 4;
    let a = c[3].clamp(0.0, 1.0);
    let da = f.px[i + 3];
    let out_a = a + da * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    for k in 0..3 {
        f.px[i + k] = (c[k] * a + f.px[i + k] * da * (1.0 - a)) / out_a;
    }
    f.px[i + 3] = out_a;
}

fn fill_rect(f: &mut Frame, x0: f32, y0: f32, x1: f32, y1: f32, c: Rgba) {
    for y in y0.floor() as i32..y1.ceil() as i32 {
        for x in x0.floor() as i32..x1.ceil() as i32 {
            blend(f, x, y, c);
        }
    }
}

fn fill_circle(f: &mut Frame, cx: f32, cy: f32, r: f32, c: Rgba) {
    let (x0, x1) = ((cx - r).floor() as i32, (cx + r).ceil() as i32);
    let (y0, y1) = ((cy - r).floor() as i32, (cy + r).ceil() as i32);
    for y in y0..y1 {
        for x in x0..x1 {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let cov = (r - d + 0.5).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend(f, x, y, [c[0], c[1], c[2], c[3] * cov]);
            }
        }
    }
}

fn ring(f: &mut Frame, cx: f32, cy: f32, r: f32, w: f32, c: Rgba) {
    let rr = r + w / 2.0;
    for y in (cy - rr).floor() as i32..(cy + rr).ceil() as i32 {
        for x in (cx - rr).floor() as i32..(cx + rr).ceil() as i32 {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let cov = (w / 2.0 - (d - r).abs() + 0.5).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend(f, x, y, [c[0], c[1], c[2], c[3] * cov]);
            }
        }
    }
}

fn fill_poly(f: &mut Frame, pts: &[(f32, f32)], c: Rgba) {
    if pts.len() < 3 {
        return;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in pts {
        x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y);
    }
    for y in y0.floor() as i32..y1.ceil() as i32 {
        for x in x0.floor() as i32..x1.ceil() as i32 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut inside = false;
            let mut j = pts.len() - 1;
            for i in 0..pts.len() {
                let (xi, yi) = pts[i];
                let (xj, yj) = pts[j];
                if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
                    inside = !inside;
                }
                j = i;
            }
            if inside {
                blend(f, x, y, c);
            }
        }
    }
}

fn thick_line(f: &mut Frame, a: (f32, f32), b: (f32, f32), w: f32, c: Rgba) {
    let steps = ((b.0 - a.0).hypot(b.1 - a.1) / 2.0).ceil().max(1.0) as i32;
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        fill_circle(f, a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, w / 2.0, c);
    }
}

fn polyline(f: &mut Frame, pts: &[(f32, f32)], w: f32, c: Rgba) {
    for seg in pts.windows(2) {
        thick_line(f, seg[0], seg[1], w, c);
    }
}

/// Stamp rasterised text centred at (cx, cy).
fn stamp_text(f: &mut Frame, text: &str, size: f64, color: [f64; 4], cx: f32, cy: f32) {
    stamp_text_stroke(f, text, size, color, [0.0; 4], 0.0, cx, cy);
}

fn stamp_text_stroke(
    f: &mut Frame, text: &str, size: f64, color: [f64; 4],
    stroke: [f64; 4], stroke_w: f64, cx: f32, cy: f32,
) {
    let data = TextData {
        text: text.into(),
        size,
        color,
        stroke_color: stroke,
        stroke_width: stroke_w,
        align: 1,
        ..Default::default()
    };
    if let Some(img) = crate::text::rasterize_text(&data) {
        let ox = cx - img.width as f32 / 2.0;
        let oy = cy - img.height as f32 / 2.0;
        for y in 0..img.height {
            for x in 0..img.width {
                let p = img.pixel(x, y);
                if p[3] > 0.0 {
                    blend(f, (ox + x as f32) as i32, (oy + y as f32) as i32, p);
                }
            }
        }
    }
}

/// Deterministic LCG for texture noise.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f32) / (1u64 << 31) as f32
    }
}

const YELLOW: Rgba = [1.0, 0.83, 0.05, 1.0];
const MAGENTA: Rgba = [0.92, 0.10, 0.62, 1.0];
const NAVY: Rgba = [0.04, 0.07, 0.38, 1.0];
const INK: Rgba = [0.05, 0.05, 0.08, 1.0];
const SKIN: Rgba = [1.0, 0.85, 0.35, 1.0];
const WHITE: Rgba = [1.0, 1.0, 1.0, 1.0];

// ---------- generated artwork ----------

fn blue_background() -> Frame {
    let (w, h) = (3000u32, 1700u32);
    let mut f = Frame::new(w, h);
    let mut rng = Rng(0x5eed);
    for y in 0..h {
        let t = y as f32 / h as f32;
        // Saturated broadcast blue, brighter centre band.
        let glow = (-((t - 0.45) * 2.6).powi(2)).exp() * 0.25;
        let base = [0.0, 0.08 + glow * 0.4, 0.78 + glow, 1.0];
        let scan = if y % 4 == 3 { 0.82 } else { 1.0 };
        for x in 0..w {
            let cx = (x as f32 / w as f32 - 0.5).abs();
            let vig = 1.0 - cx * cx * 0.55;
            let i = (y as usize * w as usize + x as usize) * 4;
            f.px[i] = base[0] * scan * vig;
            f.px[i + 1] = base[1] * scan * vig;
            f.px[i + 2] = base[2] * scan * vig;
            f.px[i + 3] = 1.0;
        }
    }
    // Horizontal streaks / tape noise.
    for _ in 0..260 {
        let y = rng.next() * h as f32;
        let x = rng.next() * w as f32;
        let len = 60.0 + rng.next() * 700.0;
        let bright = rng.next() > 0.45;
        let c = if bright { [0.35, 0.55, 1.0, 0.16] } else { [0.0, 0.0, 0.35, 0.22] };
        fill_rect(&mut f, x, y, x + len, y + 2.0 + rng.next() * 4.0, c);
    }
    f
}

fn yellow_poster() -> Frame {
    let mut f = Frame::filled(300, 420, [1.0, 0.83, 0.05, 1.0]);
    // Slight vertical shading + black border.
    for y in 0..420 {
        let s = 1.0 - y as f32 / 420.0 * 0.12;
        fill_rect(&mut f, 0.0, y as f32, 300.0, y as f32 + 1.0,
            [0.45, 0.30, 0.0, (1.0 - s) * 0.55]);
    }
    fill_rect(&mut f, 0.0, 0.0, 300.0, 10.0, INK);
    fill_rect(&mut f, 0.0, 410.0, 300.0, 420.0, INK);
    fill_rect(&mut f, 0.0, 0.0, 10.0, 420.0, INK);
    fill_rect(&mut f, 290.0, 0.0, 300.0, 420.0, INK);
    // Header band.
    fill_rect(&mut f, 10.0, 10.0, 290.0, 52.0, INK);
    stamp_text(&mut f, "DETECTIVE K. PRESENTS", 21.0, [1.0, 1.0, 1.0, 1.0], 150.0, 32.0);
    // Silhouette: hat + head + shoulders, magnifier.
    fill_circle(&mut f, 138.0, 138.0, 46.0, INK); // head
    fill_poly(&mut f, &[(70.0, 118.0), (206.0, 118.0), (186.0, 84.0), (92.0, 84.0)], INK); // hat crown
    fill_rect(&mut f, 52.0, 112.0, 224.0, 126.0, INK); // brim
    fill_poly(&mut f, &[(62.0, 228.0), (86.0, 176.0), (190.0, 176.0), (216.0, 228.0)], INK); // shoulders
    ring(&mut f, 222.0, 168.0, 34.0, 11.0, INK);
    thick_line(&mut f, (246.0, 194.0), (276.0, 232.0), 13.0, INK);
    fill_circle(&mut f, 210.0, 156.0, 9.0, [1.0, 1.0, 1.0, 0.55]);
    // Copy.
    stamp_text(&mut f, "KASANE FEST", 40.0, [0.05, 0.05, 0.08, 1.0], 150.0, 262.0);
    stamp_text(&mut f, "2HOUR SPECIAL", 34.0, [0.05, 0.05, 0.08, 1.0], 150.0, 306.0);
    for i in 0..5 {
        let cx = 70.0 + i as f32 * 40.0;
        fill_poly(&mut f, &[(cx, 330.0), (cx + 9.0, 341.0), (cx, 352.0), (cx - 9.0, 341.0)], INK);
    }
    fill_rect(&mut f, 10.0, 364.0, 290.0, 410.0, MAGENTA);
    stamp_text(&mut f, "SAT 19:00 ON AIR", 27.0, [1.0, 1.0, 1.0, 1.0], 150.0, 388.0);
    f
}

fn badge() -> Frame {
    let mut f = Frame::new(400, 400);
    let (cx, cy) = (200.0f32, 190.0f32);
    fill_circle(&mut f, cx, cy, 188.0, NAVY);
    ring(&mut f, cx, cy, 184.0, 7.0, WHITE);
    // Stars around the navy ring.
    for i in 0..24 {
        let a = i as f32 / 24.0 * std::f32::consts::TAU;
        let (sx, sy) = (cx + a.cos() * 166.0, cy + a.sin() * 166.0);
        let mut star = Vec::new();
        for k in 0..10 {
            let ang = k as f32 / 10.0 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let r = if k % 2 == 0 { 11.0 } else { 4.5 };
            star.push((sx + ang.cos() * r, sy + ang.sin() * r));
        }
        fill_poly(&mut f, &star, WHITE);
    }
    // Sunburst disc.
    fill_circle(&mut f, cx, cy, 148.0, [1.0, 0.75, 0.95, 1.0]);
    for i in 0..24 {
        if i % 2 == 0 {
            continue;
        }
        let a0 = i as f32 / 24.0 * std::f32::consts::TAU;
        let a1 = (i + 1) as f32 / 24.0 * std::f32::consts::TAU;
        fill_poly(&mut f, &[
            (cx, cy),
            (cx + a0.cos() * 148.0, cy + a0.sin() * 148.0),
            (cx + a1.cos() * 148.0, cy + a1.sin() * 148.0),
        ], MAGENTA);
    }
    ring(&mut f, cx, cy, 148.0, 6.0, WHITE);
    // Masked wrestler-ish bust silhouette (original).
    fill_poly(&mut f, &[(118.0, 330.0), (132.0, 252.0), (268.0, 252.0), (282.0, 330.0)], SKIN);
    fill_circle(&mut f, cx, 208.0, 52.0, SKIN);
    fill_poly(&mut f, &[(150.0, 196.0), (250.0, 196.0), (242.0, 150.0), (158.0, 150.0)], MAGENTA); // mask top
    fill_rect(&mut f, 148.0, 196.0, 252.0, 216.0, MAGENTA); // mask band
    fill_circle(&mut f, 178.0, 206.0, 9.0, WHITE);
    fill_circle(&mut f, 222.0, 206.0, 9.0, WHITE);
    fill_circle(&mut f, 178.0, 206.0, 4.0, INK);
    fill_circle(&mut f, 222.0, 206.0, 4.0, INK);
    fill_poly(&mut f, &[(186.0, 240.0), (214.0, 240.0), (200.0, 256.0)], [0.85, 0.35, 0.25, 1.0]); // mouth
    // Ribbon banner.
    fill_poly(&mut f, &[(38.0, 306.0), (362.0, 306.0), (344.0, 356.0), (56.0, 356.0)], MAGENTA);
    fill_poly(&mut f, &[(38.0, 306.0), (10.0, 330.0), (44.0, 344.0), (56.0, 356.0)], [0.65, 0.05, 0.45, 1.0]);
    fill_poly(&mut f, &[(362.0, 306.0), (390.0, 330.0), (356.0, 344.0), (344.0, 356.0)], [0.65, 0.05, 0.45, 1.0]);
    stamp_text(&mut f, "KASANE FEST", 38.0, [1.0, 1.0, 1.0, 1.0], cx, 332.0);
    f
}

fn brick_wall() -> Frame {
    let mut f = Frame::filled(760, 560, [0.42, 0.36, 0.32, 1.0]);
    let mut rng = Rng(0xb21c);
    let (bw, bh, gap) = (118.0f32, 44.0f32, 7.0f32);
    let mut row = 0;
    let mut y = 6.0;
    while y < 560.0 {
        let offset = if row % 2 == 0 { 0.0 } else { -bw / 2.0 };
        let mut x = offset + 6.0;
        while x < 760.0 {
            let v = rng.next();
            let c = [0.55 + v * 0.25, 0.22 + v * 0.12, 0.16 + v * 0.08, 1.0];
            fill_rect(&mut f, x, y, x + bw - gap, y + bh - gap, c);
            fill_rect(&mut f, x, y, x + bw - gap, y + 5.0,
                [1.0, 0.75, 0.6, 0.20]); // top highlight
            x += bw;
        }
        y += bh;
        row += 1;
    }
    // Plaster patch + grime.
    fill_poly(&mut f, &[(520.0, 60.0), (730.0, 40.0), (750.0, 210.0), (560.0, 240.0)],
        [0.82, 0.78, 0.70, 0.85]);
    for _ in 0..500 {
        let (x, y) = (rng.next() * 760.0, rng.next() * 560.0);
        fill_rect(&mut f, x, y, x + 3.0, y + 3.0, [0.1, 0.08, 0.06, 0.18]);
    }
    f
}

fn graffiti() -> Frame {
    let mut f = Frame::new(700, 500);
    // Magenta tag scribble with white highlight pass.
    let tag: Vec<(f32, f32)> = (0..=60)
        .map(|i| {
            let t = i as f32 / 60.0;
            (60.0 + t * 560.0, 200.0 + (t * 19.0).sin() * 85.0 * (1.0 - t * 0.35))
        })
        .collect();
    polyline(&mut f, &tag, 34.0, [0.55, 0.03, 0.38, 0.95]);
    polyline(&mut f, &tag, 22.0, MAGENTA);
    let hi: Vec<(f32, f32)> = tag.iter().map(|&(x, y)| (x - 4.0, y - 6.0)).collect();
    polyline(&mut f, &hi, 6.0, [1.0, 0.75, 0.95, 0.8]);
    // Cyan underline sweep + arrow.
    polyline(&mut f, &[(70.0, 360.0), (300.0, 392.0), (560.0, 372.0)], 16.0,
        [0.1, 0.85, 0.95, 0.95]);
    fill_poly(&mut f, &[(560.0, 340.0), (640.0, 376.0), (556.0, 408.0)], [0.1, 0.85, 0.95, 0.95]);
    // Crown + circles.
    polyline(&mut f, &[(110.0, 96.0), (130.0, 52.0), (162.0, 88.0), (196.0, 48.0),
        (222.0, 92.0), (116.0, 104.0)], 12.0, YELLOW);
    ring(&mut f, 590.0, 110.0, 44.0, 13.0, YELLOW);
    ring(&mut f, 622.0, 168.0, 22.0, 10.0, WHITE);
    stamp_text_stroke(&mut f, "2.5D!", 64.0, [1.0, 1.0, 1.0, 1.0],
        [0.92, 0.10, 0.62, 1.0], 7.0, 350.0, 452.0);
    f
}

fn cutout_person_a() -> Frame {
    // Tall cut-out: yellow skin, magenta jacket, raised arm.
    let mut f = Frame::new(240, 520);
    fill_poly(&mut f, &[(88.0, 330.0), (152.0, 330.0), (162.0, 510.0), (128.0, 510.0),
        (120.0, 400.0), (112.0, 510.0), (78.0, 510.0)], [0.10, 0.12, 0.35, 1.0]); // pants
    fill_poly(&mut f, &[(70.0, 150.0), (170.0, 150.0), (158.0, 340.0), (82.0, 340.0)], MAGENTA); // jacket
    fill_poly(&mut f, &[(104.0, 150.0), (136.0, 150.0), (128.0, 300.0), (112.0, 300.0)], WHITE); // shirt
    thick_line(&mut f, (76.0, 170.0), (34.0, 300.0), 34.0, MAGENTA); // left arm down
    thick_line(&mut f, (164.0, 170.0), (214.0, 62.0), 34.0, MAGENTA); // right arm up
    fill_circle(&mut f, 218.0, 52.0, 20.0, SKIN); // hand
    fill_circle(&mut f, 34.0, 310.0, 18.0, SKIN);
    fill_rect(&mut f, 106.0, 118.0, 134.0, 156.0, SKIN); // neck
    fill_circle(&mut f, 120.0, 84.0, 44.0, SKIN); // head
    fill_poly(&mut f, &[(76.0, 84.0), (82.0, 38.0), (158.0, 38.0), (164.0, 84.0),
        (140.0, 58.0), (100.0, 58.0)], INK); // hair
    fill_circle(&mut f, 104.0, 88.0, 5.0, INK);
    fill_circle(&mut f, 136.0, 88.0, 5.0, INK);
    polyline(&mut f, &[(104.0, 108.0), (120.0, 116.0), (136.0, 108.0)], 5.0, INK);
    f
}

fn cutout_person_b() -> Frame {
    // Suit cut-out with hat, pointing.
    let mut f = Frame::new(260, 480);
    fill_poly(&mut f, &[(96.0, 300.0), (164.0, 300.0), (172.0, 470.0), (138.0, 470.0),
        (130.0, 372.0), (122.0, 470.0), (88.0, 470.0)], [0.08, 0.08, 0.14, 1.0]);
    fill_poly(&mut f, &[(78.0, 138.0), (182.0, 138.0), (168.0, 310.0), (92.0, 310.0)],
        [0.13, 0.15, 0.30, 1.0]); // suit
    fill_poly(&mut f, &[(112.0, 138.0), (148.0, 138.0), (130.0, 230.0)], WHITE); // shirt V
    fill_poly(&mut f, &[(124.0, 150.0), (136.0, 150.0), (133.0, 226.0), (127.0, 226.0)], MAGENTA); // tie
    thick_line(&mut f, (84.0, 158.0), (40.0, 272.0), 32.0, [0.13, 0.15, 0.30, 1.0]);
    thick_line(&mut f, (176.0, 158.0), (238.0, 196.0), 32.0, [0.13, 0.15, 0.30, 1.0]); // pointing
    fill_circle(&mut f, 244.0, 198.0, 17.0, SKIN);
    fill_circle(&mut f, 38.0, 282.0, 17.0, SKIN);
    fill_rect(&mut f, 116.0, 106.0, 144.0, 144.0, SKIN);
    fill_circle(&mut f, 130.0, 74.0, 42.0, SKIN);
    fill_poly(&mut f, &[(88.0, 62.0), (172.0, 62.0), (156.0, 16.0), (104.0, 16.0)], INK); // hat
    fill_rect(&mut f, 72.0, 56.0, 188.0, 70.0, INK);
    fill_circle(&mut f, 114.0, 80.0, 5.0, INK);
    fill_circle(&mut f, 146.0, 80.0, 5.0, INK);
    polyline(&mut f, &[(112.0, 100.0), (130.0, 94.0), (148.0, 100.0)], 5.0, INK);
    f
}

fn blue_tiles() -> Frame {
    let mut f = Frame::new(450, 150);
    for (i, ch) in ["か", "さ", "ね"].iter().enumerate() {
        let x = i as f32 * 150.0;
        fill_rect(&mut f, x + 4.0, 4.0, x + 146.0, 146.0, [0.05, 0.18, 0.85, 1.0]);
        fill_rect(&mut f, x + 4.0, 4.0, x + 146.0, 16.0, [0.45, 0.65, 1.0, 0.8]);
        ring(&mut f, x + 75.0, 75.0, 66.0, 3.0, [1.0, 1.0, 1.0, 0.35]);
        stamp_text(&mut f, ch, 96.0, [1.0, 1.0, 1.0, 1.0], x + 75.0, 78.0);
    }
    f
}

fn signboard() -> Frame {
    let mut f = Frame::filled(560, 190, [0.04, 0.04, 0.06, 1.0]);
    fill_rect(&mut f, 0.0, 0.0, 560.0, 8.0, YELLOW);
    stamp_text(&mut f, "かさね工房", 78.0, [1.0, 1.0, 1.0, 1.0], 280.0, 72.0);
    stamp_text(&mut f, "KASANE WORKSHOP - SIGN & POSTER", 23.0,
        [1.0, 0.83, 0.05, 1.0], 280.0, 146.0);
    f
}

// ---------- van model (boxes -> OBJ + MTL) ----------

fn write_van_obj(dir: &Path) -> Result<PathBuf, MediaError> {
    let mut obj = String::from("mtllib van.mtl\no Van\n");
    let mut vbase = 0u32;
    // (centre, size, material) axis-aligned boxes, Y up, front +X.
    let boxes: &[([f32; 3], [f32; 3], &str)] = &[
        ([-0.25, 1.32, 0.0], [4.3, 1.72, 1.9], "Body"),
        ([1.95, 1.05, 0.0], [0.55, 1.05, 1.84], "Body"),       // nose
        ([1.78, 1.78, 0.0], [0.72, 0.55, 1.68], "Glass"),      // windshield block
        ([-0.55, 1.74, 0.96], [2.7, 0.58, 0.05], "Glass"),    // side windows
        ([-0.55, 1.74, -0.96], [2.7, 0.58, 0.05], "Glass"),
        ([-2.42, 1.55, 0.0], [0.05, 0.7, 1.5], "Glass"),       // rear window
        ([-0.25, 0.92, 0.96], [4.32, 0.16, 0.05], "Stripe"),
        ([-0.25, 0.92, -0.96], [4.32, 0.16, 0.05], "Stripe"),
        ([-0.25, 2.24, 0.0], [3.6, 0.14, 1.7], "Roof"),
        ([2.26, 1.02, 0.62], [0.08, 0.3, 0.42], "Lamp"),
        ([2.26, 1.02, -0.62], [0.08, 0.3, 0.42], "Lamp"),
        ([2.28, 0.52, 0.0], [0.16, 0.3, 1.9], "Bumper"),
        ([-2.44, 0.52, 0.0], [0.14, 0.3, 1.9], "Bumper"),
    ];
    // Box corners and faces (outward normals).
    let faces: [([f32; 3], [usize; 4]); 6] = [
        ([1.0, 0.0, 0.0], [1, 5, 7, 3]),
        ([-1.0, 0.0, 0.0], [4, 0, 2, 6]),
        ([0.0, 1.0, 0.0], [2, 3, 7, 6]),
        ([0.0, -1.0, 0.0], [0, 4, 5, 1]),
        ([0.0, 0.0, 1.0], [4, 6, 7, 5]),
        ([0.0, 0.0, -1.0], [0, 1, 3, 2]),
    ];
    for (centre, size, mat) in boxes {
        let mut corners = [[0.0f32; 3]; 8];
        for i in 0..8 {
            corners[i] = [
                centre[0] + if i & 1 == 0 { -size[0] / 2.0 } else { size[0] / 2.0 },
                centre[1] + if i & 2 == 0 { -size[1] / 2.0 } else { size[1] / 2.0 },
                centre[2] + if i & 4 == 0 { -size[2] / 2.0 } else { size[2] / 2.0 },
            ];
        }
        obj += &format!("usemtl {mat}\n");
        for (normal, quad) in &faces {
            for &ci in quad {
                let c = corners[ci];
                obj += &format!("v {:.4} {:.4} {:.4}\n", c[0], c[1], c[2]);
                obj += &format!("vn {:.1} {:.1} {:.1}\n", normal[0], normal[1], normal[2]);
                obj += "vt 0.0 0.0\n";
            }
            let a = vbase + 1;
            obj += &format!("f {a}/{a}/{a} {}/{}/{} {}/{}/{}\n",
                a + 1, a + 1, a + 1, a + 2, a + 2, a + 2);
            obj += &format!("f {a}/{a}/{a} {}/{}/{} {}/{}/{}\n",
                a + 2, a + 2, a + 2, a + 3, a + 3, a + 3);
            vbase += 4;
        }
    }
    // Wheels: 14-gon prisms, axle along Z.
    for (wx, wz) in [(1.5f32, 0.88f32), (1.5, -0.88), (-1.55, 0.88), (-1.55, -0.88)] {
        let (r, half) = (0.44f32, 0.16f32);
        let seg = 14usize;
        obj += "usemtl Tire\n";
        for s in 0..seg {
            let a0 = s as f32 / seg as f32 * std::f32::consts::TAU;
            let a1 = (s + 1) as f32 / seg as f32 * std::f32::consts::TAU;
            let p = |a: f32, z: f32| [wx + a.cos() * r, 0.44 + a.sin() * r, wz + z];
            let quad = [p(a0, -half), p(a1, -half), p(a1, half), p(a0, half)];
            let n = [(a0.cos() + a1.cos()) / 2.0, (a0.sin() + a1.sin()) / 2.0, 0.0];
            for c in &quad {
                obj += &format!("v {:.4} {:.4} {:.4}\n", c[0], c[1], c[2]);
                obj += &format!("vn {:.4} {:.4} 0.0\n", n[0], n[1]);
                obj += "vt 0.0 0.0\n";
            }
            let a = vbase + 1;
            obj += &format!("f {a}/{a}/{a} {}/{}/{} {}/{}/{}\n",
                a + 1, a + 1, a + 1, a + 2, a + 2, a + 2);
            obj += &format!("f {a}/{a}/{a} {}/{}/{} {}/{}/{}\n",
                a + 2, a + 2, a + 2, a + 3, a + 3, a + 3);
            vbase += 4;
        }
        // Hub caps.
        obj += "usemtl Hub\n";
        for side in [-half - 0.01, half + 0.01] {
            let centre_idx = vbase + 1;
            obj += &format!("v {:.4} 0.4400 {:.4}\n", wx, wz + side);
            obj += &format!("vn 0.0 0.0 {:.1}\n", side.signum());
            obj += "vt 0.0 0.0\n";
            vbase += 1;
            for s in 0..seg {
                let a0 = s as f32 / seg as f32 * std::f32::consts::TAU;
                let a1 = (s + 1) as f32 / seg as f32 * std::f32::consts::TAU;
                for a in [a0, a1] {
                    obj += &format!("v {:.4} {:.4} {:.4}\n",
                        wx + a.cos() * 0.14, 0.44 + a.sin() * 0.14, wz + side);
                    obj += &format!("vn 0.0 0.0 {:.1}\n", side.signum());
                    obj += "vt 0.0 0.0\n";
                    vbase += 1;
                }
                let (b, c) = (vbase - 1, vbase);
                if side > 0.0 {
                    obj += &format!("f {centre_idx}/{centre_idx}/{centre_idx} {b}/{b}/{b} {c}/{c}/{c}\n");
                } else {
                    obj += &format!("f {centre_idx}/{centre_idx}/{centre_idx} {c}/{c}/{c} {b}/{b}/{b}\n");
                }
            }
        }
    }
    let mtl = "\
newmtl Body\nKd 0.16 0.19 0.26\nKs 0.7 0.7 0.75\nNs 220\nillum 2\n\
newmtl Glass\nKd 0.55 0.75 0.9\nKs 1.0 1.0 1.0\nNs 800\nillum 2\n\
newmtl Stripe\nKd 0.92 0.10 0.62\nKs 0.4 0.4 0.4\nNs 120\nillum 2\n\
newmtl Roof\nKd 0.85 0.87 0.9\nKs 0.5 0.5 0.5\nNs 160\nillum 2\n\
newmtl Lamp\nKd 1.0 0.95 0.75\nKs 0.8 0.8 0.8\nNs 400\nillum 2\n\
newmtl Bumper\nKd 0.45 0.47 0.52\nKs 0.6 0.6 0.6\nNs 200\nillum 2\n\
newmtl Tire\nKd 0.05 0.05 0.06\nKs 0.15 0.15 0.15\nNs 40\nillum 2\n\
newmtl Hub\nKd 0.45 0.47 0.52\nKs 0.9 0.9 0.9\nNs 500\nillum 2\n";
    std::fs::write(dir.join("van.mtl"), mtl).map_err(|e| MediaError::Io(e.to_string()))?;
    let path = dir.join("van.obj");
    std::fs::write(&path, obj).map_err(|e| MediaError::Io(e.to_string()))?;
    Ok(path)
}

// ---------- demo project ----------

fn eased(pairs: &[(f64, f64)]) -> Property {
    let mut p = Property::animated(pairs);
    if !p.keyframes.is_empty() {
        p.easy_ease(0);
        let last = p.keyframes.len() - 1;
        p.easy_ease(last);
    }
    p
}

pub fn build_demo_v07(
    dir: &Path,
    tools: &FfmpegTools,
) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;

    // Generate all artwork into `dir` (project-relative paths on save).
    let artwork: Vec<(&str, Frame)> = vec![
        ("blue-bg.png", blue_background()),
        ("poster-yellow.png", yellow_poster()),
        ("badge.png", badge()),
        ("brick-wall.png", brick_wall()),
        ("graffiti.png", graffiti()),
        ("cutout-a.png", cutout_person_a()),
        ("cutout-b.png", cutout_person_b()),
        ("blue-tiles.png", blue_tiles()),
        ("signboard.png", signboard()),
    ];
    let mut paths: Vec<PathBuf> = Vec::new();
    for (name, frame) in &artwork {
        let path = dir.join(name);
        crate::provider::save_png(frame, &path)?;
        paths.push(path);
    }
    let van_path = write_van_obj(dir)?;

    let mut project = Project::new("Kasane v0.7 デモ".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "v0.7 2.5D看板群＋カメラ回り込み".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = 30.0;
        comp.duration_frames = 210;
        comp.background = [0.0, 0.05, 0.55, 1.0];
        comp.markers = vec![
            Marker { frame: 0.0, label: "回り込み開始（-30°）".into() },
            Marker { frame: 80.0, label: "ポスター3枚そろう".into() },
            Marker { frame: 200.0, label: "回り込み終端（+35°）".into() },
        ];
    }
    let mut add_asset = |project: &mut Project, path: &Path| -> Result<Id, MediaError> {
        let info = crate::tools::probe_media(tools, path)?;
        let id = project.alloc_id();
        project.assets.push(Asset {
            id,
            name: path.file_name().unwrap().to_string_lossy().to_string(),
            path: path.to_string_lossy().to_string(),
            kind: info.kind,
            width: info.width,
            height: info.height,
            duration_sec: info.duration_sec,
            fps: info.fps,
            has_audio: info.has_audio,
        });
        Ok(id)
    };
    let mut asset_ids: Vec<Id> = Vec::new();
    for path in &paths {
        asset_ids.push(add_asset(&mut project, path)?);
    }
    let (bg_a, poster_a, badge_a, brick_a, graffiti_a, cut_a, cut_b, tiles_a, sign_a) = (
        asset_ids[0], asset_ids[1], asset_ids[2], asset_ids[3], asset_ids[4],
        asset_ids[5], asset_ids[6], asset_ids[7], asset_ids[8],
    );
    let van_asset = add_asset(&mut project, &van_path)?;

    let comp = project.comp(comp_id).unwrap().clone();
    let mut layers: Vec<Layer> = Vec::new();
    // Image plane helper: anchor = image centre.
    let mut plane = |project: &mut Project, name: &str, asset: Id, w: f64, h: f64,
                     pos: (f64, f64, f64), rot_y: f64| {
        let mut l = Layer::new(project.alloc_id(), name.into(),
            LayerKind::Image { asset }, &comp);
        l.is_3d = true;
        l.transform.anchor = [Property::new(w / 2.0), Property::new(h / 2.0), Property::new(0.0)];
        l.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(pos.2)];
        l.transform.rotation[1] = Property::new(rot_y);
        l
    };

    // Caption (2D overlay, always readable).
    let mut caption = Layer::new(project.alloc_id(),
        "キャプション".into(),
        LayerKind::Text(TextData {
            text: "Kasane v0.7.0 — 2.5D看板群 / Array3d配列".into(),
            size: 26.0,
            color: [1.0, 1.0, 1.0, 1.0],
            stroke_width: 5.0,
            stroke_color: [0.0, 0.0, 0.25, 0.9],
            ..Default::default()
        }), &comp);
    caption.transform.anchor = [Property::new(0.0), Property::new(14.0), Property::new(0.0)];
    caption.transform.position = [Property::new(70.0), Property::new(40.0), Property::new(0.0)];
    layers.push(caption);

    // Camera on a null rig orbiting -30deg -> +35deg, eased.
    let mut camera = Layer::new(project.alloc_id(), "カメラ".into(), LayerKind::Camera, &comp);
    camera.is_3d = true;
    if let Some(cam) = &mut camera.camera {
        cam.target = [Property::new(640.0), Property::new(365.0), Property::new(0.0)];
    }
    let mut rig = Layer::new(project.alloc_id(), "カメラリグ（ヌル）".into(), LayerKind::Null, &comp);
    rig.is_3d = true;
    rig.transform.position = [Property::new(640.0), Property::new(365.0), Property::new(0.0)];
    rig.transform.rotation[1] = eased(&[(0.0, -30.0), (210.0, 35.0)]);
    camera.parent = Some(rig.id);
    let zoom = zoom_for_focal(50.0, 1280.0);
    // Pulled back so the whole cluster sits in blue space,
    // like the reference frame.
    camera.transform.position = [Property::new(0.0), Property::new(0.0), Property::new(-zoom * 1.45)];
    layers.push(camera);
    layers.push(rig);

    // Key light, upper left front.
    let mut light = Layer::new(project.alloc_id(), "ライト".into(),
        LayerKind::Light { intensity: 1.5, color: [1.0, 0.97, 0.92, 1.0] }, &comp);
    light.is_3d = true;
    light.transform.position = [Property::new(280.0), Property::new(80.0), Property::new(-720.0)];
    layers.push(light);

    // Van model driving across the left foreground.
    let mut van_data = ModelData::default();
    van_data.metallic = Property::new(0.25);
    van_data.roughness = Property::new(0.38);
    let mut van = Layer::new(project.alloc_id(), "バン（OBJモデル）".into(),
        LayerKind::Model { asset: van_asset, data: Box::new(van_data) }, &comp);
    van.transform.position = [
        eased(&[(0.0, 155.0), (210.0, 405.0)]),
        eased(&[(0.0, 602.0), (105.0, 588.0), (210.0, 598.0)]),
        Property::new(-25.0),
    ];
    van.transform.scale = [Property::new(44.0), Property::new(44.0), Property::new(44.0)];
    van.transform.rotation[1] = Property::new(-14.0);
    van.material.casts_shadow = true;
    layers.push(van);

    // ★ Poster array: one layer, Array3d, count 1 -> 3.
    let mut posters = plane(&mut project, "黄色ポスター配列（Array3d）",
        poster_a, 300.0, 420.0, (1042.0, 248.0, -70.0), -6.0);
    posters.repeater.enabled = true;
    posters.repeater.mode = RepeaterMode::Array3d;
    posters.repeater.array_count = eased(&[(15.0, 1.0), (80.0, 3.0)]);
    posters.repeater.array_offset = [
        Property::new(-172.0), Property::new(8.0), Property::new(195.0),
    ];
    posters.repeater.array_rotation = [
        Property::new(0.0), Property::new(6.0), Property::new(0.0),
    ];
    posters.repeater.array_scale = Property::new(0.96);
    posters.repeater.opacity_decay = 0.94;
    posters.backface = BackfaceMode::Color;
    posters.backface_color = [0.96, 0.93, 0.85, 1.0];
    posters.material.casts_shadow = true;
    layers.push(posters);

    // Extruded logo text (true 3D extrusion).
    let mut logo = Layer::new(project.alloc_id(), "押し出しロゴ".into(),
        LayerKind::Text(TextData {
            text: "KASANE".into(),
            size: 148.0,
            color: [1.0, 0.83, 0.05, 1.0],
            stroke_width: 9.0,
            stroke_color: [0.04, 0.04, 0.20, 1.0],
            tracking: 2.0,
            ..Default::default()
        }), &comp);
    logo.is_3d = true;
    logo.transform.anchor = [Property::new(300.0), Property::new(78.0), Property::new(0.0)];
    logo.transform.position = [Property::new(425.0), Property::new(205.0), Property::new(-45.0)];
    logo.transform.rotation[1] = Property::new(7.0);
    // True 3D extrusion (v0.7): front face keeps the yellow
    // artwork as texture, dark-gold sides, bright bevel, with
    // the blue background artwork as environment reflection.
    logo.extrusion.enabled = true;
    logo.extrusion.depth = Property::new(48.0);
    logo.extrusion.bevel = Property::new(6.0);
    logo.extrusion.bevel_segments = 3;
    logo.extrusion.front_texture = true;
    logo.extrusion.front = ExtrudeMaterial {
        color: [1.0, 0.83, 0.05, 1.0], metallic: 0.0, roughness: 0.42,
    };
    logo.extrusion.side = ExtrudeMaterial {
        color: [1.0, 0.72, 0.18, 1.0], metallic: 0.35, roughness: 0.38,
    };
    logo.extrusion.bevel_material = ExtrudeMaterial {
        color: [1.0, 0.92, 0.45, 1.0], metallic: 0.50, roughness: 0.20,
    };
    logo.extrusion.env_source = EnvSource::Asset(bg_a);
    logo.extrusion.env_mode = EnvMode::Flat;
    logo.extrusion.reflection = Property::new(0.95);
    logo.extrusion.env_intensity = Property::new(0.9);
    logo.extrusion.detail = 4.0;
    logo.material.casts_shadow = true;
    layers.push(logo);

    // Badges (same asset, two planes).
    let mut badge1 = plane(&mut project, "円形バッジ1", badge_a, 400.0, 400.0,
        (545.0, 382.0, -25.0), -9.0);
    badge1.transform.scale = [Property::new(76.0), Property::new(76.0), Property::new(76.0)];
    badge1.material.casts_shadow = true;
    layers.push(badge1);
    let mut badge2 = plane(&mut project, "円形バッジ2", badge_a, 400.0, 400.0,
        (498.0, 578.0, 55.0), 11.0);
    badge2.transform.scale = [Property::new(58.0), Property::new(58.0), Property::new(58.0)];
    badge2.material.casts_shadow = true;
    layers.push(badge2);

    // Blue kana tiles.
    let mut tiles = plane(&mut project, "青タイル（かさね）", tiles_a, 450.0, 150.0,
        (362.0, 392.0, 10.0), 15.0);
    tiles.material.casts_shadow = true;
    layers.push(tiles);

    // Cut-out people.
    let mut person_a = plane(&mut project, "切り抜き人物A", cut_a, 240.0, 520.0,
        (172.0, 408.0, 35.0), 19.0);
    person_a.material.casts_shadow = true;
    layers.push(person_a);
    let mut person_b = plane(&mut project, "切り抜き人物B", cut_b, 260.0, 480.0,
        (1162.0, 425.0, 95.0), -21.0);
    person_b.transform.scale = [Property::new(88.0), Property::new(88.0), Property::new(88.0)];
    person_b.material.casts_shadow = true;
    layers.push(person_b);

    // Black signboard, lower right.
    let mut sign = plane(&mut project, "黒い看板", sign_a, 560.0, 190.0,
        (922.0, 588.0, 70.0), 10.0);
    sign.material.casts_shadow = true;
    sign.material.receives_shadow = true;
    sign.material.ambient = 0.6;
    layers.push(sign);

    // Graffiti plane just in front of the brick wall.
    let mut graffiti = plane(&mut project, "落書き", graffiti_a, 700.0, 500.0,
        (928.0, 452.0, 282.0), -16.0);
    graffiti.transform.scale = [Property::new(60.0), Property::new(60.0), Property::new(60.0)];
    layers.push(graffiti);

    // Brick wall (rotated, receives shadows).
    let mut brick = plane(&mut project, "レンガ壁", brick_a, 760.0, 560.0,
        (818.0, 378.0, 340.0), -16.0);
    brick.material.receives_shadow = true;
    brick.material.ambient = 0.55;
    layers.push(brick);

    // Floor low in frame (van ground + shadow catcher).
    let mut floor = Layer::new(project.alloc_id(), "床（影を受ける）".into(),
        LayerKind::Solid { color: [0.06, 0.12, 0.55, 1.0], width: 3200, height: 1100 }, &comp);
    floor.is_3d = true;
    floor.transform.anchor = [Property::new(1600.0), Property::new(550.0), Property::new(0.0)];
    floor.transform.position = [Property::new(640.0), Property::new(880.0), Property::new(520.0)];
    floor.transform.rotation[0] = Property::new(78.0);
    floor.material.receives_shadow = true;
    floor.material.ambient = 0.8;
    layers.push(floor);

    // Blue background plane, far back.
    let mut bg = plane(&mut project, "青背景", bg_a, 3000.0, 1700.0,
        (640.0, 360.0, 720.0), 0.0);
    bg.transform.scale = [Property::new(150.0), Property::new(150.0), Property::new(150.0)];
    bg.material.receives_shadow = true;
    bg.material.ambient = 0.72;
    layers.push(bg);

    project.comp_mut(comp_id).unwrap().layers = layers;
    let path = dir.join("demo-v07.kasane");
    kasane_core::io::save_project(&project, &path)
        .map_err(|e| MediaError::Io(e.to_string()))?;
    Ok((project, path))
}
