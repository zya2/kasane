//! v0.3 feature demo: expressions, chroma key, extrude/metallic,
//! trim paths, particles, corner pin, mesh warp, radial repeater.
//! 1280x720, 30fps, 180 frames (3 scenes x 2s).

use crate::provider::save_png;
use crate::MediaError;
use kasane_core::*;
use kasane_render::Frame;
use std::path::{Path, PathBuf};

fn greenscreen_png() -> Frame {
    let mut f = Frame::filled(640, 480, [0.0, 1.0, 0.0, 1.0]);
    // Subject: red jacket + head, drawn over the green.
    for y in 300..480 {
        for x in 220..420 {
            f.set_pixel(x, y, [0.85, 0.15, 0.2, 1.0]);
        }
    }
    for y in 0..480u32 {
        for x in 0..640u32 {
            let dx = x as f64 - 320.0;
            let dy = y as f64 - 190.0;
            if dx * dx + dy * dy <= 110.0 * 110.0 {
                f.set_pixel(x, y, [0.98, 0.8, 0.66, 1.0]);
            }
            if dx * dx + (y as f64 - 120.0).powi(2) <= 112.0 * 112.0 && y < 190 {
                f.set_pixel(x, y, [0.12, 0.1, 0.14, 1.0]);
            }
        }
    }
    f
}

fn mk(
    project: &mut Project,
    comp: &Composition,
    name: &str,
    kind: LayerKind,
    anchor: (f64, f64),
    pos: (f64, f64),
    range: (f64, f64),
) -> Layer {
    let mut l = Layer::new(project.alloc_id(), name.into(), kind, comp);
    l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
    l.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(0.0)];
    l.in_frame = range.0;
    l.out_frame = range.1;
    l
}

fn effect(project: &mut Project, layer: &mut Layer, kind: EffectKind) {
    let id = project.alloc_id();
    layer.effects.push(Effect::new(id, kind));
}

pub fn build_demo_v03(dir: &Path) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let green_path = dir.join("greenscreen.png");
    save_png(&greenscreen_png(), &green_path)?;

    let mut project = Project::new("Kasane v0.3 デモ".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "v0.3新機能デモ".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = 30.0;
        comp.duration_frames = 180;
        comp.background = [0.04, 0.04, 0.10, 1.0];
    }
    let comp = project.comp(comp_id).unwrap().clone();
    let green_asset = project.alloc_id();
    project.assets.push(Asset {
        id: green_asset,
        name: "greenscreen.png".into(),
        path: green_path.to_string_lossy().into_owned(),
        kind: AssetKind::Image,
        width: 640,
        height: 480,
        duration_sec: 0.0,
        fps: 0.0,
        has_audio: false,
    });

    let mut layers: Vec<Layer> = Vec::new();

    // Scene 3 (120-180): radial stars + trim ring + mesh text.
    let mut star = ShapeData::default();
    star.shape = ShapeKind::Star;
    star.width = 90.0;
    star.height = 90.0;
    star.fill = [1.0, 0.8, 0.15, 1.0];
    let mut radial = mk(&mut project, &comp, "放射リピーター星", LayerKind::Shape(star), (45.0, 45.0), (640.0, 360.0), (120.0, 180.0));
    radial.repeater.enabled = true;
    radial.repeater.mode = RepeaterMode::Radial;
    radial.repeater.radial_count = 12;
    radial.repeater.radial_radius = 260.0;
    radial.transform.rotation[2].expression = Some("time * 30".into());
    layers.push(radial);

    let mut ring = ShapeData::default();
    ring.shape = ShapeKind::Ellipse;
    ring.width = 420.0;
    ring.height = 420.0;
    ring.fill = [1.0, 1.0, 1.0, 1.0];
    ring.stroke = [0.2, 0.9, 1.0, 1.0];
    ring.stroke_width = 18.0;
    ring.trim_end = Property::animated(&[(120.0, 0.0), (165.0, 100.0)]);
    ring.trim_end.keyframes[0].interp = Interpolation::Bezier;
    let ring_layer = mk(&mut project, &comp, "トリムパス円", LayerKind::Shape(ring), (219.0, 219.0), (640.0, 360.0), (120.0, 180.0));
    layers.push(ring_layer);

    let mut mesh_text = TextData::default();
    mesh_text.text = "メッシュ変形".into();
    mesh_text.size = 110.0;
    mesh_text.color = [1.0, 0.45, 0.75, 1.0];
    mesh_text.stroke_width = 6.0;
    let (tw, th) = crate::text::measure_text(&mesh_text);
    let mut mesh_layer = mk(&mut project, &comp, "メッシュ変形テキスト", LayerKind::Text(mesh_text), (tw / 2.0, th / 2.0), (640.0, 620.0), (120.0, 180.0));
    effect(&mut project, &mut mesh_layer, EffectKind::MeshWarp);
    if let Some(e) = mesh_layer.effects.last_mut() {
        e.params[9].prop = Property::animated(&[(120.0, 0.0), (150.0, 70.0), (180.0, 0.0)]);
    }
    layers.push(mesh_layer);

    // Scene 2 (60-120): chroma key over pattern + corner-pin sign.
    let mut sign_text = TextData::default();
    sign_text.text = "看板".into();
    sign_text.size = 150.0;
    sign_text.color = [1.0, 1.0, 1.0, 1.0];
    sign_text.stroke_width = 8.0;
    let (sw, sh) = crate::text::measure_text(&sign_text);
    let mut sign = mk(&mut project, &comp, "コーナーピン看板", LayerKind::Text(sign_text), (sw / 2.0, sh / 2.0), (980.0, 200.0), (60.0, 120.0));
    effect(&mut project, &mut sign, EffectKind::CornerPin);
    if let Some(e) = sign.effects.last_mut() {
        e.params[0].prop = Property::new(60.0);
        e.params[1].prop = Property::new(30.0);
        e.params[2].prop = Property::new(-30.0);
        e.params[5].prop = Property::new(-40.0);
    }
    layers.push(sign);

    let mut keyed = mk(&mut project, &comp, "クロマキー人物", LayerKind::Image { asset: green_asset }, (320.0, 240.0), (480.0, 380.0), (60.0, 120.0));
    keyed.transform.position[0].expression = Some("value + sin(time * 3) * 40".into());
    effect(&mut project, &mut keyed, EffectKind::ChromaKey);
    layers.push(keyed);

    let mut bg = mk(&mut project, &comp, "背景", LayerKind::Solid { color: [0.15, 0.1, 0.55, 1.0], width: 1280, height: 720 }, (640.0, 360.0), (640.0, 360.0), (60.0, 120.0));
    bg.repeater.enabled = false;
    layers.push(bg);

    // Scene 1 (0-60): extruded metallic title + wiggle + particles.
    let mut particles = ParticleData::default();
    particles.rate = 90.0;
    particles.color = [1.0, 0.75, 0.25, 1.0];
    particles.shape = 2;
    let particle_layer = mk(&mut project, &comp, "パーティクル", LayerKind::Particles(particles), (600.0, 600.0), (640.0, 620.0), (0.0, 60.0));
    layers.push(particle_layer);

    let mut title = TextData::default();
    title.text = "KASANE".into();
    title.size = 190.0;
    title.color = [0.95, 0.95, 1.0, 1.0];
    title.stroke_width = 4.0;
    title.stroke_color = [0.1, 0.1, 0.2, 1.0];
    let (tw, th) = crate::text::measure_text(&title);
    let mut title_layer = mk(&mut project, &comp, "押し出しタイトル", LayerKind::Text(title), (tw / 2.0, th / 2.0), (640.0, 320.0), (0.0, 60.0));
    title_layer.transform.position[1].expression = Some("wiggle(1.5, 18)".into());
    title_layer.transform.rotation[2].expression = Some("sin(time * 2) * 3".into());
    effect(&mut project, &mut title_layer, EffectKind::Extrude);
    layers.push(title_layer);

    let mut sub = TextData::default();
    sub.text = "エクスプレッション + 押し出し + パーティクル".into();
    sub.size = 44.0;
    sub.color = [0.6, 0.95, 1.0, 1.0];
    let (sw2, sh2) = crate::text::measure_text(&sub);
    let sub_layer = mk(&mut project, &comp, "字幕", LayerKind::Text(sub), (sw2 / 2.0, sh2 / 2.0), (640.0, 520.0), (0.0, 60.0));
    layers.push(sub_layer);

    project.comp_mut(comp_id).unwrap().layers = layers;
    let path = dir.join("demo-v03.kasane");
    kasane_core::io::save_project(&project, &path)
        .map_err(|e| MediaError::Io(e.to_string()))?;
    Ok((project, path))
}
