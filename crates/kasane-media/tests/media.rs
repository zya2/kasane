use kasane_core::*;
use kasane_media::*;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[test]
fn probe_json_parsing() {
    let json = r#"{"streams":[
        {"codec_type":"video","width":1920,"height":1080,"avg_frame_rate":"30000/1001","duration":"42.7"},
        {"codec_type":"audio","duration":"42.7"}],
        "format":{"duration":"42.7"}}"#;
    let info = kasane_media::tools::parse_probe_json(json).unwrap();
    assert_eq!(info.kind, AssetKind::Video);
    assert_eq!((info.width, info.height), (1920, 1080));
    assert!((info.fps - 29.97).abs() < 0.01);
    assert!(info.has_audio);
}

#[test]
fn japanese_text_rasterises_with_stroke_and_shadow() {
    let data = TextData {
        text: "かさね".into(),
        size: 120.0,
        color: [1.0, 0.9, 0.1, 1.0],
        stroke_color: [0.0, 0.0, 0.0, 1.0],
        stroke_width: 10.0,
        shadow_offset: [8.0, 8.0],
        shadow_blur: 3.0,
        ..Default::default()
    };
    let frame = kasane_media::text::rasterize_text(&data).expect("text frame");
    let opaque = frame.px.chunks_exact(4).filter(|c| c[3] > 0.5).count();
    assert!(opaque > 2000, "opaque pixels {opaque}");
    let (w, h) = kasane_media::text::measure_text(&data);
    assert!((w - frame.width as f64).abs() < 2.0);
    assert!((h - frame.height as f64).abs() < 2.0);
}

#[test]
fn waveform_peaks() {
    let audio = kasane_media::audio::AudioData {
        sample_rate: 48000,
        samples: vec![0.0, 0.0, 0.5, -0.5, 0.0, 0.0, 1.0, 1.0],
        source: None,
    };
    let peaks = audio.peaks(2);
    assert!((peaks[0] - 0.5).abs() < 1e-6);
    assert!((peaks[1] - 1.0).abs() < 1e-6);
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn demo_project_builds_and_renders() {
    let dir = temp_dir("kasane-demo-test");
    let (project, path) = kasane_media::demo::build_demo(&dir).unwrap();
    assert!(path.is_file());
    assert!(project.validate().is_empty(), "{:?}", project.validate());
    let comp_id = project.active_comp.unwrap();
    let tools = find_tools().ok();
    let mut provider = MediaProvider::new(tools);
    for t in [5.0, 45.0, 85.0] {
        let frame = kasane_render::render_frame(
            &project,
            comp_id,
            t,
            &mut provider,
            kasane_render::RenderOptions {
                scale: 0.5,
                motion_blur: Some(false),
            },
        )
        .unwrap();
        assert_eq!((frame.width, frame.height), (640, 360));
        // Not a blank frame: many distinct colours.
        let mut colours = std::collections::HashSet::new();
        for c in frame.px.chunks_exact(4) {
            colours.insert((
                (c[0] * 15.0) as u8,
                (c[1] * 15.0) as u8,
                (c[2] * 15.0) as u8,
            ));
        }
        assert!(colours.len() > 12, "frame {t}: {} colours", colours.len());
    }
}

#[test]
fn export_mp4_e2e_with_audio() {
    let Ok(tools) = find_tools() else {
        eprintln!("ffmpeg not found, skipping");
        return;
    };
    let dir = temp_dir("kasane-export-test");
    let (mut project, _path) = kasane_media::demo::build_demo(&dir).unwrap();
    let comp_id = project.active_comp.unwrap();
    // Shorten for the test: 12 frames at half size comp.
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.duration_frames = 12;
        comp.width = 640;
        comp.height = 360;
        comp.motion_blur_enabled = false;
    }
    let out = dir.join("out.mp4");
    let mut provider = MediaProvider::new(Some(tools.clone()));
    let cancel = Arc::new(AtomicBool::new(false));
    let mut last_progress = 0;
    export_mp4(
        &tools,
        &project,
        comp_id,
        &mut provider,
        &out,
        &ExportSettings::default(),
        &cancel,
        &mut |done, _total| last_progress = done,
    )
    .unwrap();
    assert_eq!(last_progress, 12);
    let info = probe_media(&tools, &out).unwrap();
    assert_eq!(info.kind, AssetKind::Video);
    assert_eq!((info.width, info.height), (640, 360));
    assert!(info.has_audio, "export should contain audio");
    assert!(
        (info.duration_sec - 0.4).abs() < 0.15,
        "duration {}",
        info.duration_sec
    );
}

#[test]
fn onset_detection_finds_beeps() {
    // 2s of silence with beeps at 0.5s and 1.5s.
    let sr = 48000u32;
    let mut samples = vec![0.0f32; sr as usize * 2 * 2];
    for start_sec in [0.5f64, 1.5] {
        let start = (start_sec * sr as f64) as usize;
        for i in 0..sr as usize / 8 {
            let t = i as f64 / sr as f64;
            let v = (2.0 * std::f64::consts::PI * 880.0 * t).sin() as f32 * (-t * 18.0).exp() as f32 * 0.6;
            samples[(start + i) * 2] = v;
            samples[(start + i) * 2 + 1] = v;
        }
    }
    let onsets = kasane_media::audio::detect_onsets(&samples, sr);
    assert_eq!(onsets.len(), 2, "onsets {onsets:?}");
    assert!((onsets[0] - 0.5).abs() < 0.05);
    assert!((onsets[1] - 1.5).abs() < 0.05);
}
