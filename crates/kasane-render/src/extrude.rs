//! True 3D extrusion of a flat layer's alpha silhouette
//! (extruded logo): marching-squares-style grid meshing.
//!
//! The source alpha is sampled on a cell grid; filled cells
//! become front cap quads (UV-mapped to the artwork), side
//! walls where a neighbour cell is empty, and a back cap.
//! Holes (the inside of 「あ」/ "O") and self-intersecting
//! contours need no special handling: empty cells simply have
//! no geometry and their walls face inward. The bevel is a
//! stack of eroded-mask slabs stepping from the shrunken front
//! face out to the full silhouette.
//!
//! Coordinates are layer-local source px: x right, y down,
//! front face at z = -bevel, silhouette plane z = 0, back at
//! z = +depth (away from the default camera).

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

struct MeshBuilder {
    vertices: Vec<ModelVertex>,
    indices: Vec<u32>,
    /// (material index, index range) collected per material.
    by_material: HashMap<usize, Vec<u32>>,
}

impl MeshBuilder {
    fn new() -> Self {
        MeshBuilder {
            vertices: Vec::new(),
            indices: Vec::new(),
            by_material: HashMap::new(),
        }
    }

    /// One quad (two triangles). Corners in order; normal is
    /// computed from the winding. UVs are source-normalised.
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

    fn finish(self, materials: Vec<ModelMaterial>, textures: Vec<ModelTexture>) -> ModelScene {
        let mut meshes = Vec::new();
        // Deterministic material order: front, bevel, side, back.
        let mut mats: Vec<usize> = self.by_material.keys().copied().collect();
        mats.sort_unstable();
        for mat in mats {
            let indices = self.by_material.get(&mat).cloned().unwrap_or_default();
            if indices.is_empty() {
                continue;
            }
            meshes.push(ModelMesh {
                name: format!("extrude-{mat}"),
                vertices: self.vertices.clone(),
                indices,
                material: mat,
                node: 0,
                skin: None,
            });
        }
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
        ModelScene {
            meshes,
            materials,
            textures,
            nodes: vec![ModelNode::default()],
            bounds_min: lo,
            bounds_max: hi,
            ..Default::default()
        }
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

/// Build the extruded scene for a source frame at time `t`
/// (depth/bevel evaluated from their Properties).
pub fn build_extrusion_scene(src: &Frame, data: &ExtrusionData, t: f64) -> ModelScene {
    let depth = data.depth.eval(t).clamp(0.0, 4000.0) as f32;
    let bevel = data.bevel.eval(t).clamp(0.0, 400.0) as f32;
    let cell = if data.detail.is_finite() {
        data.detail.clamp(1.0, 32.0)
    } else {
        3.0
    };
    let threshold = if data.threshold.is_finite() {
        data.threshold.clamp(0.01, 0.99) as f32
    } else {
        0.5
    };
    let (sw, sh) = (src.width as f64, src.height as f64);
    // Cap grid resolution so a 4K logo stays tractable.
    let cell = cell.max(sw / 480.0).max(sh / 480.0);
    let gw = ((sw / cell).ceil() as usize).max(1);
    let gh = ((sh / cell).ceil() as usize).max(1);
    let mut mask = vec![false; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            // Sample alpha at the cell centre (bilinear).
            let x = (gx as f64 + 0.5) * cell - 0.5;
            let y = (gy as f64 + 0.5) * cell - 0.5;
            mask[gy * gw + gx] = src.sample(x, y)[3] >= threshold;
        }
    }

    // Materials: 0 front, 1 bevel, 2 side, 3 back (side colour).
    let mut front_mat = material(&data.front, "front");
    let mut textures = Vec::new();
    if data.front_texture {
        front_mat.base_texture = Some(0);
        front_mat.base_color = [1.0, 1.0, 1.0, 1.0];
        textures.push(ModelTexture {
            width: src.width,
            height: src.height,
            rgba: src.to_rgba8(),
        });
    }
    let materials = vec![
        front_mat,
        material(&data.bevel_material, "bevel"),
        material(&data.side, "side"),
        material(&data.side, "back"),
    ];

    let mut b = MeshBuilder::new();
    let cell_f = cell as f32;
    let uv = |x: f32, y: f32| [x / sw as f32, y / sh as f32];
    // Slab helper: side walls of `slab_mask` between z0..z1.
    let mut slab_walls = |b: &mut MeshBuilder, slab: &[bool], z0: f32, z1: f32, mat: usize| {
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
                // Left wall (neighbour empty): faces -x.
                if !filled(gx as i64 - 1, gy as i64) {
                    b.quad(
                        mat,
                        [[x0, y0, z0], [x0, y1, z0], [x0, y1, z1], [x0, y0, z1]],
                        [uv(x0, y0), uv(x0, y1), uv(x0, y1), uv(x0, y0)],
                        [-1.0, 0.0, 0.0],
                    );
                }
                if !filled(gx as i64 + 1, gy as i64) {
                    b.quad(
                        mat,
                        [[x1, y0, z1], [x1, y1, z1], [x1, y1, z0], [x1, y0, z0]],
                        [uv(x1, y0), uv(x1, y1), uv(x1, y1), uv(x1, y0)],
                        [1.0, 0.0, 0.0],
                    );
                }
                if !filled(gx as i64, gy as i64 - 1) {
                    b.quad(
                        mat,
                        [[x0, y0, z1], [x1, y0, z1], [x1, y0, z0], [x0, y0, z0]],
                        [uv(x0, y0), uv(x1, y0), uv(x1, y0), uv(x0, y0)],
                        [0.0, -1.0, 0.0],
                    );
                }
                if !filled(gx as i64, gy as i64 + 1) {
                    b.quad(
                        mat,
                        [[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]],
                        [uv(x0, y1), uv(x1, y1), uv(x1, y1), uv(x0, y1)],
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
    let bevel_cells = (bevel as f64 / cell).round() as usize;
    let mut front_mask = mask.clone();
    if segments > 0 && bevel_cells > 0 {
        for i in 0..segments {
            // Erosion decreases from bevel_cells to ~0.
            let erode_steps = bevel_cells * (segments - i) / segments;
            let slab = erode(&mask, gw, gh, erode_steps);
            if i == 0 {
                front_mask = slab.clone();
            }
            let z0 = -bevel + bevel * i as f32 / segments as f32;
            let z1 = -bevel + bevel * (i + 1) as f32 / segments as f32;
            slab_walls(&mut b, &slab, z0, z1, 1);
            // Terrace ring: cells appearing in the next slab but
            // not this one get a front-facing quad at z1 so the
            // step has no see-through gap.
            let next_steps = bevel_cells * (segments - i - 1) / segments;
            let next = if i + 1 == segments {
                mask.clone()
            } else {
                erode(&mask, gw, gh, next_steps)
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
        slab_walls(&mut b, &mask, 0.0, depth, 2);
    }
    for gy in 0..gh {
        for gx in 0..gw {
            if !mask[gy * gw + gx] {
                continue;
            }
            let (x0, y0) = (gx as f32 * cell_f, gy as f32 * cell_f);
            let (x1, y1) = (x0 + cell_f, y0 + cell_f);
            // Back cap faces +z; UV mirrored so artwork reads
            // correctly from behind when front texture is on.
            b.quad(
                3,
                [[x1, y0, depth], [x0, y0, depth], [x0, y1, depth], [x1, y1, depth]],
                [uv(x1, y0), uv(x0, y0), uv(x0, y1), uv(x1, y1)],
                [0.0, 0.0, 1.0],
            );
        }
    }

    b.finish(materials, textures)
}

// ---------- scene cache ----------
//
// Building the mesh + front texture every frame would dominate
// preview cost; cache per thread keyed by source identity and
// the evaluated extrusion parameters (keyframed depth/bevel
// simply miss while they move).

thread_local! {
    static EXTRUDE_CACHE: std::cell::RefCell<Vec<(usize, u64, std::sync::Weak<Frame>, Arc<ModelScene>)>> =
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
    for m in [&data.front, &data.side, &data.bevel_material] {
        for c in m.color {
            mix(c.to_bits());
        }
        mix(m.metallic.to_bits());
        mix(m.roughness.to_bits());
    }
    h
}

pub fn extrusion_scene(src: &Arc<Frame>, data: &ExtrusionData, t: f64) -> Arc<ModelScene> {
    let ptr = Arc::as_ptr(src) as usize;
    let hash = params_hash(data, t);
    let hit = EXTRUDE_CACHE.with(|cache| {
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
    EXTRUDE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|(_, _, weak, _)| weak.strong_count() > 0);
        if cache.len() >= 16 {
            cache.clear();
        }
        cache.push((ptr, hash, Arc::downgrade(src), scene.clone()));
    });
    scene
}
