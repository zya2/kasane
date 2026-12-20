//! v0.5 demo: new effects (fractal noise / turbulent displace /
//! 4-color gradient / lens flare / posterize time), guide & shy
//! layers, layer markers, material + light shadow, and the fixed
//! per-character text animator with alphanumeric text.

use crate::MediaError;
use kasane_core::*;
use std::path::{Path, PathBuf};

fn effect(project: &mut Project, kind: EffectKind, params: &[(usize, f64)]) -> Effect {
    let mut e = Effect::new(project.alloc_id(), kind);
    for (i, v) in params {
        if let Some(p) = e.params.get_mut(*i) {
            p.prop = Property::new(*v);
        }
    }
    e
}

pub fn build_demo_v05(dir: &Path) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let mut project = Project::new("Kasane v0.5 デモ".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "v0.5 新機能デモ".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = 30.0;
        comp.duration_frames = 180;
        comp.background = [0.04, 0.04, 0.07, 1.0];
        comp.markers = vec![
            Marker { frame: 0.0, label: "グラデーション＋フレア".into() },
            Marker { frame: 60.0, label: "タービュレント＋ポスタライズ".into() },
            Marker { frame: 120.0, label: "マテリアル＋影".into() },
        ];
    }
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layers: Vec<Layer> = Vec::new();
    let mk = |project: &mut Project, name: &str, kind: LayerKind, anchor: (f64, f64), range: (f64, f64)| {
        let mut l = Layer::new(project.alloc_id(), name.into(), kind, &comp);
        l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
        l.in_frame = range.0;
        l.out_frame = range.1;
        l
    };

    // Scene 3 (120-180): wall receiving a shadow from a 3D caster.
    let mut light = mk(&mut project, "ライト", LayerKind::Light { intensity: 1.6, color: [1.0, 0.95, 0.85, 1.0] }, (0.0, 0.0), (120.0, 180.0));
    light.is_3d = true;
    light.transform.position = [Property::animated(&[(120.0, 320.0), (180.0, 960.0)]), Property::new(180.0), Property::new(-500.0)];
    let mut camera = mk(&mut project, "カメラ", LayerKind::Camera, (0.0, 0.0), (120.0, 180.0));
    camera.is_3d = true;
    let mut caster = mk(&mut project, "影を落とす星", LayerKind::Shape(ShapeData {
        shape: ShapeKind::Star, width: 300.0, height: 300.0,
        fill: [0.95, 0.75, 0.2, 1.0], points: 5, inner_ratio: 0.5,
        ..Default::default()
    }), (150.0, 150.0), (120.0, 180.0));
    caster.is_3d = true;
    caster.transform.position = [Property::new(640.0), Property::new(340.0), Property::new(-150.0)];
    caster.transform.rotation[2] = Property::animated(&[(120.0, 0.0), (180.0, 72.0)]);
    caster.material.casts_shadow = true;
    caster.material.specular = 0.6;
    caster.markers.push(Marker { frame: 135.0, label: "影が動く".into() });
    let mut wall = mk(&mut project, "壁（影を受ける）", LayerKind::Solid { color: [0.55, 0.62, 0.78, 1.0], width: 1280, height: 720 }, (640.0, 360.0), (120.0, 180.0));
    wall.is_3d = true;
    wall.transform.position = [Property::new(640.0), Property::new(360.0), Property::new(250.0)];
    wall.material.receives_shadow = true;
    wall.material.ambient = 0.45;

    // Scene 2 (60-120): turbulent text + posterize-time shape.
    let mut poster = mk(&mut project, "ポスタライズタイム", LayerKind::Shape(ShapeData {
        shape: ShapeKind::Ellipse, width: 220.0, height: 220.0,
        fill: [0.2, 0.85, 0.9, 1.0], ..Default::default()
    }), (110.0, 110.0), (60.0, 120.0));
    poster.transform.position = [
        Property::animated(&[(60.0, 180.0), (120.0, 1100.0)]),
        Property::new(520.0), Property::new(0.0),
    ];
    let e = effect(&mut project, EffectKind::PosterizeTime, &[(0, 6.0)]);
    poster.effects.push(e);
    let mut turb = mk(&mut project, "タービュレント", LayerKind::Text(TextData {
        text: "ゆらめく文字".into(), size: 110.0, color: [1.0, 1.0, 1.0, 1.0],
        stroke_width: 6.0, stroke_color: [0.1, 0.3, 0.9, 1.0], ..Default::default()
    }), (330.0, 55.0), (60.0, 120.0));
    turb.transform.position = [Property::new(640.0), Property::new(250.0), Property::new(0.0)];
    let mut e = effect(&mut project, EffectKind::TurbulentDisplace, &[(0, 36.0), (1, 140.0), (2, 3.0)]);
    e.params[3].prop = Property::animated(&[(60.0, 0.0), (120.0, 240.0)]);
    turb.effects.push(e);

    // Scene 1 (0-60): 4-color gradient + fractal + flare + animator.
    let mut title = mk(&mut project, "タイトル", LayerKind::Text(TextData {
        text: "Kasane v0.5 2026".into(), size: 104.0, color: [1.0, 1.0, 1.0, 1.0],
        stroke_width: 7.0, stroke_color: [0.05, 0.05, 0.2, 1.0],
        animator: TextAnimator {
            enabled: true,
            progress: Property::animated(&[(0.0, 0.0), (40.0, 100.0)]),
            offset_y: 70.0, opacity_from: 0.0, scale_from: 40.0,
            ..Default::default()
        },
        ..Default::default()
    }), (430.0, 52.0), (0.0, 60.0));
    title.transform.position = [Property::new(640.0), Property::new(360.0), Property::new(0.0)];
    title.markers.push(Marker { frame: 40.0, label: "文字そろう".into() });
    let mut flare = mk(&mut project, "レンズフレア", LayerKind::Adjustment, (0.0, 0.0), (0.0, 60.0));
    let mut e = effect(&mut project, EffectKind::LensFlare, &[(1, 38.0), (2, 1.1), (3, 110.0)]);
    e.params[0].prop = Property::animated(&[(0.0, 18.0), (60.0, 82.0)]);
    flare.effects.push(e);
    let mut grad = mk(&mut project, "4色グラデーション＋フラクタル", LayerKind::Solid {
        color: [0.1, 0.1, 0.3, 1.0], width: 1280, height: 720,
    }, (640.0, 360.0), (0.0, 60.0));
    grad.transform.position = [Property::new(640.0), Property::new(360.0), Property::new(0.0)];
    let e = effect(&mut project, EffectKind::FourColorGradient, &[
        (0, 0.45), (1, 0.1), (2, 0.75),   // TL magenta
        (3, 0.05), (4, 0.35), (5, 0.85),  // TR blue
        (6, 0.0), (7, 0.7), (8, 0.65),    // BR teal
        (9, 0.9), (10, 0.45), (11, 0.1),  // BL orange
        (12, 1.0),
    ]);
    grad.effects.push(e);
    let mut e = effect(&mut project, EffectKind::FractalNoise, &[(0, 160.0), (1, 1.1), (2, 0.0), (3, 4.0), (5, 0.35)]);
    e.params[4].prop = Property::animated(&[(0.0, 0.0), (60.0, 180.0)]);
    grad.effects.push(e);

    // Guide (never rendered) + shy (hidden in timeline) examples.
    let mut guide = mk(&mut project, "ガイド（書き出しに出ない）", LayerKind::Shape(ShapeData {
        shape: ShapeKind::Rect, width: 900.0, height: 500.0,
        fill: [1.0, 0.0, 0.0, 0.5], ..Default::default()
    }), (450.0, 250.0), (0.0, 180.0));
    guide.guide = true;
    guide.transform.position = [Property::new(640.0), Property::new(360.0), Property::new(0.0)];
    let mut shy = mk(&mut project, "シャイ（タイムラインで隠せる）", LayerKind::Null, (0.0, 0.0), (0.0, 180.0));
    shy.shy = true;

    layers.extend([title, flare, grad, turb, poster, light, camera, caster, wall, guide, shy]);
    if let Some(c) = project.comp_mut(comp_id) {
        c.layers = layers;
    }
    let path = dir.join("demo-v05.kasane");
    kasane_core::io::save_project(&project, &path).map_err(|e| MediaError::Io(e.to_string()))?;
    Ok((project, path))
}
