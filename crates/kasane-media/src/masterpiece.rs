//! 『かさねの街』— original 75-second showcase piece built entirely
//! with Kasane features. Assets are procedurally generated PNGs in
//! `<dir>/assets/` and the music is a synthesized WAV at
//! `<dir>/music.wav` (120 BPM, cuts on the 2-second bar grid).
//! No copyrighted material.

use crate::MediaError;
use kasane_core::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const FPS: f64 = 30.0;
pub const W: f64 = 1280.0;
pub const H: f64 = 720.0;
pub const DURATION_SEC: f64 = 75.0;
pub const DURATION_FRAMES: i64 = 2250;

fn f(sec: f64) -> f64 {
    (sec * FPS).round()
}
fn keys(pairs: &[(f64, f64)]) -> Property {
    Property::animated(&pairs.iter().map(|(s, v)| (f(*s), *v)).collect::<Vec<_>>())
}
fn ease_all(p: &mut Property) {
    for i in 0..p.keyframes.len() {
        p.easy_ease(i);
    }
}

// Palette (paper-cutout: indigo night, peach dawn, gold light).
const INK: [f64; 4] = [0.07, 0.07, 0.16, 1.0];
const PAPER: [f64; 4] = [0.98, 0.94, 0.85, 1.0];
const GOLD: [f64; 4] = [1.0, 0.76, 0.25, 1.0];
const PEACH: [f64; 4] = [1.0, 0.55, 0.42, 1.0];
const PINK: [f64; 4] = [0.94, 0.35, 0.55, 1.0];
const SKY: [f64; 4] = [0.35, 0.75, 0.92, 1.0];
const TEAL: [f64; 4] = [0.1, 0.65, 0.62, 1.0];
const VIOLET: [f64; 4] = [0.45, 0.3, 0.85, 1.0];
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];

fn td(text: &str, size: f64, color: [f64; 4]) -> TextData {
    TextData {
        text: text.into(),
        size,
        color,
        stroke_color: INK,
        stroke_width: (size * 0.05).max(1.5),
        shadow_color: [0.0, 0.0, 0.0, 0.45],
        shadow_offset: [size * 0.04, size * 0.04],
        shadow_blur: 2.0,
        align: 1,
        ..Default::default()
    }
}
fn shape(kind: ShapeKind, w: f64, h: f64, fill: [f64; 4]) -> ShapeData {
    ShapeData { shape: kind, width: w, height: h, fill, ..Default::default() }
}

struct Assets {
    map: HashMap<&'static str, (Id, f64, f64)>,
    audio: Id,
}
impl Assets {
    fn get(&self, name: &str) -> (Id, f64, f64) {
        *self.map.get(name).unwrap_or_else(|| panic!("asset {name} missing"))
    }
}

const ASSET_FILES: &[(&str, &str, u32, u32)] = &[
    ("sky_dawn", "sky-dawn.png", 1600, 900),
    ("sky_night", "sky-night.png", 1600, 900),
    ("mountains_far", "mountains-far.png", 1600, 500),
    ("mountains_near", "mountains-near.png", 1600, 500),
    ("building_a", "building-a.png", 400, 700),
    ("building_b", "building-b.png", 400, 700),
    ("building_c", "building-c.png", 400, 700),
    ("tower", "building-tower.png", 360, 900),
    ("tree", "tree.png", 300, 420),
    ("cloud", "cloud.png", 600, 260),
    ("sun", "sun.png", 500, 500),
    ("moon", "moon.png", 400, 400),
    ("lantern", "lantern.png", 220, 300),
    ("tram", "tram.png", 900, 360),
    ("bird_green", "bird-green.png", 700, 500),
    ("girl", "girl.png", 360, 560),
    ("river", "river.png", 1600, 420),
    ("signboard", "signboard.png", 640, 420),
    ("poster", "poster.png", 500, 700),
    ("stars", "stars.png", 1280, 720),
    ("paper", "paper-texture.png", 1280, 720),
    ("bridge", "bridge.png", 1200, 360),
];

fn register_assets(project: &mut Project, dir: &Path) -> Result<Assets, MediaError> {
    let mut map = HashMap::new();
    for (key, file, w, h) in ASSET_FILES {
        let path = dir.join("assets").join(file);
        if !path.is_file() {
            return Err(MediaError::Io(format!("素材がありません: {}", path.display())));
        }
        let id = project.alloc_id();
        project.assets.push(Asset {
            id,
            name: file.to_string(),
            path: path.to_string_lossy().to_string(),
            kind: AssetKind::Image,
            width: *w,
            height: *h,
            duration_sec: 0.0,
            fps: 0.0,
            has_audio: false,
        });
        map.insert(*key, (id, *w as f64, *h as f64));
    }
    let music = dir.join("music.wav");
    if !music.is_file() {
        return Err(MediaError::Io(format!("楽曲がありません: {}", music.display())));
    }
    let audio = project.alloc_id();
    project.assets.push(Asset {
        id: audio,
        name: "music.wav".into(),
        path: music.to_string_lossy().to_string(),
        kind: AssetKind::Audio,
        width: 0,
        height: 0,
        duration_sec: DURATION_SEC,
        fps: 0.0,
        has_audio: true,
    });
    Ok(Assets { map, audio })
}

// ---------- builder (bottom-first, reversed at the end) ----------

struct B {
    project: Project,
    comp: Composition,
    layers: Vec<Layer>,
    assets: Assets,
    mask_seq: Id,
}

impl B {
    fn add(&mut self, mut layer: Layer, start: f64, end: f64) -> Id {
        layer.in_frame = f(start);
        layer.out_frame = f(end);
        let id = layer.id;
        self.layers.push(layer);
        id
    }
    fn layer_mut(&mut self, id: Id) -> &mut Layer {
        self.layers.iter_mut().find(|l| l.id == id).unwrap()
    }
    fn base(&mut self, name: &str, kind: LayerKind, anchor: (f64, f64), pos: (f64, f64, f64)) -> Layer {
        let mut l = Layer::new(self.project.alloc_id(), name.into(), kind, &self.comp);
        l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
        l.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(pos.2)];
        l
    }
    fn solid(&mut self, name: &str, color: [f64; 4], w: u32, h: u32, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let l = self.base(name, LayerKind::Solid { color, width: w, height: h }, (w as f64 / 2.0, h as f64 / 2.0), pos);
        self.add(l, start, end)
    }
    fn bg(&mut self, name: &str, color: [f64; 4], start: f64, end: f64) -> Id {
        self.solid(name, color, 1280, 720, (W / 2.0, H / 2.0, 0.0), start, end)
    }
    fn image(&mut self, name: &str, asset_key: &str, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let (asset, w, h) = self.assets.get(asset_key);
        let l = self.base(name, LayerKind::Image { asset }, (w / 2.0, h / 2.0), pos);
        self.add(l, start, end)
    }
    fn text(&mut self, name: &str, data: TextData, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let (tw, th) = crate::text::measure_text(&data);
        let (pad_x, pad_y) = if data.animator.enabled {
            (data.animator.offset_x.abs() + 24.0, data.animator.offset_y.abs() + 24.0)
        } else {
            (0.0, 0.0)
        };
        let l = self.base(name, LayerKind::Text(data), (tw / 2.0 + pad_x, th / 2.0 + pad_y), pos);
        self.add(l, start, end)
    }
    fn shape(&mut self, name: &str, data: ShapeData, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let pad = data.stroke_width + 2.0;
        let anchor = (data.width / 2.0 + pad, data.height / 2.0 + pad);
        let l = self.base(name, LayerKind::Shape(data), anchor, pos);
        self.add(l, start, end)
    }
    fn null(&mut self, name: &str, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let l = self.base(name, LayerKind::Null, (0.0, 0.0), pos);
        self.add(l, start, end)
    }
    fn particles(&mut self, name: &str, data: ParticleData, pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let l = self.base(name, LayerKind::Particles(data), (0.0, 0.0), pos);
        self.add(l, start, end)
    }
    fn comp_layer(&mut self, name: &str, comp_id: Id, size: (f64, f64), pos: (f64, f64, f64), start: f64, end: f64) -> Id {
        let l = self.base(name, LayerKind::Comp { comp: comp_id }, (size.0 / 2.0, size.1 / 2.0), pos);
        self.add(l, start, end)
    }
    /// Camera + null rig. Camera local (0,0,-zoom), null at comp
    /// centre; animate the null (dolly/orbit) and camera target.
    fn camera_rig(&mut self, name: &str, focal: f64, dof: bool, start: f64, end: f64) -> (Id, Id) {
        let rig = self.null(&format!("{name} カメラリグ"), (W / 2.0, H / 2.0, 0.0), start, end);
        self.layer_mut(rig).is_3d = true;
        let zoom = focal / 36.0 * W;
        let mut cam = Layer::new(self.project.alloc_id(), format!("{name} カメラ"), LayerKind::Camera, &self.comp);
        cam.transform.anchor = [Property::new(0.0), Property::new(0.0), Property::new(0.0)];
        cam.transform.position = [Property::new(0.0), Property::new(0.0), Property::new(-zoom)];
        cam.parent = Some(rig);
        if let Some(c) = &mut cam.camera {
            c.use_target = true;
            c.focal_mm = Property::new(focal);
            c.target = [Property::new(W / 2.0), Property::new(H / 2.0), Property::new(0.0)];
            c.dof_enabled = dof;
            c.focus_distance = Property::new(zoom);
            c.dof_strength = Property::new(0.28);
        }
        let cam_id = self.add(cam, start, end);
        (rig, cam_id)
    }
    fn fx(&mut self, id: Id, kind: EffectKind, params: &[f64]) -> Id {
        let mut e = Effect::new(self.project.alloc_id(), kind);
        for (i, v) in params.iter().enumerate() {
            if i < e.params.len() {
                e.params[i].prop.value = *v;
            }
        }
        let eid = e.id;
        self.layer_mut(id).effects.push(e);
        eid
    }
    /// Effect with some params keyframed (seconds) and rest static.
    fn fx_anim(&mut self, id: Id, kind: EffectKind, statics: &[f64], anims: &[(usize, &[(f64, f64)])]) {
        let mut e = Effect::new(self.project.alloc_id(), kind);
        for (i, v) in statics.iter().enumerate() {
            if i < e.params.len() {
                e.params[i].prop.value = *v;
            }
        }
        for (idx, pairs) in anims {
            if *idx < e.params.len() {
                e.params[*idx].prop = keys(pairs);
            }
        }
        self.layer_mut(id).effects.push(e);
    }
    fn add_mask(&mut self, id: Id, name: &str, mode: MaskMode, shape: MaskShape, feather: f64) {
        self.mask_seq += 1;
        let mid = self.mask_seq;
        self.layer_mut(id).masks.push(Mask {
            id: mid,
            name: name.into(),
            mode,
            shape,
            feather,
            expansion: 0.0,
            keyframes: Vec::new(),
            vertex_feathers: Vec::new(),
            enabled: true,
        });
    }
}

fn set_scale(l: &mut Layer, s: f64) {
    l.transform.scale[0] = Property::new(s);
    l.transform.scale[1] = Property::new(s);
}
fn scale_keys(l: &mut Layer, pairs: &[(f64, f64)], ease: bool) {
    l.transform.scale[0] = keys(pairs);
    l.transform.scale[1] = keys(pairs);
    if ease {
        ease_all(&mut l.transform.scale[0]);
        ease_all(&mut l.transform.scale[1]);
    }
}
/// Beat punch-in that settles.
fn punch(l: &mut Layer, start: f64, from: f64, to: f64) {
    scale_keys(l, &[(start, from), (start + 0.16, to * 1.05), (start + 0.34, to)], true);
}
fn pos_keys(l: &mut Layer, axis: usize, pairs: &[(f64, f64)], ease: bool) {
    l.transform.position[axis] = keys(pairs);
    if ease {
        ease_all(&mut l.transform.position[axis]);
    }
}
fn rot_keys(l: &mut Layer, axis: usize, pairs: &[(f64, f64)], ease: bool) {
    l.transform.rotation[axis] = keys(pairs);
    if ease {
        ease_all(&mut l.transform.rotation[axis]);
    }
}
fn opacity_keys(l: &mut Layer, pairs: &[(f64, f64)]) {
    l.transform.opacity = keys(pairs);
}
fn fade(l: &mut Layer, start: f64, end: f64, fade_in: f64, fade_out: f64) {
    opacity_keys(l, &[(start, 0.0), (start + fade_in, 100.0), (end - fade_out, 100.0), (end, 0.0)]);
}
fn expr(p: &mut Property, src: &str) {
    p.expression = Some(src.into());
}

// ---------- precompositions ----------

fn build_logo_comp(project: &mut Project, assets: &Assets) -> Id {
    let comp_id = project.alloc_id();
    let mut comp = Composition::new(comp_id, "ロゴ".into());
    comp.width = 960;
    comp.height = 640;
    comp.fps = FPS;
    comp.duration_frames = DURATION_FRAMES;
    comp.background = [0.0, 0.0, 0.0, 0.0];
    let mut layers: Vec<Layer> = Vec::new();
    let mut mk = |project: &mut Project, name: &str, kind: LayerKind, anchor: (f64, f64), pos: (f64, f64)| -> Layer {
        let mut l = Layer::new(project.alloc_id(), name.into(), kind, &comp);
        l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
        l.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(0.0)];
        l.out_frame = DURATION_FRAMES as f64;
        l
    };
    // Moon + star emblem.
    let (moon, mw, mh) = assets.get("moon");
    let mut l = mk(project, "ロゴ月", LayerKind::Image { asset: moon }, (mw / 2.0, mh / 2.0), (480.0, 150.0));
    set_scale(&mut l, 52.0);
    layers.push(l);
    let mut star = shape(ShapeKind::Star, 120.0, 120.0, GOLD);
    star.stroke = INK;
    star.stroke_width = 6.0;
    star.points = 5;
    layers.push(mk(project, "ロゴ星", LayerKind::Shape(star), (66.0, 66.0), (575.0, 105.0)));
    // Extruded title.
    let title = td("かさねの街", 168.0, PAPER);
    let (tw, th) = crate::text::measure_text(&title);
    let mut l = mk(project, "ロゴ題字", LayerKind::Text(title), (tw / 2.0, th / 2.0), (480.0, 360.0));
    let mut e = Effect::new(project.alloc_id(), EffectKind::Extrude);
    for (i, v) in [34.0, 135.0, 0.6, 0.55, 0.3, 0.12, 0.75, 0.7].iter().enumerate() {
        e.params[i].prop.value = *v;
    }
    l.effects.push(e);
    layers.push(l);
    let sub = td("LAYER CITY", 54.0, GOLD);
    let (tw, th) = crate::text::measure_text(&sub);
    let mut l = mk(project, "ロゴ英字", LayerKind::Text(sub), (tw / 2.0, th / 2.0), (480.0, 510.0));
    if let LayerKind::Text(d) = &mut l.kind {
        d.tracking = 18.0;
    }
    layers.push(l);
    layers.reverse();
    comp.layers = layers;
    project.compositions.push(comp);
    comp_id
}

/// Animated paper-city strip (transparent bg): building row + tram
/// crossing + lanterns. Reused at festival/climax with time remap.
fn build_city_comp(project: &mut Project, assets: &Assets) -> Id {
    let comp_id = project.alloc_id();
    let mut comp = Composition::new(comp_id, "紙の街並み".into());
    comp.width = 1280;
    comp.height = 720;
    comp.fps = FPS;
    comp.duration_frames = 360; // 12s loop material
    comp.background = [0.0, 0.0, 0.0, 0.0];
    comp.motion_blur_enabled = true;
    comp.shutter_angle = 180.0;
    comp.motion_blur_samples = 2;
    let mut layers: Vec<Layer> = Vec::new();
    let mut mk = |project: &mut Project, name: &str, kind: LayerKind, anchor: (f64, f64), pos: (f64, f64)| -> Layer {
        let mut l = Layer::new(project.alloc_id(), name.into(), kind, &comp);
        l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
        l.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(0.0)];
        l.out_frame = 360.0;
        l
    };
    // Ground strip.
    layers.push(mk(project, "街地面", LayerKind::Solid { color: [0.13, 0.12, 0.28, 1.0], width: 1280, height: 130 }, (640.0, 65.0), (640.0, 665.0)));
    // Building row (varied scale/height).
    let kinds = ["building_a", "building_b", "tower", "building_c", "building_b", "building_a", "building_c"];
    let xs = [80.0, 255.0, 445.0, 640.0, 825.0, 1010.0, 1195.0];
    let scales = [72.0, 88.0, 62.0, 95.0, 78.0, 90.0, 70.0];
    for (i, ((k, x), s)) in kinds.iter().zip(xs.iter()).zip(scales.iter()).enumerate() {
        let (asset, w, h) = assets.get(k);
        let y = 620.0 - h * s / 200.0;
        let mut l = mk(project, &format!("街ビル{}", i + 1), LayerKind::Image { asset }, (w / 2.0, h / 2.0), (*x, y));
        set_scale(&mut l, *s);
        // Gentle paper sway via expression.
        expr(&mut l.transform.rotation[2], &format!("wiggle(0.4, 0.5, {})", i + 1));
        layers.push(l);
    }
    // Trees between buildings.
    for (i, x) in [170.0, 545.0, 920.0, 1110.0].iter().enumerate() {
        let (asset, w, h) = assets.get("tree");
        let mut l = mk(project, &format!("街の木{}", i + 1), LayerKind::Image { asset }, (w / 2.0, h / 2.0), (*x, 560.0));
        set_scale(&mut l, 42.0);
        layers.push(l);
    }
    // Tram crossing left->right over 12s with echo trail.
    let (asset, w, h) = assets.get("tram");
    let mut l = mk(project, "街の電車", LayerKind::Image { asset }, (w / 2.0, h / 2.0), (-420.0, 585.0));
    set_scale(&mut l, 62.0);
    pos_keys(&mut l, 0, &[(0.0, -420.0), (12.0, 1700.0)], false);
    l.echo.enabled = true;
    l.echo.samples = 4;
    l.echo.delay_frames = 3.0;
    l.echo.decay = 0.55;
    layers.push(l);
    // Lantern string across the top.
    for i in 0..7 {
        let (asset, w, h) = assets.get("lantern");
        let x = 110.0 + i as f64 * 178.0;
        let mut l = mk(project, &format!("街提灯{}", i + 1), LayerKind::Image { asset }, (w / 2.0, 10.0), (x, 40.0));
        set_scale(&mut l, 34.0);
        expr(&mut l.transform.rotation[2], &format!("wiggle(0.8, 5, {})", i * 3 + 1));
        let mut e = Effect::new(project.alloc_id(), EffectKind::Glow);
        e.params[0].prop.value = 18.0;
        e.params[1].prop.value = 0.9;
        e.params[2].prop.value = 0.35;
        l.effects.push(e);
        layers.push(l);
    }
    layers.reverse();
    comp.layers = layers;
    project.compositions.push(comp);
    comp_id
}

// ---------- main build ----------

pub fn build_masterpiece(dir: &Path) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let mut project = Project::new("かさねの街".into());
    let comp_id = project.active_comp.unwrap();
    let assets = register_assets(&mut project, dir)?;
    let logo_comp = build_logo_comp(&mut project, &assets);
    let city_comp = build_city_comp(&mut project, &assets);

    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "かさねの街 本編".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = FPS;
        comp.duration_frames = DURATION_FRAMES;
        comp.background = INK;
        comp.motion_blur_enabled = true;
        comp.shutter_angle = 180.0;
        comp.motion_blur_samples = 2;
        // Beat markers: 120 BPM => beat every 0.5s, bar every 2s.
        comp.markers = (0..150)
            .map(|i| Marker {
                frame: f(i as f64 * 0.5),
                label: if i % 4 == 0 { format!("小節{}", i / 4 + 1) } else { format!("拍{}", i % 4 + 1) },
            })
            .collect();
    }
    let comp = project.comp(comp_id).unwrap().clone();
    let mut b = B { project, comp, layers: Vec::new(), assets, mask_seq: 900_000 };

    scene1_title(&mut b, logo_comp);
    scene2_dawn(&mut b);
    scene3_city_fly(&mut b);
    scene4_typography(&mut b);
    scene5_river(&mut b);
    scene6_bird(&mut b);
    scene7_festival(&mut b, city_comp);
    scene8_climax(&mut b, city_comp);
    scene9_finale(&mut b, logo_comp);

    // Global grade: grain + vignette.
    let adj = b.base("全体調整 グレイン/ビネット", LayerKind::Adjustment, (640.0, 360.0), (640.0, 360.0, 0.0));
    let adj = b.add(adj, 0.0, DURATION_SEC);
    b.fx(adj, EffectKind::FilmGrain, &[0.05, 7.0]);
    b.fx(adj, EffectKind::Vignette, &[0.32, 0.88]);

    // Music.
    let mut audio_layer = Layer::new(b.project.alloc_id(), "音楽 かさねの街".into(), LayerKind::Audio { asset: b.assets.audio }, &b.comp);
    audio_layer.in_frame = 0.0;
    audio_layer.out_frame = DURATION_FRAMES as f64;
    b.layers.push(audio_layer);

    b.layers.reverse();
    let layer_count = b.layers.len();
    b.project.comp_mut(comp_id).unwrap().layers = b.layers;
    let problems = b.project.validate();
    if !problems.is_empty() {
        return Err(MediaError::Io(format!("プロジェクト検証エラー: {}", problems.join(", "))));
    }
    let project_path = dir.join("kasane-no-machi.kasane");
    kasane_core::io::save_project(&b.project, &project_path).map_err(|e| MediaError::Io(e.to_string()))?;
    eprintln!("masterpiece: {layer_count} layers in main comp");
    Ok((b.project, project_path))
}

/// S1 0-6s: title. Trim-path ring, radial stars, particles, logo.
fn scene1_title(b: &mut B, logo_comp: Id) {
    let (s, e) = (0.0, 6.0);
    b.bg("S1 背景", [0.05, 0.05, 0.14, 1.0], s, e);
    let id = b.image("S1 星屑", "stars", (640.0, 360.0, 0.0), s, e);
    opacity_keys(b.layer_mut(id), &[(0.0, 0.0), (1.0, 85.0), (6.0, 85.0)]);
    b.layer_mut(id).blend = BlendMode::Screen;
    // Trim-path ring drawing itself.
    let mut ring = shape(ShapeKind::Ellipse, 560.0, 560.0, [0.0, 0.0, 0.0, 0.0]);
    ring.stroke = GOLD;
    ring.stroke_width = 5.0;
    ring.trim_start = Property::new(0.0);
    ring.trim_end = keys(&[(0.4, 0.0), (2.4, 100.0)]);
    ease_all(&mut ring.trim_end);
    ring.trim_offset = keys(&[(0.4, -90.0), (6.0, 60.0)]);
    let id = b.shape("S1 トリムリング", ring, (640.0, 340.0, 0.0), s, e);
    b.fx(id, EffectKind::Glow, &[16.0, 1.0, 0.3]);
    // Radial repeater stars orbiting the ring.
    let mut star = shape(ShapeKind::Star, 34.0, 34.0, GOLD);
    star.points = 5;
    let id = b.shape("S1 放射星", star, (640.0, 340.0, 0.0), s, e);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.mode = RepeaterMode::Radial;
        l.repeater.radial_count = 12;
        l.repeater.radial_radius = 330.0;
        rot_keys(l, 2, &[(0.0, 0.0), (6.0, 60.0)], false);
        opacity_keys(l, &[(0.0, 0.0), (1.2, 100.0), (5.4, 100.0), (6.0, 0.0)]);
    }
    // Rising gold dust.
    let id = b.particles("S1 金の塵", ParticleData {
        rate: 26.0, life_sec: 3.2, speed: 70.0, direction_deg: -90.0, spread_deg: 40.0,
        gravity: -18.0, size: 7.0, size_end: 1.5, color: [1.0, 0.8, 0.35, 0.9],
        shape: 0, seed: 11, emitter_w: 900.0, emitter_h: 40.0,
    }, (640.0, 700.0, 0.0), s, e);
    b.layer_mut(id).blend = BlendMode::Add;
    // Logo precomp punch-in on the bar at 2s.
    let id = b.comp_layer("S1 ロゴ", logo_comp, (960.0, 640.0), (640.0, 350.0, 0.0), 1.6, e);
    {
        let l = b.layer_mut(id);
        punch(l, 1.6, 40.0, 92.0);
        opacity_keys(l, &[(1.6, 0.0), (2.0, 100.0), (5.5, 100.0), (6.0, 0.0)]);
        expr(&mut l.transform.position[1], "wiggle(0.7, 7)");
    }
    // Subtitle with text animator.
    let mut data = td("紙と光のレイヤー都市", 44.0, PAPER);
    data.stroke_width = 0.0;
    data.animator.enabled = true;
    data.animator.progress = keys(&[(3.2, 0.0), (4.6, 100.0)]);
    data.animator.offset_y = 46.0;
    data.animator.scale_from = 40.0;
    let id = b.text("S1 サブタイトル", data, (640.0, 640.0, 0.0), 3.2, e);
    fade(b.layer_mut(id), 3.2, e, 0.2, 0.5);
    // Beat flashes at 2s / 4s.
    for (i, t) in [2.0, 4.0].iter().enumerate() {
        let id = b.bg(&format!("S1 フラッシュ{}", i + 1), [1.0, 0.95, 0.85, 1.0], *t, t + 0.22);
        opacity_keys(b.layer_mut(id), &[(*t, 55.0), (t + 0.22, 0.0)]);
        b.layer_mut(id).blend = BlendMode::Screen;
        b.layer_mut(id).motion_blur = false;
    }
}

/// S2 6-14s: dawn parallax, camera dolly, DoF.
fn scene2_dawn(b: &mut B) {
    let (s, e) = (6.0, 14.0);
    let (rig, _cam) = b.camera_rig("S2", 35.0, true, s, e);
    pos_keys(b.layer_mut(rig), 2, &[(s, 420.0), (e, -60.0)], true);
    pos_keys(b.layer_mut(rig), 0, &[(s, 560.0), (e, 700.0)], true);
    // Sky far back, scaled to cover.
    let id = b.image("S2 空", "sky_dawn", (640.0, 360.0, 850.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 142.0); }
    // Sun rising + rotating ray star behind it (loopOut expression).
    let mut rays = shape(ShapeKind::Star, 620.0, 620.0, [1.0, 0.8, 0.3, 0.35]);
    rays.points = 12;
    rays.inner_ratio = 0.72;
    let id = b.shape("S2 太陽光条", rays, (900.0, 470.0, 700.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.blend = BlendMode::Add;
        rot_keys(l, 2, &[(s, 0.0), (s + 2.0, 30.0)], false);
        expr(&mut l.transform.rotation[2], "loopOut(\"cycle\")");
        pos_keys(l, 1, &[(s, 470.0), (e, 265.0)], true);
    }
    let id = b.image("S2 太陽", "sun", (900.0, 470.0, 680.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 78.0);
        pos_keys(l, 1, &[(s, 470.0), (e, 265.0)], true);
    }
    b.fx(id, EffectKind::Glow, &[30.0, 1.1, 0.35]);
    // Mountains far / near.
    let id = b.image("S2 山遠景", "mountains_far", (640.0, 560.0, 520.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 118.0); }
    let id = b.image("S2 丘近景", "mountains_near", (640.0, 620.0, 180.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 104.0); }
    // Clouds at two depths drifting.
    for (i, (x, y, z, sc, drift)) in [(300.0, 150.0, 350.0, 70.0, 130.0), (980.0, 110.0, 60.0, 95.0, 220.0), (620.0, 190.0, -160.0, 92.0, 340.0)].iter().enumerate() {
        let id = b.image(&format!("S2 雲{}", i + 1), "cloud", (*x, *y, *z), s, e);
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, *sc);
        pos_keys(l, 0, &[(s, *x), (e, x + drift)], false);
        l.transform.opacity = Property::new(88.0);
    }
    // Girl with lantern in the foreground (DoF subject).
    let id = b.image("S2 少女", "girl", (330.0, 520.0, -220.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 52.0);
        expr(&mut l.transform.position[1], "wiggle(1.1, 4)");
    }
    b.fx(id, EffectKind::DropShadow, &[10.0, 14.0, 12.0, 0.5]);
    // Trees foreground silhouettes.
    for (i, x) in [90.0, 1180.0].iter().enumerate() {
        let id = b.image(&format!("S2 前景木{}", i + 1), "tree", (*x, 540.0, -320.0), s, e);
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 78.0);
    }
    // Caption.
    let mut data = td("夜が明ける", 72.0, PAPER);
    data.animator.enabled = true;
    data.animator.progress = keys(&[(10.0, 0.0), (11.2, 100.0)]);
    data.animator.offset_y = 60.0;
    let id = b.text("S2 字幕", data, (880.0, 600.0, -80.0), 10.0, e);
    b.layer_mut(id).is_3d = true;
    fade(b.layer_mut(id), 10.0, e, 0.2, 0.6);
}

/// S3 14-24s: fly through the paper city (3D buildings both sides).
fn scene3_city_fly(b: &mut B) {
    let (s, e) = (14.0, 24.0);
    let (rig, cam) = b.camera_rig("S3", 28.0, true, s, e);
    pos_keys(b.layer_mut(rig), 2, &[(s, 950.0), (e, -350.0)], true);
    pos_keys(b.layer_mut(rig), 0, &[(s, 600.0), (17.0, 680.0), (20.0, 605.0), (e, 640.0)], true);
    pos_keys(b.layer_mut(rig), 1, &[(s, 400.0), (e, 330.0)], true);
    if let Some(c) = &mut b.layer_mut(cam).camera {
        c.focal_mm = keys(&[(s, 28.0), (19.0, 28.0), (20.0, 40.0), (e, 34.0)]);
        c.dof_strength = Property::new(0.4);
    }
    let id = b.image("S3 空", "sky_dawn", (640.0, 330.0, 1150.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 178.0); }
    // Tower at the end of the street.
    let id = b.image("S3 時計塔", "tower", (640.0, 380.0, 900.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 152.0); }
    b.fx(id, EffectKind::Glow, &[14.0, 0.7, 0.45]);
    // Street floor plane.
    let id = b.solid("S3 通り", [0.16, 0.15, 0.32, 1.0], 1500, 900, (640.0, 700.0, 250.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.transform.rotation[0] = Property::new(78.0);
    }
    // Buildings lining both sides, facing inward.
    let kinds = ["building_a", "building_b", "building_c"];
    for i in 0..7 {
        let z = 760.0 - i as f64 * 210.0;
        for (side, x, ry) in [("左", 205.0, 24.0), ("右", 1075.0, -24.0)] {
            let k = kinds[(i + if side == "右" { 1 } else { 0 }) % 3];
            let id = b.image(&format!("S3 ビル{side}{}", i + 1), k, (x, 430.0, z), s, e);
            let l = b.layer_mut(id);
            l.is_3d = true;
            set_scale(l, 88.0);
            l.transform.rotation[1] = Property::new(ry);
        }
        // Street trees between buildings.
        if i % 2 == 0 {
            for (side, x) in [("左", 300.0), ("右", 980.0)] {
                let id = b.image(&format!("S3 街路樹{side}{}", i + 1), "tree", (x, 560.0, z - 90.0), s, e);
                let l = b.layer_mut(id);
                l.is_3d = true;
                set_scale(l, 55.0);
            }
        }
    }
    // Lanterns strung overhead, parented to a sway null.
    let sway = b.null("S3 提灯リグ", (640.0, 90.0, 0.0), s, e);
    b.layer_mut(sway).is_3d = true;
    expr(&mut b.layer_mut(sway).transform.rotation[2], "wiggle(0.6, 2.2)");
    for i in 0..6 {
        let z = 650.0 - i as f64 * 230.0;
        for x in [-330.0, 0.0, 330.0] {
            let id = b.image(&format!("S3 提灯{}-{}", i + 1, x as i32), "lantern", (x, 60.0, z), s, e);
            let l = b.layer_mut(id);
            l.is_3d = true;
            l.parent = Some(sway);
            set_scale(l, 42.0);
        }
    }
    // Tram crossing with echo at 18-22s.
    let id = b.image("S3 電車", "tram", (-480.0, 600.0, -60.0), 17.6, 22.4);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 66.0);
        pos_keys(l, 0, &[(17.6, -480.0), (22.4, 1760.0)], false);
        l.echo.enabled = true;
        l.echo.samples = 5;
        l.echo.delay_frames = 3.0;
        l.echo.decay = 0.6;
    }
    // Moving light.
    let light = b.base("S3 ライト", LayerKind::Light { intensity: 1.4, color: [1.0, 0.85, 0.6, 1.0] }, (0.0, 0.0), (300.0, 160.0, -500.0));
    let light = b.add(light, s, e);
    {
        let l = b.layer_mut(light);
        l.is_3d = true;
        pos_keys(l, 0, &[(s, 300.0), (19.0, 980.0), (e, 640.0)], true);
    }
    // Caption on the beat at 20s.
    let mut data = td("紙の街へ", 84.0, PAPER);
    data.animator.enabled = true;
    data.animator.progress = keys(&[(20.0, 0.0), (21.0, 100.0)]);
    data.animator.offset_y = 70.0;
    data.animator.scale_from = 160.0;
    let id = b.text("S3 字幕", data, (640.0, 150.0, -140.0), 20.0, e);
    b.layer_mut(id).is_3d = true;
    fade(b.layer_mut(id), 20.0, e, 0.15, 0.6);
}

/// S4 24-32s: typography. Track-matte words filled with sky/poster.
fn scene4_typography(b: &mut B) {
    let words: [(&str, [f64; 4], &str); 4] = [
        ("重ねる", PINK, "sky_dawn"),
        ("光る", GOLD, "poster"),
        ("街が", TEAL, "sky_night"),
        ("うたう", VIOLET, "sky_dawn"),
    ];
    for (i, (word, color, fill)) in words.iter().enumerate() {
        let s = 24.0 + i as f64 * 2.0;
        let e = s + 2.0;
        // Paper background + halftone tint.
        let id = b.image(&format!("S4 紙{}", i + 1), "paper", (640.0, 360.0, 0.0), s, e);
        b.fx(id, EffectKind::ColorAdjust, &[0.0, 0.05, 0.3, (i as f64) * 40.0 - 60.0]);
        let id = b.solid(&format!("S4 色地{}", i + 1), [color[0], color[1], color[2], 0.28], 1280, 720, (640.0, 360.0, 0.0), s, e);
        b.fx(id, EffectKind::Halftone, &[12.0, 15.0]);
        b.layer_mut(id).blend = BlendMode::Multiply;
        // Grid repeater of small stars as pattern.
        let id = b.shape(&format!("S4 星パターン{}", i + 1), shape(ShapeKind::Star, 46.0, 46.0, [color[0], color[1], color[2], 0.5]), (640.0, 360.0, 0.0), s, e);
        {
            let l = b.layer_mut(id);
            l.repeater.enabled = true;
            l.repeater.count_x = 8;
            l.repeater.count_y = 5;
            l.repeater.spacing_x = 175.0;
            l.repeater.spacing_y = 160.0;
            l.repeater.rotation_step = 14.0;
            pos_keys(l, 0, &[(s, 600.0), (e, 680.0)], false);
        }
        // Matte word (invisible) + filled image + outline word.
        let matte = b.text(&format!("S4 マット{word}"), td(word, 300.0, WHITE), (640.0, 350.0, 0.0), s, e);
        b.layer_mut(matte).visible = false;
        punch(b.layer_mut(matte), s, 60.0, 100.0);
        let id = b.image(&format!("S4 型抜き{word}"), fill, (640.0, 350.0, 0.0), s, e);
        {
            let l = b.layer_mut(id);
            punch(l, s, 87.0, 145.0);
            pos_keys(l, 0, &[(s, 560.0), (e, 720.0)], false);
            l.track_matte = Some(TrackMatte { layer: matte, mode: TrackMatteMode::Alpha, invert: false });
        }
        if i == 1 {
            b.fx(id, EffectKind::Posterize, &[5.0]);
        }
        if i == 3 {
            b.fx(id, EffectKind::Duotone, &[0.12, 0.05, 0.3, 1.0, 0.85, 0.4]);
        }
        // Edge definition via drop shadow on the matte fill
        // (an outline text layer would fill the glyph interior).
        b.fx(id, EffectKind::DropShadow, &[7.0, 9.0, 4.0, 0.75]);
        // Trim-path underline sweeping on the beat.
        let mut line = shape(ShapeKind::Rect, 760.0, 16.0, *color);
        line.corner_radius = 8.0;
        line.trim_start = Property::new(0.0);
        line.trim_end = keys(&[(s + 0.15, 0.0), (s + 0.85, 100.0)]);
        ease_all(&mut line.trim_end);
        b.shape(&format!("S4 下線{}", i + 1), line, (640.0, 580.0, 0.0), s, e);
        // Corner-pinned poster card swinging in the corner.
        if i % 2 == 0 {
            let id = b.image(&format!("S4 ポスター{}", i + 1), "poster", (170.0, 540.0, 0.0), s, e);
            {
                let l = b.layer_mut(id);
                set_scale(l, 30.0);
                rot_keys(l, 2, &[(s, -14.0), (s + 0.5, 4.0), (e, -3.0)], true);
            }
            b.fx(id, EffectKind::CornerPin, &[26.0, 18.0, -34.0, 44.0, -18.0, -26.0, 30.0, -40.0]);
            b.fx(id, EffectKind::DropShadow, &[12.0, 16.0, 10.0, 0.55]);
        }
    }
}

/// S5 32-40s: river, bridge, mesh-warp water, kaleidoscope insert.
fn scene5_river(b: &mut B) {
    let (s, e) = (32.0, 40.0);
    let id = b.image("S5 夜空", "sky_night", (640.0, 320.0, 0.0), s, e);
    set_scale(b.layer_mut(id), 84.0);
    let id = b.image("S5 月", "moon", (1060.0, 150.0, 0.0), s, e);
    {
        let l = b.layer_mut(id);
        set_scale(l, 55.0);
        expr(&mut l.transform.position[1], "wiggle(0.5, 6)");
    }
    b.fx(id, EffectKind::Glow, &[26.0, 1.0, 0.3]);
    let id = b.image("S5 山", "mountains_far", (640.0, 430.0, 0.0), s, e);
    set_scale(b.layer_mut(id), 86.0);
    // River with animated mesh warp (water undulation).
    let id = b.image("S5 川", "river", (640.0, 600.0, 0.0), s, e);
    set_scale(b.layer_mut(id), 84.0);
    b.fx_anim(id, EffectKind::MeshWarp, &[0.0; 18], &[
        (9, &[(s, -14.0), (34.0, 16.0), (36.0, -14.0), (38.0, 16.0), (e, -8.0)]),
        (11, &[(s, 12.0), (34.0, -16.0), (36.0, 12.0), (38.0, -16.0), (e, 8.0)]),
        (14, &[(s, 10.0), (35.0, -12.0), (37.0, 10.0), (e, -6.0)]),
    ]);
    b.fx(id, EffectKind::WaveWarp, &[10.0, 220.0, 0.7]);
    // Bridge + tram crossing with echo.
    let id = b.image("S5 橋", "bridge", (640.0, 470.0, 0.0), s, e);
    set_scale(b.layer_mut(id), 92.0);
    let id = b.image("S5 電車", "tram", (1450.0, 405.0, 0.0), s, e);
    {
        let l = b.layer_mut(id);
        set_scale(l, 44.0);
        l.transform.scale[0] = Property::new(-44.0);
        pos_keys(l, 0, &[(s, 1450.0), (e, -220.0)], false);
        l.echo.enabled = true;
        l.echo.samples = 6;
        l.echo.delay_frames = 4.0;
        l.echo.decay = 0.7;
    }
    // Girl on the bridge, ellipse mask reveal.
    let id = b.image("S5 少女", "girl", (300.0, 420.0, 0.0), s, e);
    set_scale(b.layer_mut(id), 40.0);
    b.add_mask(id, "円形リビール", MaskMode::Add, MaskShape::Ellipse { x: 30.0, y: 20.0, w: 300.0, h: 520.0 }, 26.0);
    b.fx(id, EffectKind::Glow, &[12.0, 0.6, 0.5]);
    // Lantern reflections: multiply dots on the water.
    let id = b.shape("S5 水面の光", shape(ShapeKind::Ellipse, 26.0, 10.0, [1.0, 0.75, 0.3, 0.8]), (640.0, 610.0, 0.0), s, e);
    {
        let l = b.layer_mut(id);
        l.repeater.enabled = true;
        l.repeater.count_x = 9;
        l.repeater.count_y = 3;
        l.repeater.spacing_x = 150.0;
        l.repeater.spacing_y = 44.0;
        l.repeater.opacity_decay = 0.82;
        l.blend = BlendMode::Add;
        expr(&mut l.transform.position[0], "wiggle(0.9, 16)");
    }
    // Kaleidoscope insert 36-38s (abstract bridge).
    let id = b.image("S5 万華鏡", "poster", (640.0, 360.0, 0.0), 36.0, 38.0);
    {
        let l = b.layer_mut(id);
        set_scale(l, 275.0);
        opacity_keys(l, &[(36.0, 0.0), (36.25, 100.0), (37.75, 100.0), (38.0, 0.0)]);
    }
    b.fx_anim(id, EffectKind::Kaleidoscope, &[10.0, 0.0], &[(1, &[(36.0, 0.0), (38.0, 72.0)])]);
    let mut data = td("川面に、もうひとつの街", 54.0, PAPER);
    data.animator.enabled = true;
    data.animator.progress = keys(&[(33.0, 0.0), (34.4, 100.0)]);
    data.animator.offset_y = 40.0;
    let id = b.text("S5 字幕", data, (640.0, 120.0, 0.0), 33.0, 36.0);
    fade(b.layer_mut(id), 33.0, 36.0, 0.2, 0.5);
}

/// S6 40-48s: paper bird (chroma key) flight over the dawn city.
fn scene6_bird(b: &mut B) {
    let (s, e) = (40.0, 48.0);
    let (rig, _cam) = b.camera_rig("S6", 32.0, true, s, e);
    pos_keys(b.layer_mut(rig), 0, &[(s, 520.0), (e, 760.0)], true);
    pos_keys(b.layer_mut(rig), 1, &[(s, 380.0), (e, 320.0)], true);
    let id = b.image("S6 空", "sky_dawn", (640.0, 340.0, 800.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 128.0); }
    let id = b.image("S6 山", "mountains_near", (640.0, 620.0, 380.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 112.0); }
    // Rooftops passing below.
    for i in 0..5 {
        let k = ["building_a", "building_c", "building_b", "building_a", "tower"][i];
        let x = 60.0 + i as f64 * 290.0;
        let id = b.image(&format!("S6 屋根{}", i + 1), k, (x, 640.0, 60.0 - i as f64 * 30.0), s, e);
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 52.0);
    }
    // Clouds foreground blur (DoF).
    for (i, (x, y, z)) in [(220.0, 620.0, -420.0), (1080.0, 90.0, -300.0)].iter().enumerate() {
        let id = b.image(&format!("S6 前景雲{}", i + 1), "cloud", (*x, *y, *z), s, e);
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 130.0);
        pos_keys(l, 0, &[(s, *x), (e, x - 420.0)], false);
        l.transform.opacity = Property::new(82.0);
    }
    // The bird: green-screen asset, chroma keyed, echo trail.
    let id = b.image("S6 紙の鳥", "bird_green", (-260.0, 430.0, -60.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 74.0);
        pos_keys(l, 0, &[(s, -260.0), (42.0, 380.0), (44.0, 700.0), (46.0, 1020.0), (e, 1520.0)], true);
        pos_keys(l, 1, &[(s, 450.0), (42.0, 300.0), (44.0, 360.0), (46.0, 240.0), (e, 300.0)], true);
        rot_keys(l, 2, &[(s, -8.0), (42.0, 5.0), (44.0, -4.0), (46.0, 6.0), (e, -2.0)], true);
        l.echo.enabled = true;
        l.echo.samples = 4;
        l.echo.delay_frames = 3.0;
        l.echo.decay = 0.5;
    }
    b.fx(id, EffectKind::ChromaKey, &[0.0, 0.78, 0.32, 0.42, 0.18, 0.8]);
    b.fx(id, EffectKind::DropShadow, &[16.0, 22.0, 14.0, 0.4]);
    // Feather particles trailing.
    let id = b.particles("S6 羽根", ParticleData {
        rate: 30.0, life_sec: 1.8, speed: 90.0, direction_deg: 165.0, spread_deg: 55.0,
        gravity: 55.0, size: 9.0, size_end: 3.0, color: [1.0, 0.95, 0.88, 0.95],
        shape: 1, seed: 23, emitter_w: 60.0, emitter_h: 40.0,
    }, (640.0, 330.0, 0.0), s, e);
    pos_keys(b.layer_mut(id), 0, &[(s, -200.0), (42.0, 420.0), (44.0, 740.0), (46.0, 1060.0), (e, 1540.0)], true);
    pos_keys(b.layer_mut(id), 1, &[(s, 460.0), (42.0, 320.0), (44.0, 380.0), (46.0, 260.0), (e, 320.0)], true);
    // Signboard with mesh-warp flag text (parented).
    let board = b.image("S6 看板", "signboard", (1040.0, 560.0, -40.0), s, e);
    { let l = b.layer_mut(board); l.is_3d = true; set_scale(l, 62.0); }
    let id = b.text("S6 看板文字", td("とべ！", 92.0, INK), (320.0, 165.0, -40.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.parent = Some(board);
    }
    b.fx_anim(id, EffectKind::MeshWarp, &[0.0; 18], &[
        (10, &[(s, -16.0), (42.0, 18.0), (44.0, -16.0), (46.0, 18.0), (e, -10.0)]),
    ]);
    // Hue-keyed poster flag: remove its dominant hue band.
    let id = b.image("S6 旗ポスター", "poster", (150.0, 180.0, -20.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 34.0);
        rot_keys(l, 1, &[(s, -18.0), (44.0, 14.0), (e, -10.0)], true);
    }
    b.fx(id, EffectKind::HueKey, &[210.0, 26.0, 18.0, 0.4]);
    let mut data = td("朝の風にのって", 60.0, PAPER);
    data.animator.enabled = true;
    data.animator.progress = keys(&[(44.0, 0.0), (45.2, 100.0)]);
    data.animator.offset_y = 50.0;
    let id = b.text("S6 字幕", data, (640.0, 110.0, -100.0), 44.0, e);
    b.layer_mut(id).is_3d = true;
    fade(b.layer_mut(id), 44.0, e, 0.2, 0.6);
}

/// S7 48-56s: night festival. City precomp, lantern ring, fireworks.
fn scene7_festival(b: &mut B, city_comp: Id) {
    let (s, e) = (48.0, 56.0);
    let id = b.image("S7 夜空", "sky_night", (640.0, 320.0, 0.0), s, e);
    set_scale(b.layer_mut(id), 84.0);
    let id = b.image("S7 月", "moon", (150.0, 130.0, 0.0), s, e);
    set_scale(b.layer_mut(id), 46.0);
    b.fx(id, EffectKind::Glow, &[22.0, 0.9, 0.3]);
    // City precomp along the bottom.
    let id = b.comp_layer("S7 街並み", city_comp, (1280.0, 720.0), (640.0, 430.0, 0.0), s, e);
    {
        let l = b.layer_mut(id);
        l.start_offset = f(2.0);
        pos_keys(l, 1, &[(s, 470.0), (50.0, 425.0), (e, 425.0)], true);
    }
    // Radial lantern ring rotating slowly.
    let id = b.image("S7 提灯リング", "lantern", (640.0, 300.0, 0.0), s, e);
    {
        let l = b.layer_mut(id);
        set_scale(l, 30.0);
        l.repeater.enabled = true;
        l.repeater.mode = RepeaterMode::Radial;
        l.repeater.radial_count = 10;
        l.repeater.radial_radius = 300.0;
        rot_keys(l, 2, &[(s, 0.0), (e, 36.0)], false);
        scale_keys(l, &[(s, 22.0), (50.0, 31.0), (52.0, 28.0), (54.0, 32.0), (e, 30.0)], true);
    }
    b.fx(id, EffectKind::Glow, &[20.0, 1.0, 0.35]);
    // Fireworks particles (star shape, additive).
    for (i, (x, y, col, seed)) in [
        (320.0, 190.0, [1.0, 0.55, 0.35, 1.0], 31u64),
        (950.0, 160.0, [0.45, 0.85, 1.0, 1.0], 47),
        (640.0, 130.0, [1.0, 0.85, 0.3, 1.0], 59),
    ].iter().enumerate() {
        let start = s + i as f64 * 2.0;
        let id = b.particles(&format!("S7 花火{}", i + 1), ParticleData {
            rate: 150.0, life_sec: 1.5, speed: 300.0, direction_deg: -90.0, spread_deg: 360.0,
            gravity: 190.0, size: 10.0, size_end: 2.0, color: *col,
            shape: 2, seed: *seed, emitter_w: 0.0, emitter_h: 0.0,
        }, (*x, *y, 0.0), start, (start + 3.4).min(e));
        b.layer_mut(id).blend = BlendMode::Add;
    }
    // Girl in front, lantern glow.
    let id = b.image("S7 少女", "girl", (640.0, 560.0, 0.0), s, e);
    {
        let l = b.layer_mut(id);
        set_scale(l, 46.0);
        expr(&mut l.transform.position[1], "wiggle(1.3, 5)");
    }
    b.fx(id, EffectKind::DropShadow, &[8.0, 12.0, 10.0, 0.55]);
    // Beat glitch + invert flashes via adjustment layer.
    let adj = b.base("S7 調整 グリッチ", LayerKind::Adjustment, (640.0, 360.0), (640.0, 360.0, 0.0));
    let adj = b.add(adj, s, e);
    b.fx_anim(adj, EffectKind::Glitch, &[0.0, 26.0, 16.0, 5.0], &[(0, &[
        (s, 0.0), (50.0, 0.0), (50.06, 0.65), (50.22, 0.0),
        (52.0, 0.0), (52.06, 0.65), (52.22, 0.0),
        (54.0, 0.0), (54.06, 0.8), (54.3, 0.0), (e, 0.0),
    ])]);
    b.fx_anim(adj, EffectKind::RgbShift, &[0.0, 0.0], &[(0, &[
        (s, 0.0), (50.0, 14.0), (50.3, 0.0), (52.0, 14.0), (52.3, 0.0),
        (54.0, 18.0), (54.4, 0.0), (e, 0.0),
    ])]);
    let mut data = td("祭りの夜", 76.0, PAPER);
    data.animator.enabled = true;
    data.animator.progress = keys(&[(52.0, 0.0), (53.0, 100.0)]);
    data.animator.offset_y = 64.0;
    data.animator.scale_from = 150.0;
    let id = b.text("S7 字幕", data, (640.0, 640.0, 0.0), 52.0, e);
    fade(b.layer_mut(id), 52.0, e, 0.15, 0.6);
}

/// S8 56-66s: climax. Orbiting camera, time-remapped city precomp,
/// extruded beat typography, colour pulses.
fn scene8_climax(b: &mut B, city_comp: Id) {
    let (s, e) = (56.0, 66.0);
    let (rig, cam) = b.camera_rig("S8", 30.0, true, s, e);
    rot_keys(b.layer_mut(rig), 1, &[(s, -13.0), (61.0, 0.0), (e, 13.0)], true);
    pos_keys(b.layer_mut(rig), 2, &[(s, 260.0), (61.0, -120.0), (e, 180.0)], true);
    if let Some(c) = &mut b.layer_mut(cam).camera {
        c.focal_mm = keys(&[(s, 30.0), (60.0, 44.0), (62.0, 30.0), (e, 38.0)]);
        c.dof_strength = Property::new(0.32);
    }
    let id = b.image("S8 空", "sky_night", (640.0, 330.0, 950.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 158.0); }
    let id = b.image("S8 星屑", "stars", (640.0, 320.0, 700.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 150.0);
        l.blend = BlendMode::Screen;
    }
    // Luma-keyed stars layer drifting in front.
    let id = b.image("S8 星ルミナンスキー", "stars", (640.0, 300.0, 200.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 120.0);
        pos_keys(l, 0, &[(s, 560.0), (e, 730.0)], false);
    }
    b.fx(id, EffectKind::LumaKey, &[0.32, 0.2, 0.0]);
    // City precomp with time remap ping-pong (tram runs forth/back).
    let id = b.comp_layer("S8 街並み タイムリマップ", city_comp, (1280.0, 720.0), (640.0, 430.0, 120.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        l.time_remap_enabled = true;
        // Source frames: 0 -> 330 (11s) -> 30, eased at the turn.
        l.time_remap = Property::animated(&[
            (f(s), 0.0),
            (f(61.0), 330.0),
            (f(e), 30.0),
        ]);
        ease_all(&mut l.time_remap);
        scale_keys(l, &[(s, 96.0), (58.0, 104.0), (60.0, 100.0), (62.0, 108.0), (64.0, 102.0), (e, 106.0)], true);
    }
    // Foreground buildings sweeping past (motion blur).
    for (i, (x, z, k)) in [(-60.0, -520.0, "building_b"), (1340.0, -620.0, "building_a"), (180.0, -760.0, "building_c")].iter().enumerate() {
        let id = b.image(&format!("S8 前景ビル{}", i + 1), k, (*x, 470.0, *z), s, e);
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 95.0);
        pos_keys(l, 0, &[(s, *x), (e, x + if *x < 640.0 { -260.0 } else { 260.0 })], false);
    }
    // Extruded beat word, pulsing every bar with echo.
    let id = b.text("S8 かさね", td("かさね", 200.0, PAPER), (640.0, 225.0, -60.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        scale_keys(l, &[
            (s, 70.0), (s + 0.18, 108.0), (s + 0.4, 100.0),
            (58.0, 100.0), (58.18, 112.0), (58.4, 100.0),
            (60.0, 100.0), (60.18, 114.0), (60.4, 102.0),
            (62.0, 102.0), (62.18, 116.0), (62.4, 104.0),
            (64.0, 104.0), (64.18, 120.0), (64.5, 106.0), (e, 106.0),
        ], true);
        l.echo.enabled = true;
        l.echo.samples = 4;
        l.echo.delay_frames = 2.0;
        l.echo.decay = 0.55;
        fade(l, s, e, 0.2, 0.7);
    }
    b.fx(id, EffectKind::Extrude, &[30.0, 135.0, 0.6, 0.7, 0.35, 0.1, 0.8, 0.75]);
    b.fx_anim(id, EffectKind::RgbShift, &[0.0, 0.0], &[(0, &[
        (s, 16.0), (s + 0.3, 0.0), (58.0, 16.0), (58.3, 0.0), (60.0, 18.0), (60.3, 0.0),
        (62.0, 18.0), (62.3, 0.0), (64.0, 22.0), (64.4, 0.0), (e, 0.0),
    ])]);
    // Particles burst on each bar.
    for i in 0..5 {
        let start = s + i as f64 * 2.0;
        let id = b.particles(&format!("S8 バースト{}", i + 1), ParticleData {
            rate: 220.0, life_sec: 1.1, speed: 420.0, direction_deg: -90.0, spread_deg: 360.0,
            gravity: 260.0, size: 11.0, size_end: 2.0,
            color: [1.0, 0.8, 0.35, 1.0], shape: 2, seed: 71 + i as u64 * 7,
            emitter_w: 0.0, emitter_h: 0.0,
        }, (640.0, 250.0, 0.0), start, start + 1.6);
        b.layer_mut(id).blend = BlendMode::Add;
    }
    // Adjustment: saturation/brightness pulses on the beat.
    let adj = b.base("S8 調整 色パルス", LayerKind::Adjustment, (640.0, 360.0), (640.0, 360.0, 0.0));
    let adj = b.add(adj, s, e);
    b.fx_anim(adj, EffectKind::ColorAdjust, &[0.0, 0.06, 0.25, 0.0], &[
        (0, &[(s, 0.14), (s + 0.35, 0.0), (58.0, 0.14), (58.35, 0.0), (60.0, 0.16), (60.35, 0.0), (62.0, 0.16), (62.35, 0.0), (64.0, 0.2), (64.5, 0.0), (e, 0.0)]),
        (2, &[(s, 0.9), (s + 0.4, 0.25), (60.0, 1.0), (60.4, 0.25), (64.0, 1.2), (64.6, 0.3), (e, 0.3)]),
    ]);
    // Pixelate flash into the finale at 65.6s.
    b.fx_anim(adj, EffectKind::Pixelate, &[1.0], &[(0, &[(65.4, 1.0), (65.75, 26.0), (e, 1.0)])]);
}

/// S9 66-75s: sunrise finale, logo, credits.
fn scene9_finale(b: &mut B, logo_comp: Id) {
    let (s, e) = (66.0, 75.0);
    let (rig, _cam) = b.camera_rig("S9", 36.0, true, s, e);
    pos_keys(b.layer_mut(rig), 2, &[(s, 300.0), (e, -40.0)], true);
    let id = b.image("S9 空", "sky_dawn", (640.0, 340.0, 800.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 140.0); }
    let id = b.image("S9 太陽", "sun", (640.0, 430.0, 620.0), s, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, 95.0);
        pos_keys(l, 1, &[(s, 470.0), (e, 350.0)], true);
    }
    b.fx(id, EffectKind::Glow, &[34.0, 1.2, 0.3]);
    let id = b.image("S9 山遠景", "mountains_far", (640.0, 580.0, 420.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 112.0); }
    let id = b.image("S9 丘近景", "mountains_near", (640.0, 640.0, 140.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 102.0); }
    for (i, (x, y, z, sc)) in [(260.0, 170.0, 200.0, 80.0), (1020.0, 130.0, -80.0, 105.0)].iter().enumerate() {
        let id = b.image(&format!("S9 雲{}", i + 1), "cloud", (*x, *y, *z), s, e);
        let l = b.layer_mut(id);
        l.is_3d = true;
        set_scale(l, *sc);
        pos_keys(l, 0, &[(s, *x), (e, x + 160.0)], false);
    }
    // Girl watching the sunrise.
    let id = b.image("S9 少女", "girl", (1040.0, 580.0, -160.0), s, e);
    { let l = b.layer_mut(id); l.is_3d = true; set_scale(l, 44.0); }
    b.fx(id, EffectKind::DropShadow, &[10.0, 14.0, 12.0, 0.5]);
    // Logo settles in.
    let id = b.comp_layer("S9 ロゴ", logo_comp, (960.0, 640.0), (640.0, 300.0, -60.0), 67.0, e);
    {
        let l = b.layer_mut(id);
        l.is_3d = true;
        punch(l, 67.0, 50.0, 80.0);
        opacity_keys(l, &[(67.0, 0.0), (67.6, 100.0), (74.2, 100.0), (e, 0.0)]);
    }
    // Credits: two single-line layers (multi-line + animator
    // mangles character order in the rasterizer).
    for (i, (line, y)) in [("制作  Kasane", 552.0), ("音楽・素材  手続き生成", 604.0)].iter().enumerate() {
        // No text animator here: mixed Latin/Japanese strings get
        // mangled character placement from the range selector.
        let mut data = td(line, 38.0, PAPER);
        data.stroke_width = 2.5;
        let id = b.text(&format!("S9 クレジット{}", i + 1), data, (560.0, *y, -40.0), 69.0, e);
        let l = b.layer_mut(id);
        l.is_3d = true;
        let t0 = 69.0 + i as f64 * 0.5;
        opacity_keys(l, &[(69.0, 0.0), (t0, 0.0), (t0 + 0.8, 100.0), (74.2, 100.0), (e, 0.0)]);
        pos_keys(l, 1, &[(t0, y + 26.0), (t0 + 0.8, *y)], true);
    }
    // Gentle dust.
    let id = b.particles("S9 光の塵", ParticleData {
        rate: 20.0, life_sec: 3.6, speed: 55.0, direction_deg: -90.0, spread_deg: 50.0,
        gravity: -12.0, size: 6.0, size_end: 1.5, color: [1.0, 0.85, 0.45, 0.9],
        shape: 0, seed: 97, emitter_w: 1000.0, emitter_h: 30.0,
    }, (640.0, 710.0, 0.0), s, e);
    b.layer_mut(id).blend = BlendMode::Add;
    // Sharpen + warm grade on the whole finale.
    let adj = b.base("S9 調整 暖色", LayerKind::Adjustment, (640.0, 360.0), (640.0, 360.0, 0.0));
    let adj = b.add(adj, s, e);
    b.fx(adj, EffectKind::ColorAdjust, &[0.03, 0.04, 0.18, -6.0]);
    b.fx(adj, EffectKind::Sharpen, &[0.5]);
    // Fade to paper white at the very end.
    let id = b.bg("S9 フェードアウト", PAPER, 74.0, e);
    opacity_keys(b.layer_mut(id), &[(74.0, 0.0), (e, 100.0)]);
    b.layer_mut(id).motion_blur = false;
}
