//! Frame interpolation for slow motion (v0.8.0) plus plate
//! alignment helpers.
//!
//! * [`blend_frames`] — plain cross-dissolve (AE "Frame Blend").
//! * [`flow_interpolate`] — block-matching optical flow
//!   (AE "Pixel Motion"-lite): a coarse-to-fine motion-vector
//!   field warps both neighbours to the intermediate time and
//!   mixes them. No occlusion handling beyond the time-weighted
//!   average, so fast occluders can ghost at their edges.
//! * [`estimate_translation`] — global translation between two
//!   frames, for aligning a background plate to a shot.
//!
//! All three are deterministic: parallel work is partitioned by
//! rows and every output element is computed with the same
//! arithmetic regardless of the thread count.

use kasane_render::Frame;

/// Motion search range for [`flow_interpolate`], in pixels.
/// Motion faster than this between the two source frames is
/// clamped to the range edge and will ghost.
const MAX_MOTION: i64 = 24;
/// Motion-vector grid spacing (and template size), in pixels.
const BLOCK: i64 = 16;

fn sanitize_u(u: f64) -> f64 {
    if u.is_finite() {
        u.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Linear cross-dissolve: `out = (1-u)*a + u*b` per channel
/// (alpha included). `u` is clamped to `0..=1` (non-finite
/// counts as 0). If `b` has different dimensions it is scaled
/// to `a`'s size first; the result always has `a`'s size.
pub fn blend_frames(a: &Frame, b: &Frame, u: f64) -> Frame {
    let u = sanitize_u(u);
    if u <= 0.0 {
        return a.clone();
    }
    let scaled;
    let b = if b.width != a.width || b.height != a.height {
        scaled = b.scaled(a.width, a.height);
        &scaled
    } else {
        b
    };
    if u >= 1.0 {
        return b.clone();
    }
    let (wa, wb) = ((1.0 - u) as f32, u as f32);
    let mut out = a.clone();
    for (o, (x, y)) in out.px.iter_mut().zip(a.px.iter().zip(b.px.iter())) {
        *o = x * wa + y * wb;
    }
    out
}

/// Grayscale view for matching. The value is
/// `(0.85*luma + 0.15) * alpha`, so transparent pixels (0)
/// stay distinguishable from opaque black (0.15) without a
/// separate alpha channel; for opaque frames this is an affine
/// transform of luma, which normalised correlation ignores.
fn gray_u8(frame: &Frame) -> Vec<u8> {
    frame
        .px
        .chunks_exact(4)
        .map(|c| {
            let luma = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
            let v = (0.85 * luma.clamp(0.0, 1.0) + 0.15) * c[3].clamp(0.0, 1.0);
            (v * 255.0).round() as u8
        })
        .collect()
}

/// 2x box downsample of a grayscale image (ceil dimensions).
fn downsample2(gray: &[u8], w: usize, h: usize) -> (Vec<u8>, usize, usize) {
    let (ow, oh) = ((w + 1) / 2, (h + 1) / 2);
    let mut out = vec![0u8; ow * oh];
    for oy in 0..oh {
        for ox in 0..ow {
            let (x0, y0) = (ox * 2, oy * 2);
            let (x1, y1) = ((x0 + 2).min(w), (y0 + 2).min(h));
            let mut sum = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    sum += gray[y * w + x] as u32;
                }
            }
            let n = ((x1 - x0) * (y1 - y0)) as u32;
            out[oy * ow + ox] = ((sum + n / 2) / n) as u8;
        }
    }
    (out, ow, oh)
}

/// Mean absolute difference between the template rectangle
/// `(tx, ty, tw, th)` in `a` and the same rectangle shifted by
/// `(dx, dy)` in `b`, sampling every `stride` pixels. Template
/// pixels whose shifted position leaves `b` are skipped; the
/// candidate is rejected (`None`) when fewer than half of the
/// samples remain. `limit` enables early exit: once the
/// partial sum proves the mean cannot beat `limit`, returns a
/// value `>= limit` without finishing.
#[allow(clippy::too_many_arguments)]
fn block_sad(
    a: &[u8],
    b: &[u8],
    w: i64,
    h: i64,
    tx: i64,
    ty: i64,
    tw: i64,
    th: i64,
    dx: i64,
    dy: i64,
    stride: i64,
    limit: f32,
) -> Option<f32> {
    let cols = (tw + stride - 1) / stride;
    let rows = (th + stride - 1) / stride;
    let total = (cols * rows) as f32;
    if total <= 0.0 {
        return None;
    }
    // Template range whose shifted position stays inside `b`,
    // keeping the sampling phase anchored at (tx, ty).
    let x_lo = tx.max(-dx);
    let x_hi = (tx + tw).min(w - dx);
    let y_lo = ty.max(-dy);
    let y_hi = (ty + th).min(h - dy);
    if x_hi <= x_lo || y_hi <= y_lo {
        return None;
    }
    let first_x = tx + ((x_lo - tx + stride - 1) / stride) * stride;
    let first_y = ty + ((y_lo - ty + stride - 1) / stride) * stride;
    let mut sum = 0u32;
    let mut count = 0u32;
    let mut y = first_y;
    while y < y_hi {
        let a_row = (y * w) as usize;
        let b_row = ((y + dy) * w) as usize;
        let mut x = first_x;
        while x < x_hi {
            sum +=
                (a[a_row + x as usize] as i32 - b[b_row + (x + dx) as usize] as i32).unsigned_abs();
            count += 1;
            x += stride;
        }
        if sum as f32 >= limit * total {
            return Some(sum as f32 / total);
        }
        y += stride;
    }
    if (count as f32) < total * 0.5 {
        return None;
    }
    Some(sum as f32 / count as f32)
}

/// Best motion vector for one block: coarse search on the
/// half-resolution images (offsets in 2px steps over
/// ±[`MAX_MOTION`]), then a full-resolution refinement within
/// ±2px of the coarse winner. Returns `(vx, vy, conf_x,
/// conf_y)` where the vector points from `a` to `b` (a point
/// at `p` in `a` sits at `p + v` in `b`) and the confidences
/// are 0..=1 per component (see the gradient-energy note at
/// the end of the function).
#[allow(clippy::too_many_arguments)]
fn match_block(
    a: &[u8],
    b: &[u8],
    a_half: &[u8],
    b_half: &[u8],
    w: i64,
    h: i64,
    hw: i64,
    hh: i64,
    bx: i64,
    by: i64,
    coarse_offsets: &[(i64, i64)],
) -> (f32, f32, f32, f32) {
    let x0 = bx * BLOCK;
    let y0 = by * BLOCK;
    let tw = BLOCK.min(w - x0);
    let th = BLOCK.min(h - y0);

    // Small penalty per pixel of motion: in flat areas every
    // candidate matches equally well, and zero motion is the
    // least surprising answer (diffusion later overwrites flat
    // blocks with their neighbours' motion when that differs).
    const PENALTY: f32 = 0.02;

    // Stage 1: half resolution, template is the block halved.
    let (hx, hy) = (x0 / 2, y0 / 2);
    let htw = ((x0 + tw + 1) / 2 - hx).max(1);
    let hth = ((y0 + th + 1) / 2 - hy).max(1);
    let (mut best_dx, mut best_dy) = (0i64, 0i64);
    let mut best_cost = f32::INFINITY;
    for &(dx, dy) in coarse_offsets {
        let penalty = PENALTY * 2.0 * (dx.abs() + dy.abs()) as f32;
        let limit = best_cost - penalty;
        if limit <= 0.0 {
            continue;
        }
        if let Some(sad) = block_sad(a_half, b_half, hw, hh, hx, hy, htw, hth, dx, dy, 1, limit) {
            let cost = sad + penalty;
            if cost < best_cost {
                best_cost = cost;
                best_dx = dx * 2;
                best_dy = dy * 2;
            }
        }
    }

    // Stage 2: full resolution around the coarse winner,
    // template sampled every 2px.
    let (cx, cy) = (best_dx, best_dy);
    let mut best_sad = f32::INFINITY;
    best_cost = f32::INFINITY;
    for ring in 0..=4i64 {
        for oy in -2..=2i64 {
            for ox in -2..=2i64 {
                if ox.abs() + oy.abs() != ring {
                    continue;
                }
                let (dx, dy) = (cx + ox, cy + oy);
                if dx.abs() > MAX_MOTION || dy.abs() > MAX_MOTION {
                    continue;
                }
                let penalty =
                    PENALTY * (dx.abs() + dy.abs()) as f32 + 0.01 * (ox.abs() + oy.abs()) as f32;
                let limit = best_cost - penalty;
                if limit <= 0.0 {
                    continue;
                }
                if let Some(sad) = block_sad(a, b, w, h, x0, y0, tw, th, dx, dy, 2, limit) {
                    let cost = sad + penalty;
                    if cost < best_cost {
                        best_cost = cost;
                        best_sad = sad;
                        best_dx = dx;
                        best_dy = dy;
                    }
                }
            }
        }
    }
    if !best_sad.is_finite() {
        return (0.0, 0.0, 0.0, 0.0);
    }

    // Confidence per component from gradient energy: motion
    // along x is only observable where the template has
    // vertical edges (|dI/dx| large), motion along y where it
    // has horizontal edges — the aperture problem. A flat
    // block, or the flat interior of a moving object bounded
    // only by a horizontal edge, gets ~0 x-confidence and
    // diffusion fills its vx from neighbours, while a textured
    // static background anchors both components at zero. The
    // match quality scales both down when even the best
    // candidate matched poorly (occlusion, out of range).
    let (mut gx_sum, mut gy_sum, mut n) = (0f32, 0f32, 0f32);
    let mut y = y0;
    while y < y0 + th {
        let mut x = x0;
        while x < x0 + tw {
            let i = (y * w + x) as usize;
            if x + 1 < w {
                gx_sum += (a[i + 1] as f32 - a[i] as f32).abs();
            }
            if y + 1 < h {
                gy_sum += (a[i + w as usize] as f32 - a[i] as f32).abs();
            }
            n += 1.0;
            x += 2;
        }
        y += 2;
    }
    let n = n.max(1.0);
    let quality = (-best_sad / 24.0).exp();
    let conf_x = ((gx_sum / n) / (gx_sum / n + 8.0) * quality).clamp(0.0, 1.0);
    let conf_y = ((gy_sum / n) / (gy_sum / n + 8.0) * quality).clamp(0.0, 1.0);
    (best_dx as f32, best_dy as f32, conf_x, conf_y)
}

/// Fill low-confidence vector components from their
/// neighbours (confidence-weighted diffusion, double-buffered
/// so the result is order-independent). Components with
/// confidence >= 0.35 are anchored and never move — textured
/// static background and well-observed object motion stay
/// exact — while flat interiors (confidence ~0) inherit the
/// surrounding motion: a moving object's interior takes the
/// object's vector, flat sky takes the camera pan. Iterations
/// are capped so motion does not bleed across the whole frame.
fn diffuse_vectors(vectors: &mut [(f32, f32)], confidence: &[(f32, f32)], gw: usize, gh: usize) {
    if gw == 0 || gh == 0 {
        return;
    }
    const ANCHOR: f32 = 0.35;
    let mut next = vectors.to_vec();
    for _ in 0..20 {
        let mut max_change = 0f32;
        for by in 0..gh {
            for bx in 0..gw {
                let i = by * gw + bx;
                let mut v = vectors[i];
                for comp in 0..2 {
                    let conf = if comp == 0 {
                        confidence[i].0
                    } else {
                        confidence[i].1
                    };
                    if conf >= ANCHOR {
                        continue;
                    }
                    let w_self = 0.1 + 4.0 * conf * conf;
                    let self_val = if comp == 0 {
                        vectors[i].0
                    } else {
                        vectors[i].1
                    };
                    let (mut sum, mut wsum) = (self_val * w_self, w_self);
                    for (nx, ny) in [
                        (bx.wrapping_sub(1), by),
                        (bx + 1, by),
                        (bx, by.wrapping_sub(1)),
                        (bx, by + 1),
                    ] {
                        if nx < gw && ny < gh {
                            let j = ny * gw + nx;
                            let nconf = if comp == 0 {
                                confidence[j].0
                            } else {
                                confidence[j].1
                            };
                            let w = 0.05 + nconf;
                            let nval = if comp == 0 {
                                vectors[j].0
                            } else {
                                vectors[j].1
                            };
                            sum += nval * w;
                            wsum += w;
                        }
                    }
                    let filled = sum / wsum;
                    if comp == 0 {
                        max_change = max_change.max((filled - v.0).abs());
                        v.0 = filled;
                    } else {
                        max_change = max_change.max((filled - v.1).abs());
                        v.1 = filled;
                    }
                }
                next[i] = v;
            }
        }
        vectors.copy_from_slice(&next);
        if max_change < 0.01 {
            break;
        }
    }
}

fn thread_count(pixels: usize) -> usize {
    if pixels < 160_000 {
        return 1;
    }
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 8)
}

/// Optical-flow interpolation between `a` (time 0) and `b`
/// (time 1) at fractional time `u` (clamped to `0..=1`).
///
/// A 16px block-matching field (search ±24px, coarse-to-fine)
/// estimates where each part of `a` moved in `b`; the output
/// samples `a` at `p - u*v` and `b` at `p + (1-u)*v` with the
/// per-pixel vector bilinearly interpolated from block
/// centres, then mixes `(1-u)*a_warp + u*b_warp`. Sample
/// coordinates are clamped to the frame edge (border
/// replication, no transparent fringe on full-frame video).
/// If `b` has different dimensions it is scaled to `a` first.
///
/// Limits: motion beyond ±24px/frame, rotation/scale within a
/// block, and occlusions are approximated — expect ghosting
/// there rather than a clean plate. 720p takes a few hundred
/// milliseconds (row-parallel, deterministic).
pub fn flow_interpolate(a: &Frame, b: &Frame, u: f64) -> Frame {
    let u = sanitize_u(u);
    if u <= 0.0 {
        return a.clone();
    }
    let scaled;
    let b = if b.width != a.width || b.height != a.height {
        scaled = b.scaled(a.width, a.height);
        &scaled
    } else {
        b
    };
    if u >= 1.0 {
        return b.clone();
    }
    let (w, h) = (a.width as i64, a.height as i64);
    if w <= 0 || h <= 0 {
        return a.clone();
    }
    let gray_a = gray_u8(a);
    let gray_b = gray_u8(b);
    let (a_half, hw, hh) = downsample2(&gray_a, w as usize, h as usize);
    let (b_half, _, _) = downsample2(&gray_b, w as usize, h as usize);
    let (hw, hh) = (hw as i64, hh as i64);

    // Coarse candidates centre-out: static blocks find their
    // (near-)zero winner first, so the SAD early-exit rejects
    // the remaining candidates after a few samples.
    let half_range = MAX_MOTION / 2;
    let mut coarse_offsets: Vec<(i64, i64)> = Vec::new();
    for dy in -half_range..=half_range {
        for dx in -half_range..=half_range {
            coarse_offsets.push((dx, dy));
        }
    }
    coarse_offsets.sort_by_key(|&(dx, dy)| (dx.abs() + dy.abs(), dy, dx));

    let gw = ((w + BLOCK - 1) / BLOCK) as usize;
    let gh = ((h + BLOCK - 1) / BLOCK) as usize;
    let mut vectors = vec![(0f32, 0f32); gw * gh];
    let mut confidence = vec![(0f32, 0f32); gw * gh];

    // Block matching, partitioned by block rows.
    let threads = thread_count((w * h) as usize).min(gh.max(1));
    if threads <= 1 {
        for by in 0..gh {
            for bx in 0..gw {
                let (vx, vy, conf_x, conf_y) = match_block(
                    &gray_a,
                    &gray_b,
                    &a_half,
                    &b_half,
                    w,
                    h,
                    hw,
                    hh,
                    bx as i64,
                    by as i64,
                    &coarse_offsets,
                );
                vectors[by * gw + bx] = (vx, vy);
                confidence[by * gw + bx] = (conf_x, conf_y);
            }
        }
    } else {
        let rows_per = (gh + threads - 1) / threads;
        std::thread::scope(|scope| {
            let mut vec_rest: &mut [(f32, f32)] = &mut vectors;
            let mut conf_rest: &mut [(f32, f32)] = &mut confidence;
            let mut start_row = 0usize;
            while start_row < gh {
                let rows = rows_per.min(gh - start_row);
                let (vec_chunk, vec_tail) = vec_rest.split_at_mut(rows * gw);
                let (conf_chunk, conf_tail) = conf_rest.split_at_mut(rows * gw);
                vec_rest = vec_tail;
                conf_rest = conf_tail;
                let (gray_a, gray_b, a_half, b_half) = (&gray_a, &gray_b, &a_half, &b_half);
                let coarse_offsets = &coarse_offsets;
                scope.spawn(move || {
                    for r in 0..rows {
                        let by = start_row + r;
                        for bx in 0..gw {
                            let (vx, vy, conf_x, conf_y) = match_block(
                                gray_a,
                                gray_b,
                                a_half,
                                b_half,
                                w,
                                h,
                                hw,
                                hh,
                                bx as i64,
                                by as i64,
                                coarse_offsets,
                            );
                            vec_chunk[r * gw + bx] = (vx, vy);
                            conf_chunk[r * gw + bx] = (conf_x, conf_y);
                        }
                    }
                });
                start_row += rows;
            }
        });
    }

    diffuse_vectors(&mut vectors, &confidence, gw, gh);

    // Warp + mix, partitioned by pixel rows.
    let mut out = Frame::new(a.width, a.height);
    let (uf, wa, wb) = (u as f32, (1.0 - u) as f32, u as f32);
    let warp_rows = |px: &mut [f32], y_start: i64, rows: i64| {
        for r in 0..rows {
            let y = y_start + r;
            // Bilinear weights over block centres (centre of
            // block i sits at i*BLOCK + (BLOCK-1)/2).
            let gy = ((y as f32 - (BLOCK as f32 - 1.0) / 2.0) / BLOCK as f32)
                .clamp(0.0, (gh - 1) as f32);
            let by0 = gy.floor() as usize;
            let by1 = (by0 + 1).min(gh - 1);
            let fy = gy - by0 as f32;
            for x in 0..w {
                let gx = ((x as f32 - (BLOCK as f32 - 1.0) / 2.0) / BLOCK as f32)
                    .clamp(0.0, (gw - 1) as f32);
                let bx0 = gx.floor() as usize;
                let bx1 = (bx0 + 1).min(gw - 1);
                let fx = gx - bx0 as f32;
                let v00 = vectors[by0 * gw + bx0];
                let v10 = vectors[by0 * gw + bx1];
                let v01 = vectors[by1 * gw + bx0];
                let v11 = vectors[by1 * gw + bx1];
                let vx = (v00.0 * (1.0 - fx) + v10.0 * fx) * (1.0 - fy)
                    + (v01.0 * (1.0 - fx) + v11.0 * fx) * fy;
                let vy = (v00.1 * (1.0 - fx) + v10.1 * fx) * (1.0 - fy)
                    + (v01.1 * (1.0 - fx) + v11.1 * fx) * fy;
                let ax = (x as f32 - uf * vx).clamp(0.0, (w - 1) as f32);
                let ay = (y as f32 - uf * vy).clamp(0.0, (h - 1) as f32);
                let bx = (x as f32 + (1.0 - uf) * vx).clamp(0.0, (w - 1) as f32);
                let by = (y as f32 + (1.0 - uf) * vy).clamp(0.0, (h - 1) as f32);
                let pa = a.sample(ax as f64, ay as f64);
                let pb = b.sample(bx as f64, by as f64);
                let i = ((r * w + x) * 4) as usize;
                for c in 0..4 {
                    px[i + c] = pa[c] * wa + pb[c] * wb;
                }
            }
        }
    };
    if threads <= 1 {
        warp_rows(&mut out.px, 0, h);
    } else {
        let rows_per = ((h as usize + threads - 1) / threads) as i64;
        std::thread::scope(|scope| {
            let mut rest: &mut [f32] = &mut out.px;
            let mut y_start = 0i64;
            while y_start < h {
                let rows = rows_per.min(h - y_start);
                let (chunk, tail) = rest.split_at_mut((rows * w * 4) as usize);
                rest = tail;
                let warp_rows = &warp_rows;
                scope.spawn(move || warp_rows(chunk, y_start, rows));
                y_start += rows;
            }
        });
    }
    out
}

/// Box-downsampled grayscale (f32, 0..=1) at integer `factor`.
fn gray_downsampled(frame: &Frame, factor: i64) -> (Vec<f32>, i64, i64) {
    let (w, h) = (frame.width as i64, frame.height as i64);
    let ow = ((w + factor - 1) / factor).max(1);
    let oh = ((h + factor - 1) / factor).max(1);
    let mut out = vec![0f32; (ow * oh) as usize];
    for oy in 0..oh {
        for ox in 0..ow {
            let (x0, y0) = (ox * factor, oy * factor);
            let (x1, y1) = ((x0 + factor).min(w), (y0 + factor).min(h));
            let mut sum = 0f32;
            for y in y0..y1 {
                let row = (y * w * 4) as usize;
                for x in x0..x1 {
                    let i = row + (x * 4) as usize;
                    let c = &frame.px[i..i + 4];
                    let luma = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                    sum += (0.85 * luma.clamp(0.0, 1.0) + 0.15) * c[3].clamp(0.0, 1.0);
                }
            }
            out[(oy * ow + ox) as usize] = sum / ((x1 - x0) * (y1 - y0)) as f32;
        }
    }
    (out, ow, oh)
}

/// Exhaustive normalised-cross-correlation search for the
/// content displacement `s` (where `b(p + s) ~= a(p)`) around
/// `center` within `radius`, at one pyramid level. The template
/// is the largest rectangle of `a` valid for every candidate,
/// subsampled to at most `sample_cap` points. Returns the best
/// displacement, its NCC score (-1..=1), and the score grid
/// (row-major over the candidate range) for sub-pixel
/// refinement. `None` when the template is flat (no signal).
#[allow(clippy::too_many_arguments)]
fn search_translation(
    gray_a: &[f32],
    gray_b: &[f32],
    w: i64,
    h: i64,
    center: (i64, i64),
    radius: (i64, i64),
    sample_cap: usize,
) -> Option<((i64, i64), f64, Vec<f64>, (i64, i64))> {
    let (min_sx, max_sx) = (center.0 - radius.0, center.0 + radius.0);
    let (min_sy, max_sy) = (center.1 - radius.1, center.1 + radius.1);
    let x_lo = (-min_sx).max(0);
    let x_hi = (w - 1 - max_sx).min(w - 1);
    let y_lo = (-min_sy).max(0);
    let y_hi = (h - 1 - max_sy).min(h - 1);
    if x_hi - x_lo < 7 || y_hi - y_lo < 7 {
        return None;
    }
    let area = ((x_hi - x_lo + 1) * (y_hi - y_lo + 1)) as usize;
    let stride = (((area as f64 / sample_cap as f64).sqrt().ceil() as i64).max(1)).min(16);

    // Template samples with mean removed.
    let mut samples: Vec<(i64, i64, f32)> = Vec::new();
    let mut mean = 0f64;
    let mut y = y_lo;
    while y <= y_hi {
        let mut x = x_lo;
        while x <= x_hi {
            let v = gray_a[(y * w + x) as usize];
            samples.push((x, y, v));
            mean += v as f64;
            x += stride;
        }
        y += stride;
    }
    let n = samples.len() as f64;
    mean /= n;
    let mut var_t = 0f64;
    for s in samples.iter_mut() {
        s.2 -= mean as f32;
        var_t += (s.2 as f64).powi(2);
    }
    if var_t / n < 1e-8 {
        return None; // flat template: translation is unobservable
    }

    let cols = (2 * radius.0 + 1) as usize;
    let rows = (2 * radius.1 + 1) as usize;
    let mut grid = vec![f64::NEG_INFINITY; cols * rows];
    let (mut best, mut best_score, mut best_adj) =
        ((0i64, 0i64), f64::NEG_INFINITY, f64::NEG_INFINITY);
    for sy in min_sy..=max_sy {
        for sx in min_sx..=max_sx {
            let (mut sum_b, mut sum_b2, mut cov) = (0f64, 0f64, 0f64);
            for &(x, y, t) in &samples {
                let v = gray_b[((y + sy) * w + (x + sx)) as usize] as f64;
                sum_b += v;
                sum_b2 += v * v;
                cov += t as f64 * v;
            }
            let var_b = sum_b2 - sum_b * sum_b / n;
            let score = if var_b > 1e-12 {
                cov / (var_t.sqrt() * var_b.sqrt())
            } else {
                -1.0
            };
            grid[((sy - min_sy) as usize) * cols + (sx - min_sx) as usize] = score;
            // Tiny preference for smaller shifts breaks ties in
            // periodic textures toward the least correction.
            let adj = score - 0.00005 * (sx.abs() + sy.abs()) as f64;
            if adj > best_adj {
                best_adj = adj;
                best_score = score;
                best = (sx, sy);
            }
        }
    }
    Some((best, best_score, grid, (min_sx, min_sy)))
}

/// Estimate the global translation that aligns `b` onto `a`,
/// for plate work (e.g. nudging a freeze-frame background
/// plate to match the shot it was taken from).
///
/// Returns `(dx, dy, score)` where `(dx, dy)` is the offset to
/// **add to `b`'s placement** — i.e. add it to the plate
/// layer's position, or sample `b` at `(x - dx, y - dy)` — so
/// that `b`'s content lands where `a`'s content is. Sign
/// example: if the same feature sits 10px further right in `b`
/// than in `a`, the result is `dx = -10` (move `b` left by
/// 10). `score` is the normalised cross-correlation at the
/// best alignment, -1..=1 (1 = identical up to brightness);
/// treat anything under ~0.5 as "no reliable alignment".
///
/// Method: exhaustive NCC search on a downsampled pyramid
/// (coarse range about ±1/6 of the frame size), refined level
/// by level to full resolution with parabolic sub-pixel
/// refinement. If `b` has different dimensions it is scaled
/// to `a` first. Flat frames carry no alignment signal and
/// return `(0, 0, score)` with the score from mean brightness.
pub fn estimate_translation(a: &Frame, b: &Frame) -> (f64, f64, f64) {
    let scaled;
    let b = if b.width != a.width || b.height != a.height {
        scaled = b.scaled(a.width, a.height);
        &scaled
    } else {
        b
    };
    let (w, h) = (a.width as i64, a.height as i64);
    if w < 16 || h < 16 {
        return (0.0, 0.0, 0.0);
    }

    // Coarsest level: longest side ~192px, search ±32 there
    // (about ±1/6 of the frame), bounded so a usable template
    // rectangle remains.
    let mut factor = ((w.max(h) + 191) / 192).max(1);
    let (gray_a, lw, lh) = gray_downsampled(a, factor);
    let (gray_b, _, _) = gray_downsampled(b, factor);
    let radius = (32.min(lw / 4).max(1), 32.min(lh / 4).max(1));
    let Some((mut shift, mut score, mut grid, mut grid_min)) =
        search_translation(&gray_a, &gray_b, lw, lh, (0, 0), radius, 8_000)
    else {
        // Flat (or near-flat) reference: no observable shift.
        let mean = |g: &[f32]| g.iter().sum::<f32>() as f64 / g.len().max(1) as f64;
        let s = (1.0 - (mean(&gray_a) - mean(&gray_b)).abs()).clamp(0.0, 1.0);
        return (0.0, 0.0, s);
    };
    let mut grid_radius = radius;

    // Refine toward full resolution.
    while factor > 1 {
        let next = (factor / 2).max(1);
        let center = (
            (shift.0 as f64 * factor as f64 / next as f64).round() as i64,
            (shift.1 as f64 * factor as f64 / next as f64).round() as i64,
        );
        let r = ((factor as f64 / next as f64).ceil() as i64 + 1).max(2);
        let (ga, nw, nh) = gray_downsampled(a, next);
        let (gb, _, _) = gray_downsampled(b, next);
        match search_translation(&ga, &gb, nw, nh, center, (r, r), 60_000) {
            Some((s, sc, g, gmin)) => {
                shift = s;
                score = sc;
                grid = g;
                grid_min = gmin;
                grid_radius = (r, r);
            }
            None => break,
        }
        factor = next;
    }
    // Parabolic sub-pixel refinement on the finest grid.
    let cols = (2 * grid_radius.0 + 1) as usize;
    let at = |sx: i64, sy: i64| -> Option<f64> {
        let (gx, gy) = (sx - grid_min.0, sy - grid_min.1);
        if gx < 0 || gy < 0 || gx as usize >= cols || gy as usize >= grid.len() / cols.max(1) {
            None
        } else {
            Some(grid[gy as usize * cols + gx as usize])
        }
    };
    let refine = |c: f64, l: Option<f64>, r: Option<f64>| -> f64 {
        match (l, r) {
            (Some(l), Some(r)) if l.is_finite() && r.is_finite() => {
                let denom = l - 2.0 * c + r;
                if denom.abs() < 1e-12 {
                    0.0
                } else {
                    (0.5 * (l - r) / denom).clamp(-0.5, 0.5)
                }
            }
            _ => 0.0,
        }
    };
    let sub_x = refine(score, at(shift.0 - 1, shift.1), at(shift.0 + 1, shift.1));
    let sub_y = refine(score, at(shift.0, shift.1 - 1), at(shift.0, shift.1 + 1));
    // Internal `shift` is where b's content sits relative to a;
    // the offset to add to b's placement is its negation.
    let scale = factor as f64;
    (
        -(shift.0 as f64 + sub_x) * scale,
        -(shift.1 as f64 + sub_y) * scale,
        score.clamp(-1.0, 1.0),
    )
}
