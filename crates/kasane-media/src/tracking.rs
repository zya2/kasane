//! Point tracking (template matching) and simple colour-based
//! roto. The app turns `track_point` results into null-layer
//! position keyframes (and stabilisation by inverting them);
//! `color_roto_polygon` produces a mask polygon per frame.

use crate::provider::extract_video_frame;
use crate::tools::{probe_media, FfmpegTools};
use crate::MediaError;
use kasane_render::Frame;
use std::collections::VecDeque;
use std::path::Path;

/// Track a point through a video by template matching.
///
/// The template is the `(2*template_radius+1)^2` patch around
/// `point` (asset pixel coordinates) in the frame at
/// `start_sec`. Each of the `frames` frames (stepping `1/fps`
/// seconds from `start_sec`) is searched for the best
/// normalised-cross-correlation match within `search_radius`
/// pixels of the previous frame's position. Returns one
/// `(x, y, score)` per frame, score in -1..=1 (1 = identical
/// patch), with sub-pixel refinement by parabolic interpolation
/// of the score surface. The first entry is the match in the
/// start frame itself (normally `point` with score ~1).
pub fn track_point(
    tools: &FfmpegTools,
    asset_path: &Path,
    start_sec: f64,
    fps: f64,
    frames: usize,
    point: (f64, f64),
    template_radius: u32,
    search_radius: u32,
) -> Result<Vec<(f64, f64, f64)>, MediaError> {
    if frames == 0 {
        return Ok(Vec::new());
    }
    if !fps.is_finite() || fps <= 0.0 {
        return Err(MediaError::DecodeFailed(
            "トラッキングのfpsが不正です".into(),
        ));
    }
    let info = probe_media(tools, asset_path)?;
    if info.width == 0 || info.height == 0 {
        return Err(MediaError::DecodeFailed(format!(
            "{} の映像サイズを取得できません",
            asset_path.display()
        )));
    }
    let (w, h) = (info.width as i64, info.height as i64);
    let tr = (template_radius.clamp(1, 64)) as i64;
    let sr = (search_radius.min(256)) as i64;

    let frame_at = |i: usize| -> Result<Vec<f32>, MediaError> {
        let sec = start_sec.max(0.0) + i as f64 / fps;
        let frame = extract_video_frame(tools, asset_path, sec, info.width, info.height)
            .ok_or_else(|| {
                MediaError::DecodeFailed(format!(
                    "{} のフレーム（{sec:.3}秒）を取得できません",
                    asset_path.display()
                ))
            })?;
        Ok(grayscale(&frame))
    };

    // Template patch offsets, clamped to the frame so a point
    // near an edge still tracks with a partial template.
    let cx = point.0.round() as i64;
    let cy = point.1.round() as i64;
    let x0 = (-tr).max(-cx);
    let x1 = tr.min(w - 1 - cx);
    let y0 = (-tr).max(-cy);
    let y1 = tr.min(h - 1 - cy);
    if x1 < x0 || y1 < y0 {
        return Err(MediaError::DecodeFailed(
            "トラッキング点が画面外です".into(),
        ));
    }
    let first = frame_at(0)?;
    let mut template: Vec<f32> = Vec::new();
    for dy in y0..=y1 {
        for dx in x0..=x1 {
            template.push(first[((cy + dy) * w + (cx + dx)) as usize]);
        }
    }
    let t_mean = template.iter().sum::<f32>() / template.len() as f32;
    let t_var: f32 = template.iter().map(|v| (v - t_mean).powi(2)).sum();

    let mut results = Vec::with_capacity(frames);
    let mut prev = (point.0, point.1);
    for i in 0..frames {
        let gray = if i == 0 { first.clone() } else { frame_at(i)? };
        let pcx = prev.0.round() as i64;
        let pcy = prev.1.round() as i64;
        // Candidate centres: within search radius of the previous
        // position, with the whole template inside the frame.
        let lo_x = (pcx - sr).max(-x0);
        let hi_x = (pcx + sr).min(w - 1 - x1);
        let lo_y = (pcy - sr).max(-y0);
        let hi_y = (pcy + sr).min(h - 1 - y1);
        if hi_x < lo_x || hi_y < lo_y {
            // Point left the frame: report the previous position
            // with a zero score and keep searching from there.
            results.push((prev.0, prev.1, 0.0));
            continue;
        }
        let cols = (hi_x - lo_x + 1) as usize;
        let rows = (hi_y - lo_y + 1) as usize;
        let mut scores = vec![f32::NEG_INFINITY; cols * rows];
        let mut best = (lo_x, lo_y, f32::NEG_INFINITY);
        for cand_y in lo_y..=hi_y {
            for cand_x in lo_x..=hi_x {
                let score = ncc(
                    &gray, w, cand_x, cand_y, x0, x1, y0, y1, &template, t_mean, t_var,
                );
                scores[((cand_y - lo_y) as usize) * cols + (cand_x - lo_x) as usize] = score;
                if score > best.2 {
                    best = (cand_x, cand_y, score);
                }
            }
        }
        // Sub-pixel refinement: parabola through the best score
        // and its horizontal/vertical neighbours.
        let at = |x: i64, y: i64| -> Option<f32> {
            if x < lo_x || x > hi_x || y < lo_y || y > hi_y {
                None
            } else {
                Some(scores[((y - lo_y) as usize) * cols + (x - lo_x) as usize])
            }
        };
        let refine = |c: f32, l: Option<f32>, r: Option<f32>| -> f64 {
            match (l, r) {
                (Some(l), Some(r)) => {
                    let denom = l - 2.0 * c + r;
                    if denom.abs() < 1e-9 {
                        0.0
                    } else {
                        (0.5 * (l - r) / denom).clamp(-0.5, 0.5) as f64
                    }
                }
                _ => 0.0,
            }
        };
        let dx = refine(best.2, at(best.0 - 1, best.1), at(best.0 + 1, best.1));
        let dy = refine(best.2, at(best.0, best.1 - 1), at(best.0, best.1 + 1));
        let pos = (best.0 as f64 + dx, best.1 as f64 + dy);
        results.push((pos.0, pos.1, best.2.clamp(-1.0, 1.0) as f64));
        prev = pos;
    }
    Ok(results)
}

fn grayscale(frame: &Frame) -> Vec<f32> {
    frame
        .px
        .chunks_exact(4)
        .map(|c| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2])
        .collect()
}

/// Normalised cross-correlation of the template against the
/// patch centred at (cx, cy). Flat patches (no variance) fall
/// back to 1 - mean absolute difference.
#[allow(clippy::too_many_arguments)]
fn ncc(
    gray: &[f32],
    w: i64,
    cx: i64,
    cy: i64,
    x0: i64,
    x1: i64,
    y0: i64,
    y1: i64,
    template: &[f32],
    t_mean: f32,
    t_var: f32,
) -> f32 {
    let n = template.len() as f32;
    let mut sum = 0.0f32;
    let mut idx = 0usize;
    for dy in y0..=y1 {
        let row = ((cy + dy) * w) as usize;
        for dx in x0..=x1 {
            sum += gray[row + (cx + dx) as usize];
            idx += 1;
        }
    }
    debug_assert_eq!(idx, template.len());
    let mean = sum / n;
    let mut cov = 0.0f32;
    let mut var = 0.0f32;
    let mut abs_diff = 0.0f32;
    let mut idx = 0usize;
    for dy in y0..=y1 {
        let row = ((cy + dy) * w) as usize;
        for dx in x0..=x1 {
            let v = gray[row + (cx + dx) as usize];
            cov += (template[idx] - t_mean) * (v - mean);
            var += (v - mean).powi(2);
            abs_diff += (template[idx] - v).abs();
            idx += 1;
        }
    }
    if t_var < 1e-9 || var < 1e-9 {
        return 1.0 - abs_diff / n;
    }
    cov / (t_var.sqrt() * var.sqrt())
}

/// Simple colour roto: flood-fill the connected region around
/// `seed` (pixel coordinates) whose colour is within
/// `tolerance` of the seed colour, and return its outline as a
/// simplified polygon (pixel coordinates, boundary pixel
/// centres, Douglas-Peucker with ~1.5px epsilon, at most ~256
/// points).
///
/// `tolerance` is the normalised RGBA distance
/// `sqrt(dr²+dg²+db²+da²)/2` in 0..=1 (0 = exact colour only;
/// ~0.1–0.25 is a useful range for a solid-colour subject).
/// Returns an empty vec only for an empty frame; a tiny region
/// returns a small square around the seed.
pub fn color_roto_polygon(frame: &Frame, seed: (f64, f64), tolerance: f64) -> Vec<(f64, f64)> {
    let (w, h) = (frame.width as i64, frame.height as i64);
    if w == 0 || h == 0 || frame.px.len() < (w * h * 4) as usize {
        return Vec::new();
    }
    let sx = (seed.0.round() as i64).clamp(0, w - 1);
    let sy = (seed.1.round() as i64).clamp(0, h - 1);
    let seed_px = frame.pixel(sx as u32, sy as u32);
    let tol = tolerance.clamp(0.0, 1.0) as f32;
    let matches = |x: i64, y: i64| -> bool {
        let p = frame.pixel(x as u32, y as u32);
        let d2 = (p[0] - seed_px[0]).powi(2)
            + (p[1] - seed_px[1]).powi(2)
            + (p[2] - seed_px[2]).powi(2)
            + (p[3] - seed_px[3]).powi(2);
        (d2.sqrt() / 2.0) <= tol
    };
    // Flood fill (4-connected).
    let mut mask = vec![false; (w * h) as usize];
    let mut queue = VecDeque::new();
    mask[(sy * w + sx) as usize] = true;
    queue.push_back((sx, sy));
    let mut count = 0usize;
    while let Some((x, y)) = queue.pop_front() {
        count += 1;
        for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
            if nx < 0 || ny < 0 || nx >= w || ny >= h {
                continue;
            }
            let i = (ny * w + nx) as usize;
            if !mask[i] && matches(nx, ny) {
                mask[i] = true;
                queue.push_back((nx, ny));
            }
        }
    }
    if count < 9 {
        let (cx, cy) = (sx as f64, sy as f64);
        return vec![
            (cx - 1.0, cy - 1.0),
            (cx + 1.0, cy - 1.0),
            (cx + 1.0, cy + 1.0),
            (cx - 1.0, cy + 1.0),
        ];
    }
    let contour = trace_contour(&mask, w, h, sx, sy);
    if contour.len() < 3 {
        return contour;
    }
    // Simplify, growing epsilon until the point cap is met.
    let mut epsilon = 1.5;
    loop {
        let simplified = simplify_closed(&contour, epsilon);
        if simplified.len() <= 256 || epsilon > 64.0 {
            return simplified;
        }
        epsilon *= 1.6;
    }
}

/// Moore boundary tracing (8-connected, clockwise) starting from
/// the topmost region pixel in the seed column. Returns boundary
/// pixel centres in order.
fn trace_contour(mask: &[bool], w: i64, h: i64, seed_x: i64, seed_y: i64) -> Vec<(f64, f64)> {
    let inside = |x: i64, y: i64| -> bool {
        x >= 0 && y >= 0 && x < w && y < h && mask[(y * w + x) as usize]
    };
    // Start: walk up from the seed to the region's top edge in
    // that column, so the pixel above is outside.
    let (sx, mut sy) = (seed_x, seed_y);
    while inside(sx, sy - 1) {
        sy -= 1;
    }
    // Neighbour directions clockwise from north.
    const DIRS: [(i64, i64); 8] = [
        (0, -1),
        (1, -1),
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
    ];
    let mut contour = Vec::new();
    let (mut x, mut y) = (sx, sy);
    // Backtrack pixel: the outside pixel last examined (north of
    // the start). Scanning resumes clockwise from it.
    let mut back = (sx, sy - 1);
    let max_steps = (w * h * 4 + 16) as usize;
    for _ in 0..max_steps {
        contour.push((x as f64, y as f64));
        let d0 = DIRS
            .iter()
            .position(|d| (x + d.0, y + d.1) == back)
            .unwrap_or(0);
        let mut prev = back;
        let mut found = None;
        for step in 1..=8 {
            let dir = (d0 + step) % 8;
            let n = (x + DIRS[dir].0, y + DIRS[dir].1);
            if inside(n.0, n.1) {
                found = Some((n, prev));
                break;
            }
            prev = n;
        }
        let Some((next, new_back)) = found else {
            break; // isolated pixel
        };
        // Jacob's stopping criterion: re-entering the start
        // pixel from the original direction closes the loop.
        if next == (sx, sy) && new_back == (sx, sy - 1) {
            break;
        }
        x = next.0;
        y = next.1;
        back = new_back;
    }
    contour
}

/// Douglas-Peucker simplification of a closed polygon.
fn simplify_closed(points: &[(f64, f64)], epsilon: f64) -> Vec<(f64, f64)> {
    if points.len() <= 3 {
        return points.to_vec();
    }
    // Split the ring at the point farthest from points[0] so both
    // chains simplify independently.
    let start = points[0];
    let mut far = 0usize;
    let mut far_d = 0.0f64;
    for (i, p) in points.iter().enumerate() {
        let d = (p.0 - start.0).powi(2) + (p.1 - start.1).powi(2);
        if d > far_d {
            far_d = d;
            far = i;
        }
    }
    let chain_a = &points[..=far];
    let mut chain_b: Vec<(f64, f64)> = points[far..].to_vec();
    chain_b.push(points[0]);
    let mut out = douglas_peucker(chain_a, epsilon);
    let b = douglas_peucker(&chain_b, epsilon);
    // Join without duplicating the shared endpoints.
    out.extend_from_slice(&b[1..b.len().saturating_sub(1)]);
    if out.len() < 3 {
        // Degenerate (thin region): fall back to the bounding box.
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in points {
            min_x = min_x.min(p.0);
            min_y = min_y.min(p.1);
            max_x = max_x.max(p.0);
            max_y = max_y.max(p.1);
        }
        return vec![
            (min_x, min_y),
            (max_x, min_y),
            (max_x, max_y),
            (min_x, max_y),
        ];
    }
    out
}

fn douglas_peucker(points: &[(f64, f64)], epsilon: f64) -> Vec<(f64, f64)> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let (a, b) = (points[0], points[points.len() - 1]);
    let mut max_d = 0.0f64;
    let mut max_i = 0usize;
    for (i, p) in points.iter().enumerate().skip(1).take(points.len() - 2) {
        let d = point_line_distance(*p, a, b);
        if d > max_d {
            max_d = d;
            max_i = i;
        }
    }
    if max_d <= epsilon {
        return vec![a, b];
    }
    let mut left = douglas_peucker(&points[..=max_i], epsilon);
    let right = douglas_peucker(&points[max_i..], epsilon);
    left.extend_from_slice(&right[1..]);
    left
}

fn point_line_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    if len2 < 1e-12 {
        return ((p.0 - a.0).powi(2) + (p.1 - a.1).powi(2)).sqrt();
    }
    ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / len2.sqrt()
}
