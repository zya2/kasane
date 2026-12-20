//! Project file (.kasane = JSON) save/load.
//!
//! Saves are atomic (write temp file in the same folder, then
//! rename). Asset paths under the project folder are stored
//! relative so a project folder can be moved.

use crate::model::Project;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum IoError {
    Io(String),
    Parse(String),
    UnsupportedVersion(u32),
}

impl std::fmt::Display for IoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IoError::Io(s) => write!(f, "{s}"),
            IoError::Parse(s) => write!(f, "プロジェクトファイルを読み取れません: {s}"),
            IoError::UnsupportedVersion(v) => {
                write!(f, "未対応のプロジェクトバージョンです: {v}")
            }
        }
    }
}
impl std::error::Error for IoError {}

pub fn save_project(project: &Project, path: &Path) -> Result<(), IoError> {
    let mut stored = project.clone();
    // Never write non-finite f64 (serde_json would emit null and
    // the file could never be reopened): repair in the stored copy.
    sanitize(&mut stored);
    if let Some(dir) = path.parent() {
        // Canonicalise both sides so relative project paths and
        // relative asset paths still relativise correctly.
        let abs_dir = std::fs::canonicalize(dir).unwrap_or_else(|_| {
            std::env::current_dir()
                .map(|cwd| cwd.join(dir))
                .unwrap_or_else(|_| dir.to_path_buf())
        });
        for asset in &mut stored.assets {
            let p = Path::new(&asset.path);
            let abs_asset = if p.is_absolute() {
                p.to_path_buf()
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(p))
                    .unwrap_or_else(|_| p.to_path_buf())
            };
            let abs_asset = std::fs::canonicalize(&abs_asset).unwrap_or(abs_asset);
            if let Ok(rel) = abs_asset.strip_prefix(&abs_dir) {
                asset.path = rel.to_string_lossy().replace('\\', "/");
            } else {
                asset.path = abs_asset.to_string_lossy().to_string();
            }
        }
    }
    let json = serde_json::to_string_pretty(&stored)
        .map_err(|e| IoError::Io(format!("保存用データの生成に失敗: {e}")))?;
    static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("kasane.tmp-{}-{n}", std::process::id()));
    std::fs::write(&tmp, json)
        .map_err(|e| IoError::Io(format!("{} に書き込めません: {e}", tmp.display())))?;
    // std::fs::rename replaces an existing destination on both
    // Unix and Windows (MoveFileExW with REPLACE_EXISTING), so the
    // original stays intact until the new file is complete.
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        IoError::Io(format!("{} への保存に失敗: {e}", path.display()))
    })
}

pub fn load_project(path: &Path) -> Result<Project, IoError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| IoError::Io(format!("{} を開けません: {e}", path.display())))?;
    let mut project: Project =
        serde_json::from_str(&text).map_err(|e| IoError::Parse(e.to_string()))?;
    if project.version > Project::CURRENT_VERSION {
        return Err(IoError::UnsupportedVersion(project.version));
    }
    // Resolve relative asset paths against the project folder.
    if let Some(dir) = path.parent() {
        for asset in &mut project.assets {
            let p = Path::new(&asset.path);
            if p.is_relative() {
                asset.path = dir.join(p).to_string_lossy().to_string();
            }
        }
    }
    // Keep next_id ahead of every existing id even if the file was
    // hand-edited.
    let mut max_id = project.next_id.saturating_sub(1);
    for a in &project.assets {
        max_id = max_id.max(a.id);
    }
    for c in &project.compositions {
        max_id = max_id.max(c.id);
        for l in &c.layers {
            max_id = max_id.max(l.id);
            for m in &l.masks {
                max_id = max_id.max(m.id);
            }
            for e in &l.effects {
                max_id = max_id.max(e.id);
            }
        }
    }
    project.next_id = max_id.saturating_add(1).max(1);
    sanitize(&mut project);
    Ok(project)
}

/// Assets whose files do not exist on disk.
pub fn missing_assets(project: &Project) -> Vec<String> {
    project
        .assets
        .iter()
        .filter(|a| !Path::new(&a.path).is_file())
        .map(|a| format!("{} ({})", a.name, a.path))
        .collect()
}

pub fn project_file_name(name: &str) -> PathBuf {
    PathBuf::from(format!("{name}.kasane"))
}

/// Repair hand-edited / older / corrupt-but-parseable projects so
/// no downstream code can panic: valid active comp, finite values,
/// sorted keyframes, no dangling parent/matte references, sane
/// comp geometry. Called on every load.
fn sanitize(project: &mut Project) {
    if project.compositions.is_empty() {
        let id = project.alloc_id();
        project.compositions.push(crate::model::Composition::new(id, "コンポジション 1".into()));
    }
    if project.active_comp.map(|id| project.comp(id).is_none()).unwrap_or(true) {
        project.active_comp = project.compositions.first().map(|c| c.id);
    }
    // Duplicate layer ids (hand-edited files) get fresh ids.
    {
        let mut seen: std::collections::HashSet<crate::model::Id> = std::collections::HashSet::new();
        let mut fresh: Vec<(usize, usize)> = Vec::new();
        for (ci, comp) in project.compositions.iter().enumerate() {
            for (li, layer) in comp.layers.iter().enumerate() {
                if !seen.insert(layer.id) {
                    fresh.push((ci, li));
                }
            }
        }
        for (ci, li) in fresh {
            let id = project.alloc_id();
            project.compositions[ci].layers[li].id = id;
        }
    }
    let comp_ids: Vec<crate::model::Id> = project.compositions.iter().map(|c| c.id).collect();
    let asset_ids: Vec<crate::model::Id> = project.assets.iter().map(|a| a.id).collect();
    for comp in &mut project.compositions {
        comp.width = comp.width.clamp(16, 7680);
        comp.height = comp.height.clamp(16, 4320);
        if !comp.fps.is_finite() || comp.fps < 1.0 {
            comp.fps = 30.0;
        }
        comp.fps = comp.fps.min(240.0);
        comp.duration_frames = comp.duration_frames.clamp(1, 30 * 60 * 60 * 4);
        comp.shutter_angle = if comp.shutter_angle.is_finite() {
            comp.shutter_angle.clamp(0.0, 720.0)
        } else {
            180.0
        };
        comp.motion_blur_samples = comp.motion_blur_samples.clamp(1, 32);
        for m in &mut comp.markers {
            if !m.frame.is_finite() {
                m.frame = 0.0;
            }
        }
        comp.markers.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
        let layer_ids: Vec<crate::model::Id> = comp.layers.iter().map(|l| l.id).collect();
        for layer in &mut comp.layers {
            if layer.parent.map(|id| id == layer.id || !layer_ids.contains(&id)).unwrap_or(false) {
                layer.parent = None;
            }
            if layer.track_matte.as_ref().map(|m| m.layer == layer.id || !layer_ids.contains(&m.layer)).unwrap_or(false) {
                layer.track_matte = None;
            }
            if let crate::model::LayerKind::Comp { comp: inner } = &layer.kind {
                if !comp_ids.contains(inner) {
                    layer.visible = false;
                }
            }
            for v in [&mut layer.in_frame, &mut layer.out_frame, &mut layer.start_offset, &mut layer.freeze_frame] {
                if !v.is_finite() {
                    *v = 0.0;
                }
            }
            if layer.out_frame < layer.in_frame {
                std::mem::swap(&mut layer.in_frame, &mut layer.out_frame);
            }
            // Effect parameter count must match the definition
            // (older/newer files): pad with defaults, drop extras.
            for effect in &mut layer.effects {
                let defs = effect.kind.param_defs();
                effect.params.truncate(defs.len());
                while effect.params.len() < defs.len() {
                    let d = &defs[effect.params.len()];
                    effect.params.push(crate::model::EffectParam {
                        name: d.0.to_string(),
                        prop: crate::anim::Property::new(d.1),
                    });
                }
            }
            for effect in &mut layer.effects {
                // Cloth pins: normalised 0..1 coordinates; drop
                // non-finite entries and bound the count.
                effect.cloth_pins.retain(|pin| pin.iter().all(|v| v.is_finite()));
                effect.cloth_pins.truncate(256);
                for pin in &mut effect.cloth_pins {
                    pin[0] = pin[0].clamp(0.0, 1.0);
                    pin[1] = pin[1].clamp(0.0, 1.0);
                }
            }
            layer.echo.samples = layer.echo.samples.min(32);
            if !layer.echo.delay_frames.is_finite() { layer.echo.delay_frames = 2.0; }
            if !layer.echo.decay.is_finite() { layer.echo.decay = 0.6; }
            layer.repeater.count_x = layer.repeater.count_x.clamp(1, 64);
            layer.repeater.count_y = layer.repeater.count_y.clamp(1, 64);
            layer.repeater.radial_count = layer.repeater.radial_count.clamp(1, 256);
            if layer.backface_asset.map(|id| !asset_ids.contains(&id)).unwrap_or(false) {
                layer.backface_asset = None;
                if layer.backface == crate::model::BackfaceMode::Asset {
                    layer.backface = crate::model::BackfaceMode::Mirror;
                }
            }
            for c in &mut layer.backface_color {
                if !c.is_finite() { *c = 1.0; }
                *c = c.clamp(0.0, 1.0);
            }
            {
                let ex = &mut layer.extrusion;
                ex.bevel_segments = ex.bevel_segments.clamp(1, 8);
                if !ex.detail.is_finite() { ex.detail = 3.0; }
                ex.detail = ex.detail.clamp(1.0, 32.0);
                if !ex.threshold.is_finite() { ex.threshold = 0.5; }
                ex.threshold = ex.threshold.clamp(0.01, 0.99);
                for m in [&mut ex.front, &mut ex.side, &mut ex.bevel_material] {
                    for c in &mut m.color {
                        if !c.is_finite() { *c = 1.0; }
                        *c = c.clamp(0.0, 1.0);
                    }
                    if !m.metallic.is_finite() { m.metallic = 0.0; }
                    m.metallic = m.metallic.clamp(0.0, 1.0);
                    if !m.roughness.is_finite() { m.roughness = 0.5; }
                    m.roughness = m.roughness.clamp(0.02, 1.0);
                }
                let dangling = match ex.env_source {
                    crate::model::EnvSource::Layer(id) => id == layer.id || !layer_ids.contains(&id),
                    crate::model::EnvSource::Asset(id) => !asset_ids.contains(&id),
                    crate::model::EnvSource::Comp(id) => !comp_ids.contains(&id),
                    crate::model::EnvSource::None => false,
                };
                if dangling { ex.env_source = crate::model::EnvSource::None; }
                if ex.enabled { layer.is_3d = true; }
            }
            for mask in &mut layer.masks {
                if !mask.feather.is_finite() { mask.feather = 0.0; }
                mask.feather = mask.feather.clamp(0.0, 500.0);
            }
            match &mut layer.kind {
                crate::model::LayerKind::Shape(d) => {
                    d.width = if d.width.is_finite() { d.width.clamp(1.0, 8192.0) } else { 200.0 };
                    d.height = if d.height.is_finite() { d.height.clamp(1.0, 8192.0) } else { 200.0 };
                    d.points = d.points.clamp(3, 64);
                }
                crate::model::LayerKind::Text(d) => {
                    d.size = if d.size.is_finite() { d.size.clamp(1.0, 2000.0) } else { 80.0 };
                }
                crate::model::LayerKind::Particles(d) => {
                    d.rate = if d.rate.is_finite() { d.rate.clamp(0.0, 2000.0) } else { 60.0 };
                    d.life_sec = if d.life_sec.is_finite() { d.life_sec.clamp(0.01, 30.0) } else { 2.0 };
                }
                crate::model::LayerKind::Model { data, .. } => {
                    if !data.unit_scale.is_finite() || data.unit_scale <= 0.0 { data.unit_scale = 1.0; }
                    data.unit_scale = data.unit_scale.min(1.0e6);
                    for c in &mut data.tint { if !c.is_finite() { *c = 1.0; } *c = c.clamp(0.0, 4.0); }
                    if !data.anim_offset_sec.is_finite() { data.anim_offset_sec = 0.0; }
                    if !data.anim_speed.is_finite() { data.anim_speed = 1.0; }
                    data.anim_speed = data.anim_speed.clamp(-16.0, 16.0);
                    data.anim_clip = data.anim_clip.clamp(-1, 1024);
                    let dangling = match data.env_source {
                        crate::model::EnvSource::Layer(id) => id == layer.id || !layer_ids.contains(&id),
                        crate::model::EnvSource::Asset(id) => !asset_ids.contains(&id),
                        crate::model::EnvSource::Comp(id) => !comp_ids.contains(&id),
                        crate::model::EnvSource::None => false,
                    };
                    if dangling { data.env_source = crate::model::EnvSource::None; }
                    layer.is_3d = true;
                }
                _ => {}
            }
            for path in layer.all_prop_paths() {
                if let Some(prop) = layer.prop_mut(path) {
                    if !prop.value.is_finite() {
                        prop.value = 0.0;
                    }
                    prop.keyframes.retain(|k| k.time.is_finite() && k.value.is_finite());
                    prop.keyframes.sort_by(|a, b| {
                        a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    prop.keyframes.dedup_by(|a, b| (a.time - b.time).abs() < 1e-9);
                    if prop.keyframes.is_empty() {
                        prop.animated = false;
                    }
                }
            }
        }
    }
}
