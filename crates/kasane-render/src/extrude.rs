//! True 3D extrusion of a flat layer: text / shape / image /
//! video given thickness (押し出し).
//!
//! Two geometry paths:
//!
//! - **Alpha silhouette** (cut-out artwork): marching-squares
//!   style grid meshing. The source alpha is sampled on a cell
//!   grid; filled cells become front cap quads (UV-mapped to
//!   the artwork), side walls where a neighbour cell is empty,
//!   and a back cap. Holes (the inside of 「あ」/ "O") and
//!   self-intersecting contours need no special handling: empty
//!   cells simply have no geometry and their walls face inward.
//!   The bevel is a stack of eroded-mask slabs stepping from
//!   the shrunken front face out to the full silhouette.
//! - **Opaque slab** (photo / video card, v0.11): when every
//!   source pixel is opaque the silhouette is the full
//!   rectangle, so the mesh is a handful of quads (front,
//!   bevel ring, four side walls, back) instead of a grid.
//!
//! Face colouring (v0.11): the front can carry the source
//! artwork itself (`front_texture`, metallic / roughness /
//! environment reflection still apply on top), the side walls
//! can stretch the artwork's edge pixels along the depth
//! (`ExtrudeSideMode::EdgeStretch`, the cut edge of a thick
//! card), and the back cap can show the artwork mirrored so
//! it reads correctly from behind (`ExtrudeBackMode::Source`).
//! Defaults keep the pre-v0.11 material-colour look.
//!
//! Coordinates are layer-local source px: x right, y down,
//! front face at z = -bevel, silhouette plane z = 0, back at
//! z = +depth (away from the default camera).
//!
//! Geometry is cached by (alpha-mask hash, evaluated params):
//! a playing video whose alpha shape is unchanged reuses the
//! mesh and only re-uploads the front texture, and a video
//! whose alpha changes every frame rebuilds only the mesh
//! (vertices are Arc-shared between scene assemblies).

use crate::frame::Frame;
use kasane_core::*;
use std::collections::HashMap;
use std::sync::Arc;

fn material(m: &ExtrudeMaterial, name: &str) -> ModelMaterial {
    ModelMaterial {
        name: name.into(),
        base_color: [
            m.color[0] as f32,
            m.color[1] as f32,
            m.color[2] as f32,
            m.color[3] as f32,
        ],
        metallic: m.metallic.clamp(0.0, 1.0) as f32,
        roughness: m.roughness.clamp(0.02, 1.0) as f32,
        double_sided: true,
        ..Default::default()
    }
}

/// Material slots: 0 front, 1 bevel, 2 side, 3 back.
/// Returns (materials, needs_source_texture).
fn materials(data: &ExtrusionData) -> (Vec<ModelMaterial>, bool) {
    let mut front = material(&data.front, "front");
    if data.front_texture {
        front.base_texture = Some(0);
        front.base_color = [1.0, 1.0, 1.0, 1.0];
    }
    let mut side = material(&data.side, "side");
    if data.side_mode == ExtrudeSideMode::EdgeStretch {
        side.base_texture = Some(0);
        side.base_color = [1.0, 1.0, 1.0, 1.0];
    }
    let mut back = match data.back_mode {
        // Pre-v0.11: back cap in the side material colour.
        ExtrudeBackMode::SideMaterial => material(&data.side, "back"),
        ExtrudeBackMode::FrontMaterial => material(&data.front, "back"),
        ExtrudeBackMode::Source => {
            // Same picture as the front, shaded like the front.
            let mut m = material(&data.front, "back");
            m.base_texture = Some(0);
            m.base_color = [1.0, 1.0, 1.0, 1.0];
            m
        }
    };
    back.name = "back".into();
    let needs_texture = data.front_texture
        || data.side_mode == ExtrudeSideMode::EdgeStretch
        || data.back_mode == ExtrudeBackMode::Source;
    (
        vec![front, material(&data.bevel_material, "bevel"), side, back],
        needs_texture,
    )
}

struct MeshBuilder {
    vertices: Vec<ModelVertex>,
    by_material: HashMap<usize, Vec<u32>>,
}

impl MeshBuilder {
    fn new() -> Self {
        MeshBuilder {
            vertices: Vec::new(),
            by_material: HashMap::new(),
        }
    }

    /// One quad (two triangles). Corners in order; UVs are
    /// source-normalised.
    fn quad(
        &mut self,
        mat: usize,
        corners: [[f32; 3]; 4],
        uvs: [[f32; 2]; 4],
        normal: [f32; 3],
    ) {
        let base = self.vertices.len() as u32;
        for i in 0..4 {
            self.vertices.push(ModelVertex {
                position: corners[i],
                normal,
                uv: uvs[i],
                ..Default::default()
            });
        }
        let tris = [base, base + 1, base + 2, base, base + 2, base + 3];
        self.by_material.entry(mat).or_default().extend(tris);
    }

    fn finish(self) -> (Vec<ModelMesh>, [f32; 3], [f32; 3]) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in &self.vertices {
            for i in 0..3 {
                lo[i] = lo[i].min(v.position[i]);
                hi[i] = hi[i].max(v.position[i]);
            }
        }
        if self.vertices.is_empty() {
            lo = [0.0; 3];
            hi = [0.0; 3];
        }
        // Deterministic material order: front, bevel, side, back.
        // Each mesh carries only the vertices it references
        // (remapped), Arc-shared for cheap scene re-assembly.
        let mut mats: Vec<usize> = self.by_material.keys().copied().collect();
        mats.sort_unstable();
        let mut meshes = Vec::new();
        for mat in mats {
            let indices = &self.by_material[&mat];
            if indices.is_empty() {
                continue;
            }
            let mut remap = vec![u32::MAX; self.vertices.len()];
            let mut verts: Vec<ModelVertex> = Vec::new();
            let mut idx: Vec<u32> = Vec::with_capacity(indices.len());
            for &i in indices {
                if remap[i as usize] == u32::MAX {
                    remap[i as usize] = verts.len() as u32;
                    verts.push(self.vertices[i as usize]);
                }
                idx.push(remap[i as usize]);
            }
            meshes.push(ModelMesh {
                name: format!("extrude-{mat}"),
                vertices: verts.into(),
                indices: idx.into(),
                material: mat,
                node: 0,
                skin: None,
            });
        }
        (meshes, lo, hi)
    }
}

/// Erode a mask by `steps` cells (4-neighbour). Step 0 = mask.
fn erode(mask: &[bool], gw: usize, gh: usize, steps: usize) -> Vec<bool> {
    let mut cur = mask.to_vec();
    for _ in 0..steps {
        let mut next = vec![false; gw * gh];
        for y in 0..gh {
            for x in 0..gw {
                if !cur[y * gw + x] {
                    continue;
                }
                let ok = (x > 0 && cur[y * gw + x - 1])
                    && (x + 1 < gw && cur[y * gw + x + 1])
                    && (y > 0 && cur[(y - 1) * gw + x])
                    && (y + 1 < gh && cur[(y + 1) * gw + x]);
                next[y * gw + x] = ok;
            }
        }
        cur = next;
    }
    cur
}

/// The alpha silhouette of a source frame: either fully
/// opaque (rectangular slab fast path) or a cell mask.
struct Silhouette {
    opaque: bool,
    mask: Vec<bool>,
    gw: usize,
    gh: usize,
    cell: f64,
}

fn silhouette(src: &Frame, data: &ExtrusionData, opaque: bool) -> Silhouette {
    let cell = if data.detail.is_finite() {
        data.detail.clamp(1.0, 32.0)
    } else {
        3.0
    };
    // Cap grid resolution so a 4K logo stays tractable.
    let cell = cell
        .max(src.width as f64 / 480.0)
        .max(src.height as f64 / 480.0);
    if opaque {
        return Silhouette { opaque: true, mask: Vec::new(), gw: 0, gh: 0, cell };
    }
    let threshold = if data.threshold.is_finite() {
        data.threshold.clamp(0.01, 0.99) as f32
    } else {
        0.5
    };
    let gw = ((src.width as f64 / cell).ceil() as usize).max(1);
    let gh = ((src.height as f64 / cell).ceil() as usize).max(1);
    let mut mask = vec![false; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            // Sample alpha at the cell centre (bilinear).
            let x = (gx as f64 + 0.5) * cell - 0.5;
            let y = (gy as f64 + 0.5) * cell - 0.5;
            mask[gy * gw + gx] = src.sample(x, y)[3] >= threshold;
        }
    }
    Silhouette { opaque: false, mask, gw, gh, cell }
}

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn silhouette_hash(src: &Frame, sil: &Silhouette) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    h = fnv(h, &src.width.to_le_bytes());
    h = fnv(h, &src.height.to_le_bytes());
    h = fnv(h, &[sil.opaque as u8]);
    if !sil.opaque {
        // Pack mask bits.
        let mut byte = 0u8;
        for (i, &filled) in sil.mask.iter().enumerate() {
            if filled {
                byte |= 1 << (i % 8);
            }
            if i % 8 == 7 {
                h = fnv(h, &[byte]);
                byte = 0;
            }
        }
        h = fnv(h, &[byte]);
    }
    h
}

struct Geometry {
    meshes: Vec<ModelMesh>,
    materials: Vec<ModelMaterial>,
    bounds_min: [f32; 3],
    bounds_max: [f32; 3],
    needs_texture: bool,
}

fn build_geometry(src: &Frame, sil: &Silhouette, data: &ExtrusionData, t: f64) -> Geometry {
    let depth = data.depth.eval(t).clamp(0.0, 4000.0) as f32;
    let bevel = data.bevel.eval(t).clamp(0.0, 400.0) as f32;
    let (sw, sh) = (src.width as f32, src.height as f32);
    let (mats, needs_texture) = materials(data);
    let mut b = MeshBuilder::new();
    let uv = |x: f32, y: f32| [x / sw, y / sh];
    let edge_stretch = data.side_mode == ExtrudeSideMode::EdgeStretch;

    if sil.opaque {
        // ---- Rectangular slab (photo / video card) ----
        let inset = if bevel > 0.5 {
            bevel.min(sw * 0.45).min(sh * 0.45)
        } else {
            0.0
        };
        let front_z = if inset > 0.0 { -bevel } else { 0.0 };
        // Front cap (inset by the bevel, picture cropped to it).
        b.quad(
            0,
            [
                [inset, inset, front_z],
                [sw - inset, inset, front_z],
                [sw - inset, sh - inset, front_z],
                [inset, sh - inset, front_z],
            ],
            [
                uv(inset, inset),
                uv(sw - inset, inset),
                uv(sw - inset, sh - inset),
                uv(inset, sh - inset),
            ],
            [0.0, 0.0, -1.0],
        );
        // Bevel rings: stacked inset rectangles stepping out
        // to the full silhouette at z = 0.
        if inset > 0.0 {
            let segments = data.bevel_segments.clamp(1, 8) as usize;
            let ring = |b: &mut MeshBuilder, ia: f32, za: f32, ib: f32, zb: f32| {
                let n = |nx: f32, ny: f32| {
                    let v = [nx, ny, -(ia - ib).abs().max(0.001)];
                    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
                    [v[0] / l, v[1] / l, v[2] / l]
                };
                let dz = (zb - za).abs();
                // Left / right / top / bottom chamfer quads.
                b.quad(
                    1,
                    [[ia, ia, za], [ib, ib, zb], [ib, sh - ib, zb], [ia, sh - ia, za]],
                    [uv(ia, ia), uv(ib, ib), uv(ib, sh - ib), uv(ia, sh - ia)],
                    n(-dz, 0.0),
                );
                b.quad(
                    1,
                    [
                        [sw - ia, ia, za],
                        [sw - ia, sh - ia, za],
                        [sw - ib, sh - ib, zb],
                        [sw - ib, ib, zb],
                    ],
                    [
                        uv(sw - ia, ia),
                        uv(sw - ia, sh - ia),
                        uv(sw - ib, sh - ib),
                        uv(sw - ib, ib),
                    ],
                    n(dz, 0.0),
                );
                b.quad(
                    1,
                    [[ia, ia, za], [sw - ia, ia, za], [sw - ib, ib, zb], [ib, ib, zb]],
                    [uv(ia, ia), uv(sw - ia, ia), uv(sw - ib, ib), uv(ib, ib)],
                    n(0.0, -dz),
                );
                b.quad(
                    1,
                    [
                        [ia, sh - ia, za],
                        [ib, sh - ib, zb],
                        [sw - ib, sh - ib, zb],
                        [sw - ia, sh - ia, za],
                    ],
                    [
                        uv(ia, sh - ia),
                        uv(ib, sh - ib),
                        uv(sw - ib, sh - ib),
                        uv(sw - ia, sh - ia),
                    ],
                    n(0.0, dz),
                );
            };
            for i in 0..segments {
                let ia = inset * (segments - i) as f32 / segments as f32;
                let ib = inset * (segments - i - 1) as f32 / segments as f32;
                let za = -bevel + bevel * i as f32 / segments as f32;
                let zb = -bevel + bevel * (i + 1) as f32 / segments as f32;
                ring(&mut b, ia, za, ib, zb);
            }
        }
        // Side walls. Edge-stretch UVs sit half a pixel inside
        // the picture so bilinear sampling (which wraps) never
        // bleeds the opposite edge in.
        if depth > 0.5 {
            let e = if edge_stretch { 0.5 } else { 0.0 };
            b.quad(
                2,
                [[0.0, 0.0, 0.0], [0.0, sh, 0.0], [0.0, sh, depth], [0.0, 0.0, depth]],
                [uv(e, e), uv(e, sh - e), uv(e, sh - e), uv(e, e)],
                [-1.0, 0.0, 0.0],
            );
            b.quad(
                2,
                [[sw, 0.0, depth], [sw, sh, depth], [sw, sh, 0.0], [sw, 0.0, 0.0]],
                [uv(sw - e, e), uv(sw - e, sh - e), uv(sw - e, sh - e), uv(sw - e, e)],
                [1.0, 0.0, 0.0],
            );
            b.quad(
                2,
                [[0.0, 0.0, depth], [sw, 0.0, depth], [sw, 0.0, 0.0], [0.0, 0.0, 0.0]],
                [uv(e, e), uv(sw - e, e), uv(sw - e, e), uv(e, e)],
                [0.0, -1.0, 0.0],
            );
            b.quad(
                2,
                [[0.0, sh, 0.0], [sw, sh, 0.0], [sw, sh, depth], [0.0, sh, depth]],
                [uv(e, sh - e), uv(sw - e, sh - e), uv(sw - e, sh - e), uv(e, sh - e)],
                [0.0, 1.0, 0.0],
            );
        }
        // Back cap, UV mirrored so the artwork reads correctly
        // from behind in Source back mode.
        b.quad(
            3,
            [[sw, 0.0, depth], [0.0, 0.0, depth], [0.0, sh, depth], [sw, sh, depth]],
            [uv(0.0, 0.0), uv(sw, 0.0), uv(sw, sh), uv(0.0, sh)],
            [0.0, 0.0, 1.0],
        );
        let (meshes, lo, hi) = b.finish();
        return Geometry {
            meshes,
            materials: mats,
            bounds_min: lo,
            bounds_max: hi,
            needs_texture,
        };
    }

    // ---- Alpha-silhouette grid mesh ----
    let (gw, gh, mask) = (sil.gw, sil.gh, &sil.mask);
    let cell_f = sil.cell as f32;
    // Edge-stretch side UVs are inset into the filled cell so
    // they sample the artwork's edge pixels, not the
    // transparent neighbour (which would darken the wall).
    let inset = if edge_stretch {
        (cell_f * 0.5).min(2.0)
    } else {
        0.0
    };
    // Slab helper: side walls of `slab_mask` between z0..z1.
    // `uv_inset` > 0 only for the main side walls in
    // edge-stretch mode; bevel walls keep boundary UVs.
    let slab_walls = |b: &mut MeshBuilder,
                      slab: &[bool],
                      z0: f32,
                      z1: f32,
                      mat: usize,
                      uv_inset: f32| {
        for gy in 0..gh {
            for gx in 0..gw {
                if !slab[gy * gw + gx] {
                    continue;
                }
                let (x0, y0) = (gx as f32 * cell_f, gy as f32 * cell_f);
                let (x1, y1) = (x0 + cell_f, y0 + cell_f);
                let filled = |x: i64, y: i64| -> bool {
                    x >= 0
                        && y >= 0
                        && (x as usize) < gw
                        && (y as usize) < gh
                        && slab[y as usize * gw + x as usize]
                };
                let i = uv_inset;
                // Left wall (neighbour empty): faces -x.
                if !filled(gx as i64 - 1, gy as i64) {
                    b.quad(
                        mat,
                        [[x0, y0, z0], [x0, y1, z0], [x0, y1, z1], [x0, y0, z1]],
                        [
                            uv(x0 + i, y0 + i),
                            uv(x0 + i, y1 - i),
                            uv(x0 + i, y1 - i),
                            uv(x0 + i, y0 + i),
                        ],
                        [-1.0, 0.0, 0.0],
                    );
                }
                if !filled(gx as i64 + 1, gy as i64) {
                    b.quad(
                        mat,
                        [[x1, y0, z1], [x1, y1, z1], [x1, y1, z0], [x1, y0, z0]],
                        [
                            uv(x1 - i, y0 + i),
                            uv(x1 - i, y1 - i),
                            uv(x1 - i, y1 - i),
                            uv(x1 - i, y0 + i),
                        ],
                        [1.0, 0.0, 0.0],
                    );
                }
                if !filled(gx as i64, gy as i64 - 1) {
                    b.quad(
                        mat,
                        [[x0, y0, z1], [x1, y0, z1], [x1, y0, z0], [x0, y0, z0]],
                        [
                            uv(x0 + i, y0 + i),
                            uv(x1 - i, y0 + i),
                            uv(x1 - i, y0 + i),
                            uv(x0 + i, y0 + i),
                        ],
                        [0.0, -1.0, 0.0],
                    );
                }
                if !filled(gx as i64, gy as i64 + 1) {
                    b.quad(
                        mat,
                        [[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]],
                        [
                            uv(x0 + i, y1 - i),
                            uv(x1 - i, y1 - i),
                            uv(x1 - i, y1 - i),
                            uv(x0 + i, y1 - i),
                        ],
                        [0.0, 1.0, 0.0],
                    );
                }
            }
        }
    };

    // Bevel slabs: eroded masks stepping out to the silhouette.
    let segments = if bevel > 0.5 {
        data.bevel_segments.clamp(1, 8) as usize
    } else {
        0
    };
    let bevel_cells = (bevel as f64 / sil.cell).round() as usize;
    let mut front_mask = mask.clone();
    if segments > 0 && bevel_cells > 0 {
        for i in 0..segments {
            // Erosion decreases from bevel_cells to ~0.
            let erode_steps = bevel_cells * (segments - i) / segments;
            let slab = erode(mask, gw, gh, erode_steps);
            if i == 0 {
                front_mask = slab.clone();
            }
            let z0 = -bevel + bevel * i as f32 / segments as f32;
            let z1 = -bevel + bevel * (i + 1) as f32 / segments as f32;
            slab_walls(&mut b, &slab, z0, z1, 1, 0.0);
            // Terrace ring: cells appearing in the next slab but
            // not this one get a front-facing quad at z1 so the
            // step has no see-through gap.
            let next_steps = bevel_cells * (segments - i - 1) / segments;
            let next = if i + 1 == segments {
                mask.clone()
            } else {
                erode(mask, gw, gh, next_steps)
            };
            for gy in 0..gh {
                for gx in 0..gw {
                    if next[gy * gw + gx] && !slab[gy * gw + gx] {
                        let (x0, y0) = (gx as f32 * cell_f, gy as f32 * cell_f);
                        let (x1, y1) = (x0 + cell_f, y0 + cell_f);
                        b.quad(
                            1,
                            [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
                            [uv(x0, y0), uv(x1, y0), uv(x1, y1), uv(x0, y1)],
                            [0.0, 0.0, -1.0],
                        );
                    }
                }
            }
        }
    }

    // Front cap (eroded mask when bevelled, else full mask).
    let front_z = if segments > 0 && bevel_cells > 0 { -bevel } else { 0.0 };
    for gy in 0..gh {
        for gx in 0..gw {
            if !front_mask[gy * gw + gx] {
                continue;
            }
            let (x0, y0) = (gx as f32 * cell_f, gy as f32 * cell_f);
            let (x1, y1) = (x0 + cell_f, y0 + cell_f);
            b.quad(
                0,
                [[x0, y0, front_z], [x1, y0, front_z], [x1, y1, front_z], [x0, y1, front_z]],
                [uv(x0, y0), uv(x1, y0), uv(x1, y1), uv(x0, y1)],
                [0.0, 0.0, -1.0],
            );
        }
    }

    // Main side walls + back cap.
    if depth > 0.5 {
        slab_walls(&mut b, mask, 0.0, depth, 2, inset);
    }
    for gy in 0..gh {
        for gx in 0..gw {
            if !mask[gy * gw + gx] {
                continue;
            }
            let (x0, y0) = (gx as f32 * cell_f, gy as f32 * cell_f);
            let (x1, y1) = (x0 + cell_f, y0 + cell_f);
            // Back cap faces +z; UV mirrored so artwork reads
            // correctly from behind in Source back mode.
            b.quad(
                3,
                [[x1, y0, depth], [x0, y0, depth], [x0, y1, depth], [x1, y1, depth]],
                [uv(sw - x1, y0), uv(sw - x0, y0), uv(sw - x0, y1), uv(sw - x1, y1)],
                [0.0, 0.0, 1.0],
            );
        }
    }

    let (meshes, lo, hi) = b.finish();
    Geometry {
        meshes,
        materials: mats,
        bounds_min: lo,
        bounds_max: hi,
        needs_texture,
    }
}

// ---------- caches ----------
//
// Two levels, both thread-local:
// - scene cache keyed by source-frame identity + params, so
//   a still image layer reuses mesh *and* texture;
// - geometry cache keyed by (alpha-mask hash, params), so a
//   playing video reuses the mesh while its alpha shape is
//   unchanged and only the texture is refreshed. Keyframed
//   depth/bevel simply miss while they move.

thread_local! {
    static SCENE_CACHE: std::cell::RefCell<Vec<(usize, u64, std::sync::Weak<Frame>, Arc<ModelScene>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static GEOMETRY_CACHE: std::cell::RefCell<Vec<(u64, Arc<Geometry>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn params_hash(data: &ExtrusionData, t: f64) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x100000001b3);
    };
    mix(data.depth.eval(t).to_bits());
    mix(data.bevel.eval(t).to_bits());
    mix(data.bevel_segments as u64);
    mix(data.detail.to_bits());
    mix(data.threshold.to_bits());
    mix(data.front_texture as u64);
    mix(data.side_mode as u64);
    mix(data.back_mode as u64);
    for m in [&data.front, &data.side, &data.bevel_material] {
        for c in m.color {
            mix(c.to_bits());
        }
        mix(m.metallic.to_bits());
        mix(m.roughness.to_bits());
    }
    h
}

fn geometry(src: &Frame, sil: &Silhouette, data: &ExtrusionData, t: f64) -> Arc<Geometry> {
    let key = silhouette_hash(src, &sil) ^ params_hash(data, t).rotate_left(23);
    let hit = GEOMETRY_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, g)| g.clone())
    });
    if let Some(g) = hit {
        return g;
    }
    let g = Arc::new(build_geometry(src, sil, data, t));
    GEOMETRY_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 24 {
            cache.clear();
        }
        cache.push((key, g.clone()));
    });
    g
}

fn assemble(src: &Frame, geo: &Geometry, rgba: Vec<u8>) -> ModelScene {
    let textures = if geo.needs_texture {
        vec![ModelTexture {
            width: src.width,
            height: src.height,
            rgba,
        }]
    } else {
        Vec::new()
    };
    ModelScene {
        meshes: geo.meshes.clone(),
        materials: geo.materials.clone(),
        textures,
        nodes: vec![ModelNode::default()],
        bounds_min: geo.bounds_min,
        bounds_max: geo.bounds_max,
        ..Default::default()
    }
}

/// Build the extruded scene for a source frame at time `t`
/// (depth/bevel evaluated from their Properties). Geometry
/// comes from the alpha-hash cache when possible.
pub fn build_extrusion_scene(src: &Frame, data: &ExtrusionData, t: f64) -> ModelScene {
    // One pass over the source pixels: opaque check (slab
    // fast path) fused with the f32 -> RGBA8 texture
    // conversion, so a playing video does not stream the
    // frame through memory twice.
    let needs_texture = data.front_texture
        || data.side_mode == ExtrudeSideMode::EdgeStretch
        || data.back_mode == ExtrudeBackMode::Source;
    let mut opaque = true;
    let mut rgba: Vec<u8> = Vec::new();
    if needs_texture {
        rgba = vec![0u8; src.px.len()];
        for (dst, px) in rgba.chunks_exact_mut(4).zip(src.px.chunks_exact(4)) {
            if px[3] < 0.999 {
                opaque = false;
            }
            dst[0] = (px[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[1] = (px[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[2] = (px[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[3] = (px[3].clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    } else {
        opaque = src.px.chunks_exact(4).all(|p| p[3] >= 0.999);
    }
    let sil = silhouette(src, data, opaque);
    let geo = geometry(src, &sil, data, t);
    assemble(src, &geo, rgba)
}

pub fn extrusion_scene(src: &Arc<Frame>, data: &ExtrusionData, t: f64) -> Arc<ModelScene> {
    let ptr = Arc::as_ptr(src) as usize;
    let hash = params_hash(data, t);
    let hit = SCENE_CACHE.with(|cache| {
        cache.borrow().iter().find_map(|(p, hh, weak, scene)| {
            if *p == ptr && *hh == hash {
                if let Some(alive) = weak.upgrade() {
                    if Arc::ptr_eq(&alive, src) {
                        return Some(scene.clone());
                    }
                }
            }
            None
        })
    });
    if let Some(scene) = hit {
        return scene;
    }
    let scene = Arc::new(build_extrusion_scene(src, data, t));
    SCENE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|(_, _, weak, _)| weak.strong_count() > 0);
        if cache.len() >= 16 {
            cache.clear();
        }
        cache.push((ptr, hash, Arc::downgrade(src), scene.clone()));
    });
    scene
}
