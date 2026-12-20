//! FFmpeg discovery + probing. Adapted from Kirihari's ves-media
//! (same search order and CREATE_NO_WINDOW rule: no CMD flash).

use crate::MediaError;
use kasane_core::AssetKind;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Identity of a file on disk for cache keys (audit H-15): the
/// path plus size and modification time, so replacing a file at
/// the same path (or pointing an asset at a different path)
/// invalidates cached image/video/audio data instead of serving
/// the old picture/sound.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileStamp {
    pub path: String,
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
}

impl FileStamp {
    pub fn for_path(path: &Path) -> FileStamp {
        let meta = std::fs::metadata(path).ok();
        FileStamp {
            path: path.to_string_lossy().to_string(),
            len: meta.as_ref().map(|m| m.len()).unwrap_or(0),
            modified: meta.and_then(|m| m.modified().ok()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FfmpegTools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn find_in_dirs(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// Search order: executable folder (release zip bundles ffmpeg.exe),
/// its `ffmpeg` subfolder, then PATH.
pub fn find_tools() -> Result<FfmpegTools, MediaError> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.to_path_buf());
            dirs.push(parent.join("ffmpeg"));
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_var));
    }
    let ffmpeg = find_in_dirs(&exe_name("ffmpeg"), &dirs);
    let ffprobe = find_in_dirs(&exe_name("ffprobe"), &dirs);
    match (ffmpeg, ffprobe) {
        (Some(ffmpeg), Some(ffprobe)) => Ok(FfmpegTools { ffmpeg, ffprobe }),
        _ => Err(MediaError::FfmpegNotFound),
    }
}

pub fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

impl FfmpegTools {
    pub fn ffmpeg_command(&self) -> Command {
        let mut cmd = Command::new(&self.ffmpeg);
        no_window(&mut cmd);
        cmd
    }
    pub fn ffprobe_command(&self) -> Command {
        let mut cmd = Command::new(&self.ffprobe);
        no_window(&mut cmd);
        cmd
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaInfo {
    pub kind: AssetKind,
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
    pub video_codec: String,
    pub audio_codec: String,
}

fn parse_rate(rate: &str) -> f64 {
    if let Some((num, den)) = rate.split_once('/') {
        let num: f64 = num.parse().unwrap_or(0.0);
        let den: f64 = den.parse().unwrap_or(0.0);
        if den > 0.0 {
            return num / den;
        }
        return 0.0;
    }
    rate.parse().unwrap_or(0.0)
}

pub fn parse_probe_json(text: &str) -> Result<MediaInfo, MediaError> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| MediaError::ProbeFailed(e.to_string()))?;
    let streams = value
        .get("streams")
        .and_then(|s| s.as_array())
        .ok_or_else(|| MediaError::ProbeFailed("ストリーム情報がありません".into()))?;
    let (mut width, mut height, mut fps) = (0u32, 0u32, 0.0f64);
    let (mut has_video, mut has_audio) = (false, false);
    let (mut video_codec, mut audio_codec) = (String::new(), String::new());
    let mut stream_duration = 0.0f64;
    for stream in streams {
        match stream.get("codec_type").and_then(|v| v.as_str()) {
            Some("video") => {
                let attached = stream
                    .get("disposition")
                    .and_then(|d| d.get("attached_pic"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                if attached != 0 {
                    continue;
                }
                has_video = true;
                video_codec = stream.get("codec_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                width = stream.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                height = stream.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let rate = stream
                    .get("avg_frame_rate")
                    .and_then(|v| v.as_str())
                    .filter(|r| *r != "0/0")
                    .or_else(|| stream.get("r_frame_rate").and_then(|v| v.as_str()))
                    .unwrap_or("0/1");
                fps = parse_rate(rate);
                if let Some(d) = stream.get("duration").and_then(|v| v.as_str()) {
                    stream_duration = stream_duration.max(d.parse().unwrap_or(0.0));
                }
            }
            Some("audio") => {
                has_audio = true;
                if audio_codec.is_empty() {
                    audio_codec = stream.get("codec_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                }
                if let Some(d) = stream.get("duration").and_then(|v| v.as_str()) {
                    stream_duration = stream_duration.max(d.parse().unwrap_or(0.0));
                }
            }
            _ => {}
        }
    }
    let format_duration = value
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let duration = format_duration.max(stream_duration);
    let kind = if has_video && duration > 0.05 {
        AssetKind::Video
    } else if has_video {
        AssetKind::Image
    } else if has_audio {
        AssetKind::Audio
    } else {
        return Err(MediaError::ProbeFailed(
            "映像・音声ストリームが見つかりません".into(),
        ));
    };
    Ok(MediaInfo {
        kind,
        duration_sec: if kind == AssetKind::Image {
            0.0
        } else {
            duration
        },
        width,
        height,
        fps,
        has_audio,
        video_codec,
        audio_codec,
    })
}

/// True for 3D model files Kasane can load natively.
pub fn is_model_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("glb" | "gltf" | "obj" | "stl")
    )
}

/// Probe a 3D model without FFmpeg: width = triangle count,
/// height = vertex count, duration = first animation clip.
pub fn probe_model(path: &Path) -> Result<MediaInfo, MediaError> {
    let scene = crate::model_loader::load_model(path)
        .map_err(|e| MediaError::ProbeFailed(e))?;
    Ok(MediaInfo {
        kind: AssetKind::Model,
        duration_sec: scene
            .animations
            .first()
            .map(|a| a.duration as f64)
            .unwrap_or(0.0),
        width: scene.triangle_count().min(u32::MAX as usize) as u32,
        height: scene.vertex_count().min(u32::MAX as usize) as u32,
        fps: 0.0,
        has_audio: false,
        video_codec: path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_uppercase(),
        audio_codec: String::new(),
    })
}

pub fn probe_media(tools: &FfmpegTools, path: &Path) -> Result<MediaInfo, MediaError> {
    if is_model_path(path) {
        return probe_model(path);
    }
    let output = tools
        .ffprobe_command()
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .output()
        .map_err(|e| MediaError::Io(e.to_string()))?;
    if !output.status.success() {
        return Err(MediaError::ProbeFailed(format!(
            "{} の情報を取得できませんでした",
            path.display()
        )));
    }
    parse_probe_json(&String::from_utf8_lossy(&output.stdout))
}
