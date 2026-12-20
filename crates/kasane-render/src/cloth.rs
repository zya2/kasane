//! Cloth simulation effect (v0.9): a Verlet particle grid over
//! the layer rect, distance constraints (structural / shear /
//! bending), gravity + wind with an aerodynamic normal term and
//! deterministic turbulence, rasterised as textured triangles
//! with a depth buffer so folds self-overlap correctly.
//!
//! Time model: `t` is layer-local **frames** (like every other
//! effect; Property keyframes are in frames). The simulation
//! clock is `(t - 開始フレーム) / fps` seconds where fps is the
//! comp frame rate (v0.10; 30 when unknown), integrated at a
//! fixed `dt = 1/60`, so the same `t` always produces
//! bit-identical pixels regardless of scrub history. There is
//! no 30 s cap any more: long comps keep simulating, with
//! periodic checkpoints so scrubbing back into a long history
//! resumes near the target instead of recomputing from frame 0.
//! Force parameters are evaluated at the frame time of each
//! step, so keyframed wind/gravity/... act over the whole
//! history, not just at the displayed frame.
//!
//! v0.10 fixes: self-collision (spatial-hash particle repulsion
//! so folds cannot pass through each other), a hard stretch
//! limit (strong wind + low stiffness no longer stretches or
//! flips the cloth), silhouette boundary subdivision (the
//! alpha edge is meshed 2x/4x finer instead of stair-stepping
//! at grid-cell scale), alpha-topology reuse/transfer for
//! video layers (a changing alpha shape no longer restarts
//! the whole history every frame), per-array-copy phase
//! offsets, and direct comp-space rasterisation with the
//! shared 3D depth buffer (cloth intersects planes/models
//! per-pixel instead of as one flat quad).
//!
//! A thread-local cache keeps the integrated state per effect:
//! playing forward continues from the cached step, scrubbing
//! backwards (or any key change) recomputes from the start
//! frame. Both paths run the identical step sequence, so results
//! are bit-identical either way. The key covers the effect id,
//! layer size, grid, pin mode + free pins, seed, start frame,
//! the alpha topology hash and a hash of the full parameter
//! structure (so editing a static wind value invalidates the
//! cached history instead of silently keeping the old one).
//!
//! Alpha shape: a particle is *active* when the source alpha
//! near its rest position exceeds 0.05 (centre and half-cell
//! neighbours, so glyph edges stay connected). Constraints only
//! join active particles, so transparent regions never drag the
//! cloth; triangles whose centroid alpha is ~0 are not drawn.
//! Disconnected alpha islands (separate glyphs) simulate as
//! separate pieces of cloth.
//!
//! Region mask (適用範囲 上/下/範囲ぼかし, normalised Y): each
//! particle row gets a mobility weight in 0..1 — 0 outside the
//! region (held at rest, like a pin), 1 inside, smoothstepped
//! over the feather width at each edge. The weight scales the
//! applied acceleration and the constraint-correction fraction,
//! so a hem or hair region flutters while the body stays put
//! and the boundary blends instead of creasing. The defaults
//! (上=0, 下=1) give weight 1 everywhere.

use crate::frame::Frame;
use kasane_core::{BlendMode, CameraBasis, Effect, Mat4, Vec3};
use std::collections::HashMap;
use std::cell::RefCell;

// Parameter indices (fixed by EffectKind::Cloth::param_defs).
const P_WIND_X: usize = 0;
const P_WIND_Y: usize = 1;
const P_WIND_Z: usize = 2;
const P_TURBULENCE: usize = 3;
const P_GRAVITY: usize = 4;
const P_STIFFNESS: usize = 5;
const P_DAMPING: usize = 6;
const P_MASS: usize = 7;
const P_PIN_MODE: usize = 8;
const P_PIN_RELEASE: usize = 9;
const P_START: usize = 10;
const P_GRID: usize = 11;
const P_SEED: usize = 12;
const P_SHADING: usize = 13;
const P_VEL_X: usize = 14;
const P_VEL_Y: usize = 15;
const P_VEL_Z: usize = 16;
// 17 = 余白 (margin; consumed by the renderer's pad calculation)
const P_UNDULATION: usize = 18;
const P_REGION_TOP: usize = 19;
const P_REGION_BOTTOM: usize = 20;
const P_REGION_FEATHER: usize = 21;
const P_REGION_MODE: usize = 22;
// v0.10 appended parameters.
const P_SELF_COLLISION: usize = 23;
const P_MAX_STRETCH: usize = 24;
const P_BOUNDARY_SMOOTH: usize = 25;
const P_COLLISION_THICKNESS: usize = 26;

/// Rendering context the renderer supplies per layer/copy:
/// comp frame rate (sim clock) and a cloth phase offset in
/// frames (3D array copies evaluate cloth at t + phase so they
/// do not undulate in lockstep).
#[derive(Debug, Clone, Copy)]
pub struct ClothContext {
    pub fps: f64,
    pub phase_frames: f64,
}

impl Default for ClothContext {
    fn default() -> Self {
        ClothContext { fps: 30.0, phase_frames: 0.0 }
    }
}

impl ClothContext {
    fn sane_fps(self) -> f64 {
        if self.fps.is_finite() && self.fps > 0.0 {
            self.fps.clamp(1.0, 240.0)
        } else {
            30.0
        }
    }
    fn sane_phase(self) -> f64 {
        if self.phase_frames.is_finite() {
            self.phase_frames.clamp(-36000.0, 36000.0)
        } else {
            0.0
        }
    }
}

/// Fixed integration step (seconds).
const DT: f64 = 1.0 / 60.0;
/// Safety bound on integrated history (30 minutes of sim).
/// Normal long comps never reach it; it only stops a corrupt
/// playhead (t = 1e9) from integrating forever.
const MAX_STEPS: usize = 60 * 60 * 30;
/// Checkpoint interval (steps): scrubbing back resumes from
/// the nearest checkpoint at or before the target.
const CHECKPOINT_EVERY: usize = 600;
/// Checkpoints retained per simulation (oldest dropped; the
/// start state is always recomputable).
const CHECKPOINT_CAP: usize = 96;
/// Constraint solver iterations per step.
const SOLVER_ITERS: usize = 4;
/// Weak-perspective focal length (px) for the z scale.
const FOCAL: f64 = 1200.0;
/// Cached simulations kept per thread.
const CACHE_CAP: usize = 32;

/// Parameter value at frame time `t`, falling back to the
/// declared default when the parameter is missing (older files
/// that predate a parameter, before io sanitisation pads them).
fn param(effect: &Effect, idx: usize, t: f64) -> f64 {
    match effect.params.get(idx) {
        Some(p) => {
            let v = p.prop.eval(t);
            if v.is_finite() {
                v
            } else {
                0.0
            }
        }
        None => effect
            .kind
            .param_defs()
            .get(idx)
            .map(|d| d.1)
            .unwrap_or(0.0),
    }
}

#[derive(PartialEq)]
struct CacheKey {
    effect_id: u64,
    layer_w: u32,
    layer_h: u32,
    cells_x: usize,
    cells_y: usize,
    pin_mode: i64,
    seed_bits: u64,
    start_bits: u64,
    alpha_hash: u64,
    params_hash: u64,
    fps_bits: u64,
    phase_bits: u64,
}

impl CacheKey {
    /// Same simulation identity ignoring the alpha topology
    /// (video layers whose alpha shape changes per frame).
    fn same_base(&self, other: &CacheKey) -> bool {
        self.effect_id == other.effect_id
            && self.layer_w == other.layer_w
            && self.layer_h == other.layer_h
            && self.cells_x == other.cells_x
            && self.cells_y == other.cells_y
            && self.pin_mode == other.pin_mode
            && self.seed_bits == other.seed_bits
            && self.start_bits == other.start_bits
            && self.params_hash == other.params_hash
            && self.fps_bits == other.fps_bits
            && self.phase_bits == other.phase_bits
    }
}

struct Constraint {
    a: usize,
    b: usize,
    rest: f64,
    /// Stiffness multiplier: structural 1, shear 0.9, bending 0.35.
    factor: f64,
    /// Correction fractions for a/b while pins are held (0 for a
    /// pinned end, 1 for the free end of a pinned constraint,
    /// 0.5/0.5 otherwise). After pin release both are 0.5.
    fa: f64,
    fb: f64,
    /// Structural (grid edge) constraints get the hard stretch
    /// limit; shear/bending do not.
    structural: bool,
}

struct Checkpoint {
    steps: usize,
    pos: Vec<[f64; 3]>,
    prev: Vec<[f64; 3]>,
}

struct Sim {
    key: CacheKey,
    cols: usize,
    rows: usize,
    pos: Vec<[f64; 3]>,
    prev: Vec<[f64; 3]>,
    rest: Vec<[f64; 3]>,
    active: Vec<bool>,
    pinned: Vec<bool>,
    constraints: Vec<Constraint>,
    steps_done: usize,
    start_frame: f64,
    seed: f64,
    fps: f64,
    checkpoints: Vec<Checkpoint>,
}

thread_local! {
    static CLOTH_CACHE: RefCell<Vec<Sim>> = RefCell::new(Vec::new());
}

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Hash of the full parameter structure (static values, keyframe
/// times/values/interpolation/tangents, expressions) plus the
/// free pins. Keyframed values changing with `t` do not change
/// this hash; editing any value does.
fn params_hash(effect: &Effect) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for p in &effect.params {
        h = fnv(h, &p.prop.value.to_bits().to_le_bytes());
        h = fnv(h, &[p.prop.animated as u8]);
        for kf in &p.prop.keyframes {
            h = fnv(h, &kf.time.to_bits().to_le_bytes());
            h = fnv(h, &kf.value.to_bits().to_le_bytes());
            h = fnv(h, &[kf.interp as u8]);
            for tan in [kf.in_tangent, kf.out_tangent] {
                match tan {
                    Some(t) => {
                        h = fnv(h, &[1]);
                        h = fnv(h, &t.dt.to_bits().to_le_bytes());
                        h = fnv(h, &t.dv.to_bits().to_le_bytes());
                    }
                    None => h = fnv(h, &[0]),
                }
            }
        }
        if let Some(expr) = &p.prop.expression {
            h = fnv(h, expr.as_bytes());
        }
    }
    for pin in &effect.cloth_pins {
        h = fnv(h, &pin[0].to_bits().to_le_bytes());
        h = fnv(h, &pin[1].to_bits().to_le_bytes());
    }
    h
}

/// Grid dimensions: `グリッド` is the horizontal cell count; the
/// vertical count follows the layer aspect ratio.
fn grid_dims(effect: &Effect, layer_w: u32, layer_h: u32, t: f64) -> (usize, usize) {
    let cells_x = param(effect, P_GRID, t).round().clamp(4.0, 64.0) as usize;
    let aspect = layer_h.max(1) as f64 / layer_w.max(1) as f64;
    let mut cells_y = (cells_x as f64 * aspect).round().clamp(1.0, 96.0) as usize;
    // Bound the particle count for extreme aspect ratios.
    while (cells_x + 1) * (cells_y + 1) > 8192 && cells_y > 1 {
        cells_y -= 1;
    }
    (cells_x, cells_y)
}

fn build_sim(effect: &Effect, layer_w: u32, layer_h: u32, key: CacheKey, active: Vec<bool>, fps: f64) -> Sim {
    let (cells_x, cells_y) = (key.cells_x, key.cells_y);
    let (cols, rows) = (cells_x + 1, cells_y + 1);
    let start_frame = f64::from_bits(key.start_bits);
    let seed = f64::from_bits(key.seed_bits);
    let pin_mode = key.pin_mode;

    let (lw, lh) = ((layer_w.max(2) - 1) as f64, (layer_h.max(2) - 1) as f64);
    let mut rest = Vec::with_capacity(cols * rows);
    for j in 0..rows {
        for i in 0..cols {
            rest.push([
                i as f64 / cells_x as f64 * lw,
                j as f64 / cells_y as f64 * lh,
                0.0,
            ]);
        }
    }
    // Initial velocity (px/s), evaluated at the start frame.
    let v0 = [
        param(effect, P_VEL_X, start_frame),
        param(effect, P_VEL_Y, start_frame),
        param(effect, P_VEL_Z, start_frame),
    ];
    let pos = rest.clone();
    let prev: Vec<[f64; 3]> = rest
        .iter()
        .map(|p| [p[0] - v0[0] * DT, p[1] - v0[1] * DT, p[2] - v0[2] * DT])
        .collect();

    let mut pinned = vec![false; cols * rows];
    let mut pin = |i: usize, j: usize| pinned[j * cols + i] = true;
    match pin_mode {
        1 => {
            for i in 0..cols {
                pin(i, 0)
            }
        }
        2 => {
            for j in 0..rows {
                pin(0, j)
            }
        }
        3 => {
            for j in 0..rows {
                pin(cols - 1, j)
            }
        }
        4 => {
            for i in 0..cols {
                pin(i, rows - 1)
            }
        }
        5 => {
            pin(0, 0);
            pin(cols - 1, 0);
            pin(0, rows - 1);
            pin(cols - 1, rows - 1);
        }
        _ => {}
    }
    for p in &effect.cloth_pins {
        if p.iter().all(|v| v.is_finite()) {
            let i = (p[0].clamp(0.0, 1.0) * cells_x as f64).round() as usize;
            let j = (p[1].clamp(0.0, 1.0) * cells_y as f64).round() as usize;
            pin(i.min(cols - 1), j.min(rows - 1));
        }
    }

    let idx = |i: usize, j: usize| j * cols + i;
    let mut constraints = Vec::new();
    let add = |a: usize, b: usize, factor: f64, structural: bool, constraints: &mut Vec<Constraint>| {
        if active[a] && active[b] {
            let d = [
                rest[b][0] - rest[a][0],
                rest[b][1] - rest[a][1],
                rest[b][2] - rest[a][2],
            ];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if len > 1e-9 {
                let (wa, wb) = (
                    if pinned[a] { 0.0 } else { 1.0 },
                    if pinned[b] { 0.0 } else { 1.0 },
                );
                let wsum = wa + wb;
                let (fa, fb) = if wsum > 0.0 {
                    (wa / wsum, wb / wsum)
                } else {
                    (0.0, 0.0)
                };
                constraints.push(Constraint {
                    a,
                    b,
                    rest: len,
                    factor,
                    fa,
                    fb,
                    structural,
                });
            }
        }
    };
    // Structural (right / down), shear (diagonals), bending
    // (skip-one). Fixed construction order keeps the Gauss-Seidel
    // sweep deterministic.
    for j in 0..rows {
        for i in 0..cols {
            if i + 1 < cols {
                let (a, b) = (idx(i, j), idx(i + 1, j));
                add(a, b, 1.0, true, &mut constraints);
            }
            if j + 1 < rows {
                let (a, b) = (idx(i, j), idx(i, j + 1));
                add(a, b, 1.0, true, &mut constraints);
            }
        }
    }
    for j in 0..rows - 1 {
        for i in 0..cols - 1 {
            let (a, b) = (idx(i, j), idx(i + 1, j + 1));
            add(a, b, 0.9, false, &mut constraints);
            let (a, b) = (idx(i + 1, j), idx(i, j + 1));
            add(a, b, 0.9, false, &mut constraints);
        }
    }
    for j in 0..rows {
        for i in 0..cols {
            if i + 2 < cols {
                let (a, b) = (idx(i, j), idx(i + 2, j));
                add(a, b, 0.35, false, &mut constraints);
            }
            if j + 2 < rows {
                let (a, b) = (idx(i, j), idx(i, j + 2));
                add(a, b, 0.35, false, &mut constraints);
            }
        }
    }

    Sim {
        key,
        cols,
        rows,
        pos,
        prev,
        rest,
        active,
        pinned,
        constraints,
        steps_done: 0,
        start_frame,
        seed,
        fps,
        checkpoints: Vec::new(),
    }
}

/// Particle normal from grid neighbours (central differences,
/// one-sided at the borders). At rest every normal is +z (toward
/// the viewer).
fn normal_at(pos: &[[f64; 3]], cols: usize, rows: usize, i: usize, j: usize) -> [f64; 3] {
    let at = |i: i64, j: i64| -> [f64; 3] {
        let i = i.clamp(0, cols as i64 - 1) as usize;
        let j = j.clamp(0, rows as i64 - 1) as usize;
        pos[j * cols + i]
    };
    let (i, j) = (i as i64, j as i64);
    let px = at(i + 1, j);
    let mx = at(i - 1, j);
    let py = at(i, j + 1);
    let my = at(i, j - 1);
    let dx = [px[0] - mx[0], px[1] - mx[1], px[2] - mx[2]];
    let dy = [py[0] - my[0], py[1] - my[1], py[2] - my[2]];
    let n = [
        dx[1] * dy[2] - dx[2] * dy[1],
        dx[2] * dy[0] - dx[0] * dy[2],
        dx[0] * dy[1] - dx[1] * dy[0],
    ];
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if len > 1e-9 {
        [n[0] / len, n[1] / len, n[2] / len]
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    if (edge1 - edge0).abs() < 1e-9 {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let u = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Mobility weight per particle row from the region parameters
/// at this step's frame time. Edges at the layer border (上<=0 /
/// 下>=1) are fully open so the default region is weight 1
/// everywhere despite the feather.
fn row_weights(sim: &Sim, effect: &Effect, frame_time: f64) -> Vec<f64> {
    let mut top = param(effect, P_REGION_TOP, frame_time).clamp(0.0, 1.0);
    let mut bottom = param(effect, P_REGION_BOTTOM, frame_time).clamp(0.0, 1.0);
    if top > bottom {
        std::mem::swap(&mut top, &mut bottom);
    }
    let feather = param(effect, P_REGION_FEATHER, frame_time).clamp(0.0, 0.5);
    let two_band = param(effect, P_REGION_MODE, frame_time) >= 0.5;
    (0..sim.rows)
        .map(|j| {
            let v = if sim.rows > 1 {
                j as f64 / (sim.rows - 1) as f64
            } else {
                0.0
            };
            if two_band {
                // Hair + hem bands move, torso (top..bottom)
                // stays. 上 = hair band lower edge, 下 = hem
                // band upper edge.
                let w_hair = 1.0 - smoothstep(top - feather, top, v);
                let w_hem = smoothstep(bottom, bottom + feather, v);
                return w_hair.max(w_hem).clamp(0.0, 1.0);
            }
            let w_top = if top <= 0.0 {
                1.0
            } else {
                smoothstep(top, top + feather, v)
            };
            let w_bottom = if bottom >= 1.0 {
                1.0
            } else {
                1.0 - smoothstep(bottom - feather, bottom, v)
            };
            (w_top * w_bottom).clamp(0.0, 1.0)
        })
        .collect()
}


/// Per-particle mobility: 0 for held pins / outside the region,
/// otherwise the region row weight. Shared by the stretch
/// limit and self-collision so they respect pins and regions
/// exactly like the distance constraints do.
fn mobility(sim: &Sim, weights: &[f64], pins_held: bool, idx: usize) -> f64 {
    if !sim.active[idx] || (pins_held && sim.pinned[idx]) {
        0.0
    } else {
        weights[idx / sim.cols]
    }
}

/// Hard stretch limit (v0.10): structural edges may not exceed
/// 最大伸び x rest length, however weak 硬さ is or however
/// strong the wind. This is what stops the cloth stretching
/// out and flipping through itself in a gale. Corrections are
/// full (not stiffness-scaled) and split by mobility.
fn stretch_limit(sim: &mut Sim, weights: &[f64], pins_held: bool, max_stretch: f64) {
    if max_stretch >= 2.99 {
        return;
    }
    for _ in 0..12 {
        for ci in 0..sim.constraints.len() {
            let c = &sim.constraints[ci];
            if !c.structural {
                continue;
            }
            let (a, b, rest) = (c.a, c.b, c.rest);
            let limit = rest * max_stretch;
            let pa = sim.pos[a];
            let pb = sim.pos[b];
            let d = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
            let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if dist <= limit || dist < 1e-9 {
                continue;
            }
            let ma = mobility(sim, weights, pins_held, a);
            let mb = mobility(sim, weights, pins_held, b);
            if ma + mb <= 0.0 {
                continue;
            }
            let excess = (dist - limit) / dist;
            let fa = excess * ma / (ma + mb);
            let fb = excess * mb / (ma + mb);
            for axis in 0..3 {
                sim.pos[a][axis] += d[axis] * fa;
                sim.pos[b][axis] -= d[axis] * fb;
            }
        }
    }
}

/// Self-collision (v0.10): spatial-hash particle repulsion.
/// Non-neighbour particles (grid Chebyshev distance > 1) are
/// kept at least `thickness` px apart, so a fold resting on
/// another fold cannot pass through it. Approaching relative
/// velocity along the contact normal is removed (inelastic),
/// which stops jitter and tunnelling at cloth speeds.
/// Pair generation is index-ordered, so results are
/// deterministic regardless of hash-map iteration order.
fn self_collision(sim: &mut Sim, weights: &[f64], pins_held: bool, thickness: f64) {
    if thickness <= 0.01 {
        return;
    }
    let cols = sim.cols as i64;
    let cell = thickness;
    let mut buckets: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    for (idx, p) in sim.pos.iter().enumerate() {
        if !sim.active[idx] {
            continue;
        }
        let key = (
            (p[0] / cell).floor() as i64,
            (p[1] / cell).floor() as i64,
            (p[2] / cell).floor() as i64,
        );
        buckets.entry(key).or_default().push(idx);
    }
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for idx in 0..sim.pos.len() {
        if !sim.active[idx] {
            continue;
        }
        let p = sim.pos[idx];
        let (cx, cy, cz) = (
            (p[0] / cell).floor() as i64,
            (p[1] / cell).floor() as i64,
            (p[2] / cell).floor() as i64,
        );
        let (gi, gj) = ((idx as i64) % cols, (idx as i64) / cols);
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let Some(list) = buckets.get(&(cx + dx, cy + dy, cz + dz)) else {
                        continue;
                    };
                    for &j in list {
                        if j <= idx {
                            continue;
                        }
                        // Grid neighbours are held apart by the
                        // distance constraints already; colliding
                        // them would fight the solver.
                        let (hi, hj) = ((j as i64) % cols, (j as i64) / cols);
                        if (hi - gi).abs() <= 1 && (hj - gj).abs() <= 1 {
                            continue;
                        }
                        pairs.push((idx, j));
                    }
                }
            }
        }
    }
    for (a, b) in pairs {
        let pa = sim.pos[a];
        let pb = sim.pos[b];
        let d = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let dist2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        if dist2 >= thickness * thickness {
            continue;
        }
        let ma = mobility(sim, weights, pins_held, a);
        let mb = mobility(sim, weights, pins_held, b);
        if ma + mb <= 0.0 {
            continue;
        }
        // Coincident particles: separate along +z deterministically.
        let (n, dist) = if dist2 < 1e-12 {
            ([0.0, 0.0, 1.0], 0.0)
        } else {
            let dist = dist2.sqrt();
            ([d[0] / dist, d[1] / dist, d[2] / dist], dist)
        };
        let push = thickness - dist;
        let fa = push * ma / (ma + mb);
        let fb = push * mb / (ma + mb);
        for axis in 0..3 {
            sim.pos[a][axis] -= n[axis] * fa;
            sim.pos[b][axis] += n[axis] * fb;
        }
        // Remove approaching relative velocity (prev adjustment):
        // va - vb along n > 0 means closing.
        let va = [
            sim.pos[a][0] - sim.prev[a][0],
            sim.pos[a][1] - sim.prev[a][1],
            sim.pos[a][2] - sim.prev[a][2],
        ];
        let vb = [
            sim.pos[b][0] - sim.prev[b][0],
            sim.pos[b][1] - sim.prev[b][1],
            sim.pos[b][2] - sim.prev[b][2],
        ];
        let closing = (va[0] - vb[0]) * n[0] + (va[1] - vb[1]) * n[1] + (va[2] - vb[2]) * n[2];
        if closing > 0.0 {
            let ka = closing * ma / (ma + mb);
            let kb = closing * mb / (ma + mb);
            for axis in 0..3 {
                sim.prev[a][axis] += n[axis] * ka;
                sim.prev[b][axis] -= n[axis] * kb;
            }
        }
    }
}

/// One fixed step. `step_index` is 0-based from the start frame;
/// force parameters are evaluated at that step's frame time
/// (`start + step_index * fps / 60` frames), which is what makes
/// incremental continuation bit-identical to a full recompute.
fn step(sim: &mut Sim, effect: &Effect, step_index: usize) {
    let frame_time = sim.start_frame + step_index as f64 * (sim.fps * DT);
    let sim_time = step_index as f64 * DT;

    let wind = [
        param(effect, P_WIND_X, frame_time),
        param(effect, P_WIND_Y, frame_time),
        param(effect, P_WIND_Z, frame_time),
    ];
    let gravity = param(effect, P_GRAVITY, frame_time);
    let turbulence = param(effect, P_TURBULENCE, frame_time).clamp(0.0, 3.0);
    let undulation = param(effect, P_UNDULATION, frame_time).clamp(0.0, 4.0);
    let stiffness = param(effect, P_STIFFNESS, frame_time).clamp(0.0, 1.0);
    let damping = param(effect, P_DAMPING, frame_time).clamp(0.0, 0.5);
    let mass = param(effect, P_MASS, frame_time).clamp(0.1, 10.0);
    let release = param(effect, P_PIN_RELEASE, frame_time);
    let pins_held = release < 0.0 || frame_time < release;

    // Deterministic turbulence field: a few travelling sines over
    // position and time. うねり scales spatial frequency and speed;
    // シード shifts the phases.
    let phase = sim.seed * 12.9898;
    let k = 0.35 + undulation * 0.65;
    // Time scale floor keeps even slow undulation oscillatory
    // on a few-second scale instead of a sustained one-way push
    // (floating hem/hair must sway, not drift away).
    let ks = 0.7 + undulation * 0.5;
    let turb_amp = turbulence * 220.0 / mass;
    let keep = 1.0 - damping;
    let (cols, rows) = (sim.cols, sim.rows);
    let weights = row_weights(sim, effect, frame_time);

    for j in 0..rows {
        for i in 0..cols {
            let idx = j * cols + i;
            let weight = weights[j];
            if !sim.active[idx] || (pins_held && sim.pinned[idx]) || weight <= 0.001 {
                // Held particles do not accumulate velocity: on
                // release they start from rest, not from a
                // wound-up spring.
                sim.prev[idx] = sim.pos[idx];
                continue;
            }
            let p = sim.pos[idx];
            let vel = [
                (p[0] - sim.prev[idx][0]) / DT,
                (p[1] - sim.prev[idx][1]) / DT,
                (p[2] - sim.prev[idx][2]) / DT,
            ];
            // Aerodynamic term: wind pressure on the particle's
            // face. Emphasises the wind component along the
            // normal, which is what makes a flag flutter instead
            // of translating rigidly; the relative-wind form also
            // damps normal motion.
            let n = normal_at(&sim.pos, cols, rows, i, j);
            let rel = [wind[0] - vel[0], wind[1] - vel[1], wind[2] - vel[2]];
            let ndotr = (n[0] * rel[0] + n[1] * rel[1] + n[2] * rel[2]).clamp(-4000.0, 4000.0);
            let mut accel = [
                (wind[0] + n[0] * ndotr * 0.85) / mass,
                gravity + (wind[1] + n[1] * ndotr * 0.85) / mass,
                (wind[2] + n[2] * ndotr * 0.85) / mass,
            ];
            if turb_amp > 0.0 {
                let (x, y) = (p[0], p[1]);
                let tz = (0.011 * k * x + 0.007 * k * y + 1.9 * ks * sim_time + phase).sin()
                    + 0.6
                        * (-0.005 * k * x + 0.013 * k * y - 1.3 * ks * sim_time + phase * 1.7)
                            .sin();
                let tx = 0.3 * (0.009 * k * y - 1.1 * ks * sim_time + phase * 2.3).sin();
                let ty = 0.3 * (0.008 * k * x + 0.9 * ks * sim_time + phase * 0.7).cos();
                accel[0] += tx * turb_amp;
                accel[1] += ty * turb_amp;
                accel[2] += tz * turb_amp;
            }
            for a in accel.iter_mut() {
                *a = (*a * weight).clamp(-40000.0, 40000.0);
            }
            let next = [
                p[0] + (p[0] - sim.prev[idx][0]) * keep + accel[0] * DT * DT,
                p[1] + (p[1] - sim.prev[idx][1]) * keep + accel[1] * DT * DT,
                p[2] + (p[2] - sim.prev[idx][2]) * keep + accel[2] * DT * DT,
            ];
            sim.prev[idx] = p;
            sim.pos[idx] = if next.iter().all(|v| v.is_finite() && v.abs() < 1.0e7) {
                next
            } else {
                // Numerical blow-up guard (extreme force / tiny
                // mass / zero stiffness): park at rest.
                sim.prev[idx] = sim.rest[idx];
                sim.rest[idx]
            };
        }
    }

    // Distance constraints, Gauss-Seidel. Inactive particles
    // never appear in constraints; pinned ends have a zero
    // correction fraction while pins are held.
    for _ in 0..SOLVER_ITERS {
        for c in &sim.constraints {
            let (fa, fb) = if pins_held { (c.fa, c.fb) } else { (0.5, 0.5) };
            let fa = fa * weights[c.a / cols];
            let fb = fb * weights[c.b / cols];
            if fa + fb <= 0.0 {
                continue;
            }
            let pa = sim.pos[c.a];
            let pb = sim.pos[c.b];
            let d = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
            let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if dist < 1e-9 {
                continue;
            }
            let corr = (dist - c.rest) / dist * stiffness * c.factor;
            for axis in 0..3 {
                sim.pos[c.a][axis] += d[axis] * corr * fa;
                sim.pos[c.b][axis] -= d[axis] * corr * fb;
            }
        }
    }
    // v0.10: hard stretch limit + self-collision, then one more
    // stretch pass so collision pushes cannot re-stretch edges.
    let max_stretch = param(effect, P_MAX_STRETCH, frame_time).clamp(1.0, 3.0);
    stretch_limit(sim, &weights, pins_held, max_stretch);
    if param(effect, P_SELF_COLLISION, frame_time) >= 0.5 {
        let authored = param(effect, P_COLLISION_THICKNESS, frame_time).clamp(0.0, 100.0);
        let thickness = if authored > 0.01 {
            authored
        } else {
            // Auto: 40% of the smaller rest cell dimension.
            let dx = if cols > 1 {
                (sim.rest[1][0] - sim.rest[0][0]).abs()
            } else {
                0.0
            };
            let dy = if rows > 1 {
                (sim.rest[cols][1] - sim.rest[0][1]).abs()
            } else {
                0.0
            };
            let cell = match (dx > 0.0, dy > 0.0) {
                (true, true) => dx.min(dy),
                (true, false) => dx,
                (false, true) => dy,
                (false, false) => 0.0,
            };
            cell * 0.4
        };
        self_collision(sim, &weights, pins_held, thickness);
        stretch_limit(sim, &weights, pins_held, max_stretch);
    }
    // Held particles (pins while held, region weight ~0) are
    // immovable above, so this only guards float drift; it also
    // zeroes any velocity they picked up.
    for j in 0..rows {
        for i in 0..cols {
            let idx = j * cols + i;
            if sim.active[idx] && ((pins_held && sim.pinned[idx]) || weights[j] <= 0.001) {
                sim.pos[idx] = sim.rest[idx];
                sim.prev[idx] = sim.rest[idx];
            }
        }
    }
}

/// Advance a simulation to `target_steps`, restoring/jumping
/// to checkpoints when that is closer than stepping. Stepping
/// is the identical sequence either way, so checkpoint resumes
/// are bit-identical to a full recompute.
fn advance(sim: &mut Sim, effect: &Effect, target_steps: usize) {
    if sim.steps_done > target_steps {
        // Scrubbed back: nearest checkpoint at or before target,
        // else the start state.
        let cp = sim
            .checkpoints
            .iter()
            .filter(|c| c.steps <= target_steps)
            .max_by_key(|c| c.steps);
        match cp {
            Some(cp) => {
                sim.pos = cp.pos.clone();
                sim.prev = cp.prev.clone();
                sim.steps_done = cp.steps;
            }
            None => {
                sim.pos = sim.rest.clone();
                // Rebuild initial velocity exactly as build_sim.
                let v0 = [
                    param(effect, P_VEL_X, sim.start_frame),
                    param(effect, P_VEL_Y, sim.start_frame),
                    param(effect, P_VEL_Z, sim.start_frame),
                ];
                sim.prev = sim
                    .rest
                    .iter()
                    .map(|p| [p[0] - v0[0] * DT, p[1] - v0[1] * DT, p[2] - v0[2] * DT])
                    .collect();
                sim.steps_done = 0;
            }
        }
    }
    while sim.steps_done < target_steps {
        // Jump to a later checkpoint when one lands at or
        // before the target (scrub back then forward again).
        if let Some(cp) = sim
            .checkpoints
            .iter()
            .filter(|c| c.steps > sim.steps_done && c.steps <= target_steps)
            .min_by_key(|c| c.steps)
        {
            sim.pos = cp.pos.clone();
            sim.prev = cp.prev.clone();
            sim.steps_done = cp.steps;
            continue;
        }
        let step_index = sim.steps_done;
        step(sim, effect, step_index);
        sim.steps_done += 1;
        if sim.steps_done % CHECKPOINT_EVERY == 0
            && !sim.checkpoints.iter().any(|c| c.steps == sim.steps_done)
        {
            sim.checkpoints.push(Checkpoint {
                steps: sim.steps_done,
                pos: sim.pos.clone(),
                prev: sim.prev.clone(),
            });
            if sim.checkpoints.len() > CHECKPOINT_CAP {
                sim.checkpoints.remove(0);
            }
        }
    }
}

/// Integrate (or continue / recompute) the cached simulation
/// for this effect up to frame time `t` (already phase-shifted
/// by the caller) and return `(cols, rows, positions)`.
///
/// Alpha topology handling (v0.10, video layers): if a cached
/// sim with the same identity exists and the new alpha mask
/// differs in at most 2% of particles, the cached topology is
/// kept and the sim simply continues. If it differs more, the
/// sim is rebuilt with the new topology but inherits particle
/// positions/velocities/step count, so a moving alpha shape
/// no longer restarts the whole history every frame. (For
/// alpha-shaped layers this makes forward playback differ
/// slightly from a direct scrub to the same frame; static
/// alpha is unaffected and stays bit-identical.)
fn simulate(
    effect: &Effect,
    layer_w: u32,
    layer_h: u32,
    t: f64,
    active: Vec<bool>,
    alpha_hash: u64,
    ctx: ClothContext,
) -> (usize, usize, Vec<[f64; 3]>) {
    let fps = ctx.sane_fps();
    let phase = ctx.sane_phase();
    let (cells_x, cells_y) = grid_dims(effect, layer_w, layer_h, t);
    let start_frame = param(effect, P_START, t);
    let key = CacheKey {
        effect_id: effect.id,
        layer_w,
        layer_h,
        cells_x,
        cells_y,
        pin_mode: param(effect, P_PIN_MODE, t).round().clamp(0.0, 5.0) as i64,
        seed_bits: param(effect, P_SEED, t).to_bits(),
        start_bits: start_frame.to_bits(),
        alpha_hash,
        params_hash: params_hash(effect),
        fps_bits: fps.to_bits(),
        phase_bits: phase.to_bits(),
    };
    let target_steps = if t > start_frame {
        (((t - start_frame) / fps) / DT).floor() as usize
    } else {
        0
    }
    .min(MAX_STEPS);

    CLOTH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        // Exact hit, or same identity with a changed alpha mask.
        let exact = cache.iter().position(|s| s.key == key);
        let base = exact.or_else(|| cache.iter().position(|s| s.key.same_base(&key)));
        let index = match base {
            Some(i) => {
                let mask_diff = if cache[i].active.len() == active.len() {
                    cache[i]
                        .active
                        .iter()
                        .zip(active.iter())
                        .filter(|(a, b)| a != b)
                        .count()
                } else {
                    usize::MAX
                };
                let small_change = mask_diff * 50 <= active.len().max(1);
                if exact.is_some() || small_change {
                    // Keep the cached topology; move to MRU end.
                    let sim = cache.remove(i);
                    cache.push(sim);
                    cache.len() - 1
                } else {
                    // Topology changed materially: rebuild with
                    // the new mask, inheriting the motion state
                    // so playback continues instead of restarting
                    // the history. Checkpoints are dropped (they
                    // belong to the old topology); scrubbing back
                    // recomputes with the current topology.
                    let old = cache.remove(i);
                    let mut sim = build_sim(effect, layer_w, layer_h, key, active, fps);
                    if sim.pos.len() == old.pos.len() {
                        sim.pos = old.pos.clone();
                        sim.prev = old.prev.clone();
                        sim.steps_done = old.steps_done;
                        // Particles that just became active sat at
                        // rest in the old topology; seed them from
                        // their active neighbours' displacement so
                        // the shape does not snap.
                        let (cols, rows) = (sim.cols, sim.rows);
                        for j in 0..rows {
                            for i2 in 0..cols {
                                let idx = j * cols + i2;
                                if !sim.active[idx] || old.active[idx] {
                                    continue;
                                }
                                let (mut disp, mut vel, mut n) =
                                    ([0.0; 3], [0.0; 3], 0.0);
                                for (di, dj) in
                                    [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)]
                                {
                                    let (ni, nj) = (i2 as i64 + di, j as i64 + dj);
                                    if ni < 0 || nj < 0 || ni >= cols as i64 || nj >= rows as i64 {
                                        continue;
                                    }
                                    let nidx = nj as usize * cols + ni as usize;
                                    if !old.active[nidx] {
                                        continue;
                                    }
                                    for axis in 0..3 {
                                        disp[axis] += old.pos[nidx][axis] - old.rest[nidx][axis];
                                        vel[axis] += old.pos[nidx][axis] - old.prev[nidx][axis];
                                    }
                                    n += 1.0;
                                }
                                if n > 0.0 {
                                    for axis in 0..3 {
                                        sim.pos[idx][axis] =
                                            sim.rest[idx][axis] + disp[axis] / n;
                                        sim.prev[idx][axis] =
                                            sim.pos[idx][axis] - vel[axis] / n;
                                    }
                                }
                            }
                        }
                    }
                    cache.push(sim);
                    cache.len() - 1
                }
            }
            None => {
                cache.push(build_sim(effect, layer_w, layer_h, key, active, fps));
                if cache.len() > CACHE_CAP {
                    cache.remove(0);
                }
                cache.len() - 1
            }
        };
        let sim = &mut cache[index];
        advance(sim, effect, target_steps);
        (sim.cols, sim.rows, sim.pos.clone())
    })
}

/// Full-grid cloth mesh (no alpha shaping) at frame `t`:
/// `(cols, rows, xyz positions in layer px)`.
pub fn cloth_mesh_points_xyz_ctx(
    effect: &Effect,
    w: u32,
    h: u32,
    t: f64,
    ctx: ClothContext,
) -> (usize, usize, Vec<[f64; 3]>) {
    let t = t + ctx.sane_phase();
    let (cells_x, cells_y) = grid_dims(effect, w, h, t);
    let active = vec![true; (cells_x + 1) * (cells_y + 1)];
    // Sentinel topology hash: full-grid sims never share a cache
    // entry with alpha-shaped ones of the same size.
    simulate(effect, w, h, t, active, u64::MAX, ctx)
}

/// Particle positions of the cloth mesh at frame time `t` for a
/// `w` x `h` layer: `(cols, rows, positions)` with positions in
/// layer px, row-major (`cols` = グリッド + 1). The full grid is
/// simulated regardless of alpha (there is no source frame here),
/// which is what the GUI pin/mesh overlay wants.
pub fn cloth_mesh_points(
    effect: &Effect,
    w: u32,
    h: u32,
    t: f64,
) -> (usize, usize, Vec<(f64, f64)>) {
    cloth_mesh_points_ctx(effect, w, h, t, ClothContext::default())
}

pub fn cloth_mesh_points_ctx(
    effect: &Effect,
    w: u32,
    h: u32,
    t: f64,
    ctx: ClothContext,
) -> (usize, usize, Vec<(f64, f64)>) {
    let (cols, rows, pos) = cloth_mesh_points_xyz_ctx(effect, w, h, t, ctx);
    (cols, rows, pos.iter().map(|p| (p[0], p[1])).collect())
}

/// Active-particle mask + topology hash from the source alpha.
/// A particle is active when alpha near its rest position
/// (centre and half-cell neighbours) exceeds 0.05. Direct
/// pixel reads (no bilinear `Frame::sample`): the half-cell
/// probes land between particles, nearest-pixel is plenty for
/// a 0.05 threshold and several times cheaper on video layers.
fn alpha_topology(
    src: &Frame,
    pad: f64,
    layer_w: u32,
    layer_h: u32,
    cells_x: usize,
    cells_y: usize,
) -> (Vec<bool>, u64) {
    let (cols, rows) = (cells_x + 1, cells_y + 1);
    let (lw, lh) = ((layer_w.max(2) - 1) as f64, (layer_h.max(2) - 1) as f64);
    let (dx, dy) = (lw / cells_x as f64, lh / cells_y as f64);
    let (sw, sh) = (src.width as i64, src.height as i64);
    let alpha_at = |x: f64, y: f64| -> f32 {
        let ix = (x.round() as i64).clamp(0, sw - 1);
        let iy = (y.round() as i64).clamp(0, sh - 1);
        src.px[((iy * sw + ix) * 4 + 3) as usize]
    };
    let mut active = vec![false; cols * rows];
    let mut h: u64 = 0xcbf29ce484222325;
    h = fnv(h, &(cols as u64).to_le_bytes());
    h = fnv(h, &(rows as u64).to_le_bytes());
    for j in 0..rows {
        for i in 0..cols {
            let x = pad + i as f64 * dx;
            let y = pad + j as f64 * dy;
            let a = alpha_at(x, y)
                .max(alpha_at(x - dx * 0.5, y))
                .max(alpha_at(x + dx * 0.5, y))
                .max(alpha_at(x, y - dy * 0.5))
                .max(alpha_at(x, y + dy * 0.5));
            let on = a > 0.05;
            active[j * cols + i] = on;
            h = fnv(h, &[on as u8]);
        }
    }
    (active, h)
}

/// Boundary subdivision factor from 境界滑らかさ (0/1/2 ->
/// 1/2/4). Subdividing the rasterised mesh makes the alpha
/// silhouette follow the artwork at sub-cell scale instead of
/// stair-stepping at grid-cell scale.
fn boundary_subdivision(effect: &Effect, t: f64) -> usize {
    match param(effect, P_BOUNDARY_SMOOTH, t).round().clamp(0.0, 2.0) as i64 {
        0 => 1,
        2 => 4,
        _ => 2,
    }
}

/// Subdivide a particle grid by `sub` for rasterisation with
/// Catmull-Rom interpolation through the particles. Bilinear
/// subdivision would reproduce the identical piecewise-linear
/// surface (kinks at every grid line, stair-stepped
/// silhouettes when deformed); the smooth spline through the
/// same particles is what actually softens the boundary.
fn subdivide(
    cols: usize,
    rows: usize,
    pos: &[[f64; 3]],
    sub: usize,
) -> (usize, usize, Vec<[f64; 3]>) {
    if sub <= 1 || cols < 2 || rows < 2 {
        return (cols, rows, pos.to_vec());
    }
    // Catmull-Rom weights for fractional offset u in [0,1).
    let weights = |u: f64| -> [f64; 4] {
        let u2 = u * u;
        let u3 = u2 * u;
        [
            -0.5 * u3 + u2 - 0.5 * u,
            1.5 * u3 - 2.5 * u2 + 1.0,
            -1.5 * u3 + 2.0 * u2 + 0.5 * u,
            0.5 * u3 - 0.5 * u2,
        ]
    };
    let cols2 = (cols - 1) * sub + 1;
    let rows2 = (rows - 1) * sub + 1;
    let mut out = Vec::with_capacity(cols2 * rows2);
    for j2 in 0..rows2 {
        let fj = j2 as f64 / sub as f64;
        let j0 = (fj.floor() as i64).min(rows as i64 - 2).max(0);
        let wj = weights(fj - j0 as f64);
        for i2 in 0..cols2 {
            let fi = i2 as f64 / sub as f64;
            let i0 = (fi.floor() as i64).min(cols as i64 - 2).max(0);
            let wi = weights(fi - i0 as f64);
            let mut p = [0.0; 3];
            for (dj, &wy) in wj.iter().enumerate() {
                let jj = (j0 + dj as i64 - 1).clamp(0, rows as i64 - 1) as usize;
                for (di, &wx) in wi.iter().enumerate() {
                    let ii = (i0 + di as i64 - 1).clamp(0, cols as i64 - 1) as usize;
                    let q = pos[jj * cols + ii];
                    let w = wx * wy;
                    for axis in 0..3 {
                        p[axis] += q[axis] * w;
                    }
                }
            }
            out.push(p);
        }
    }
    (cols2, rows2, out)
}

/// Apply the cloth effect to a layer-local frame. The frame may
/// carry a transparent border of `pad` px around the layer rect;
/// the cloth can spill into that border. `t` is layer-local
/// frames. The frame is replaced by the rasterised cloth over
/// transparency (previous contents outside the cloth are gone,
/// like the other warp effects).
pub fn apply_cloth(frame: &mut Frame, effect: &Effect, t: f64, pad: f64) {
    apply_cloth_ctx(frame, effect, t, pad, ClothContext::default())
}

pub fn apply_cloth_ctx(
    frame: &mut Frame,
    effect: &Effect,
    t: f64,
    pad: f64,
    ctx: ClothContext,
) {
    let layer_w = frame.width as f64 - pad * 2.0;
    let layer_h = frame.height as f64 - pad * 2.0;
    if layer_w < 2.0 || layer_h < 2.0 {
        return;
    }
    let (layer_w, layer_h) = (layer_w.round() as u32, layer_h.round() as u32);
    let t = t + ctx.sane_phase();
    let (cells_x, cells_y) = grid_dims(effect, layer_w, layer_h, t);
    let (active, alpha_hash) = alpha_topology(frame, pad, layer_w, layer_h, cells_x, cells_y);
    let (cols, rows, pos) = simulate(effect, layer_w, layer_h, t, active, alpha_hash, ctx);
    let sub = boundary_subdivision(effect, t);
    let (cols, rows, pos) = subdivide(cols, rows, &pos, sub);

    let shading = param(effect, P_SHADING, t).clamp(0.0, 1.0);
    let mut out = Frame::new(frame.width, frame.height);
    rasterize(
        frame, &mut out, pad, layer_w, layer_h, cols, rows, &pos, shading,
    );
    frame.px = out.px;
}

struct Vertex {
    x: f32,
    y: f32,
    z: f32,
    u: f32,
    v: f32,
    shade: f32,
}

#[allow(clippy::too_many_arguments)]
fn rasterize(
    src: &Frame,
    out: &mut Frame,
    pad: f64,
    layer_w: u32,
    layer_h: u32,
    cols: usize,
    rows: usize,
    pos: &[[f64; 3]],
    shading: f64,
) {
    let (lw, lh) = ((layer_w - 1) as f64, (layer_h - 1) as f64);
    let (cx, cy) = (lw / 2.0, lh / 2.0);
    // Light from upper-left-front; a flat cloth (normal +z) has
    // diffuse ~= 0.76 and shade factor exactly 1, so an unmoved
    // cloth keeps its colours.
    let light = [-0.35f64, -0.55, 0.76];
    let flat_diffuse = light[2];

    let mut verts = Vec::with_capacity(cols * rows);
    for j in 0..rows {
        for i in 0..cols {
            let p = pos[j * cols + i];
            // Weak perspective about the layer centre (+z toward
            // the viewer scales up).
            let z = p[2].clamp(-FOCAL * 0.9, FOCAL * 0.8);
            let s = FOCAL / (FOCAL - z);
            let mut n = normal_at(pos, cols, rows, i, j);
            // Double-sided cloth: light the back face too.
            if n[2] < 0.0 {
                for c in n.iter_mut() {
                    *c = -*c;
                }
            }
            let diffuse = n[0] * light[0] + n[1] * light[1] + n[2] * light[2];
            let shade = (1.0 + shading * (diffuse - flat_diffuse) * 0.9).clamp(0.25, 1.35);
            verts.push(Vertex {
                x: (pad + cx + (p[0] - cx) * s) as f32,
                y: (pad + cy + (p[1] - cy) * s) as f32,
                z: p[2] as f32,
                u: (i as f64 / (cols - 1) as f64) as f32,
                v: (j as f64 / (rows - 1) as f64) as f32,
                shade: shade as f32,
            });
        }
    }

    // Triangles, far to near (painter order for translucency;
    // the depth buffer resolves opaque self-overlap).
    let mut tris: Vec<(f32, usize, [usize; 3])> = Vec::with_capacity((cols - 1) * (rows - 1) * 2);
    for j in 0..rows - 1 {
        for i in 0..cols - 1 {
            let a = j * cols + i;
            let b = a + 1;
            let c = a + cols;
            let d = c + 1;
            for tri in [[a, b, d], [a, d, c]] {
                // Centroid-alpha gate: cells over transparency are
                // not drawn at all, so the silhouette follows the
                // alpha shape instead of the layer rectangle.
                let cu = (verts[tri[0]].u + verts[tri[1]].u + verts[tri[2]].u) / 3.0;
                let cv = (verts[tri[0]].v + verts[tri[1]].v + verts[tri[2]].v) / 3.0;
                let ca = src.sample(pad + cu as f64 * lw, pad + cv as f64 * lh)[3];
                if ca <= 0.03 {
                    continue;
                }
                let cz = (verts[tri[0]].z + verts[tri[1]].z + verts[tri[2]].z) / 3.0;
                tris.push((cz, tris.len(), tri));
            }
        }
    }
    tris.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });

    let (fw, fh) = (out.width as i64, out.height as i64);
    let mut depth = vec![f32::NEG_INFINITY; (fw * fh) as usize];
    let stride = (fw * 4) as usize;
    // Texture sampling bounds: u/v in 0..1 map inside the layer
    // rect, so sx/sy stay within [pad, pad + lw] x [pad, pad + lh]
    // and the bilinear fetch below needs no edge handling beyond
    // clamping the upper neighbour.
    let (src_w, src_stride) = (src.width as i64, (src.width * 4) as usize);
    let (pad_f, lw_f, lh_f) = (pad as f32, lw as f32, lh as f32);

    for (_, _, tri) in &tris {
        let v = [&verts[tri[0]], &verts[tri[1]], &verts[tri[2]]];
        let min_x = v[0].x.min(v[1].x).min(v[2].x).floor() as i64;
        let max_x = v[0].x.max(v[1].x).max(v[2].x).ceil() as i64;
        let min_y = v[0].y.min(v[1].y).min(v[2].y).floor() as i64;
        let max_y = v[0].y.max(v[1].y).max(v[2].y).ceil() as i64;
        let (x0, x1) = (min_x.clamp(0, fw), max_x.clamp(0, fw));
        let (y0, y1) = (min_y.clamp(0, fh), max_y.clamp(0, fh));
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        // Barycentric weights as affine functions of (px, py):
        // w_i = a_i*px + b_i*py + c_i. Per row they are seeded
        // once and stepped incrementally across x, as are the
        // interpolated attributes (z, u, v, shade).
        let denom = (v[1].y - v[2].y) * (v[0].x - v[2].x) + (v[2].x - v[1].x) * (v[0].y - v[2].y);
        if denom.abs() < 1e-9 {
            continue;
        }
        let inv = 1.0 / denom;
        let wa = [
            (v[1].y - v[2].y) * inv,
            (v[2].y - v[0].y) * inv,
            (v[0].y - v[1].y) * inv,
        ];
        let wb = [
            (v[2].x - v[1].x) * inv,
            (v[0].x - v[2].x) * inv,
            (v[1].x - v[0].x) * inv,
        ];
        let wc = [
            -(wa[0] * v[2].x + wb[0] * v[2].y),
            -(wa[1] * v[2].x + wb[1] * v[2].y),
            1.0 - (wa[2] * v[2].x + wb[2] * v[2].y),
        ];
        // Attribute gradients along +x.
        let dz = wa[0] * v[0].z + wa[1] * v[1].z + wa[2] * v[2].z;
        let du = wa[0] * v[0].u + wa[1] * v[1].u + wa[2] * v[2].u;
        let dv = wa[0] * v[0].v + wa[1] * v[1].v + wa[2] * v[2].v;
        let dshade = wa[0] * v[0].shade + wa[1] * v[1].shade + wa[2] * v[2].shade;

        // Texture-coordinate gradients along +x (sx = pad + u*lw).
        let dsx = du * lw_f;
        let dsy = dv * lh_f;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let px0 = x0 as f32 + 0.5;
            let w = [
                wa[0] * px0 + wb[0] * py + wc[0],
                wa[1] * px0 + wb[1] * py + wc[1],
                wa[2] * px0 + wb[2] * py + wc[2],
            ];
            // Intersect the three half-planes w_i >= 0 with the
            // row to get the covered span, so the inner loop only
            // visits covered pixels.
            let (mut sx0, mut sx1) = (x0 as f32, (x1 - 1) as f32);
            let mut empty = false;
            for i in 0..3 {
                if wa[i] > 1e-12 {
                    sx0 = sx0.max(x0 as f32 - w[i] / wa[i]);
                } else if wa[i] < -1e-12 {
                    sx1 = sx1.min(x0 as f32 - w[i] / wa[i]);
                } else if w[i] < 0.0 {
                    empty = true;
                }
            }
            if empty {
                continue;
            }
            let (ix0, ix1) = (sx0.ceil() as i64, sx1.floor() as i64);
            if ix0 > ix1 {
                continue;
            }
            let off = (ix0 - x0) as f32;
            let mut z = w[0] * v[0].z + w[1] * v[1].z + w[2] * v[2].z + dz * off;
            let u0 = w[0] * v[0].u + w[1] * v[1].u + w[2] * v[2].u;
            let v0 = w[0] * v[0].v + w[1] * v[1].v + w[2] * v[2].v;
            let mut sx = pad_f + (u0 + du * off) * lw_f;
            let mut sy = pad_f + (v0 + dv * off) * lh_f;
            let mut shade =
                w[0] * v[0].shade + w[1] * v[1].shade + w[2] * v[2].shade + dshade * off;
            let row = (y as usize) * stride;
            for x in ix0..=ix1 {
                let didx = (y * fw + x) as usize;
                if z >= depth[didx] - 1.0 {
                    // Bilinear texture fetch (in-bounds by
                    // construction, see above).
                    let tx = sx.clamp(0.0, (src_w - 1) as f32);
                    let ty = sy.clamp(0.0, (src.height - 1) as f32);
                    let ix = tx.floor();
                    let iy = ty.floor();
                    let fx = tx - ix;
                    let fy = ty - iy;
                    let ix1 = ((ix as i64) + 1).min(src_w - 1) as usize;
                    let iy1 = ((iy as i64) + 1).min(src.height as i64 - 1) as usize;
                    let i00 = (iy as usize) * src_stride + (ix as usize) * 4;
                    let i10 = (iy as usize) * src_stride + ix1 * 4;
                    let i01 = iy1 * src_stride + (ix as usize) * 4;
                    let i11 = iy1 * src_stride + ix1 * 4;
                    let w00 = (1.0 - fx) * (1.0 - fy);
                    let w10 = fx * (1.0 - fy);
                    let w01 = (1.0 - fx) * fy;
                    let w11 = fx * fy;
                    let a = src.px[i00 + 3] * w00
                        + src.px[i10 + 3] * w10
                        + src.px[i01 + 3] * w01
                        + src.px[i11 + 3] * w11;
                    if a > 0.002 {
                        let i = row + (x as usize) * 4;
                        let dst_a = out.px[i + 3];
                        if a > 0.998 || dst_a <= 0.001 {
                            // Opaque source, or first coverage:
                            // alpha-over reduces to a copy.
                            for c in 0..3 {
                                let tex = src.px[i00 + c] * w00
                                    + src.px[i10 + c] * w10
                                    + src.px[i01 + c] * w01
                                    + src.px[i11 + c] * w11;
                                out.px[i + c] = tex * shade;
                            }
                            out.px[i + 3] = if a > 0.998 { 1.0 } else { a };
                        } else {
                            let out_a = a + dst_a * (1.0 - a);
                            for c in 0..3 {
                                let tex = src.px[i00 + c] * w00
                                    + src.px[i10 + c] * w10
                                    + src.px[i01 + c] * w01
                                    + src.px[i11 + c] * w11;
                                out.px[i + c] =
                                    (tex * shade * a + out.px[i + c] * dst_a * (1.0 - a)) / out_a;
                            }
                            out.px[i + 3] = out_a;
                        }
                        if a > 0.5 && z > depth[didx] {
                            depth[didx] = z;
                        }
                    }
                }
                z += dz;
                sx += dsx;
                sy += dsy;
                shade += dshade;
            }
        }
    }
}

/// Atmospheric haze settings for one draw (already distance-
/// adjusted by the renderer when 距離連動 is on).
#[derive(Debug, Clone, Copy)]
pub struct FogSettings {
    pub amount: f64,
    pub color: [f64; 3],
    pub contrast_loss: f64,
}

fn apply_fog_pixel(mut c: [f32; 3], fog: &FogSettings) -> [f32; 3] {
    let amount = fog.amount.clamp(0.0, 1.0) as f32;
    if amount <= 0.001 {
        return c;
    }
    let k = amount * fog.contrast_loss.clamp(0.0, 1.0) as f32;
    let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    for i in 0..3 {
        let mut v = c[i] + (lum - c[i]) * (k * 0.6);
        v += (0.5 - v) * (k * 0.5);
        c[i] = v + (fog.color[i] as f32 - v) * amount;
    }
    c
}

fn blend_comp_pixel(dst: [f32; 4], src: [f32; 3], sa: f32, blend: BlendMode) -> [f32; 4] {
    let sa = sa.clamp(0.0, 1.0);
    let da = dst[3];
    match blend {
        BlendMode::Add => {
            let mut out = dst;
            for i in 0..3 {
                out[i] = dst[i] + src[i] * sa;
            }
            out[3] = da + sa * (1.0 - da);
            out
        }
        BlendMode::Normal if sa >= 0.999 => [src[0], src[1], src[2], 1.0],
        _ => {
            let mut b = [0.0f32; 3];
            for i in 0..3 {
                b[i] = match blend {
                    BlendMode::Screen => 1.0 - (1.0 - dst[i]) * (1.0 - src[i]),
                    BlendMode::Multiply => dst[i] * src[i],
                    _ => src[i],
                };
            }
            if da >= 0.999 {
                let inv = 1.0 - sa;
                return [
                    b[0] * sa + dst[0] * inv,
                    b[1] * sa + dst[1] * inv,
                    b[2] * sa + dst[2] * inv,
                    1.0,
                ];
            }
            let out_a = sa + da * (1.0 - sa);
            if out_a < 1e-6 {
                return [0.0; 4];
            }
            let dst_k = da * (1.0 - sa);
            [
                (b[0] * sa + dst[0] * dst_k) / out_a,
                (b[1] * sa + dst[1] * dst_k) / out_a,
                (b[2] * sa + dst[2] * dst_k) / out_a,
                out_a,
            ]
        }
    }
}

/// Draw a cloth layer directly in comp space (v0.10 depth
/// integration): mesh vertices go through the layer world
/// matrix and camera projection, and every pixel tests/writes
/// the shared 3D depth buffer, so cloth folds intersect
/// planes and models per-pixel instead of the whole layer
/// sorting as one flat quad. `src` is the layer artwork with
/// masks/roto (and any pre-cloth effects) already applied and
/// no pad border. Returns false when the layer is degenerate
/// and nothing was drawn.
#[allow(clippy::too_many_arguments)]
pub fn draw_cloth_comp(
    src: &Frame,
    effect: &Effect,
    t: f64,
    ctx: ClothContext,
    world: Mat4,
    camera: &CameraBasis,
    scale: f64,
    opacity: f64,
    blend: BlendMode,
    light: f32,
    fog: Option<FogSettings>,
    out: &mut Frame,
    depth_buf: &mut [f32],
) -> bool {
    let (layer_w, layer_h) = (src.width, src.height);
    if layer_w < 2 || layer_h < 2 || opacity <= 0.001 {
        return false;
    }
    let t = t + ctx.sane_phase();
    let (cells_x, cells_y) = grid_dims(effect, layer_w, layer_h, t);
    let (active, alpha_hash) = alpha_topology(src, 0.0, layer_w, layer_h, cells_x, cells_y);
    let (cols, rows, pos) = simulate(effect, layer_w, layer_h, t, active, alpha_hash, ctx);
    let sub = boundary_subdivision(effect, t);
    let (cols, rows, pos) = subdivide(cols, rows, &pos, sub);
    let shading = param(effect, P_SHADING, t).clamp(0.0, 1.0);

    let (lw, lh) = ((layer_w - 1) as f64, (layer_h - 1) as f64);
    let light_dir = [-0.35f64, -0.55, 0.76];
    let flat_diffuse = light_dir[2];
    let zoom = camera.zoom * scale;
    let (ow, oh) = (out.width as f64, out.height as f64);

    struct CVert {
        x: f32,
        y: f32,
        z: f32, // camera-space depth (smaller = nearer)
        u: f32,
        v: f32,
        shade: f32,
    }
    let mut verts = Vec::with_capacity(cols * rows);
    for j in 0..rows {
        for i in 0..cols {
            let p = pos[j * cols + i];
            let world_p = world.transform_point(Vec3::new(p[0], p[1], p[2]));
            let cam = camera.to_camera(world_p);
            let mut n = normal_at(&pos, cols, rows, i, j);
            if n[2] < 0.0 {
                for c in n.iter_mut() {
                    *c = -*c;
                }
            }
            let diffuse = n[0] * light_dir[0] + n[1] * light_dir[1] + n[2] * light_dir[2];
            let shade = (1.0 + shading * (diffuse - flat_diffuse) * 0.9).clamp(0.25, 1.35);
            let z = cam.z.max(1.0);
            verts.push(CVert {
                x: (ow / 2.0 + cam.x * zoom / z) as f32,
                y: (oh / 2.0 + cam.y * zoom / z) as f32,
                z: cam.z as f32,
                u: (i as f64 / (cols - 1) as f64) as f32,
                v: (j as f64 / (rows - 1) as f64) as f32,
                shade: shade as f32,
            });
        }
    }

    let mut tris: Vec<(f32, usize, [usize; 3])> = Vec::new();
    for j in 0..rows - 1 {
        for i in 0..cols - 1 {
            let a = j * cols + i;
            let b = a + 1;
            let c = a + cols;
            let d = c + 1;
            for tri in [[a, b, d], [a, d, c]] {
                if tri.iter().any(|&k| verts[k].z < 8.0) {
                    continue; // near plane (whole-triangle reject)
                }
                let cu = (verts[tri[0]].u + verts[tri[1]].u + verts[tri[2]].u) / 3.0;
                let cv = (verts[tri[0]].v + verts[tri[1]].v + verts[tri[2]].v) / 3.0;
                if src.sample(cu as f64 * lw, cv as f64 * lh)[3] <= 0.03 {
                    continue;
                }
                let cz = (verts[tri[0]].z + verts[tri[1]].z + verts[tri[2]].z) / 3.0;
                tris.push((cz, tris.len(), tri));
            }
        }
    }
    // Far to near for translucency; depth buffer resolves the rest.
    tris.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });

    let (fw, fh) = (out.width as i64, out.height as i64);
    let stride = (out.width * 4) as usize;
    let opacity = opacity as f32;
    let mut drew = false;
    for (_, _, tri) in &tris {
        let v = [&verts[tri[0]], &verts[tri[1]], &verts[tri[2]]];
        let min_x = (v[0].x.min(v[1].x).min(v[2].x).floor() as i64).clamp(0, fw);
        let max_x = (v[0].x.max(v[1].x).max(v[2].x).ceil() as i64).clamp(0, fw);
        let min_y = (v[0].y.min(v[1].y).min(v[2].y).floor() as i64).clamp(0, fh);
        let max_y = (v[0].y.max(v[1].y).max(v[2].y).ceil() as i64).clamp(0, fh);
        if min_x >= max_x || min_y >= max_y {
            continue;
        }
        let denom = (v[1].y - v[2].y) * (v[0].x - v[2].x)
            + (v[2].x - v[1].x) * (v[0].y - v[2].y);
        if denom.abs() < 1e-9 {
            continue;
        }
        let inv = 1.0 / denom;
        let wa = [
            (v[1].y - v[2].y) * inv,
            (v[2].y - v[0].y) * inv,
            (v[0].y - v[1].y) * inv,
        ];
        let wb = [
            (v[2].x - v[1].x) * inv,
            (v[0].x - v[2].x) * inv,
            (v[1].x - v[0].x) * inv,
        ];
        let wc = [
            -(wa[0] * v[2].x + wb[0] * v[2].y),
            -(wa[1] * v[2].x + wb[1] * v[2].y),
            1.0 - (wa[2] * v[2].x + wb[2] * v[2].y),
        ];
        // Perspective-correct attributes: interpolate a/z and 1/z.
        let iz = [1.0 / v[0].z, 1.0 / v[1].z, 1.0 / v[2].z];
        let attr = |vals: [f32; 3]| -> (f32, f32, f32) {
            // (x-gradient, y-gradient, value at origin) of sum w_i*vals_i
            (
                wa[0] * vals[0] + wa[1] * vals[1] + wa[2] * vals[2],
                wb[0] * vals[0] + wb[1] * vals[1] + wb[2] * vals[2],
                wc[0] * vals[0] + wc[1] * vals[1] + wc[2] * vals[2],
            )
        };
        let giz = attr(iz);
        let gu = attr([v[0].u * iz[0], v[1].u * iz[1], v[2].u * iz[2]]);
        let gv = attr([v[0].v * iz[0], v[1].v * iz[1], v[2].v * iz[2]]);
        let gsh = attr([
            v[0].shade * iz[0],
            v[1].shade * iz[1],
            v[2].shade * iz[2],
        ]);
        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            // Covered span from the three half-planes w_i >= 0.
            let px0 = min_x as f32 + 0.5;
            let w0 = [
                wa[0] * px0 + wb[0] * py + wc[0],
                wa[1] * px0 + wb[1] * py + wc[1],
                wa[2] * px0 + wb[2] * py + wc[2],
            ];
            let (mut sx0, mut sx1) = (min_x as f32, (max_x - 1) as f32);
            let mut empty = false;
            for i in 0..3 {
                if wa[i] > 1e-12 {
                    sx0 = sx0.max(min_x as f32 - w0[i] / wa[i]);
                } else if wa[i] < -1e-12 {
                    sx1 = sx1.min(min_x as f32 - w0[i] / wa[i]);
                } else if w0[i] < 0.0 {
                    empty = true;
                }
            }
            if empty {
                continue;
            }
            let (ix0, ix1) = (sx0.ceil() as i64, sx1.floor() as i64);
            if ix0 > ix1 {
                continue;
            }
            for x in ix0..=ix1 {
                let px = x as f32 + 0.5;
                let inv_z = giz.0 * px + giz.1 * py + giz.2;
                if inv_z <= 0.0 {
                    continue;
                }
                let z = 1.0 / inv_z;
                let didx = (y * fw + x) as usize;
                if z > depth_buf[didx] + 0.5 {
                    continue;
                }
                let u = (gu.0 * px + gu.1 * py + gu.2) / inv_z;
                let vv = (gv.0 * px + gv.1 * py + gv.2) / inv_z;
                let shade = (gsh.0 * px + gsh.1 * py + gsh.2) / inv_z;
                let tex = src.sample_f32(
                    (u as f64 * lw - 0.5) as f32,
                    (vv as f64 * lh - 0.5) as f32,
                );
                let sa = tex[3] * opacity;
                if sa <= 0.001 {
                    continue;
                }
                let mut rgb = [
                    (tex[0] * shade * light).clamp(0.0, 1.0),
                    (tex[1] * shade * light).clamp(0.0, 1.0),
                    (tex[2] * shade * light).clamp(0.0, 1.0),
                ];
                if let Some(f) = fog {
                    rgb = apply_fog_pixel(rgb, &f);
                }
                let i = (y as usize) * stride + (x as usize) * 4;
                let dst = [out.px[i], out.px[i + 1], out.px[i + 2], out.px[i + 3]];
                let blended = blend_comp_pixel(dst, rgb, sa, blend);
                out.px[i..i + 4].copy_from_slice(&blended);
                if sa > 0.5 && blend == BlendMode::Normal {
                    depth_buf[didx] = z;
                }
                drew = true;
            }
        }
    }
    drew
}
