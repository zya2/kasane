//! Footage preview support (Kirihari's media bin / source
//! monitor, adapted to Kasane assets): thumbnails with a disk
//! cache, scaled preview frames, asset metadata, and the
//! source in/out → layer timing conversion.

use crate::provider::decode_image;
use crate::tools::{probe_media, FfmpegTools};
use crate::MediaError;
use kasane_core::{Asset, AssetKind};
use kasane_render::Frame;
use std::path::{Path, PathBuf};

/// Metadata shown under the footage preview.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetMeta {
    pub kind: AssetKind,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_sec: f64,
    pub has_audio: bool,
    pub video_codec: String,
    pub audio_codec: String,
    pub size_bytes: u64,
    pub path: String,
}

pub fn asset_meta(tools: &FfmpegTools, asset: &Asset) -> Result<AssetMeta, MediaError> {
    let path = Path::new(&asset.path);
    if asset.kind == AssetKind::Model {
        // No ffprobe for models; stats were captured at import.
        let size_bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        return Ok(AssetMeta {
            kind: AssetKind::Model,
            width: asset.width,
            height: asset.height,
            fps: 0.0,
            duration_sec: asset.duration_sec,
            has_audio: false,
            video_codec: path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_uppercase(),
            audio_codec: String::new(),
            size_bytes,
            path: asset.path.clone(),
        });
    }
    let info = probe_media(tools, path)?;
    let size_bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Ok(AssetMeta {
        kind: info.kind,
        width: info.width,
        height: info.height,
        fps: info.fps,
        duration_sec: info.duration_sec,
        has_audio: info.has_audio,
        video_codec: info.video_codec,
        audio_codec: info.audio_codec,
        size_bytes,
        path: asset.path.clone(),
    })
}

/// Fit `w`x`h` inside `max_w`x`max_h`, aspect preserved, never
/// upscaled, at least 1px.
pub fn fit_dimensions(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (max_w.max(1), max_h.max(1));
    }
    let scale = (max_w as f64 / w as f64)
        .min(max_h as f64 / h as f64)
        .min(1.0);
    (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    )
}

/// Representative thumbnail time: 10% in (avoids black leader),
/// clamped so very short clips still land inside.
pub fn thumbnail_time(duration_sec: f64) -> f64 {
    if duration_sec <= 0.0 {
        0.0
    } else {
        (duration_sec * 0.1).min((duration_sec - 0.05).max(0.0))
    }
}

/// Extract one frame at `sec`, scaled to fit `max_w`x`max_h`.
/// Works for video and image assets (ffmpeg fast seek).
pub fn extract_frame_scaled(
    tools: &FfmpegTools,
    asset: &Asset,
    sec: f64,
    max_w: u32,
    max_h: u32,
) -> Option<Frame> {
    let (w, h) = fit_dimensions(asset.width, asset.height, max_w, max_h);
    let output = tools
        .ffmpeg_command()
        .args(["-v", "error", "-ss", &format!("{:.4}", sec.max(0.0)), "-i"])
        .arg(&asset.path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &format!("scale={w}:{h}:flags=bilinear"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .output()
        .ok()?;
    let expected = (w * h * 4) as usize;
    if output.stdout.len() < expected {
        return None;
    }
    Some(Frame::from_rgba8(w, h, &output.stdout[..expected]))
}

/// Thumbnail frame for the media bin (grid/list). Audio has none
/// (the bin draws its「音声」placeholder, like Kirihari).
pub fn thumbnail_frame(tools: &FfmpegTools, asset: &Asset) -> Option<Frame> {
    match asset.kind {
        AssetKind::Audio => None,
        AssetKind::Model => {
            // Rendered thumbnail: the model itself, studio lit.
            let scene = crate::model_loader::load_model(Path::new(&asset.path)).ok()?;
            let frame = kasane_render::model_render::render_model_preview(
                &scene, 232, 130, -28.0, 16.0, false,
            );
            // Composite over a dark backdrop so light models read.
            let mut out = Frame::filled(232, 130, [0.13, 0.13, 0.14, 1.0]);
            for (dst, src) in out.px.chunks_exact_mut(4).zip(frame.px.chunks_exact(4)) {
                let a = src[3].clamp(0.0, 1.0);
                for i in 0..3 {
                    dst[i] = src[i] * a + dst[i] * (1.0 - a);
                }
                dst[3] = 1.0;
            }
            Some(out)
        }
        AssetKind::Image => {
            let frame = decode_image(Some(tools), Path::new(&asset.path))?;
            let (w, h) = fit_dimensions(frame.width, frame.height, 232, 130);
            Some(frame.scaled(w, h))
        }
        AssetKind::Video => {
            extract_frame_scaled(tools, asset, thumbnail_time(asset.duration_sec), 232, 130)
        }
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Disk-cache path for an asset thumbnail. Keyed by path + file
/// size + mtime so a replaced file regenerates.
pub fn thumbnail_cache_path(cache_dir: &Path, asset: &Asset) -> PathBuf {
    let meta = std::fs::metadata(&asset.path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // v2: model thumbnails re-rendered with fit-to-frame preview.
    let key = fnv1a(format!("v2|{}|{size}|{mtime}", asset.path).as_bytes());
    cache_dir.join(format!("thumb-{key:016x}.png"))
}

pub fn thumbnail_cache_dir() -> PathBuf {
    std::env::temp_dir().join("kasane-thumbs")
}

/// Thumbnail via the disk cache: returns the frame, generating
/// and caching the PNG on first use.
pub fn thumbnail_frame_cached(tools: &FfmpegTools, asset: &Asset) -> Option<Frame> {
    if asset.kind == AssetKind::Audio {
        return None;
    }
    let dir = thumbnail_cache_dir();
    let cache = thumbnail_cache_path(&dir, asset);
    if cache.is_file() {
        if let Some(frame) = decode_image(Some(tools), &cache) {
            return Some(frame);
        }
    }
    let frame = thumbnail_frame(tools, asset)?;
    let _ = std::fs::create_dir_all(&dir);
    let _ = crate::provider::save_png(&frame, &cache);
    Some(frame)
}

/// Source in/out (seconds) → layer timing in comp frames:
/// `(in_frame, out_frame, start_offset)`. The layer starts at
/// the playhead, shows source from `src_in`, and is trimmed to
/// the in/out length (clamped to the comp end). Images ignore
/// in/out and keep the full remaining comp (AE behaviour);
/// a degenerate range falls back to the whole asset.
pub fn source_layer_timing(
    kind: AssetKind,
    comp_fps: f64,
    playhead: f64,
    comp_duration_frames: f64,
    asset_duration_sec: f64,
    src_in: f64,
    src_out: f64,
) -> (f64, f64, f64) {
    let fps = if comp_fps > 0.0 { comp_fps } else { 30.0 };
    let in_frame = playhead.clamp(0.0, comp_duration_frames.max(0.0));
    if kind == AssetKind::Image || (kind == AssetKind::Model && asset_duration_sec <= 0.0) {
        // Static models behave like images (full remaining comp);
        // animated models trim like video via in/out below.
        return (in_frame, comp_duration_frames.max(in_frame), 0.0);
    }
    let dur = asset_duration_sec.max(0.0);
    let (mut s_in, mut s_out) = (src_in.max(0.0), src_out.max(0.0));
    if dur > 0.0 {
        s_in = s_in.min(dur);
        s_out = s_out.min(dur);
    }
    if s_out - s_in < 1.0 / fps {
        // Degenerate selection: use the whole asset.
        s_in = 0.0;
        s_out = if dur > 0.0 { dur } else { s_out.max(1.0 / fps) };
    }
    let frames = ((s_out - s_in) * fps).ceil().max(1.0);
    let out_frame = (in_frame + frames).min(comp_duration_frames.max(in_frame));
    (in_frame, out_frame, s_in * fps)
}

/// `mm:ss` (Kirihari's fmt_time shape).
pub fn fmt_time(sec: f64) -> String {
    let sec = sec.max(0.0);
    format!("{:02}:{:05.2}", (sec / 60.0) as u64, sec % 60.0)
}

/// `hh:mm:ss:ff` timecode at `fps` (Kirihari's fmt_timecode).
pub fn fmt_timecode(sec: f64, fps: f64) -> String {
    let fps = if fps > 0.0 { fps } else { 30.0 };
    let total_frames = (sec.max(0.0) * fps).round() as u64;
    let ff = total_frames % fps.round().max(1.0) as u64;
    let total_sec = (total_frames as f64 / fps).floor() as u64;
    format!(
        "{:02}:{:02}:{:02}:{:02}",
        total_sec / 3600,
        (total_sec / 60) % 60,
        total_sec % 60,
        ff
    )
}

pub fn fmt_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}
