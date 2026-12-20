//! Text layer rasterising: fontdb (system fonts) + ab_glyph.
//! Fill, stroke (dilated coverage), drop shadow, multi-line,
//! alignment, tracking. Japanese fallback families match Kirihari.

use ab_glyph::{point, Font, FontVec, ScaleFont};
use kasane_core::TextData;
use kasane_render::effects;
use kasane_render::Frame;
use std::sync::OnceLock;

const JP_FALLBACK_FAMILIES: &[&str] = &[
    "Yu Gothic",
    "YuGothic",
    "Meiryo",
    "MS Gothic",
    "Noto Sans CJK JP",
    "Noto Sans JP",
    "Hiragino Sans",
    "DejaVu Sans",
];

struct Face {
    font: FontVec,
    upem: f32,
}

impl Face {
    fn px_scale(&self, size: f64) -> f32 {
        (size as f32) * self.font.height_unscaled() / self.upem
    }
    fn advance(&self, c: char, size: f64) -> f64 {
        let scaled = self.font.as_scaled(self.px_scale(size));
        scaled.h_advance(scaled.glyph_id(c)) as f64
    }
    fn has_glyph(&self, c: char) -> bool {
        c.is_whitespace() || self.font.glyph_id(c).0 != 0
    }
}

fn font_db() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        // Fonts dropped next to the exe (plugin folder, Kirihari-style).
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let fonts = dir.join("fonts");
                if fonts.is_dir() {
                    db.load_fonts_dir(fonts);
                }
            }
        }
        db
    })
}

pub fn available_families() -> Vec<String> {
    let db = font_db();
    let mut names: Vec<String> = db
        .faces()
        .flat_map(|f| f.families.iter().map(|(n, _)| n.clone()))
        .collect();
    names.sort();
    names.dedup();
    names
}

fn load_face(family: &str) -> Option<Face> {
    let db = font_db();
    let mut candidates: Vec<&str> = Vec::new();
    if !family.is_empty() {
        candidates.push(family);
    }
    candidates.extend_from_slice(JP_FALLBACK_FAMILIES);
    for name in candidates {
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(name)],
            weight: fontdb::Weight::BOLD,
            ..Default::default()
        };
        if let Some(id) = db.query(&query) {
            let face = db.face(id)?;
            let data = match &face.source {
                fontdb::Source::File(path) => std::fs::read(path).ok()?,
                fontdb::Source::Binary(data) => data.as_ref().as_ref().to_vec(),
                fontdb::Source::SharedFile(_, data) => data.as_ref().as_ref().to_vec(),
            };
            let font = FontVec::try_from_vec_and_index(data, face.index).ok()?;
            let upem = font.units_per_em().unwrap_or(1000.0);
            return Some(Face { font, upem });
        }
    }
    // Last resort: any face in the database.
    let face = db.faces().next()?;
    let data = match &face.source {
        fontdb::Source::File(path) => std::fs::read(path).ok()?,
        fontdb::Source::Binary(data) => data.as_ref().as_ref().to_vec(),
        fontdb::Source::SharedFile(_, data) => data.as_ref().as_ref().to_vec(),
    };
    let font = FontVec::try_from_vec_and_index(data, face.index).ok()?;
    let upem = font.units_per_em().unwrap_or(1000.0);
    Some(Face { font, upem })
}

struct GlyphPos {
    c: char,
    /// Left edge (pen position) in content-box coordinates.
    x: f64,
    baseline: f64,
    /// Advance width of this glyph (without tracking).
    advance: f64,
    /// Index among all non-newline characters (animator selector).
    index: usize,
}

struct Layout {
    glyphs: Vec<GlyphPos>,
    /// Total non-newline character count.
    char_count: usize,
    width: f64,
    height: f64,
}

fn layout(face: &Face, data: &TextData) -> Layout {
    let size = data.size.max(1.0);
    let line_h = size * data.line_spacing.max(0.5);
    let lines: Vec<&str> = data.text.split('\n').collect();
    let line_width = |line: &str| -> f64 {
        line.chars()
            .map(|c| face.advance(c, size) + data.tracking)
            .sum::<f64>()
            - if line.is_empty() { 0.0 } else { data.tracking }
    };
    let width = lines.iter().map(|l| line_width(l)).fold(0.0, f64::max);
    let height = line_h * lines.len() as f64;
    let mut glyphs = Vec::new();
    let mut index = 0usize;
    for (li, line) in lines.iter().enumerate() {
        let lw = line_width(line);
        let mut x = match data.align {
            0 => 0.0,
            2 => width - lw,
            _ => (width - lw) / 2.0,
        };
        let baseline = li as f64 * line_h + size * 0.85;
        for c in line.chars() {
            let advance = face.advance(c, size);
            glyphs.push(GlyphPos {
                c,
                x,
                baseline,
                advance,
                index,
            });
            index += 1;
            x += advance + data.tracking;
        }
    }
    Layout {
        glyphs,
        char_count: index,
        width,
        height,
    }
}

/// Content size including stroke/shadow padding.
pub fn measure_text(data: &TextData) -> (f64, f64) {
    let Some(face) = load_face(&data.font_family) else {
        return (data.size * 4.0, data.size * 1.5);
    };
    let lay = layout(&face, data);
    let pad = padding(data);
    (lay.width + pad * 2.0, lay.height + pad * 2.0)
}

fn padding(data: &TextData) -> f64 {
    data.stroke_width
        + data.shadow_offset[0].abs().max(data.shadow_offset[1].abs())
        + data.shadow_blur
        + 8.0
}

/// Rasterise a text layer. The frame includes symmetric padding so
/// the frame centre is the text centre.
pub fn rasterize_text(data: &TextData) -> Option<Frame> {
    let face = load_face(&data.font_family)?;
    let lay = layout(&face, data);
    let pad = padding(data);
    let w = (lay.width + pad * 2.0).ceil().max(1.0) as u32;
    let h = (lay.height + pad * 2.0).ceil().max(1.0) as u32;
    let size = data.size.max(1.0);

    // Coverage mask.
    let mut mask = vec![0.0f32; (w * h) as usize];
    for g in &lay.glyphs {
        if g.c.is_whitespace() || !face.has_glyph(g.c) {
            continue;
        }
        let glyph = face
            .font
            .glyph_id(g.c)
            .with_scale_and_position(face.px_scale(size), point(0.0, 0.0));
        let Some(outlined) = face.font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outlined.px_bounds();
        let ox = (pad + g.x + bounds.min.x as f64).round() as i64;
        let oy = (pad + g.baseline + bounds.min.y as f64).round() as i64;
        outlined.draw(|x, y, cov| {
            let (px, py) = (ox + x as i64, oy + y as i64);
            if px >= 0 && py >= 0 && px < w as i64 && py < h as i64 {
                let i = (py as u32 * w + px as u32) as usize;
                mask[i] = mask[i].max(cov.clamp(0.0, 1.0));
            }
        });
    }

    let mut frame = Frame::new(w, h);

    // Drop shadow: blurred silhouette, offset.
    if data.shadow_color[3] > 0.0
        && (data.shadow_offset[0].abs() > 0.1
            || data.shadow_offset[1].abs() > 0.1
            || data.shadow_blur > 0.1)
    {
        let mut shadow = Frame::new(w, h);
        for (i, m) in mask.iter().enumerate() {
            shadow.px[i * 4] = data.shadow_color[0] as f32;
            shadow.px[i * 4 + 1] = data.shadow_color[1] as f32;
            shadow.px[i * 4 + 2] = data.shadow_color[2] as f32;
            shadow.px[i * 4 + 3] = *m * data.shadow_color[3] as f32;
        }
        if data.shadow_blur > 0.5 {
            effects::blur(&mut shadow, data.shadow_blur);
        }
        composite_offset(
            &mut frame,
            &shadow,
            data.shadow_offset[0],
            data.shadow_offset[1],
        );
    }

    // Stroke: dilated mask under the fill.
    if data.stroke_width > 0.1 && data.stroke_color[3] > 0.0 {
        let dilated = dilate(&mask, w, h, data.stroke_width);
        for (i, m) in dilated.iter().enumerate() {
            let a = *m * data.stroke_color[3] as f32;
            blend_over(&mut frame.px[i * 4..i * 4 + 4], data.stroke_color, a);
        }
    }

    // Fill.
    for (i, m) in mask.iter().enumerate() {
        let a = *m * data.color[3] as f32;
        blend_over(&mut frame.px[i * 4..i * 4 + 4], data.color, a);
    }
    Some(frame)
}

/// Per-character selector amount: 0 = untouched (offset state),
/// 1 = fully in place. Characters are selected in reading order
/// (newlines do not consume a selector step) as `progress`
/// (0..100) sweeps the range selector.
fn animator_amount(data: &TextData, progress: f64, index: usize, char_count: usize) -> f64 {
    let anim = &data.animator;
    let n = char_count.max(1) as f64;
    let frac = (index as f64 + 0.5) / n * 100.0;
    let span = (anim.range_end - anim.range_start).max(1.0);
    let local = ((progress - anim.range_start) / span * 100.0 - frac + 50.0 / n).clamp(0.0, 1.0);
    // Smoothstep for a natural stagger.
    local * local * (3.0 - 2.0 * local)
}

/// Rasterise a text layer with the per-character animator applied
/// at `progress` (0..100).
///
/// Uses the exact same [`layout`] as [`rasterize_text`] — same
/// advances, line breaks and alignment — so mixed
/// alphanumeric/Japanese text and multi-line text keep the normal
/// glyph positions (the old implementation measured single
/// characters through `measure_text`, whose padding corrupted
/// every advance, and ignored newlines: audit M-11). Each glyph
/// is then offset / faded / scaled around its own centre by its
/// selector amount.
///
/// The canvas keeps the normal frame's top-left origin (so the
/// layer anchor does not move during the animation) and grows
/// only right/bottom by the animator offset magnitude, giving
/// positively-offset glyphs room instead of clipping them. When
/// every character is fully in place (e.g. progress = 100 with
/// the default range) the result is exactly [`rasterize_text`].
pub fn rasterize_animated_text(data: &TextData, progress: f64) -> Option<Frame> {
    let anim = &data.animator;
    let face = load_face(&data.font_family)?;
    let lay = layout(&face, data);
    let amounts: Vec<f64> = lay
        .glyphs
        .iter()
        .map(|g| animator_amount(data, progress, g.index, lay.char_count))
        .collect();
    // Fully settled (or a neutral animator): identical to the
    // normal rasteriser, byte for byte.
    let neutral = anim.offset_x.abs() < 1e-9
        && anim.offset_y.abs() < 1e-9
        && (anim.opacity_from - 100.0).abs() < 1e-9
        && (anim.scale_from - 100.0).abs() < 1e-9;
    if neutral || amounts.iter().all(|k| *k >= 1.0 - 1e-9) {
        return rasterize_text(data);
    }
    let pad = padding(data);
    let size = data.size.max(1.0);
    // Extra room right/bottom only; origin (and anchor) unchanged.
    let extra_x = anim.offset_x.abs().ceil();
    let extra_y = anim.offset_y.abs().ceil();
    let w = (lay.width + pad * 2.0 + extra_x).ceil().max(1.0) as u32;
    let h = (lay.height + pad * 2.0 + extra_y).ceil().max(1.0) as u32;
    let mut frame = Frame::new(w, h);
    // Tile margin: room for stroke dilation + shadow blur.
    let margin = (data.stroke_width + data.shadow_blur + 2.0).ceil().max(2.0) as i64;

    for (g, k) in lay.glyphs.iter().zip(amounts.iter()) {
        if g.c.is_whitespace() || !face.has_glyph(g.c) {
            continue;
        }
        let k = *k;
        let opacity = ((anim.opacity_from + (100.0 - anim.opacity_from) * k) / 100.0)
            .clamp(0.0, 1.0) as f32;
        if opacity <= 0.001 {
            continue;
        }
        let scale = ((anim.scale_from + (100.0 - anim.scale_from) * k) / 100.0).max(0.01);
        let ox_off = anim.offset_x * (1.0 - k);
        let oy_off = anim.offset_y * (1.0 - k);
        // Glyph origin after scaling about the glyph centre
        // (advance centre horizontally, ~0.35em above baseline
        // vertically) plus the animator offset. At k = 1 this is
        // exactly the layout position.
        let origin_x = g.x + (g.advance / 2.0) * (1.0 - scale) + ox_off;
        let origin_y = g.baseline - size * 0.35 * (1.0 - scale) + oy_off;
        let glyph = face.font.glyph_id(g.c).with_scale_and_position(
            face.px_scale(size * scale),
            point(0.0, 0.0),
        );
        let Some(outlined) = face.font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outlined.px_bounds();
        // Tile top-left in canvas coordinates.
        let tile_x = (pad + origin_x + bounds.min.x as f64).round() as i64 - margin;
        let tile_y = (pad + origin_y + bounds.min.y as f64).round() as i64 - margin;
        let tile_w = ((bounds.max.x - bounds.min.x).ceil() as i64 + margin * 2).max(1) as u32;
        let tile_h = ((bounds.max.y - bounds.min.y).ceil() as i64 + margin * 2).max(1) as u32;
        let mut mask = vec![0.0f32; (tile_w * tile_h) as usize];
        outlined.draw(|x, y, cov| {
            let (px, py) = (x as i64 + margin, y as i64 + margin);
            if px >= 0 && py >= 0 && px < tile_w as i64 && py < tile_h as i64 {
                let i = (py as u32 * tile_w + px as u32) as usize;
                mask[i] = mask[i].max(cov.clamp(0.0, 1.0));
            }
        });

        // Drop shadow (same rule as the normal rasteriser).
        if data.shadow_color[3] > 0.0
            && (data.shadow_offset[0].abs() > 0.1
                || data.shadow_offset[1].abs() > 0.1
                || data.shadow_blur > 0.1)
        {
            let mut shadow = Frame::new(tile_w, tile_h);
            for (i, m) in mask.iter().enumerate() {
                shadow.px[i * 4] = data.shadow_color[0] as f32;
                shadow.px[i * 4 + 1] = data.shadow_color[1] as f32;
                shadow.px[i * 4 + 2] = data.shadow_color[2] as f32;
                shadow.px[i * 4 + 3] = *m * data.shadow_color[3] as f32 * opacity;
            }
            if data.shadow_blur > 0.5 {
                effects::blur(&mut shadow, data.shadow_blur);
            }
            composite_offset_at(
                &mut frame,
                &shadow,
                tile_x + data.shadow_offset[0].round() as i64,
                tile_y + data.shadow_offset[1].round() as i64,
            );
        }
        // Stroke: dilated mask under the fill.
        if data.stroke_width > 0.1 && data.stroke_color[3] > 0.0 {
            let dilated = dilate(&mask, tile_w, tile_h, data.stroke_width);
            blend_mask(
                &mut frame,
                &dilated,
                tile_w,
                tile_h,
                tile_x,
                tile_y,
                data.stroke_color,
                opacity,
            );
        }
        // Fill.
        blend_mask(
            &mut frame,
            &mask,
            tile_w,
            tile_h,
            tile_x,
            tile_y,
            data.color,
            opacity,
        );
    }
    Some(frame)
}

/// Blend a coverage mask of `color` into `frame` at (ox, oy),
/// scaled by `opacity`.
#[allow(clippy::too_many_arguments)]
fn blend_mask(
    frame: &mut Frame,
    mask: &[f32],
    mask_w: u32,
    mask_h: u32,
    ox: i64,
    oy: i64,
    color: [f64; 4],
    opacity: f32,
) {
    for y in 0..mask_h as i64 {
        let ty = oy + y;
        if ty < 0 || ty >= frame.height as i64 {
            continue;
        }
        for x in 0..mask_w as i64 {
            let tx = ox + x;
            if tx < 0 || tx >= frame.width as i64 {
                continue;
            }
            let m = mask[(y as u32 * mask_w + x as u32) as usize];
            let a = m * color[3] as f32 * opacity;
            if a <= 0.0 {
                continue;
            }
            let i = ((ty as u32 * frame.width + tx as u32) * 4) as usize;
            blend_over(&mut frame.px[i..i + 4], color, a);
        }
    }
}

/// Composite `src` over `dst` with src's top-left at (ox, oy).
fn composite_offset_at(dst: &mut Frame, src: &Frame, ox: i64, oy: i64) {
    for y in 0..src.height as i64 {
        for x in 0..src.width as i64 {
            let (tx, ty) = (x + ox, y + oy);
            if tx < 0 || ty < 0 || tx >= dst.width as i64 || ty >= dst.height as i64 {
                continue;
            }
            let s = src.pixel(x as u32, y as u32);
            if s[3] <= 0.0 {
                continue;
            }
            let i = ((ty as u32 * dst.width + tx as u32) * 4) as usize;
            blend_over(
                &mut dst.px[i..i + 4],
                [s[0] as f64, s[1] as f64, s[2] as f64, 1.0],
                s[3],
            );
        }
    }
}

fn blend_over(dst: &mut [f32], color: [f64; 4], sa: f32) {
    if sa <= 0.0 {
        return;
    }
    let da = dst[3];
    let out_a = sa + da * (1.0 - sa);
    if out_a < 1e-6 {
        return;
    }
    for i in 0..3 {
        dst[i] = (color[i] as f32 * sa + dst[i] * da * (1.0 - sa)) / out_a;
    }
    dst[3] = out_a;
}

fn composite_offset(dst: &mut Frame, src: &Frame, dx: f64, dy: f64) {
    let (idx, idy) = (dx.round() as i64, dy.round() as i64);
    for y in 0..src.height as i64 {
        for x in 0..src.width as i64 {
            let (tx, ty) = (x + idx, y + idy);
            if tx < 0 || ty < 0 || tx >= dst.width as i64 || ty >= dst.height as i64 {
                continue;
            }
            let s = src.pixel(x as u32, y as u32);
            if s[3] <= 0.0 {
                continue;
            }
            let i = ((ty as u32 * dst.width + tx as u32) * 4) as usize;
            blend_over(
                &mut dst.px[i..i + 4],
                [s[0] as f64, s[1] as f64, s[2] as f64, 1.0],
                s[3],
            );
        }
    }
}

/// Dilate a coverage mask by `radius` px (two-pass chamfer distance).
fn dilate(mask: &[f32], w: u32, h: u32, radius: f64) -> Vec<f32> {
    let (w, h) = (w as i64, h as i64);
    let inf = 1e9f32;
    let mut dist = vec![inf; mask.len()];
    for (i, m) in mask.iter().enumerate() {
        if *m > 0.5 {
            dist[i] = 0.0;
        }
    }
    let idx = |x: i64, y: i64| (y * w + x) as usize;
    // Forward pass.
    for y in 0..h {
        for x in 0..w {
            let i = idx(x, y);
            let mut d = dist[i];
            if x > 0 {
                d = d.min(dist[idx(x - 1, y)] + 1.0);
            }
            if y > 0 {
                d = d.min(dist[idx(x, y - 1)] + 1.0);
                if x > 0 {
                    d = d.min(dist[idx(x - 1, y - 1)] + 1.4142);
                }
                if x + 1 < w {
                    d = d.min(dist[idx(x + 1, y - 1)] + 1.4142);
                }
            }
            dist[i] = d;
        }
    }
    // Backward pass.
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = idx(x, y);
            let mut d = dist[i];
            if x + 1 < w {
                d = d.min(dist[idx(x + 1, y)] + 1.0);
            }
            if y + 1 < h {
                d = d.min(dist[idx(x, y + 1)] + 1.0);
                if x + 1 < w {
                    d = d.min(dist[idx(x + 1, y + 1)] + 1.4142);
                }
                if x > 0 {
                    d = d.min(dist[idx(x - 1, y + 1)] + 1.4142);
                }
            }
            dist[i] = d;
        }
    }
    let r = radius as f32;
    dist.iter()
        .zip(mask.iter())
        .map(|(d, m)| {
            if *d <= r {
                // Soft edge over the last pixel.
                ((r - d + 1.0).clamp(0.0, 1.0)).max(*m)
            } else {
                *m
            }
        })
        .collect()
}
