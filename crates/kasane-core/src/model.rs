//! Project model: Project -> Assets + Compositions -> Layers.
//!
//! Layers are stored top-first in `Composition::layers` (index 0 is
//! the front-most layer, like the AE timeline). Every animatable
//! scalar is a `Property`; `PropPath` addresses one channel of one
//! layer for the UI, graph editor and undo labelling.

use crate::anim::Property;
use crate::math::{zoom_for_focal, CameraBasis, Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub type Id = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetKind {
    Image,
    Video,
    Audio,
    /// 3D model (glTF/GLB, OBJ, STL). width/height hold the
    /// triangle/vertex counts for display; duration_sec holds the
    /// first animation clip length (0 = static).
    Model,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub id: Id,
    pub name: String,
    /// Path as stored in the project (absolute, or relative to the
    /// project file when saved next to it).
    pub path: String,
    pub kind: AssetKind,
    pub width: u32,
    pub height: u32,
    pub duration_sec: f64,
    pub fps: f64,
    pub has_audio: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlendMode {
    Normal,
    Add,
    Screen,
    Multiply,
}

impl BlendMode {
    pub fn label(self) -> &'static str {
        match self {
            BlendMode::Normal => "通常",
            BlendMode::Add => "加算",
            BlendMode::Screen => "スクリーン",
            BlendMode::Multiply => "乗算",
        }
    }
    pub const ALL: [BlendMode; 4] = [
        BlendMode::Normal,
        BlendMode::Add,
        BlendMode::Screen,
        BlendMode::Multiply,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextData {
    pub text: String,
    pub font_family: String,
    pub size: f64,
    pub color: [f64; 4],
    pub stroke_color: [f64; 4],
    pub stroke_width: f64,
    /// 0 = left, 1 = center, 2 = right.
    pub align: u8,
    pub line_spacing: f64,
    pub tracking: f64,
    pub shadow_color: [f64; 4],
    pub shadow_offset: [f64; 2],
    pub shadow_blur: f64,
    #[serde(default)]
    pub animator: TextAnimator,
}

impl Default for TextData {
    fn default() -> Self {
        TextData {
            text: "テキスト".into(),
            font_family: String::new(),
            size: 96.0,
            color: [1.0, 1.0, 1.0, 1.0],
            stroke_color: [0.0, 0.0, 0.0, 1.0],
            stroke_width: 0.0,
            align: 1,
            line_spacing: 1.2,
            tracking: 0.0,
            shadow_color: [0.0, 0.0, 0.0, 0.6],
            shadow_offset: [6.0, 6.0],
            shadow_blur: 4.0,
            animator: TextAnimator::default(),
        }
    }
}

/// Per-character text animator (basic AE-style range selector).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextAnimator {
    pub enabled: bool,
    /// 0..100, keyframable. Characters appear in order as it rises.
    pub progress: Property,
    pub offset_x: f64,
    pub offset_y: f64,
    /// Opacity (percent) of a character before it is selected.
    pub opacity_from: f64,
    /// Scale (percent) of a character before it is selected.
    pub scale_from: f64,
    /// Range selector start/end in percent of the string.
    pub range_start: f64,
    pub range_end: f64,
}
impl Default for TextAnimator {
    fn default() -> Self { TextAnimator{enabled:false,progress:Property::new(100.0),offset_x:0.0,offset_y:60.0,opacity_from:0.0,scale_from:50.0,range_start:0.0,range_end:100.0} }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeKind { Rect, Ellipse, Star, Polygon }
impl ShapeKind { pub fn label(self)->&'static str{match self{ShapeKind::Rect=>"長方形",ShapeKind::Ellipse=>"楕円",ShapeKind::Star=>"星",ShapeKind::Polygon=>"多角形"}} }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeData {
    pub shape: ShapeKind,
    pub width: f64,
    pub height: f64,
    pub fill: [f64;4],
    pub stroke: [f64;4],
    pub stroke_width: f64,
    pub points: u32,
    pub inner_ratio: f64,
    pub corner_radius: f64,
    /// Trim paths (percent of outline): stroke is drawn only
    /// between start and end, rotated by offset.
    #[serde(default)]
    pub trim_start: Property,
    #[serde(default = "trim_end_default")]
    pub trim_end: Property,
    #[serde(default)]
    pub trim_offset: Property,
}
fn trim_end_default() -> Property { Property::new(100.0) }
impl Default for ShapeData {
    fn default()->Self{ShapeData{shape:ShapeKind::Rect,width:400.0,height:300.0,fill:[0.9,0.2,0.45,1.0],stroke:[1.0,1.0,1.0,1.0],stroke_width:0.0,points:5,inner_ratio:0.5,corner_radius:0.0,trim_start:Property::new(0.0),trim_end:Property::new(100.0),trim_offset:Property::new(0.0)}}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackMatteMode { Alpha, Luma }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackMatte { pub layer: Id, pub mode: TrackMatteMode, pub invert: bool }

/// Deterministic particle emitter (seeded; scrubbing reproduces
/// the same frame). Particles are generated analytically from
/// spawn index, never simulated statefully.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParticleData {
    /// Particles per second.
    pub rate: f64,
    pub life_sec: f64,
    pub speed: f64,
    pub direction_deg: f64,
    pub spread_deg: f64,
    pub gravity: f64,
    pub size: f64,
    pub size_end: f64,
    pub color: [f64; 4],
    /// 0 = circle, 1 = square, 2 = star.
    pub shape: u8,
    pub seed: u64,
    pub emitter_w: f64,
    pub emitter_h: f64,
}
impl Default for ParticleData {
    fn default() -> Self {
        ParticleData { rate: 60.0, life_sec: 2.0, speed: 220.0, direction_deg: -90.0,
            spread_deg: 50.0, gravity: 160.0, size: 14.0, size_end: 2.0,
            color: [1.0, 0.75, 0.25, 1.0], shape: 0, seed: 1, emitter_w: 0.0, emitter_h: 0.0 }
    }
}

/// Where a 3D model layer gets its environment map (reflection +
/// image-based light), AE Environment Light style. The source is
/// sampled every frame, so a video / precomp source makes moving
/// footage reflect in the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EnvSource {
    #[default]
    None,
    /// Another layer in the same comp (its rendered source).
    Layer(Id),
    /// An image/video asset directly.
    Asset(Id),
    /// A precomposition rendered as the environment.
    Comp(Id),
}

/// How the environment image wraps the scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EnvMode {
    /// 2:1 equirectangular panorama (HDRI / 360 footage).
    #[default]
    Equirect,
    /// Plain footage treated as the front hemisphere (mirrored
    /// wrap), so ordinary video reflects sensibly.
    Flat,
}

impl EnvMode {
    pub fn label(self) -> &'static str {
        match self {
            EnvMode::Equirect => "等距円筒（360°）",
            EnvMode::Flat => "平面映像",
        }
    }
}

/// 3D model layer options: material overrides, environment
/// reflection / IBL, embedded animation playback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelData {
    /// Centre the model and scale its largest dimension to
    /// 600px at scale 100% (AE "Make Comp Size" equivalent).
    #[serde(default = "default_true")]
    pub normalize: bool,
    /// Extra unit scale multiplier (model units -> px when
    /// normalize is off; fine trim when on).
    #[serde(default = "one_f64")]
    pub unit_scale: f64,
    pub wireframe: bool,
    /// Material overrides; negative metallic/roughness = keep
    /// the model's own value.
    pub tint: [f64; 4],
    pub use_tint: bool,
    pub metallic: Property,
    pub roughness: Property,
    /// Environment reflection strength (0..2, 1 = physical).
    pub reflection: Property,
    /// Environment light (IBL diffuse) strength.
    pub env_intensity: Property,
    pub env_source: EnvSource,
    pub env_mode: EnvMode,
    /// Environment rotation around Y, degrees.
    pub env_rotation: Property,
    /// Embedded animation clip index (-1 = none / rest pose).
    pub anim_clip: i32,
    pub anim_offset_sec: f64,
    pub anim_speed: f64,
    pub anim_loop: bool,
}

fn one_f64() -> f64 { 1.0 }

impl Default for ModelData {
    fn default() -> Self {
        ModelData {
            normalize: true,
            unit_scale: 1.0,
            wireframe: false,
            tint: [1.0, 1.0, 1.0, 1.0],
            use_tint: false,
            metallic: Property::new(-1.0),
            roughness: Property::new(-1.0),
            reflection: Property::new(1.0),
            env_intensity: Property::new(1.0),
            env_source: EnvSource::None,
            env_mode: EnvMode::Equirect,
            env_rotation: Property::new(0.0),
            anim_clip: 0,
            anim_offset_sec: 0.0,
            anim_speed: 1.0,
            anim_loop: true,
        }
    }
}

/// One material slot of an extruded logo (front / side / bevel).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ExtrudeMaterial {
    pub color: [f64; 4],
    /// 0 = dielectric, 1 = metal (environment reflection tint).
    pub metallic: f64,
    /// 0 = mirror, 1 = matte.
    pub roughness: f64,
}

impl Default for ExtrudeMaterial {
    fn default() -> Self {
        ExtrudeMaterial { color: [1.0, 0.85, 0.1, 1.0], metallic: 0.35, roughness: 0.32 }
    }
}

/// How the side walls of an extruded layer are coloured
/// (v0.11: thickness for 2D images / video).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExtrudeSideMode {
    /// Flat side material colour (pre-v0.11 behaviour).
    #[default]
    Material,
    /// Edge stretch: the silhouette-edge pixels of the source
    /// artwork are stretched along the depth, like the cut
    /// edge of a thick card / sticker. Metallic / roughness
    /// of the side material still apply on top.
    EdgeStretch,
}

/// How the back cap of an extruded layer is coloured (v0.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExtrudeBackMode {
    /// Side material colour (pre-v0.11 behaviour).
    #[default]
    SideMaterial,
    /// Source artwork, mirrored in UV so it reads correctly
    /// when the card is seen from behind (like printing the
    /// same picture on the back of a card).
    Source,
    /// Front material colour (no texture).
    FrontMaterial,
}

/// True 3D extrusion of a flat layer (text / shape / image /
/// video): the alpha silhouette is meshed into front, bevel,
/// side and back faces with separate PBR materials, lit and
/// shadowed like a model layer, with environment (video)
/// reflection. The front face can carry the layer artwork
/// itself (`front_texture`, the "source" front mode), the
/// side walls can stretch the artwork's edge pixels
/// (`side_mode`), so a photo or a playing video becomes a
/// thick card. Not the 2D offset "Extrude" effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtrusionData {
    #[serde(default)]
    pub enabled: bool,
    /// Extrusion depth behind the front face (px, keyframable).
    #[serde(default = "extrude_depth_default")]
    pub depth: Property,
    /// Bevel size (px, keyframable): front face shrinks by this
    /// and steps out to the full silhouette.
    #[serde(default = "extrude_bevel_default")]
    pub bevel: Property,
    /// Bevel steps (1 = single chamfer ring).
    #[serde(default = "extrude_segments_default")]
    pub bevel_segments: u32,
    /// Mesh cell size in source px (smaller = finer contour).
    #[serde(default = "extrude_detail_default")]
    pub detail: f64,
    /// Alpha threshold for the silhouette (0..1).
    #[serde(default = "extrude_threshold_default")]
    pub threshold: f64,
    /// Front face mode: true = source artwork texture
    /// (image / video picture on the front, metallic /
    /// roughness / environment reflection still apply on
    /// top); false = flat front material colour.
    #[serde(default = "default_true")]
    pub front_texture: bool,
    /// Side wall mode (v0.11; default keeps pre-v0.11 look).
    #[serde(default)]
    pub side_mode: ExtrudeSideMode,
    /// Back cap mode (v0.11; default keeps pre-v0.11 look).
    #[serde(default)]
    pub back_mode: ExtrudeBackMode,
    #[serde(default)]
    pub front: ExtrudeMaterial,
    #[serde(default = "extrude_side_default")]
    pub side: ExtrudeMaterial,
    #[serde(default = "extrude_bevel_mat_default")]
    pub bevel_material: ExtrudeMaterial,
    /// Environment reflection source (video/layer/comp), shared
    /// semantics with model layers.
    #[serde(default)]
    pub env_source: EnvSource,
    #[serde(default)]
    pub env_mode: EnvMode,
    #[serde(default = "extrude_one_default")]
    pub reflection: Property,
    #[serde(default = "extrude_one_default")]
    pub env_intensity: Property,
    #[serde(default)]
    pub env_rotation: Property,
}

fn extrude_depth_default() -> Property { Property::new(48.0) }
fn extrude_bevel_default() -> Property { Property::new(6.0) }
fn extrude_segments_default() -> u32 { 2 }
fn extrude_detail_default() -> f64 { 3.0 }
fn extrude_threshold_default() -> f64 { 0.5 }
fn extrude_one_default() -> Property { Property::new(1.0) }
fn extrude_side_default() -> ExtrudeMaterial {
    ExtrudeMaterial { color: [0.72, 0.48, 0.04, 1.0], metallic: 0.55, roughness: 0.38 }
}
fn extrude_bevel_mat_default() -> ExtrudeMaterial {
    ExtrudeMaterial { color: [1.0, 0.93, 0.45, 1.0], metallic: 0.7, roughness: 0.22 }
}

impl Default for ExtrusionData {
    fn default() -> Self {
        ExtrusionData {
            enabled: false,
            depth: extrude_depth_default(),
            bevel: extrude_bevel_default(),
            bevel_segments: extrude_segments_default(),
            detail: extrude_detail_default(),
            threshold: extrude_threshold_default(),
            front_texture: true,
            side_mode: ExtrudeSideMode::Material,
            back_mode: ExtrudeBackMode::SideMaterial,
            front: ExtrudeMaterial::default(),
            side: extrude_side_default(),
            bevel_material: extrude_bevel_mat_default(),
            env_source: EnvSource::None,
            env_mode: EnvMode::Equirect,
            reflection: extrude_one_default(),
            env_intensity: extrude_one_default(),
            env_rotation: Property::new(0.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LayerKind {
    Image {
        asset: Id,
    },
    Video {
        asset: Id,
        include_audio: bool,
    },
    Audio {
        asset: Id,
    },
    Text(TextData),
    Solid {
        color: [f64; 4],
        width: u32,
        height: u32,
    },
    Null,
    Camera,
    Shape(ShapeData),
    Adjustment,
    Light { intensity: f64, color: [f64; 4] },
    /// Precomposition: renders another composition as this layer.
    Comp {
        comp: Id,
    },
    Particles(ParticleData),
    /// 3D model asset (glTF/GLB, OBJ, STL), always 3D.
    Model {
        asset: Id,
        #[serde(default)]
        data: Box<ModelData>,
    },
}

impl LayerKind {
    pub fn label(&self) -> &'static str {
        match self {
            LayerKind::Image { .. } => "画像",
            LayerKind::Video { .. } => "動画",
            LayerKind::Audio { .. } => "音声",
            LayerKind::Text(_) => "テキスト",
            LayerKind::Solid { .. } => "単色",
            LayerKind::Null => "ヌル",
            LayerKind::Camera => "カメラ",
            LayerKind::Comp { .. } => "プリコンポーズ",
            LayerKind::Shape(_) => "シェイプ",
            LayerKind::Adjustment => "調整",
            LayerKind::Light { .. } => "ライト",
            LayerKind::Particles(_) => "パーティクル",
            LayerKind::Model { .. } => "3Dモデル",
        }
    }
    pub fn is_visual(&self) -> bool {
        !matches!(
            self,
            LayerKind::Audio { .. }
                | LayerKind::Null
                | LayerKind::Camera
                | LayerKind::Adjustment
                | LayerKind::Light { .. }
        )
    }
}

/// Transform channels. Scale is in percent (100 = authored size),
/// rotation in degrees, opacity in percent — AE units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub anchor: [Property; 3],
    pub position: [Property; 3],
    pub scale: [Property; 3],
    pub rotation: [Property; 3],
    pub opacity: Property,
}

impl Transform {
    pub fn new(center_x: f64, center_y: f64) -> Transform {
        Transform {
            anchor: [Property::new(0.0), Property::new(0.0), Property::new(0.0)],
            position: [
                Property::new(center_x),
                Property::new(center_y),
                Property::new(0.0),
            ],
            scale: [
                Property::new(100.0),
                Property::new(100.0),
                Property::new(100.0),
            ],
            rotation: [Property::new(0.0), Property::new(0.0), Property::new(0.0)],
            opacity: Property::new(100.0),
        }
    }

    pub fn anchor_at(&self, t: f64) -> Vec3 {
        eval3(&self.anchor, t)
    }
    pub fn position_at(&self, t: f64) -> Vec3 {
        eval3(&self.position, t)
    }
    pub fn scale_at(&self, t: f64) -> Vec3 {
        eval3(&self.scale, t).scale(0.01)
    }
    pub fn rotation_at(&self, t: f64) -> Vec3 {
        eval3(&self.rotation, t)
    }
    pub fn opacity_at(&self, t: f64) -> f64 {
        (self.opacity.eval(t) / 100.0).clamp(0.0, 1.0)
    }

    pub fn matrix_at(&self, t: f64) -> Mat4 {
        Mat4::compose(
            self.position_at(t),
            self.rotation_at(t),
            self.scale_at(t),
            self.anchor_at(t),
        )
    }
}

pub fn eval3(p: &[Property; 3], t: f64) -> Vec3 {
    Vec3::new(p[0].eval(t), p[1].eval(t), p[2].eval(t))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraData {
    pub focal_mm: Property,
    /// Point of interest (two-node camera when `use_target`).
    pub target: [Property; 3],
    pub use_target: bool,
    pub dof_enabled: bool,
    /// Focus distance in px from the camera.
    pub focus_distance: Property,
    /// Blur strength multiplier (0..=4).
    pub dof_strength: Property,
}

impl Default for CameraData {
    fn default() -> Self {
        CameraData {
            focal_mm: Property::new(50.0),
            target: [Property::new(0.0), Property::new(0.0), Property::new(0.0)],
            use_target: true,
            dof_enabled: false,
            focus_distance: Property::new(2666.0),
            dof_strength: Property::new(1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaskMode {
    Add,
    Subtract,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MaskShape {
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    Ellipse {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    /// Bezier path in layer-local coordinates. Each vertex:
    /// (point, in-handle offset, out-handle offset).
    Path {
        points: Vec<([f64; 2], [f64; 2], [f64; 2])>,
        closed: bool,
    },
}

/// One keyframed mask shape (v0.8). `frame` is in comp frames,
/// like every other keyframe time in the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaskKeyframe {
    pub frame: f64,
    pub shape: MaskShape,
    /// Feather width in px at this keyframe.
    pub feather: f64,
    /// Per-vertex feather (Path vertices; empty = `feather` for
    /// every vertex).
    #[serde(default)]
    pub vertex_feathers: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mask {
    pub id: Id,
    pub name: String,
    pub mode: MaskMode,
    pub shape: MaskShape,
    /// Feather width in px (full alpha transition width; the
    /// SDF renderer reaches full alpha `feather / 2` inside the
    /// edge). With keyframes this is the "current" value the UI
    /// edits; `eval_at` uses the keyframed values instead.
    pub feather: f64,
    pub enabled: bool,
    /// Mask expansion in px: positive grows the mask, negative
    /// shrinks it (AE mask expansion). Not keyframed.
    #[serde(default)]
    pub expansion: f64,
    /// Shape keyframes, sorted by frame. Empty = static shape.
    #[serde(default)]
    pub keyframes: Vec<MaskKeyframe>,
    /// Per-vertex feather for the static shape (Path vertices;
    /// empty = `feather` for every vertex).
    #[serde(default)]
    pub vertex_feathers: Vec<f64>,
}

/// A mask evaluated at one time: a closed polygon in layer-local
/// coordinates plus the feather at every polygon vertex.
/// `vertex_feathers` always has the same length as `polygon`
/// (interpolation resamples both together).
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedMask {
    pub polygon: Vec<(f64, f64)>,
    /// Scalar feather at this time (interpolated).
    pub feather: f64,
    pub vertex_feathers: Vec<f64>,
}

impl Mask {
    /// Evaluate the mask shape at comp frame `t`.
    ///
    /// Without keyframes this is the static shape. Outside the
    /// keyframed range the end keyframe is held. Between two
    /// keyframes both shapes are polygonised (Rect = 4 points,
    /// Ellipse = 48 points, Path = flattened bezier), resampled
    /// by arc length to a common vertex count
    /// (`max(vertex counts, 32)`, capped at 256), aligned by the
    /// rotation shift with the smallest total vertex distance,
    /// then linearly interpolated. Feather and per-vertex
    /// feathers interpolate along with the shape.
    pub fn eval_at(&self, t: f64) -> EvaluatedMask {
        if self.keyframes.is_empty() {
            return eval_shape(&self.shape, self.feather, &self.vertex_feathers);
        }
        // Do not trust stored order (hand-edited JSON).
        let mut keys: Vec<&MaskKeyframe> = self.keyframes.iter().collect();
        keys.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
        let first = keys[0];
        let last = keys[keys.len() - 1];
        if t <= first.frame {
            return eval_shape(&first.shape, first.feather, &first.vertex_feathers);
        }
        if t >= last.frame {
            return eval_shape(&last.shape, last.feather, &last.vertex_feathers);
        }
        let hi = keys.iter().position(|k| k.frame >= t).unwrap_or(keys.len() - 1);
        let (a, b) = (keys[hi - 1], keys[hi]);
        let span = b.frame - a.frame;
        let u = if span > 1e-12 { (t - a.frame) / span } else { 0.0 };
        interpolate_masks(a, b, u.clamp(0.0, 1.0))
    }

    /// Record the current shape / feather / vertex feathers as a
    /// keyframe at `frame`, replacing any keyframe already there.
    /// Keyframes stay sorted by frame.
    pub fn set_keyframe(&mut self, frame: f64) {
        let key = MaskKeyframe {
            frame,
            shape: self.shape.clone(),
            feather: self.feather,
            vertex_feathers: self.vertex_feathers.clone(),
        };
        if let Some(existing) = self
            .keyframes
            .iter_mut()
            .find(|k| (k.frame - frame).abs() < 1e-9)
        {
            *existing = key;
        } else {
            self.keyframes.push(key);
        }
        self.keyframes
            .sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
    }

    /// Remove the keyframe at `frame`. Returns false when there
    /// was none.
    pub fn remove_keyframe(&mut self, frame: f64) -> bool {
        let before = self.keyframes.len();
        self.keyframes.retain(|k| (k.frame - frame).abs() >= 1e-9);
        self.keyframes.len() != before
    }
}

/// Polygonise one shape, mapping per-vertex feathers onto the
/// polygon vertices. Vertices without an authored feather fall
/// back to the scalar `feather`.
fn eval_shape(shape: &MaskShape, feather: f64, vertex_feathers: &[f64]) -> EvaluatedMask {
    let vf = |i: usize| vertex_feathers.get(i).copied().unwrap_or(feather);
    let (polygon, feathers): (Vec<(f64, f64)>, Vec<f64>) = match shape {
        MaskShape::Rect { x, y, w, h } => (
            vec![(*x, *y), (x + w, *y), (x + w, y + h), (*x, y + h)],
            (0..4).map(vf).collect(),
        ),
        MaskShape::Ellipse { x, y, w, h } => {
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let (rx, ry) = (w / 2.0, h / 2.0);
            let n = 48;
            let polygon = (0..n)
                .map(|i| {
                    let a = i as f64 / n as f64 * std::f64::consts::TAU;
                    (cx + rx * a.cos(), cy + ry * a.sin())
                })
                .collect();
            // Vertex feathers only map 1:1 when authored for all
            // 48 polygon vertices; otherwise the scalar applies.
            let feathers = if vertex_feathers.len() == n {
                vertex_feathers.to_vec()
            } else {
                vec![feather; n]
            };
            (polygon, feathers)
        }
        MaskShape::Path { points, closed } => flatten_mask_path(points, *closed, feather, vertex_feathers),
    };
    EvaluatedMask {
        polygon,
        feather,
        vertex_feathers: feathers,
    }
}

/// Flatten a bezier mask path (24 steps per segment, matching the
/// renderer's historical flattening), interpolating each
/// segment's end-vertex feathers along the samples.
fn flatten_mask_path(
    points: &[([f64; 2], [f64; 2], [f64; 2])],
    closed: bool,
    feather: f64,
    vertex_feathers: &[f64],
) -> (Vec<(f64, f64)>, Vec<f64>) {
    let n = points.len();
    if n == 0 {
        return (Vec::new(), Vec::new());
    }
    let vf = |i: usize| vertex_feathers.get(i).copied().unwrap_or(feather);
    if n == 1 {
        return (vec![(points[0].0[0], points[0].0[1])], vec![vf(0)]);
    }
    let segments = if closed { n } else { n - 1 };
    let steps = 24;
    let mut polygon = Vec::with_capacity(segments * steps + 1);
    let mut feathers = Vec::with_capacity(segments * steps + 1);
    for i in 0..segments {
        let (p0, _, out_h) = points[i];
        let j = (i + 1) % n;
        let (p1, in_h, _) = points[j];
        let c1 = [p0[0] + out_h[0], p0[1] + out_h[1]];
        let c2 = [p1[0] + in_h[0], p1[1] + in_h[1]];
        for s in 0..steps {
            let u = s as f64 / steps as f64;
            let v = 1.0 - u;
            let x = v * v * v * p0[0]
                + 3.0 * v * v * u * c1[0]
                + 3.0 * v * u * u * c2[0]
                + u * u * u * p1[0];
            let y = v * v * v * p0[1]
                + 3.0 * v * v * u * c1[1]
                + 3.0 * v * u * u * c2[1]
                + u * u * u * p1[1];
            polygon.push((x, y));
            feathers.push(vf(i) + (vf(j) - vf(i)) * u);
        }
    }
    if !closed {
        // The closing edge runs back to the first sample; keep the
        // authored end vertex so the region matches the path.
        polygon.push((points[n - 1].0[0], points[n - 1].0[1]));
        feathers.push(vf(n - 1));
    }
    (polygon, feathers)
}

/// Arc-length resample a closed polygon (and its per-vertex
/// feathers) to exactly `count` vertices, starting at vertex 0.
fn resample_polygon(
    polygon: &[(f64, f64)],
    feathers: &[f64],
    count: usize,
) -> (Vec<(f64, f64)>, Vec<f64>) {
    if polygon.is_empty() || count == 0 {
        return (Vec::new(), Vec::new());
    }
    let n = polygon.len();
    let edge_len = |i: usize| {
        let (ax, ay) = polygon[i];
        let (bx, by) = polygon[(i + 1) % n];
        ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt()
    };
    let total: f64 = (0..n).map(edge_len).sum();
    if total <= 1e-12 {
        return (
            vec![polygon[0]; count],
            vec![feathers.first().copied().unwrap_or(0.0); count],
        );
    }
    let feather_at = |i: usize| feathers.get(i).copied().unwrap_or(0.0);
    let mut out_poly = Vec::with_capacity(count);
    let mut out_feather = Vec::with_capacity(count);
    let mut edge = 0usize;
    let mut edge_start = 0.0f64; // arc length at `edge`'s start
    for i in 0..count {
        let target = total * i as f64 / count as f64;
        while edge < n - 1 && edge_start + edge_len(edge) < target {
            edge_start += edge_len(edge);
            edge += 1;
        }
        // The final edge wraps to vertex 0; targets never pass it.
        let len = edge_len(edge);
        let u = if len > 1e-12 {
            ((target - edge_start) / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (ax, ay) = polygon[edge];
        let (bx, by) = polygon[(edge + 1) % n];
        out_poly.push((ax + (bx - ax) * u, ay + (by - ay) * u));
        let (fa, fb) = (feather_at(edge), feather_at((edge + 1) % n));
        out_feather.push(fa + (fb - fa) * u);
    }
    (out_poly, out_feather)
}

fn interpolate_masks(a: &MaskKeyframe, b: &MaskKeyframe, u: f64) -> EvaluatedMask {
    let ea = eval_shape(&a.shape, a.feather, &a.vertex_feathers);
    let eb = eval_shape(&b.shape, b.feather, &b.vertex_feathers);
    let feather = a.feather + (b.feather - a.feather) * u;
    if ea.polygon.is_empty() || eb.polygon.is_empty() {
        // Degenerate end shape: hold whichever side has area
        // until the keyframe itself (avoids NaN resampling).
        let held = if ea.polygon.is_empty() { eb } else { ea };
        return EvaluatedMask { feather, ..held };
    }
    let count = ea.polygon.len().max(eb.polygon.len()).max(32).min(256);
    let (pa, fa) = resample_polygon(&ea.polygon, &ea.vertex_feathers, count);
    let (pb, fb) = resample_polygon(&eb.polygon, &eb.vertex_feathers, count);
    // Align start vertices: try every rotation shift of B (and,
    // for shapes authored with opposite winding, the reversed
    // traversal) and keep the correspondence with the smallest
    // total squared vertex distance. Reversal must win clearly,
    // otherwise symmetric shapes would flip instead of move.
    let shift_cost = |seq: &[(f64, f64)], shift: usize| -> f64 {
        (0..count)
            .map(|i| {
                let (ax, ay) = pa[i];
                let (bx, by) = seq[(i + shift) % count];
                (bx - ax).powi(2) + (by - ay).powi(2)
            })
            .sum()
    };
    let best_shift = |seq: &[(f64, f64)]| -> (usize, f64) {
        (0..count)
            .map(|s| (s, shift_cost(seq, s)))
            .fold((0, f64::INFINITY), |best, cur| {
                if cur.1 < best.1 { cur } else { best }
            })
    };
    let (shift, cost) = best_shift(&pb);
    let pb_rev: Vec<(f64, f64)> = pb.iter().rev().copied().collect();
    let fb_rev: Vec<f64> = fb.iter().rev().copied().collect();
    let (rev_shift, rev_cost) = best_shift(&pb_rev);
    let (pb, fb, shift) = if rev_cost < cost * 0.5 {
        (pb_rev, fb_rev, rev_shift)
    } else {
        (pb, fb, shift)
    };
    let polygon = (0..count)
        .map(|i| {
            let (ax, ay) = pa[i];
            let (bx, by) = pb[(i + shift) % count];
            (ax + (bx - ax) * u, ay + (by - ay) * u)
        })
        .collect();
    let vertex_feathers = (0..count)
        .map(|i| fa[i] + (fb[(i + shift) % count] - fa[i]) * u)
        .collect();
    EvaluatedMask {
        polygon,
        feather,
        vertex_feathers,
    }
}

/// One rotobrush stroke (v0.8): a polyline in layer-local
/// coordinates painted at one comp frame. Paint strokes
/// (`erase = false`) define the kept region; erase strokes cut
/// back into it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RotoStroke {
    pub frame: f64,
    pub points: Vec<[f64; 2]>,
    /// Brush radius in px.
    pub radius: f64,
    pub erase: bool,
    /// Edge softness in px (full transition width, centred on
    /// the brush radius).
    #[serde(default)]
    pub feather: f64,
}

/// Rotobrush matte data for a layer. Strokes are keyframed by
/// frame: the strokes of the latest keyframe at or before the
/// current time apply (hold, no interpolation), and
/// `propagate_to` copies them forward for the next keyframe.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RotoData {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub strokes: Vec<RotoStroke>,
}

impl RotoData {
    /// Strokes of the latest keyframe at or before `t`; empty
    /// when no keyframe exists yet.
    pub fn strokes_at(&self, t: f64) -> Vec<&RotoStroke> {
        let Some(latest) = self
            .strokes
            .iter()
            .map(|s| s.frame)
            .filter(|f| *f <= t + 1e-9)
            .fold(None::<f64>, |acc, f| Some(acc.map_or(f, |a: f64| a.max(f))))
        else {
            return Vec::new();
        };
        self.strokes
            .iter()
            .filter(|s| (s.frame - latest).abs() < 1e-9)
            .collect()
    }

    /// Copy the previous keyframe's strokes (the latest frame
    /// strictly before `frame`) onto `frame`, replacing any
    /// strokes already there. Returns how many strokes were
    /// copied; 0 when there is no earlier keyframe.
    pub fn propagate_to(&mut self, frame: f64) -> usize {
        let Some(prev) = self
            .strokes
            .iter()
            .map(|s| s.frame)
            .filter(|f| *f < frame - 1e-9)
            .fold(None::<f64>, |acc, f| Some(acc.map_or(f, |a: f64| a.max(f))))
        else {
            return 0;
        };
        let copied: Vec<RotoStroke> = self
            .strokes
            .iter()
            .filter(|s| (s.frame - prev).abs() < 1e-9)
            .map(|s| RotoStroke { frame, ..s.clone() })
            .collect();
        let count = copied.len();
        self.strokes.retain(|s| (s.frame - frame).abs() >= 1e-9);
        self.strokes.extend(copied);
        count
    }

    /// Sorted unique keyframe frames that carry strokes.
    pub fn keyframe_frames(&self) -> Vec<f64> {
        let mut frames: Vec<f64> = Vec::new();
        for stroke in &self.strokes {
            if !frames.iter().any(|f| (f - stroke.frame).abs() < 1e-9) {
                frames.push(stroke.frame);
            }
        }
        frames.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        frames
    }
}

/// Slow-motion / frame-interpolation mode for video layers
/// (v0.8). Consumed by kasane-media; core only stores the choice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlowMoMode {
    #[default]
    Off,
    FrameBlend,
    OpticalFlow,
}

impl SlowMoMode {
    pub fn label(self) -> &'static str {
        match self {
            SlowMoMode::Off => "オフ",
            SlowMoMode::FrameBlend => "フレームブレンド",
            SlowMoMode::OpticalFlow => "オプティカルフロー",
        }
    }
    pub const ALL: [SlowMoMode; 3] = [
        SlowMoMode::Off,
        SlowMoMode::FrameBlend,
        SlowMoMode::OpticalFlow,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectKind {
    GaussianBlur,
    Glow,
    ColorAdjust,
    Posterize,
    Threshold,
    Duotone,
    RgbShift,
    Pixelate,
    Invert,
    Sharpen,
    Halftone,
    Glitch,
    Kaleidoscope,
    WaveWarp,
    FilmGrain,
    Vignette,
    DropShadow,
    ChromaKey,
    LumaKey,
    HueKey,
    Extrude,
    CornerPin,
    MeshWarp,
    FractalNoise,
    TurbulentDisplace,
    FourColorGradient,
    LensFlare,
    PosterizeTime,
    Cloth,
    AtmosphericFog,
}

impl EffectKind {
    pub fn label(self) -> &'static str {
        match self {
            EffectKind::GaussianBlur => "ガウスブラー",
            EffectKind::Glow => "グロー",
            EffectKind::ColorAdjust => "色調補正",
            EffectKind::Posterize => "ポスタリゼーション",
            EffectKind::Threshold => "二値化",
            EffectKind::Duotone => "デュオトーン",
            EffectKind::RgbShift => "RGBずれ",
            EffectKind::Pixelate => "モザイク",
            EffectKind::Invert => "反転",
            EffectKind::Sharpen => "シャープ",
            EffectKind::Halftone => "ハーフトーン",
            EffectKind::Glitch => "グリッチ",
            EffectKind::Kaleidoscope => "万華鏡",
            EffectKind::WaveWarp => "波形ワープ",
            EffectKind::FilmGrain => "フィルムグレイン",
            EffectKind::Vignette => "ビネット",
            EffectKind::DropShadow => "ドロップシャドウ",
            EffectKind::ChromaKey => "クロマキー",
            EffectKind::LumaKey => "ルミナンスキー",
            EffectKind::HueKey => "カラーレンジ（色相）",
            EffectKind::Extrude => "押し出し／金属エンボス",
            EffectKind::CornerPin => "コーナーピン",
            EffectKind::MeshWarp => "メッシュ変形",
            EffectKind::FractalNoise => "フラクタルノイズ",
            EffectKind::TurbulentDisplace => "タービュレントディスプレイス",
            EffectKind::FourColorGradient => "4色グラデーション",
            EffectKind::LensFlare => "レンズフレア",
            EffectKind::PosterizeTime => "ポスタライズタイム",
            EffectKind::Cloth => "布シミュレーション",
            EffectKind::AtmosphericFog => "大気遠近（霞み）",
        }
    }
    /// (name, default, min, max) for each parameter.
    pub fn param_defs(self) -> &'static [(&'static str, f64, f64, f64)] {
        match self {
            EffectKind::GaussianBlur => &[("ぼかし量", 8.0, 0.0, 200.0)],
            EffectKind::Glow => &[
                ("半径", 24.0, 0.0, 200.0),
                ("強さ", 1.0, 0.0, 4.0),
                ("しきい値", 0.5, 0.0, 1.0),
            ],
            EffectKind::ColorAdjust => &[
                ("明るさ", 0.0, -1.0, 1.0),
                ("コントラスト", 0.0, -1.0, 1.0),
                ("彩度", 0.0, -1.0, 2.0),
                ("色相", 0.0, -180.0, 180.0),
            ],
            EffectKind::Posterize => &[("階調数", 4.0, 2.0, 32.0)],
            EffectKind::Threshold => &[("しきい値", 0.5, 0.0, 1.0)],
            EffectKind::Duotone => &[
                ("暗部 R", 0.05, 0.0, 1.0),
                ("暗部 G", 0.0, 0.0, 1.0),
                ("暗部 B", 0.25, 0.0, 1.0),
                ("明部 R", 1.0, 0.0, 1.0),
                ("明部 G", 0.85, 0.0, 1.0),
                ("明部 B", 0.2, 0.0, 1.0),
            ],
            EffectKind::RgbShift => &[
                ("ずれ X", 8.0, -100.0, 100.0),
                ("ずれ Y", 0.0, -100.0, 100.0),
            ],
            EffectKind::Pixelate => &[("ブロックサイズ", 16.0, 1.0, 128.0)],
            EffectKind::Invert => &[("量", 1.0, 0.0, 1.0)],
            EffectKind::Sharpen => &[("量", 1.0, 0.0, 4.0)],
            EffectKind::Halftone => &[("ドットサイズ", 10.0, 3.0, 60.0), ("角度", 15.0, 0.0, 90.0)],
            EffectKind::Glitch => &[("量", 0.6, 0.0, 1.0), ("スライス高さ", 24.0, 2.0, 200.0), ("RGBずれ", 14.0, 0.0, 80.0), ("シード", 1.0, 0.0, 999.0)],
            EffectKind::Kaleidoscope => &[("分割数", 8.0, 2.0, 32.0), ("回転", 0.0, -180.0, 180.0)],
            EffectKind::WaveWarp => &[("振幅", 24.0, 0.0, 200.0), ("波長", 160.0, 20.0, 1000.0), ("速度", 1.0, -5.0, 5.0)],
            EffectKind::FilmGrain => &[("量", 0.18, 0.0, 1.0), ("シード", 1.0, 0.0, 999.0)],
            EffectKind::Vignette => &[("量", 0.55, 0.0, 1.0), ("半径", 0.75, 0.1, 1.5)],
            EffectKind::DropShadow => &[("距離 X", 14.0, -200.0, 200.0), ("距離 Y", 14.0, -200.0, 200.0), ("ぼかし", 10.0, 0.0, 100.0), ("不透明度", 0.65, 0.0, 1.0)],
            EffectKind::ChromaKey => &[("キー R", 0.0, 0.0, 1.0), ("キー G", 1.0, 0.0, 1.0), ("キー B", 0.0, 0.0, 1.0), ("許容", 0.35, 0.0, 1.5), ("柔らかさ", 0.15, 0.0, 1.0), ("スピル除去", 0.7, 0.0, 1.0)],
            EffectKind::LumaKey => &[("しきい値", 0.25, 0.0, 1.0), ("柔らかさ", 0.15, 0.0, 1.0), ("反転", 0.0, 0.0, 1.0)],
            EffectKind::HueKey => &[("色相", 120.0, 0.0, 360.0), ("範囲", 40.0, 0.0, 180.0), ("柔らかさ", 20.0, 0.0, 180.0), ("スピル除去", 0.5, 0.0, 1.0)],
            EffectKind::Extrude => &[("深度", 28.0, 0.0, 200.0), ("角度", 135.0, 0.0, 360.0), ("ベベル", 0.5, 0.0, 1.0), ("側面 R", 0.25, 0.0, 1.0), ("側面 G", 0.25, 0.0, 1.0), ("側面 B", 0.3, 0.0, 1.0), ("金属質感", 0.7, 0.0, 1.0), ("ハイライト", 0.6, 0.0, 1.0)],
            EffectKind::CornerPin => &[("左上 X", 0.0, -1000.0, 1000.0), ("左上 Y", 0.0, -1000.0, 1000.0), ("右上 X", 0.0, -1000.0, 1000.0), ("右上 Y", 0.0, -1000.0, 1000.0), ("右下 X", 0.0, -1000.0, 1000.0), ("右下 Y", 0.0, -1000.0, 1000.0), ("左下 X", 0.0, -1000.0, 1000.0), ("左下 Y", 0.0, -1000.0, 1000.0)],
            EffectKind::MeshWarp => &[("左上 X", 0.0, -500.0, 500.0), ("左上 Y", 0.0, -500.0, 500.0), ("上 X", 0.0, -500.0, 500.0), ("上 Y", 0.0, -500.0, 500.0), ("右上 X", 0.0, -500.0, 500.0), ("右上 Y", 0.0, -500.0, 500.0), ("左 X", 0.0, -500.0, 500.0), ("左 Y", 0.0, -500.0, 500.0), ("中央 X", 0.0, -500.0, 500.0), ("中央 Y", 0.0, -500.0, 500.0), ("右 X", 0.0, -500.0, 500.0), ("右 Y", 0.0, -500.0, 500.0), ("左下 X", 0.0, -500.0, 500.0), ("左下 Y", 0.0, -500.0, 500.0), ("下 X", 0.0, -500.0, 500.0), ("下 Y", 0.0, -500.0, 500.0), ("右下 X", 0.0, -500.0, 500.0), ("右下 Y", 0.0, -500.0, 500.0)],
            // スケール = 特徴サイズ (px)。展開をキーフレームすると
            // ノイズがモーフィングする (時間方向のサンプル位置)。
            EffectKind::FractalNoise => &[("スケール", 120.0, 4.0, 1000.0), ("コントラスト", 1.0, 0.0, 3.0), ("明るさ", 0.0, -1.0, 1.0), ("オクターブ", 4.0, 1.0, 8.0), ("展開", 0.0, -100.0, 100.0), ("不透明度", 1.0, 0.0, 1.0)],
            EffectKind::TurbulentDisplace => &[("量", 30.0, 0.0, 200.0), ("サイズ", 120.0, 4.0, 1000.0), ("複雑さ", 3.0, 1.0, 8.0), ("展開", 0.0, -100.0, 100.0)],
            EffectKind::FourColorGradient => &[
                ("左上 R", 1.0, 0.0, 1.0), ("左上 G", 0.2, 0.0, 1.0), ("左上 B", 0.2, 0.0, 1.0),
                ("右上 R", 0.2, 0.0, 1.0), ("右上 G", 0.8, 0.0, 1.0), ("右上 B", 1.0, 0.0, 1.0),
                ("右下 R", 1.0, 0.0, 1.0), ("右下 G", 0.85, 0.0, 1.0), ("右下 B", 0.2, 0.0, 1.0),
                ("左下 R", 0.3, 0.0, 1.0), ("左下 G", 0.2, 0.0, 1.0), ("左下 B", 0.9, 0.0, 1.0),
                ("不透明度", 1.0, 0.0, 1.0),
            ],
            // 位置はレイヤーサイズに対する %、サイズも % (100 = 標準)。
            EffectKind::LensFlare => &[("位置 X", 50.0, -50.0, 150.0), ("位置 Y", 50.0, -50.0, 150.0), ("明るさ", 1.0, 0.0, 3.0), ("サイズ", 100.0, 10.0, 400.0)],
            // コンポの fps 以上では無効 (中立)。renderer がサンプル
            // 時刻を量子化するので apply_effect 単体では何もしない。
            EffectKind::PosterizeTime => &[("フレームレート", 8.0, 1.0, 60.0)],
            // Cloth simulation (v0.9). Forces are px/s^2 (wind is
            // divided by 質量); ピン解除フレーム / 開始フレーム are
            // layer-local frame times (30 fps reference: the sim
            // clock is (t - 開始フレーム) / 30 seconds, dt = 1/60).
            // ピン留め: 0=なし 1=上端 2=左端 3=右端 4=下端 5=四隅,
            // plus free pins in `Effect::cloth_pins`.
            // ピン解除フレーム < 0 means pins never release.
            EffectKind::Cloth => &[
                ("風 X", 500.0, -4000.0, 4000.0),
                ("風 Y", 0.0, -4000.0, 4000.0),
                ("風 Z", 0.0, -4000.0, 4000.0),
                ("乱流", 0.7, 0.0, 3.0),
                ("重力", 600.0, -4000.0, 4000.0),
                ("硬さ", 0.85, 0.0, 1.0),
                ("減衰", 0.02, 0.0, 0.5),
                ("質量", 1.0, 0.1, 10.0),
                ("ピン留め", 0.0, 0.0, 5.0),
                ("ピン解除フレーム", -1.0, -1.0, 3600.0),
                ("開始フレーム", 0.0, -300.0, 3600.0),
                ("グリッド", 28.0, 4.0, 64.0),
                ("シード", 1.0, 0.0, 999.0),
                ("陰影", 0.65, 0.0, 1.0),
                ("初速 X", 0.0, -2000.0, 2000.0),
                ("初速 Y", 0.0, -2000.0, 2000.0),
                ("初速 Z", 0.0, -2000.0, 2000.0),
                ("余白", 420.0, 0.0, 2048.0),
                ("うねり", 1.0, 0.0, 4.0),
                // Region mask (normalised Y): particles outside
                // [上, 下] stay at their rest position, with a
                // smooth mobility ramp over 範囲ぼかし at each
                // edge (hem / hair only cloth). 上=0, 下=1 (the
                // defaults) applies to the whole layer.
                ("適用範囲 上", 0.0, 0.0, 1.0),
                ("適用範囲 下", 1.0, 0.0, 1.0),
                ("範囲ぼかし", 0.15, 0.0, 0.5),
                // 0 = single band [上, 下]; 1 = two bands
                // (above 上 and below 下 move, middle stays —
                // hair + hem only, torso still).
                ("範囲モード", 0.0, 0.0, 1.0),
                // v0.10 cloth fixes (appended; indices 0..22 unchanged):
                // self-collision on/off, hard stretch limit (x rest
                // length), silhouette boundary smoothing (0/1/2 =
                // subdivision 1/2/4), collision thickness px
                // (0 = auto from cell size).
                ("自己衝突", 1.0, 0.0, 1.0),
                ("最大伸び", 1.35, 1.0, 3.0),
                ("境界滑らかさ", 1.0, 0.0, 2.0),
                ("衝突厚み", 0.0, 0.0, 100.0),
            ],
            // Atmospheric perspective (v0.9): mix toward a haze
            // colour, with contrast / saturation loss.
            EffectKind::AtmosphericFog => &[
                ("霞み量", 0.35, 0.0, 1.0),
                ("霞み R", 0.82, 0.0, 1.0),
                ("霞み G", 0.83, 0.0, 1.0),
                ("霞み B", 0.80, 0.0, 1.0),
                ("コントラスト低下", 0.5, 0.0, 1.0),
                // v0.10 distance-linked haze: when 距離連動 >= 0.5 the
                // renderer adjusts 霞み量 by camera distance:
                // amount + 距離霞み * (distance - 基準距離) / 1000,
                // clamped 0..1 (nearer = clearer, farther = hazier).
                // Per array copy this is automatic.
                ("距離連動", 0.0, 0.0, 1.0),
                ("基準距離", 1200.0, 0.0, 10000.0),
                ("距離霞み", 0.25, 0.0, 2.0),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectParam {
    pub name: String,
    pub prop: Property,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub id: Id,
    pub kind: EffectKind,
    pub enabled: bool,
    pub params: Vec<EffectParam>,
    /// Free cloth pins (Cloth effect only): normalised layer
    /// coordinates, 0..1 on both axes. The nearest grid particle
    /// is pinned. Empty for every other effect kind; absent in
    /// older project files.
    #[serde(default)]
    pub cloth_pins: Vec<[f64; 2]>,
}

impl EffectKind {
    pub const ALL: [EffectKind; 30] = [
        EffectKind::GaussianBlur,
        EffectKind::Glow,
        EffectKind::ColorAdjust,
        EffectKind::Posterize,
        EffectKind::Threshold,
        EffectKind::Duotone,
        EffectKind::RgbShift,
        EffectKind::Pixelate,
        EffectKind::Invert,
        EffectKind::Sharpen,
        EffectKind::Halftone,
        EffectKind::Glitch,
        EffectKind::Kaleidoscope,
        EffectKind::WaveWarp,
        EffectKind::FilmGrain,
        EffectKind::Vignette,
        EffectKind::DropShadow,
        EffectKind::ChromaKey,
        EffectKind::LumaKey,
        EffectKind::HueKey,
        EffectKind::Extrude,
        EffectKind::CornerPin,
        EffectKind::MeshWarp,
        EffectKind::FractalNoise,
        EffectKind::TurbulentDisplace,
        EffectKind::FourColorGradient,
        EffectKind::LensFlare,
        EffectKind::PosterizeTime,
        EffectKind::Cloth,
        EffectKind::AtmosphericFog,
    ];
    pub fn category(self) -> &'static str {
        match self {
            EffectKind::GaussianBlur | EffectKind::Sharpen => "ブラー＆シャープ",
            EffectKind::Glow | EffectKind::DropShadow => "描画",
            EffectKind::ColorAdjust | EffectKind::Posterize | EffectKind::Threshold
            | EffectKind::Duotone | EffectKind::Invert
            | EffectKind::AtmosphericFog => "カラー補正",
            EffectKind::RgbShift | EffectKind::Glitch | EffectKind::Pixelate
            | EffectKind::WaveWarp | EffectKind::Kaleidoscope => "ディストーション",
            EffectKind::Halftone | EffectKind::FilmGrain | EffectKind::Vignette => "スタイライズ",
            EffectKind::ChromaKey | EffectKind::LumaKey | EffectKind::HueKey => "キーイング",
            EffectKind::Extrude => "描画",
            EffectKind::CornerPin | EffectKind::MeshWarp
            | EffectKind::TurbulentDisplace | EffectKind::Cloth => "ディストーション",
            EffectKind::FractalNoise => "ノイズ＆グレイン",
            EffectKind::FourColorGradient | EffectKind::LensFlare => "描画",
            EffectKind::PosterizeTime => "時間",
        }
    }
}

impl Effect {
    pub fn new(id: Id, kind: EffectKind) -> Effect {
        Effect {
            id,
            kind,
            enabled: true,
            params: kind
                .param_defs()
                .iter()
                .map(|(name, def, _, _)| EffectParam {
                    name: name.to_string(),
                    prop: Property::new(*def),
                })
                .collect(),
            cloth_pins: Vec::new(),
        }
    }
    pub fn param_at(&self, idx: usize, t: f64) -> f64 {
        self.params.get(idx).map(|p| p.prop.eval(t)).unwrap_or(0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RepeaterMode {
    #[default]
    Grid,
    Radial,
    /// 3D array: copies stepped by XYZ offset / rotation /
    /// scale increments (poster rows receding in depth).
    Array3d,
}

/// How a flat (plane) layer looks from behind when the camera
/// orbits past it. Mirror is the historical behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackfaceMode {
    /// Same artwork, mirrored (seen through the plane).
    #[default]
    Mirror,
    /// Invisible from behind.
    Hide,
    /// Flat colour (card back).
    Color,
    /// Another image/video asset stretched to the plane.
    Asset,
}

/// Tile/repeater: draw the layer in a grid (pattern backgrounds)
/// or radially around the centre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Repeater {
    pub enabled: bool,
    #[serde(default)]
    pub mode: RepeaterMode,
    /// Radial: copy count, radius (px), start angle (deg).
    #[serde(default = "radial_count_default")]
    pub radial_count: u32,
    #[serde(default = "radial_radius_default")]
    pub radial_radius: f64,
    #[serde(default)]
    pub radial_start_deg: f64,
    pub count_x: u32,
    pub count_y: u32,
    pub spacing_x: f64,
    pub spacing_y: f64,
    /// Extra rotation (deg) per step away from the centre cell.
    pub rotation_step: f64,
    /// Scale multiplier per step away from the centre cell.
    pub scale_decay: f64,
    /// Opacity multiplier per step away from the centre cell.
    pub opacity_decay: f64,
    /// Array3d: copy count (fractional part fades the last copy
    /// in), per-step XYZ offset (layer-local px), per-step XYZ
    /// rotation increment (deg) and per-step scale multiplier.
    /// All keyframable Properties.
    #[serde(default = "array_count_default")]
    pub array_count: Property,
    #[serde(default = "array_offset_default")]
    pub array_offset: [Property; 3],
    #[serde(default = "array_rotation_default")]
    pub array_rotation: [Property; 3],
    #[serde(default = "array_scale_default")]
    pub array_scale: Property,
    /// Array3d: cloth phase offset per copy, in frames. Copy k
    /// evaluates cloth effects at t + k * phase, so copies do
    /// not undulate in lockstep. Keyframable.
    #[serde(default = "array_phase_default")]
    pub array_phase: Property,
}

fn array_count_default() -> Property { Property::new(3.0) }
fn array_offset_default() -> [Property; 3] {
    [Property::new(0.0), Property::new(0.0), Property::new(160.0)]
}
fn array_rotation_default() -> [Property; 3] {
    [Property::new(0.0), Property::new(0.0), Property::new(0.0)]
}
fn array_scale_default() -> Property { Property::new(1.0) }
fn array_phase_default() -> Property { Property::new(6.0) }

fn radial_count_default() -> u32 { 8 }
fn radial_radius_default() -> f64 { 300.0 }
impl Default for Repeater {
    fn default() -> Self {
        Repeater {
            enabled: false,
            mode: RepeaterMode::Grid,
            radial_count: 8,
            radial_radius: 300.0,
            radial_start_deg: 0.0,
            count_x: 5,
            count_y: 3,
            spacing_x: 320.0,
            spacing_y: 320.0,
            rotation_step: 0.0,
            scale_decay: 1.0,
            opacity_decay: 1.0,
            array_count: array_count_default(),
            array_offset: array_offset_default(),
            array_rotation: array_rotation_default(),
            array_scale: array_scale_default(),
            array_phase: array_phase_default(),
        }
    }
}

/// Echo: composite past states of the layer with decaying opacity
/// (afterimage trails).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Echo {
    pub enabled: bool,
    pub samples: u32,
    pub delay_frames: f64,
    pub decay: f64,
}

impl Default for Echo {
    fn default() -> Self {
        Echo {
            enabled: false,
            samples: 5,
            delay_frames: 2.0,
            decay: 0.6,
        }
    }
}

/// 3D material options (AE-style): how light layers shade this
/// layer and whether it casts / receives projected shadows.
/// Only meaningful for 3D layers; ignored otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Material {
    /// Ambient light response (floor brightness with lights present).
    #[serde(default = "material_ambient_default")]
    pub ambient: f64,
    /// Diffuse response to light direction (N·L).
    #[serde(default = "material_diffuse_default")]
    pub diffuse: f64,
    /// Specular highlight strength (half-vector approximation).
    #[serde(default)]
    pub specular: f64,
    /// Specular exponent; larger = tighter highlight.
    #[serde(default = "material_shininess_default")]
    pub shininess: f64,
    /// Cast a projected shadow onto receiving layers behind.
    #[serde(default)]
    pub casts_shadow: bool,
    /// Receive shadows from casting layers in front.
    #[serde(default = "default_true")]
    pub receives_shadow: bool,
}

fn material_ambient_default() -> f64 { 0.35 }
fn material_diffuse_default() -> f64 { 1.0 }
fn material_shininess_default() -> f64 { 24.0 }

impl Default for Material {
    fn default() -> Self {
        Material {
            ambient: material_ambient_default(),
            diffuse: material_diffuse_default(),
            specular: 0.0,
            shininess: material_shininess_default(),
            casts_shadow: false,
            receives_shadow: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: Id,
    pub name: String,
    pub kind: LayerKind,
    pub visible: bool,
    pub locked: bool,
    pub is_3d: bool,
    pub parent: Option<Id>,
    /// In/out points in comp frames (out exclusive).
    pub in_frame: f64,
    pub out_frame: f64,
    /// Source start offset in frames (for video/audio).
    pub start_offset: f64,
    pub blend: BlendMode,
    pub transform: Transform,
    pub camera: Option<CameraData>,
    pub masks: Vec<Mask>,
    pub effects: Vec<Effect>,
    /// Audio volume percent (audio + video layers).
    pub volume: Property,
    pub repeater: Repeater,
    pub echo: Echo,
    /// Time remap: when enabled, the property value is the source
    /// frame to show at the current comp frame (video/audio/comp).
    pub time_remap_enabled: bool,
    pub time_remap: Property,
    #[serde(default)]
    pub solo: bool,
    #[serde(default = "default_true")]
    pub motion_blur: bool,
    #[serde(default)]
    pub track_matte: Option<TrackMatte>,
    /// Freeze frame: always show this source frame.
    #[serde(default)]
    pub freeze_enabled: bool,
    #[serde(default)]
    pub freeze_frame: f64,
    /// Guide layer: never rendered (not even as solo / track-matte
    /// source), but still works as a parent. Timeline-only aid.
    #[serde(default)]
    pub guide: bool,
    /// Shy layer: hidden in the timeline UI only; renders normally.
    #[serde(default)]
    pub shy: bool,
    /// Layer markers (comp-frame positions with labels).
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// 3D material / shadow options.
    #[serde(default)]
    pub material: Material,
    /// Plane back-face behaviour (camera orbiting behind).
    #[serde(default)]
    pub backface: BackfaceMode,
    /// Back-face colour for BackfaceMode::Color (RGBA 0..1).
    #[serde(default = "backface_color_default")]
    pub backface_color: [f64; 4],
    /// Back-face asset for BackfaceMode::Asset.
    #[serde(default)]
    pub backface_asset: Option<Id>,
    /// True 3D extrusion (logo) settings; disabled by default.
    #[serde(default)]
    pub extrusion: ExtrusionData,
    /// Rotobrush matte strokes; disabled by default.
    #[serde(default)]
    pub roto: RotoData,
    /// Slow-motion frame interpolation mode (video layers).
    #[serde(default)]
    pub slowmo: SlowMoMode,
}

fn backface_color_default() -> [f64; 4] { [0.92, 0.90, 0.84, 1.0] }
fn default_true() -> bool { true }

impl Layer {
    pub fn new(id: Id, name: String, kind: LayerKind, comp: &Composition) -> Layer {
        let mut transform = Transform::new(comp.width as f64 / 2.0, comp.height as f64 / 2.0);
        let is_camera = matches!(kind, LayerKind::Camera);
        let is_model = matches!(kind, LayerKind::Model { .. });
        let camera = if is_camera {
            let zoom = zoom_for_focal(50.0, comp.width as f64);
            transform.position = [
                Property::new(comp.width as f64 / 2.0),
                Property::new(comp.height as f64 / 2.0),
                Property::new(-zoom),
            ];
            let mut cam = CameraData::default();
            cam.target = [
                Property::new(comp.width as f64 / 2.0),
                Property::new(comp.height as f64 / 2.0),
                Property::new(0.0),
            ];
            cam.focus_distance = Property::new(zoom);
            Some(cam)
        } else {
            None
        };
        Layer {
            id,
            name,
            kind,
            visible: true,
            locked: false,
            is_3d: is_camera || is_model,
            parent: None,
            in_frame: 0.0,
            out_frame: comp.duration_frames as f64,
            start_offset: 0.0,
            blend: BlendMode::Normal,
            transform,
            camera,
            masks: Vec::new(),
            effects: Vec::new(),
            volume: Property::new(100.0),
            repeater: Repeater::default(),
            echo: Echo::default(),
            time_remap_enabled: false,
            time_remap: Property::new(0.0),
            solo: false,
            motion_blur: true,
            track_matte: None,
            freeze_enabled: false,
            freeze_frame: 0.0,
            guide: false,
            shy: false,
            markers: Vec::new(),
            material: Material::default(),
            backface: BackfaceMode::Mirror,
            backface_color: backface_color_default(),
            backface_asset: None,
            extrusion: ExtrusionData::default(),
            roto: RotoData::default(),
            slowmo: SlowMoMode::Off,
        }
    }

    /// Source frame for video/audio/comp layers at comp frame `t`.
    pub fn source_frame_at(&self, t: f64) -> f64 {
        if self.freeze_enabled {
            self.freeze_frame
        } else if self.time_remap_enabled {
            self.time_remap.eval(t)
        } else {
            (t - self.in_frame) + self.start_offset
        }
    }

    pub fn active_at(&self, t: f64) -> bool {
        self.visible && t >= self.in_frame && t < self.out_frame
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub frame: f64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Composition {
    pub id: Id,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_frames: i64,
    pub background: [f64; 4],
    /// Top-first (index 0 = front).
    pub layers: Vec<Layer>,
    pub markers: Vec<Marker>,
    pub motion_blur_enabled: bool,
    /// Shutter angle in degrees (180 = half the frame interval).
    pub shutter_angle: f64,
    pub motion_blur_samples: u32,
}

impl Composition {
    pub fn new(id: Id, name: String) -> Composition {
        Composition {
            id,
            name,
            width: 1920,
            height: 1080,
            fps: 30.0,
            duration_frames: 300,
            background: [0.0, 0.0, 0.0, 1.0],
            layers: Vec::new(),
            markers: Vec::new(),
            motion_blur_enabled: false,
            shutter_angle: 180.0,
            motion_blur_samples: 8,
        }
    }

    pub fn layer(&self, id: Id) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }
    pub fn layer_mut(&mut self, id: Id) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }
    pub fn layer_index(&self, id: Id) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }

    /// First visible camera layer (top-most wins, AE-style).
    pub fn active_camera(&self) -> Option<&Layer> {
        self.layers
            .iter()
            .find(|l| matches!(l.kind, LayerKind::Camera) && l.visible)
    }

    pub fn active_camera_at(&self, t: f64) -> Option<&Layer> {
        self.layers
            .iter()
            .find(|l| matches!(l.kind, LayerKind::Camera) && l.active_at(t))
    }

    /// World matrix of a layer including the parent chain. Cycles in
    /// stored data are cut off instead of recursing forever.
    pub fn world_matrix(&self, layer_id: Id, t: f64) -> Mat4 {
        let mut chain: Vec<&Layer> = Vec::new();
        let mut seen: HashSet<Id> = HashSet::new();
        let mut cur = self.layer(layer_id);
        while let Some(l) = cur {
            if !seen.insert(l.id) {
                break;
            }
            chain.push(l);
            cur = l.parent.and_then(|p| self.layer(p));
        }
        let mut m = Mat4::identity();
        for l in chain.iter().rev() {
            m = m.mul(l.transform.matrix_at(t));
        }
        m
    }

    /// Effective opacity including parents.
    pub fn world_opacity(&self, layer_id: Id, t: f64) -> f64 {
        let mut opacity = 1.0;
        let mut seen: HashSet<Id> = HashSet::new();
        let mut cur = self.layer(layer_id);
        while let Some(l) = cur {
            if !seen.insert(l.id) {
                break;
            }
            opacity *= l.transform.opacity_at(t);
            cur = l.parent.and_then(|p| self.layer(p));
        }
        opacity
    }

    /// Camera basis for rendering at time `t`. Without a camera
    /// layer, the default AE camera (50mm at z=-zoom) is used, which
    /// makes 2D layers render at authored size.
    pub fn camera_basis(&self, t: f64) -> CameraBasis {
        let w = self.width as f64;
        let h = self.height as f64;
        match self.active_camera_at(t) {
            Some(cam_layer) => {
                let cam = cam_layer.camera.clone().unwrap_or_default();
                let zoom = zoom_for_focal(cam.focal_mm.eval(t).max(1.0), w);
                let world = self.world_matrix(cam_layer.id, t);
                let position = world.origin();
                if cam.use_target {
                    // Target is in comp space; when the camera is
                    // parented, the parent transform moves both the
                    // camera and (for a rig) should move the target
                    // too — AE keeps the target in comp space, so a
                    // parented camera orbits its target. We follow
                    // AE: target stays where authored.
                    let target = eval3(&cam.target, t);
                    let roll = cam_layer.transform.rotation[2].eval(t);
                    CameraBasis::look_at(position, target, roll, zoom)
                } else {
                    // Orientation from the world matrix basis.
                    let right = world.basis_x().normalize();
                    let down = world.basis_y().normalize();
                    let forward = world.basis_z().normalize();
                    if right.length() < 0.5 || forward.length() < 0.5 {
                        CameraBasis::from_rotation(
                            position,
                            cam_layer.transform.rotation_at(t),
                            zoom,
                        )
                    } else {
                        CameraBasis {
                            position,
                            right,
                            up: down.scale(-1.0),
                            forward,
                            zoom,
                        }
                    }
                }
            }
            None => {
                let zoom = zoom_for_focal(50.0, w);
                CameraBasis::look_at(
                    Vec3::new(w / 2.0, h / 2.0, -zoom),
                    Vec3::new(w / 2.0, h / 2.0, 0.0),
                    0.0,
                    zoom,
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub assets: Vec<Asset>,
    pub compositions: Vec<Composition>,
    pub active_comp: Option<Id>,
    pub next_id: Id,
}

impl Project {
    pub const CURRENT_VERSION: u32 = 1;

    pub fn new(name: String) -> Project {
        let mut p = Project {
            version: Self::CURRENT_VERSION,
            name,
            assets: Vec::new(),
            compositions: Vec::new(),
            active_comp: None,
            next_id: 1,
        };
        let comp_id = p.alloc_id();
        p.compositions
            .push(Composition::new(comp_id, "コンポジション 1".into()));
        p.active_comp = Some(comp_id);
        p
    }

    pub fn alloc_id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn asset(&self, id: Id) -> Option<&Asset> {
        self.assets.iter().find(|a| a.id == id)
    }
    pub fn comp(&self, id: Id) -> Option<&Composition> {
        self.compositions.iter().find(|c| c.id == id)
    }
    pub fn comp_mut(&mut self, id: Id) -> Option<&mut Composition> {
        self.compositions.iter_mut().find(|c| c.id == id)
    }
    pub fn active_comp(&self) -> Option<&Composition> {
        self.active_comp.and_then(|id| self.comp(id))
    }

    /// Structural problems (dangling references, parent cycles,
    /// precomp cycles). Empty = healthy.
    pub fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for comp in &self.compositions {
            for layer in &comp.layers {
                match &layer.kind {
                    LayerKind::Image { asset }
                    | LayerKind::Video { asset, .. }
                    | LayerKind::Audio { asset }
                    | LayerKind::Model { asset, .. } => {
                        if self.asset(*asset).is_none() {
                            problems
                                .push(format!("レイヤー「{}」の素材が見つかりません", layer.name));
                        }
                    }
                    LayerKind::Comp { comp: inner } => {
                        if self.comp(*inner).is_none() {
                            problems.push(format!(
                                "レイヤー「{}」のプリコンポーズ先が見つかりません",
                                layer.name
                            ));
                        }
                    }
                    _ => {}
                }
                if let LayerKind::Model { data, .. } = &layer.kind {
                    match data.env_source {
                        EnvSource::Layer(id) if comp.layer(id).is_none() => problems
                            .push(format!("レイヤー「{}」の環境ソースが見つかりません", layer.name)),
                        EnvSource::Asset(id) if self.asset(id).is_none() => problems
                            .push(format!("レイヤー「{}」の環境素材が見つかりません", layer.name)),
                        EnvSource::Comp(id) if self.comp(id).is_none() => problems
                            .push(format!("レイヤー「{}」の環境コンポが見つかりません", layer.name)),
                        _ => {}
                    }
                }
                if let Some(parent) = layer.parent {
                    if comp.layer(parent).is_none() {
                        problems.push(format!("レイヤー「{}」の親が見つかりません", layer.name));
                    }
                }
                if let Some(m) = layer.track_matte {
                    if comp.layer(m.layer).is_none() {
                        problems.push(format!("レイヤー「{}」のトラックマット元が見つかりません", layer.name));
                    }
                }
            }
        }
        // Precomp cycle check via DFS.
        fn visit(
            project: &Project,
            comp_id: Id,
            stack: &mut Vec<Id>,
            done: &mut std::collections::HashSet<Id>,
            problems: &mut Vec<String>,
        ) {
            if stack.contains(&comp_id) {
                problems.push("プリコンポーズが循環しています".into());
                return;
            }
            if done.contains(&comp_id) {
                return; // shared subtrees are checked once (linear)
            }
            if let Some(comp) = project.comp(comp_id) {
                stack.push(comp_id);
                for layer in &comp.layers {
                    if let LayerKind::Comp { comp: inner } = layer.kind {
                        visit(project, inner, stack, done, problems);
                    }
                }
                stack.pop();
                done.insert(comp_id);
            }
        }
        let mut done = std::collections::HashSet::new();
        for comp in &self.compositions {
            visit(self, comp.id, &mut Vec::new(), &mut done, &mut problems);
        }
        problems.sort();
        problems.dedup();
        problems
    }
}

/// Address of one animatable channel inside a layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PropPath {
    Anchor(usize),
    Position(usize),
    Scale(usize),
    Rotation(usize),
    Opacity,
    Volume,
    TimeRemap,
    CameraFocal,
    CameraTarget(usize),
    CameraFocus,
    CameraDofStrength,
    EffectParam { effect: Id, index: usize },
    TextAnimatorProgress,
    TrimStart,
    TrimEnd,
    TrimOffset,
    ModelMetallic,
    ModelRoughness,
    ModelReflection,
    ModelEnvIntensity,
    ModelEnvRotation,
    ArrayCount,
    ArrayOffset(usize),
    ArrayRotation(usize),
    ArrayScale,
    ArrayPhase,
    ExtrudeDepth,
    ExtrudeBevel,
}

impl PropPath {
    pub fn label(&self) -> String {
        const AXIS: [&str; 3] = ["X", "Y", "Z"];
        match self {
            PropPath::Anchor(i) => format!("アンカーポイント {}", AXIS.get(*i).copied().unwrap_or("?")),
            PropPath::Position(i) => format!("位置 {}", AXIS.get(*i).copied().unwrap_or("?")),
            PropPath::Scale(i) => format!("スケール {}", AXIS.get(*i).copied().unwrap_or("?")),
            PropPath::Rotation(i) => format!("回転 {}", AXIS.get(*i).copied().unwrap_or("?")),
            PropPath::Opacity => "不透明度".into(),
            PropPath::Volume => "音量".into(),
            PropPath::TimeRemap => "タイムリマップ".into(),
            PropPath::CameraFocal => "焦点距離".into(),
            PropPath::CameraTarget(i) => format!("目標点 {}", AXIS.get(*i).copied().unwrap_or("?")),
            PropPath::CameraFocus => "フォーカス距離".into(),
            PropPath::CameraDofStrength => "被写界深度の強さ".into(),
            PropPath::EffectParam { .. } => "エフェクト".into(),
            PropPath::TextAnimatorProgress => "テキストアニメーター進行".into(),
            PropPath::TrimStart => "トリムパス開始".into(),
            PropPath::TrimEnd => "トリムパス終了".into(),
            PropPath::TrimOffset => "トリムパスオフセット".into(),
            PropPath::ModelMetallic => "金属度".into(),
            PropPath::ModelRoughness => "粗さ".into(),
            PropPath::ModelReflection => "反射の強さ".into(),
            PropPath::ModelEnvIntensity => "環境ライト".into(),
            PropPath::ModelEnvRotation => "環境の回転".into(),
            PropPath::ArrayCount => "配列 個数".into(),
            PropPath::ArrayOffset(i) => format!("配列 オフセット {}", AXIS.get(*i).copied().unwrap_or("?")),
            PropPath::ArrayRotation(i) => format!("配列 回転増分 {}", AXIS.get(*i).copied().unwrap_or("?")),
            PropPath::ArrayScale => "配列 スケール増分".into(),
            PropPath::ArrayPhase => "配列 布の位相ずれ".into(),
            PropPath::ExtrudeDepth => "押し出し 深度".into(),
            PropPath::ExtrudeBevel => "押し出し ベベル".into(),
        }
    }
}

impl Layer {
    pub fn prop(&self, path: PropPath) -> Option<&Property> {
        match path {
            PropPath::Anchor(i) => self.transform.anchor.get(i),
            PropPath::Position(i) => self.transform.position.get(i),
            PropPath::Scale(i) => self.transform.scale.get(i),
            PropPath::Rotation(i) => self.transform.rotation.get(i),
            PropPath::Opacity => Some(&self.transform.opacity),
            PropPath::Volume => Some(&self.volume),
            PropPath::TimeRemap => Some(&self.time_remap),
            PropPath::CameraFocal => self.camera.as_ref().map(|c| &c.focal_mm),
            PropPath::CameraTarget(i) => self.camera.as_ref().and_then(|c| c.target.get(i)),
            PropPath::CameraFocus => self.camera.as_ref().map(|c| &c.focus_distance),
            PropPath::CameraDofStrength => self.camera.as_ref().map(|c| &c.dof_strength),
            PropPath::EffectParam { effect, index } => self
                .effects
                .iter()
                .find(|e| e.id == effect)
                .and_then(|e| e.params.get(index))
                .map(|p| &p.prop),
            PropPath::TextAnimatorProgress => match &self.kind {
                LayerKind::Text(d) => Some(&d.animator.progress),
                _ => None,
            },
            PropPath::TrimStart => match &self.kind {
                LayerKind::Shape(d) => Some(&d.trim_start),
                _ => None,
            },
            PropPath::TrimEnd => match &self.kind {
                LayerKind::Shape(d) => Some(&d.trim_end),
                _ => None,
            },
            PropPath::TrimOffset => match &self.kind {
                LayerKind::Shape(d) => Some(&d.trim_offset),
                _ => None,
            },
            PropPath::ModelMetallic => match &self.kind {
                LayerKind::Model { data, .. } => Some(&data.metallic),
                _ => None,
            },
            PropPath::ModelRoughness => match &self.kind {
                LayerKind::Model { data, .. } => Some(&data.roughness),
                _ => None,
            },
            PropPath::ModelReflection => match &self.kind {
                LayerKind::Model { data, .. } => Some(&data.reflection),
                _ => None,
            },
            PropPath::ModelEnvIntensity => match &self.kind {
                LayerKind::Model { data, .. } => Some(&data.env_intensity),
                _ => None,
            },
            PropPath::ModelEnvRotation => match &self.kind {
                LayerKind::Model { data, .. } => Some(&data.env_rotation),
                _ => None,
            },
            PropPath::ArrayCount => Some(&self.repeater.array_count),
            PropPath::ArrayOffset(i) => self.repeater.array_offset.get(i),
            PropPath::ArrayRotation(i) => self.repeater.array_rotation.get(i),
            PropPath::ArrayScale => Some(&self.repeater.array_scale),
            PropPath::ArrayPhase => Some(&self.repeater.array_phase),
            PropPath::ExtrudeDepth => Some(&self.extrusion.depth),
            PropPath::ExtrudeBevel => Some(&self.extrusion.bevel),
        }
    }

    pub fn prop_mut(&mut self, path: PropPath) -> Option<&mut Property> {
        match path {
            PropPath::Anchor(i) => self.transform.anchor.get_mut(i),
            PropPath::Position(i) => self.transform.position.get_mut(i),
            PropPath::Scale(i) => self.transform.scale.get_mut(i),
            PropPath::Rotation(i) => self.transform.rotation.get_mut(i),
            PropPath::Opacity => Some(&mut self.transform.opacity),
            PropPath::Volume => Some(&mut self.volume),
            PropPath::TimeRemap => Some(&mut self.time_remap),
            PropPath::CameraFocal => self.camera.as_mut().map(|c| &mut c.focal_mm),
            PropPath::CameraTarget(i) => self.camera.as_mut().and_then(|c| c.target.get_mut(i)),
            PropPath::CameraFocus => self.camera.as_mut().map(|c| &mut c.focus_distance),
            PropPath::CameraDofStrength => self.camera.as_mut().map(|c| &mut c.dof_strength),
            PropPath::EffectParam { effect, index } => self
                .effects
                .iter_mut()
                .find(|e| e.id == effect)
                .and_then(|e| e.params.get_mut(index))
                .map(|p| &mut p.prop),
            PropPath::TextAnimatorProgress => match &mut self.kind {
                LayerKind::Text(d) => Some(&mut d.animator.progress),
                _ => None,
            },
            PropPath::TrimStart => match &mut self.kind {
                LayerKind::Shape(d) => Some(&mut d.trim_start),
                _ => None,
            },
            PropPath::TrimEnd => match &mut self.kind {
                LayerKind::Shape(d) => Some(&mut d.trim_end),
                _ => None,
            },
            PropPath::TrimOffset => match &mut self.kind {
                LayerKind::Shape(d) => Some(&mut d.trim_offset),
                _ => None,
            },
            PropPath::ModelMetallic => match &mut self.kind {
                LayerKind::Model { data, .. } => Some(&mut data.metallic),
                _ => None,
            },
            PropPath::ModelRoughness => match &mut self.kind {
                LayerKind::Model { data, .. } => Some(&mut data.roughness),
                _ => None,
            },
            PropPath::ModelReflection => match &mut self.kind {
                LayerKind::Model { data, .. } => Some(&mut data.reflection),
                _ => None,
            },
            PropPath::ModelEnvIntensity => match &mut self.kind {
                LayerKind::Model { data, .. } => Some(&mut data.env_intensity),
                _ => None,
            },
            PropPath::ModelEnvRotation => match &mut self.kind {
                LayerKind::Model { data, .. } => Some(&mut data.env_rotation),
                _ => None,
            },
            PropPath::ArrayCount => Some(&mut self.repeater.array_count),
            PropPath::ArrayOffset(i) => self.repeater.array_offset.get_mut(i),
            PropPath::ArrayRotation(i) => self.repeater.array_rotation.get_mut(i),
            PropPath::ArrayScale => Some(&mut self.repeater.array_scale),
            PropPath::ArrayPhase => Some(&mut self.repeater.array_phase),
            PropPath::ExtrudeDepth => Some(&mut self.extrusion.depth),
            PropPath::ExtrudeBevel => Some(&mut self.extrusion.bevel),
        }
    }

    /// Every animatable channel of this layer (expressions,
    /// validation, baking).
    pub fn all_prop_paths(&self) -> Vec<PropPath> {
        let mut paths: Vec<PropPath> = self
            .channel_groups()
            .into_iter()
            .flat_map(|(_, ps)| ps)
            .collect();
        for effect in &self.effects {
            for index in 0..effect.params.len() {
                paths.push(PropPath::EffectParam { effect: effect.id, index });
            }
        }
        paths
    }

    /// All channels shown in the timeline property tree, grouped.
    pub fn channel_groups(&self) -> Vec<(&'static str, Vec<PropPath>)> {
        let mut groups: Vec<(&'static str, Vec<PropPath>)> = Vec::new();
        if matches!(self.kind, LayerKind::Audio { .. }) {
            groups.push(("オーディオ", vec![PropPath::Volume]));
            return groups;
        }
        groups.push((
            "トランスフォーム",
            vec![
                PropPath::Anchor(0),
                PropPath::Anchor(1),
                PropPath::Anchor(2),
                PropPath::Position(0),
                PropPath::Position(1),
                PropPath::Position(2),
                PropPath::Scale(0),
                PropPath::Scale(1),
                PropPath::Scale(2),
                PropPath::Rotation(0),
                PropPath::Rotation(1),
                PropPath::Rotation(2),
                PropPath::Opacity,
            ],
        ));
        if matches!(self.kind, LayerKind::Text(_)) {
            groups.push(("テキスト", vec![PropPath::TextAnimatorProgress]));
        }
        if matches!(self.kind, LayerKind::Shape(_)) {
            groups.push(("トリムパス", vec![PropPath::TrimStart, PropPath::TrimEnd, PropPath::TrimOffset]));
        }
        if matches!(self.kind, LayerKind::Model { .. }) {
            groups.push((
                "3Dモデル",
                vec![
                    PropPath::ModelMetallic,
                    PropPath::ModelRoughness,
                    PropPath::ModelReflection,
                    PropPath::ModelEnvIntensity,
                    PropPath::ModelEnvRotation,
                ],
            ));
        }
        if self.repeater.enabled && self.repeater.mode == RepeaterMode::Array3d {
            groups.push((
                "3D配列",
                vec![
                    PropPath::ArrayCount,
                    PropPath::ArrayOffset(0),
                    PropPath::ArrayOffset(1),
                    PropPath::ArrayOffset(2),
                    PropPath::ArrayRotation(0),
                    PropPath::ArrayRotation(1),
                    PropPath::ArrayRotation(2),
                    PropPath::ArrayScale,
                    PropPath::ArrayPhase,
                ],
            ));
        }
        if self.extrusion.enabled {
            groups.push((
                "押し出し（厚み）",
                vec![PropPath::ExtrudeDepth, PropPath::ExtrudeBevel],
            ));
        }
        if self.camera.is_some() {
            groups.push((
                "カメラオプション",
                vec![
                    PropPath::CameraFocal,
                    PropPath::CameraTarget(0),
                    PropPath::CameraTarget(1),
                    PropPath::CameraTarget(2),
                    PropPath::CameraFocus,
                    PropPath::CameraDofStrength,
                ],
            ));
        }
        if matches!(self.kind, LayerKind::Video { .. }) {
            groups.push(("オーディオ", vec![PropPath::Volume]));
        }
        if matches!(
            self.kind,
            LayerKind::Video { .. } | LayerKind::Audio { .. } | LayerKind::Comp { .. }
        ) {
            groups.push(("時間", vec![PropPath::TimeRemap]));
        }
        groups
    }
}
