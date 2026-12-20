//! Layer effects operating on a layer-local frame.
//!
//! Blur/glow work in premultiplied space so transparent edges do
//! not bleed black. Colour effects skip fully transparent pixels.
//!
//! Neutral parameters (blur radius < 0.5, glow strength 0, RGB
//! shift 0, ...) are detected by [`is_neutral`] and skipped
//! entirely: keyframed effects sitting at their rest value cost
//! nothing, and callers can avoid cloning the source frame.

use crate::frame::Frame;
use kasane_core::{Effect, EffectKind};

/// True when the effect at time `t` would leave pixels unchanged
/// (or changed far below one 8-bit step), so it can be skipped.
pub fn is_neutral(effect: &Effect, t: f64) -> bool {
    if !effect.enabled {
        return true;
    }
    let p = |i: usize| effect.param_at(i, t);
    match effect.kind {
        EffectKind::GaussianBlur => p(0) < 0.5,
        EffectKind::Glow => p(1) <= 0.001,
        EffectKind::ColorAdjust => {
            p(0).abs() <= 0.0005
                && p(1).abs() <= 0.0005
                && p(2).abs() <= 0.0005
                && p(3).abs() <= 0.01
        }
        EffectKind::RgbShift => p(0).abs() <= 0.01 && p(1).abs() <= 0.01,
        // block = round(p) clamped to >= 1, so p < 1.5 is identity.
        EffectKind::Pixelate => p(0) < 1.5,
        EffectKind::Invert => p(0) <= 0.001,
        EffectKind::Sharpen => p(0) <= 0.001,
        EffectKind::Glitch => p(0) <= 0.001,
        EffectKind::WaveWarp => p(0).abs() <= 0.01,
        EffectKind::FilmGrain => p(0) <= 0.001,
        EffectKind::Vignette => p(0) <= 0.001,
        EffectKind::DropShadow => p(3) <= 0.001,
        EffectKind::Extrude => p(0) < 0.5 && p(6) <= 0.001,
        EffectKind::CornerPin => (0..8).all(|i| p(i).abs() <= 0.01),
        EffectKind::MeshWarp => (0..18).all(|i| p(i).abs() <= 0.01),
        EffectKind::FractalNoise => p(5) <= 0.001,
        EffectKind::TurbulentDisplace => p(0).abs() <= 0.01,
        EffectKind::FourColorGradient => p(12) <= 0.001,
        EffectKind::LensFlare => p(2) <= 0.001,
        // Pixel-wise a no-op: the renderer quantises the layer's
        // sample time instead (see renderer::posterized_time).
        EffectKind::PosterizeTime => true,
        EffectKind::AtmosphericFog => p(0) <= 0.001,
        // Cloth: before/at the start frame nothing has moved, and
        // with no wind, gravity or initial velocity there is no
        // force to move it (turbulence alone does not count).
        // t and the start parameter are layer-local frames.
        EffectKind::Cloth => {
            t <= p(10)
                || (p(0).abs() <= 0.001
                    && p(1).abs() <= 0.001
                    && p(2).abs() <= 0.001
                    && p(4).abs() <= 0.001
                    && p(14).abs() <= 0.001
                    && p(15).abs() <= 0.001
                    && p(16).abs() <= 0.001)
        }
        EffectKind::Posterize
        | EffectKind::Threshold
        | EffectKind::Duotone
        | EffectKind::Halftone
        | EffectKind::Kaleidoscope
        | EffectKind::ChromaKey
        | EffectKind::LumaKey
        | EffectKind::HueKey => false,
    }
}

/// Per-draw effect context (v0.10): cloth sim clock/phase and
/// a distance-adjusted haze amount override. `None` fog amount
/// uses the effect's authored 霞み量.
#[derive(Debug, Clone, Copy, Default)]
pub struct EffectContext {
    pub cloth: crate::cloth::ClothContext,
    pub fog_amount: Option<f64>,
}

pub fn apply_effect(frame: &mut Frame, effect: &Effect, t: f64) {
    apply_effect_padded(frame, effect, t, 0.0);
}

pub fn apply_effect_ctx(
    frame: &mut Frame,
    effect: &Effect,
    t: f64,
    pad: f64,
    ctx: EffectContext,
) {
    apply_effect_inner(frame, effect, t, pad, ctx);
}

/// Like [`apply_effect`], but the frame carries a transparent
/// border of `pad` px around the original layer rect (so spill /
/// outward displacement is not clipped at the layer bounds).
/// Coordinate-based effects (corner pin, mesh warp, generators)
/// anchor to the original rect, not the padded frame.
pub fn apply_effect_padded(frame: &mut Frame, effect: &Effect, t: f64, pad: f64) {
    apply_effect_inner(frame, effect, t, pad, EffectContext::default());
}

fn apply_effect_inner(
    frame: &mut Frame,
    effect: &Effect,
    t: f64,
    pad: f64,
    ctx: EffectContext,
) {
    let fog_override = match (effect.kind, ctx.fog_amount) {
        (EffectKind::AtmosphericFog, Some(a)) => Some(a),
        _ => None,
    };
    if fog_override.map(|a| a <= 0.001).unwrap_or(false) {
        return;
    }
    if fog_override.is_none() && is_neutral(effect, t) {
        return;
    }
    let p = |i: usize| effect.param_at(i, t);
    match effect.kind {
        EffectKind::GaussianBlur => blur(frame, p(0)),
        EffectKind::Glow => glow(frame, p(0), p(1), p(2)),
        EffectKind::ColorAdjust => color_adjust(frame, p(0), p(1), p(2), p(3)),
        EffectKind::Posterize => posterize(frame, p(0)),
        EffectKind::Threshold => threshold(frame, p(0)),
        EffectKind::Duotone => duotone(frame, [p(0), p(1), p(2)], [p(3), p(4), p(5)]),
        EffectKind::RgbShift => rgb_shift(frame, p(0), p(1)),
        EffectKind::Pixelate => pixelate(frame, p(0)),
        EffectKind::Invert => invert(frame, p(0)),
        EffectKind::Sharpen => sharpen(frame, p(0)),
        EffectKind::Halftone => halftone(frame, p(0), p(1)),
        EffectKind::Glitch => glitch(frame, p(0), p(1), p(2), p(3) + t.floor()),
        EffectKind::Kaleidoscope => kaleidoscope(frame, p(0), p(1)),
        EffectKind::WaveWarp => wave_warp(frame, p(0), p(1), p(2) * t),
        EffectKind::FilmGrain => film_grain(frame, p(0), p(1) + t.floor()),
        EffectKind::Vignette => vignette(frame, p(0), p(1)),
        EffectKind::DropShadow => drop_shadow(frame, p(0), p(1), p(2), p(3)),
        EffectKind::ChromaKey => chroma_key(frame, [p(0), p(1), p(2)], p(3), p(4), p(5)),
        EffectKind::LumaKey => luma_key(frame, p(0), p(1), p(2)),
        EffectKind::HueKey => hue_key(frame, p(0), p(1), p(2), p(3)),
        EffectKind::Extrude => extrude(frame, p(0), p(1), p(2), [p(3), p(4), p(5)], p(6), p(7)),
        EffectKind::CornerPin => corner_pin(frame, [p(0), p(1), p(2), p(3), p(4), p(5), p(6), p(7)], pad),
        EffectKind::MeshWarp => {
            let mut pts = [0.0; 18];
            for (i, v) in pts.iter_mut().enumerate() { *v = p(i); }
            mesh_warp(frame, &pts, pad)
        }
        EffectKind::FractalNoise => fractal_noise(frame, p(0), p(1), p(2), p(3), p(4), p(5), pad),
        EffectKind::TurbulentDisplace => turbulent_displace(frame, p(0), p(1), p(2), p(3), pad),
        EffectKind::FourColorGradient => four_color_gradient(
            frame,
            [
                [p(0), p(1), p(2)],
                [p(3), p(4), p(5)],
                [p(6), p(7), p(8)],
                [p(9), p(10), p(11)],
            ],
            p(12),
            pad,
        ),
        EffectKind::LensFlare => lens_flare(frame, p(0), p(1), p(2), p(3), pad),
        // Handled by the renderer (sample-time quantisation).
        EffectKind::PosterizeTime => {}
        EffectKind::Cloth => crate::cloth::apply_cloth_ctx(frame, effect, t, pad, ctx.cloth),
        EffectKind::AtmosphericFog => {
            atmospheric_fog(frame, fog_override.unwrap_or_else(|| p(0)), [p(1), p(2), p(3)], p(4))
        }
    }
}

/// Separable blur: three box passes approximate a Gaussian well.
pub fn blur(frame: &mut Frame, radius: f64) {
    if radius < 0.5 || frame.width == 0 || frame.height == 0 {
        return;
    }
    let r = radius.round().max(1.0) as i64;
    let (w, h) = (frame.width as usize, frame.height as usize);
    // One scratch buffer, ping-ponged between the horizontal and
    // vertical passes (the old code cloned the whole frame for
    // every one of the six passes). Premultiplying is fused into
    // the first pass and un-premultiplying into the last, saving
    // two more full-frame passes.
    let mut scratch = vec![0.0f32; frame.px.len()];
    box_blur_h::<true>(&frame.px, &mut scratch, w, h, r);
    box_blur_v::<false>(&scratch, &mut frame.px, w, h, r);
    box_blur_h::<false>(&frame.px, &mut scratch, w, h, r);
    box_blur_v::<false>(&scratch, &mut frame.px, w, h, r);
    box_blur_h::<false>(&frame.px, &mut scratch, w, h, r);
    box_blur_v::<true>(&scratch, &mut frame.px, w, h, r);
}

/// Sliding-window horizontal box blur: O(w*h) regardless of radius.
/// Outside the image counts as transparent, divisor stays constant.
fn box_blur_h<const PREMUL: bool>(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: i64) {
    let count = (2 * radius + 1) as f32;
    let inv_count = 1.0 / count;
    let stride = w * 4;
    for y in 0..h {
        let srow = &src[y * stride..(y + 1) * stride];
        let drow = &mut dst[y * stride..(y + 1) * stride];
        let mut acc = [0.0f32; 4];
        let hi = (radius.min(w as i64 - 1)).max(0) as usize;
        for x in 0..=hi {
            let j = x * 4;
            if PREMUL {
                let a = srow[j + 3];
                acc[0] += srow[j] * a;
                acc[1] += srow[j + 1] * a;
                acc[2] += srow[j + 2] * a;
                acc[3] += a;
            } else {
                acc[0] += srow[j];
                acc[1] += srow[j + 1];
                acc[2] += srow[j + 2];
                acc[3] += srow[j + 3];
            }
        }
        for x in 0..w {
            let j = x * 4;
            drow[j] = acc[0] * inv_count;
            drow[j + 1] = acc[1] * inv_count;
            drow[j + 2] = acc[2] * inv_count;
            drow[j + 3] = acc[3] * inv_count;
            let out_x = x as i64 - radius;
            if out_x >= 0 {
                let k = out_x as usize * 4;
                if PREMUL {
                    let a = srow[k + 3];
                    acc[0] -= srow[k] * a;
                    acc[1] -= srow[k + 1] * a;
                    acc[2] -= srow[k + 2] * a;
                    acc[3] -= a;
                } else {
                    acc[0] -= srow[k];
                    acc[1] -= srow[k + 1];
                    acc[2] -= srow[k + 2];
                    acc[3] -= srow[k + 3];
                }
            }
            let in_x = x as i64 + radius + 1;
            if in_x < w as i64 {
                let k = in_x as usize * 4;
                if PREMUL {
                    let a = srow[k + 3];
                    acc[0] += srow[k] * a;
                    acc[1] += srow[k + 1] * a;
                    acc[2] += srow[k + 2] * a;
                    acc[3] += a;
                } else {
                    acc[0] += srow[k];
                    acc[1] += srow[k + 1];
                    acc[2] += srow[k + 2];
                    acc[3] += srow[k + 3];
                }
            }
        }
    }
}

/// Vertical box blur with one accumulator per column, processed
/// row by row so both reads and writes stay sequential.
fn box_blur_v<const UNPREMUL: bool>(src: &[f32], dst: &mut [f32], w: usize, h: usize, radius: i64) {
    let count = (2 * radius + 1) as f32;
    let inv_count = 1.0 / count;
    let stride = w * 4;
    let mut acc = vec![0.0f32; stride];
    let hi = (radius.min(h as i64 - 1)).max(0) as usize;
    for y in 0..=hi {
        let srow = &src[y * stride..(y + 1) * stride];
        for (a, s) in acc.iter_mut().zip(srow.iter()) {
            *a += s;
        }
    }
    for y in 0..h {
        let drow = &mut dst[y * stride..(y + 1) * stride];
        if UNPREMUL {
            for (d, a) in drow.chunks_exact_mut(4).zip(acc.chunks_exact(4)) {
                let pa = a[3] * inv_count;
                if pa > 1e-6 {
                    let inv = inv_count / pa;
                    d[0] = a[0] * inv;
                    d[1] = a[1] * inv;
                    d[2] = a[2] * inv;
                } else {
                    d[0] = 0.0;
                    d[1] = 0.0;
                    d[2] = 0.0;
                }
                d[3] = pa;
            }
        } else {
            for (d, a) in drow.iter_mut().zip(acc.iter()) {
                *d = a * inv_count;
            }
        }
        let out_y = y as i64 - radius;
        if out_y >= 0 {
            let srow = &src[out_y as usize * stride..(out_y as usize + 1) * stride];
            for (a, s) in acc.iter_mut().zip(srow.iter()) {
                *a -= s;
            }
        }
        let in_y = y as i64 + radius + 1;
        if in_y < h as i64 {
            let srow = &src[in_y as usize * stride..(in_y as usize + 1) * stride];
            for (a, s) in acc.iter_mut().zip(srow.iter()) {
                *a += s;
            }
        }
    }
}

fn glow(frame: &mut Frame, radius: f64, strength: f64, threshold: f64) {
    if strength <= 0.001 {
        return;
    }
    let thr = threshold as f32;
    let inv_range = 1.0 / (1.0 - thr).max(1e-6);
    let mut halo = Frame::new(frame.width, frame.height);
    for (dst, c) in halo.px.chunks_exact_mut(4).zip(frame.px.chunks_exact(4)) {
        let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let keep = ((lum - thr) * inv_range).clamp(0.0, 1.0);
        dst[0] = c[0] * keep;
        dst[1] = c[1] * keep;
        dst[2] = c[2] * keep;
        dst[3] = c[3] * keep;
    }
    blur(&mut halo, radius);
    // Screen the halo over the original.
    let strength = strength as f32;
    for (dst, src) in frame.px.chunks_exact_mut(4).zip(halo.px.chunks_exact(4)) {
        let a = (src[3] * strength).clamp(0.0, 1.0);
        for c in 0..3 {
            let s = (src[c] * strength).clamp(0.0, 1.0);
            dst[c] = 1.0 - (1.0 - dst[c]) * (1.0 - s * a);
        }
        dst[3] = dst[3] + a * (1.0 - dst[3]);
    }
}

fn color_adjust(frame: &mut Frame, brightness: f64, contrast: f64, saturation: f64, hue_deg: f64) {
    if hue_deg.abs() <= 0.01 && saturation.abs() <= 0.001 {
        // Brightness/contrast only: plain f32 pass, no HSL.
        let b = brightness as f32;
        let k = (1.0 + contrast) as f32;
        for c in frame.px.chunks_exact_mut(4) {
            if c[3] <= 0.0 {
                continue;
            }
            for i in 0..3 {
                c[i] = ((c[i] + b - 0.5) * k + 0.5).clamp(0.0, 1.0);
            }
        }
        return;
    }
    for c in frame.px.chunks_exact_mut(4) {
        if c[3] <= 0.0 {
            continue;
        }
        let rgb = [c[0] as f64, c[1] as f64, c[2] as f64];
        let (h, s, l) = rgb_to_hsl(rgb);
        let h = (h + hue_deg / 360.0).rem_euclid(1.0);
        let s = (s * (1.0 + saturation)).clamp(0.0, 1.0);
        let rgb = hsl_to_rgb(h, s, l);
        for i in 0..3 {
            let mut v = rgb[i] + brightness;
            v = (v - 0.5) * (1.0 + contrast) + 0.5;
            c[i] = v.clamp(0.0, 1.0) as f32;
        }
    }
}

fn posterize(frame: &mut Frame, levels: f64) {
    let levels = levels.round().clamp(2.0, 64.0) as f32;
    let scale = levels - 1.0;
    let inv = 1.0 / scale;
    for c in frame.px.chunks_exact_mut(4) {
        if c[3] <= 0.0 {
            continue;
        }
        for i in 0..3 {
            c[i] = (c[i] * scale).round() * inv;
        }
    }
}

#[inline]
fn luminance(c: &[f32]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn threshold(frame: &mut Frame, level: f64) {
    let level = level as f32;
    for c in frame.px.chunks_exact_mut(4) {
        if c[3] <= 0.0 {
            continue;
        }
        let v = if luminance(c) >= level { 1.0 } else { 0.0 };
        c[0] = v;
        c[1] = v;
        c[2] = v;
    }
}

fn duotone(frame: &mut Frame, dark: [f64; 3], light: [f64; 3]) {
    let dark = [dark[0] as f32, dark[1] as f32, dark[2] as f32];
    let diff = [
        (light[0] - dark[0] as f64) as f32,
        (light[1] - dark[1] as f64) as f32,
        (light[2] - dark[2] as f64) as f32,
    ];
    for c in frame.px.chunks_exact_mut(4) {
        if c[3] <= 0.0 {
            continue;
        }
        let l = luminance(c);
        for i in 0..3 {
            c[i] = dark[i] + diff[i] * l;
        }
    }
}

fn rgb_shift(frame: &mut Frame, dx: f64, dy: f64) {
    if dx.abs() <= 0.01 && dy.abs() <= 0.01 {
        return;
    }
    let src = frame.clone();
    let (dx, dy) = (dx as f32, dy as f32);
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let row = (y as usize) * stride;
        for x in 0..frame.width {
            let r = src.sample_f32(x as f32 - dx, y as f32 - dy);
            let b = src.sample_f32(x as f32 + dx, y as f32 + dy);
            let i = row + (x * 4) as usize;
            let g = src.px[i + 1];
            let a = src.px[i + 3].max(r[3]).max(b[3]);
            frame.px[i] = r[0];
            frame.px[i + 1] = g;
            frame.px[i + 2] = b[2];
            frame.px[i + 3] = a;
        }
    }
}

fn pixelate(frame: &mut Frame, block: f64) {
    let block = block.round().max(1.0) as u32;
    if block <= 1 {
        return;
    }
    let src = frame.clone();
    let stride = (frame.width * 4) as usize;
    let mut by = 0;
    while by < frame.height {
        let cy = (by + block / 2).min(frame.height - 1);
        let y_end = (by + block).min(frame.height);
        let mut bx = 0;
        while bx < frame.width {
            let cx = (bx + block / 2).min(frame.width - 1);
            let p = src.pixel(cx, cy);
            let x_end = (bx + block).min(frame.width);
            for y in by..y_end {
                let row = (y as usize) * stride;
                for x in bx..x_end {
                    let i = row + (x * 4) as usize;
                    frame.px[i..i + 4].copy_from_slice(&p);
                }
            }
            bx += block;
        }
        by += block;
    }
}

fn invert(frame: &mut Frame, amount: f64) {
    let a = amount.clamp(0.0, 1.0) as f32;
    if a <= 0.001 {
        return;
    }
    for c in frame.px.chunks_exact_mut(4) {
        if c[3] <= 0.0 {
            continue;
        }
        for i in 0..3 {
            c[i] = c[i] * (1.0 - a) + (1.0 - c[i]) * a;
        }
    }
}

fn sharpen(frame: &mut Frame, amount: f64) {
    if amount <= 0.001 {
        return;
    }
    let mut blurred = frame.clone();
    blur(&mut blurred, 1.5);
    let a = amount as f32;
    for (dst, src) in frame.px.chunks_exact_mut(4).zip(blurred.px.chunks_exact(4)) {
        if dst[3] <= 0.0 {
            continue;
        }
        for i in 0..3 {
            dst[i] = (dst[i] + (dst[i] - src[i]) * a).clamp(0.0, 1.0);
        }
    }
}

fn rgb_to_hsl(rgb: [f64; 3]) -> (f64, f64, f64) {
    let max = rgb[0].max(rgb[1]).max(rgb[2]);
    let min = rgb[0].min(rgb[1]).min(rgb[2]);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-9 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == rgb[0] {
        ((rgb[1] - rgb[2]) / d).rem_euclid(6.0)
    } else if max == rgb[1] {
        (rgb[2] - rgb[0]) / d + 2.0
    } else {
        (rgb[0] - rgb[1]) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [f64; 3] {
    if s < 1e-9 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |mut t: f64| {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0)]
}

fn hash2(x: i64, y: i64, seed: i64) -> f32 {
    let mut h = (x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263) ^ seed.wrapping_mul(974634211)) as u32;
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

fn halftone(frame: &mut Frame, cell: f64, angle_deg: f64) {
    let cell = cell.max(3.0);
    let (sin, cos) = angle_deg.to_radians().sin_cos();
    let src = frame.clone();
    let stride = (frame.width * 4) as usize;
    // Consecutive pixels usually share a halftone cell; cache the
    // cell-centre sample (radius) for the last cell seen.
    let mut last_cell = (i64::MIN, i64::MIN);
    let mut last_radius = 0.0f64;
    for y in 0..frame.height {
        let row = (y as usize) * stride;
        for x in 0..frame.width {
            let i = row + (x * 4) as usize;
            let base = [src.px[i], src.px[i + 1], src.px[i + 2], src.px[i + 3]];
            if base[3] <= 0.0 {
                continue;
            }
            let rx = x as f64 * cos - y as f64 * sin;
            let ry = x as f64 * sin + y as f64 * cos;
            let cell_x = (rx / cell).floor();
            let cell_y = (ry / cell).floor();
            let cx = cell_x * cell + cell / 2.0;
            let cy = cell_y * cell + cell / 2.0;
            let dist2 = (rx - cx) * (rx - cx) + (ry - cy) * (ry - cy);
            let key = (cell_x as i64, cell_y as i64);
            let radius = if key == last_cell {
                last_radius
            } else {
                // Sample luminance at cell centre (unrotate).
                let sx = cx * cos + cy * sin;
                let sy = -cx * sin + cy * cos;
                let c = src.sample_f32(sx as f32, sy as f32);
                let lum = luminance(&c) as f64;
                let r = (1.0 - lum).sqrt() * cell * 0.62;
                last_cell = key;
                last_radius = r;
                r
            };
            let ink = if dist2 <= radius * radius { 0.0f32 } else { 1.0f32 };
            // Keep hue direction: dark dots take a darkened version.
            for ch in 0..3 {
                frame.px[i + ch] = base[ch] * ink + base[ch] * 0.08 * (1.0 - ink);
            }
            frame.px[i + 3] = base[3];
        }
    }
}

fn glitch(frame: &mut Frame, amount: f64, slice_h: f64, rgb: f64, seed: f64) {
    if amount <= 0.001 {
        return;
    }
    let src = frame.clone();
    let slice_h = slice_h.max(2.0) as i64;
    let seed_i = seed as i64;
    let stride = (frame.width * 4) as usize;
    let rgb_off = (rgb * amount) as f32;
    for y in 0..frame.height {
        let slice = y as i64 / slice_h;
        let r = hash2(slice, 7, seed_i);
        let shift = if r < amount as f32 {
            ((hash2(slice, 13, seed_i) - 0.5) * 2.0 * amount as f32 * frame.width as f32 * 0.22) as f64
        } else {
            0.0
        } as f32;
        let row = (y as usize) * stride;
        for x in 0..frame.width {
            let sx = x as f32 - shift;
            let g = src.sample_f32(sx, y as f32);
            let rr = src.sample_f32(sx - rgb_off, y as f32);
            let bb = src.sample_f32(sx + rgb_off, y as f32);
            let i = row + (x * 4) as usize;
            frame.px[i] = rr[0];
            frame.px[i + 1] = g[1];
            frame.px[i + 2] = bb[2];
            frame.px[i + 3] = g[3].max(rr[3]).max(bb[3]);
        }
    }
    // Occasional bright scanline bands.
    for y in 0..frame.height {
        if hash2(y as i64, 29, seed_i) > 0.985 {
            let row = (y as usize) * stride;
            let add = 0.35 * amount as f32;
            for chunk in frame.px[row..row + stride].chunks_exact_mut(4) {
                for c in 0..3 {
                    chunk[c] = (chunk[c] + add).min(1.0);
                }
            }
        }
    }
}

fn kaleidoscope(frame: &mut Frame, segments: f64, rotation_deg: f64) {
    let seg = segments.round().clamp(2.0, 32.0);
    let src = frame.clone();
    let (cx, cy) = (frame.width as f64 / 2.0, frame.height as f64 / 2.0);
    let wedge = std::f64::consts::TAU / seg;
    let rot = rotation_deg.to_radians();
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let row = (y as usize) * stride;
        let dy = y as f64 - cy;
        for x in 0..frame.width {
            let dx = x as f64 - cx;
            let r = (dx * dx + dy * dy).sqrt();
            let mut a = dy.atan2(dx) - rot;
            a = a.rem_euclid(wedge);
            if a > wedge / 2.0 {
                a = wedge - a;
            }
            let (sin, cos) = (a + rot).sin_cos();
            let sx = cx + r * cos;
            let sy = cy + r * sin;
            let p = src.sample_f32(sx as f32, sy as f32);
            let i = row + (x * 4) as usize;
            frame.px[i..i + 4].copy_from_slice(&p);
        }
    }
}

fn wave_warp(frame: &mut Frame, amplitude: f64, wavelength: f64, phase_frames: f64) {
    if amplitude.abs() <= 0.01 {
        return;
    }
    let src = frame.clone();
    let wl = wavelength.max(10.0);
    // The x offset depends only on y and the y offset only on x:
    // precompute both instead of two trig calls per pixel.
    let off_x: Vec<f32> = (0..frame.height)
        .map(|y| {
            (amplitude * ((y as f64 / wl) * std::f64::consts::TAU + phase_frames * 0.35).sin())
                as f32
        })
        .collect();
    let off_y: Vec<f32> = (0..frame.width)
        .map(|x| {
            (amplitude * 0.35
                * ((x as f64 / wl) * std::f64::consts::TAU + phase_frames * 0.27).cos())
                as f32
        })
        .collect();
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let row = (y as usize) * stride;
        let ox = off_x[y as usize];
        for x in 0..frame.width {
            let p = src.sample_f32(x as f32 + ox, y as f32 + off_y[x as usize]);
            let i = row + (x * 4) as usize;
            frame.px[i..i + 4].copy_from_slice(&p);
        }
    }
}

fn film_grain(frame: &mut Frame, amount: f64, seed: f64) {
    if amount <= 0.001 {
        return;
    }
    let seed_i = seed as i64;
    let amount = amount as f32;
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let row = &mut frame.px[(y as usize) * stride..(y as usize + 1) * stride];
        for (x, c) in row.chunks_exact_mut(4).enumerate() {
            if c[3] <= 0.0 {
                continue;
            }
            let n = (hash2(x as i64, y as i64, seed_i) - 0.5) * 2.0 * amount;
            for ch in 0..3 {
                c[ch] = (c[ch] + n).clamp(0.0, 1.0);
            }
        }
    }
}

fn vignette(frame: &mut Frame, amount: f64, radius: f64) {
    if amount <= 0.001 {
        return;
    }
    let (cx, cy) = (frame.width as f32 / 2.0, frame.height as f32 / 2.0);
    let max_d = (cx * cx + cy * cy).sqrt();
    // d = sqrt(dx^2+dy^2) / (max_d * radius); fold the constants.
    let inv = 1.0 / (max_d * radius.max(0.05) as f32);
    let amount = amount as f32;
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let dy = y as f32 - cy;
        let dy2 = dy * dy;
        let row = &mut frame.px[(y as usize) * stride..(y as usize + 1) * stride];
        for (x, c) in row.chunks_exact_mut(4).enumerate() {
            if c[3] <= 0.0 {
                continue;
            }
            let dx = x as f32 - cx;
            let d = (dx * dx + dy2).sqrt() * inv;
            let t = ((d - 0.55).max(0.0) / 0.45).clamp(0.0, 1.0);
            let f = 1.0 - amount * t * t;
            for ch in 0..3 {
                c[ch] *= f;
            }
        }
    }
}

fn drop_shadow(frame: &mut Frame, dx: f64, dy: f64, blur_radius: f64, opacity: f64) {
    if opacity <= 0.001 {
        return;
    }
    let mut shadow = Frame::new(frame.width, frame.height);
    let (dx, dy) = (dx as f32, dy as f32);
    let opacity = opacity as f32;
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let row = (y as usize) * stride;
        for x in 0..frame.width {
            let s = frame.sample_f32(x as f32 - dx, y as f32 - dy);
            shadow.px[row + (x * 4) as usize + 3] = s[3] * opacity;
        }
    }
    blur(&mut shadow, blur_radius);
    for (dst, src) in frame.px.chunks_exact_mut(4).zip(shadow.px.chunks_exact(4)) {
        let sa = src[3];
        let out_a = dst[3] + sa * (1.0 - dst[3]);
        if out_a > 1e-6 {
            for c in 0..3 {
                dst[c] = (dst[c] * dst[3] + src[c] * sa * (1.0 - dst[3])) / out_a;
            }
            dst[3] = out_a;
        }
    }
}


// ---------- keying ----------

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    if (edge1 - edge0).abs() < 1e-9 {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let u = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Chroma key: alpha from colour distance to the key colour,
/// with spill suppression toward the pixel's own luminance.
fn chroma_key(frame: &mut Frame, key: [f64; 3], tolerance: f64, softness: f64, spill: f64) {
    let tol = tolerance.max(0.0);
    let soft = softness.max(0.001);
    for c in frame.px.chunks_exact_mut(4) {
        if c[3] <= 0.001 { continue; }
        let d = ((c[0] as f64 - key[0]).powi(2)
            + (c[1] as f64 - key[1]).powi(2)
            + (c[2] as f64 - key[2]).powi(2))
        .sqrt();
        let keep = smoothstep(tol, tol + soft, d);
        // Spill: pull the key-dominant channel down toward the
        // average of the other two, scaled by how key-like it is.
        let keyness = (1.0 - keep) * spill.clamp(0.0, 1.0);
        if keyness > 0.001 {
            let dom = if key[0] >= key[1] && key[0] >= key[2] { 0 }
                else if key[1] >= key[2] { 1 } else { 2 };
            let others = (c[(dom + 1) % 3] + c[(dom + 2) % 3]) / 2.0;
            if c[dom] > others {
                c[dom] -= (c[dom] - others) * keyness as f32;
            }
        }
        c[3] *= keep as f32;
    }
}

fn luma_key(frame: &mut Frame, threshold_v: f64, softness: f64, invert: f64) {
    let soft = softness.max(0.001);
    for c in frame.px.chunks_exact_mut(4) {
        if c[3] <= 0.001 { continue; }
        let l = luminance(c) as f64;
        let mut keep = smoothstep(threshold_v, threshold_v + soft, l);
        if invert > 0.5 { keep = 1.0 - keep; }
        c[3] *= keep as f32;
    }
}

/// Colour-range key by hue (degrees), with saturation gating so
/// greys are not keyed, plus spill suppression.
fn hue_key(frame: &mut Frame, hue: f64, range: f64, softness: f64, spill: f64) {
    for c in frame.px.chunks_exact_mut(4) {
        if c[3] <= 0.001 { continue; }
        let (h, s, _l) = rgb_to_hsl([c[0] as f64, c[1] as f64, c[2] as f64]);
        let mut dh = (h * 360.0 - hue).abs() % 360.0;
        if dh > 180.0 { dh = 360.0 - dh; }
        let in_range = 1.0 - smoothstep(range, range + softness.max(0.001), dh);
        let keyness = in_range * smoothstep(0.08, 0.3, s);
        if keyness > 0.001 && spill > 0.001 {
            // Desaturate the keyed fringe toward luminance.
            let l = luminance(c);
            let k = (keyness * spill.clamp(0.0, 1.0)) as f32;
            for i in 0..3 { c[i] += (l - c[i]) * k; }
        }
        c[3] *= (1.0 - keyness) as f32;
    }
}

// ---------- extrude / metallic emboss ----------

/// Pseudo-3D extrusion: offset silhouette copies behind the
/// front face in a side colour with a depth gradient, a bevel
/// highlight on the front edge, and an optional metallic
/// vertical-gradient treatment of the front face.
fn extrude(frame: &mut Frame, depth: f64, angle_deg: f64, bevel: f64, side: [f64; 3], metallic: f64, highlight: f64) {
    let src = frame.clone();
    let (w, h) = (frame.width as i64, frame.height as i64);
    let a = angle_deg.to_radians();
    let (dx, dy) = (a.cos(), a.sin());
    let steps = depth.round().clamp(0.0, 200.0) as i64;
    // Side copies, farthest first.
    for s in (1..=steps).rev() {
        let ox = (dx * s as f64).round() as i64;
        let oy = (dy * s as f64).round() as i64;
        let shade = 1.0 - 0.55 * (s as f64 / steps.max(1) as f64);
        // Metallic side: brightness band across the depth.
        let band = if metallic > 0.001 {
            0.75 + 0.5 * ((s as f64 / steps.max(1) as f64) * std::f64::consts::PI).sin()
        } else { 1.0 };
        for y in 0..h {
            for x in 0..w {
                let sx = x - ox;
                let sy = y - oy;
                if sx < 0 || sy < 0 || sx >= w || sy >= h { continue; }
                let si = ((sy * w + sx) * 4) as usize;
                let sa = src.px[si + 3];
                if sa <= 0.001 { continue; }
                let di = ((y * w + x) * 4) as usize;
                let k = shade * band;
                let col = [
                    (side[0] * k).clamp(0.0, 1.0) as f32,
                    (side[1] * k).clamp(0.0, 1.0) as f32,
                    (side[2] * k).clamp(0.0, 1.0) as f32,
                ];
                let da = frame.px[di + 3];
                let out_a = sa + da * (1.0 - sa);
                if out_a > 1e-6 {
                    for i in 0..3 {
                        frame.px[di + i] = (col[i] * sa + frame.px[di + i] * da * (1.0 - sa)) / out_a;
                    }
                    frame.px[di + 3] = out_a;
                }
            }
        }
    }
    // Front face (with metallic gradient + bevel highlight).
    for y in 0..h {
        let v = if h > 1 { y as f64 / (h - 1) as f64 } else { 0.0 };
        // Classic chrome ramp: dark-light-dark-light.
        let ramp = 0.55 + 0.75 * (v * std::f64::consts::TAU).sin().abs();
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let sa = src.px[i + 3];
            if sa <= 0.001 { continue; }
            let mut col = [src.px[i], src.px[i + 1], src.px[i + 2]];
            if metallic > 0.001 {
                let l = luminance(&src.px[i..i + 4]);
                for c in col.iter_mut() {
                    let metal = (l * ramp as f32).clamp(0.0, 1.0);
                    *c = *c * (1.0 - metallic as f32) + metal * metallic as f32;
                }
            }
            if bevel > 0.001 {
                // Edge = alpha drops toward the light direction.
                let nx = x - dx.round() as i64 * 2;
                let ny = y - dy.round() as i64 * 2;
                let na = if nx < 0 || ny < 0 || nx >= w || ny >= h { 0.0 }
                    else { src.px[((ny * w + nx) * 4) as usize + 3] };
                let edge = (sa - na).clamp(0.0, 1.0) as f64;
                let add = (edge * bevel * highlight) as f32;
                for c in col.iter_mut() { *c = (*c + add).clamp(0.0, 1.0); }
            }
            let da = frame.px[i + 3];
            let out_a = sa + da * (1.0 - sa);
            if out_a > 1e-6 {
                for c in 0..3 {
                    frame.px[i + c] = (col[c] * sa + frame.px[i + c] * da * (1.0 - sa)) / out_a;
                }
                frame.px[i + 3] = out_a;
            }
        }
    }
}

// ---------- corner pin / mesh warp ----------

/// Projective warp: destination corners are the source corners
/// plus per-corner offsets (px). Inverse-mapped per pixel.
/// `pad` is a transparent border around the original layer rect:
/// corners anchor to that rect, so outward offsets draw into the
/// padding instead of being clipped at the layer bounds.
fn corner_pin(frame: &mut Frame, off: [f64; 8], pad: f64) {
    let (w, h) = (frame.width as f64 - pad * 2.0, frame.height as f64 - pad * 2.0);
    if w < 2.0 || h < 2.0 { return; }
    let dst = [
        (pad + off[0], pad + off[1]),
        (pad + w + off[2], pad + off[3]),
        (pad + w + off[4], pad + h + off[5]),
        (pad + off[6], pad + h + off[7]),
    ];
    // Solve homography dst -> unit square via 8x8 linear system.
    let unit = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let mut a = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = dst[i];
        let (u, v) = unit[i];
        a[i * 2] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[i * 2 + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    let Some(m) = solve8(a) else { return };
    let src = frame.clone();
    for y in 0..frame.height {
        for x in 0..frame.width {
            let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
            let den = m[6] * fx + m[7] * fy + 1.0;
            let (u, v) = if den.abs() < 1e-12 { (-1.0, -1.0) } else {
                ((m[0] * fx + m[1] * fy + m[2]) / den,
                 (m[3] * fx + m[4] * fy + m[5]) / den)
            };
            let i = ((y * frame.width + x) * 4) as usize;
            if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                let p = src.sample(pad + u * w - 0.5, pad + v * h - 0.5);
                frame.px[i..i + 4].copy_from_slice(&p);
            } else {
                frame.px[i..i + 4].copy_from_slice(&[0.0; 4]);
            }
        }
    }
}

fn solve8(mut a: [[f64; 9]; 8]) -> Option<[f64; 8]> {
    for col in 0..8 {
        let pivot = (col..8).max_by(|&r1, &r2| {
            a[r1][col].abs().partial_cmp(&a[r2][col].abs()).unwrap_or(std::cmp::Ordering::Equal)
        })?;
        if a[pivot][col].abs() < 1e-12 { return None; }
        a.swap(col, pivot);
        let d = a[col][col];
        for j in col..9 { a[col][j] /= d; }
        for row in 0..8 {
            if row != col {
                let f = a[row][col];
                if f != 0.0 {
                    for j in col..9 { a[row][j] -= f * a[col][j]; }
                }
            }
        }
    }
    Some([a[0][8], a[1][8], a[2][8], a[3][8], a[4][8], a[5][8], a[6][8], a[7][8]])
}

/// 3x3 grid mesh warp: control-point offsets (px), bilinearly
/// interpolated displacement, inverse sampled. The grid anchors
/// to the original layer rect inside the `pad` border, so outward
/// edge offsets draw into the padding.
fn mesh_warp(frame: &mut Frame, pts: &[f64; 18], pad: f64) {
    let (w, h) = (frame.width as f64 - pad * 2.0, frame.height as f64 - pad * 2.0);
    if w < 2.0 || h < 2.0 { return; }
    let src = frame.clone();
    let offset_at = |u: f64, v: f64| -> (f64, f64) {
        let gx = (u * 2.0).clamp(0.0, 2.0);
        let gy = (v * 2.0).clamp(0.0, 2.0);
        let ix = (gx.floor() as usize).min(1);
        let iy = (gy.floor() as usize).min(1);
        let fx = gx - ix as f64;
        let fy = gy - iy as f64;
        let p = |cx: usize, cy: usize| {
            let i = (cy * 3 + cx) * 2;
            (pts[i], pts[i + 1])
        };
        let (x00, y00) = p(ix, iy);
        let (x10, y10) = p(ix + 1, iy);
        let (x01, y01) = p(ix, iy + 1);
        let (x11, y11) = p(ix + 1, iy + 1);
        (
            x00 * (1.0 - fx) * (1.0 - fy) + x10 * fx * (1.0 - fy) + x01 * (1.0 - fx) * fy + x11 * fx * fy,
            y00 * (1.0 - fx) * (1.0 - fy) + y10 * fx * (1.0 - fy) + y01 * (1.0 - fx) * fy + y11 * fx * fy,
        )
    };
    for y in 0..frame.height {
        for x in 0..frame.width {
            let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
            let (ox, oy) = offset_at((fx - pad) / w, (fy - pad) / h);
            let i = ((y * frame.width + x) * 4) as usize;
            let p = src.sample(fx - ox - 0.5, fy - oy - 0.5);
            frame.px[i..i + 4].copy_from_slice(&p);
        }
    }
}

// ---------- fractal noise / turbulent displace ----------
//
// Deterministic value-noise FBM. The third noise axis is the
// "evolution" parameter: keyframing it morphs the field smoothly
// (AE-style 展開) instead of scrolling it. Same parameters always
// produce the same pixels, so scrubbing is stable.

fn hash3(x: i64, y: i64, z: i64, seed: i64) -> f32 {
    let mut h = (x.wrapping_mul(374761393)
        ^ y.wrapping_mul(668265263)
        ^ z.wrapping_mul(2246822519u32 as i64)
        ^ seed.wrapping_mul(974634211)) as u32;
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

fn value_noise3(x: f64, y: f64, z: f64, seed: i64) -> f32 {
    let (xi, yi, zi) = (x.floor(), y.floor(), z.floor());
    let (xf, yf, zf) = ((x - xi) as f32, (y - yi) as f32, (z - zi) as f32);
    // Smoothstep interpolation weights.
    let (u, v, w) = (
        xf * xf * (3.0 - 2.0 * xf),
        yf * yf * (3.0 - 2.0 * yf),
        zf * zf * (3.0 - 2.0 * zf),
    );
    let (xi, yi, zi) = (xi as i64, yi as i64, zi as i64);
    let lerp = |a: f32, b: f32, k: f32| a + (b - a) * k;
    let c000 = hash3(xi, yi, zi, seed);
    let c100 = hash3(xi + 1, yi, zi, seed);
    let c010 = hash3(xi, yi + 1, zi, seed);
    let c110 = hash3(xi + 1, yi + 1, zi, seed);
    let c001 = hash3(xi, yi, zi + 1, seed);
    let c101 = hash3(xi + 1, yi, zi + 1, seed);
    let c011 = hash3(xi, yi + 1, zi + 1, seed);
    let c111 = hash3(xi + 1, yi + 1, zi + 1, seed);
    lerp(
        lerp(lerp(c000, c100, u), lerp(c010, c110, u), v),
        lerp(lerp(c001, c101, u), lerp(c011, c111, u), v),
        w,
    )
}

/// Fractal Brownian motion, normalised to roughly 0..1.
fn fbm3(x: f64, y: f64, z: f64, octaves: u32, seed: i64) -> f32 {
    let mut sum = 0.0f32;
    let mut amp = 0.5f32;
    let mut norm = 0.0f32;
    let (mut fx, mut fy, mut fz) = (x, y, z);
    for i in 0..octaves.max(1) {
        // Per-octave offset decorrelates the lattice alignment.
        let off = i as f64 * 17.31;
        sum += amp * value_noise3(fx + off, fy + off * 0.7, fz, seed + i as i64 * 101);
        norm += amp;
        fx *= 2.0;
        fy *= 2.0;
        fz *= 2.0;
        amp *= 0.5;
    }
    if norm > 0.0 { sum / norm } else { 0.5 }
}

/// Fractal noise drawn inside the existing alpha (so it works on
/// an empty solid / adjustment layer without growing the layer).
#[allow(clippy::too_many_arguments)]
fn fractal_noise(
    frame: &mut Frame,
    scale: f64,
    contrast: f64,
    brightness: f64,
    octaves: f64,
    evolution: f64,
    opacity: f64,
    pad: f64,
) {
    let opacity = opacity.clamp(0.0, 1.0) as f32;
    if opacity <= 0.001 {
        return;
    }
    let scale = scale.clamp(1.0, 10000.0);
    let octaves = octaves.round().clamp(1.0, 8.0) as u32;
    let z = evolution * 0.25;
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let ny = (y as f64 + 0.5 - pad) / scale;
        let row = &mut frame.px[(y as usize) * stride..(y as usize + 1) * stride];
        for (x, c) in row.chunks_exact_mut(4).enumerate() {
            if c[3] <= 0.0 {
                continue;
            }
            let nx = (x as f64 + 0.5 - pad) / scale;
            let v = fbm3(nx, ny, z, octaves, 7) as f64;
            // FBM averages octaves, so its distribution is narrow;
            // contrast 1 maps it to roughly the full 0..1 range.
            let v = ((v - 0.5) * contrast * 2.0 + 0.5 + brightness).clamp(0.0, 1.0) as f32;
            for ch in 0..3 {
                c[ch] = c[ch] * (1.0 - opacity) + v * opacity;
            }
        }
    }
}

/// Displace pixels by an FBM vector field (two decorrelated
/// fields for x / y), inverse sampled.
fn turbulent_displace(frame: &mut Frame, amount: f64, size: f64, complexity: f64, evolution: f64, pad: f64) {
    if amount.abs() <= 0.01 {
        return;
    }
    let size = size.clamp(1.0, 10000.0);
    let octaves = complexity.round().clamp(1.0, 8.0) as u32;
    let z = evolution * 0.25;
    let src = frame.clone();
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let ny = (y as f64 + 0.5 - pad) / size;
        let row = (y as usize) * stride;
        for x in 0..frame.width {
            let nx = (x as f64 + 0.5 - pad) / size;
            let dx = (fbm3(nx, ny, z, octaves, 21) as f64 - 0.5) * 2.0 * amount;
            let dy = (fbm3(nx, ny, z, octaves, 53) as f64 - 0.5) * 2.0 * amount;
            let p = src.sample(x as f64 + dx, y as f64 + dy);
            let i = row + (x * 4) as usize;
            frame.px[i..i + 4].copy_from_slice(&p);
        }
    }
}

// ---------- 4-colour gradient / lens flare ----------

/// Bilinear blend of the four corner colours, inside the alpha.
fn four_color_gradient(frame: &mut Frame, corners: [[f64; 3]; 4], opacity: f64, pad: f64) {
    let opacity = opacity.clamp(0.0, 1.0) as f32;
    if opacity <= 0.001 {
        return;
    }
    // corners: TL, TR, BR, BL (corner-pin order).
    let (ow, oh) = (
        (frame.width as f64 - pad * 2.0).max(1.0),
        (frame.height as f64 - pad * 2.0).max(1.0),
    );
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let v = ((y as f64 + 0.5 - pad) / oh).clamp(0.0, 1.0) as f32;
        let row = &mut frame.px[(y as usize) * stride..(y as usize + 1) * stride];
        for (x, c) in row.chunks_exact_mut(4).enumerate() {
            if c[3] <= 0.0 {
                continue;
            }
            let u = ((x as f64 + 0.5 - pad) / ow).clamp(0.0, 1.0) as f32;
            for ch in 0..3 {
                let top = corners[0][ch] as f32 * (1.0 - u) + corners[1][ch] as f32 * u;
                let bottom = corners[3][ch] as f32 * (1.0 - u) + corners[2][ch] as f32 * u;
                let g = top * (1.0 - v) + bottom * v;
                c[ch] = c[ch] * (1.0 - opacity) + g * opacity;
            }
        }
    }
}

/// Additive lens flare: bright core + halo ring + anamorphic
/// streak + a row of coloured ghosts along the axis through the
/// layer centre. Light is added (and alpha raised where the
/// flare lands on transparency).
fn lens_flare(frame: &mut Frame, pos_x: f64, pos_y: f64, brightness: f64, size: f64, pad: f64) {
    let brightness = brightness.clamp(0.0, 4.0);
    if brightness <= 0.001 {
        return;
    }
    let (ow, oh) = (
        (frame.width as f64 - pad * 2.0).max(1.0),
        (frame.height as f64 - pad * 2.0).max(1.0),
    );
    let cx = pad + pos_x / 100.0 * ow;
    let cy = pad + pos_y / 100.0 * oh;
    let (ccx, ccy) = (pad + ow / 2.0, pad + oh / 2.0);
    let r = (size.clamp(1.0, 1000.0) / 100.0) * 0.28 * ow.min(oh);
    let r = r.max(1.0);
    // Ghosts along the flare -> centre axis (and beyond).
    let ghosts: [(f64, f64, [f64; 3], f64); 4] = [
        (0.55, 0.22, [0.4, 0.7, 1.0], 0.20),
        (1.0, 0.34, [1.0, 0.6, 0.3], 0.15),
        (1.45, 0.14, [0.5, 1.0, 0.7], 0.22),
        (1.9, 0.50, [0.7, 0.5, 1.0], 0.10),
    ];
    let stride = (frame.width * 4) as usize;
    for y in 0..frame.height {
        let fy = y as f64 + 0.5;
        let row = &mut frame.px[(y as usize) * stride..(y as usize + 1) * stride];
        for (x, c) in row.chunks_exact_mut(4).enumerate() {
            let fx = x as f64 + 0.5;
            let (dx, dy) = (fx - cx, fy - cy);
            let d2 = dx * dx + dy * dy;
            let d = d2.sqrt();
            // Core glow (warm white) + tight hot centre.
            let core = (-d2 / (r * 0.45).powi(2)).exp() * 0.85
                + (-d2 / (r * 0.14).powi(2)).exp() * 0.9;
            let mut light = [core, core * 0.96, core * 0.88];
            // Halo ring.
            let ring = (-((d - r) / (r * 0.09)).powi(2)).exp() * 0.35;
            light[0] += ring * 0.7;
            light[1] += ring * 0.85;
            light[2] += ring;
            // Horizontal anamorphic streak.
            let streak = (-(dy / (r * 0.035)).powi(2)).exp()
                * (-(dx / (r * 1.4)).powi(2)).exp()
                * 0.45;
            light[0] += streak * 0.8;
            light[1] += streak * 0.9;
            light[2] += streak;
            // Ghosts: soft disc + rim.
            for (k, gr, col, strength) in ghosts {
                let gx = cx + (ccx - cx) * k;
                let gy = cy + (ccy - cy) * k;
                let gd = ((fx - gx).powi(2) + (fy - gy).powi(2)).sqrt();
                let gr = (r * gr).max(1.0);
                let disc = (-(gd / gr).powi(2)).exp();
                let rim = (-((gd - gr) / (gr * 0.28)).powi(2)).exp() * 0.7;
                let g = (disc + rim) * strength;
                for ch in 0..3 {
                    light[ch] += col[ch] * g;
                }
            }
            let add = [
                (light[0] * brightness) as f32,
                (light[1] * brightness) as f32,
                (light[2] * brightness) as f32,
            ];
            let peak = add[0].max(add[1]).max(add[2]);
            if peak <= 0.0005 {
                continue;
            }
            // Additive over straight alpha: raise alpha by the
            // light amount so flares show on transparency too.
            let old_a = c[3];
            let out_a = (old_a + peak.clamp(0.0, 1.0) * (1.0 - old_a)).clamp(0.0, 1.0);
            if out_a > 1e-6 {
                for ch in 0..3 {
                    c[ch] = ((c[ch] * old_a + add[ch]) / out_a).clamp(0.0, 1.0);
                }
                c[3] = out_a;
            }
        }
    }
}

/// Atmospheric perspective: mix colours toward the haze colour
/// by `amount`, first losing contrast (toward mid grey) and
/// saturation in proportion to `amount * contrast_loss`, so a
/// zero amount is a true no-op. Alpha is untouched.
fn atmospheric_fog(frame: &mut Frame, amount: f64, fog: [f64; 3], contrast_loss: f64) {
    let amount = amount.clamp(0.0, 1.0) as f32;
    if amount <= 0.001 {
        return;
    }
    let k = amount * contrast_loss.clamp(0.0, 1.0) as f32;
    let fog = [fog[0] as f32, fog[1] as f32, fog[2] as f32];
    for c in frame.px.chunks_exact_mut(4) {
        if c[3] <= 0.0 {
            continue;
        }
        let lum = luminance(c);
        for i in 0..3 {
            // Desaturate toward luminance, then pull contrast
            // toward mid grey, then mix into the haze colour.
            let mut v = c[i] + (lum - c[i]) * (k * 0.6);
            v += (0.5 - v) * (k * 0.5);
            c[i] = v + (fog[i] - v) * amount;
        }
    }
}
