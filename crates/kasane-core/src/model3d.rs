//! Renderer-neutral 3D model scene data (loaded by kasane-media
//! from glTF/GLB, OBJ+MTL and STL; rasterised by kasane-render).
//!
//! Coordinate convention: model-local space is converted at load
//! time to Kasane's world convention (x right, y down, z away
//! from the default camera), kept in authored scene space;
//! the renderer centres/normalises so the largest dimension spans
//! [`NORMALIZED_SIZE`] px at scale 100%. The original size is kept
//! in [`ModelScene::original_size`] for display.

/// Largest model dimension in comp px at scale 100% after
/// load-time normalisation (AE "Make Comp Size"-like default).
pub const NORMALIZED_SIZE: f64 = 600.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// Vertex colour RGBA (white when absent).
    pub color: [f32; 4],
    /// Skinning joints (indices into the mesh skin's joint list).
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}

impl Default for ModelVertex {
    fn default() -> Self {
        ModelVertex {
            position: [0.0; 3],
            normal: [0.0, 0.0, -1.0],
            uv: [0.0; 2],
            color: [1.0; 4],
            joints: [0; 4],
            weights: [0.0; 4],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelTexture {
    pub width: u32,
    pub height: u32,
    /// RGBA8, row-major.
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelMaterial {
    pub name: String,
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],
    pub base_texture: Option<usize>,
    pub metallic_roughness_texture: Option<usize>,
    pub emissive_texture: Option<usize>,
    pub double_sided: bool,
    /// Alpha cutoff for MASK materials (0 = opaque/blend).
    pub alpha_cutoff: f32,
}

impl Default for ModelMaterial {
    fn default() -> Self {
        ModelMaterial {
            name: String::new(),
            base_color: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            roughness: 0.6,
            emissive: [0.0; 3],
            base_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            double_sided: false,
            alpha_cutoff: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelMesh {
    pub name: String,
    /// Arc-shared so a cached extrusion geometry can be
    /// re-skinned with a fresh video frame texture without
    /// copying vertices (v0.11).
    pub vertices: std::sync::Arc<[ModelVertex]>,
    pub indices: std::sync::Arc<[u32]>,
    pub material: usize,
    /// Owning scene node (its transform applies to the mesh).
    pub node: usize,
    /// Skin index when the mesh is skinned.
    pub skin: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelNode {
    pub name: String,
    pub parent: Option<usize>,
    pub translation: [f32; 3],
    /// Quaternion (x, y, z, w).
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

impl Default for ModelNode {
    fn default() -> Self {
        ModelNode {
            name: String::new(),
            parent: None,
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimPath {
    Translation,
    Rotation,
    Scale,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnimChannel {
    pub node: usize,
    pub path: AnimPath,
    pub times: Vec<f32>,
    /// xyzw per key (translation/scale use xyz).
    pub values: Vec<[f32; 4]>,
    /// Cubic-spline tangents are dropped at load (linear/step
    /// only); `step` holds the previous key.
    pub step: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelAnimation {
    pub name: String,
    pub duration: f32,
    pub channels: Vec<AnimChannel>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelSkin {
    /// Node indices of the joints, in skin order.
    pub joints: Vec<usize>,
    /// Inverse bind matrices (column-major 4x4), skin order.
    pub inverse_bind: Vec<[f32; 16]>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelScene {
    pub meshes: Vec<ModelMesh>,
    pub materials: Vec<ModelMaterial>,
    pub textures: Vec<ModelTexture>,
    pub nodes: Vec<ModelNode>,
    pub animations: Vec<ModelAnimation>,
    pub skins: Vec<ModelSkin>,
    /// Bounding box in normalised model space.
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// Largest original dimension before normalisation.
    pub original_size: f64,
    /// Non-fatal load notes (missing textures, dropped features).
    pub warnings: Vec<String>,
}

impl ModelScene {
    pub fn vertex_count(&self) -> usize {
        self.meshes.iter().map(|m| m.vertices.len()).sum()
    }
    pub fn triangle_count(&self) -> usize {
        self.meshes.iter().map(|m| m.indices.len() / 3).sum()
    }
    pub fn size(&self) -> [f32; 3] {
        [
            self.bounds_max[0] - self.bounds_min[0],
            self.bounds_max[1] - self.bounds_min[1],
            self.bounds_max[2] - self.bounds_min[2],
        ]
    }
    /// (centre, uniform scale) that centres the model on the
    /// origin and scales its largest dimension to
    /// [`NORMALIZED_SIZE`]. Applied by the renderer as the
    /// outermost model matrix, so node hierarchy, animation and
    /// skinning stay in authored scene space.
    pub fn normalize_params(&self) -> ([f32; 3], f32) {
        let size = self.size();
        let max_dim = size[0].max(size[1]).max(size[2]).max(1e-6);
        let c = [
            (self.bounds_min[0] + self.bounds_max[0]) / 2.0,
            (self.bounds_min[1] + self.bounds_max[1]) / 2.0,
            (self.bounds_min[2] + self.bounds_max[2]) / 2.0,
        ];
        (c, (NORMALIZED_SIZE / max_dim as f64) as f32)
    }
}
