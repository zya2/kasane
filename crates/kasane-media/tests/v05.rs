//! v0.5.0 media tests: text animator fix, asset cache keys,
//! export formats/ranges, tracking/roto, proxies, collect files.

use kasane_core::*;
use kasane_media::export::ExportFormat;
use kasane_media::*;
use kasane_render::SourceProvider;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn asset(id: Id, name: &str, path: &Path, kind: AssetKind, w: u32, h: u32) -> Asset {
    Asset {
        id,
        name: name.into(),
        path: path.to_string_lossy().to_string(),
        kind,
        width: w,
        height: h,
        duration_sec: 3.0,
        fps: 10.0,
        has_audio: false,
    }
}

/// 160x90, 10fps, 30 frames, black background, centred red solid
/// covering the middle half.
fn solid_project() -> (Project, Id) {
    let mut project = Project::new("v05-test".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.width = 160;
        comp.height = 90;
        comp.fps = 10.0;
        comp.duration_frames = 30;
        comp.background = [0.0, 0.0, 0.0, 1.0];
    }
    let comp = project.comp(comp_id).unwrap().clone();
    let layer_id = project.alloc_id();
    let mut layer = Layer::new(
        layer_id,
        "red".into(),
        LayerKind::Solid {
            color: [1.0, 0.0, 0.0, 1.0],
            width: 80,
            height: 45,
        },
        &comp,
    );
    layer.transform.anchor = [Property::new(40.0), Property::new(22.5), Property::new(0.0)];
    project.comp_mut(comp_id).unwrap().layers.push(layer);
    (project, comp_id)
}

// ---------- text animator ----------

fn animated_data(text: &str) -> TextData {
    let mut data = TextData {
        text: text.into(),
        size: 60.0,
        color: [1.0, 1.0, 1.0, 1.0],
        ..Default::default()
    };
    data.animator.enabled = true;
    data.animator.offset_x = 0.0;
    data.animator.offset_y = 60.0;
    data.animator.opacity_from = 0.0;
    data.animator.scale_from = 50.0;
    data
}

#[test]
fn text_animator_progress_100_matches_normal() {
    // Alphanumeric + Japanese, multi-line, stroke + shadow.
    let mut data = animated_data("A1あB2\nx9かさねZ");
    data.stroke_width = 4.0;
    data.stroke_color = [0.0, 0.0, 0.0, 1.0];
    data.shadow_offset = [5.0, 5.0];
    data.shadow_blur = 2.0;
    let normal = kasane_media::text::rasterize_text(&data).unwrap();
    let animated = kasane_media::text::rasterize_animated_text(&data, 100.0).unwrap();
    assert_eq!(
        (animated.width, animated.height),
        (normal.width, normal.height)
    );
    assert_eq!(animated.px, normal.px, "progress=100 must be identical");
}

#[test]
fn text_animator_keeps_glyph_positions_mid_animation() {
    // Only opacity animates: every painted pixel must lie on the
    // normal rasterisation (same advances / line breaks), for
    // alphanumeric-mixed multi-line text.
    let mut data = animated_data("Ab12あい\nCd34うえ");
    data.animator.offset_y = 0.0;
    data.animator.scale_from = 100.0;
    // Keep unselected characters faintly visible so both lines
    // paint at progress 50.
    data.animator.opacity_from = 40.0;
    data.shadow_color = [0.0, 0.0, 0.0, 0.0];
    let normal = kasane_media::text::rasterize_text(&data).unwrap();
    let animated = kasane_media::text::rasterize_animated_text(&data, 50.0).unwrap();
    assert_eq!(
        (animated.width, animated.height),
        (normal.width, normal.height)
    );
    let mut painted = 0usize;
    let (mut top_half, mut bottom_half) = (0usize, 0usize);
    for y in 0..animated.height {
        for x in 0..animated.width {
            let a = animated.pixel(x, y)[3];
            if a > 0.05 {
                painted += 1;
                assert!(
                    normal.pixel(x, y)[3] > 0.01,
                    "animated pixel at ({x},{y}) outside normal glyphs"
                );
                if y < animated.height / 2 {
                    top_half += 1;
                } else {
                    bottom_half += 1;
                }
            }
        }
    }
    assert!(painted > 500, "painted {painted}");
    // Both lines present (multi-line support).
    assert!(
        top_half > 100 && bottom_half > 100,
        "{top_half}/{bottom_half}"
    );
}

#[test]
fn text_animator_offset_shifts_glyphs_without_clipping() {
    let mut data = animated_data("あA1");
    data.animator.opacity_from = 100.0;
    data.animator.scale_from = 100.0;
    data.animator.offset_y = 50.0;
    data.shadow_color = [0.0, 0.0, 0.0, 0.0];
    let normal = kasane_media::text::rasterize_text(&data).unwrap();
    let animated = kasane_media::text::rasterize_animated_text(&data, 0.0).unwrap();
    let top = |f: &kasane_render::Frame| {
        (0..f.height)
            .find(|y| (0..f.width).any(|x| f.pixel(x, *y)[3] > 0.5))
            .unwrap() as i64
    };
    assert_eq!(animated.height, normal.height + 50);
    assert!(
        (top(&animated) - top(&normal) - 50).abs() <= 2,
        "offset top {} vs normal {}",
        top(&animated),
        top(&normal)
    );
}

// ---------- asset cache keys (H-15) ----------

fn write_solid_png(path: &Path, w: u32, h: u32, rgba: [u8; 4]) {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba(rgba));
    img.save(path).unwrap();
}

#[test]
fn image_cache_follows_path_swap_and_file_replace() {
    let dir = temp_dir("kasane-v05-cache-test");
    let red = dir.join("red.png");
    let blue = dir.join("blue.png");
    write_solid_png(&red, 20, 20, [255, 0, 0, 255]);
    write_solid_png(&blue, 20, 20, [0, 0, 255, 255]);

    let (mut project, comp_id) = solid_project();
    let asset_id = project.alloc_id();
    project
        .assets
        .push(asset(asset_id, "img", &red, AssetKind::Image, 20, 20));
    let comp = project.comp(comp_id).unwrap().clone();
    let layer_id = project.alloc_id();
    let layer = Layer::new(
        layer_id,
        "img".into(),
        LayerKind::Image { asset: asset_id },
        &comp,
    );
    project.comp_mut(comp_id).unwrap().layers.push(layer);
    let comp = project.comp(comp_id).unwrap().clone();
    let layer = comp.layers.last().unwrap().clone();

    let mut provider = MediaProvider::new(None);
    let f = provider.layer_frame(&project, &comp, &layer, 0.0).unwrap();
    assert!(f.pixel(0, 0)[0] > 0.9, "red expected {:?}", f.pixel(0, 0));

    // Same asset id, different path: must not serve the old red.
    project.assets[0].path = blue.to_string_lossy().to_string();
    let f = provider.layer_frame(&project, &comp, &layer, 0.0).unwrap();
    assert!(f.pixel(0, 0)[2] > 0.9, "blue expected {:?}", f.pixel(0, 0));

    // Same path, replaced file (different size): must re-decode.
    write_solid_png(&blue, 24, 24, [0, 255, 0, 255]);
    let f = provider.layer_frame(&project, &comp, &layer, 0.0).unwrap();
    assert_eq!((f.width, f.height), (24, 24));
    assert!(f.pixel(0, 0)[1] > 0.9, "green expected {:?}", f.pixel(0, 0));
}

#[test]
fn video_cache_follows_path_swap() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v05-video-cache-test");
    let mut paths = Vec::new();
    for (name, color) in [("red.mp4", "red"), ("blue.mp4", "blue")] {
        let path = dir.join(name);
        let status = tools
            .ffmpeg_command()
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color={color}:size=64x36:rate=10:duration=1"),
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        paths.push(path);
    }
    let (mut project, comp_id) = solid_project();
    let asset_id = project.alloc_id();
    project.assets.push(asset(
        asset_id,
        "clip",
        &paths[0],
        AssetKind::Video,
        64,
        36,
    ));
    let comp = project.comp(comp_id).unwrap().clone();
    let layer_id = project.alloc_id();
    let layer = Layer::new(
        layer_id,
        "clip".into(),
        LayerKind::Video {
            asset: asset_id,
            include_audio: false,
        },
        &comp,
    );
    project.comp_mut(comp_id).unwrap().layers.push(layer);
    let comp = project.comp(comp_id).unwrap().clone();
    let layer = comp.layers.last().unwrap().clone();

    let mut provider = MediaProvider::new(Some(tools.clone()));
    let f = provider.layer_frame(&project, &comp, &layer, 0.0).unwrap();
    assert!(f.pixel(0, 0)[0] > 0.7, "red {:?}", f.pixel(0, 0));
    project.assets[0].path = paths[1].to_string_lossy().to_string();
    let f = provider.layer_frame(&project, &comp, &layer, 0.0).unwrap();
    assert!(f.pixel(0, 0)[2] > 0.7, "blue after swap {:?}", f.pixel(0, 0));
}

#[test]
fn audio_cache_follows_path_swap() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v05-audio-cache-test");
    let loud = dir.join("loud.wav");
    let silent = dir.join("silent.wav");
    let sr = kasane_media::audio::SAMPLE_RATE;
    let sine: Vec<f32> = (0..sr as usize)
        .flat_map(|i| {
            let v = (i as f64 / sr as f64 * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.8;
            [v, v]
        })
        .collect();
    kasane_media::audio::write_wav(
        &loud,
        &kasane_media::audio::AudioData {
            sample_rate: sr,
            samples: sine,
            source: None,
        },
    )
    .unwrap();
    kasane_media::audio::write_wav(
        &silent,
        &kasane_media::audio::AudioData {
            sample_rate: sr,
            samples: vec![0.0; sr as usize * 2],
            source: None,
        },
    )
    .unwrap();

    let (mut project, comp_id) = solid_project();
    let asset_id = project.alloc_id();
    project
        .assets
        .push(asset(asset_id, "tone", &loud, AssetKind::Audio, 0, 0));
    let comp = project.comp(comp_id).unwrap().clone();
    let layer_id = project.alloc_id();
    let layer = Layer::new(
        layer_id,
        "tone".into(),
        LayerKind::Audio { asset: asset_id },
        &comp,
    );
    project.comp_mut(comp_id).unwrap().layers.push(layer);
    let comp = project.comp(comp_id).unwrap().clone();

    let mut cache = std::collections::HashMap::new();
    let mix = kasane_media::audio::mix_comp_audio(&tools, &project, &comp, &mut cache).unwrap();
    let peak = mix.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.3, "loud peak {peak}");

    project.assets[0].path = silent.to_string_lossy().to_string();
    let mix = kasane_media::audio::mix_comp_audio(&tools, &project, &comp, &mut cache).unwrap();
    let peak = mix.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak < 0.01, "silent after swap, peak {peak}");
}

// ---------- export formats & ranges ----------

#[test]
fn export_format_labels_and_default() {
    assert_eq!(ExportFormat::default(), ExportFormat::Mp4);
    for format in ExportFormat::ALL {
        assert!(!format.label().is_empty());
    }
    assert_eq!(ExportSettings::default().format, ExportFormat::Mp4);
    assert_eq!(ExportSettings::default().frame_range, None);
    assert!(ExportFormat::PngSequence.is_sequence());
    assert!(ExportFormat::AlphaMov.preserves_alpha());
    assert!(!ExportFormat::Mp4.preserves_alpha());
}

#[test]
fn png_sequence_range_and_alpha() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v05-pngseq-test");
    let (project, comp_id) = solid_project();
    let out = dir.join("seq");
    let settings = ExportSettings {
        format: ExportFormat::AlphaPngSequence,
        frame_range: Some((5, 8)),
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let mut provider = MediaProvider::new(Some(tools.clone()));
    let mut last = (0, 0);
    let report = export_mp4(
        &tools,
        &project,
        comp_id,
        &mut provider,
        &out,
        &settings,
        &cancel,
        &mut |done, total| last = (done, total),
    )
    .unwrap();
    assert_eq!(report.encoder, "png");
    assert_eq!(last, (3, 3));
    for i in 0..3 {
        assert!(out.join(format!("frame_{i:05}.png")).is_file(), "frame {i}");
    }
    assert!(!out.join("frame_00003.png").exists());
    // Alpha: corner transparent, centre red opaque.
    let img = image::open(out.join("frame_00000.png")).unwrap().to_rgba8();
    assert_eq!(img.get_pixel(0, 0)[3], 0, "corner must be transparent");
    let centre = img.get_pixel(80, 45);
    assert!(centre[0] > 200 && centre[3] == 255, "centre {centre:?}");
}

#[test]
fn gif_and_alpha_mov_range_export() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v05-gif-mov-test");
    let (project, comp_id) = solid_project();
    let cancel = Arc::new(AtomicBool::new(false));

    // GIF: 10 frames at 10fps = 1s.
    let gif = dir.join("out.gif");
    let settings = ExportSettings {
        format: ExportFormat::Gif,
        frame_range: Some((0, 10)),
        ..Default::default()
    };
    let report = export_mp4_parallel(
        &tools,
        &project,
        comp_id,
        &gif,
        &settings,
        2,
        &cancel,
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(report.encoder, "gif");
    let bytes = std::fs::read(&gif).unwrap();
    assert!(bytes.len() > 100 && &bytes[..4] == b"GIF8", "gif header");
    let info = probe_media(&tools, &gif).unwrap();
    assert_eq!((info.width, info.height), (160, 90));
    assert!(
        (info.duration_sec - 1.0).abs() < 0.35,
        "gif dur {}",
        info.duration_sec
    );

    // AlphaMov: 5 frames, alpha preserved.
    let mov = dir.join("out.mov");
    let settings = ExportSettings {
        format: ExportFormat::AlphaMov,
        frame_range: Some((2, 7)),
        ..Default::default()
    };
    let report = export_mp4_parallel(
        &tools,
        &project,
        comp_id,
        &mov,
        &settings,
        2,
        &cancel,
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(report.encoder, "prores_ks");
    let info = probe_media(&tools, &mov).unwrap();
    assert_eq!((info.width, info.height), (160, 90));
    assert!(
        (info.duration_sec - 0.5).abs() < 0.2,
        "mov dur {}",
        info.duration_sec
    );
    let frame = kasane_media::provider::extract_video_frame_scaled(&tools, &mov, 0.0, 160, 90)
        .expect("mov frame");
    assert!(
        frame.pixel(0, 0)[3] < 0.1,
        "corner alpha {}",
        frame.pixel(0, 0)[3]
    );
    assert!(frame.pixel(80, 45)[0] > 0.8 && frame.pixel(80, 45)[3] > 0.9);
}

#[test]
fn mp4_range_cuts_audio() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v05-range-audio-test");
    let sr = kasane_media::audio::SAMPLE_RATE;
    let tone = dir.join("tone.wav");
    let sine: Vec<f32> = (0..sr as usize * 3)
        .flat_map(|i| {
            let v = (i as f64 / sr as f64 * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.5;
            [v, v]
        })
        .collect();
    kasane_media::audio::write_wav(
        &tone,
        &kasane_media::audio::AudioData {
            sample_rate: sr,
            samples: sine,
            source: None,
        },
    )
    .unwrap();
    let (mut project, comp_id) = solid_project();
    let asset_id = project.alloc_id();
    project
        .assets
        .push(asset(asset_id, "tone", &tone, AssetKind::Audio, 0, 0));
    let comp = project.comp(comp_id).unwrap().clone();
    let layer_id = project.alloc_id();
    let layer = Layer::new(
        layer_id,
        "tone".into(),
        LayerKind::Audio { asset: asset_id },
        &comp,
    );
    project.comp_mut(comp_id).unwrap().layers.push(layer);

    // Frames 10..20 at 10fps = 1 second of a 3-second comp.
    let out = dir.join("range.mp4");
    let settings = ExportSettings {
        encoder: Some("libx264".into()),
        frame_range: Some((10, 20)),
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    export_mp4_parallel(
        &tools,
        &project,
        comp_id,
        &out,
        &settings,
        2,
        &cancel,
        &mut |_, _| {},
    )
    .unwrap();
    let info = probe_media(&tools, &out).unwrap();
    assert!(info.has_audio);
    assert!(
        (info.duration_sec - 1.0).abs() < 0.25,
        "range duration {}",
        info.duration_sec
    );
}

#[test]
fn queue_honours_format_and_range_and_cancel_cleans_sequence() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v05-queue-test");
    let (project, comp_id) = solid_project();
    let jobs = vec![
        kasane_media::queue::ExportJob {
            project: project.clone(),
            comp_id,
            out_path: dir.join("seq"),
            settings: ExportSettings {
                format: ExportFormat::PngSequence,
                frame_range: Some((0, 4)),
                ..Default::default()
            },
            workers: 2,
        },
        kasane_media::queue::ExportJob {
            project: project.clone(),
            comp_id,
            out_path: dir.join("out.gif"),
            settings: ExportSettings {
                format: ExportFormat::Gif,
                frame_range: Some((0, 5)),
                ..Default::default()
            },
            workers: 2,
        },
    ];
    let cancel = Arc::new(AtomicBool::new(false));
    let outcomes = kasane_media::queue::run_export_queue(&tools, &jobs, &cancel, &mut |_| {});
    assert_eq!(outcomes[0].state, JobState::Done, "{:?}", outcomes[0].state);
    assert_eq!(outcomes[1].state, JobState::Done, "{:?}", outcomes[1].state);
    assert!(dir.join("seq/frame_00003.png").is_file());
    assert!(dir.join("out.gif").is_file());

    // Cancelled sequence export leaves no frame files behind.
    let cancel = Arc::new(AtomicBool::new(true));
    let out = dir.join("cancelled-seq");
    let settings = ExportSettings {
        format: ExportFormat::PngSequence,
        ..Default::default()
    };
    let result = export_mp4_parallel(
        &tools,
        &project,
        comp_id,
        &out,
        &settings,
        2,
        &cancel,
        &mut |_, _| {},
    );
    assert!(matches!(result, Err(MediaError::Cancelled)), "{result:?}");
    let leftovers = std::fs::read_dir(&out).map(|rd| rd.count()).unwrap_or(0);
    assert_eq!(leftovers, 0, "cancelled sequence must clean up");
}

// ---------- tracking / roto ----------

fn moving_box_video(tools: &FfmpegTools, path: &Path) {
    // White box with a black core moving right at 40px/s
    // (4px/frame at 10fps), generated as a PNG sequence because
    // drawbox position expressions are not evaluated per frame.
    let frames_dir = path.parent().unwrap().join("box-frames");
    std::fs::create_dir_all(&frames_dir).unwrap();
    for i in 0..20 {
        let mut img = image::RgbaImage::from_pixel(160, 90, image::Rgba([0, 0, 0, 255]));
        let bx = 10 + i * 4;
        for y in 30..54 {
            for x in bx..bx + 24 {
                img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        for y in 38..46 {
            for x in bx + 8..bx + 16 {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        img.save(frames_dir.join(format!("frame_{i:03}.png")))
            .unwrap();
    }
    let status = tools
        .ffmpeg_command()
        .args(["-y", "-v", "error", "-framerate", "10", "-i"])
        .arg(frames_dir.join("frame_%03d.png"))
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn track_point_follows_moving_box() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v05-track-test");
    let video = dir.join("box.mp4");
    moving_box_video(&tools, &video);
    // Box centre at t=0 is (22, 42); +4px/frame at 10fps.
    let track =
        kasane_media::tracking::track_point(&tools, &video, 0.0, 10.0, 15, (22.0, 42.0), 10, 12)
            .unwrap();
    assert_eq!(track.len(), 15);
    assert!(
        (track[0].0 - 22.0).abs() < 2.0 && (track[0].1 - 42.0).abs() < 2.0,
        "{:?}",
        track[0]
    );
    let last = track[14];
    assert!((last.0 - 78.0).abs() < 3.0, "last x {last:?}");
    assert!((last.1 - 42.0).abs() < 3.0, "last y {last:?}");
    assert!(track.iter().all(|p| p.2 > 0.6), "scores {track:?}");
}

#[test]
fn color_roto_polygon_outlines_region() {
    let mut frame = kasane_render::Frame::filled(100, 80, [0.0, 0.0, 1.0, 1.0]);
    for y in 15..55 {
        for x in 20..60 {
            frame.set_pixel(x, y, [1.0, 0.0, 0.0, 1.0]);
        }
    }
    let poly = kasane_media::tracking::color_roto_polygon(&frame, (40.0, 35.0), 0.1);
    assert!(
        poly.len() >= 4 && poly.len() <= 256,
        "points {}",
        poly.len()
    );
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in &poly {
        min_x = min_x.min(p.0);
        min_y = min_y.min(p.1);
        max_x = max_x.max(p.0);
        max_y = max_y.max(p.1);
    }
    assert!(
        (min_x - 20.0).abs() <= 2.0 && (max_x - 59.0).abs() <= 2.0,
        "x {min_x}..{max_x}"
    );
    assert!(
        (min_y - 15.0).abs() <= 2.0 && (max_y - 54.0).abs() <= 2.0,
        "y {min_y}..{max_y}"
    );
    // Shoelace area close to the 40x40 rect.
    let mut area = 0.0;
    for i in 0..poly.len() {
        let (x1, y1) = poly[i];
        let (x2, y2) = poly[(i + 1) % poly.len()];
        area += x1 * y2 - x2 * y1;
    }
    let area = area.abs() / 2.0;
    assert!(area > 1200.0 && area < 1800.0, "area {area}");
}

// ---------- proxy ----------

#[test]
fn proxy_generation_and_provider_use() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v05-proxy-test");
    let video = dir.join("big.mp4");
    let status = tools
        .ffmpeg_command()
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1280x720:rate=10:duration=1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&video)
        .status()
        .unwrap();
    assert!(status.success());

    assert!(!kasane_media::proxy::proxy_exists(&video));
    let video_asset = asset(7, "big", &video, AssetKind::Video, 1280, 720);
    let proxy = kasane_media::proxy::generate_proxy(&tools, &video_asset).unwrap();
    assert_eq!(proxy, kasane_media::proxy::proxy_path_for(&video));
    assert!(proxy.to_string_lossy().contains(".kasane-proxy"));
    assert!(kasane_media::proxy::proxy_exists(&video));
    let info = probe_media(&tools, &proxy).unwrap();
    assert_eq!((info.width, info.height), (960, 540), "long edge capped");

    // Provider with proxies on returns asset-sized frames.
    let (mut project, comp_id) = solid_project();
    let asset_id = project.alloc_id();
    project.assets.push(Asset {
        id: asset_id,
        ..video_asset.clone()
    });
    let comp = project.comp(comp_id).unwrap().clone();
    let layer_id = project.alloc_id();
    let layer = Layer::new(
        layer_id,
        "big".into(),
        LayerKind::Video {
            asset: asset_id,
            include_audio: false,
        },
        &comp,
    );
    project.comp_mut(comp_id).unwrap().layers.push(layer);
    let comp = project.comp(comp_id).unwrap().clone();
    let layer = comp.layers.last().unwrap().clone();
    let mut provider = MediaProvider::new(Some(tools.clone()));
    assert!(!provider.use_proxies);
    provider.use_proxies = true;
    let frame = provider.layer_frame(&project, &comp, &layer, 0.0).unwrap();
    assert_eq!((frame.width, frame.height), (1280, 720));
}

// ---------- collect files ----------

#[test]
fn collect_files_copies_and_rewrites_paths() {
    let dir = temp_dir("kasane-v05-collect-test");
    let a = dir.join("a");
    let b = dir.join("b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(a.join("clip.mp4"), b"from-a").unwrap();
    std::fs::write(b.join("clip.mp4"), b"from-b-longer").unwrap();
    std::fs::write(a.join("still.png"), b"png").unwrap();

    let mut project = Project::new("テスト/作品".into());
    let id1 = project.alloc_id();
    project.assets.push(asset(
        id1,
        "clip-a",
        &a.join("clip.mp4"),
        AssetKind::Video,
        16,
        16,
    ));
    let id2 = project.alloc_id();
    project.assets.push(asset(
        id2,
        "clip-b",
        &b.join("clip.mp4"),
        AssetKind::Video,
        16,
        16,
    ));
    let id3 = project.alloc_id();
    project.assets.push(asset(
        id3,
        "still",
        &a.join("still.png"),
        AssetKind::Image,
        16,
        16,
    ));
    let id4 = project.alloc_id();
    project.assets.push(asset(
        id4,
        "gone",
        &dir.join("nope.mp4"),
        AssetKind::Video,
        16,
        16,
    ));

    let dest = dir.join("collected");
    let report = kasane_media::collect::collect_files_report(&project, &dest).unwrap();
    assert_eq!(report.copied.len(), 3);
    assert_eq!(report.missing.len(), 1);
    assert!(report.missing[0].contains("gone"));
    assert_eq!(
        report.project_path.file_name().unwrap().to_string_lossy(),
        "テスト_作品.kasane"
    );
    // Name collision avoided, contents preserved.
    assert_eq!(
        std::fs::read(dest.join("assets/clip.mp4")).unwrap(),
        b"from-a"
    );
    assert_eq!(
        std::fs::read(dest.join("assets/clip_2.mp4")).unwrap(),
        b"from-b-longer"
    );
    // Saved project: relative paths, loadable, copied assets exist.
    let text = std::fs::read_to_string(&report.project_path).unwrap();
    assert!(text.contains("assets/clip.mp4"), "relative path in file");
    let loaded = kasane_core::io::load_project(&report.project_path).unwrap();
    for name in ["clip-a", "clip-b", "still"] {
        let a = loaded.assets.iter().find(|a| a.name == name).unwrap();
        assert!(Path::new(&a.path).is_file(), "{name}: {}", a.path);
    }
    // Missing asset keeps its original path.
    let gone = loaded.assets.iter().find(|a| a.name == "gone").unwrap();
    assert!(gone.path.contains("nope.mp4"));
}
