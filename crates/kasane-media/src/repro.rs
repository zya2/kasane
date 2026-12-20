//! Reproduction project generator: recreates the user's target
//! video (42.74s fast-cut collage OP, 50 shots) using only Kasane
//! features — text/shape layers, generated cutout-style PNG assets,
//! repeater/echo/track-matte/adjustment, 2.5D camera + null rig,
//! and the full effect set. No frames or logo images from the
//! target are used as assets; only its audio track is extracted
//! (private reproduction test) for beat sync.
//!
//! Shot timings follow
//! `after-effects-clone-research/target-video-analysis-detailed.md`.

use crate::audio;
use crate::provider::save_png;
use crate::tools::FfmpegTools;
use crate::MediaError;
use kasane_core::*;
use kasane_render::Frame;
use std::path::{Path, PathBuf};

pub const FPS: f64 = 30000.0 / 1001.0;
pub const W: f64 = 1280.0;
pub const H: f64 = 720.0;
pub const DURATION_FRAMES: i64 = 1281;

fn f(sec: f64) -> f64 {
    (sec * FPS).round()
}

// ---------- generated asset painting ----------

type C = [f32; 4];
const SKIN: C = [0.98, 0.78, 0.62, 1.0];
const SKIN_D: C = [0.92, 0.66, 0.48, 1.0];
const HAIR: C = [0.08, 0.07, 0.09, 1.0];
const BLACK: C = [0.05, 0.05, 0.07, 1.0];
const WHITE: C = [1.0, 1.0, 1.0, 1.0];
const RED: C = [0.9, 0.08, 0.12, 1.0];
const YELLOW: C = [1.0, 0.85, 0.05, 1.0];
const MAGENTA: C = [0.92, 0.05, 0.55, 1.0];
const GREEN: C = [0.1, 0.8, 0.25, 1.0];
const BLUE: C = [0.05, 0.25, 0.9, 1.0];
const CYAN: C = [0.1, 0.85, 0.9, 1.0];

fn disc(fr: &mut Frame, cx: f64, cy: f64, r: f64, color: C) {
    ellipse(fr, cx, cy, r, r, color);
}
fn ellipse(fr: &mut Frame, cx: f64, cy: f64, rx: f64, ry: f64, color: C) {
    let x0 = ((cx - rx).floor() as i64).max(0);
    let x1 = ((cx + rx).ceil() as i64).min(fr.width as i64 - 1);
    let y0 = ((cy - ry).floor() as i64).max(0);
    let y1 = ((cy + ry).ceil() as i64).min(fr.height as i64 - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = (x as f64 - cx) / rx.max(1.0);
            let dy = (y as f64 - cy) / ry.max(1.0);
            if dx * dx + dy * dy <= 1.0 {
                fr.set_pixel(x as u32, y as u32, color);
            }
        }
    }
}
fn rect(fr: &mut Frame, x0: i64, y0: i64, x1: i64, y1: i64, color: C) {
    for y in y0.max(0)..y1.min(fr.height as i64) {
        for x in x0.max(0)..x1.min(fr.width as i64) {
            fr.set_pixel(x as u32, y as u32, color);
        }
    }
}
fn tri(fr: &mut Frame, a: (f64, f64), b: (f64, f64), c: (f64, f64), color: C) {
    let min_x = a.0.min(b.0).min(c.0).floor().max(0.0) as i64;
    let max_x = a.0.max(b.0).max(c.0).ceil().min(fr.width as f64 - 1.0) as i64;
    let min_y = a.1.min(b.1).min(c.1).floor().max(0.0) as i64;
    let max_y = a.1.max(b.1).max(c.1).ceil().min(fr.height as f64 - 1.0) as i64;
    let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    if area.abs() < 1e-9 {
        return;
    }
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let (px, py) = (x as f64, y as f64);
            let w0 = ((b.0 - px) * (c.1 - py) - (b.1 - py) * (c.0 - px)) / area;
            let w1 = ((c.0 - px) * (a.1 - py) - (c.1 - py) * (a.0 - px)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                fr.set_pixel(x as u32, y as u32, color);
            }
        }
    }
}
fn line(fr: &mut Frame, a: (f64, f64), b: (f64, f64), width: f64, color: C) {
    let steps = ((b.0 - a.0).hypot(b.1 - a.1) * 2.0).ceil() as i64;
    for i in 0..=steps.max(1) {
        let u = i as f64 / steps.max(1) as f64;
        disc(fr, a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u, width / 2.0, color);
    }
}
fn ring(fr: &mut Frame, cx: f64, cy: f64, r: f64, width: f64, color: C) {
    let x0 = ((cx - r - width).floor() as i64).max(0);
    let x1 = ((cx + r + width).ceil() as i64).min(fr.width as i64 - 1);
    let y0 = ((cy - r - width).floor() as i64).max(0);
    let y1 = ((cy + r + width).ceil() as i64).min(fr.height as i64 - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = ((x as f64 - cx).powi(2) + (y as f64 - cy).powi(2)).sqrt();
            if (d - r).abs() <= width / 2.0 {
                fr.set_pixel(x as u32, y as u32, color);
            }
        }
    }
}
fn star(fr: &mut Frame, cx: f64, cy: f64, r: f64, points: usize, inner: f64, color: C) {
    let mut poly = Vec::new();
    for i in 0..points * 2 {
        let a = -std::f64::consts::FRAC_PI_2 + i as f64 * std::f64::consts::TAU / (points * 2) as f64;
        let rr = if i % 2 == 1 { r * inner } else { r };
        poly.push((cx + rr * a.cos(), cy + rr * a.sin()));
    }
    for i in 1..poly.len() - 1 {
        tri(fr, poly[0], poly[i], poly[i + 1], color);
    }
}
fn heart(fr: &mut Frame, cx: f64, cy: f64, s: f64, color: C) {
    disc(fr, cx - s * 0.42, cy - s * 0.28, s * 0.45, color);
    disc(fr, cx + s * 0.42, cy - s * 0.28, s * 0.45, color);
    tri(fr, (cx - s * 0.85, cy - s * 0.05), (cx + s * 0.85, cy - s * 0.05), (cx, cy + s * 0.95), color);
}
/// Face with hair cap, side-glancing eyes and a grin.
fn face(fr: &mut Frame, cx: f64, cy: f64, r: f64, skin: C, hair: C, grin: bool) {
    ellipse(fr, cx, cy, r * 0.92, r, skin);
    ellipse(fr, cx - r * 0.95, cy, r * 0.18, r * 0.3, skin);
    ellipse(fr, cx + r * 0.95, cy, r * 0.18, r * 0.3, skin);
    // Hair: top cap with a fringe line.
    ellipse(fr, cx, cy - r * 0.55, r * 0.98, r * 0.62, hair);
    ellipse(fr, cx, cy - r * 0.28, r * 0.9, r * 0.55, skin);
    ellipse(fr, cx, cy - r * 0.78, r * 0.92, r * 0.34, hair);
    // Brows + eyes glancing sideways.
    line(fr, (cx - r * 0.55, cy - r * 0.18), (cx - r * 0.18, cy - r * 0.26), r * 0.09, BLACK);
    line(fr, (cx + r * 0.18, cy - r * 0.26), (cx + r * 0.55, cy - r * 0.18), r * 0.09, BLACK);
    ellipse(fr, cx - r * 0.36, cy - r * 0.02, r * 0.17, r * 0.11, WHITE);
    ellipse(fr, cx + r * 0.36, cy - r * 0.02, r * 0.17, r * 0.11, WHITE);
    disc(fr, cx - r * 0.27, cy - r * 0.02, r * 0.07, BLACK);
    disc(fr, cx + r * 0.45, cy - r * 0.02, r * 0.07, BLACK);
    // Nose + cheeks.
    line(fr, (cx, cy + r * 0.08), (cx - r * 0.08, cy + r * 0.3), r * 0.05, SKIN_D);
    ellipse(fr, cx - r * 0.58, cy + r * 0.32, r * 0.2, r * 0.12, [0.98, 0.55, 0.45, 0.55]);
    ellipse(fr, cx + r * 0.58, cy + r * 0.32, r * 0.2, r * 0.12, [0.98, 0.55, 0.45, 0.55]);
    if grin {
        ellipse(fr, cx, cy + r * 0.52, r * 0.42, r * 0.24, [0.45, 0.1, 0.12, 1.0]);
        rect(fr, (cx - r * 0.4) as i64, (cy + r * 0.36) as i64, (cx + r * 0.4) as i64, (cy + r * 0.52) as i64, WHITE);
        for i in -2..=2 {
            line(fr, (cx + i as f64 * r * 0.16, cy + r * 0.36), (cx + i as f64 * r * 0.16, cy + r * 0.52), 2.0, [0.7, 0.7, 0.7, 1.0]);
        }
    } else {
        ellipse(fr, cx, cy + r * 0.55, r * 0.2, r * 0.09, [0.65, 0.25, 0.25, 1.0]);
    }
}
/// Full-body man in a shirt (cutout style).
fn man(fr: &mut Frame, cx: f64, top: f64, h: f64, shirt: C, pants: C) {
    let r = h * 0.16;
    face(fr, cx, top + r, r, SKIN, HAIR, true);
    // Torso.
    let ty = top + h * 0.34;
    tri(fr, (cx - h * 0.24, ty), (cx + h * 0.24, ty), (cx + h * 0.19, top + h * 0.68), shirt);
    tri(fr, (cx - h * 0.24, ty), (cx - h * 0.19, top + h * 0.68), (cx + h * 0.19, top + h * 0.68), shirt);
    // Arms.
    line(fr, (cx - h * 0.22, ty + h * 0.04), (cx - h * 0.34, top + h * 0.62), h * 0.09, shirt);
    line(fr, (cx + h * 0.22, ty + h * 0.04), (cx + h * 0.34, top + h * 0.62), h * 0.09, shirt);
    disc(fr, cx - h * 0.34, top + h * 0.64, h * 0.045, SKIN);
    disc(fr, cx + h * 0.34, top + h * 0.64, h * 0.045, SKIN);
    // Legs + shoes.
    rect(fr, (cx - h * 0.17) as i64, (top + h * 0.68) as i64, (cx - h * 0.03) as i64, (top + h * 0.96) as i64, pants);
    rect(fr, (cx + h * 0.03) as i64, (top + h * 0.68) as i64, (cx + h * 0.17) as i64, (top + h * 0.96) as i64, pants);
    ellipse(fr, cx - h * 0.1, top + h * 0.975, h * 0.09, h * 0.03, BLACK);
    ellipse(fr, cx + h * 0.1, top + h * 0.975, h * 0.09, h * 0.03, BLACK);
}
fn paste(dst: &mut Frame, src: &Frame, x0: i64, y0: i64) {
    for y in 0..src.height as i64 {
        for x in 0..src.width as i64 {
            let (tx, ty) = (x0 + x, y0 + y);
            if tx < 0 || ty < 0 || tx >= dst.width as i64 || ty >= dst.height as i64 {
                continue;
            }
            let s = src.pixel(x as u32, y as u32);
            if s[3] <= 0.001 {
                continue;
            }
            let d = dst.pixel(tx as u32, ty as u32);
            let a = s[3] + d[3] * (1.0 - s[3]);
            let mut px = [0.0; 4];
            for i in 0..3 {
                px[i] = (s[i] * s[3] + d[i] * d[3] * (1.0 - s[3])) / a.max(1e-6);
            }
            px[3] = a;
            dst.set_pixel(tx as u32, ty as u32, px);
        }
    }
}
fn text_png(text: &str, size: f64, color: [f64; 4]) -> Frame {
    let data = TextData { text: text.into(), size, color, ..Default::default() };
    crate::text::rasterize_text(&data).unwrap_or_else(|| Frame::new(8, 8))
}

struct Assets {
    face: Id,
    man: Id,
    man_red: Id,
    silhouette: Id,
    runner: Id,
    twins: Id,
    globe: Id,
    bullet: Id,
    bottle: Id,
    card: Id,
    building: Id,
    corridor: Id,
    explosion: Id,
    heart: Id,
    coin: Id,
    pixel: Id,
    flower: Id,
    monitor: Id,
    medal: Id,
    keyholder: Id,
    game: Id,
    tile_face: Id,
    graffiti: Id,
    hands: Id,
    audio: Id,
}

fn build_assets(project: &mut Project, dir: &Path) -> Result<Assets, MediaError> {
    let mut mk = |project: &mut Project, name: &str, frame: &Frame| -> Result<Id, MediaError> {
        let path = dir.join(name);
        save_png(frame, &path)?;
        let id = project.alloc_id();
        project.assets.push(Asset {
            id,
            name: name.into(),
            path: path.to_string_lossy().to_string(),
            kind: AssetKind::Image,
            width: frame.width,
            height: frame.height,
            duration_sec: 0.0,
            fps: 0.0,
            has_audio: false,
        });
        Ok(id)
    };

    let mut fr = Frame::new(520, 520);
    face(&mut fr, 260.0, 270.0, 225.0, SKIN, HAIR, true);
    let face_id = mk(project, "face.png", &fr)?;

    let mut fr = Frame::new(440, 680);
    man(&mut fr, 220.0, 10.0, 650.0, WHITE, [0.15, 0.15, 0.2, 1.0]);
    let man_id = mk(project, "man.png", &fr)?;

    let mut fr = Frame::new(440, 680);
    man(&mut fr, 220.0, 10.0, 650.0, RED, BLACK);
    let man_red = mk(project, "man-red.png", &fr)?;

    let mut fr = Frame::new(440, 680);
    man(&mut fr, 220.0, 10.0, 650.0, BLACK, BLACK);
    // Recolour everything opaque to black silhouette.
    for c in fr.px.chunks_exact_mut(4) {
        if c[3] > 0.0 {
            c[0] = 0.04;
            c[1] = 0.04;
            c[2] = 0.06;
        }
    }
    let silhouette = mk(project, "silhouette.png", &fr)?;

    // Runner: leaning body, pumping arms/legs.
    let mut fr = Frame::new(640, 560);
    face(&mut fr, 430.0, 110.0, 85.0, SKIN, HAIR, true);
    line(&mut fr, (400.0, 190.0), (300.0, 340.0), 95.0, WHITE);
    line(&mut fr, (380.0, 230.0), (520.0, 320.0), 42.0, SKIN);
    line(&mut fr, (380.0, 230.0), (260.0, 180.0), 42.0, SKIN);
    line(&mut fr, (300.0, 340.0), (470.0, 430.0), 52.0, [0.15, 0.15, 0.2, 1.0]);
    line(&mut fr, (300.0, 340.0), (150.0, 470.0), 52.0, [0.15, 0.15, 0.2, 1.0]);
    ellipse(&mut fr, 500.0, 445.0, 42.0, 16.0, RED);
    ellipse(&mut fr, 120.0, 485.0, 42.0, 16.0, RED);
    let runner = mk(project, "runner.png", &fr)?;

    let mut fr = Frame::new(560, 620);
    man(&mut fr, 150.0, 30.0, 560.0, [0.55, 0.9, 0.9, 1.0], BLACK);
    man(&mut fr, 410.0, 30.0, 560.0, [0.55, 0.9, 0.9, 1.0], BLACK);
    let twins = mk(project, "twins.png", &fr)?;

    let mut fr = Frame::new(520, 520);
    disc(&mut fr, 260.0, 260.0, 245.0, [0.1, 0.4, 0.9, 1.0]);
    for (x, y, r) in [(180.0, 170.0, 85.0), (340.0, 300.0, 100.0), (370.0, 140.0, 55.0), (150.0, 360.0, 50.0), (260.0, 240.0, 45.0)] {
        disc(&mut fr, x, y, r, [0.15, 0.75, 0.3, 1.0]);
    }
    ring(&mut fr, 260.0, 260.0, 245.0, 6.0, [0.05, 0.15, 0.5, 1.0]);
    ellipse(&mut fr, 185.0, 150.0, 90.0, 45.0, [1.0, 1.0, 1.0, 0.35]);
    let globe = mk(project, "globe.png", &fr)?;

    // Bullet pointing right.
    let mut fr = Frame::new(560, 110);
    rect(&mut fr, 10, 30, 300, 80, [0.75, 0.55, 0.15, 1.0]);
    rect(&mut fr, 10, 30, 300, 45, [0.95, 0.8, 0.35, 1.0]);
    tri(&mut fr, (300.0, 22.0), (300.0, 88.0), (545.0, 55.0), [0.85, 0.65, 0.2, 1.0]);
    tri(&mut fr, (300.0, 22.0), (545.0, 55.0), (300.0, 55.0), [1.0, 0.85, 0.4, 1.0]);
    rect(&mut fr, 10, 22, 45, 88, [0.55, 0.38, 0.1, 1.0]);
    let bullet = mk(project, "bullet.png", &fr)?;

    let mut fr = Frame::new(200, 560);
    rect(&mut fr, 70, 60, 130, 150, [0.95, 0.6, 0.1, 1.0]);
    rect(&mut fr, 45, 150, 155, 540, [0.98, 0.7, 0.15, 1.0]);
    rect(&mut fr, 45, 260, 155, 420, WHITE);
    rect(&mut fr, 65, 20, 135, 65, RED);
    let t = text_png("茶", 90.0, [0.05, 0.4, 0.1, 1.0]);
    paste(&mut fr, &t, 55, 285);
    let bottle = mk(project, "bottle.png", &fr)?;

    // Name card.
    let mut fr = Frame::new(680, 420);
    rect(&mut fr, 0, 0, 680, 420, [0.97, 0.95, 0.88, 1.0]);
    rect(&mut fr, 0, 0, 680, 70, BLACK);
    let t = text_png("津田探偵事務所", 44.0, [1.0, 1.0, 1.0, 1.0]);
    paste(&mut fr, &t, 24, 8);
    let t = text_png("名探偵 津田", 96.0, [0.08, 0.08, 0.1, 1.0]);
    paste(&mut fr, &t, 30, 110);
    let t = text_png("DETECTIVE TSUDA", 40.0, [0.85, 0.1, 0.15, 1.0]);
    paste(&mut fr, &t, 34, 250);
    for i in 0..3 {
        rect(&mut fr, 34, 320 + i * 28, 430, 332 + i * 28, [0.55, 0.55, 0.55, 1.0]);
    }
    face(&mut fr, 575.0, 300.0, 80.0, SKIN, HAIR, true);
    let card = mk(project, "card.png", &fr)?;

    // Night buildings.
    let mut fr = Frame::new(1280, 720);
    rect(&mut fr, 0, 0, 1280, 720, [0.03, 0.05, 0.16, 1.0]);
    let mut seed = 7u64;
    let mut rnd = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) as f64 / (1u64 << 31) as f64
    };
    for i in 0..26 {
        let bw = 90.0 + rnd() * 150.0;
        let bh = 260.0 + rnd() * 420.0;
        let x = i as f64 * 52.0 - 30.0;
        let shade = 0.05 + rnd() * 0.1;
        rect(&mut fr, x as i64, (720.0 - bh) as i64, (x + bw) as i64, 720, [shade as f32, (shade * 1.2) as f32, (shade * 2.2) as f32, 1.0]);
        for wy in 0..(bh / 34.0) as i64 {
            for wx in 0..(bw / 30.0) as i64 {
                if rnd() > 0.45 {
                    let warm = rnd() > 0.4;
                    rect(&mut fr, (x + 10.0 + wx as f64 * 30.0) as i64, (720.0 - bh + 16.0 + wy as f64 * 34.0) as i64,
                        (x + 26.0 + wx as f64 * 30.0) as i64, (720.0 - bh + 32.0 + wy as f64 * 34.0) as i64,
                        if warm { [1.0, 0.8, 0.35, 1.0] } else { [0.6, 0.85, 1.0, 1.0] });
                }
            }
        }
    }
    let building = mk(project, "building.png", &fr)?;

    // Corridor in one-point perspective.
    let mut fr = Frame::new(1280, 720);
    rect(&mut fr, 0, 0, 1280, 720, [0.45, 0.42, 0.38, 1.0]);
    tri(&mut fr, (0.0, 0.0), (1280.0, 0.0), (840.0, 210.0), [0.62, 0.6, 0.55, 1.0]);
    tri(&mut fr, (0.0, 0.0), (440.0, 210.0), (840.0, 210.0), [0.62, 0.6, 0.55, 1.0]);
    tri(&mut fr, (0.0, 720.0), (1280.0, 720.0), (840.0, 520.0), [0.3, 0.28, 0.26, 1.0]);
    tri(&mut fr, (0.0, 720.0), (440.0, 520.0), (840.0, 520.0), [0.3, 0.28, 0.26, 1.0]);
    rect(&mut fr, 440, 210, 840, 520, [0.75, 0.72, 0.66, 1.0]);
    rect(&mut fr, 580, 300, 700, 520, [0.25, 0.2, 0.18, 1.0]);
    for i in 0..5 {
        let u = i as f64 / 5.0;
        let x = 60.0 + u * 360.0;
        let top = 60.0 + u * 140.0;
        let bot = 660.0 - u * 130.0;
        rect(&mut fr, x as i64, top as i64, (x + 70.0 - u * 40.0) as i64, bot as i64, [0.35, 0.3, 0.28, 1.0]);
        let x2 = 1220.0 - u * 360.0;
        rect(&mut fr, (x2 - 70.0 + u * 40.0) as i64, top as i64, x2 as i64, bot as i64, [0.35, 0.3, 0.28, 1.0]);
    }
    let corridor = mk(project, "corridor.png", &fr)?;

    let mut fr = Frame::new(720, 720);
    star(&mut fr, 360.0, 360.0, 350.0, 14, 0.45, [0.95, 0.45, 0.05, 1.0]);
    star(&mut fr, 360.0, 360.0, 260.0, 12, 0.5, YELLOW);
    star(&mut fr, 360.0, 360.0, 160.0, 10, 0.55, WHITE);
    let explosion = mk(project, "explosion.png", &fr)?;

    let mut fr = Frame::new(240, 240);
    heart(&mut fr, 120.0, 120.0, 105.0, [0.95, 0.15, 0.4, 1.0]);
    ellipse(&mut fr, 80.0, 75.0, 30.0, 18.0, [1.0, 1.0, 1.0, 0.5]);
    let heart_id = mk(project, "heart.png", &fr)?;

    // Coin with embossed face.
    let mut fr = Frame::new(520, 520);
    disc(&mut fr, 260.0, 260.0, 250.0, [0.8, 0.62, 0.18, 1.0]);
    disc(&mut fr, 260.0, 260.0, 228.0, [0.95, 0.78, 0.3, 1.0]);
    face(&mut fr, 260.0, 275.0, 185.0, [0.88, 0.7, 0.32, 1.0], [0.7, 0.52, 0.15, 1.0], true);
    ring(&mut fr, 260.0, 260.0, 238.0, 10.0, [0.65, 0.48, 0.12, 1.0]);
    let coin = mk(project, "coin.png", &fr)?;

    // Pixel-art face.
    let mut fr = Frame::new(256, 256);
    let px = 16i64;
    for gy in 0..16i64 {
        for gx in 0..16i64 {
            let dx = gx as f64 - 7.5;
            let dy = gy as f64 - 8.0;
            let mut col: Option<C> = None;
            if dx * dx + dy * dy < 52.0 {
                col = Some(SKIN);
            }
            if gy <= 3 && dx * dx + (gy as f64 - 5.0).powi(2) < 58.0 {
                col = Some(HAIR);
            }
            if (gx == 5 || gx == 10) && gy == 8 {
                col = Some(BLACK);
            }
            if gy == 12 && (5..=10).contains(&gx) {
                col = Some(WHITE);
            }
            if let Some(c) = col {
                rect(&mut fr, gx * px, gy * px, gx * px + px, gy * px + px, c);
            }
        }
    }
    let pixel = mk(project, "pixel-face.png", &fr)?;

    // Flower pattern tile.
    let mut fr = Frame::new(240, 240);
    rect(&mut fr, 0, 0, 240, 240, [0.98, 0.75, 0.85, 1.0]);
    for i in 0..6 {
        let a = i as f64 * std::f64::consts::TAU / 6.0;
        ellipse(&mut fr, 120.0 + 62.0 * a.cos(), 120.0 + 62.0 * a.sin(), 46.0, 30.0, MAGENTA);
    }
    disc(&mut fr, 120.0, 120.0, 34.0, YELLOW);
    disc(&mut fr, 120.0, 120.0, 16.0, [0.9, 0.4, 0.05, 1.0]);
    let flower = mk(project, "flower.png", &fr)?;

    let mut fr = Frame::new(420, 320);
    rect(&mut fr, 0, 0, 420, 320, [0.12, 0.12, 0.14, 1.0]);
    rect(&mut fr, 18, 18, 402, 262, [0.1, 0.35, 0.75, 1.0]);
    face(&mut fr, 210.0, 140.0, 105.0, SKIN, HAIR, true);
    rect(&mut fr, 180, 262, 240, 300, [0.12, 0.12, 0.14, 1.0]);
    rect(&mut fr, 110, 298, 310, 314, [0.12, 0.12, 0.14, 1.0]);
    let monitor = mk(project, "monitor.png", &fr)?;

    let mut fr = Frame::new(420, 560);
    tri(&mut fr, (150.0, 0.0), (210.0, 0.0), (235.0, 220.0), RED);
    tri(&mut fr, (210.0, 0.0), (270.0, 0.0), (185.0, 220.0), BLUE);
    disc(&mut fr, 210.0, 360.0, 165.0, [0.85, 0.65, 0.15, 1.0]);
    disc(&mut fr, 210.0, 360.0, 145.0, [1.0, 0.82, 0.3, 1.0]);
    star(&mut fr, 210.0, 360.0, 95.0, 5, 0.45, [0.85, 0.6, 0.1, 1.0]);
    let medal = mk(project, "medal.png", &fr)?;

    let mut fr = Frame::new(360, 520);
    ring(&mut fr, 180.0, 70.0, 52.0, 14.0, [0.75, 0.75, 0.8, 1.0]);
    rect(&mut fr, 40, 120, 320, 500, [0.95, 0.5, 0.75, 1.0]);
    rect(&mut fr, 58, 138, 302, 482, WHITE);
    face(&mut fr, 180.0, 300.0, 125.0, SKIN, HAIR, true);
    let keyholder = mk(project, "keyholder.png", &fr)?;

    // Pixel RPG screen.
    let mut fr = Frame::new(640, 480);
    rect(&mut fr, 0, 0, 640, 480, [0.35, 0.75, 0.95, 1.0]);
    rect(&mut fr, 0, 330, 640, 480, [0.25, 0.7, 0.3, 1.0]);
    for i in 0..8 {
        let x = i * 85 + 10;
        tri(&mut fr, (x as f64, 340.0), (x as f64 + 70.0, 340.0), (x as f64 + 35.0, 190.0), [0.1, 0.5, 0.2, 1.0]);
        rect(&mut fr, x + 28, 330, x + 44, 380, [0.45, 0.3, 0.15, 1.0]);
    }
    rect(&mut fr, 270, 250, 370, 330, [0.9, 0.85, 0.7, 1.0]);
    tri(&mut fr, (255.0, 255.0), (385.0, 255.0), (320.0, 195.0), RED);
    man(&mut fr, 320.0, 330.0, 130.0, BLUE, BLACK);
    rect(&mut fr, 20, 400, 620, 465, [0.05, 0.05, 0.25, 0.92]);
    let t = text_png("つだ が あらわれた！", 40.0, [1.0, 1.0, 1.0, 1.0]);
    paste(&mut fr, &t, 45, 410);
    let game = mk(project, "game.png", &fr)?;

    let mut fr = Frame::new(200, 200);
    rect(&mut fr, 0, 0, 200, 200, CYAN);
    face(&mut fr, 100.0, 105.0, 82.0, SKIN, HAIR, true);
    let tile_face = mk(project, "tile-face.png", &fr)?;

    // Graffiti scribbles on transparency.
    let mut fr = Frame::new(900, 500);
    let cols = [MAGENTA, GREEN, BLUE, RED, [0.95, 0.5, 0.05, 1.0]];
    let mut seed = 31u64;
    let mut rnd = move || {
        seed = seed.wrapping_mul(2862933555777941757).wrapping_add(3037000493);
        (seed >> 33) as f64 / (1u64 << 31) as f64
    };
    for i in 0..26 {
        let x = rnd() * 820.0 + 40.0;
        let y = rnd() * 420.0 + 40.0;
        let c = cols[i % cols.len()];
        match i % 4 {
            0 => star(&mut fr, x, y, 26.0 + rnd() * 40.0, 5, 0.45, c),
            1 => ring(&mut fr, x, y, 20.0 + rnd() * 36.0, 9.0, c),
            2 => line(&mut fr, (x - 60.0, y), (x + 60.0, y - 40.0 + rnd() * 80.0), 10.0, c),
            _ => heart(&mut fr, x, y, 30.0 + rnd() * 26.0, c),
        }
    }
    let graffiti = mk(project, "graffiti.png", &fr)?;

    // Two hands (simple palms + fingers).
    let mut fr = Frame::new(700, 460);
    for (cx, flip) in [(180.0, 1.0), (520.0, -1.0)] {
        ellipse(&mut fr, cx, 320.0, 105.0, 125.0, SKIN);
        for i in 0..4 {
            let fx = cx + flip * (i as f64 - 1.5) * 52.0;
            line(&mut fr, (fx, 250.0), (fx + flip * (i as f64 - 1.5) * 14.0, 90.0 + (i % 2) as f64 * 26.0), 40.0, SKIN);
        }
        line(&mut fr, (cx + flip * 95.0, 330.0), (cx + flip * 175.0, 250.0), 42.0, SKIN);
    }
    let hands = mk(project, "hands.png", &fr)?;

    Ok(Assets {
        face: face_id,
        man: man_id,
        man_red,
        silhouette,
        runner,
        twins,
        globe,
        bullet,
        bottle,
        card,
        building,
        corridor,
        explosion,
        heart: heart_id,
        coin,
        pixel,
        flower,
        monitor,
        medal,
        keyholder,
        game,
        tile_face,
        graffiti,
        hands,
        audio: 0,
    })
}

// ---------- builder ----------

struct B {
    project: Project,
    comp_id: Id,
    comp: Composition,
    layers: Vec<Layer>, // bottom-first while building
    assets: Assets,
}

impl B {
    fn add(&mut self, mut layer: Layer, start: f64, end: f64) -> Id {
        layer.in_frame = f(start);
        layer.out_frame = f(end);
        let id = layer.id;
        self.layers.push(layer);
        id
    }
    fn layer_mut(&mut self, id: Id) -> &mut Layer {
        self.layers.iter_mut().find(|l| l.id == id).unwrap()
    }
    fn base(&mut self, name: &str, kind: LayerKind, anchor: (f64, f64), pos: (f64, f64, f64)) -> Layer {
        let mut l = Layer::new(self.project.alloc_id(), name.into(), kind, &self.comp);
        l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
        l.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(pos.2)];
        l
    }
    fn solid(&mut self, name: &str, color: [f64; 4], w: u32, h: u32, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let l = self.base(name, LayerKind::Solid { color, width: w, height: h }, (w as f64 / 2.0, h as f64 / 2.0), pos);
        self.add(l, start, end)
    }
    fn bg(&mut self, name: &str, color: [f64; 4], start: f64, end: f64) -> Id {
        self.solid(name, color, 1280, 720, (W / 2.0, H / 2.0, 0.0), start, end)
    }
    fn image(&mut self, name: &str, asset: Id, size: (f64, f64), pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let l = self.base(name, LayerKind::Image { asset }, (size.0 / 2.0, size.1 / 2.0), pos);
        self.add(l, start, end)
    }
    fn text(&mut self, name: &str, data: TextData, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let (tw, th) = crate::text::measure_text(&data);
        // Animator pads the raster by |offset|+24 on each side.
        let (pad_x, pad_y) = if data.animator.enabled {
            (data.animator.offset_x.abs() + 24.0, data.animator.offset_y.abs() + 24.0)
        } else {
            (0.0, 0.0)
        };
        let l = self.base(name, LayerKind::Text(data), (tw / 2.0 + pad_x, th / 2.0 + pad_y), pos);
        self.add(l, start, end)
    }
    fn shape(&mut self, name: &str, data: ShapeData, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let pad = data.stroke_width + 2.0;
        let anchor = (data.width / 2.0 + pad, data.height / 2.0 + pad);
        let l = self.base(name, LayerKind::Shape(data), anchor, pos);
        self.add(l, start, end)
    }
    fn null(&mut self, name: &str, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let l = self.base(name, LayerKind::Null, (0.0, 0.0), pos);
        self.add(l, start, end)
    }
    fn fx(&mut self, id: Id, kind: EffectKind, params: &[f64]) {
        let mut e = Effect::new(self.project.alloc_id(), kind);
        for (i, v) in params.iter().enumerate() {
            if i < e.params.len() {
                e.params[i].prop.value = *v;
            }
        }
        self.layer_mut(id).effects.push(e);
    }
    fn fx_anim(&mut self, id: Id, kind: EffectKind, param: usize, keys: &[(f64, f64)]) {
        // keys in seconds.
        let mut e = Effect::new(self.project.alloc_id(), kind);
        e.params[param].prop = Property::animated(&keys.iter().map(|(s, v)| (f(*s), *v)).collect::<Vec<_>>());
        self.layer_mut(id).effects.push(e);
    }
}

fn td(text: &str, size: f64, color: [f64; 4]) -> TextData {
    TextData {
        text: text.into(),
        size,
        color,
        stroke_color: [0.05, 0.03, 0.08, 1.0],
        stroke_width: (size * 0.055).max(2.0),
        shadow_color: [0.0, 0.0, 0.0, 0.55],
        shadow_offset: [size * 0.045, size * 0.045],
        shadow_blur: 2.0,
        align: 1,
        ..Default::default()
    }
}
fn shape(kind: ShapeKind, w: f64, h: f64, fill: [f64; 4]) -> ShapeData {
    ShapeData { shape: kind, width: w, height: h, fill, ..Default::default() }
}
fn keys(pairs: &[(f64, f64)]) -> Property {
    // pairs in seconds.
    Property::animated(&pairs.iter().map(|(s, v)| (f(*s), *v)).collect::<Vec<_>>())
}
fn ease(p: &mut Property, idxs: &[usize]) {
    for &i in idxs {
        p.easy_ease(i);
    }
}
/// Scale punch: from `a` to `b` quickly then settle.
fn punch(l: &mut Layer, start: f64, a: f64, b: f64) {
    let p = keys(&[(start, a), (start + 0.14, b * 1.06), (start + 0.26, b)]);
    l.transform.scale[0] = p.clone();
    l.transform.scale[1] = p;
    ease(&mut l.transform.scale[0], &[1, 2]);
    ease(&mut l.transform.scale[1], &[1, 2]);
}
fn set_scale(l: &mut Layer, s: f64) {
    l.transform.scale[0] = Property::new(s);
    l.transform.scale[1] = Property::new(s);
}
fn set_pos_anim(l: &mut Layer, axis: usize, pairs: &[(f64, f64)]) {
    l.transform.position[axis] = keys(pairs);
}
fn wiggle_keys(start: f64, end: f64, base: f64, amp: f64, period: f64) -> Property {
    let mut pairs = Vec::new();
    let mut t = start;
    let mut i = 0;
    while t <= end {
        pairs.push((t, base + if i % 2 == 0 { amp } else { -amp }));
        t += period;
        i += 1;
    }
    pairs.push((end, base));
    keys(&pairs)
}
const C_WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const C_BLACK: [f64; 4] = [0.04, 0.04, 0.06, 1.0];
const C_YELLOW: [f64; 4] = [1.0, 0.85, 0.05, 1.0];
const C_MAGENTA: [f64; 4] = [0.92, 0.05, 0.55, 1.0];
const C_GREEN: [f64; 4] = [0.1, 0.85, 0.3, 1.0];
const C_BLUE: [f64; 4] = [0.05, 0.2, 0.95, 1.0];
const C_RED: [f64; 4] = [0.92, 0.08, 0.12, 1.0];
const C_CYAN: [f64; 4] = [0.15, 0.85, 0.9, 1.0];

fn build_logo_comp(project: &mut Project, assets: &Assets) -> Id {
    let comp_id = project.alloc_id();
    let mut comp = Composition::new(comp_id, "ロゴ".into());
    comp.width = 960;
    comp.height = 640;
    comp.fps = FPS;
    comp.duration_frames = DURATION_FRAMES;
    comp.background = [0.0, 0.0, 0.0, 0.0];
    let mut layers: Vec<Layer> = Vec::new();
    let mut mk = |project: &mut Project, name: &str, kind: LayerKind, anchor: (f64, f64), pos: (f64, f64)| -> Layer {
        let mut l = Layer::new(project.alloc_id(), name.into(), kind, &comp);
        l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
        l.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(0.0)];
        l.out_frame = DURATION_FRAMES as f64;
        l
    };
    // Diamond frame.
    let mut diamond = shape(ShapeKind::Polygon, 620.0, 620.0, [0.1, 0.75, 0.75, 1.0]);
    diamond.points = 4;
    diamond.stroke = [0.05, 0.05, 0.1, 1.0];
    diamond.stroke_width = 10.0;
    layers.push(mk(project, "ロゴ菱形", LayerKind::Shape(diamond), (322.0, 322.0), (480.0, 300.0)));
    let mut inner = shape(ShapeKind::Polygon, 540.0, 540.0, [0.95, 0.9, 0.75, 1.0]);
    inner.points = 4;
    layers.push(mk(project, "ロゴ内側", LayerKind::Shape(inner), (272.0, 272.0), (480.0, 300.0)));
    // Side figures.
    for (x, name) in [(150.0, "ロゴ左人物"), (810.0, "ロゴ右人物")] {
        let mut l = mk(project, name, LayerKind::Image { asset: assets.man }, (220.0, 340.0), (x, 330.0));
        set_scale(&mut l, 46.0);
        layers.push(l);
    }
    let t1 = td("水曜日", 150.0, [0.05, 0.45, 0.5, 1.0]);
    let (tw, th) = crate::text::measure_text(&t1);
    layers.push(mk(project, "水曜日", LayerKind::Text(t1), (tw / 2.0, th / 2.0), (480.0, 215.0)));
    let t2 = td("ダウンタウン", 118.0, C_MAGENTA);
    let (tw, th) = crate::text::measure_text(&t2);
    layers.push(mk(project, "ダウンタウン", LayerKind::Text(t2), (tw / 2.0, th / 2.0), (480.0, 345.0)));
    let t3 = td("wdt", 130.0, C_YELLOW);
    let (tw, th) = crate::text::measure_text(&t3);
    layers.push(mk(project, "wdt", LayerKind::Text(t3), (tw / 2.0, th / 2.0), (480.0, 475.0)));
    let t4 = td("WEDNESDAY DOWNTOWN", 34.0, C_BLACK);
    let (tw, th) = crate::text::measure_text(&t4);
    layers.push(mk(project, "DOWNTOWN", LayerKind::Text(t4), (tw / 2.0, th / 2.0), (480.0, 555.0)));
    let mut star = shape(ShapeKind::Star, 90.0, 90.0, C_YELLOW);
    star.stroke = C_BLACK;
    star.stroke_width = 5.0;
    layers.push(mk(project, "ロゴ星", LayerKind::Shape(star), (52.0, 52.0), (480.0, 105.0)));
    layers.reverse();
    comp.layers = layers;
    project.compositions.push(comp);
    comp_id
}

fn build_collage_comp(project: &mut Project, assets: &Assets) -> Id {
    let comp_id = project.alloc_id();
    let mut comp = Composition::new(comp_id, "コラージュ".into());
    comp.width = 1280;
    comp.height = 720;
    comp.fps = FPS;
    comp.duration_frames = DURATION_FRAMES;
    comp.background = [0.98, 0.8, 0.1, 1.0];
    let mut layers: Vec<Layer> = Vec::new();
    let mut mk = |project: &mut Project, name: &str, kind: LayerKind, anchor: (f64, f64), pos: (f64, f64, f64)| -> Layer {
        let mut l = Layer::new(project.alloc_id(), name.into(), kind, &comp);
        l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
        l.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(pos.2)];
        l.out_frame = DURATION_FRAMES as f64;
        l.is_3d = true;
        l
    };
    let mut g = mk(project, "落書き", LayerKind::Image { asset: assets.graffiti }, (450.0, 250.0), (640.0, 360.0, 500.0));
    set_scale(&mut g, 150.0);
    g.blend = BlendMode::Multiply;
    layers.push(g);
    let mut card = mk(project, "名刺", LayerKind::Image { asset: assets.card }, (340.0, 210.0), (330.0, 470.0, 150.0));
    card.transform.rotation[2] = Property::new(-8.0);
    set_scale(&mut card, 78.0);
    layers.push(card);
    let mut face_l = mk(project, "顔", LayerKind::Image { asset: assets.face }, (260.0, 260.0), (1010.0, 400.0, 60.0));
    set_scale(&mut face_l, 82.0);
    layers.push(face_l);
    let t = td("TSUDA", 190.0, C_BLACK);
    let (tw, th) = crate::text::measure_text(&t);
    layers.push(mk(project, "TSUDA", LayerKind::Text(t), (tw / 2.0, th / 2.0), (590.0, 170.0, 0.0)));
    let t = td("MYSTERY", 150.0, C_RED);
    let (tw, th) = crate::text::measure_text(&t);
    layers.push(mk(project, "MYSTERY", LayerKind::Text(t), (tw / 2.0, th / 2.0), (640.0, 330.0, -80.0)));
    let t = td("津田探偵事務所", 72.0, C_WHITE);
    let (tw, th) = crate::text::measure_text(&t);
    layers.push(mk(project, "事務所", LayerKind::Text(t), (tw / 2.0, th / 2.0), (640.0, 620.0, -120.0)));
    let mut star = shape(ShapeKind::Star, 200.0, 200.0, C_MAGENTA);
    star.stroke = C_BLACK;
    star.stroke_width = 8.0;
    layers.push(mk(project, "星", LayerKind::Shape(star), (110.0, 110.0), (150.0, 150.0, -60.0)));
    layers.reverse();
    comp.layers = layers;
    project.compositions.push(comp);
    comp_id
}

/// Build the reproduction project in `dir`. `target_video` is used
/// only to extract the audio track for beat sync.
pub fn build_repro(dir: &Path, target_video: &Path) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let tools = crate::tools::find_tools()?;
    // Extract target audio (private reproduction test).
    let audio_path = dir.join("target-audio.wav");
    if !audio_path.exists() {
        let status = tools
            .ffmpeg_command()
            .args(["-v", "error", "-y", "-i"])
            .arg(target_video)
            .args(["-vn", "-ac", "2", "-ar", "48000"])
            .arg(&audio_path)
            .status()
            .map_err(|e| MediaError::Io(e.to_string()))?;
        if !status.success() {
            return Err(MediaError::DecodeFailed("目標動画の音声抽出に失敗".into()));
        }
    }

    let mut project = Project::new("Kasane 再現テスト".into());
    let comp_id = project.active_comp.unwrap();
    let mut assets = build_assets(&mut project, dir)?;
    let audio_id = project.alloc_id();
    project.assets.push(Asset {
        id: audio_id,
        name: "target-audio.wav".into(),
        path: audio_path.to_string_lossy().to_string(),
        kind: AssetKind::Audio,
        width: 0,
        height: 0,
        duration_sec: 42.74,
        fps: 0.0,
        has_audio: true,
    });
    assets.audio = audio_id;
    let logo_comp = build_logo_comp(&mut project, &assets);
    let collage_comp = build_collage_comp(&mut project, &assets);

    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "目標動画再現".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = FPS;
        comp.duration_frames = DURATION_FRAMES;
        comp.background = [1.0, 1.0, 1.0, 1.0];
        comp.motion_blur_enabled = true;
        comp.shutter_angle = 200.0;
        comp.motion_blur_samples = 3;
        // Beat markers from onset detection on the target audio.
        if let Ok(data) = audio::decode_audio(&tools, &audio_path) {
            let onsets = audio::detect_onsets(&data.samples, data.sample_rate);
            comp.markers = onsets
                .iter()
                .enumerate()
                .map(|(i, s)| Marker { frame: f(*s), label: format!("beat{}", i + 1) })
                .collect();
        }
    }
    let comp = project.comp(comp_id).unwrap().clone();
    let mut b = B { project, comp_id, comp, layers: Vec::new(), assets };
    let a = &b.assets;
    let (face, man, man_red, silhouette, runner, twins, globe, bullet, bottle, card, building, corridor, explosion, heart, coin, pixel, flower, monitor, medal, keyholder, game, tile_face, graffiti, hands) = (
        a.face, a.man, a.man_red, a.silhouette, a.runner, a.twins, a.globe, a.bullet, a.bottle, a.card,
        a.building, a.corridor, a.explosion, a.heart, a.coin, a.pixel, a.flower, a.monitor, a.medal,
        a.keyholder, a.game, a.tile_face, a.graffiti, a.hands,
    );
    let _ = (silhouette, hands);
    let mut mask_seq: Id = 900_000;

    // ===== S1 0.00-0.90 coin logo spin + zoom punch =====
    b.bg("S01 背景", C_WHITE, 0.0, 0.90);
    let id = b.image("S01 コインロゴ", coin, (520.0, 520.0), (640.0, 360.0, 0.0), 0.0, 0.90);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.transform.rotation[1] = keys(&[(0.0, -160.0), (0.45, 0.0), (0.9, 140.0)]);
        punch(l, 0.0, 55.0, 118.0);
    }
    b.fx(id, EffectKind::Sharpen, &[0.8]);
    let id = b.text("S01 ロゴ文字", td("水曜日のダウンタウン", 64.0, C_MAGENTA), (640.0, 640.0, -60.0), 0.3, 0.90);
    b.layer_mut(id).is_3d = true;
    punch(b.layer_mut(id), 0.3, 30.0, 100.0);

    // ===== S2 0.90-1.33 huge kanji assemble + face icon =====
    b.bg("S02 背景", C_WHITE, 0.90, 1.33);
    let mut data = td("名探偵", 330.0, C_BLACK);
    data.animator.enabled = true;
    data.animator.progress = keys(&[(0.9, 0.0), (1.25, 100.0)]);
    data.animator.offset_y = 220.0;
    data.animator.scale_from = 180.0;
    let id = b.text("S02 名探偵", data, (520.0, 350.0, 0.0), 0.90, 1.33);
    b.fx_anim(id, EffectKind::RgbShift, 0, &[(0.9, 22.0), (1.33, 4.0)]);
    let id = b.image("S02 顔アイコン", face, (520.0, 520.0), (1010.0, 330.0, -40.0), 0.90, 1.33);
    {
        let l = b.layer_mut(id);
        set_scale(l, 72.0);
        l.transform.rotation[2] = keys(&[(0.9, -24.0), (1.15, 6.0), (1.33, 0.0)]);
        set_pos_anim(l, 1, &[(0.9, 560.0), (1.15, 300.0), (1.33, 330.0)]);
    }

    // ===== S3 1.33-1.63 dark room thinking man =====
    b.bg("S03 背景", [0.08, 0.1, 0.16, 1.0], 1.33, 1.63);
    let id = b.image("S03 廊下", corridor, (1280.0, 720.0), (640.0, 360.0, 0.0), 1.33, 1.63);
    b.fx(id, EffectKind::ColorAdjust, &[-0.25, 0.1, -0.4, -15.0]);
    b.fx(id, EffectKind::GaussianBlur, &[2.0]);
    let id = b.image("S03 考える男性", man, (440.0, 680.0), (820.0, 400.0, -30.0), 1.33, 1.63);
    {
        let l = b.layer_mut(id);
        set_scale(l, 105.0);
        l.transform.scale[0] = keys(&[(1.33, 100.0), (1.63, 112.0)]);
        l.transform.scale[1] = l.transform.scale[0].clone();
    }
    b.fx(id, EffectKind::ColorAdjust, &[-0.12, 0.05, -0.3, -10.0]);

    // ===== S4 1.63-2.17 explosion + huge kanji + bottle =====
    b.bg("S04 背景", C_YELLOW, 1.63, 2.17);
    let id = b.image("S04 爆発", explosion, (720.0, 720.0), (640.0, 360.0, 0.0), 1.63, 2.17);
    {
        let l = b.layer_mut(id);
        set_scale(l, 190.0);
        l.transform.rotation[2] = keys(&[(1.63, 0.0), (2.17, 40.0)]);
    }
    let id = b.text("S04 巨大漢字", td("津田", 460.0, C_BLACK), (470.0, 360.0, -40.0), 1.63, 2.17);
    punch(b.layer_mut(id), 1.63, 160.0, 100.0);
    b.fx(id, EffectKind::Posterize, &[3.0]);
    let id = b.image("S04 ボトル", bottle, (200.0, 560.0), (1080.0, 380.0, -80.0), 1.63, 2.17);
    {
        let l = b.layer_mut(id);
        l.transform.rotation[2] = wiggle_keys(1.63, 2.17, 0.0, 9.0, 0.09);
        set_pos_anim(l, 1, &[(1.63, 640.0), (1.85, 350.0), (2.17, 380.0)]);
    }

    // ===== S5 2.17-2.90 name card 2.5D + graffiti + halftone =====
    let id = b.bg("S05 ハーフトーン地", [0.95, 0.92, 0.8, 1.0], 2.17, 2.90);
    b.fx(id, EffectKind::Halftone, &[14.0, 20.0]);
    let id = b.image("S05 落書き", graffiti, (900.0, 500.0), (640.0, 360.0, 300.0), 2.17, 2.90);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 150.0);
        l.blend = BlendMode::Multiply;
    }
    let id = b.image("S05 名刺", card, (680.0, 420.0), (640.0, 360.0, 0.0), 2.17, 2.90);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.transform.rotation[0] = keys(&[(2.17, 38.0), (2.9, 8.0)]);
        l.transform.rotation[1] = keys(&[(2.17, -42.0), (2.9, -10.0)]);
        punch(l, 2.17, 70.0, 128.0);
    }
    b.fx(id, EffectKind::DropShadow, &[22.0, 26.0, 14.0, 0.6]);

    // ===== S6 2.90-3.10 radial photos + butterfly (kaleidoscope) =====
    b.bg("S06 背景", C_CYAN, 2.90, 3.10);
    let id = b.image("S06 万華鏡", graffiti, (900.0, 500.0), (640.0, 360.0, 0.0), 2.90, 3.10);
    set_scale(b.layer_mut(id), 160.0);
    b.fx(id, EffectKind::Kaleidoscope, &[10.0, 0.0]);
    b.fx_anim(id, EffectKind::Kaleidoscope, 1, &[(2.9, 0.0), (3.1, 36.0)]);
    for i in 0..8 {
        let a = i as f64 * std::f64::consts::TAU / 8.0;
        let id = b.image(&format!("S06 放射写真{}", i + 1), face, (520.0, 520.0),
            (640.0 + 400.0 * a.cos(), 360.0 + 250.0 * a.sin(), 0.0), 2.90, 3.10);
        let l = b.layer_mut(id);
        set_scale(l, 34.0);
        l.transform.rotation[2] = Property::new(a.to_degrees() + 90.0);
    }
    let id = b.image("S06 中心顔", face, (520.0, 520.0), (640.0, 360.0, -40.0), 2.90, 3.10);
    punch(b.layer_mut(id), 2.90, 40.0, 62.0);
    // Butterfly: two ellipse wings.
    for (dx, rot) in [(-70.0, -35.0), (70.0, 35.0)] {
        let id = b.shape("S06 蝶", shape(ShapeKind::Ellipse, 150.0, 90.0, C_MAGENTA), (1010.0 + dx, 150.0, -60.0), 2.90, 3.10);
        b.layer_mut(id).transform.rotation[2] = wiggle_keys(2.9, 3.1, rot, 22.0, 0.05);
    }

    // ===== S7 3.10-3.50 corridor + stickers =====
    let id = b.image("S07 廊下", corridor, (1280.0, 720.0), (640.0, 360.0, 0.0), 3.10, 3.50);
    set_pos_anim(b.layer_mut(id), 0, &[(3.1, 625.0), (3.3, 652.0), (3.5, 638.0)]);
    for (x, y, col) in [(300.0, 250.0, C_GREEN), (980.0, 300.0, C_MAGENTA)] {
        let sid = b.shape("S07 ステッカー地", shape(ShapeKind::Ellipse, 230.0, 230.0, col), (x, y, -30.0), 3.10, 3.50);
        b.layer_mut(sid).transform.rotation[2] = wiggle_keys(3.1, 3.5, 0.0, 8.0, 0.1);
        let fid = b.image("S07 ステッカー顔", face, (520.0, 520.0), (x, y, -40.0), 3.10, 3.50);
        set_scale(b.layer_mut(fid), 40.0);
    }

    // ===== S8 3.50-4.14 giant mouth, concentric pattern, record =====
    let id = b.bg("S08 同心円地", C_GREEN, 3.50, 4.14);
    b.fx(id, EffectKind::Kaleidoscope, &[6.0, 0.0]);
    let id = b.shape("S08 星パターン", shape(ShapeKind::Star, 130.0, 130.0, C_YELLOW), (640.0, 360.0, 0.0), 3.50, 4.14);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 7;
        l.repeater.count_y = 4;
        l.repeater.spacing_x = 190.0;
        l.repeater.spacing_y = 190.0;
        l.repeater.rotation_step = 18.0;
    }
    // Mouth: red ellipse matte revealing face.
    let matte = b.shape("S08 口マット", shape(ShapeKind::Ellipse, 760.0, 380.0, C_WHITE), (560.0, 380.0, 0.0), 3.50, 4.14);
    b.layer_mut(matte).visible = false;
    let id = b.image("S08 口の中の顔", face, (520.0, 520.0), (560.0, 380.0, 0.0), 3.50, 4.14);
    set_scale(b.layer_mut(id), 150.0);
    b.layer_mut(id).track_matte = Some(TrackMatte { layer: matte, mode: TrackMatteMode::Alpha, invert: false });
    let lip = b.shape("S08 唇", shape(ShapeKind::Ellipse, 800.0, 420.0, [0.0, 0.0, 0.0, 0.0]), (560.0, 380.0, -20.0), 3.50, 4.14);
    {
        let l = b.layer_mut(lip);
        if let LayerKind::Shape(d) = &mut l.kind {
            d.stroke = C_RED;
            d.stroke_width = 26.0;
        }
        l.transform.scale[1] = keys(&[(3.5, 70.0), (3.82, 115.0), (4.14, 80.0)]);
    }
    // Record disc spinning.
    let id = b.shape("S08 レコード", shape(ShapeKind::Ellipse, 330.0, 330.0, C_BLACK), (1080.0, 520.0, -30.0), 3.50, 4.14);
    b.layer_mut(id).transform.rotation[2] = keys(&[(3.5, 0.0), (4.14, 300.0)]);
    let id = b.shape("S08 レコード芯", shape(ShapeKind::Ellipse, 120.0, 120.0, C_RED), (1080.0, 520.0, -40.0), 3.50, 4.14);
    b.layer_mut(id).transform.rotation[2] = keys(&[(3.5, 0.0), (4.14, 300.0)]);
    // WANG huge-letter track matte (Gemini: 型抜き文字).
    let wang_matte = b.text("S08 WANGマット", td("WANG", 170.0, C_WHITE), (300.0, 130.0, 0.0), 3.50, 4.14);
    b.layer_mut(wang_matte).visible = false;
    b.layer_mut(wang_matte).transform.rotation[2] = Property::new(-8.0);
    let id = b.image("S08 WANG内映像", graffiti, (900.0, 500.0), (300.0, 130.0, -30.0), 3.50, 4.14);
    b.layer_mut(id).transform.rotation[2] = Property::new(-8.0);
    b.layer_mut(id).track_matte = Some(TrackMatte { layer: wang_matte, mode: TrackMatteMode::Alpha, invert: false });
    let id = b.text("S08 WANG縁", td("WANG", 170.0, [0.0, 0.0, 0.0, 0.0]), (300.0, 130.0, -40.0), 3.50, 4.14);
    b.layer_mut(id).transform.rotation[2] = Property::new(-8.0);
    if let LayerKind::Text(d) = &mut b.layer_mut(id).kind {
        d.stroke_color = C_BLACK;
        d.stroke_width = 7.0;
        d.shadow_offset = [0.0, 0.0];
    }

    // ===== S9 4.14-5.54 echo row + outline typography =====
    b.bg("S09 背景", C_WHITE, 4.14, 5.54);
    let mut data = td("津田", 520.0, [1.0, 1.0, 1.0, 1.0]);
    data.stroke_color = C_BLACK;
    data.stroke_width = 6.0;
    data.shadow_offset = [0.0, 0.0];
    let id = b.text("S09 アウトライン文字", data, (640.0, 330.0, 0.0), 4.14, 5.54);
    set_pos_anim(b.layer_mut(id), 0, &[(4.14, 760.0), (5.54, 520.0)]);
    let id = b.image("S09 残像男性", man, (440.0, 680.0), (180.0, 400.0, -30.0), 4.14, 5.54);
    {
        let l = b.layer_mut(id);
        set_scale(l, 92.0);
        set_pos_anim(l, 0, &[(4.14, 160.0), (5.54, 1120.0)]);
        l.echo.enabled = true;
        l.echo.samples = 6;
        l.echo.delay_frames = 5.0;
        l.echo.decay = 0.82;
    }
    b.fx(id, EffectKind::Duotone, &[0.05, 0.05, 0.08, 0.92, 0.92, 0.95]);
    b.fx(id, EffectKind::Posterize, &[3.0]);

    // ===== S10 5.54-5.90 black, hands, glowing face =====
    b.bg("S10 背景", C_BLACK, 5.54, 5.90);
    let id = b.image("S10 両手", hands, (700.0, 460.0), (640.0, 470.0, 0.0), 5.54, 5.90);
    set_pos_anim(b.layer_mut(id), 1, &[(5.54, 640.0), (5.72, 440.0), (5.9, 470.0)]);
    let id = b.image("S10 光る顔", face, (520.0, 520.0), (640.0, 300.0, -40.0), 5.54, 5.90);
    punch(b.layer_mut(id), 5.54, 50.0, 88.0);
    b.fx(id, EffectKind::Duotone, &[0.1, 0.0, 0.5, 1.0, 0.25, 0.2]);
    b.fx(id, EffectKind::Glow, &[36.0, 1.6, 0.25]);
    b.layer_mut(id).blend = BlendMode::Screen;

    // ===== S11 5.90-6.51 code rain + profile =====
    b.bg("S11 背景", [0.02, 0.08, 0.03, 1.0], 5.90, 6.51);
    let rain_text = "0101 津田 1010\n探偵 0110 1001\n0011 MYSTERY\n1100 5151 0101\n1010 探偵 0110\n0101 TSUDA 101";
    let mut data = td(rain_text, 64.0, C_GREEN);
    data.stroke_width = 0.0;
    data.shadow_offset = [0.0, 0.0];
    data.line_spacing = 1.5;
    let id = b.text("S11 コード雨", data, (420.0, 360.0, 0.0), 5.90, 6.51);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 3;
        l.repeater.count_y = 2;
        l.repeater.spacing_x = 460.0;
        l.repeater.spacing_y = 560.0;
        set_pos_anim(l, 1, &[(5.9, 250.0), (6.51, 470.0)]);
    }
    b.fx(id, EffectKind::Glow, &[14.0, 0.9, 0.3]);
    // Perspective grid floor (Gemini: 遠近グリッド床).
    let grid = b.shape("S11 グリッド床", shape(ShapeKind::Rect, 1500.0, 7.0, [0.15, 1.0, 0.4, 0.85]), (640.0, 560.0, 120.0), 5.90, 6.51);
    {
        let l = b.layer_mut(grid);
        l.is_3d = true;
        l.transform.rotation[0] = Property::new(68.0);
        l.repeater.enabled = true;
        l.repeater.count_x = 1;
        l.repeater.count_y = 9;
        l.repeater.spacing_y = 64.0;
        l.blend = BlendMode::Add;
    }
    let id = b.image("S11 横顔", face, (520.0, 520.0), (950.0, 360.0, -40.0), 5.90, 6.51);
    {
        let l = b.layer_mut(id);
        set_scale(l, 120.0);
        l.transform.scale[0] = Property::new(-120.0);
    }
    b.fx(id, EffectKind::Duotone, &[0.0, 0.15, 0.05, 0.55, 1.0, 0.6]);

    // Bullet null rig spanning S12-S15 (match transition).
    let bullet_rig = b.null("弾丸リグ", (0.0, 0.0, 0.0), 6.51, 9.14);
    b.layer_mut(bullet_rig).is_3d = true;
    let bullet_id = b.image("弾丸", bullet, (560.0, 110.0), (0.0, 0.0, -500.0), 6.51, 9.14);
    {
        let l = b.layer_mut(bullet_id);
        l.is_3d = true;
        l.parent = Some(bullet_rig);
        set_scale(l, 85.0);
        set_pos_anim(l, 0, &[(6.51, -350.0), (7.07, 700.0), (7.74, 1350.0), (8.78, 900.0), (9.14, 640.0)]);
        set_pos_anim(l, 1, &[(6.51, 330.0), (7.74, 300.0), (8.78, 360.0), (9.14, 360.0)]);
        l.transform.position[2] = keys(&[(6.51, -500.0), (8.78, -500.0), (9.14, -1050.0)]);
        l.echo.enabled = true;
        l.echo.samples = 4;
        l.echo.delay_frames = 2.0;
        l.echo.decay = 0.5;
    }

    // ===== S12 6.51-7.07 profile + bullet crosses =====
    b.bg("S12 背景", C_WHITE, 6.51, 7.07);
    let id = b.image("S12 横顔", face, (520.0, 520.0), (430.0, 360.0, 100.0), 6.51, 7.07);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 135.0);
        l.transform.scale[0] = Property::new(-135.0);
    }
    b.fx(id, EffectKind::Posterize, &[4.0]);

    // ===== S13 7.07-7.74 runner collage + small window =====
    b.bg("S13 背景", C_YELLOW, 7.07, 7.74);
    let id = b.image("S13 落書き", graffiti, (900.0, 500.0), (640.0, 360.0, 200.0), 7.07, 7.74);
    b.layer_mut(id).is_3d = true;
    set_scale(b.layer_mut(id), 145.0);
    let id = b.image("S13 ランナー", runner, (640.0, 560.0), (520.0, 380.0, 0.0), 7.07, 7.74);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_pos_anim(l, 0, &[(7.07, 380.0), (7.74, 620.0)]);
        l.transform.rotation[2] = wiggle_keys(7.07, 7.74, 0.0, 4.0, 0.08);
    }
    let id = b.image("S13 小窓", building, (1280.0, 720.0), (1020.0, 200.0, -60.0), 7.07, 7.74);
    set_scale(b.layer_mut(id), 34.0);
    b.layer_mut(id).masks.push(Mask {
        id: { mask_seq += 1; mask_seq }, name: "小窓".into(), mode: MaskMode::Add,
        shape: MaskShape::Rect { x: 240.0, y: 90.0, w: 800.0, h: 540.0 }, feather: 0.0, expansion: 0.0, keyframes: Vec::new(), vertex_feathers: Vec::new(), enabled: true,
    });
    let id = b.text("S13 タイポ", td("走れ！", 170.0, C_RED), (330.0, 130.0, -80.0), 7.07, 7.74);
    b.layer_mut(id).is_3d = true;
    punch(b.layer_mut(id), 7.07, 40.0, 100.0);

    // ===== S14 7.74-8.78 runner extreme colour + huge yellow text =====
    b.bg("S14 背景", C_BLACK, 7.74, 8.78);
    let id = b.image("S14 ランナー", runner, (640.0, 560.0), (560.0, 380.0, 0.0), 7.74, 8.78);
    {
        let l = b.layer_mut(id);
        set_scale(l, 125.0);
        l.transform.scale[0] = keys(&[(7.74, 110.0), (8.26, 140.0), (8.78, 125.0)]);
        l.transform.scale[1] = l.transform.scale[0].clone();
    }
    b.fx(id, EffectKind::Posterize, &[3.0]);
    b.fx_anim(id, EffectKind::ColorAdjust, 3, &[(7.74, 0.0), (8.26, 140.0), (8.78, 260.0)]);
    // ColourAdjust other params via second effect instance defaults are neutral.
    let id = b.text("S14 巨大黄文字", td("探偵", 430.0, C_YELLOW), (640.0, 560.0, -60.0), 7.74, 8.78);
    set_pos_anim(b.layer_mut(id), 1, &[(7.74, 820.0), (8.0, 540.0), (8.78, 560.0)]);
    b.fx(id, EffectKind::RgbShift, &[10.0, 0.0]);

    // ===== S15 8.78-9.14 colourful 3D-ish text + hearts crowd =====
    b.bg("S15 背景", C_CYAN, 8.78, 9.14);
    let id = b.image("S15 ハート群", heart, (240.0, 240.0), (640.0, 620.0, 0.0), 8.78, 9.14);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 8;
        l.repeater.count_y = 3;
        l.repeater.spacing_x = 165.0;
        l.repeater.spacing_y = 150.0;
        l.repeater.rotation_step = 14.0;
        l.repeater.scale_decay = 0.82;
        set_pos_anim(l, 1, &[(8.78, 820.0), (9.14, 560.0)]);
    }
    b.fx(id, EffectKind::Glow, &[18.0, 0.8, 0.4]);
    for (i, (ch, col)) in [("水", C_RED), ("曜", C_YELLOW), ("日", C_GREEN)].iter().enumerate() {
        let id = b.text(&format!("S15 立体文字{}", i + 1), td(ch, 300.0, *col), (380.0 + i as f64 * 260.0, 300.0, -60.0), 8.78, 9.14);
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.transform.rotation[1] = keys(&[(8.78, -50.0), (9.14, 30.0)]);
        punch(l, 8.78 + i as f64 * 0.06, 40.0, 100.0);
    }

    // ===== S16 9.14-10.41 magenta, small window beat punch, YEAR-END =====
    b.bg("S16 背景", C_MAGENTA, 9.14, 10.41);
    let id = b.image("S16 小窓男性", man, (440.0, 680.0), (640.0, 370.0, 0.0), 9.14, 10.41);
    {
        let l = b.layer_mut(id);
        // 2-3 frame scale punches on the beat grid.
        let mut pairs = vec![(9.14, 55.0)];
        let mut t = 9.3;
        while t < 10.3 {
            pairs.push((t, 78.0));
            pairs.push((t + 0.07, 62.0));
            t += 0.33;
        }
        pairs.push((10.41, 95.0));
        l.transform.scale[0] = keys(&pairs);
        l.transform.scale[1] = l.transform.scale[0].clone();
        l.masks.push(Mask {
            id: { mask_seq += 1; mask_seq }, name: "小窓".into(), mode: MaskMode::Add,
            shape: MaskShape::Rect { x: 30.0, y: 20.0, w: 380.0, h: 640.0 }, feather: 0.0, expansion: 0.0, keyframes: Vec::new(), vertex_feathers: Vec::new(), enabled: true,
        });
    }
    b.fx(id, EffectKind::ColorAdjust, &[0.05, 0.15, 0.7, 0.0]);
    let id = b.text("S16 YEAR-END", td("YEAR-END", 130.0, C_WHITE), (640.0, 110.0, -40.0), 9.14, 10.41);
    b.layer_mut(id).transform.scale[0] = keys(&[(9.14, 80.0), (9.47, 108.0), (9.8, 92.0), (10.13, 108.0), (10.41, 100.0)]);
    b.layer_mut(id).transform.scale[1] = b.layer_mut(id).transform.scale[0].clone();
    let id = b.text("S16 恒例", td("年末の恒例行事", 72.0, C_YELLOW), (640.0, 640.0, -40.0), 9.47, 10.41);
    punch(b.layer_mut(id), 9.47, 40.0, 100.0);

    // ===== S17 10.41-10.78 whip pan to night building =====
    let id = b.image("S17 夜のビル", building, (1280.0, 720.0), (640.0, 360.0, 0.0), 10.41, 10.78);
    {
        let l = b.layer_mut(id);
        set_scale(l, 125.0);
        set_pos_anim(l, 0, &[(10.41, 1500.0), (10.62, 560.0), (10.78, 640.0)]);
    }
    b.fx_anim(id, EffectKind::GaussianBlur, 0, &[(10.41, 26.0), (10.78, 0.0)]);

    // ===== S18 10.78-11.11 flash -> HAHA text matte over building =====
    b.bg("S18 フラッシュ", C_WHITE, 10.78, 10.88);
    let id = b.image("S18 ビル", building, (1280.0, 720.0), (640.0, 360.0, 0.0), 10.88, 11.11);
    set_scale(b.layer_mut(id), 110.0);
    let matte = b.text("S18 HAHAマット", td("HAHA", 340.0, C_WHITE), (640.0, 360.0, 0.0), 10.88, 11.11);
    b.layer_mut(matte).visible = false;
    let id = b.image("S18 文字内ビル", building, (1280.0, 720.0), (640.0, 360.0, -30.0), 10.88, 11.11);
    b.layer_mut(id).track_matte = Some(TrackMatte { layer: matte, mode: TrackMatteMode::Alpha, invert: false });
    b.fx(id, EffectKind::ColorAdjust, &[0.1, 0.2, 0.8, 0.0]);
    let id = b.text("S18 HAHA縁", td("HAHA", 340.0, [0.0, 0.0, 0.0, 0.0]), (640.0, 360.0, -50.0), 10.88, 11.11);
    if let LayerKind::Text(d) = &mut b.layer_mut(id).kind {
        d.stroke_color = C_YELLOW;
        d.stroke_width = 10.0;
        d.shadow_offset = [0.0, 0.0];
    }

    // ===== S19 11.11-12.98 globe grows, logo sticks (2.5D flight) =====
    b.bg("S19 背景", C_BLUE, 11.11, 12.98);
    let id = b.shape("S19 星地", shape(ShapeKind::Star, 60.0, 60.0, C_WHITE), (640.0, 360.0, 700.0), 11.11, 12.98);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.repeater.enabled = true;
        l.repeater.count_x = 9;
        l.repeater.count_y = 5;
        l.repeater.spacing_x = 230.0;
        l.repeater.spacing_y = 230.0;
        l.repeater.opacity_decay = 0.75;
    }
    let id = b.image("S19 地球", globe, (520.0, 520.0), (640.0, 370.0, 250.0), 11.11, 12.98);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.transform.rotation[2] = keys(&[(11.11, -30.0), (12.98, 25.0)]);
        l.transform.scale[0] = keys(&[(11.11, 45.0), (12.4, 125.0), (12.98, 135.0)]);
        l.transform.scale[1] = l.transform.scale[0].clone();
    }
    b.fx(id, EffectKind::Glow, &[30.0, 0.7, 0.35]);
    let id = b.base("S19 ロゴ", LayerKind::Comp { comp: logo_comp }, (480.0, 320.0), (640.0, 360.0, -150.0));
    let id = b.add(id, 12.2, 12.98);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        punch(l, 12.2, 25.0, 72.0);
        l.transform.rotation[2] = keys(&[(12.2, -14.0), (12.98, 0.0)]);
    }

    // ===== S20 12.98-13.70 collage assembles (precomp) =====
    let id = b.base("S20 コラージュ", LayerKind::Comp { comp: collage_comp }, (640.0, 360.0), (640.0, 360.0, 0.0));
    let id = b.add(id, 12.98, 13.70);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        punch(l, 12.98, 70.0, 104.0);
        l.transform.rotation[1] = keys(&[(12.98, -18.0), (13.7, 6.0)]);
    }

    // ===== S21 13.70-14.61 wdt logos stream sideways =====
    b.bg("S21 背景", [0.05, 0.7, 0.75, 1.0], 13.70, 14.61);
    for row in 0..3 {
        let y = 170.0 + row as f64 * 200.0;
        let z = 300.0 - row as f64 * 180.0;
        let id = b.base(&format!("S21 ロゴ列{}", row + 1), LayerKind::Comp { comp: logo_comp }, (480.0, 320.0), (640.0, y, z));
        let id = b.add(id, 13.70, 14.61);
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 46.0);
        l.repeater.enabled = true;
        l.repeater.count_x = 4;
        l.repeater.count_y = 1;
        l.repeater.spacing_x = 520.0;
        let dir = if row % 2 == 0 { 1.0 } else { -1.0 };
        set_pos_anim(l, 0, &[(13.7, 640.0 - dir * 260.0), (14.61, 640.0 + dir * 260.0)]);
    }

    // L-shaped signboard walls (Gemini: 最重要2.5D 12.3-15.0).
    for (x, z, ry) in [(120.0, 80.0, 58.0), (1160.0, 80.0, -58.0)] {
        for row in 0..2 {
            let id = b.base("S21 側面看板", LayerKind::Comp { comp: logo_comp }, (480.0, 320.0),
                (x, 260.0 + row as f64 * 300.0, z));
            let id = b.add(id, 13.70, 14.61);
            let l = b.layer_mut(id);
            l.is_3d = true;
            set_scale(l, 42.0);
            l.transform.rotation[1] = Property::new(ry);
        }
    }

    // ===== S22 14.61-15.58 night street + logo signboard =====
    let id = b.image("S22 夜の街", building, (1280.0, 720.0), (640.0, 360.0, 400.0), 14.61, 15.58);
    b.layer_mut(id).is_3d = true;
    set_scale(b.layer_mut(id), 130.0);
    let id = b.image("S22 落書き壁", graffiti, (900.0, 500.0), (300.0, 520.0, 100.0), 14.61, 15.58);
    b.layer_mut(id).is_3d = true;
    b.layer_mut(id).blend = BlendMode::Screen;
    set_scale(b.layer_mut(id), 90.0);
    let id = b.base("S22 ロゴ看板", LayerKind::Comp { comp: logo_comp }, (480.0, 320.0), (820.0, 330.0, -100.0));
    let id = b.add(id, 14.61, 15.58);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 78.0);
        l.transform.rotation[1] = keys(&[(14.61, 24.0), (15.58, -8.0)]);
        set_pos_anim(l, 1, &[(14.61, 360.0), (15.1, 315.0), (15.58, 335.0)]);
    }
    b.fx(id, EffectKind::Glow, &[22.0, 0.9, 0.4]);
    let id = b.base("S22 直交看板", LayerKind::Comp { comp: logo_comp }, (480.0, 320.0), (250.0, 300.0, 60.0));
    let id = b.add(id, 14.61, 15.58);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 55.0);
        l.transform.rotation[1] = keys(&[(14.61, 62.0), (15.58, 38.0)]);
    }

    // ===== S23 15.58-16.55 face close-up, wandering eyes, 5151s =====
    b.bg("S23 背景", C_WHITE, 15.58, 16.55);
    let id = b.image("S23 顔クローズアップ", face, (520.0, 520.0), (560.0, 390.0, 0.0), 15.58, 16.55);
    {
        let l = b.layer_mut(id);
        set_scale(l, 215.0);
        set_pos_anim(l, 0, &[(15.58, 500.0), (15.9, 620.0), (16.25, 520.0), (16.55, 580.0)]);
        l.transform.scale[1] = keys(&[(15.58, 215.0), (16.05, 245.0), (16.55, 215.0)]);
    }
    b.fx(id, EffectKind::WaveWarp, &[10.0, 220.0, 2.0]);
    b.fx(id, EffectKind::Sharpen, &[0.7]);
    let id = b.text("S23 5151s", td("5151s", 150.0, C_BLACK), (1020.0, 150.0, -40.0), 15.58, 16.55);
    b.layer_mut(id).transform.rotation[2] = wiggle_keys(15.58, 16.55, -6.0, 5.0, 0.16);
    b.fx(id, EffectKind::RgbShift, &[7.0, 0.0]);

    // ===== S24 16.55-17.18 pointing man + burst text (parented) =====
    b.bg("S24 背景", C_YELLOW, 16.55, 17.18);
    let id = b.image("S24 指差し男性", man_red, (440.0, 680.0), (420.0, 400.0, 0.0), 16.55, 17.18);
    set_scale(b.layer_mut(id), 105.0);
    let burst = b.shape("S24 バースト", shape(ShapeKind::Star, 620.0, 430.0, C_RED), (900.0, 300.0, -30.0), 16.55, 17.18);
    {
        let l = b.layer_mut(burst);
        if let LayerKind::Shape(d) = &mut l.kind {
            d.points = 12;
            d.inner_ratio = 0.72;
            d.stroke = C_BLACK;
            d.stroke_width = 8.0;
        }
        punch(l, 16.55, 30.0, 100.0);
        l.transform.rotation[2] = keys(&[(16.55, -10.0), (17.18, 8.0)]);
    }
    let id = b.text("S24 バースト文字", td("犯人は\nお前だ！", 110.0, C_WHITE), (0.0, 0.0, 0.0), 16.55, 17.18);
    {
        let l = b.layer_mut(id);
        l.parent = Some(burst);
        // Burst anchor (its centre) in parent-local coordinates.
        l.transform.position = [Property::new(318.0), Property::new(223.0), Property::new(0.0)];
    }

    // ===== S25 17.18-17.88 keyholder in the sky =====
    b.bg("S25 空", [0.45, 0.8, 0.98, 1.0], 17.18, 17.88);
    for (x, y, s) in [(220.0, 150.0, 1.0), (1050.0, 220.0, 0.75), (640.0, 110.0, 0.55)] {
        let id = b.shape("S25 雲", shape(ShapeKind::Ellipse, 380.0 * s, 130.0 * s, C_WHITE), (x, y, 200.0), 17.18, 17.88);
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_pos_anim(l, 0, &[(17.18, x - 60.0), (17.88, x + 60.0)]);
    }
    let id = b.image("S25 キーホルダー", keyholder, (360.0, 520.0), (640.0, 380.0, 0.0), 17.18, 17.88);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.transform.anchor[1] = Property::new(40.0);
        l.transform.position[1] = Property::new(120.0);
        l.transform.rotation[2] = keys(&[(17.18, -16.0), (17.53, 14.0), (17.88, -10.0)]);
        ease(&mut l.transform.rotation[2], &[0, 1, 2]);
    }
    b.fx(id, EffectKind::DropShadow, &[16.0, 20.0, 12.0, 0.45]);
    // Acrylic keyholder back plane, Z-offset (Gemini).
    let back = b.image("S25 キーホルダー裏面", keyholder, (360.0, 520.0), (640.0, 120.0, 26.0), 17.18, 17.88);
    {
        let l = b.layer_mut(back);
        l.is_3d = true;
        l.transform.anchor[1] = Property::new(40.0);
        l.transform.rotation[2] = keys(&[(17.18, -16.0), (17.53, 14.0), (17.88, -10.0)]);
        l.transform.rotation[1] = keys(&[(17.18, -28.0), (17.53, 22.0), (17.88, -14.0)]);
        l.transform.opacity = Property::new(55.0);
    }
    b.layer_mut(id).transform.rotation[1] = keys(&[(17.18, -28.0), (17.53, 22.0), (17.88, -14.0)]);

    // ===== S26 17.88-18.55 magenta silhouette DETECTIVE TSUDA #005 =====
    b.bg("S26 背景", C_MAGENTA, 17.88, 18.55);
    let id = b.image("S26 シルエット", silhouette, (440.0, 680.0), (430.0, 410.0, 0.0), 17.88, 18.55);
    set_scale(b.layer_mut(id), 112.0);
    b.fx(id, EffectKind::Duotone, &[0.05, 0.0, 0.1, 0.35, 0.0, 0.3]);
    let id = b.text("S26 DETECTIVE", td("DETECTIVE TSUDA", 92.0, C_BLACK), (820.0, 170.0, -30.0), 17.88, 18.55);
    punch(b.layer_mut(id), 17.88, 50.0, 100.0);
    let id = b.text("S26 #005", td("#005", 190.0, C_WHITE), (900.0, 420.0, -30.0), 18.05, 18.55);
    punch(b.layer_mut(id), 18.05, 30.0, 100.0);
    b.fx(id, EffectKind::RgbShift, &[9.0, 0.0]);

    // ===== S27 18.55-19.25 handheld game screen pixel face =====
    b.bg("S27 背景", [0.12, 0.12, 0.2, 1.0], 18.55, 19.25);
    let body = b.shape("S27 ゲーム機", {
        let mut d = shape(ShapeKind::Rect, 760.0, 500.0, [0.75, 0.75, 0.8, 1.0]);
        d.corner_radius = 60.0;
        d.stroke = C_BLACK;
        d.stroke_width = 8.0;
        d
    }, (640.0, 370.0, 0.0), 18.55, 19.25);
    b.layer_mut(body).transform.rotation[2] = keys(&[(18.55, -4.0), (19.25, 3.0)]);
    let id = b.image("S27 ドット顔", pixel, (256.0, 256.0), (640.0, 350.0, -30.0), 18.55, 19.25);
    {
        let l = b.layer_mut(id);
        set_scale(l, 150.0);
        l.parent = Some(body);
        // Parent space: body anchor at its centre.
        l.transform.position = [Property::new(388.0), Property::new(258.0), Property::new(0.0)];
        l.masks.push(Mask {
            id: { mask_seq += 1; mask_seq }, name: "画面".into(), mode: MaskMode::Add,
            shape: MaskShape::Rect { x: 8.0, y: 8.0, w: 240.0, h: 240.0 }, feather: 0.0, expansion: 0.0, keyframes: Vec::new(), vertex_feathers: Vec::new(), enabled: true,
        });
    }
    b.fx(id, EffectKind::Pixelate, &[10.0]);
    b.fx(id, EffectKind::Sharpen, &[1.2]);
    for (x, col) in [(190.0, C_RED), (1090.0, C_BLUE)] {
        let id = b.shape("S27 ボタン", shape(ShapeKind::Ellipse, 84.0, 84.0, col), (x, 430.0, -30.0), 18.55, 19.25);
        b.layer_mut(id).parent = Some(body);
        b.layer_mut(id).transform.position = [Property::new(x - 640.0 + 388.0), Property::new(430.0 - 370.0 + 258.0), Property::new(0.0)];
    }

    // ===== S28 19.25-19.89 ISLAND letters, man walks between =====
    b.bg("S28 背景", [0.35, 0.15, 0.65, 1.0], 19.25, 19.89);
    let back = b.text("S28 ISLAND後", td("ISLAND", 300.0, C_RED), (640.0, 370.0, 0.0), 19.25, 19.89);
    set_pos_anim(b.layer_mut(back), 0, &[(19.25, 700.0), (19.89, 580.0)]);
    let id = b.image("S28 歩く男性", man, (440.0, 680.0), (300.0, 420.0, -30.0), 19.25, 19.89);
    {
        let l = b.layer_mut(id);
        set_scale(l, 88.0);
        set_pos_anim(l, 0, &[(19.25, 260.0), (19.89, 1020.0)]);
        set_pos_anim(l, 1, &[(19.25, 430.0), (19.41, 405.0), (19.57, 430.0), (19.73, 405.0), (19.89, 430.0)]);
    }
    // Front copy of last letters creates the between-letters effect.
    let front = b.text("S28 ISLAND前", td("ISLAND", 300.0, C_RED), (640.0, 370.0, -60.0), 19.25, 19.89);
    {
        let l = b.layer_mut(front);
        set_pos_anim(l, 0, &[(19.25, 700.0), (19.89, 580.0)]);
        l.masks.push(Mask {
            id: { mask_seq += 1; mask_seq }, name: "前半分".into(), mode: MaskMode::Add,
            shape: MaskShape::Rect { x: 620.0, y: 0.0, w: 700.0, h: 420.0 }, feather: 0.0, expansion: 0.0, keyframes: Vec::new(), vertex_feathers: Vec::new(), enabled: true,
        });
    }

    // ===== S29 19.89-20.52 monitor wall + red/blue face pattern =====
    b.bg("S29 背景", C_BLACK, 19.89, 20.52);
    let id = b.image("S29 モニター壁", monitor, (420.0, 320.0), (640.0, 360.0, 0.0), 19.89, 20.52);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 4;
        l.repeater.count_y = 3;
        l.repeater.spacing_x = 335.0;
        l.repeater.spacing_y = 255.0;
        set_scale(l, 78.0);
    }
    b.fx_anim(id, EffectKind::ColorAdjust, 3, &[(19.89, 0.0), (20.52, 180.0)]);
    let id = b.image("S29 顔パターン", tile_face, (200.0, 200.0), (640.0, 360.0, -40.0), 20.2, 20.52);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 6;
        l.repeater.count_y = 4;
        l.repeater.spacing_x = 215.0;
        l.repeater.spacing_y = 185.0;
        l.blend = BlendMode::Screen;
        l.transform.opacity = keys(&[(20.2, 0.0), (20.35, 85.0), (20.52, 85.0)]);
    }
    b.fx(id, EffectKind::Duotone, &[0.4, 0.0, 0.0, 0.2, 0.4, 1.0]);

    // ===== S30 20.52-21.19 doodles drawing + cutout head =====
    b.bg("S30 背景", C_WHITE, 20.52, 21.19);
    let id = b.image("S30 落書き", graffiti, (900.0, 500.0), (640.0, 360.0, 0.0), 20.52, 21.19);
    {
        let l = b.layer_mut(id);
        set_scale(l, 150.0);
        // Reveal by animated mask width (trim-path substitute).
        l.masks.push(Mask {
            id: { mask_seq += 1; mask_seq }, name: "描画".into(), mode: MaskMode::Add,
            shape: MaskShape::Rect { x: 0.0, y: 0.0, w: 900.0, h: 500.0 }, feather: 30.0, expansion: 0.0, keyframes: Vec::new(), vertex_feathers: Vec::new(), enabled: true,
        });
        set_pos_anim(l, 0, &[(20.52, 180.0), (21.19, 640.0)]);
    }
    let id = b.image("S30 頭部", face, (520.0, 520.0), (980.0, 420.0, -40.0), 20.52, 21.19);
    set_scale(b.layer_mut(id), 78.0);
    b.layer_mut(id).transform.rotation[2] = wiggle_keys(20.52, 21.19, 0.0, 7.0, 0.11);
    let id = b.text("S30 線画文字", td("捜査メモ", 96.0, C_BLACK), (320.0, 130.0, -40.0), 20.7, 21.19);
    punch(b.layer_mut(id), 20.7, 50.0, 100.0);

    // ===== S31 21.19-21.89 kiss + hearts + game dialogue box =====
    b.bg("S31 フラッシュ", C_WHITE, 21.19, 21.26);
    b.bg("S31 背景", [0.98, 0.75, 0.85, 1.0], 21.26, 21.89);
    let id = b.image("S31 ハート地", heart, (240.0, 240.0), (640.0, 360.0, 0.0), 21.26, 21.89);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 7;
        l.repeater.count_y = 4;
        l.repeater.spacing_x = 190.0;
        l.repeater.spacing_y = 180.0;
        l.repeater.rotation_step = 10.0;
        l.transform.opacity = Property::new(55.0);
    }
    for (x, flip) in [(500.0, 1.0), (780.0, -1.0)] {
        let id = b.image("S31 顔", face, (520.0, 520.0), (x, 330.0, -30.0), 21.26, 21.89);
        let l = b.layer_mut(id);
        set_scale(l, 82.0);
        l.transform.scale[0] = Property::new(82.0 * flip);
        set_pos_anim(l, 0, &[(21.26, x + flip * -90.0), (21.6, x), (21.89, x)]);
    }
    let id = b.shape("S31 台詞枠", {
        let mut d = shape(ShapeKind::Rect, 820.0, 120.0, [0.05, 0.05, 0.3, 0.92]);
        d.corner_radius = 18.0;
        d.stroke = C_WHITE;
        d.stroke_width = 5.0;
        d
    }, (640.0, 620.0, -50.0), 21.26, 21.89);
    let _ = id;
    let id = b.text("S31 台詞", td("▶ つだ は ときめいている！", 54.0, C_WHITE), (640.0, 620.0, -60.0), 21.26, 21.89);
    if let LayerKind::Text(d) = &mut b.layer_mut(id).kind {
        d.stroke_width = 0.0;
        d.shadow_offset = [0.0, 0.0];
    }

    // ===== S32 21.89-22.46 MINAMI vertical type + strobe cutouts =====
    b.bg("S32 背景", C_GREEN, 21.89, 22.46);
    for (i, x) in [430.0, 850.0].iter().enumerate() {
        let id = b.image(&format!("S32 切り抜き{}", i + 1), man, (440.0, 680.0), (*x, 400.0, 0.0), 21.89, 22.46);
        set_scale(b.layer_mut(id), 95.0);
        b.fx(id, EffectKind::Threshold, &[0.5]);
        b.layer_mut(id).transform.opacity = keys(&[(21.89, 100.0), (22.05, 15.0), (22.13, 100.0), (22.29, 15.0), (22.37, 100.0), (22.46, 100.0)]);
    }
    let id = b.text("S32 MINAMI", td("MINAMI", 150.0, C_WHITE), (150.0, 360.0, -40.0), 21.89, 22.46);
    b.layer_mut(id).transform.rotation[2] = Property::new(90.0);
    punch(b.layer_mut(id), 21.89, 60.0, 100.0);

    // ===== S33 22.46-23.19 scope circular mask =====
    b.bg("S33 背景", C_BLACK, 22.46, 23.19);
    let id = b.image("S33 スコープ映像", corridor, (1280.0, 720.0), (640.0, 360.0, 0.0), 22.46, 23.19);
    {
        let l = b.layer_mut(id);
        set_scale(l, 120.0);
        set_pos_anim(l, 0, &[(22.46, 560.0), (23.19, 720.0)]);
        l.masks.push(Mask {
            id: { mask_seq += 1; mask_seq }, name: "スコープ".into(), mode: MaskMode::Add,
            shape: MaskShape::Ellipse { x: 330.0, y: 40.0, w: 620.0, h: 640.0 }, feather: 12.0, expansion: 0.0, keyframes: Vec::new(), vertex_feathers: Vec::new(), enabled: true,
        });
    }
    b.fx(id, EffectKind::Vignette, &[0.8, 0.62]);
    b.fx(id, EffectKind::ColorAdjust, &[0.0, 0.15, -0.5, 60.0]);
    // Crosshair.
    for (w, h) in [(700.0, 5.0), (5.0, 700.0)] {
        b.shape("S33 照準", shape(ShapeKind::Rect, w, h, [0.2, 1.0, 0.4, 0.8]), (640.0, 360.0, -30.0), 22.46, 23.19);
    }
    let id = b.shape("S33 スコープ円", shape(ShapeKind::Ellipse, 660.0, 660.0, [0.0, 0.0, 0.0, 0.0]), (640.0, 360.0, -30.0), 22.46, 23.19);
    if let LayerKind::Shape(d) = &mut b.layer_mut(id).kind {
        d.stroke = [0.2, 1.0, 0.4, 0.9];
        d.stroke_width = 5.0;
    }

    // ===== S34 23.19-23.92 WHO IS THE CULPRIT blocks slide =====
    b.bg("S34 背景", C_BLACK, 23.19, 23.92);
    for (i, word) in ["WHO", "IS THE", "CULPRIT?"].iter().enumerate() {
        let y = 170.0 + i as f64 * 190.0;
        let start = 23.19 + i as f64 * 0.16;
        let bar = b.shape(&format!("S34 帯{}", i + 1), shape(ShapeKind::Rect, 900.0, 150.0, [C_YELLOW, C_MAGENTA, C_CYAN][i]), (640.0, y, 0.0), start, 23.92);
        set_pos_anim(b.layer_mut(bar), 0, &[(start, -200.0), (start + 0.22, 640.0), (23.92, 640.0)]);
        let mut data = td(word, 118.0, C_BLACK);
        data.animator.enabled = true;
        data.animator.progress = keys(&[(start, 0.0), (start + 0.3, 100.0)]);
        data.animator.offset_x = -70.0;
        data.animator.offset_y = 0.0;
        let id = b.text(&format!("S34 {}", word), data, (640.0, y, -30.0), start, 23.92);
        set_pos_anim(b.layer_mut(id), 0, &[(start, -200.0), (start + 0.22, 640.0), (23.92, 640.0)]);
    }

    // ===== S35 23.92-24.62 twins + RISA RINA + polka dots =====
    let id = b.bg("S35 水玉地", [0.95, 0.9, 0.95, 1.0], 23.92, 24.62);
    b.fx(id, EffectKind::Halftone, &[26.0, 30.0]);
    let id = b.image("S35 双子", twins, (560.0, 620.0), (640.0, 370.0, 0.0), 23.92, 24.62);
    set_scale(b.layer_mut(id), 105.0);
    set_pos_anim(b.layer_mut(id), 1, &[(23.92, 520.0), (24.15, 350.0), (24.62, 370.0)]);
    let id = b.text("S35 RISA RINA", td("RISA RINA", 170.0, C_RED), (640.0, 620.0, -40.0), 23.92, 24.62);
    punch(b.layer_mut(id), 23.92, 50.0, 100.0);
    b.fx(id, EffectKind::RgbShift, &[8.0, 0.0]);

    // ===== S36 24.62-25.26 pixel RPG screen =====
    b.bg("S36 背景", C_BLACK, 24.62, 25.26);
    let id = b.image("S36 RPG画面", game, (640.0, 480.0), (640.0, 360.0, 0.0), 24.62, 25.26);
    {
        let l = b.layer_mut(id);
        l.transform.scale[0] = keys(&[(24.62, 150.0), (25.26, 175.0)]);
        l.transform.scale[1] = l.transform.scale[0].clone();
    }
    b.fx(id, EffectKind::Pixelate, &[7.0]);

    // ===== S37 25.26-25.89 movie poster, rect mask face, CAST =====
    b.image("S37 ビル背景", building, (1280.0, 720.0), (640.0, 360.0, 0.0), 25.26, 25.89);
    let id = b.image("S37 ポスター顔", face, (520.0, 520.0), (470.0, 340.0, -30.0), 25.26, 25.89);
    {
        let l = b.layer_mut(id);
        set_scale(l, 118.0);
        l.masks.push(Mask {
            id: { mask_seq += 1; mask_seq }, name: "ポスター枠".into(), mode: MaskMode::Add,
            shape: MaskShape::Rect { x: 60.0, y: 30.0, w: 400.0, h: 460.0 }, feather: 0.0, expansion: 0.0, keyframes: Vec::new(), vertex_feathers: Vec::new(), enabled: true,
        });
    }
    b.fx(id, EffectKind::Posterize, &[5.0]);
    let id = b.text("S37 題字", td("名探偵\n津田", 150.0, C_YELLOW), (930.0, 260.0, -40.0), 25.26, 25.89);
    punch(b.layer_mut(id), 25.26, 60.0, 100.0);
    let id = b.text("S37 CAST", td("CAST  TSUDA / MINAMI / RISA / RINA", 44.0, C_WHITE), (640.0, 665.0, -40.0), 25.26, 25.89);
    if let LayerKind::Text(d) = &mut b.layer_mut(id).kind {
        d.stroke_width = 3.0;
    }

    // ===== S38 25.89-26.56 hazard + huge kanji + hand + graffiti =====
    b.bg("S38 背景", C_YELLOW, 25.89, 26.56);
    for i in 0..7 {
        let id = b.shape(&format!("S38 ハザード{}", i + 1), shape(ShapeKind::Rect, 150.0, 900.0, C_BLACK),
            (60.0 + i as f64 * 200.0, 360.0, 0.0), 25.89, 26.56);
        b.layer_mut(id).transform.rotation[2] = Property::new(32.0);
    }
    let id = b.image("S38 落書き", graffiti, (900.0, 500.0), (640.0, 360.0, -20.0), 25.89, 26.56);
    set_scale(b.layer_mut(id), 140.0);
    b.layer_mut(id).blend = BlendMode::Multiply;
    let mut data = td("事件", 400.0, C_WHITE);
    data.animator.enabled = true;
    data.animator.progress = keys(&[(25.89, 0.0), (26.2, 100.0)]);
    data.animator.offset_y = -260.0;
    data.animator.scale_from = 40.0;
    let id = b.text("S38 巨大漢字", data, (560.0, 350.0, -40.0), 25.89, 26.56);
    b.layer_mut(id).transform.scale[0] = keys(&[(25.89, 100.0), (26.22, 118.0), (26.3, 100.0), (26.56, 112.0)]);
    b.layer_mut(id).transform.scale[1] = b.layer_mut(id).transform.scale[0].clone();
    let id = b.image("S38 手", hands, (700.0, 460.0), (1050.0, 500.0, -60.0), 25.89, 26.56);
    set_scale(b.layer_mut(id), 62.0);
    b.fx(id, EffectKind::Threshold, &[0.6]);

    // ===== S39 26.56-27.29 green balls + manga face + MEN =====
    b.bg("S39 背景", C_GREEN, 26.56, 27.29);
    let id = b.shape("S39 球パターン", shape(ShapeKind::Ellipse, 150.0, 150.0, [0.05, 0.55, 0.2, 1.0]), (640.0, 360.0, 0.0), 26.56, 27.29);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 7;
        l.repeater.count_y = 4;
        l.repeater.spacing_x = 190.0;
        l.repeater.spacing_y = 190.0;
    }
    let id = b.image("S39 漫画顔", face, (520.0, 520.0), (420.0, 370.0, -30.0), 26.56, 27.29);
    set_scale(b.layer_mut(id), 105.0);
    b.fx(id, EffectKind::Threshold, &[0.52]);
    for (i, col) in [C_RED, C_YELLOW, C_BLUE].iter().enumerate() {
        b.shape(&format!("S39 色枠{}", i + 1), shape(ShapeKind::Rect, 26.0, 720.0, *col),
            (660.0 + i as f64 * 34.0, 360.0, -20.0), 26.56, 27.29);
    }
    let id = b.text("S39 MEN", td("MEN", 330.0, C_WHITE), (900.0, 380.0, -50.0), 26.56, 27.29);
    b.layer_mut(id).transform.opacity = keys(&[(26.56, 100.0), (26.72, 0.0), (26.8, 100.0), (26.96, 0.0), (27.04, 100.0), (27.29, 100.0)]);
    b.fx(id, EffectKind::Invert, &[0.0]);

    // ===== S40 27.29-27.69 3D-ish heads + 5151s collage =====
    b.bg("S40 背景", C_MAGENTA, 27.29, 27.69);
    let id = b.image("S40 落書き", graffiti, (900.0, 500.0), (640.0, 360.0, 0.0), 27.29, 27.69);
    set_scale(b.layer_mut(id), 150.0);
    for (x, rot) in [(400.0, -12.0), (880.0, 12.0)] {
        let id = b.image("S40 頭部", face, (520.0, 520.0), (x, 360.0, -40.0), 27.29, 27.69);
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 105.0);
        l.transform.rotation[1] = keys(&[(27.29, rot * 3.0), (27.69, rot)]);
    }
    let id = b.text("S40 WEDNESDAY", td("WEDNESDAY", 120.0, C_YELLOW), (640.0, 110.0, -60.0), 27.29, 27.69);
    punch(b.layer_mut(id), 27.29, 50.0, 100.0);
    let id = b.text("S40 5151s", td("5151s", 110.0, C_WHITE), (640.0, 630.0, -60.0), 27.29, 27.69);
    b.fx(id, EffectKind::Glitch, &[0.5, 18.0, 12.0, 5.0]);

    // ===== S41 27.69-28.56 gold medal + WDT =====
    b.bg("S41 背景", [0.15, 0.05, 0.25, 1.0], 27.69, 28.56);
    let id = b.image("S41 花地", flower, (240.0, 240.0), (640.0, 360.0, 0.0), 27.69, 28.56);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 6;
        l.repeater.count_y = 4;
        l.repeater.spacing_x = 225.0;
        l.repeater.spacing_y = 200.0;
        l.transform.opacity = Property::new(45.0);
    }
    let matte = b.shape("S41 メダルマット", shape(ShapeKind::Ellipse, 300.0, 300.0, C_WHITE), (470.0, 390.0, 0.0), 27.69, 28.56);
    b.layer_mut(matte).visible = false;
    let id = b.image("S41 メダル内映像", building, (1280.0, 720.0), (470.0, 390.0, -30.0), 27.69, 28.56);
    set_scale(b.layer_mut(id), 55.0);
    b.layer_mut(id).track_matte = Some(TrackMatte { layer: matte, mode: TrackMatteMode::Luma, invert: false });
    let id = b.image("S41 メダル", medal, (420.0, 560.0), (470.0, 370.0, -50.0), 27.69, 28.56);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.transform.rotation[1] = keys(&[(27.69, -40.0), (28.56, 25.0)]);
        punch(l, 27.69, 70.0, 112.0);
    }
    b.fx(id, EffectKind::DropShadow, &[18.0, 22.0, 12.0, 0.6]);
    b.fx(id, EffectKind::Glow, &[20.0, 0.7, 0.5]);
    let id = b.text("S41 WDT", td("WDT", 260.0, [1.0, 0.8, 0.2, 1.0]), (950.0, 360.0, -60.0), 27.69, 28.56);
    punch(b.layer_mut(id), 27.69, 40.0, 100.0);
    let id = b.image("S41 ドットキャラ", pixel, (256.0, 256.0), (1130.0, 600.0, -70.0), 27.69, 28.56);
    set_scale(b.layer_mut(id), 62.0);
    b.fx(id, EffectKind::Pixelate, &[8.0]);

    // ===== S42 28.56-29.43 pixel man + flower pattern + pointing =====
    let id = b.image("S42 花柄地", flower, (240.0, 240.0), (640.0, 360.0, 0.0), 28.56, 29.43);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 6;
        l.repeater.count_y = 4;
        l.repeater.spacing_x = 220.0;
        l.repeater.spacing_y = 195.0;
        l.repeater.rotation_step = 8.0;
    }
    let id = b.image("S42 ドット人物", pixel, (256.0, 256.0), (380.0, 380.0, -30.0), 28.56, 29.43);
    set_scale(b.layer_mut(id), 190.0);
    b.fx(id, EffectKind::Pixelate, &[12.0]);
    let id = b.image("S42 指差し", man_red, (440.0, 680.0), (920.0, 400.0, -50.0), 28.56, 29.43);
    {
        let l = b.layer_mut(id);
        set_scale(l, 100.0);
        set_pos_anim(l, 0, &[(28.56, 1250.0), (28.85, 900.0), (29.43, 920.0)]);
    }
    b.fx(id, EffectKind::Posterize, &[4.0]);

    // ===== S43 29.43-30.16 speech bubble + pattern zoom =====
    let id = b.image("S43 人物パターン地", tile_face, (200.0, 200.0), (640.0, 360.0, 300.0), 29.43, 30.16);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.repeater.enabled = true;
        l.repeater.count_x = 7;
        l.repeater.count_y = 4;
        l.repeater.spacing_x = 205.0;
        l.repeater.spacing_y = 190.0;
        l.transform.scale[0] = keys(&[(29.43, 100.0), (30.16, 150.0)]);
        l.transform.scale[1] = l.transform.scale[0].clone();
    }
    b.fx(id, EffectKind::Duotone, &[0.0, 0.2, 0.5, 0.6, 0.95, 1.0]);
    let bubble = b.shape("S43 吹き出し", {
        let mut d = shape(ShapeKind::Ellipse, 780.0, 420.0, [0.35, 0.95, 0.4, 1.0]);
        d.stroke = C_BLACK;
        d.stroke_width = 10.0;
        d
    }, (640.0, 340.0, -40.0), 29.43, 30.16);
    punch(b.layer_mut(bubble), 29.43, 30.0, 100.0);
    let tail = b.shape("S43 吹き出し尻尾", shape(ShapeKind::Polygon, 170.0, 170.0, [0.35, 0.95, 0.4, 1.0]), (420.0, 580.0, -35.0), 29.43, 30.16);
    b.layer_mut(tail).transform.rotation[2] = Property::new(180.0);
    let id = b.text("S43 どうでも", td("どうでも", 210.0, C_MAGENTA), (0.0, 0.0, 0.0), 29.43, 30.16);
    {
        let l = b.layer_mut(id);
        l.parent = Some(bubble);
        l.transform.position = [Property::new(400.0), Property::new(220.0), Property::new(0.0)];
    }

    // ===== S44 30.16-30.66 green, man holding head, wavy text =====
    b.bg("S44 背景", C_GREEN, 30.16, 30.66);
    let id = b.image("S44 頭を抱える男性", man, (440.0, 680.0), (430.0, 410.0, 0.0), 30.16, 30.66);
    set_scale(b.layer_mut(id), 105.0);
    b.layer_mut(id).transform.rotation[2] = wiggle_keys(30.16, 30.66, 0.0, 6.0, 0.08);
    let id = b.text("S44 そんなん", td("そんなん", 230.0, C_WHITE), (880.0, 330.0, -40.0), 30.16, 30.66);
    b.fx(id, EffectKind::WaveWarp, &[26.0, 180.0, 2.5]);

    // ===== S45 30.66-31.26 wave pattern + stretched text =====
    b.bg("S45 背景", C_CYAN, 30.66, 31.26);
    let id = b.shape("S45 波パターン", shape(ShapeKind::Ellipse, 190.0, 95.0, C_BLUE), (640.0, 360.0, 0.0), 30.66, 31.26);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 7;
        l.repeater.count_y = 5;
        l.repeater.spacing_x = 200.0;
        l.repeater.spacing_y = 150.0;
        l.transform.opacity = Property::new(60.0);
    }
    b.fx(id, EffectKind::WaveWarp, &[18.0, 260.0, 1.5]);
    let id = b.text("S45 ええけど", td("ええけど", 250.0, C_MAGENTA), (640.0, 360.0, -40.0), 30.66, 31.26);
    {
        let l = b.layer_mut(id);
        l.transform.scale[1] = keys(&[(30.66, 80.0), (30.96, 230.0), (31.26, 150.0)]);
        l.transform.scale[0] = keys(&[(30.66, 110.0), (30.96, 82.0), (31.26, 95.0)]);
    }
    b.fx(id, EffectKind::WaveWarp, &[14.0, 200.0, 3.0]);

    // ===== S46 31.26-32.33 echo row reprise + small window =====
    b.bg("S46 背景", C_WHITE, 31.26, 32.33);
    let id = b.text("S46 エエケド", td("エエケド", 300.0, C_BLACK), (640.0, 240.0, 0.0), 31.26, 32.33);
    set_pos_anim(b.layer_mut(id), 0, &[(31.26, 560.0), (32.33, 720.0)]);
    let id = b.image("S46 横並び男性", man, (440.0, 680.0), (180.0, 470.0, -30.0), 31.26, 32.33);
    {
        let l = b.layer_mut(id);
        set_scale(l, 82.0);
        set_pos_anim(l, 0, &[(31.26, 170.0), (32.33, 1110.0)]);
        l.echo.enabled = true;
        l.echo.samples = 6;
        l.echo.delay_frames = 5.0;
        l.echo.decay = 0.85;
    }
    b.fx(id, EffectKind::Posterize, &[4.0]);
    let id = b.image("S46 小窓", monitor, (420.0, 320.0), (1080.0, 170.0, -50.0), 31.26, 32.33);
    set_scale(b.layer_mut(id), 62.0);

    // ===== S47 32.33-32.87 face collage fills frame, RGB outline =====
    b.bg("S47 背景", C_BLACK, 32.33, 32.87);
    let id = b.image("S47 顔敷き詰め", tile_face, (200.0, 200.0), (640.0, 360.0, 0.0), 32.33, 32.87);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.repeater.enabled = true;
        l.repeater.count_x = 7;
        l.repeater.count_y = 4;
        l.repeater.spacing_x = 200.0;
        l.repeater.spacing_y = 190.0;
        l.repeater.rotation_step = 6.0;
        l.transform.scale[0] = keys(&[(32.33, 100.0), (32.87, 145.0)]);
        l.transform.scale[1] = l.transform.scale[0].clone();
    }
    b.fx(id, EffectKind::RgbShift, &[12.0, 0.0]);
    b.fx(id, EffectKind::Posterize, &[4.0]);

    // ===== S48 32.87-33.73 glitch collapse -> logo assembles =====
    b.bg("S48 背景", C_CYAN, 32.87, 33.73);
    let id = b.base("S48 ロゴ", LayerKind::Comp { comp: logo_comp }, (480.0, 320.0), (640.0, 360.0, 0.0));
    let id = b.add(id, 32.87, 33.73);
    {
        let l = b.layer_mut(id);
        punch(l, 32.87, 130.0, 102.0);
    }
    b.fx_anim(id, EffectKind::Glitch, 0, &[(32.87, 0.9), (33.15, 0.45), (33.45, 0.15), (33.73, 0.0)]);
    b.fx(id, EffectKind::RgbShift, &[14.0, 0.0]);

    // ===== S49 33.73-35.70 logo hold, colour cycling, flashes =====
    for (i, col) in [C_CYAN, C_MAGENTA, C_YELLOW, C_GREEN].iter().enumerate() {
        let start = 33.73 + i as f64 * 0.49;
        b.bg(&format!("S49 背景{}", i + 1), *col, start, (start + 0.49).min(35.70));
    }
    let id = b.base("S49 ロゴ", LayerKind::Comp { comp: logo_comp }, (480.0, 320.0), (640.0, 360.0, 0.0));
    let id = b.add(id, 33.73, 35.70);
    {
        let l = b.layer_mut(id);
        set_scale(l, 102.0);
        // Time remap: hold/jump the precomp on the beat.
        l.time_remap_enabled = true;
        let mut pairs = Vec::new();
        let mut t = 33.73;
        let mut v = 0.0;
        while t < 35.7 {
            pairs.push((t, v));
            pairs.push((t + 0.3, v));
            t += 0.33;
            v += 10.0;
        }
        pairs.push((35.70, v));
        l.time_remap = keys(&pairs);
        for kf in &mut l.time_remap.keyframes {
            kf.interp = Interpolation::Hold;
        }
    }
    b.fx_anim(id, EffectKind::Glitch, 0, &[(33.73, 0.1), (34.4, 0.7), (34.55, 0.05), (35.1, 0.6), (35.7, 0.0)]);
    // 1-2 frame person flashes.
    for (i, start) in [34.05, 34.72, 35.38].iter().enumerate() {
        let id = b.image(&format!("S49 人物フラッシュ{}", i + 1), face, (520.0, 520.0),
            (300.0 + i as f64 * 340.0, 360.0, -60.0), *start, start + 0.07);
        set_scale(b.layer_mut(id), 120.0);
        b.fx(id, EffectKind::Invert, &[1.0]);
    }

    // ===== S50 35.70-42.74 logo pattern end card, slow zoom =====
    b.bg("S50 背景", [0.35, 0.75, 0.9, 1.0], 35.70, 42.74);
    let id = b.base("S50 ロゴ敷き詰め", LayerKind::Comp { comp: logo_comp }, (480.0, 320.0), (640.0, 360.0, 0.0));
    let id = b.add(id, 35.70, 42.74);
    {
        let l = b.layer_mut(id);
        set_scale(l, 44.0);
        l.repeater.enabled = true;
        l.repeater.count_x = 4;
        l.repeater.count_y = 3;
        l.repeater.spacing_x = 610.0;
        l.repeater.spacing_y = 440.0;
        l.transform.scale[0] = keys(&[(35.7, 44.0), (42.74, 57.0)]);
        l.transform.scale[1] = l.transform.scale[0].clone();
        set_pos_anim(l, 0, &[(35.7, 600.0), (42.74, 680.0)]);
    }
    let id = b.image("S50 サイケ落書き", graffiti, (900.0, 500.0), (640.0, 360.0, -30.0), 35.70, 42.74);
    {
        let l = b.layer_mut(id);
        set_scale(l, 155.0);
        l.blend = BlendMode::Screen;
        l.transform.opacity = Property::new(50.0);
        set_pos_anim(l, 0, &[(35.7, 560.0), (42.74, 720.0)]);
    }
    b.fx_anim(id, EffectKind::ColorAdjust, 3, &[(35.7, 0.0), (39.2, 120.0), (42.74, 240.0)]);
    // Phone-like rectangle that fades out early in the end card.
    let id = b.shape("S50 スマホ", {
        let mut d = shape(ShapeKind::Rect, 190.0, 380.0, C_BLACK);
        d.corner_radius = 28.0;
        d.stroke = [0.7, 0.7, 0.75, 1.0];
        d.stroke_width = 6.0;
        d
    }, (1050.0, 400.0, -40.0), 35.70, 37.5);
    b.layer_mut(id).transform.opacity = keys(&[(35.7, 100.0), (37.0, 100.0), (37.5, 0.0)]);
    let id = b.base("S50 スマホ内ロゴ", LayerKind::Comp { comp: logo_comp }, (480.0, 320.0), (1050.0, 400.0, -50.0));
    let id = b.add(id, 35.70, 37.5);
    set_scale(b.layer_mut(id), 19.0);
    b.layer_mut(id).transform.opacity = keys(&[(35.7, 100.0), (37.0, 100.0), (37.5, 0.0)]);

    // ===== Camera on null rig (moves only in 2.5D shots) =====
    let rig = b.null("カメラリグ", (640.0, 360.0, 0.0), 0.0, 42.74);
    {
        let l = b.layer_mut(rig);
        l.is_3d = true;
        l.transform.position[0] = keys(&[
            (0.0, 640.0), (2.17, 640.0), (2.55, 730.0), (2.9, 640.0),
            (6.51, 640.0), (7.4, 700.0), (9.14, 640.0),
            (11.11, 640.0), (12.2, 860.0), (13.3, 430.0), (14.61, 760.0), (15.58, 640.0),
            (27.29, 640.0), (27.69, 640.0), (42.74, 640.0),
        ]);
        l.transform.position[1] = keys(&[
            (0.0, 360.0), (2.17, 360.0), (2.55, 300.0), (2.9, 360.0),
            (11.11, 360.0), (12.2, 290.0), (13.3, 430.0), (14.61, 320.0), (15.58, 360.0),
            (42.74, 360.0),
        ]);
        ease(&mut l.transform.position[0], &[2, 6, 9, 10, 11]);
        ease(&mut l.transform.position[1], &[2, 5, 6, 7]);
    }
    let zoom = zoom_for_focal(35.0, W);
    let mut cam = Layer::new(b.project.alloc_id(), "カメラ".into(), LayerKind::Camera, &b.comp);
    cam.parent = Some(rig);
    cam.transform.position = [Property::new(0.0), Property::new(0.0), Property::new(-zoom)];
    cam.transform.anchor = [Property::new(0.0), Property::new(0.0), Property::new(0.0)];
    cam.in_frame = 0.0;
    cam.out_frame = DURATION_FRAMES as f64;
    if let Some(c) = &mut cam.camera {
        c.use_target = false;
        c.focal_mm = keys(&[
            (0.0, 35.0), (11.11, 35.0), (12.2, 24.0), (13.7, 42.0), (15.58, 35.0),
            (32.33, 35.0), (32.87, 62.0), (33.2, 35.0), (42.74, 35.0),
        ]);
        c.dof_enabled = true;
        c.focus_distance = Property::new(zoom);
        c.dof_strength = keys(&[
            (0.0, 0.0), (6.51, 0.0), (6.8, 1.1), (7.74, 0.6), (9.14, 0.0),
            (11.11, 0.0), (12.0, 0.8), (15.58, 0.0), (42.74, 0.0),
        ]);
    }
    b.layers.push(cam);

    // ===== Light for 2.5D sections =====
    let light = b.base("ライト", LayerKind::Light { intensity: 1.5, color: [1.0, 0.95, 0.9, 1.0] }, (0.0, 0.0), (320.0, 140.0, -800.0));
    let light = b.add(light, 0.0, 42.74);
    {
        let l = b.layer_mut(light);
        l.is_3d = true;
        set_pos_anim(l, 0, &[(0.0, 320.0), (11.11, 320.0), (13.3, 960.0), (15.58, 640.0), (42.74, 640.0)]);
    }

    // VHS scanlines over the whole piece (Gemini).
    let scan = b.shape("走査線", shape(ShapeKind::Rect, 1280.0, 3.0, [0.0, 0.0, 0.0, 0.16]), (640.0, 360.0, 0.0), 0.0, 42.74);
    {
        let l = b.layer_mut(scan);
        l.repeater.enabled = true;
        l.repeater.count_x = 1;
        l.repeater.count_y = 36;
        l.repeater.spacing_y = 20.0;
        l.motion_blur = false;
    }

    // ===== Adjustment: grain + vignette + transition glitch =====
    let adj = b.base("調整レイヤー", LayerKind::Adjustment, (640.0, 360.0), (640.0, 360.0, 0.0));
    let adj = b.add(adj, 0.0, 42.74);
    b.fx(adj, EffectKind::FilmGrain, &[0.055, 3.0]);
    b.fx(adj, EffectKind::Vignette, &[0.3, 0.85]);
    // Colour-invert flashes on selected cuts (Gemini: 色反転フラッシュ).
    b.fx_anim(adj, EffectKind::Invert, 0, &[
        (0.0, 0.0), (26.7, 0.0), (26.73, 1.0), (26.8, 0.0),
        (32.87, 0.0), (32.9, 1.0), (32.97, 0.0), (42.74, 0.0),
    ]);
    b.fx_anim(adj, EffectKind::Glitch, 0, &[
        (0.0, 0.0), (10.78, 0.0), (10.85, 0.7), (10.95, 0.0),
        (21.19, 0.0), (21.24, 0.6), (21.32, 0.0),
        (32.87, 0.0), (33.0, 0.55), (33.4, 0.0), (42.74, 0.0),
    ]);

    // ===== Audio (target track) =====
    let mut audio_layer = Layer::new(b.project.alloc_id(), "目標音声".into(), LayerKind::Audio { asset: b.assets.audio }, &b.comp);
    audio_layer.in_frame = 0.0;
    audio_layer.out_frame = DURATION_FRAMES as f64;
    b.layers.push(audio_layer);

    b.layers.reverse();
    let layer_count = b.layers.len();
    b.project.comp_mut(comp_id).unwrap().layers = b.layers;
    let problems = b.project.validate();
    if !problems.is_empty() {
        return Err(MediaError::Io(format!("再現プロジェクト検証エラー: {}", problems.join(", "))));
    }
    let project_path = dir.join("repro.kasane");
    kasane_core::io::save_project(&b.project, &project_path).map_err(|e| MediaError::Io(e.to_string()))?;
    eprintln!("repro: {layer_count} layers, {} markers", b.project.comp(comp_id).map(|c| c.markers.len()).unwrap_or(0));
    Ok((b.project, project_path))
}
