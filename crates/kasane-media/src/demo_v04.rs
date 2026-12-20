//! v0.4 demo: footage preview + deliver queue. Generates a real
//! video asset (ffmpeg lavfi testsrc2 + sine), an image and a
//! WAV, and a comp using them — so the media bin, source monitor
//! and deliver queue can be verified exactly like a user project.

use crate::audio::{write_wav, AudioData, SAMPLE_RATE};
use crate::provider::save_png;
use crate::tools::{find_tools, probe_media};
use crate::MediaError;
use kasane_core::*;
use kasane_render::Frame;
use std::path::{Path, PathBuf};

fn still_png() -> Frame {
    let mut f = Frame::filled(640, 360, [0.1, 0.25, 0.7, 1.0]);
    for y in 0..360u32 {
        for x in 0..640u32 {
            let dx = x as f64 - 320.0;
            let dy = y as f64 - 180.0;
            if dx * dx + dy * dy <= 110.0 * 110.0 {
                f.set_pixel(x, y, [0.95, 0.8, 0.15, 1.0]);
            }
        }
    }
    f
}

fn tone_track() -> AudioData {
    let frames = SAMPLE_RATE as usize * 3;
    let mut samples = vec![0.0f32; frames * 2];
    for i in 0..frames {
        let t = i as f64 / SAMPLE_RATE as f64;
        let v = (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 0.25;
        samples[i * 2] = v as f32;
        samples[i * 2 + 1] = v as f32;
    }
    AudioData { sample_rate: SAMPLE_RATE, samples, source: None }
}

pub fn build_demo_v04(dir: &Path) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let tools = find_tools()?;
    let clip_path = dir.join("clip.mp4");
    let still_path = dir.join("still.png");
    let audio_path = dir.join("tone.wav");
    save_png(&still_png(), &still_path)?;
    write_wav(&audio_path, &tone_track())?;
    // Real H.264+AAC clip so thumbnails / source playback /
    // metadata exercise the same paths as user footage.
    let status = tools
        .ffmpeg_command()
        .args([
            "-y", "-v", "error",
            "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=4",
            "-f", "lavfi", "-i", "sine=frequency=660:sample_rate=48000:duration=4",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "20",
            "-c:a", "aac", "-b:a", "128k", "-shortest",
        ])
        .arg(&clip_path)
        .status()
        .map_err(|e| MediaError::Io(e.to_string()))?;
    if !status.success() {
        return Err(MediaError::ExportFailed("デモ動画の生成に失敗".into()));
    }

    let mut project = Project::new("Kasane v0.4 デモ".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "素材プレビュー＆デリバーデモ".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = 30.0;
        comp.duration_frames = 90;
        comp.background = [0.05, 0.05, 0.08, 1.0];
    }
    let comp = project.comp(comp_id).unwrap().clone();

    let mut mk_asset = |project: &mut Project, name: &str, path: &Path| -> Result<Id, MediaError> {
        let info = probe_media(&tools, path)?;
        let id = project.alloc_id();
        project.assets.push(Asset {
            id,
            name: name.into(),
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
    let clip_asset = mk_asset(&mut project, "clip.mp4", &clip_path)?;
    let still_asset = mk_asset(&mut project, "still.png", &still_path)?;
    let audio_asset = mk_asset(&mut project, "tone.wav", &audio_path)?;

    let mk_layer = |project: &mut Project, name: &str, kind: LayerKind, anchor: (f64, f64)| {
        let mut l = Layer::new(project.alloc_id(), name.into(), kind, &comp);
        l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
        l
    };
    let mut text = mk_layer(
        &mut project,
        "デリバー",
        LayerKind::Text(TextData {
            text: "デリバー".into(),
            size: 120.0,
            color: [1.0, 1.0, 1.0, 1.0],
            stroke_width: 8.0,
            ..Default::default()
        }),
        (220.0, 60.0),
    );
    text.transform.position = [Property::new(640.0), Property::new(140.0), Property::new(0.0)];
    let mut video = mk_layer(
        &mut project,
        "clip.mp4",
        LayerKind::Video { asset: clip_asset, include_audio: true },
        (320.0, 180.0),
    );
    video.transform.position = [Property::new(640.0), Property::new(430.0), Property::new(0.0)];
    video.transform.scale = [Property::new(160.0), Property::new(160.0), Property::new(100.0)];
    let audio = mk_layer(
        &mut project,
        "tone.wav",
        LayerKind::Audio { asset: audio_asset },
        (0.0, 0.0),
    );
    let _ = still_asset;
    if let Some(c) = project.comp_mut(comp_id) {
        c.layers = vec![text, video, audio];
    }
    let path = dir.join("demo-v04.kasane");
    kasane_core::io::save_project(&project, &path).map_err(|e| MediaError::Io(e.to_string()))?;
    Ok((project, path))
}
