//! v0.4: deliver presets/encoders/queue + footage preview.

use kasane_core::*;
use kasane_media::deliver::*;
use kasane_media::footage::*;
use kasane_media::queue::*;
use kasane_media::*;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn set(names: &[&str]) -> HashSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

#[test]
fn pick_encoder_preference_and_override() {
    let all = set(&["h264_qsv", "h264_nvenc", "libx264"]);
    assert_eq!(pick_encoder(&all, None).as_deref(), Some("h264_qsv"));
    assert_eq!(
        pick_encoder(&set(&["h264_nvenc", "libx264"]), None).as_deref(),
        Some("h264_nvenc")
    );
    assert_eq!(pick_encoder(&set(&["libx264"]), None).as_deref(), Some("libx264"));
    // Explicit request wins when available...
    assert_eq!(pick_encoder(&all, Some("libx264")).as_deref(), Some("libx264"));
    // ...and falls back to auto when it is not.
    assert_eq!(
        pick_encoder(&set(&["libx264"]), Some("h264_qsv")).as_deref(),
        Some("libx264")
    );
    assert_eq!(pick_encoder(&set(&[]), None), None);
}

#[test]
fn parse_encoders_and_quality_args_match_kirihari() {
    let text = "Encoders:\n V..... = Video\n ------\n V....D libx264  libx264 H.264\n V..... h264_qsv  QSV\n A..... aac  AAC\n";
    let names = parse_encoders(text);
    assert!(names.contains("libx264") && names.contains("h264_qsv") && names.contains("aac"));
    assert_eq!(encoder_args("libx264", 18, "medium"), vec!["-preset", "medium", "-crf", "18"]);
    assert_eq!(encoder_args("h264_nvenc", 18, "medium"), vec!["-preset", "p5", "-cq", "19"]);
    assert_eq!(encoder_args("h264_qsv", 18, "medium"), vec!["-global_quality", "20"]);
}

#[test]
fn fallback_decision() {
    let all = set(&["h264_qsv", "libx264"]);
    assert!(should_retry_cpu("h264_qsv", &all, false));
    assert!(should_retry_cpu("h264_nvenc", &all, false));
    assert!(!should_retry_cpu("libx264", &all, false));
    assert!(!should_retry_cpu("h264_qsv", &all, true)); // cancelled: never
    assert!(!should_retry_cpu("h264_qsv", &set(&["h264_qsv"]), false));
}

#[test]
fn presets_match_kirihari() {
    assert_eq!(DeliverPreset::Youtube1080.resolution(), Some((1920, 1080)));
    assert_eq!(DeliverPreset::Youtube4k.resolution(), Some((3840, 2160)));
    assert_eq!(DeliverPreset::Vertical.resolution(), Some((1080, 1920)));
    assert_eq!(DeliverPreset::HighQuality.resolution(), None);
    assert_eq!(DeliverPreset::Youtube1080.audio_kbps(), 192);
    assert_eq!(DeliverPreset::HighQuality.audio_kbps(), 320);
    assert_eq!(DeliverPreset::HighQuality.encoder(), Some("libx264"));
    assert_eq!(DeliverPreset::Vertical.encoder(), None);
    // Settings: preset resolution is job-only, HQ forces libx264.
    let s = ExportSettings::for_preset(DeliverPreset::Vertical, None, true);
    assert_eq!(s.target_resolution, Some((1080, 1920)));
    assert_eq!(s.audio_bitrate_kbps, 192);
    assert!(s.loudnorm);
    let s = ExportSettings::for_preset(DeliverPreset::HighQuality, None, false);
    assert_eq!(s.encoder.as_deref(), Some("libx264"));
    assert_eq!(s.target_resolution, None);
    // Explicit ComboBox choice beats the preset force.
    let s = ExportSettings::for_preset(
        DeliverPreset::HighQuality,
        Some("h264_qsv".into()),
        false,
    );
    assert_eq!(s.encoder.as_deref(), Some("h264_qsv"));
}

#[test]
fn scale_filter_cover_crop() {
    // Same size: no-op. No target: even pad only.
    assert_eq!(scale_filter(1920, 1080, Some((1920, 1080))), "null");
    assert_eq!(scale_filter(1279, 719, None), "pad=ceil(iw/2)*2:ceil(ih/2)*2");
    // Same aspect: plain scale.
    assert_eq!(
        scale_filter(1280, 720, Some((1920, 1080))),
        "scale=1920:1080:flags=lanczos"
    );
    // Vertical from 16:9: cover (3414x1920) then centre-crop.
    let (sw, sh) = cover_dimensions(1280, 720, 1080, 1920);
    assert!(sw >= 1080 && sh == 1920 && sw % 2 == 0, "{sw}x{sh}");
    assert_eq!(
        scale_filter(1280, 720, Some((1080, 1920))),
        format!("scale={sw}:{sh}:flags=lanczos,crop=1080:1920")
    );
    // 4K upscale keeps aspect.
    assert_eq!(cover_dimensions(1920, 1080, 3840, 2160), (3840, 2160));
}

#[test]
fn queue_runs_sequentially_failure_continues() {
    let cancel = AtomicBool::new(false);
    let mut order = Vec::new();
    let mut events = Vec::new();
    let states = run_queue(
        &["a", "b", "c"],
        &cancel,
        &mut |job, _c, progress| {
            order.push(*job);
            progress(0.5);
            if *job == "b" {
                Err("boom".to_string())
            } else {
                Ok(())
            }
        },
        &mut |e| events.push(e),
    );
    assert_eq!(order, vec!["a", "b", "c"]);
    assert_eq!(
        states,
        vec![
            JobState::Done,
            JobState::Failed("boom".into()),
            JobState::Done
        ]
    );
    assert_eq!(events.first(), Some(&QueueEvent::Started { index: 0 }));
    assert!(events.contains(&QueueEvent::Progress { index: 1, fraction: 0.5 }));
}

#[test]
fn queue_cancel_skips_rest() {
    let cancel = AtomicBool::new(false);
    let mut started = Vec::new();
    let states = run_queue(
        &[1, 2, 3],
        &cancel,
        &mut |job, cancel, _p| {
            started.push(*job);
            cancel.store(true, Ordering::Relaxed);
            Err("cancelled".to_string())
        },
        &mut |_| {},
    );
    assert_eq!(started, vec![1]);
    assert_eq!(
        states,
        vec![JobState::Cancelled, JobState::Cancelled, JobState::Cancelled]
    );
}

#[test]
fn footage_helpers() {
    assert_eq!(fit_dimensions(1920, 1080, 232, 130), (231, 130));
    assert_eq!(fit_dimensions(100, 50, 232, 130), (100, 50)); // no upscale
    assert_eq!(fit_dimensions(0, 0, 232, 130), (232, 130));
    assert!((thumbnail_time(10.0) - 1.0).abs() < 1e-9);
    assert_eq!(thumbnail_time(0.0), 0.0);
    assert!(thumbnail_time(0.2) < 0.2);
    assert_eq!(fmt_time(65.5), "01:05.50");
    assert_eq!(fmt_timecode(61.5, 30.0), "00:01:01:15");
    assert_eq!(fmt_bytes(512), "512 B");
    assert_eq!(fmt_bytes(1536), "1.5 KB");
}

#[test]
fn source_in_out_becomes_layer_timing() {
    // Video 10s, I=2s O=5s, playhead 30f @30fps, comp 300f.
    let (i, o, off) = source_layer_timing(AssetKind::Video, 30.0, 30.0, 300.0, 10.0, 2.0, 5.0);
    assert_eq!((i, o, off), (30.0, 120.0, 60.0));
    // Clamped to comp end.
    let (_, o, _) = source_layer_timing(AssetKind::Video, 30.0, 270.0, 300.0, 10.0, 0.0, 10.0);
    assert_eq!(o, 300.0);
    // Degenerate range -> whole asset.
    let (i, o, off) = source_layer_timing(AssetKind::Audio, 30.0, 0.0, 300.0, 4.0, 2.0, 2.0);
    assert_eq!((i, o, off), (0.0, 120.0, 0.0));
    // Image: to comp end, no offset.
    let (i, o, off) = source_layer_timing(AssetKind::Image, 30.0, 45.0, 300.0, 0.0, 1.0, 2.0);
    assert_eq!((i, o, off), (45.0, 300.0, 0.0));
    // Out beyond asset duration is clamped.
    let (_, o, off) = source_layer_timing(AssetKind::Video, 30.0, 0.0, 900.0, 3.0, 1.0, 99.0);
    assert_eq!((o, off), (60.0, 30.0));
}

#[test]
fn loudnorm_json_parse() {
    let stderr = "[Parsed_loudnorm_0 @ 0x0] \n{\n\t\"input_i\" : \"-14.02\",\n\t\"input_tp\" : \"-1.60\",\n\t\"input_lra\" : \"5.10\"\n}\n";
    let r = parse_loudnorm_json(stderr).unwrap();
    assert!((r.integrated_lufs - -14.02).abs() < 1e-9);
    assert!(parse_loudnorm_json("nope").is_none());
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn demo_v04_assets_thumbnail_and_meta() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v04-demo-test");
    let (project, _path) = kasane_media::demo_v04::build_demo_v04(&dir).unwrap();
    assert!(project.validate().is_empty(), "{:?}", project.validate());
    let clip = project.assets.iter().find(|a| a.name == "clip.mp4").unwrap();
    assert_eq!(clip.kind, AssetKind::Video);
    assert!(clip.has_audio && clip.duration_sec > 3.5);
    // Metadata incl. codecs + size.
    let meta = asset_meta(&tools, clip).unwrap();
    assert_eq!((meta.width, meta.height), (640, 360));
    assert_eq!(meta.video_codec, "h264");
    assert_eq!(meta.audio_codec, "aac");
    assert!(meta.size_bytes > 0);
    // Thumbnails: video/image yes, audio none; cache file written.
    let thumb = thumbnail_frame_cached(&tools, clip).expect("video thumbnail");
    assert!(thumb.width <= 232 && thumb.height <= 130);
    let cache = thumbnail_cache_path(&thumbnail_cache_dir(), clip);
    assert!(cache.is_file(), "thumbnail cache {}", cache.display());
    let still = project.assets.iter().find(|a| a.name == "still.png").unwrap();
    assert!(thumbnail_frame(&tools, still).is_some());
    let tone = project.assets.iter().find(|a| a.name == "tone.wav").unwrap();
    assert!(thumbnail_frame(&tools, tone).is_none());
    // Preview frame at a seek position.
    let frame = extract_frame_scaled(&tools, clip, 2.0, 640, 360).expect("preview frame");
    assert_eq!((frame.width, frame.height), (640, 360));
}

#[test]
fn deliver_queue_two_presets_e2e() {
    let Ok(tools) = find_tools() else { return };
    let dir = temp_dir("kasane-v04-queue-test");
    let (mut project, _path) = kasane_media::demo_v04::build_demo_v04(&dir).unwrap();
    let comp_id = project.active_comp.unwrap();
    // Shorten for the test: 30 frames.
    project.comp_mut(comp_id).unwrap().duration_frames = 30;
    let jobs = vec![
        ExportJob {
            project: project.clone(),
            comp_id,
            out_path: dir.join("out-1080p.mp4"),
            settings: ExportSettings {
                encoder: Some("libx264".into()),
                ..ExportSettings::for_preset(DeliverPreset::Youtube1080, None, true)
            },
            workers: 2,
        },
        ExportJob {
            project: project.clone(),
            comp_id,
            out_path: dir.join("out-vertical.mp4"),
            settings: ExportSettings {
                encoder: Some("libx264".into()),
                ..ExportSettings::for_preset(DeliverPreset::Vertical, None, false)
            },
            workers: 2,
        },
    ];
    let cancel = Arc::new(AtomicBool::new(false));
    let mut events = Vec::new();
    let outcomes = run_export_queue(&tools, &jobs, &cancel, &mut |e| events.push(e));
    assert_eq!(outcomes.len(), 2);
    for (outcome, job, expect) in [
        (&outcomes[0], &jobs[0], (1920, 1080)),
        (&outcomes[1], &jobs[1], (1080, 1920)),
    ] {
        assert_eq!(outcome.state, JobState::Done, "{:?}", outcome.state);
        let report = outcome.report.as_ref().unwrap();
        assert_eq!(report.encoder, "libx264");
        assert!(!report.retried_with_cpu);
        let info = probe_media(&tools, &job.out_path).unwrap();
        assert_eq!((info.width, info.height), expect);
        assert!(info.has_audio);
    }
    // Loudnorm job measured near -14 LUFS (single-pass tolerance).
    let loud = measure_loudness(&tools, &jobs[0].out_path).unwrap();
    assert!(
        (loud.integrated_lufs - -14.0).abs() < 3.0,
        "loudness {} LUFS",
        loud.integrated_lufs
    );
    // Comp resolution untouched by presets.
    let comp = project.comp(comp_id).unwrap();
    assert_eq!((comp.width, comp.height), (1280, 720));
}

#[test]
fn hardware_encoder_failure_falls_back_or_succeeds() {
    // On a machine without QSV hardware ffmpeg lists h264_qsv but
    // fails at runtime -> libx264 retry. On the Surface it should
    // just succeed with QSV. Either way: a valid MP4 + report.
    let Ok(tools) = find_tools() else { return };
    let available = list_encoders(&tools).unwrap();
    if !available.contains("h264_qsv") || !available.contains("libx264") {
        return;
    }
    let dir = temp_dir("kasane-v04-fallback-test");
    let (mut project, _path) = kasane_media::demo_v04::build_demo_v04(&dir).unwrap();
    let comp_id = project.active_comp.unwrap();
    project.comp_mut(comp_id).unwrap().duration_frames = 15;
    let out = dir.join("qsv-or-fallback.mp4");
    let settings = ExportSettings {
        encoder: Some("h264_qsv".into()),
        ..ExportSettings::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let report =
        export_mp4_parallel(&tools, &project, comp_id, &out, &settings, 2, &cancel, &mut |_, _| {})
            .unwrap();
    assert!(out.is_file());
    if report.retried_with_cpu {
        assert_eq!(report.encoder, "libx264");
    } else {
        assert_eq!(report.encoder, "h264_qsv");
    }
    let info = probe_media(&tools, &out).unwrap();
    assert_eq!((info.width, info.height), (1280, 720));
}
