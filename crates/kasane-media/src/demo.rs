//! Demo project generator: a fast-cut collage scene in the spirit
//! of the target video (pattern background, huge typography with
//! stroke/shadow, cutout-style shapes, 2.5D camera move, RGB shift,
//! posterize, echo, audio beeps for beat markers).
//!
//! Assets are generated PNG/WAV files written next to the project,
//! so the demo opens in the GUI exactly like a user project.

use crate::audio::{write_wav, AudioData, SAMPLE_RATE};
use crate::provider::save_png;
use crate::MediaError;
use kasane_core::*;
use kasane_render::Frame;
use std::path::{Path, PathBuf};

fn disc(frame: &mut Frame, cx: f64, cy: f64, r: f64, color: [f32; 4]) {
    for y in 0..frame.height {
        for x in 0..frame.width {
            let dx = x as f64 - cx;
            let dy = y as f64 - cy;
            if dx * dx + dy * dy <= r * r {
                frame.set_pixel(x, y, color);
            }
        }
    }
}

fn rect(frame: &mut Frame, x0: u32, y0: u32, x1: u32, y1: u32, color: [f32; 4]) {
    for y in y0..y1.min(frame.height) {
        for x in x0..x1.min(frame.width) {
            frame.set_pixel(x, y, color);
        }
    }
}

/// Cutout-style character: head, hair, body on transparency.
fn character_png() -> Frame {
    let mut f = Frame::new(360, 520);
    // Body (jacket).
    rect(&mut f, 70, 330, 290, 520, [0.85, 0.15, 0.2, 1.0]);
    rect(&mut f, 150, 330, 210, 520, [1.0, 1.0, 1.0, 1.0]);
    // Head.
    disc(&mut f, 180.0, 190.0, 120.0, [0.98, 0.8, 0.66, 1.0]);
    // Hair cap.
    disc(&mut f, 180.0, 130.0, 122.0, [0.12, 0.1, 0.14, 1.0]);
    disc(&mut f, 180.0, 205.0, 108.0, [0.98, 0.8, 0.66, 1.0]);
    // Eyes / mouth.
    disc(&mut f, 135.0, 205.0, 13.0, [0.05, 0.05, 0.05, 1.0]);
    disc(&mut f, 225.0, 205.0, 13.0, [0.05, 0.05, 0.05, 1.0]);
    rect(&mut f, 155, 262, 205, 276, [0.7, 0.2, 0.25, 1.0]);
    f
}

/// Earth-like globe.
fn globe_png() -> Frame {
    let mut f = Frame::new(420, 420);
    disc(&mut f, 210.0, 210.0, 200.0, [0.1, 0.35, 0.85, 1.0]);
    disc(&mut f, 150.0, 150.0, 70.0, [0.15, 0.7, 0.3, 1.0]);
    disc(&mut f, 280.0, 260.0, 85.0, [0.15, 0.7, 0.3, 1.0]);
    disc(&mut f, 300.0, 120.0, 45.0, [0.2, 0.75, 0.35, 1.0]);
    disc(&mut f, 130.0, 300.0, 40.0, [0.2, 0.75, 0.35, 1.0]);
    f
}

/// Pattern tile (dot + ring) for the repeater background.
fn tile_png() -> Frame {
    let mut f = Frame::new(160, 160);
    disc(&mut f, 80.0, 80.0, 46.0, [1.0, 0.85, 0.1, 1.0]);
    disc(&mut f, 80.0, 80.0, 30.0, [0.9, 0.1, 0.45, 1.0]);
    disc(&mut f, 80.0, 80.0, 14.0, [1.0, 1.0, 1.0, 1.0]);
    f
}

fn beep_track() -> AudioData {
    // 3 seconds, a click/beep on every beat (every 15 frames at
    // 30fps = 0.5s) so waveform markers line up with the cuts.
    let seconds = 3.0;
    let frames = (SAMPLE_RATE as f64 * seconds) as usize;
    let mut samples = vec![0.0f32; frames * 2];
    for beat in 0..6 {
        let start = (beat as f64 * 0.5 * SAMPLE_RATE as f64) as usize;
        let freq = if beat % 2 == 0 { 880.0 } else { 660.0 };
        for i in 0..(SAMPLE_RATE as usize / 8) {
            let idx = start + i;
            if idx >= frames {
                break;
            }
            let t = i as f64 / SAMPLE_RATE as f64;
            let env = (-t * 18.0).exp();
            let v = (2.0 * std::f64::consts::PI * freq * t).sin() * env * 0.6;
            samples[idx * 2] += v as f32;
            samples[idx * 2 + 1] += v as f32;
        }
    }
    AudioData {
        sample_rate: SAMPLE_RATE,
        samples,
        source: None,
    }
}

fn layer(
    project: &mut Project,
    comp: &Composition,
    name: &str,
    kind: LayerKind,
    anchor: (f64, f64),
    pos: (f64, f64, f64),
) -> Layer {
    let mut l = Layer::new(project.alloc_id(), name.into(), kind, comp);
    l.transform.anchor = [
        Property::new(anchor.0),
        Property::new(anchor.1),
        Property::new(0.0),
    ];
    l.transform.position = [
        Property::new(pos.0),
        Property::new(pos.1),
        Property::new(pos.2),
    ];
    l
}

/// Build the demo project in `dir`; returns the project and the
/// .kasane path it was saved to.
pub fn build_demo(dir: &Path) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let char_path = dir.join("character.png");
    let globe_path = dir.join("globe.png");
    let tile_path = dir.join("tile.png");
    let audio_path = dir.join("beat.wav");
    save_png(&character_png(), &char_path)?;
    save_png(&globe_png(), &globe_path)?;
    save_png(&tile_png(), &tile_path)?;
    write_wav(&audio_path, &beep_track())?;

    let mut project = Project::new("Kasane デモ".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "コラージュOP風デモ".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = 30.0;
        comp.duration_frames = 90;
        comp.background = [0.08, 0.02, 0.18, 1.0];
        comp.motion_blur_enabled = true;
        comp.shutter_angle = 180.0;
        comp.motion_blur_samples = 4;
        comp.markers = (0..6)
            .map(|i| Marker {
                frame: i as f64 * 15.0,
                label: format!("ビート{}", i + 1),
            })
            .collect();
    }
    let comp = project.comp(comp_id).unwrap().clone();

    let mk_asset = |project: &mut Project,
                    name: &str,
                    path: &Path,
                    kind: AssetKind,
                    w: u32,
                    h: u32,
                    dur: f64|
     -> Id {
        let id = project.alloc_id();
        project.assets.push(Asset {
            id,
            name: name.into(),
            path: path.to_string_lossy().to_string(),
            kind,
            width: w,
            height: h,
            duration_sec: dur,
            fps: 0.0,
            has_audio: kind == AssetKind::Audio,
        });
        id
    };
    let char_asset = mk_asset(
        &mut project,
        "character.png",
        &char_path,
        AssetKind::Image,
        360,
        520,
        0.0,
    );
    let globe_asset = mk_asset(
        &mut project,
        "globe.png",
        &globe_path,
        AssetKind::Image,
        420,
        420,
        0.0,
    );
    let tile_asset = mk_asset(
        &mut project,
        "tile.png",
        &tile_path,
        AssetKind::Image,
        160,
        160,
        0.0,
    );
    let audio_asset = mk_asset(
        &mut project,
        "beat.wav",
        &audio_path,
        AssetKind::Audio,
        0,
        0,
        3.0,
    );

    let mut layers: Vec<Layer> = Vec::new();

    // --- Pattern background (repeater), deep in Z ---
    let mut bg = layer(
        &mut project,
        &comp,
        "パターン背景",
        LayerKind::Image { asset: tile_asset },
        (80.0, 80.0),
        (640.0, 360.0, 900.0),
    );
    bg.is_3d = true;
    bg.repeater.enabled = true;
    bg.repeater.count_x = 9;
    bg.repeater.count_y = 5;
    bg.repeater.spacing_x = 210.0;
    bg.repeater.spacing_y = 210.0;
    bg.repeater.rotation_step = 12.0;
    bg.transform.scale = [
        Property::new(190.0),
        Property::new(190.0),
        Property::new(100.0),
    ];
    let mut poster = Effect::new(project.alloc_id(), EffectKind::Posterize);
    poster.params[0].prop.value = 3.0;
    bg.effects.push(poster);
    let mut halftone = Effect::new(project.alloc_id(), EffectKind::Halftone);
    halftone.params[0].prop.value = 12.0;
    bg.effects.push(halftone);
    layers.push(bg);

    // --- Globe, mid Z, rotating ---
    let mut globe = layer(
        &mut project,
        &comp,
        "地球",
        LayerKind::Image { asset: globe_asset },
        (210.0, 210.0),
        (1060.0, 210.0, 350.0),
    );
    globe.is_3d = true;
    globe.transform.rotation[2] = Property::animated(&[(0.0, -12.0), (90.0, 28.0)]);
    let mut glow = Effect::new(project.alloc_id(), EffectKind::Glow);
    glow.params[0].prop.value = 30.0;
    glow.params[1].prop.value = 0.9;
    globe.effects.push(glow);
    layers.push(globe);

    // --- Character cutout, near Z, pops in on the beat ---
    let mut ch = layer(
        &mut project,
        &comp,
        "切り抜き人物",
        LayerKind::Image { asset: char_asset },
        (180.0, 260.0),
        (300.0, 430.0, -150.0),
    );
    ch.is_3d = true;
    ch.transform.position[1] =
        Property::animated(&[(0.0, 760.0), (12.0, 420.0), (75.0, 420.0), (90.0, 700.0)]);
    ch.transform.position[1].easy_ease(0);
    ch.transform.position[1].easy_ease(1);
    ch.transform.rotation[2] = Property::animated(&[(0.0, -6.0), (45.0, 4.0), (90.0, -6.0)]);
    let mut glitch = Effect::new(project.alloc_id(), EffectKind::Glitch);
    glitch.params[0].prop = Property::animated(&[
        (0.0, 0.9), (10.0, 0.0), (44.0, 0.0), (47.0, 0.8), (52.0, 0.0), (90.0, 0.4),
    ]);
    ch.effects.push(glitch);
    layers.push(ch);

    // --- Huge typography with stroke + shadow + RGB shift ---
    let mut title_data = TextData {
        text: "かさね".into(),
        size: 300.0,
        color: [1.0, 0.9, 0.1, 1.0],
        stroke_color: [0.05, 0.0, 0.2, 1.0],
        stroke_width: 18.0,
        shadow_color: [0.9, 0.1, 0.45, 0.85],
        shadow_offset: [14.0, 14.0],
        shadow_blur: 2.0,
        ..Default::default()
    };
    title_data.align = 1;
    let (tw, th) = crate::text::measure_text(&title_data);
    let mut title = layer(
        &mut project,
        &comp,
        "巨大タイトル",
        LayerKind::Text(title_data),
        (tw / 2.0, th / 2.0),
        (700.0, 330.0, 0.0),
    );
    title.is_3d = true;
    title.transform.scale[0] =
        Property::animated(&[(0.0, 40.0), (15.0, 108.0), (24.0, 100.0), (90.0, 100.0)]);
    title.transform.scale[1] = title.transform.scale[0].clone();
    title.transform.scale[0].easy_ease(1);
    title.transform.scale[1].easy_ease(1);
    let mut rgb = Effect::new(project.alloc_id(), EffectKind::RgbShift);
    rgb.params[0].prop = Property::animated(&[
        (0.0, 26.0),
        (20.0, 4.0),
        (45.0, 18.0),
        (60.0, 3.0),
        (90.0, 10.0),
    ]);
    title.effects.push(rgb);
    // Per-character text animator on the title.
    if let LayerKind::Text(data) = &mut title.kind {
        data.animator.enabled = true;
        data.animator.progress = Property::animated(&[(0.0, 0.0), (20.0, 100.0), (90.0, 100.0)]);
        data.animator.offset_y = 150.0;
        data.animator.scale_from = 160.0;
    }
    layers.push(title);

    // --- Subtitle strip, fast-cut segments ---
    for (i, (text, start, end)) in [
        ("2.5D カメラ", 0.0, 30.0),
        ("パターン＋エコー", 30.0, 60.0),
        ("音ハメ高速カット", 60.0, 90.0),
    ]
    .iter()
    .enumerate()
    {
        let data = TextData {
            text: text.to_string(),
            size: 84.0,
            color: [1.0, 1.0, 1.0, 1.0],
            stroke_color: [0.0, 0.0, 0.0, 1.0],
            stroke_width: 8.0,
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            shadow_offset: [5.0, 5.0],
            shadow_blur: 3.0,
            ..Default::default()
        };
        let (w, h) = crate::text::measure_text(&data);
        let mut l = layer(
            &mut project,
            &comp,
            &format!("字幕{}", i + 1),
            LayerKind::Text(data),
            (w / 2.0, h / 2.0),
            (640.0, 640.0, -80.0),
        );
        l.is_3d = true;
        l.in_frame = *start;
        l.out_frame = *end;
        l.transform.position[0] =
            Property::animated(&[(*start, 1500.0), (*start + 8.0, 640.0), (*end, 640.0)]);
        l.transform.position[0].easy_ease(1);
        layers.push(l);
    }

    // --- Echo dot sweeping across ---
    let mut dot = layer(
        &mut project,
        &comp,
        "エコーの星",
        LayerKind::Solid {
            color: [1.0, 0.95, 0.3, 1.0],
            width: 46,
            height: 46,
        },
        (23.0, 23.0),
        (80.0, 120.0, -60.0),
    );
    dot.is_3d = true;
    dot.transform.position[0] = Property::animated(&[(0.0, 80.0), (45.0, 1200.0), (90.0, 80.0)]);
    dot.transform.position[1] = Property::animated(&[(0.0, 140.0), (45.0, 560.0), (90.0, 140.0)]);
    dot.transform.rotation[2] = Property::animated(&[(0.0, 0.0), (90.0, 540.0)]);
    dot.echo.enabled = true;
    dot.echo.samples = 7;
    dot.echo.delay_frames = 2.0;
    dot.echo.decay = 0.65;
    let mut dot_glow = Effect::new(project.alloc_id(), EffectKind::Glow);
    dot_glow.params[1].prop.value = 1.2;
    dot.effects.push(dot_glow);
    layers.push(dot);

    // --- Shape star, foreground accent ---
    let mut star_data = ShapeData::default();
    star_data.shape = ShapeKind::Star;
    star_data.width = 300.0;
    star_data.height = 300.0;
    star_data.fill = [1.0, 0.85, 0.1, 1.0];
    star_data.stroke = [0.05, 0.0, 0.2, 1.0];
    star_data.stroke_width = 10.0;
    star_data.points = 5;
    let mut star = layer(
        &mut project,
        &comp,
        "シェイプ星",
        LayerKind::Shape(star_data),
        (160.0, 160.0),
        (1120.0, 560.0, -220.0),
    );
    star.is_3d = true;
    star.transform.rotation[2] = Property::animated(&[(0.0, 0.0), (90.0, 180.0)]);
    star.transform.scale[0] = Property::animated(&[(0.0, 60.0), (15.0, 110.0), (30.0, 85.0), (90.0, 85.0)]);
    star.transform.scale[1] = star.transform.scale[0].clone();
    layers.push(star);

    // --- Track matte: ellipse shape reveals the globe ---
    let mut matte_data = ShapeData::default();
    matte_data.shape = ShapeKind::Ellipse;
    matte_data.width = 460.0;
    matte_data.height = 460.0;
    matte_data.fill = [1.0, 1.0, 1.0, 1.0];
    let mut matte = layer(
        &mut project,
        &comp,
        "マット円",
        LayerKind::Shape(matte_data),
        (230.0, 230.0),
        (1060.0, 210.0, 350.0),
    );
    matte.is_3d = true;
    matte.visible = false;
    let matte_id = matte.id;
    layers.push(matte);
    // Globe uses the ellipse as its alpha track matte.
    for l in layers.iter_mut() {
        if l.name == "地球" {
            l.track_matte = Some(TrackMatte {
                layer: matte_id,
                mode: TrackMatteMode::Alpha,
                invert: false,
            });
        }
    }

    // --- Light for the 3D layers ---
    let mut light = layer(
        &mut project,
        &comp,
        "ライト",
        LayerKind::Light { intensity: 0.9, color: [1.0, 1.0, 1.0, 1.0] },
        (0.0, 0.0),
        (300.0, 120.0, -700.0),
    );
    light.is_3d = true;
    layers.push(light);

    // --- Adjustment layer: vignette + grain over everything below ---
    let mut adj = layer(
        &mut project,
        &comp,
        "調整レイヤー",
        LayerKind::Adjustment,
        (640.0, 360.0),
        (640.0, 360.0, 0.0),
    );
    let mut vignette = Effect::new(project.alloc_id(), EffectKind::Vignette);
    vignette.params[0].prop.value = 0.5;
    adj.effects.push(vignette);
    let mut grain = Effect::new(project.alloc_id(), EffectKind::FilmGrain);
    grain.params[0].prop.value = 0.07;
    adj.effects.push(grain);
    layers.push(adj);

    // --- Camera on a null rig (2.5D move + DoF) ---
    let mut rig = layer(
        &mut project,
        &comp,
        "カメラリグ",
        LayerKind::Null,
        (0.0, 0.0),
        (640.0, 360.0, 0.0),
    );
    rig.is_3d = true;
    rig.transform.position[0] = Property::animated(&[(0.0, 470.0), (45.0, 810.0), (90.0, 640.0)]);
    rig.transform.position[1] = Property::animated(&[(0.0, 420.0), (45.0, 300.0), (90.0, 360.0)]);
    let rig_id = rig.id;
    layers.push(rig);

    let zoom = zoom_for_focal(35.0, 1280.0);
    let mut cam = Layer::new(
        project.alloc_id(),
        "カメラ".into(),
        LayerKind::Camera,
        &comp,
    );
    cam.parent = Some(rig_id);
    cam.transform.position = [Property::new(0.0), Property::new(0.0), Property::new(-zoom)];
    cam.transform.anchor = [Property::new(0.0), Property::new(0.0), Property::new(0.0)];
    if let Some(c) = &mut cam.camera {
        c.focal_mm = Property::animated(&[(0.0, 28.0), (45.0, 42.0), (90.0, 35.0)]);
        c.use_target = false;
        c.dof_enabled = true;
        c.focus_distance = Property::new(zoom);
        c.dof_strength = Property::new(0.7);
    }
    layers.push(cam);

    // --- Audio ---
    let mut audio = Layer::new(
        project.alloc_id(),
        "ビート音声".into(),
        LayerKind::Audio { asset: audio_asset },
        &comp,
    );
    audio.out_frame = 90.0;
    layers.push(audio);

    // Layers were built bottom-first; comp stores top-first.
    layers.reverse();
    project.comp_mut(comp_id).unwrap().layers = layers;

    let project_path = dir.join("demo.kasane");
    kasane_core::io::save_project(&project, &project_path)
        .map_err(|e| MediaError::Io(e.to_string()))?;
    Ok((project, project_path))
}
