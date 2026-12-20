//! v0.8 demo: plate compositing in the style of a locked-off
//! music-video shot — a woman in a red dress stands in dunes, a
//! man in black is revealed behind her as she leaps away in slow
//! motion. Original procedural artwork only (no likenesses).
//!
//! Technique exercised (the AE-side workflow):
//! - background freeze plate (still image layer, back)
//! - man plate (transparent PNG) hidden behind the woman
//! - woman plate (green-screen video) with chroma key +
//!   roto-brush matte strokes (propagated keyframes) + an
//!   interpolated mask (rect -> ellipse-path -> polygon, vertex
//!   counts differ) + time remap at 0.5x with optical-flow
//!   slow-motion interpolation

use crate::tools::FfmpegTools;
use crate::MediaError;
use kasane_core::*;
use kasane_render::Frame;
use std::path::{Path, PathBuf};

type Rgba = [f32; 4];

fn blend(f: &mut Frame, x: i32, y: i32, c: Rgba) {
    if x < 0 || y < 0 || x >= f.width as i32 || y >= f.height as i32 || c[3] <= 0.0 {
        return;
    }
    let i = (y as usize * f.width as usize + x as usize) * 4;
    let a = c[3].clamp(0.0, 1.0);
    let da = f.px[i + 3];
    let out_a = a + da * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    for k in 0..3 {
        f.px[i + k] = (c[k] * a + f.px[i + k] * da * (1.0 - a)) / out_a;
    }
    f.px[i + 3] = out_a;
}

fn fill_poly(f: &mut Frame, pts: &[(f32, f32)], c: Rgba) {
    if pts.len() < 3 {
        return;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in pts {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    for y in y0.floor() as i32..y1.ceil() as i32 {
        for x in x0.floor() as i32..x1.ceil() as i32 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut inside = false;
            let mut j = pts.len() - 1;
            for i in 0..pts.len() {
                let (xi, yi) = pts[i];
                let (xj, yj) = pts[j];
                if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
                    inside = !inside;
                }
                j = i;
            }
            if inside {
                blend(f, x, y, c);
            }
        }
    }
}

fn fill_circle(f: &mut Frame, cx: f32, cy: f32, r: f32, c: Rgba) {
    for y in (cy - r - 1.0).floor() as i32..(cy + r + 1.0).ceil() as i32 {
        for x in (cx - r - 1.0).floor() as i32..(cx + r + 1.0).ceil() as i32 {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let cov = (r - d + 0.5).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend(f, x, y, [c[0], c[1], c[2], c[3] * cov]);
            }
        }
    }
}

fn thick_line(f: &mut Frame, a: (f32, f32), b: (f32, f32), w: f32, c: Rgba) {
    let x0 = a.0.min(b.0) - w;
    let x1 = a.0.max(b.0) + w;
    let y0 = a.1.min(b.1) - w;
    let y1 = a.1.max(b.1) + w;
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = (dx * dx + dy * dy).max(1e-6);
    for y in y0.floor() as i32..y1.ceil() as i32 {
        for x in x0.floor() as i32..x1.ceil() as i32 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let t = (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0);
            let d = ((px - (a.0 + dx * t)).powi(2) + (py - (a.1 + dy * t)).powi(2)).sqrt();
            let cov = (w / 2.0 - d + 0.5).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend(f, x, y, [c[0], c[1], c[2], c[3] * cov]);
            }
        }
    }
}

/// Deterministic pseudo-random for sand grain.
fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374761393) ^ (y as u32).wrapping_mul(668265263);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

pub(crate) fn dune_background() -> Frame {
    let mut f = Frame::new(1280, 720);
    for y in 0..720 {
        let v = y as f32 / 720.0;
        // Pale overcast sky.
        let sky = [0.82 - v * 0.10, 0.83 - v * 0.09, 0.80 - v * 0.06, 1.0];
        for x in 0..1280 {
            blend(&mut f, x, y, sky);
        }
    }
    // Dune ridges (back to front).
    let ridge = |f: &mut Frame, base: f32, amp: f32, phase: f32, c: Rgba| {
        let mut pts: Vec<(f32, f32)> = Vec::new();
        for x in (0..=1280).step_by(32) {
            let xf = x as f32;
            let y = base + (xf * 0.004 + phase).sin() * amp + (xf * 0.011 + phase * 2.0).sin() * amp * 0.4;
            pts.push((xf, y));
        }
        pts.push((1280.0, 720.0));
        pts.push((0.0, 720.0));
        fill_poly(f, &pts, c);
    };
    ridge(&mut f, 300.0, 46.0, 1.2, [0.72, 0.64, 0.50, 1.0]);
    ridge(&mut f, 400.0, 38.0, 4.0, [0.78, 0.69, 0.54, 1.0]);
    ridge(&mut f, 520.0, 30.0, 2.3, [0.84, 0.75, 0.59, 1.0]);
    // Sand grain + sparse grass tufts.
    for y in 300..720 {
        for x in 0..1280 {
            let n = hash(x, y);
            if n > 0.93 {
                blend(&mut f, x, y, [0.62, 0.53, 0.40, 0.35]);
            } else if n < 0.05 {
                blend(&mut f, x, y, [0.95, 0.88, 0.72, 0.30]);
            }
        }
    }
    for i in 0..90 {
        let gx = hash(i, 7) * 1280.0;
        let gy = 380.0 + hash(i, 13) * 320.0;
        for k in 0..5 {
            let lean = (hash(i, k) - 0.5) * 14.0;
            thick_line(&mut f, (gx, gy), (gx + lean, gy - 12.0 - hash(k, i) * 10.0), 1.6,
                [0.45, 0.42, 0.28, 0.8]);
        }
    }
    f
}

/// Woman silhouette in local coords (origin at body centre,
/// height ~360). `flare` widens the dress hem (wind).
pub(crate) fn draw_woman(f: &mut Frame, cx: f32, cy: f32, rot_deg: f32, flare: f32) {
    let (sin, cos) = rot_deg.to_radians().sin_cos();
    let tr = |x: f32, y: f32| (cx + x * cos - y * sin, cy + x * sin + y * cos);
    let skin = [0.93, 0.76, 0.64, 1.0];
    let dress = [0.55, 0.07, 0.12, 1.0];
    let dress_dark = [0.42, 0.05, 0.10, 1.0];
    let hair = [0.08, 0.07, 0.08, 1.0];
    // Legs + shoes.
    thick_line(f, tr(-16.0, 88.0), tr(-26.0, 168.0), 15.0, skin);
    thick_line(f, tr(16.0, 88.0), tr(34.0, 160.0), 15.0, skin);
    fill_circle(f, tr(-28.0, 172.0).0, tr(-28.0, 172.0).1, 10.0, hair);
    fill_circle(f, tr(38.0, 164.0).0, tr(38.0, 164.0).1, 10.0, hair);
    // Dress (trapezoid, hem flares with wind).
    let hem = 74.0 + flare * 46.0;
    fill_poly(f, &[
        tr(-36.0, -104.0), tr(36.0, -104.0),
        tr(hem, 96.0 + flare * 18.0), tr(-hem + flare * 30.0, 104.0),
    ], dress);
    fill_poly(f, &[
        tr(0.0, -104.0), tr(36.0, -104.0),
        tr(hem, 96.0 + flare * 18.0), tr(6.0, 100.0),
    ], dress_dark);
    // Arms.
    thick_line(f, tr(-34.0, -96.0), tr(-58.0 - flare * 26.0, -6.0), 14.0, dress);
    thick_line(f, tr(34.0, -96.0), tr(56.0 + flare * 18.0, -22.0 - flare * 30.0), 14.0, dress);
    fill_circle(f, tr(-60.0 - flare * 26.0, 0.0).0, tr(-60.0 - flare * 26.0, 0.0).1, 8.0, skin);
    // Head + bob hair.
    let head = tr(0.0, -140.0);
    fill_circle(f, head.0, head.1, 31.0, skin);
    fill_poly(f, &[
        tr(-36.0, -104.0), tr(-38.0, -158.0), tr(-16.0, -176.0),
        tr(20.0, -176.0), tr(38.0, -154.0), tr(34.0, -102.0),
        tr(18.0, -138.0), tr(-20.0, -136.0),
    ], hair);
}

/// Man silhouette, transparent PNG 300x440 (origin centre).
pub(crate) fn man_plate() -> Frame {
    let mut f = Frame::new(300, 440);
    let (cx, cy) = (150.0f32, 220.0f32);
    let skin = [0.90, 0.72, 0.60, 1.0];
    let coat = [0.07, 0.07, 0.09, 1.0];
    let coat_lit = [0.13, 0.13, 0.16, 1.0];
    thick_line(&mut f, (cx - 20.0, cy + 130.0), (cx - 24.0, cy + 205.0), 19.0, coat);
    thick_line(&mut f, (cx + 20.0, cy + 130.0), (cx + 26.0, cy + 205.0), 19.0, coat);
    fill_poly(&mut f, &[
        (cx - 54.0, cy - 112.0), (cx + 54.0, cy - 112.0),
        (cx + 68.0, cy + 150.0), (cx - 68.0, cy + 150.0),
    ], coat);
    fill_poly(&mut f, &[
        (cx, cy - 112.0), (cx + 54.0, cy - 112.0),
        (cx + 68.0, cy + 150.0), (cx + 8.0, cy + 150.0),
    ], coat_lit);
    thick_line(&mut f, (cx - 50.0, cy - 100.0), (cx - 66.0, cy + 30.0), 20.0, coat);
    thick_line(&mut f, (cx + 50.0, cy - 100.0), (cx + 64.0, cy + 24.0), 20.0, coat_lit);
    // White buttons.
    for i in 0..3 {
        fill_circle(&mut f, cx - 8.0, cy - 70.0 + i as f32 * 34.0, 4.0, [0.92, 0.92, 0.90, 1.0]);
        fill_circle(&mut f, cx + 12.0, cy - 70.0 + i as f32 * 34.0, 4.0, [0.92, 0.92, 0.90, 1.0]);
    }
    fill_circle(&mut f, cx, cy - 148.0, 32.0, skin);
    fill_poly(&mut f, &[
        (cx - 34.0, cy - 140.0), (cx - 30.0, cy - 180.0),
        (cx + 26.0, cy - 182.0), (cx + 34.0, cy - 138.0),
        (cx + 14.0, cy - 156.0), (cx - 18.0, cy - 154.0),
    ], [0.05, 0.05, 0.06, 1.0]);
    f
}

/// Woman centre over the 90-frame plate: stand, then leap right.
fn woman_centre(src_frame: f64) -> (f32, f32, f32, f32) {
    // (x, y, rotation deg, flare)
    if src_frame < 30.0 {
        let sway = (src_frame * 0.22).sin() as f32 * 3.0;
        (520.0 + sway, 428.0, sway * 0.4, 0.25)
    } else {
        let u = ((src_frame - 30.0) / 50.0).clamp(0.0, 1.0) as f32;
        let ease = u * u * (3.0 - 2.0 * u);
        let x = 520.0 + ease * 470.0;
        let y = 428.0 - (u * std::f32::consts::PI).sin() * 185.0;
        (x, y, -30.0 * ease, 0.25 + ease * 0.75)
    }
}

fn write_woman_plate(dir: &Path, tools: &FfmpegTools) -> Result<PathBuf, MediaError> {
    let frames_dir = dir.join("woman-plate-frames");
    std::fs::create_dir_all(&frames_dir).map_err(|e| MediaError::Io(e.to_string()))?;
    for i in 0..90 {
        let mut f = Frame::filled(1280, 720, [0.05, 0.72, 0.10, 1.0]);
        // Slight green variation so keying is not trivially flat.
        for y in 0..720 {
            for x in 0..1280 {
                let n = hash(x / 8, y / 8) * 0.05;
                blend(&mut f, x, y, [0.0, 0.55 + n, 0.05, 0.25]);
            }
        }
        let (cx, cy, rot, flare) = woman_centre(i as f64);
        draw_woman(&mut f, cx, cy, rot, flare);
        crate::provider::save_png(&f, &frames_dir.join(format!("f{i:03}.png")))?;
    }
    let out = dir.join("woman-plate.mp4");
    let status = std::process::Command::new(&tools.ffmpeg)
        .args(["-y", "-framerate", "30", "-i"])
        .arg(frames_dir.join("f%03d.png"))
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "16", "-preset", "veryfast"])
        .arg(&out)
        .status()
        .map_err(|e| MediaError::Io(e.to_string()))?;
    let _ = std::fs::remove_dir_all(&frames_dir);
    if !status.success() {
        return Err(MediaError::ExportFailed("woman plate encode failed".into()));
    }
    Ok(out)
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

pub fn build_demo_v08(
    dir: &Path,
    tools: &FfmpegTools,
) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let bg_path = dir.join("dune-bg.png");
    crate::provider::save_png(&dune_background(), &bg_path)?;
    let man_path = dir.join("man-plate.png");
    crate::provider::save_png(&man_plate(), &man_path)?;
    let woman_path = write_woman_plate(dir, tools)?;

    let mut project = Project::new("Kasane v0.8 デモ".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "v0.8 プレート合成（ロト＋スローモーション）".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = 30.0;
        comp.duration_frames = 180;
        comp.background = [0.82, 0.83, 0.80, 1.0];
        comp.motion_blur_enabled = true;
        comp.motion_blur_samples = 4;
        comp.markers = vec![
            Marker { frame: 0.0, label: "女性が立つ（男性は背後に隠れる）".into() },
            Marker { frame: 60.0, label: "跳び始める".into() },
            Marker { frame: 120.0, label: "男性が現れる".into() },
            Marker { frame: 175.0, label: "男性が残る".into() },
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

    // Caption.
    let mut caption = Layer::new(project.alloc_id(), "キャプション".into(),
        LayerKind::Text(TextData {
            text: "Kasane v0.8.0 — ロト / マスク補間 / オプティカルフロー".into(),
            size: 26.0,
            color: [1.0, 1.0, 1.0, 1.0],
            stroke_width: 5.0,
            stroke_color: [0.10, 0.08, 0.05, 0.9],
            ..Default::default()
        }), &comp);
    caption.transform.anchor = [Property::new(0.0), Property::new(14.0), Property::new(0.0)];
    caption.transform.position = [Property::new(56.0), Property::new(44.0), Property::new(0.0)];
    layers.push(caption);

    // Woman plate: chroma key + roto brush + interpolated mask +
    // 0.5x time remap with optical-flow slow motion.
    let mut woman = Layer::new(project.alloc_id(),
        "女性プレート（クロマキー＋ロト＋スローモーション）".into(),
        LayerKind::Video { asset: woman_a, include_audio: false }, &comp);
    woman.transform.anchor = [Property::new(640.0), Property::new(360.0), Property::new(0.0)];
    woman.transform.position = [Property::new(640.0), Property::new(360.0), Property::new(0.0)];
    woman.time_remap_enabled = true;
    woman.time_remap = Property::animated(&[(0.0, 0.0), (180.0, 89.0)]);
    woman.slowmo = SlowMoMode::OpticalFlow;
    let mut key = Effect::new(project.alloc_id(), EffectKind::ChromaKey);
    // Key colour = plate green (0.05, 0.72, 0.10).
    for (i, v) in [0.05, 0.72, 0.10, 0.42, 0.18, 0.7].iter().enumerate() {
        key.params[i].prop = Property::new(*v);
    }
    woman.effects.push(key);
    // Interpolated mask: rect (4 pts) -> path (6 pts) -> path
    // (8 pts); vertex counts differ, interpolation resamples.
    let mut mask = Mask {
        id: project.alloc_id(),
        name: "女性マスク（補間）".into(),
        mode: MaskMode::Add,
        shape: MaskShape::Rect { x: 420.0, y: 210.0, w: 210.0, h: 420.0 },
        feather: 7.0,
        expansion: 6.0,
        keyframes: Vec::new(),
        vertex_feathers: vec![4.0, 10.0, 14.0, 6.0],
        enabled: true,
    };
    mask.set_keyframe(0.0);
    mask.shape = MaskShape::Path {
        points: vec![
            ([640.0, 90.0], [0.0, 0.0], [0.0, 0.0]),
            ([790.0, 190.0], [0.0, 0.0], [0.0, 0.0]),
            ([810.0, 420.0], [0.0, 0.0], [0.0, 0.0]),
            ([700.0, 560.0], [0.0, 0.0], [0.0, 0.0]),
            ([560.0, 540.0], [0.0, 0.0], [0.0, 0.0]),
            ([540.0, 240.0], [0.0, 0.0], [0.0, 0.0]),
        ],
        closed: true,
    };
    mask.vertex_feathers = vec![5.0, 12.0, 16.0, 8.0, 6.0, 10.0];
    mask.feather = 9.0;
    mask.set_keyframe(90.0);
    mask.shape = MaskShape::Path {
        points: vec![
            ([900.0, 210.0], [0.0, 0.0], [0.0, 0.0]),
            ([1010.0, 250.0], [0.0, 0.0], [0.0, 0.0]),
            ([1080.0, 380.0], [0.0, 0.0], [0.0, 0.0]),
            ([1090.0, 540.0], [0.0, 0.0], [0.0, 0.0]),
            ([1000.0, 640.0], [0.0, 0.0], [0.0, 0.0]),
            ([900.0, 640.0], [0.0, 0.0], [0.0, 0.0]),
            ([850.0, 480.0], [0.0, 0.0], [0.0, 0.0]),
            ([850.0, 320.0], [0.0, 0.0], [0.0, 0.0]),
        ],
        closed: true,
    };
    mask.vertex_feathers = vec![6.0; 8];
    mask.feather = 7.0;
    mask.set_keyframe(180.0);
    mask.shape = MaskShape::Rect { x: 420.0, y: 210.0, w: 210.0, h: 420.0 };
    woman.masks.push(mask);
    // Roto brush strokes following the woman (propagated sets).
    woman.roto.enabled = true;
    for i in 0..=12 {
        let comp_frame = i as f64 * 15.0;
        let src = comp_frame * 89.0 / 180.0;
        let (cx, cy, _, _) = woman_centre(src);
        woman.roto.strokes.push(RotoStroke {
            frame: comp_frame,
            points: vec![
                [cx as f64, (cy - 150.0) as f64],
                [cx as f64, (cy - 40.0) as f64],
                [cx as f64, (cy + 70.0) as f64],
                [cx as f64, (cy + 160.0) as f64],
            ],
            radius: 105.0,
            erase: false,
            feather: 26.0,
        });
    }
    layers.push(woman);

    // Man plate, revealed as the woman leaps away. Slight push-in.
    let mut man = Layer::new(project.alloc_id(), "男性プレート".into(),
        LayerKind::Image { asset: man_a }, &comp);
    man.transform.anchor = [Property::new(150.0), Property::new(425.0), Property::new(0.0)];
    man.transform.position = [
        eased(&[(0.0, 522.0), (180.0, 516.0)]),
        Property::new(632.0),
        Property::new(0.0),
    ];
    man.transform.scale = [
        eased(&[(0.0, 96.0), (180.0, 104.0)]),
        eased(&[(0.0, 96.0), (180.0, 104.0)]),
        Property::new(100.0),
    ];
    layers.push(man);

    // Background freeze plate.
    let mut bg = Layer::new(project.alloc_id(), "背景プレート（砂丘）".into(),
        LayerKind::Image { asset: bg_a }, &comp);
    bg.transform.anchor = [Property::new(640.0), Property::new(360.0), Property::new(0.0)];
    bg.transform.position = [Property::new(640.0), Property::new(360.0), Property::new(0.0)];
    layers.push(bg);

    project.comp_mut(comp_id).unwrap().layers = layers;
    let path = dir.join("demo-v08.kasane");
    kasane_core::io::save_project(&project, &path)
        .map_err(|e| MediaError::Io(e.to_string()))?;
    Ok((project, path))
}
