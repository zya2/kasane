//! v0.11 demo: thickness for 2D images / video.
//!
//! 1. Frames 0-120: an opaque "photo" card (rectangular slab
//!    fast path) rotating — front picture, edge-stretch side
//!    walls, source back.
//! 2. Frames 120-240: an alpha cut-out rocket extruded along
//!    its silhouette, edge colours stretched down the sides.
//! 3. Frames 240-360: a playing video as a thick slab,
//!    rotating while the picture (and the stretched edge
//!    colours) keep moving.
//!
//! All artwork is procedural; no copyrighted material.

use crate::tools::FfmpegTools;
use crate::MediaError;
use kasane_core::*;
use kasane_render::Frame;
use std::io::Write;
use std::path::{Path, PathBuf};

type Rgba = [f32; 4];

fn blend(f: &mut Frame, x: u32, y: u32, c: Rgba) {
    if x >= f.width || y >= f.height {
        return;
    }
    let d = f.pixel(x, y);
    let a = c[3].clamp(0.0, 1.0);
    f.set_pixel(
        x,
        y,
        [
            c[0] * a + d[0] * (1.0 - a),
            c[1] * a + d[1] * (1.0 - a),
            c[2] * a + d[2] * (1.0 - a),
            a + d[3] * (1.0 - a),
        ],
    );
}

fn rect(f: &mut Frame, x0: f64, y0: f64, x1: f64, y1: f64, c: Rgba) {
    for y in y0.max(0.0) as u32..(y1.min(f.height as f64) as u32) {
        for x in x0.max(0.0) as u32..(x1.min(f.width as f64) as u32) {
            blend(f, x, y, c);
        }
    }
}

fn ellipse(f: &mut Frame, cx: f64, cy: f64, rx: f64, ry: f64, c: Rgba) {
    let (x0, x1) = ((cx - rx).max(0.0) as u32, ((cx + rx).min(f.width as f64)) as u32);
    let (y0, y1) = ((cy - ry).max(0.0) as u32, ((cy + ry).min(f.height as f64)) as u32);
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = (x as f64 + 0.5 - cx) / rx;
            let dy = (y as f64 + 0.5 - cy) / ry;
            if dx * dx + dy * dy <= 1.0 {
                blend(f, x, y, c);
            }
        }
    }
}

fn triangle(f: &mut Frame, p: [(f64, f64); 3], c: Rgba) {
    let x0 = p.iter().map(|q| q.0).fold(f64::MAX, f64::min).max(0.0) as u32;
    let x1 = p.iter().map(|q| q.0).fold(f64::MIN, f64::max).min(f.width as f64) as u32;
    let y0 = p.iter().map(|q| q.1).fold(f64::MAX, f64::min).max(0.0) as u32;
    let y1 = p.iter().map(|q| q.1).fold(f64::MIN, f64::max).min(f.height as f64) as u32;
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    if area.abs() < 1e-9 {
        return;
    }
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let w0 = ((p[1].0 - px) * (p[2].1 - py) - (p[2].0 - px) * (p[1].1 - py)) / area;
            let w1 = ((p[2].0 - px) * (p[0].1 - py) - (p[0].0 - px) * (p[2].1 - py)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                blend(f, x, y, c);
            }
        }
    }
}

/// Opaque landscape "photo" 720x480. Edge colours differ on
/// every side so the edge-stretch walls are easy to see.
fn photo_card() -> Frame {
    let (w, h) = (720u32, 480u32);
    let mut f = Frame::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = y as f64 / h as f64;
            // Sky (top) -> warm horizon -> sea (bottom).
            let c = if v < 0.55 {
                let k = v / 0.55;
                [
                    (0.16 + 0.75 * k) as f32,
                    (0.38 + 0.38 * k) as f32,
                    (0.85 - 0.35 * k) as f32,
                    1.0,
                ]
            } else {
                let k = (v - 0.55) / 0.45;
                [
                    (0.10 + 0.05 * k) as f32,
                    (0.45 - 0.20 * k) as f32,
                    (0.70 - 0.25 * k) as f32,
                    1.0,
                ]
            };
            f.set_pixel(x, y, c);
        }
    }
    // Sun + clouds.
    ellipse(&mut f, 545.0, 118.0, 58.0, 58.0, [1.0, 0.85, 0.35, 1.0]);
    ellipse(&mut f, 545.0, 118.0, 44.0, 44.0, [1.0, 0.95, 0.65, 1.0]);
    for (cx, cy, rx) in [(150.0, 88.0, 95.0), (215.0, 105.0, 70.0), (620.0, 205.0, 80.0)] {
        ellipse(&mut f, cx, cy, rx, 26.0, [1.0, 1.0, 1.0, 0.85]);
    }
    // Mountains.
    triangle(&mut f, [(0.0, 300.0), (190.0, 130.0), (380.0, 300.0)], [0.30, 0.28, 0.55, 1.0]);
    triangle(&mut f, [(150.0, 135.0), (190.0, 130.0), (232.0, 138.0)], [0.95, 0.96, 1.0, 1.0]);
    triangle(&mut f, [(300.0, 300.0), (500.0, 165.0), (720.0, 300.0)], [0.22, 0.35, 0.50, 1.0]);
    triangle(&mut f, [(468.0, 172.0), (500.0, 165.0), (534.0, 176.0)], [0.95, 0.96, 1.0, 1.0]);
    // Sea sparkle stripes.
    for i in 0..7 {
        let y = 318.0 + i as f64 * 22.0;
        let off = (i % 3) as f64 * 60.0;
        rect(&mut f, off, y, off + 300.0, y + 5.0, [0.75, 0.92, 1.0, 0.55]);
        rect(&mut f, 420.0 - off, y + 9.0, 720.0, y + 14.0, [0.75, 0.92, 1.0, 0.4]);
    }
    // Red gate silhouette on the left shore.
    let red = [0.82, 0.16, 0.12, 1.0];
    rect(&mut f, 58.0, 268.0, 72.0, 372.0, red);
    rect(&mut f, 128.0, 268.0, 142.0, 372.0, red);
    rect(&mut f, 40.0, 252.0, 160.0, 268.0, red);
    rect(&mut f, 52.0, 292.0, 148.0, 304.0, red);
    f
}

/// Alpha cut-out rocket 480x560.
fn rocket_cutout() -> Frame {
    let mut f = Frame::new(480, 560);
    // Flame.
    triangle(&mut f, [(205.0, 430.0), (275.0, 430.0), (240.0, 545.0)], [0.98, 0.55, 0.10, 1.0]);
    triangle(&mut f, [(220.0, 430.0), (260.0, 430.0), (240.0, 510.0)], [1.0, 0.85, 0.25, 1.0]);
    // Fins.
    triangle(&mut f, [(185.0, 300.0), (105.0, 445.0), (195.0, 445.0)], [0.85, 0.18, 0.16, 1.0]);
    triangle(&mut f, [(295.0, 300.0), (375.0, 445.0), (285.0, 445.0)], [0.85, 0.18, 0.16, 1.0]);
    // Body.
    ellipse(&mut f, 240.0, 255.0, 82.0, 205.0, [0.94, 0.95, 0.97, 1.0]);
    // Nose cone.
    triangle(&mut f, [(240.0, 28.0), (178.0, 165.0), (302.0, 165.0)], [0.85, 0.18, 0.16, 1.0]);
    ellipse(&mut f, 240.0, 165.0, 62.0, 16.0, [0.85, 0.18, 0.16, 1.0]);
    // Window.
    ellipse(&mut f, 240.0, 240.0, 42.0, 42.0, [0.20, 0.55, 0.85, 1.0]);
    ellipse(&mut f, 240.0, 240.0, 33.0, 33.0, [0.55, 0.85, 1.0, 1.0]);
    ellipse(&mut f, 228.0, 228.0, 12.0, 12.0, [1.0, 1.0, 1.0, 0.9]);
    // Belt + portholes.
    rect(&mut f, 162.0, 368.0, 318.0, 392.0, [0.98, 0.70, 0.12, 1.0]);
    for cx in [200.0, 240.0, 280.0] {
        ellipse(&mut f, cx, 330.0, 13.0, 13.0, [0.20, 0.55, 0.85, 1.0]);
    }
    // Stars beside the rocket (part of the cut-out).
    for (cx, cy, r) in [(70.0, 110.0, 20.0), (415.0, 85.0, 16.0), (400.0, 235.0, 13.0)] {
        triangle(&mut f, [(cx, cy - r), (cx - r * 0.35, cy + r * 0.4), (cx + r * 0.35, cy + r * 0.4)], [1.0, 0.82, 0.20, 1.0]);
        triangle(&mut f, [(cx, cy + r), (cx - r * 0.35, cy - r * 0.4), (cx + r * 0.35, cy - r * 0.4)], [1.0, 0.82, 0.20, 1.0]);
    }
    f
}

/// One frame of the demo video (640x360): moving stripes,
/// bouncing ball, progress bar. Edge colours change over
/// time, so the stretched side walls animate too.
fn video_frame(i: usize, total: usize) -> Frame {
    let (w, h) = (640u32, 360u32);
    let t = i as f64 / total as f64;
    let mut f = Frame::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = y as f64 / h as f64;
            f.set_pixel(
                x,
                y,
                [
                    (0.08 + 0.10 * v) as f32,
                    (0.10 + 0.25 * (1.0 - v)) as f32,
                    (0.35 + 0.30 * v) as f32,
                    1.0,
                ],
            );
        }
    }
    // Diagonal stripes scrolling sideways.
    for y in 0..h {
        for x in 0..w {
            let s = ((x as f64 + y as f64 * 0.6 + i as f64 * 7.0) % 128.0) / 128.0;
            if s < 0.22 {
                blend(&mut f, x, y, [0.95, 0.45, 0.15, 0.55]);
            }
        }
    }
    // Bouncing ball + shadow.
    let bx = 90.0 + 460.0 * t;
    let bounce = ((t * std::f64::consts::PI * 4.0).sin()).abs();
    let by = 285.0 - bounce * 185.0;
    ellipse(&mut f, bx, 318.0, 46.0 - bounce * 16.0, 9.0, [0.0, 0.0, 0.0, 0.45]);
    ellipse(&mut f, bx, by, 42.0, 42.0, [0.95, 0.80, 0.15, 1.0]);
    ellipse(&mut f, bx - 13.0, by - 13.0, 13.0, 13.0, [1.0, 1.0, 1.0, 0.85]);
    // Ring of dots rotating.
    for k in 0..12 {
        let a = t * std::f64::consts::TAU * 2.0 + k as f64 * std::f64::consts::TAU / 12.0;
        ellipse(
            &mut f,
            540.0 + a.cos() * 52.0,
            82.0 + a.sin() * 52.0,
            8.0,
            8.0,
            [0.40, 0.95, 0.85, 1.0],
        );
    }
    // Progress bar.
    rect(&mut f, 0.0, 342.0, w as f64, 360.0, [0.05, 0.05, 0.10, 1.0]);
    rect(&mut f, 0.0, 342.0, w as f64 * t, 360.0, [0.20, 0.90, 0.55, 1.0]);
    f
}

fn write_video_asset(dir: &Path, tools: &FfmpegTools) -> Result<PathBuf, MediaError> {
    let path = dir.join("clip.mp4");
    let total = 150usize; // 5 s at 30 fps
    let mut cmd = tools.ffmpeg_command();
    cmd.args([
        "-y", "-v", "error",
        "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "640x360", "-r", "30",
        "-i", "-",
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", "-preset", "veryfast",
    ])
    .arg(&path)
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
    let mut child = cmd.spawn().map_err(|e| MediaError::Io(e.to_string()))?;
    {
        let mut stdin = child.stdin.take().unwrap();
        for i in 0..total {
            stdin
                .write_all(&video_frame(i, total).to_rgba8())
                .map_err(|e| MediaError::Io(e.to_string()))?;
        }
    }
    let status = child.wait().map_err(|e| MediaError::Io(e.to_string()))?;
    if !status.success() {
        return Err(MediaError::ExportFailed("デモ動画の生成に失敗".into()));
    }
    Ok(path)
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

/// Card-finish extrusion settings shared by the three scenes.
fn card_extrusion(depth: f64, bevel: f64) -> ExtrusionData {
    let mut ex = ExtrusionData::default();
    ex.enabled = true;
    ex.depth = Property::new(depth);
    ex.bevel = Property::new(bevel);
    ex.bevel_segments = 2;
    ex.front_texture = true;
    ex.side_mode = ExtrudeSideMode::EdgeStretch;
    ex.back_mode = ExtrudeBackMode::Source;
    ex.front.metallic = 0.0;
    ex.front.roughness = 0.5;
    ex.side.metallic = 0.05;
    ex.side.roughness = 0.6;
    ex.bevel_material.color = [0.92, 0.92, 0.94, 1.0];
    ex.bevel_material.metallic = 0.1;
    ex.bevel_material.roughness = 0.4;
    ex.reflection = Property::new(0.55);
    ex.env_intensity = Property::new(0.85);
    ex
}

pub fn build_demo_v11(
    dir: &Path,
    tools: &FfmpegTools,
) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let photo_path = dir.join("photo-card.png");
    crate::provider::save_png(&photo_card(), &photo_path)?;
    let rocket_path = dir.join("rocket-cutout.png");
    crate::provider::save_png(&rocket_cutout(), &rocket_path)?;
    let clip_path = write_video_asset(dir, tools)?;

    let mut project = Project::new("Kasane v0.11 デモ".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "v0.11 画像・動画に厚み（写真カード／切り抜き／動画スラブ）".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = 30.0;
        comp.duration_frames = 360;
        comp.background = [0.07, 0.08, 0.12, 1.0];
        comp.markers = vec![
            Marker { frame: 0.0, label: "1. 写真カード（不透明スラブ）".into() },
            Marker { frame: 120.0, label: "2. 切り抜きロケット（輪郭押し出し）".into() },
            Marker { frame: 240.0, label: "3. 動画スラブ（再生しながら回転）".into() },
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
    let photo_a = add_asset(&mut project, &photo_path)?;
    let rocket_a = add_asset(&mut project, &rocket_path)?;
    let clip_a = add_asset(&mut project, &clip_path)?;
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layers: Vec<Layer> = Vec::new();

    let caption = |project: &mut Project, text: &str, in_f: f64, out_f: f64| {
        let mut c = Layer::new(project.alloc_id(), "キャプション".into(),
            LayerKind::Text(TextData {
                text: text.into(),
                size: 26.0,
                color: [1.0, 1.0, 1.0, 1.0],
                stroke_width: 5.0,
                stroke_color: [0.05, 0.05, 0.10, 0.9],
                ..Default::default()
            }), &comp);
        c.transform.anchor = [Property::new(0.0), Property::new(14.0), Property::new(0.0)];
        c.transform.position = [Property::new(56.0), Property::new(44.0), Property::new(0.0)];
        c.in_frame = in_f;
        c.out_frame = out_f;
        c
    };
    layers.push(caption(&mut project,
        "Kasane v0.11.0 — 写真に厚み（前面ソース映像・側面は縁引き伸ばし）", 0.0, 120.0));
    layers.push(caption(&mut project,
        "切り抜き画像も輪郭に沿って押し出し（側面は縁の色）", 120.0, 240.0));
    layers.push(caption(&mut project,
        "動画も厚いスラブに（再生しながら回転、側面の色も動く）", 240.0, 360.0));

    // Scene 1: photo card slab.
    let mut photo = Layer::new(project.alloc_id(), "写真カード（押し出し）".into(),
        LayerKind::Image { asset: photo_a }, &comp);
    photo.in_frame = 0.0;
    photo.out_frame = 120.0;
    photo.is_3d = true;
    photo.transform.anchor = [Property::new(360.0), Property::new(240.0), Property::new(0.0)];
    photo.transform.position = [
        Property::new(640.0),
        eased(&[(0.0, 348.0), (60.0, 318.0), (120.0, 348.0)]),
        Property::new(0.0),
    ];
    photo.transform.rotation = [
        eased(&[(0.0, 6.0), (60.0, -4.0), (120.0, 6.0)]),
        eased(&[(0.0, -42.0), (60.0, 0.0), (120.0, 42.0)]),
        Property::new(0.0),
    ];
    photo.extrusion = card_extrusion(76.0, 5.0);
    photo.material.casts_shadow = true;
    layers.push(photo);

    // Scene 2: alpha cut-out rocket.
    let mut rocket = Layer::new(project.alloc_id(), "切り抜きロケット（押し出し）".into(),
        LayerKind::Image { asset: rocket_a }, &comp);
    rocket.in_frame = 120.0;
    rocket.out_frame = 240.0;
    rocket.is_3d = true;
    rocket.transform.anchor = [Property::new(240.0), Property::new(280.0), Property::new(0.0)];
    rocket.transform.position = [
        Property::new(640.0),
        eased(&[(120.0, 352.0), (180.0, 320.0), (240.0, 352.0)]),
        Property::new(0.0),
    ];
    rocket.transform.rotation = [
        Property::new(4.0),
        eased(&[(120.0, -52.0), (180.0, 0.0), (240.0, 52.0)]),
        eased(&[(120.0, -5.0), (240.0, 5.0)]),
    ];
    rocket.extrusion = card_extrusion(76.0, 3.0);
    rocket.extrusion.detail = 3.0;
    rocket.material.casts_shadow = true;
    layers.push(rocket);

    // Scene 3: playing video slab.
    let mut video = Layer::new(project.alloc_id(), "動画スラブ（押し出し）".into(),
        LayerKind::Video { asset: clip_a, include_audio: false }, &comp);
    video.in_frame = 240.0;
    video.out_frame = 360.0;
    video.is_3d = true;
    video.transform.anchor = [Property::new(320.0), Property::new(180.0), Property::new(0.0)];
    video.transform.position = [Property::new(640.0), Property::new(345.0), Property::new(0.0)];
    video.transform.scale = [Property::new(118.0), Property::new(118.0), Property::new(100.0)];
    video.transform.rotation = [
        eased(&[(240.0, -5.0), (300.0, 5.0), (360.0, -5.0)]),
        eased(&[(240.0, 44.0), (300.0, 0.0), (360.0, -44.0)]),
        Property::new(0.0),
    ];
    video.extrusion = card_extrusion(68.0, 4.0);
    video.material.casts_shadow = true;
    layers.push(video);

    // Light + floor (shadow catcher) for all scenes.
    let mut light = Layer::new(project.alloc_id(), "ライト".into(),
        LayerKind::Light { intensity: 1.15, color: [1.0, 0.98, 0.94, 1.0] }, &comp);
    light.is_3d = true;
    light.transform.position = [Property::new(330.0), Property::new(90.0), Property::new(-420.0)];
    layers.push(light);

    let mut floor = Layer::new(project.alloc_id(), "床".into(),
        LayerKind::Solid { color: [0.17, 0.18, 0.25, 1.0], width: 2200, height: 1200 }, &comp);
    floor.is_3d = true;
    floor.transform.anchor = [Property::new(1100.0), Property::new(600.0), Property::new(0.0)];
    floor.transform.position = [Property::new(640.0), Property::new(790.0), Property::new(430.0)];
    floor.transform.rotation = [Property::new(80.0), Property::new(0.0), Property::new(0.0)];
    layers.push(floor);

    project.comp_mut(comp_id).unwrap().layers = layers;
    let path = dir.join("demo-v11.kasane");
    kasane_core::io::save_project(&project, &path)
        .map_err(|e| MediaError::Io(e.to_string()))?;
    Ok((project, path))
}
