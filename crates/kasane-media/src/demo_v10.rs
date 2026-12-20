//! v0.10 demo: cloth fixes (self-collision, stretch limit,
//! boundary smoothing, comp-fps clock, array phase + distance
//! haze, per-pixel depth) on the v0.9 cloth scenes, three scenes after the
//! reference music-video shots (analysis: docs/CLOTH-v0.9.0.md).
//! Original procedural artwork only (no likenesses).
//!
//! 1. Frames 0-150: a woman in a red dress stands in dunes in
//!    front of a man in black; the wind rises (dress/hair
//!    flutter), foot pins release at frame 50 and she is blown
//!    away undulating like cloth, revealing the man.
//! 2. Frames 150-255: floating pose — body almost still in the
//!    sky, only hem and hair slowly undulate (weak wind +
//!    turbulence + cloth range limited to hem/hair bands via
//!    two stacked cloth effects is overkill; one effect with a
//!    soft range plus body pins).
//! 3. Frames 255-360: many figures tumbling/scattering in the
//!    sky (cloth layers with different seeds + rotation
//!    keyframes, plus one Array3d repeater layer).

use crate::demo_v08::{draw_woman, dune_background, man_plate};
use crate::tools::FfmpegTools;
use crate::MediaError;
use kasane_core::*;
use kasane_render::Frame;
use std::path::{Path, PathBuf};

fn woman_plate() -> Frame {
    let mut f = Frame::new(400, 460);
    draw_woman(&mut f, 200.0, 235.0, 0.0, 0.35);
    f
}

fn eased(pairs: &[(f64, f64)]) -> Property {
    let mut p = Property::animated(pairs);
    if !p.keyframes.is_empty() {
        p.easy_ease(0);
        let last = p.keyframes.len() - 1;
        p.easy_ease(last);
    }
    p
}

/// Cloth effect with the common settings filled in; caller
/// overrides wind/pins/range as needed. Param indices are the
/// Cloth param_defs order (see kasane-core model.rs).
fn cloth_effect(id: Id, seed: f64) -> Effect {
    let mut e = Effect::new(id, EffectKind::Cloth);
    e.params[3].prop = Property::new(1.15); // 乱流
    e.params[4].prop = Property::new(520.0); // 重力
    e.params[5].prop = Property::new(0.9); // 硬さ
    e.params[6].prop = Property::new(0.015); // 減衰
    e.params[7].prop = Property::new(0.85); // 質量
    e.params[11].prop = Property::new(26.0); // グリッド
    e.params[12].prop = Property::new(seed); // シード
    e.params[13].prop = Property::new(0.7); // 陰影
    e.params[17].prop = Property::new(520.0); // 余白
    e.params[18].prop = Property::new(1.3); // うねり
    e
}

pub fn build_demo_v10(
    dir: &Path,
    tools: &FfmpegTools,
) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let bg_path = dir.join("dune-bg.png");
    crate::provider::save_png(&dune_background(), &bg_path)?;
    let man_path = dir.join("man-plate.png");
    crate::provider::save_png(&man_plate(), &man_path)?;
    let woman_path = dir.join("woman-plate.png");
    crate::provider::save_png(&woman_plate(), &woman_path)?;

    let mut project = Project::new("Kasane v0.10 デモ".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "v0.10 布の制限修正（飛ぶ・浮遊・多人数飛散）".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = 30.0;
        comp.duration_frames = 360;
        comp.background = [0.82, 0.83, 0.80, 1.0];
        comp.motion_blur_enabled = true;
        comp.motion_blur_samples = 8;
        // Strong motion blur is the key to the blow-away
        // (Gemini analysis): 360-degree shutter.
        comp.shutter_angle = 360.0;
        comp.markers = vec![
            Marker { frame: 0.0, label: "1. 女性が立つ（足元ピン留め）".into() },
            Marker { frame: 50.0, label: "ピン解除・布のように飛ぶ".into() },
            Marker { frame: 150.0, label: "2. 浮遊うねり（裾と髪だけ）".into() },
            Marker { frame: 255.0, label: "3. 多人数飛散".into() },
            Marker { frame: 355.0, label: "終わり".into() },
        ];
    }
    let mut add_asset = |project: &mut Project, path: &Path| -> Result<Id, MediaError> {
        let info = crate::tools::probe_media(tools, path)?;
        let id = project.alloc_id();
        project.assets.push(Asset {
            id,
            name: path.file_name().unwrap().to_string_lossy().to_string(),
            path: path.to_string_lossy().to_string(),
            kind: info.kind,
            width: info.width,
            height: info.height,
            duration_sec: info.duration_sec,
            fps: info.fps,
            has_audio: info.has_audio,
        });
        Ok(id)
    };
    let bg_a = add_asset(&mut project, &bg_path)?;
    let man_a = add_asset(&mut project, &man_path)?;
    let woman_a = add_asset(&mut project, &woman_path)?;
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layers: Vec<Layer> = Vec::new();

    let caption = |project: &mut Project, text: &str, in_f: f64, out_f: f64| {
        let mut c = Layer::new(project.alloc_id(), "キャプション".into(),
            LayerKind::Text(TextData {
                text: text.into(),
                size: 26.0,
                color: [1.0, 1.0, 1.0, 1.0],
                stroke_width: 5.0,
                stroke_color: [0.10, 0.08, 0.05, 0.9],
                ..Default::default()
            }), &comp);
        c.transform.anchor = [Property::new(0.0), Property::new(14.0), Property::new(0.0)];
        c.transform.position = [Property::new(56.0), Property::new(44.0), Property::new(0.0)];
        c.in_frame = in_f;
        c.out_frame = out_f;
        c
    };
    layers.push(caption(&mut project,
        "Kasane v0.10.0 — 布シミュレーション（自己衝突・伸び制限）", 0.0, 150.0));
    layers.push(caption(&mut project,
        "浮遊うねり — 髪は顔にかからず裾だけゆっくり", 150.0, 255.0));
    layers.push(caption(&mut project,
        "多人数飛散 — 配列複製ごとに位相ずれ＋距離で霞む", 255.0, 360.0));

    // ---- Scene 3 figures (topmost, frames 255-360) ----
    // Six cloth figures with different seeds tumbling across
    // the sky, plus one Array3d repeater layer.
    let scatter: [(f64, f64, f64, f64, f64); 6] = [
        // (start x, start y, end x, end y, rotation total)
        (180.0, 180.0, 900.0, 90.0, -260.0),
        (420.0, 90.0, 1150.0, 260.0, 320.0),
        (80.0, 380.0, 760.0, 200.0, -180.0),
        (640.0, 140.0, 1250.0, 420.0, 240.0),
        (300.0, 520.0, 1020.0, 330.0, -340.0),
        (900.0, 80.0, 420.0, 300.0, 200.0),
    ];
    for (i, (x0, y0, x1, y1, rot)) in scatter.iter().enumerate() {
        let asset = if i % 2 == 0 { woman_a } else { man_a };
        let mut fig = Layer::new(project.alloc_id(),
            format!("飛散フィギュア{}", i + 1),
            LayerKind::Image { asset }, &comp);
        fig.in_frame = 255.0;
        fig.out_frame = 360.0;
        let (aw, ah) = if i % 2 == 0 { (200.0, 230.0) } else { (150.0, 220.0) };
        fig.transform.anchor = [Property::new(aw), Property::new(ah), Property::new(0.0)];
        fig.transform.position = [
            eased(&[(255.0, *x0), (360.0, *x1)]),
            eased(&[(255.0, *y0), (307.0, (y0 + y1) / 2.0 - 90.0), (360.0, *y1)]),
            Property::new(0.0),
        ];
        fig.transform.rotation = [
            Property::new(0.0),
            Property::new(0.0),
            eased(&[(255.0, 0.0), (360.0, *rot)]),
        ];
        let s = 52.0 + (i as f64) * 5.0;
        fig.transform.scale = [Property::new(s), Property::new(s), Property::new(100.0)];
        // Atmospheric perspective: smaller (farther) figures
        // get more haze.
        let mut fog = Effect::new(project.alloc_id(), EffectKind::AtmosphericFog);
        fog.params[0].prop = Property::new((0.55 - (s - 52.0) / 25.0 * 0.35).clamp(0.08, 0.55));
        fig.effects.push(fog);
        let mut cloth = cloth_effect(project.alloc_id(), 11.0 + i as f64 * 17.0);
        cloth.params[0].prop = Property::new(260.0);
        cloth.params[1].prop = Property::new(-120.0);
        cloth.params[2].prop = Property::new(420.0);
        cloth.params[3].prop = Property::new(1.6);
        cloth.params[4].prop = Property::new(70.0);
        // Torso pin keeps the figure coherent while tumbling.
        cloth.cloth_pins = vec![[0.5, 0.18], [0.5, 0.42], [0.5, 0.66]];
        cloth.params[5].prop = Property::new(0.96);
        cloth.params[11].prop = Property::new(18.0);
        fig.effects.push(cloth);
        layers.push(fig);
    }
    // Array3d repeater figure: copies recede in depth, each
    // rotated a step further, cloth phase shifted per copy
    // and haze linked to camera distance (v0.10).
    let mut array_fig = Layer::new(project.alloc_id(),
        "飛散フィギュア（3D配列リピーター）".into(),
        LayerKind::Image { asset: woman_a }, &comp);
    array_fig.in_frame = 255.0;
    array_fig.out_frame = 360.0;
    array_fig.is_3d = true;
    array_fig.transform.anchor = [Property::new(200.0), Property::new(230.0), Property::new(0.0)];
    array_fig.transform.position = [
        eased(&[(255.0, 240.0), (360.0, 880.0)]),
        eased(&[(255.0, 300.0), (360.0, 170.0)]),
        Property::new(0.0),
    ];
    array_fig.transform.scale = [Property::new(58.0), Property::new(58.0), Property::new(100.0)];
    array_fig.repeater.enabled = true;
    array_fig.repeater.mode = RepeaterMode::Array3d;
    array_fig.repeater.array_count = Property::new(4.0);
    array_fig.repeater.array_offset = [
        Property::new(150.0), Property::new(-46.0), Property::new(190.0),
    ];
    array_fig.repeater.array_rotation = [
        Property::new(0.0), Property::new(24.0), Property::new(-38.0),
    ];
    // v0.10: each copy undulates at a different cloth phase.
    array_fig.repeater.array_phase = Property::new(9.0);
    let mut fog = Effect::new(project.alloc_id(), EffectKind::AtmosphericFog);
    // v0.10 distance-linked haze: farther copies haze more.
    fog.params[0].prop = Property::new(0.04);
    fog.params[5].prop = Property::new(1.0); // 距離連動
    fog.params[6].prop = Property::new(900.0); // 基準距離
    fog.params[7].prop = Property::new(0.38); // 距離霞み
    array_fig.effects.push(fog);
    let mut cloth = cloth_effect(project.alloc_id(), 99.0);
    cloth.params[0].prop = Property::new(240.0);
    cloth.params[1].prop = Property::new(-110.0);
    cloth.params[4].prop = Property::new(70.0);
    cloth.cloth_pins = vec![[0.5, 0.18], [0.5, 0.42], [0.5, 0.66]];
        cloth.params[5].prop = Property::new(0.96);
    cloth.params[11].prop = Property::new(18.0);
    array_fig.effects.push(cloth);
    layers.push(array_fig);

    // ---- Scene 2: floating undulation (frames 150-255) ----
    // Body pinned at the torso, weak wind, cloth range limited
    // to the hem band; a second cloth effect limited to the
    // hair band. Slow bob + slight arch rotation.
    let mut float_woman = Layer::new(project.alloc_id(),
        "浮遊する女性（布・範囲指定）".into(),
        LayerKind::Image { asset: woman_a }, &comp);
    float_woman.in_frame = 150.0;
    float_woman.out_frame = 255.0;
    float_woman.transform.anchor = [Property::new(200.0), Property::new(230.0), Property::new(0.0)];
    float_woman.transform.position = [
        eased(&[(150.0, 620.0), (202.0, 648.0), (255.0, 620.0)]),
        eased(&[(150.0, 300.0), (202.0, 272.0), (255.0, 300.0)]),
        Property::new(0.0),
    ];
    float_woman.transform.rotation = [
        Property::new(0.0),
        Property::new(0.0),
        eased(&[(150.0, -16.0), (202.0, -24.0), (255.0, -16.0)]),
    ];
    float_woman.transform.scale = [Property::new(112.0), Property::new(112.0), Property::new(100.0)];
    // Two-band cloth: hair band + hem band move, torso stays.
    let mut cloth = cloth_effect(project.alloc_id(), 31.0);
    cloth.params[0].prop = eased(&[(0.0, 70.0), (52.0, 105.0), (105.0, 70.0)]);
    cloth.params[1].prop = Property::new(-70.0);
    cloth.params[2].prop = Property::new(220.0);
    cloth.params[3].prop = Property::new(0.65);
    cloth.params[4].prop = Property::new(120.0); // weak gravity: floating
    cloth.params[5].prop = Property::new(0.97);
    cloth.params[6].prop = Property::new(0.08);
    cloth.params[18].prop = Property::new(0.5); // slow undulation
    // v0.10: hair band narrowed to the hair itself (was 0.34,
    // which dragged the band across the face) and the face /
    // torso pinned, so hair flutters beside the face instead
    // of covering it.
    cloth.params[19].prop = Property::new(0.20); // hair band lower edge
    cloth.params[20].prop = Property::new(0.60); // hem band upper edge
    cloth.params[21].prop = Property::new(0.10); // range feather
    cloth.cloth_pins = vec![
        [0.5, 0.15], [0.43, 0.21], [0.57, 0.21],
        [0.5, 0.30], [0.5, 0.45],
    ];
    cloth.params[22].prop = Property::new(1.0); // two-band mode
    float_woman.effects.push(cloth);
    layers.push(float_woman);

    // ---- Scene 1: blown away (frames 0-150) ----
    let mut woman = Layer::new(project.alloc_id(),
        "女性プレート（布シミュレーション）".into(),
        LayerKind::Image { asset: woman_a }, &comp);
    woman.in_frame = 0.0;
    woman.out_frame = 150.0;
    woman.transform.anchor = [Property::new(200.0), Property::new(405.0), Property::new(0.0)];
    woman.transform.position = [
        eased(&[(0.0, 520.0), (50.0, 520.0), (100.0, 740.0), (150.0, 1060.0)]),
        eased(&[(0.0, 632.0), (50.0, 632.0), (100.0, 470.0), (150.0, 330.0)]),
        Property::new(0.0),
    ];
    woman.transform.rotation = [
        Property::new(0.0),
        Property::new(0.0),
        eased(&[(0.0, 0.0), (50.0, -4.0), (100.0, -26.0), (150.0, -42.0)]),
    ];
    let mut cloth = cloth_effect(project.alloc_id(), 7.0);
    cloth.params[0].prop = eased(&[(0.0, 300.0), (38.0, 750.0), (50.0, 900.0), (100.0, 620.0), (150.0, 480.0)]);
    cloth.params[1].prop = eased(&[(0.0, -40.0), (50.0, -300.0), (100.0, -420.0), (150.0, -300.0)]);
    cloth.params[2].prop = eased(&[(0.0, 120.0), (75.0, 650.0), (150.0, 200.0)]);
    cloth.params[9].prop = Property::new(50.0); // ピン解除フレーム
    cloth.params[3].prop = Property::new(0.55);
    cloth.params[5].prop = Property::new(0.97);
    cloth.params[6].prop = Property::new(0.05);
    // Foot pins (normalised plate coords).
    // Spine + foot pins hold her upright while the dress and
    // hair flutter; all release together at frame 50.
    cloth.cloth_pins = vec![
        [0.5, 0.14], [0.5, 0.30], [0.5, 0.46], [0.5, 0.62],
        [0.44, 0.76], [0.56, 0.76],
        [0.43, 0.885], [0.595, 0.867], [0.5, 0.9],
    ];
    woman.effects.push(cloth);
    layers.push(woman);

    // Man plate (scene 1), revealed as the woman is blown away.
    let mut man = Layer::new(project.alloc_id(), "男性プレート".into(),
        LayerKind::Image { asset: man_a }, &comp);
    man.in_frame = 0.0;
    man.out_frame = 150.0;
    man.transform.anchor = [Property::new(150.0), Property::new(425.0), Property::new(0.0)];
    man.transform.position = [
        eased(&[(0.0, 522.0), (150.0, 516.0)]),
        Property::new(632.0),
        Property::new(0.0),
    ];
    man.transform.scale = [
        eased(&[(0.0, 96.0), (150.0, 104.0)]),
        eased(&[(0.0, 96.0), (150.0, 104.0)]),
        Property::new(100.0),
    ];
    layers.push(man);

    // Background freeze plate (all scenes).
    let mut bg = Layer::new(project.alloc_id(), "背景プレート（砂丘）".into(),
        LayerKind::Image { asset: bg_a }, &comp);
    bg.transform.anchor = [Property::new(640.0), Property::new(360.0), Property::new(0.0)];
    bg.transform.position = [Property::new(640.0), Property::new(360.0), Property::new(0.0)];
    layers.push(bg);

    project.comp_mut(comp_id).unwrap().layers = layers;
    let path = dir.join("demo-v10.kasane");
    kasane_core::io::save_project(&project, &path)
        .map_err(|e| MediaError::Io(e.to_string()))?;
    Ok((project, path))
}
