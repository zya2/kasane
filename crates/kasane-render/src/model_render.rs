//! CPU rasteriser for 3D model layers: perspective-correct
//! triangle rasterisation with a depth buffer shared with 3D
//! plane layers, simplified PBR (GGX specular, metallic /
//! roughness), point lights, environment reflection + IBL from
//! an equirect/flat environment image (sampled every frame, so
//! video reflects moving footage), node animation and linear
//! blend skinning.
//!
//! Roughness blur of reflections is approximated with a
//! pre-built mip chain of the environment image (LOD selected
//! by roughness), which keeps per-pixel cost O(1).

use crate::frame::Frame;
use kasane_core::*;
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub struct ModelLight {
    pub position: Vec3,
    pub color: [f32; 3],
    pub intensity: f32,
}

/// Environment image with a mip chain for roughness blur.
pub struct EnvMap {
    mips: Vec<Frame>,
    pub mode: EnvMode,
    pub rotation_deg: f64,
}

impl EnvMap {
    pub fn new(frame: &Frame, mode: EnvMode, rotation_deg: f64) -> EnvMap {
        let mut mips = vec![frame.clone()];
        while mips.len() < 7 {
            let last = mips.last().unwrap();
            if last.width <= 4 || last.height <= 4 {
                break;
            }
            mips.push(downsample_half(last));
        }
        EnvMap { mips, mode, rotation_deg }
    }

    /// Sample the environment in world direction `dir`
    /// (normalised). `roughness` 0 = mirror (finest mip),
    /// 1 = fully blurred (coarsest mip, IBL diffuse).
    pub fn sample(&self, dir: [f32; 3], roughness: f32) -> [f32; 3] {
        if self.mips.is_empty() {
            return [0.0; 3];
        }
        // Rotate the lookup direction around Y (world y is down,
        // so a positive angle pans the environment the other way
        // visually; sign chosen so +rotation moves reflections
        // rightward on a front-facing surface).
        let a = (-self.rotation_deg).to_radians();
        let (s, c) = (a.sin() as f32, a.cos() as f32);
        let d = [
            dir[0] * c + dir[2] * s,
            dir[1],
            -dir[0] * s + dir[2] * c,
        ];
        let (u, v) = match self.mode {
            EnvMode::Equirect => (
                0.5 + d[0].atan2(-d[2]) / std::f32::consts::TAU,
                0.5 + d[1].clamp(-1.0, 1.0).asin() / std::f32::consts::PI,
            ),
            EnvMode::Flat => (
                // Front hemisphere fills the frame; the back
                // hemisphere mirrors (triangle wrap in sampling).
                0.5 + d[0].atan2(-d[2]) / std::f32::consts::PI,
                0.5 + d[1].clamp(-1.0, 1.0).asin() / std::f32::consts::PI,
            ),
        };
        let lod = (roughness.clamp(0.0, 1.0).powf(0.7) * (self.mips.len() - 1) as f32).round()
            as usize;
        let mip = &self.mips[lod.min(self.mips.len() - 1)];
        let p = sample_wrap(mip, u, v);
        [p[0], p[1], p[2]]
    }
}

fn downsample_half(src: &Frame) -> Frame {
    let w = (src.width / 2).max(1);
    let h = (src.height / 2).max(1);
    let mut out = Frame::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for dy in 0..2 {
                for dx in 0..2 {
                    let sx = (x * 2 + dx).min(src.width - 1);
                    let sy = (y * 2 + dy).min(src.height - 1);
                    let p = src.pixel(sx, sy);
                    for i in 0..4 {
                        acc[i] += p[i] * 0.25;
                    }
                }
            }
            out.set_pixel(x, y, acc);
        }
    }
    out
}

/// Bilinear sample with horizontal wrap (mirror for flat mode is
/// approximated by repeat wrap of the doubled angle range) and
/// vertical clamp. u/v in 0..1 space.
fn sample_wrap(frame: &Frame, u: f32, v: f32) -> [f32; 4] {
    if frame.width == 0 || frame.height == 0 {
        return [0.0; 4];
    }
    let uu = u - u.floor();
    let x = uu * frame.width as f32 - 0.5;
    let y = (v.clamp(0.0, 1.0) * frame.height as f32 - 0.5)
        .clamp(-0.5, frame.height as f32 - 0.5);
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let w = frame.width as i64;
    let h = frame.height as i64;
    let px = |xi: i64, yi: i64| -> [f32; 4] {
        let xi = ((xi % w) + w) % w;
        let yi = yi.clamp(0, h - 1);
        frame.pixel(xi as u32, yi as u32)
    };
    let (x0i, y0i) = (x0 as i64, y0 as i64);
    let mut out = [0.0f32; 4];
    for (dx, dy, weight) in [
        (0, 0, (1.0 - fx) * (1.0 - fy)),
        (1, 0, fx * (1.0 - fy)),
        (0, 1, (1.0 - fx) * fy),
        (1, 1, fx * fy),
    ] {
        let p = px(x0i + dx, y0i + dy);
        for i in 0..4 {
            out[i] += p[i] * weight;
        }
    }
    out
}

/// Built-in studio environment (softboxes on a gradient) used
/// when a model layer has no environment source, so metals are
/// never pitch black (AE adds a default environment light too).
pub fn default_env_frame() -> Arc<Frame> {
    use std::sync::OnceLock;
    static CACHE: OnceLock<Arc<Frame>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let (w, h) = (512u32, 256u32);
            let mut f = Frame::new(w, h);
            for y in 0..h {
                let v = y as f32 / h as f32;
                for x in 0..w {
                    let u = x as f32 / w as f32;
                    // Vertical gradient: bright top, dark floor.
                    let mut c = [
                        0.55 - v * 0.35,
                        0.58 - v * 0.36,
                        0.65 - v * 0.38,
                    ];
                    // Two softboxes + a warm strip.
                    let blob = |cu: f32, cv: f32, ru: f32, rv: f32| -> f32 {
                        let du = (u - cu).abs().min(1.0 - (u - cu).abs()) / ru;
                        let dv = (v - cv) / rv;
                        (-(du * du + dv * dv) * 2.2).exp()
                    };
                    let b1 = blob(0.5, 0.32, 0.16, 0.14) * 2.4;
                    let b2 = blob(0.12, 0.45, 0.07, 0.2) * 1.4;
                    let b3 = blob(0.85, 0.55, 0.1, 0.08) * 1.1;
                    c[0] += b1 + b2 * 0.8 + b3 * 1.2;
                    c[1] += b1 + b2 * 0.9 + b3 * 0.8;
                    c[2] += b1 + b2 * 1.1 + b3 * 0.5;
                    f.set_pixel(x, y, [c[0], c[1], c[2], 1.0]);
                }
            }
            Arc::new(f)
        })
        .clone()
}

#[derive(Clone, Copy)]
struct Vary {
    world: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
    cam: [f32; 3], // camera space x right, y down, z depth
}

fn quat_to_mat4(q: [f32; 4]) -> Mat4 {
    let (x, y, z, w) = (q[0] as f64, q[1] as f64, q[2] as f64, q[3] as f64);
    let l = (x * x + y * y + z * z + w * w).sqrt().max(1e-12);
    let (x, y, z, w) = (x / l, y / l, z / l, w / l);
    let mut m = Mat4::identity();
    m.m[0] = 1.0 - 2.0 * (y * y + z * z);
    m.m[1] = 2.0 * (x * y + z * w);
    m.m[2] = 2.0 * (x * z - y * w);
    m.m[4] = 2.0 * (x * y - z * w);
    m.m[5] = 1.0 - 2.0 * (x * x + z * z);
    m.m[6] = 2.0 * (y * z + x * w);
    m.m[8] = 2.0 * (x * z + y * w);
    m.m[9] = 2.0 * (y * z - x * w);
    m.m[10] = 1.0 - 2.0 * (x * x + y * y);
    m
}

fn node_local(node: &ModelNode, anim: Option<([f32; 3], [f32; 4], [f32; 3])>) -> Mat4 {
    let (t, r, s) = match anim {
        Some(v) => v,
        None => (node.translation, node.rotation, node.scale),
    };
    Mat4::translation(Vec3::new(t[0] as f64, t[1] as f64, t[2] as f64))
        .mul(quat_to_mat4(r))
        .mul(Mat4::scaling(Vec3::new(s[0] as f64, s[1] as f64, s[2] as f64)))
}

fn sample_channel(ch: &AnimChannel, time: f32) -> [f32; 4] {
    if ch.times.is_empty() || ch.values.is_empty() {
        return [0.0, 0.0, 0.0, 1.0];
    }
    if time <= ch.times[0] {
        return ch.values[0];
    }
    let last = ch.times.len() - 1;
    if time >= ch.times[last] {
        return ch.values[last.min(ch.values.len() - 1)];
    }
    let mut i = 0;
    while i < last && ch.times[i + 1] < time {
        i += 1;
    }
    let (t0, t1) = (ch.times[i], ch.times[i + 1]);
    let f = if t1 > t0 { (time - t0) / (t1 - t0) } else { 0.0 };
    let a = ch.values[i.min(ch.values.len() - 1)];
    let b = ch.values[(i + 1).min(ch.values.len() - 1)];
    if ch.step {
        return a;
    }
    if ch.path == AnimPath::Rotation {
        // Slerp (shortest arc).
        let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
        let (b, dot) = if dot < 0.0 {
            ([-b[0], -b[1], -b[2], -b[3]], -dot)
        } else {
            (b, dot)
        };
        if dot > 0.9995 {
            let mut o = [0.0; 4];
            for k in 0..4 {
                o[k] = a[k] + (b[k] - a[k]) * f;
            }
            let l = o.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
            return [o[0] / l, o[1] / l, o[2] / l, o[3] / l];
        }
        let theta = dot.clamp(-1.0, 1.0).acos();
        let sin = theta.sin().max(1e-9);
        let wa = ((1.0 - f) * theta).sin() / sin;
        let wb = (f * theta).sin() / sin;
        let mut o = [0.0; 4];
        for k in 0..4 {
            o[k] = a[k] * wa + b[k] * wb;
        }
        o
    } else {
        let mut o = [0.0; 4];
        for k in 0..4 {
            o[k] = a[k] + (b[k] - a[k]) * f;
        }
        o
    }
}

/// Node world matrices in scene space, with the selected
/// animation clip applied at `anim_time` seconds (None = rest).
pub fn node_world_matrices(
    scene: &ModelScene,
    anim_clip: i32,
    anim_time: Option<f32>,
) -> Vec<Mat4> {
    let n = scene.nodes.len();
    let mut overrides: Vec<Option<([f32; 3], [f32; 4], [f32; 3])>> = vec![None; n];
    if let (true, Some(time)) = (anim_clip >= 0, anim_time) {
        if let Some(clip) = scene.animations.get(anim_clip as usize) {
            for ch in &clip.channels {
                if ch.node >= n {
                    continue;
                }
                let node = &scene.nodes[ch.node];
                let entry = overrides[ch.node]
                    .get_or_insert((node.translation, node.rotation, node.scale));
                let v = sample_channel(ch, time);
                match ch.path {
                    AnimPath::Translation => entry.0 = [v[0], v[1], v[2]],
                    AnimPath::Rotation => entry.1 = v,
                    AnimPath::Scale => entry.2 = [v[0], v[1], v[2]],
                }
            }
        }
    }
    let mut world = vec![Mat4::identity(); n];
    let mut done = vec![false; n];
    fn resolve(
        i: usize,
        scene: &ModelScene,
        overrides: &[Option<([f32; 3], [f32; 4], [f32; 3])>],
        world: &mut [Mat4],
        done: &mut [bool],
        guard: u32,
    ) -> Mat4 {
        if done[i] || guard > 512 {
            return world[i];
        }
        let local = node_local(&scene.nodes[i], overrides[i]);
        let m = match scene.nodes[i].parent {
            Some(p) if p < scene.nodes.len() && p != i => {
                resolve(p, scene, overrides, world, done, guard + 1).mul(local)
            }
            _ => local,
        };
        world[i] = m;
        done[i] = true;
        m
    }
    for i in 0..n {
        resolve(i, scene, &overrides, &mut world, &mut done, 0);
    }
    world
}

fn transform_normal(m: Mat4, n: [f32; 3]) -> [f32; 3] {
    // Inverse-transpose via cofactors of the upper 3x3.
    let (a, b, c) = (m.m[0], m.m[4], m.m[8]);
    let (d, e, f) = (m.m[1], m.m[5], m.m[9]);
    let (g, h, i) = (m.m[2], m.m[6], m.m[10]);
    let cof = [
        [e * i - f * h, f * g - d * i, d * h - e * g],
        [c * h - b * i, a * i - c * g, b * g - a * h],
        [b * f - c * e, c * d - a * f, a * e - b * d],
    ];
    // (inverse-transpose) = cofactor matrix / det; scale is
    // removed by normalisation, sign matters for mirroring.
    let det = a * cof[0][0] + b * cof[0][1] + c * cof[0][2];
    let s = if det < 0.0 { -1.0 } else { 1.0 };
    let v = [
        (cof[0][0] * n[0] as f64 + cof[0][1] * n[1] as f64 + cof[0][2] * n[2] as f64) * s,
        (cof[1][0] * n[0] as f64 + cof[1][1] * n[1] as f64 + cof[1][2] * n[2] as f64) * s,
        (cof[2][0] * n[0] as f64 + cof[2][1] * n[1] as f64 + cof[2][2] * n[2] as f64) * s,
    ];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    [(v[0] / l) as f32, (v[1] / l) as f32, (v[2] / l) as f32]
}

fn texture_sample(scene: &ModelScene, index: Option<usize>, uv: [f32; 2]) -> [f32; 4] {
    let Some(tex) = index.and_then(|i| scene.textures.get(i)) else {
        return [1.0; 4];
    };
    if tex.width == 0 || tex.height == 0 || tex.rgba.len() < (tex.width * tex.height * 4) as usize {
        return [1.0; 4];
    }
    let wrap = |v: f32| v - v.floor();
    let x = wrap(uv[0]) * tex.width as f32 - 0.5;
    let y = wrap(uv[1]) * tex.height as f32 - 0.5;
    let x0 = x.floor();
    let y0 = y.floor();
    let (fx, fy) = (x - x0, y - y0);
    let (w, h) = (tex.width as i64, tex.height as i64);
    let px = |xi: i64, yi: i64| -> [f32; 4] {
        let xi = ((xi % w) + w) % w;
        let yi = ((yi % h) + h) % h;
        let i = ((yi * w + xi) * 4) as usize;
        [
            tex.rgba[i] as f32 / 255.0,
            tex.rgba[i + 1] as f32 / 255.0,
            tex.rgba[i + 2] as f32 / 255.0,
            tex.rgba[i + 3] as f32 / 255.0,
        ]
    };
    let mut out = [0.0f32; 4];
    for (dx, dy, weight) in [
        (0, 0, (1.0 - fx) * (1.0 - fy)),
        (1, 0, fx * (1.0 - fy)),
        (0, 1, (1.0 - fx) * fy),
        (1, 1, fx * fy),
    ] {
        let p = px(x0 as i64 + dx, y0 as i64 + dy);
        for i in 0..4 {
            out[i] += p[i] * weight;
        }
    }
    out
}

pub struct ModelShade<'a> {
    pub data: &'a ModelData,
    pub t: f64,
    pub opacity: f32,
    pub lights: &'a [ModelLight],
    pub env: Option<&'a EnvMap>,
    /// Material ambient/diffuse response from the layer.
    pub ambient: f32,
    pub diffuse: f32,
    /// Property values evaluated once per frame (not per pixel).
    pub metallic_override: f32,
    pub roughness_override: f32,
    pub reflection: f32,
    pub env_intensity: f32,
    /// Shadow-silhouette pass: flat white, no lighting/env.
    pub silhouette: bool,
}

/// Render a model into a fresh transparent frame + depth buffer
/// (camera-space z, +inf = empty). `world` is the layer world
/// matrix; normalisation/centring is applied inside.
#[allow(clippy::too_many_arguments)]
pub fn render_model(
    scene: &ModelScene,
    world: Mat4,
    camera: &CameraBasis,
    out_w: u32,
    out_h: u32,
    scale: f64,
    anim_time: Option<f32>,
    shade: &ModelShade,
) -> (Frame, Vec<f32>) {
    let mut frame = Frame::new(out_w, out_h);
    let mut depth = vec![f32::INFINITY; (out_w * out_h) as usize];
    if scene.meshes.is_empty() || out_w == 0 || out_h == 0 {
        return (frame, depth);
    }
    let data = shade.data;
    let (centre, norm_scale) = scene.normalize_params();
    let unit = if data.unit_scale.is_finite() && data.unit_scale > 0.0 {
        data.unit_scale
    } else {
        1.0
    };
    let model_mat = if data.normalize {
        world
            .mul(Mat4::scaling(Vec3::new(
                norm_scale as f64 * unit,
                norm_scale as f64 * unit,
                norm_scale as f64 * unit,
            )))
            .mul(Mat4::translation(Vec3::new(
                -centre[0] as f64,
                -centre[1] as f64,
                -centre[2] as f64,
            )))
    } else {
        world.mul(Mat4::scaling(Vec3::new(unit, unit, unit)))
    };
    let node_world = node_world_matrices(scene, data.anim_clip, anim_time);
    // Skin matrices per skin: joint world * inverse bind.
    let skin_mats: Vec<Vec<Mat4>> = scene
        .skins
        .iter()
        .map(|skin| {
            skin.joints
                .iter()
                .enumerate()
                .map(|(i, &joint)| {
                    let jw = node_world.get(joint).copied().unwrap_or_else(Mat4::identity);
                    let ibm = skin
                        .inverse_bind
                        .get(i)
                        .map(|m| Mat4 { m: m.map(|v| v as f64) })
                        .unwrap_or_else(Mat4::identity);
                    jw.mul(ibm)
                })
                .collect()
        })
        .collect();

    let zoom = (camera.zoom * scale) as f32;
    let (ow, oh) = (out_w as f32, out_h as f32);

    for mesh in &scene.meshes {
        let material = scene
            .materials
            .get(mesh.material)
            .cloned()
            .unwrap_or_default();
        let mesh_world = model_mat.mul(
            node_world
                .get(mesh.node)
                .copied()
                .unwrap_or_else(Mat4::identity),
        );
        let skin = mesh.skin.and_then(|s| skin_mats.get(s));
        // Transform vertices once per mesh.
        let mut vary: Vec<Vary> = Vec::with_capacity(mesh.vertices.len());
        for v in mesh.vertices.iter() {
            let weight_sum: f32 = v.weights.iter().sum();
            let (pos, normal) = if let (Some(skin), true) = (skin, weight_sum > 1e-6) {
                let mut p = [0.0f64; 3];
                let mut n = [0.0f32; 3];
                for k in 0..4 {
                    let w = v.weights[k] / weight_sum;
                    if w <= 0.0 {
                        continue;
                    }
                    let jm = skin
                        .get(v.joints[k] as usize)
                        .copied()
                        .unwrap_or_else(Mat4::identity);
                    let full = model_mat.mul(jm);
                    let tp = full.transform_point(Vec3::new(
                        v.position[0] as f64,
                        v.position[1] as f64,
                        v.position[2] as f64,
                    ));
                    p[0] += tp.x * w as f64;
                    p[1] += tp.y * w as f64;
                    p[2] += tp.z * w as f64;
                    let tn = transform_normal(full, v.normal);
                    for i in 0..3 {
                        n[i] += tn[i] * w;
                    }
                }
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
                (
                    Vec3::new(p[0], p[1], p[2]),
                    [n[0] / l, n[1] / l, n[2] / l],
                )
            } else {
                let tp = mesh_world.transform_point(Vec3::new(
                    v.position[0] as f64,
                    v.position[1] as f64,
                    v.position[2] as f64,
                ));
                (tp, transform_normal(mesh_world, v.normal))
            };
            let cam = camera.to_camera(pos);
            vary.push(Vary {
                world: [pos.x as f32, pos.y as f32, pos.z as f32],
                normal,
                uv: v.uv,
                color: v.color,
                cam: [cam.x as f32, cam.y as f32, cam.z as f32],
            });
        }
        let project = |v: &Vary| -> (f32, f32) {
            (
                ow / 2.0 + v.cam[0] * zoom / v.cam[2].max(1e-6),
                oh / 2.0 + v.cam[1] * zoom / v.cam[2].max(1e-6),
            )
        };
        for tri in mesh.indices.chunks_exact(3) {
            let idx = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            if idx.iter().any(|&i| i >= vary.len()) {
                continue;
            }
            let clipped = clip_triangle([vary[idx[0]], vary[idx[1]], vary[idx[2]]], 8.0);
            for i in 1..clipped.len().saturating_sub(1) {
                let tri_v = [clipped[0], clipped[i], clipped[i + 1]];
                if data.wireframe {
                    draw_wire(&tri_v, &project, &material, shade, &mut frame, &mut depth);
                } else {
                    rasterize_model_tri(
                        scene, &material, &tri_v, &project, camera, shade,
                        &mut frame, &mut depth,
                    );
                }
            }
        }
    }
    (frame, depth)
}

fn lerp_vary(a: Vary, b: Vary, f: f32) -> Vary {
    let l3 = |x: [f32; 3], y: [f32; 3]| {
        [
            x[0] + (y[0] - x[0]) * f,
            x[1] + (y[1] - x[1]) * f,
            x[2] + (y[2] - x[2]) * f,
        ]
    };
    Vary {
        world: l3(a.world, b.world),
        normal: l3(a.normal, b.normal),
        uv: [
            a.uv[0] + (b.uv[0] - a.uv[0]) * f,
            a.uv[1] + (b.uv[1] - a.uv[1]) * f,
        ],
        color: [
            a.color[0] + (b.color[0] - a.color[0]) * f,
            a.color[1] + (b.color[1] - a.color[1]) * f,
            a.color[2] + (b.color[2] - a.color[2]) * f,
            a.color[3] + (b.color[3] - a.color[3]) * f,
        ],
        cam: l3(a.cam, b.cam),
    }
}

fn clip_triangle(tri: [Vary; 3], near: f32) -> Vec<Vary> {
    let mut poly: Vec<Vary> = tri.to_vec();
    let mut out: Vec<Vary> = Vec::new();
    if poly.is_empty() {
        return out;
    }
    let mut prev = poly[poly.len() - 1];
    let mut prev_in = prev.cam[2] >= near;
    for &cur in &poly {
        let cur_in = cur.cam[2] >= near;
        if cur_in != prev_in {
            let f = (near - prev.cam[2]) / (cur.cam[2] - prev.cam[2]);
            out.push(lerp_vary(prev, cur, f));
        }
        if cur_in {
            out.push(cur);
        }
        prev = cur;
        prev_in = cur_in;
    }
    poly.clear();
    out
}

#[allow(clippy::too_many_arguments)]
fn rasterize_model_tri(
    scene: &ModelScene,
    material: &ModelMaterial,
    tri: &[Vary; 3],
    project: &dyn Fn(&Vary) -> (f32, f32),
    camera: &CameraBasis,
    shade: &ModelShade,
    frame: &mut Frame,
    depth: &mut [f32],
) {
    let p = [project(&tri[0]), project(&tri[1]), project(&tri[2])];
    let min_y = p[0].1.min(p[1].1).min(p[2].1).floor().max(0.0) as i64;
    let max_y = p[0].1.max(p[1].1).max(p[2].1).ceil().min(frame.height as f32 - 1.0) as i64;
    if max_y < min_y {
        return;
    }
    let denom = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    if denom.abs() < 1e-9 {
        return;
    }
    // Perspective-correct interpolation: attributes / z and 1/z
    // are affine in screen space.
    let iz = [1.0 / tri[0].cam[2], 1.0 / tri[1].cam[2], 1.0 / tri[2].cam[2]];
    let grad = |v: [f32; 3]| -> (f32, f32) {
        (
            ((v[1] - v[0]) * (p[2].1 - p[0].1) - (v[2] - v[0]) * (p[1].1 - p[0].1)) / denom,
            ((p[1].0 - p[0].0) * (v[2] - v[0]) - (p[2].0 - p[0].0) * (v[1] - v[0])) / denom,
        )
    };
    // Attribute vectors packed: world3 normal3 uv2 color4 = 12.
    let attr = |v: &Vary, iz: f32| -> [f32; 12] {
        [
            v.world[0] * iz, v.world[1] * iz, v.world[2] * iz,
            v.normal[0] * iz, v.normal[1] * iz, v.normal[2] * iz,
            v.uv[0] * iz, v.uv[1] * iz,
            v.color[0] * iz, v.color[1] * iz, v.color[2] * iz, v.color[3] * iz,
        ]
    };
    let a = [attr(&tri[0], iz[0]), attr(&tri[1], iz[1]), attr(&tri[2], iz[2])];
    let giz = grad(iz);
    let mut gattr = [(0.0f32, 0.0f32); 12];
    for k in 0..12 {
        gattr[k] = grad([a[0][k], a[1][k], a[2][k]]);
    }
    let out_w = frame.width as i64;
    for y in min_y..=max_y {
        let fy = y as f32 + 0.5;
        let mut xl = f32::MAX;
        let mut xr = f32::MIN;
        for i in 0..3 {
            let (ax, ay) = p[i];
            let (bx, by) = p[(i + 1) % 3];
            if (ay <= fy && by > fy) || (by <= fy && ay > fy) {
                let x = ax + (fy - ay) / (by - ay) * (bx - ax);
                xl = xl.min(x);
                xr = xr.max(x);
            }
        }
        if xr < xl {
            continue;
        }
        let x_start = ((xl - 0.5 - 1e-6).ceil() as i64).max(0);
        let x_end = ((xr - 0.5 + 1e-6).floor() as i64).min(out_w - 1);
        if x_end < x_start {
            continue;
        }
        let rel_x = x_start as f32 + 0.5 - p[0].0;
        let rel_y = fy - p[0].1;
        let mut cur_iz = iz[0] + giz.0 * rel_x + giz.1 * rel_y;
        let mut cur = [0.0f32; 12];
        for k in 0..12 {
            cur[k] = a[0][k] + gattr[k].0 * rel_x + gattr[k].1 * rel_y;
        }
        for x in x_start..=x_end {
            if cur_iz > 0.0 {
                let z = 1.0 / cur_iz;
                let idx = (y as usize) * frame.width as usize + x as usize;
                if z < depth[idx] {
                    let inv = z;
                    let v = Vary {
                        world: [cur[0] * inv, cur[1] * inv, cur[2] * inv],
                        normal: [cur[3] * inv, cur[4] * inv, cur[5] * inv],
                        uv: [cur[6] * inv, cur[7] * inv],
                        color: [cur[8] * inv, cur[9] * inv, cur[10] * inv, cur[11] * inv],
                        cam: [0.0, 0.0, z],
                    };
                    if let Some(rgba) = shade_pixel(scene, material, &v, camera, shade) {
                        // Semi-transparent pixels still write depth
                        // (documented simplification; opaque models
                        // are exact, glass-like sorting is not).
                        depth[idx] = z;
                        let i = idx * 4;
                        frame.px[i..i + 4].copy_from_slice(&rgba);
                    }
                }
            }
            cur_iz += giz.0;
            for k in 0..12 {
                cur[k] += gattr[k].0;
            }
        }
    }
}

fn shade_pixel(
    scene: &ModelScene,
    material: &ModelMaterial,
    v: &Vary,
    camera: &CameraBasis,
    shade: &ModelShade,
) -> Option<[f32; 4]> {
    if shade.silhouette {
        return Some([1.0, 1.0, 1.0, shade.opacity.clamp(0.0, 1.0)]);
    }
    let data = shade.data;
    let tex = texture_sample(scene, material.base_texture, v.uv);
    let mut base = [
        material.base_color[0] * tex[0] * v.color[0],
        material.base_color[1] * tex[1] * v.color[1],
        material.base_color[2] * tex[2] * v.color[2],
    ];
    let mut alpha = material.base_color[3] * tex[3] * v.color[3];
    if data.use_tint {
        for i in 0..3 {
            base[i] *= data.tint[i] as f32;
        }
        alpha *= data.tint[3] as f32;
    }
    if material.alpha_cutoff > 0.0 && alpha < material.alpha_cutoff {
        return None;
    }
    alpha *= shade.opacity;
    if alpha <= 0.001 {
        return None;
    }
    let mr = texture_sample(scene, material.metallic_roughness_texture, v.uv);
    let metallic = if shade.metallic_override >= 0.0 {
        shade.metallic_override
    } else {
        material.metallic * mr[2]
    }
    .clamp(0.0, 1.0);
    let roughness = if shade.roughness_override >= 0.0 {
        shade.roughness_override
    } else {
        material.roughness * mr[1]
    }
    .clamp(0.03, 1.0);

    let nl = (v.normal[0].powi(2) + v.normal[1].powi(2) + v.normal[2].powi(2))
        .sqrt()
        .max(1e-9);
    let mut n = [v.normal[0] / nl, v.normal[1] / nl, v.normal[2] / nl];
    let view = [
        camera.position.x as f32 - v.world[0],
        camera.position.y as f32 - v.world[1],
        camera.position.z as f32 - v.world[2],
    ];
    let vl = (view[0].powi(2) + view[1].powi(2) + view[2].powi(2)).sqrt().max(1e-9);
    let view = [view[0] / vl, view[1] / vl, view[2] / vl];
    if n[0] * view[0] + n[1] * view[1] + n[2] * view[2] < 0.0 {
        n = [-n[0], -n[1], -n[2]];
    }
    let ndv = (n[0] * view[0] + n[1] * view[1] + n[2] * view[2]).clamp(0.0, 1.0);
    let f0 = [
        0.04 + (base[0] - 0.04) * metallic,
        0.04 + (base[1] - 0.04) * metallic,
        0.04 + (base[2] - 0.04) * metallic,
    ];
    let fresnel = |cos: f32| -> [f32; 3] {
        let m = (1.0 - cos).powi(5);
        [
            f0[0] + (1.0 - f0[0]) * m,
            f0[1] + (1.0 - f0[1]) * m,
            f0[2] + (1.0 - f0[2]) * m,
        ]
    };

    let mut color = [0.0f32; 3];
    // Ambient / hemisphere floor.
    let hemi = 0.5 - n[1] * 0.5; // up (-y) brighter
    let amb = shade.ambient * (0.35 + 0.65 * hemi);
    for i in 0..3 {
        color[i] += base[i] * (1.0 - metallic * 0.85) * amb * 0.55;
    }
    // Point lights with GGX specular.
    let alpha_r = roughness * roughness;
    for light in shade.lights {
        let to_l = [
            light.position.x as f32 - v.world[0],
            light.position.y as f32 - v.world[1],
            light.position.z as f32 - v.world[2],
        ];
        let dist = (to_l[0].powi(2) + to_l[1].powi(2) + to_l[2].powi(2)).sqrt().max(1.0);
        let l = [to_l[0] / dist, to_l[1] / dist, to_l[2] / dist];
        let ndl = (n[0] * l[0] + n[1] * l[1] + n[2] * l[2]).max(0.0);
        if ndl <= 0.0 {
            continue;
        }
        let falloff = 1400.0 / (1400.0 + dist);
        let h = [l[0] + view[0], l[1] + view[1], l[2] + view[2]];
        let hl = (h[0].powi(2) + h[1].powi(2) + h[2].powi(2)).sqrt().max(1e-9);
        let h = [h[0] / hl, h[1] / hl, h[2] / hl];
        let ndh = (n[0] * h[0] + n[1] * h[1] + n[2] * h[2]).clamp(0.0, 1.0);
        let vdh = (view[0] * h[0] + view[1] * h[1] + view[2] * h[2]).clamp(0.0, 1.0);
        let d_ggx = {
            let a2 = alpha_r * alpha_r;
            let den = ndh * ndh * (a2 - 1.0) + 1.0;
            a2 / (std::f32::consts::PI * den * den)
        };
        let k = alpha_r / 2.0;
        let g = (ndl / (ndl * (1.0 - k) + k)) * (ndv / (ndv * (1.0 - k) + k));
        let f = fresnel(vdh);
        for i in 0..3 {
            let spec = d_ggx * g * f[i] / (4.0 * ndl * ndv).max(1e-4);
            let diffuse = base[i] * (1.0 - metallic) * shade.diffuse;
            color[i] += light.color[i]
                * light.intensity
                * falloff
                * ndl
                * (diffuse + spec.min(8.0));
        }
    }
    // Environment: reflection + IBL diffuse.
    if let Some(env) = shade.env {
        let reflect = [
            2.0 * ndv * n[0] - view[0],
            2.0 * ndv * n[1] - view[1],
            2.0 * ndv * n[2] - view[2],
        ];
        let env_spec = env.sample(reflect, roughness);
        let f = fresnel(ndv);
        // Roughness dims the fresnel peak (split-sum approx).
        let rough_f = 1.0 - roughness * 0.55;
        let refl_strength = shade.reflection.clamp(0.0, 3.0);
        let env_light = env.sample(n, 1.0);
        let ibl = shade.env_intensity.clamp(0.0, 3.0);
        for i in 0..3 {
            color[i] += env_spec[i] * f[i] * rough_f * refl_strength;
            color[i] += env_light[i] * base[i] * (1.0 - metallic) * ibl * 0.85;
        }
    }
    // Emissive.
    let em = texture_sample(scene, material.emissive_texture, v.uv);
    for i in 0..3 {
        color[i] += material.emissive[i] * em[i];
    }
    // Gentle filmic-ish rolloff so HDR env highlights don't clip
    // to flat white immediately.
    for c in &mut color {
        *c = *c / (1.0 + *c * 0.18);
    }
    Some([color[0], color[1], color[2], alpha.clamp(0.0, 1.0)])
}

fn draw_wire(
    tri: &[Vary; 3],
    project: &dyn Fn(&Vary) -> (f32, f32),
    material: &ModelMaterial,
    shade: &ModelShade,
    frame: &mut Frame,
    depth: &mut [f32],
) {
    let p = [project(&tri[0]), project(&tri[1]), project(&tri[2])];
    let color = [
        material.base_color[0].max(0.35),
        material.base_color[1].max(0.35),
        material.base_color[2].max(0.35),
        shade.opacity,
    ];
    for i in 0..3 {
        let a = p[i];
        let b = p[(i + 1) % 3];
        let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs())).ceil().max(1.0) as i64;
        if steps > 20000 {
            continue;
        }
        for s in 0..=steps {
            let f = s as f32 / steps as f32;
            let x = (a.0 + (b.0 - a.0) * f).round() as i64;
            let y = (a.1 + (b.1 - a.1) * f).round() as i64;
            if x < 0 || y < 0 || x >= frame.width as i64 || y >= frame.height as i64 {
                continue;
            }
            let z = 1.0 / ((1.0 - f) / tri[i].cam[2] + f / tri[(i + 1) % 3].cam[2]);
            let idx = y as usize * frame.width as usize + x as usize;
            if z < depth[idx] {
                depth[idx] = z;
                frame.px[idx * 4..idx * 4 + 4].copy_from_slice(&color);
            }
        }
    }
}

/// Standalone model thumbnail / viewer render: model centred,
/// orbiting camera at yaw/pitch degrees, studio environment.
pub fn render_model_preview(
    scene: &ModelScene,
    width: u32,
    height: u32,
    yaw_deg: f64,
    pitch_deg: f64,
    wireframe: bool,
) -> Frame {
    let zoom = zoom_for_focal(50.0, width as f64 * 2.0);
    // Fit the 600px-normalised model into 82% of the smaller side.
    let fit = (width.min(height) as f64 * 0.82).max(16.0);
    let dist = zoom * 600.0 / fit;
    let (yaw, pitch) = (yaw_deg.to_radians(), pitch_deg.to_radians());
    let cam_pos = Vec3::new(
        dist * pitch.cos() * yaw.sin(),
        -dist * pitch.sin(),
        -dist * pitch.cos() * yaw.cos(),
    );
    let camera = CameraBasis::look_at(cam_pos, Vec3::ZERO, 0.0, zoom);
    let mut data = ModelData::default();
    data.wireframe = wireframe;
    data.anim_clip = -1;
    let env_frame = default_env_frame();
    let env = EnvMap::new(&env_frame, EnvMode::Equirect, 0.0);
    let lights = [
        ModelLight {
            position: Vec3::new(500.0, -700.0, -900.0),
            color: [1.0, 0.98, 0.94],
            intensity: 1.15,
        },
        ModelLight {
            position: Vec3::new(-700.0, 200.0, -500.0),
            color: [0.75, 0.85, 1.0],
            intensity: 0.5,
        },
    ];
    let shade = ModelShade {
        data: &data,
        t: 0.0,
        opacity: 1.0,
        lights: &lights,
        env: Some(&env),
        ambient: 0.35,
        diffuse: 1.0,
        metallic_override: -1.0,
        roughness_override: -1.0,
        reflection: 1.0,
        env_intensity: 1.0,
        silhouette: false,
    };
    // Model local +y is down; preview world origin at centre.
    let (frame, _) = render_model(
        scene,
        Mat4::identity(),
        &camera,
        width,
        height,
        1.0,
        None,
        &shade,
    );
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube_scene(color: [f32; 4], metallic: f32, roughness: f32) -> ModelScene {
        // Unit cube centred at origin, outward normals.
        let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
            ([0.0, 0.0, -1.0], [[-1.0,-1.0,-1.0],[1.0,-1.0,-1.0],[1.0,1.0,-1.0],[-1.0,1.0,-1.0]]),
            ([0.0, 0.0, 1.0], [[1.0,-1.0,1.0],[-1.0,-1.0,1.0],[-1.0,1.0,1.0],[1.0,1.0,1.0]]),
            ([1.0, 0.0, 0.0], [[1.0,-1.0,-1.0],[1.0,-1.0,1.0],[1.0,1.0,1.0],[1.0,1.0,-1.0]]),
            ([-1.0, 0.0, 0.0], [[-1.0,-1.0,1.0],[-1.0,-1.0,-1.0],[-1.0,1.0,-1.0],[-1.0,1.0,1.0]]),
            ([0.0, -1.0, 0.0], [[-1.0,-1.0,1.0],[1.0,-1.0,1.0],[1.0,-1.0,-1.0],[-1.0,-1.0,-1.0]]),
            ([0.0, 1.0, 0.0], [[-1.0,1.0,-1.0],[1.0,1.0,-1.0],[1.0,1.0,1.0],[-1.0,1.0,1.0]]),
        ];
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for (normal, corners) in faces {
            let base = vertices.len() as u32;
            for c in corners {
                vertices.push(ModelVertex {
                    position: c,
                    normal,
                    ..Default::default()
                });
            }
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        let mut scene = ModelScene {
            meshes: vec![ModelMesh {
                name: "cube".into(),
                vertices: vertices.into(),
                indices: indices.into(),
                material: 0,
                node: 0,
                skin: None,
            }],
            materials: vec![ModelMaterial {
                base_color: color,
                metallic,
                roughness,
                ..Default::default()
            }],
            nodes: vec![ModelNode::default()],
            bounds_min: [-1.0; 3],
            bounds_max: [1.0; 3],
            ..Default::default()
        };
        scene.original_size = 2.0;
        scene
    }

    #[test]
    fn env_sample_directions() {
        // Red on the left half, blue on the right half.
        let mut f = Frame::new(64, 32);
        for y in 0..32 {
            for x in 0..64 {
                let c = if x < 32 { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] };
                f.set_pixel(x, y, c);
            }
        }
        let env = EnvMap::new(&f, EnvMode::Equirect, 0.0);
        // Looking into the screen (+z) is the centre seam area;
        // +x direction should hit the right (blue) side.
        let right = env.sample([1.0, 0.0, 0.0], 0.0);
        let left = env.sample([-1.0, 0.0, 0.0], 0.0);
        assert!(right[2] > 0.8, "right {right:?}");
        assert!(left[0] > 0.8, "left {left:?}");
        // Roughness blur mixes the halves at the seam.
        let blurred = env.sample([0.0, 0.0, 1.0], 1.0);
        assert!(blurred[0] > 0.2 && blurred[2] > 0.2, "blurred {blurred:?}");
    }

    #[test]
    fn chrome_reflects_env_colour() {
        let scene = cube_scene([1.0, 1.0, 1.0, 1.0], 1.0, 0.05);
        let mut env_frame = Frame::filled(64, 32, [1.0, 0.1, 0.1, 1.0]);
        env_frame.px.iter_mut().for_each(|v| *v = v.clamp(0.0, 1.0));
        let env = EnvMap::new(&env_frame, EnvMode::Equirect, 0.0);
        let camera = CameraBasis::look_at(
            Vec3::new(0.0, 0.0, -2666.0),
            Vec3::ZERO,
            0.0,
            2666.0,
        );
        let data = ModelData::default();
        let shade = ModelShade {
            data: &data,
            t: 0.0,
            opacity: 1.0,
            lights: &[],
            env: Some(&env),
            ambient: 0.0,
            diffuse: 1.0,
            metallic_override: -1.0,
            roughness_override: -1.0,
            reflection: 1.0,
            env_intensity: 1.0,
            silhouette: false,
        };
        let (frame, depth) = render_model(
            &scene, Mat4::identity(), &camera, 200, 200, 1.0, None, &shade,
        );
        let centre = frame.pixel(100, 100);
        assert!(centre[3] > 0.9, "alpha {centre:?}");
        assert!(centre[0] > centre[1] * 2.0, "red reflection {centre:?}");
        assert!(depth[100 * 200 + 100] < 2666.0);
    }

    #[test]
    fn animation_sampling_moves_node() {
        let mut scene = cube_scene([1.0; 4], 0.0, 0.5);
        scene.animations.push(ModelAnimation {
            name: "slide".into(),
            duration: 2.0,
            channels: vec![AnimChannel {
                node: 0,
                path: AnimPath::Translation,
                times: vec![0.0, 2.0],
                values: vec![[0.0, 0.0, 0.0, 0.0], [4.0, 0.0, 0.0, 0.0]],
                step: false,
            }],
        });
        let at0 = node_world_matrices(&scene, 0, Some(0.0));
        let at1 = node_world_matrices(&scene, 0, Some(1.0));
        assert!(at0[0].origin().x.abs() < 1e-9);
        assert!((at1[0].origin().x - 2.0).abs() < 1e-9);
    }
}
