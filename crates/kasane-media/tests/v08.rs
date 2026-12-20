//! v0.8.0: slow-motion frame interpolation (blend / optical
//! flow), plate translation estimation, freeze-frame plate
//! extraction.

use kasane_core::{Asset, AssetKind, Layer, LayerKind, Project, SlowMoMode};
use kasane_media::interp::{blend_frames, estimate_translation, flow_interpolate};
use kasane_media::MediaProvider;
use kasane_render::{Frame, SourceProvider};
use std::path::PathBuf;

fn solid(w: u32, h: u32, rgba: [f64; 4]) -> Frame {
    Frame::filled(w, h, rgba)
}

/// Deterministic per-pixel pseudo-random value in 0..1.
fn hash01(x: i64, y: i64) -> f64 {
    let mut z = (x as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (y as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) % 100_000) as f64 / 100_000.0
}

/// Textured dark background with a white rectangle whose left
/// edge is at `rect_x`.
fn rect_frame(w: u32, h: u32, rect_x: i64) -> Frame {
    let mut f = Frame::new(w, h);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let bg = 0.08 + 0.18 * hash01(x, y);
            let in_rect = x >= rect_x && x < rect_x + 40 && y >= 34 && y < 62;
            let v = if in_rect { 1.0 } else { bg } as f32;
            f.set_pixel(x as u32, y as u32, [v, v, v, 1.0]);
        }
    }
    f
}

#[test]
fn blend_midpoint_and_endpoints() {
    let a = solid(8, 4, [0.0, 0.2, 0.4, 0.0]);
    let b = solid(8, 4, [1.0, 0.6, 0.8, 1.0]);
    let mid = blend_frames(&a, &b, 0.25);
    let p = mid.pixel(3, 2);
    assert!((p[0] - 0.25).abs() < 1e-6, "{p:?}");
    assert!((p[1] - 0.3).abs() < 1e-6, "{p:?}");
    assert!((p[2] - 0.5).abs() < 1e-6, "{p:?}");
    assert!((p[3] - 0.25).abs() < 1e-6, "{p:?}");
    assert_eq!(blend_frames(&a, &b, 0.0).px, a.px);
    assert_eq!(blend_frames(&a, &b, 1.0).px, b.px);
    // Out-of-range u clamps.
    assert_eq!(blend_frames(&a, &b, -2.0).px, a.px);
    assert_eq!(blend_frames(&a, &b, 5.0).px, b.px);
}

#[test]
fn blend_scales_mismatched_b_to_a() {
    let a = solid(16, 8, [0.0, 0.0, 0.0, 1.0]);
    let b = solid(4, 2, [1.0, 1.0, 1.0, 1.0]);
    let mid = blend_frames(&a, &b, 0.5);
    assert_eq!((mid.width, mid.height), (16, 8));
    // Centre pixel (scaled() bilinear fades at the border).
    assert!((mid.pixel(8, 4)[0] - 0.5).abs() < 0.02);
}

#[test]
fn flow_moves_rectangle_to_intermediate_position() {
    // Rectangle moves +16px in x between a and b; at u=0.5 it
    // must sit halfway (left edge 30 -> 38 -> 46), not ghost
    // at both endpoint positions the way a blend would.
    let a = rect_frame(160, 96, 30);
    let b = rect_frame(160, 96, 46);
    let mid = flow_interpolate(&a, &b, 0.5);

    // Centre of the intermediate rectangle is solid white.
    let centre = mid.pixel(58, 48)[0];
    assert!(centre > 0.85, "intermediate centre {centre}");
    // Regions only covered at the endpoints are background
    // again (a blend would read ~0.55 there).
    let a_only = mid.pixel(33, 48)[0];
    let b_only = mid.pixel(83, 48)[0];
    assert!(a_only < 0.4, "a-only region {a_only}");
    assert!(b_only < 0.4, "b-only region {b_only}");

    // Centroid of bright pixels sits at the intermediate
    // rectangle centre x = 38 + 20 = 58.
    let (mut sx, mut n) = (0f64, 0f64);
    for y in 0..96u32 {
        for x in 0..160u32 {
            if mid.pixel(x, y)[0] > 0.7 {
                sx += x as f64;
                n += 1.0;
            }
        }
    }
    assert!(n > 500.0, "bright pixels {n}");
    let centroid = sx / n;
    assert!((centroid - 57.5).abs() < 3.0, "centroid x {centroid}");
}

#[test]
fn flow_endpoints_and_static_scene() {
    let a = rect_frame(96, 64, 20);
    let b = rect_frame(96, 64, 36);
    assert_eq!(flow_interpolate(&a, &b, 0.0).px, a.px);
    assert_eq!(flow_interpolate(&a, &b, 1.0).px, b.px);
    // Identical frames interpolate to themselves.
    let same = flow_interpolate(&a, &a, 0.5);
    let max_diff = same
        .px
        .iter()
        .zip(a.px.iter())
        .map(|(x, y)| (x - y).abs())
        .fold(0f32, f32::max);
    assert!(max_diff < 0.02, "static max diff {max_diff}");
}

/// Smooth analytic pattern, defined for any coordinates so a
/// shifted copy is exact even at the edges.
fn pattern(x: f64, y: f64) -> f64 {
    0.5 + 0.22 * (x * 0.11 + (y * 0.07).sin() * 2.0).sin()
        + 0.18 * (y * 0.13 + (x * 0.05).cos() * 1.5).cos()
        + 0.1 * ((x + y) * 0.031).sin()
}

fn pattern_frame(w: u32, h: u32, shift_x: f64, shift_y: f64) -> Frame {
    // Content of pattern() displaced by (shift_x, shift_y):
    // pixel (x, y) shows pattern(x - shift_x, y - shift_y).
    let mut f = Frame::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = pattern(x as f64 - shift_x, y as f64 - shift_y) as f32;
            f.set_pixel(x, y, [v, v, v, 1.0]);
        }
    }
    f
}

#[test]
fn estimate_translation_sign_and_magnitude() {
    let a = pattern_frame(200, 140, 0.0, 0.0);
    // b's content sits (+12, -7) from a's, so the offset to
    // add to b's placement to align it onto a is (-12, +7).
    let b = pattern_frame(200, 140, 12.0, -7.0);
    let (dx, dy, score) = estimate_translation(&a, &b);
    assert!((dx + 12.0).abs() < 0.75, "dx {dx}");
    assert!((dy - 7.0).abs() < 0.75, "dy {dy}");
    assert!(score > 0.9, "score {score}");

    // Opposite direction flips both signs.
    let b2 = pattern_frame(200, 140, -9.0, 5.0);
    let (dx, dy, score) = estimate_translation(&a, &b2);
    assert!((dx - 9.0).abs() < 0.75, "dx {dx}");
    assert!((dy + 5.0).abs() < 0.75, "dy {dy}");
    assert!(score > 0.9, "score {score}");
}

#[test]
fn estimate_translation_identical_and_flat() {
    let a = pattern_frame(160, 120, 0.0, 0.0);
    let (dx, dy, score) = estimate_translation(&a, &a);
    assert!(dx.abs() < 0.75 && dy.abs() < 0.75, "({dx}, {dy})");
    assert!(score > 0.99, "score {score}");

    // Flat frames: no observable shift, reported as zero.
    let flat_a = solid(160, 120, [0.4, 0.4, 0.4, 1.0]);
    let flat_b = solid(160, 120, [0.4, 0.4, 0.4, 1.0]);
    let (dx, dy, score) = estimate_translation(&flat_a, &flat_b);
    assert_eq!((dx, dy), (0.0, 0.0));
    assert!(score > 0.99, "score {score}");
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn freeze_frame_to_png_extracts_plate() {
    let Ok(tools) = kasane_media::find_tools() else {
        eprintln!("ffmpeg not found, skipping");
        return;
    };
    let dir = temp_dir("kasane-v08-freeze-test");
    let clip = dir.join("clip.mp4");
    let status = tools
        .ffmpeg_command()
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x90:rate=10:duration=1",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(status.success(), "test clip generation failed");

    // Nested output path: parent directories are created.
    let plate = dir.join("plates").join("bg.png");
    kasane_media::freeze_frame_to_png(&tools, &clip, 0.5, &plate).unwrap();
    assert!(plate.is_file());
    let frame = kasane_media::provider::decode_image(None, &plate).expect("plate decodes");
    assert_eq!((frame.width, frame.height), (160, 90));

    // A missing source is an error, not a panic or empty file.
    let missing = dir.join("nope.mp4");
    assert!(kasane_media::freeze_frame_to_png(&tools, &missing, 0.0, &dir.join("x.png")).is_err());
}

/// 720p optical-flow timing. Run explicitly:
/// `cargo test --release -p kasane-media --test v08 -- --ignored --nocapture`
#[test]
#[ignore]
fn flow_720p_timing() {
    let (w, h) = (1280u32, 720u32);
    let make = |rect_x: i64| {
        let mut f = Frame::new(w, h);
        for y in 0..h as i64 {
            for x in 0..w as i64 {
                let bg = 0.1 + 0.25 * hash01(x / 3, y / 3) + 0.1 * (x as f64 / w as f64);
                let in_rect = x >= rect_x && x < rect_x + 240 && y >= 240 && y < 480;
                let v = if in_rect { 0.95 } else { bg } as f32;
                f.set_pixel(x as u32, y as u32, [v, v * 0.9, v * 0.8, 1.0]);
            }
        }
        f
    };
    let a = make(400);
    let b = make(424); // +24px, the search-range edge
                       // Warm-up (thread pool / page faults), then measure.
    let _ = flow_interpolate(&a, &b, 0.5);
    let start = std::time::Instant::now();
    let mid = flow_interpolate(&a, &b, 0.5);
    let elapsed = start.elapsed();
    eprintln!("720p flow_interpolate: {elapsed:?}");
    assert!(mid.pixel(400 + 12 + 120, 360)[0] > 0.8);
    assert!(
        elapsed.as_millis() < 2000,
        "720p flow took {elapsed:?}, expected a few hundred ms"
    );
}

#[test]
fn provider_slowmo_interpolates_between_source_frames() {
    let Ok(tools) = kasane_media::find_tools() else {
        eprintln!("ffmpeg not found, skipping");
        return;
    };
    let dir = temp_dir("kasane-v08-slowmo-test");
    let clip = dir.join("bw.mp4");
    // 10fps: frames 0-1 black, frames 2-3 white.
    let status = tools
        .ffmpeg_command()
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=black:size=64x36:rate=10:duration=0.2",
            "-f",
            "lavfi",
            "-i",
            "color=white:size=64x36:rate=10:duration=0.2",
            "-filter_complex",
            "[0:v][1:v]concat=n=2:v=1:a=0",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(status.success(), "test clip generation failed");

    let mut project = Project::new("v08-slowmo".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.width = 64;
        comp.height = 36;
        comp.fps = 10.0;
        comp.duration_frames = 10;
    }
    let asset_id = project.alloc_id();
    project.assets.push(Asset {
        id: asset_id,
        name: "bw".into(),
        path: clip.to_string_lossy().to_string(),
        kind: AssetKind::Video,
        width: 64,
        height: 36,
        duration_sec: 0.4,
        fps: 10.0,
        has_audio: false,
    });
    let comp = project.comp(comp_id).unwrap().clone();
    let layer_id = project.alloc_id();
    let mut layer = Layer::new(
        layer_id,
        "bw".into(),
        LayerKind::Video {
            asset: asset_id,
            include_audio: false,
        },
        &comp,
    );
    let mut provider = MediaProvider::new(Some(tools));

    // Integral source frame: exact black in every mode.
    layer.slowmo = SlowMoMode::FrameBlend;
    let f = provider.layer_frame(&project, &comp, &layer, 1.0).unwrap();
    assert!(f.pixel(32, 18)[0] < 0.1, "frame 1 {:?}", f.pixel(32, 18));

    // Halfway between black frame 1 and white frame 2:
    // blend and flow both land near mid gray...
    let f = provider.layer_frame(&project, &comp, &layer, 1.5).unwrap();
    let v = f.pixel(32, 18)[0];
    assert!((0.35..0.65).contains(&v), "blend midpoint {v}");
    layer.slowmo = SlowMoMode::OpticalFlow;
    let f = provider.layer_frame(&project, &comp, &layer, 1.5).unwrap();
    let v = f.pixel(32, 18)[0];
    assert!((0.35..0.65).contains(&v), "flow midpoint {v}");

    // ...while Off rounds to the white frame, and switching
    // back to blend still serves the cached interpolation
    // (cache keys do not collide across modes).
    layer.slowmo = SlowMoMode::Off;
    let f = provider.layer_frame(&project, &comp, &layer, 1.5).unwrap();
    assert!(f.pixel(32, 18)[0] > 0.9, "off rounds {:?}", f.pixel(32, 18));
    layer.slowmo = SlowMoMode::FrameBlend;
    let f = provider.layer_frame(&project, &comp, &layer, 1.5).unwrap();
    let v = f.pixel(32, 18)[0];
    assert!((0.35..0.65).contains(&v), "blend again {v}");
}
