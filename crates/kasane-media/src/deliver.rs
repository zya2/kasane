//! Deliver (export presets + encoder selection), mirroring
//! Kirihari's deliver page: same presets, same encoder preference
//! (QSV → NVENC → libx264), same quality parameters, same
//! -14 LUFS loudnorm option. The preset resolution applies to the
//! job only; the composition itself is never resized.

use crate::tools::FfmpegTools;
use crate::MediaError;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverPreset {
    Youtube1080,
    Youtube4k,
    Vertical,
    HighQuality,
}

impl DeliverPreset {
    pub const ALL: [DeliverPreset; 4] = [
        DeliverPreset::Youtube1080,
        DeliverPreset::Youtube4k,
        DeliverPreset::Vertical,
        DeliverPreset::HighQuality,
    ];
    pub fn label(&self) -> &'static str {
        match self {
            DeliverPreset::Youtube1080 => "YouTube 1080p",
            DeliverPreset::Youtube4k => "YouTube 4K",
            DeliverPreset::Vertical => "縦動画 1080x1920",
            DeliverPreset::HighQuality => "高画質",
        }
    }
    /// Target resolution; `None` keeps the composition's.
    pub fn resolution(&self) -> Option<(u32, u32)> {
        match self {
            DeliverPreset::Youtube1080 => Some((1920, 1080)),
            DeliverPreset::Youtube4k => Some((3840, 2160)),
            DeliverPreset::Vertical => Some((1080, 1920)),
            DeliverPreset::HighQuality => None,
        }
    }
    pub fn audio_kbps(&self) -> u32 {
        match self {
            DeliverPreset::HighQuality => 320,
            _ => 192,
        }
    }
    /// Encoder override; `None` = auto (QSV → NVENC → libx264).
    pub fn encoder(&self) -> Option<&'static str> {
        match self {
            DeliverPreset::HighQuality => Some("libx264"),
            _ => None,
        }
    }
    pub fn note(&self) -> &'static str {
        match self {
            DeliverPreset::Youtube1080 => "1920x1080 / 音声192kbps / エンコーダ自動",
            DeliverPreset::Youtube4k => "3840x2160 / 音声192kbps / エンコーダ自動",
            DeliverPreset::Vertical => "1080x1920（縦）/ 音声192kbps / エンコーダ自動",
            DeliverPreset::HighQuality => "現在の解像度 / libx264 CRF18 / 音声320kbps",
        }
    }
    pub fn slug(&self) -> &'static str {
        match self {
            DeliverPreset::Youtube1080 => "1080p",
            DeliverPreset::Youtube4k => "4k",
            DeliverPreset::Vertical => "vertical",
            DeliverPreset::HighQuality => "hq",
        }
    }
    /// Output resolution for a composition of `comp_w`x`comp_h`.
    pub fn output_resolution(&self, comp_w: u32, comp_h: u32) -> (u32, u32) {
        self.resolution().unwrap_or((comp_w, comp_h))
    }
}

/// Parses `ffmpeg -encoders` output into the set of encoder names
/// (same parser as Kirihari).
pub fn parse_encoders(text: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut in_list = false;
    for line in text.lines() {
        if line.trim_start().starts_with("------") {
            in_list = true;
            continue;
        }
        if !in_list {
            continue;
        }
        let mut fields = line.split_whitespace();
        if let (Some(_flags), Some(name)) = (fields.next(), fields.next()) {
            names.insert(name.to_string());
        }
    }
    names
}

pub fn list_encoders(tools: &FfmpegTools) -> Result<HashSet<String>, MediaError> {
    let output = tools
        .ffmpeg_command()
        .args(["-hide_banner", "-encoders"])
        .output()
        .map_err(|e| MediaError::Io(e.to_string()))?;
    Ok(parse_encoders(&String::from_utf8_lossy(&output.stdout)))
}

/// Hardware encoders in preference order, then the CPU fallback.
pub const ENCODER_PREFERENCE: &[&str] = &["h264_qsv", "h264_nvenc", "libx264"];

/// Picks an encoder: an explicit request wins when available,
/// otherwise QSV → NVENC → libx264 (Kirihari's rule).
pub fn pick_encoder(available: &HashSet<String>, requested: Option<&str>) -> Option<String> {
    if let Some(req) = requested {
        if available.contains(req) {
            return Some(req.to_string());
        }
    }
    ENCODER_PREFERENCE
        .iter()
        .find(|name| available.contains(**name))
        .map(|name| name.to_string())
}

/// Quality parameters per encoder (Kirihari's values). libx264
/// uses the caller's CRF/preset, whose defaults are Kirihari's
/// medium/CRF18.
pub fn encoder_args(encoder: &str, crf: u32, preset: &str) -> Vec<String> {
    match encoder {
        "libx264" => vec![
            "-preset".into(),
            preset.to_string(),
            "-crf".into(),
            crf.to_string(),
        ],
        "h264_nvenc" => vec!["-preset".into(), "p5".into(), "-cq".into(), "19".into()],
        "h264_qsv" => vec!["-global_quality".into(), "20".into()],
        _ => vec![],
    }
}

/// Whether a failed hardware encode should be retried with
/// libx264. Cancellation never retries (Kirihari's rule).
pub fn should_retry_cpu(
    encoder: &str,
    available: &HashSet<String>,
    cancelled: bool,
) -> bool {
    !cancelled && encoder != "libx264" && available.contains("libx264")
}

/// Dimensions after scaling `src` to *cover* `target` (aspect
/// preserved, both dimensions >= target, even for yuv420p).
pub fn cover_dimensions(src_w: u32, src_h: u32, target_w: u32, target_h: u32) -> (u32, u32) {
    let (sw, sh) = (src_w.max(1) as f64, src_h.max(1) as f64);
    let scale = (target_w as f64 / sw).max(target_h as f64 / sh);
    let even_ceil = |v: f64| {
        let v = v.ceil() as u32;
        if v % 2 == 1 { v + 1 } else { v }.max(2)
    };
    (
        even_ceil(sw * scale).max(target_w),
        even_ceil(sh * scale).max(target_h),
    )
}

/// FFmpeg video filter that takes rendered comp frames to the
/// job's output resolution. Same-aspect targets are a plain
/// scale; a different aspect (e.g. vertical) is scaled to cover
/// and centre-cropped — Kirihari changes the job canvas and keeps
/// clip pixels absolute, which crops/pads the picture; Kasane
/// renders at comp size first, so cover+centre-crop is the
/// equivalent framing without distorting the picture.
pub fn scale_filter(src_w: u32, src_h: u32, target: Option<(u32, u32)>) -> String {
    match target {
        None => "pad=ceil(iw/2)*2:ceil(ih/2)*2".to_string(),
        Some((tw, th)) => {
            if src_w == tw && src_h == th {
                "null".to_string()
            } else {
                let (sw, sh) = cover_dimensions(src_w, src_h, tw, th);
                if sw == tw && sh == th {
                    format!("scale={tw}:{th}:flags=lanczos")
                } else {
                    format!("scale={sw}:{sh}:flags=lanczos,crop={tw}:{th}")
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExportReport {
    pub encoder: String,
    /// True when a hardware encoder failed and libx264 took over.
    pub retried_with_cpu: bool,
    pub output_path: PathBuf,
}

/// Measured loudness of a media file (ffmpeg `loudnorm` analysis).
#[derive(Debug, Clone, PartialEq)]
pub struct LoudnessReport {
    pub integrated_lufs: f64,
    pub true_peak_dbtp: f64,
    pub loudness_range_lu: f64,
}

/// Parses the JSON block `loudnorm=print_format=json` prints to
/// stderr (same parser as Kirihari).
pub fn parse_loudnorm_json(stderr: &str) -> Option<LoudnessReport> {
    let start = stderr.rfind('{')?;
    let end = stderr.rfind('}')?;
    if end <= start {
        return None;
    }
    let mut candidate = &stderr[start..=end];
    loop {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(candidate) {
            let get = |key: &str| {
                value
                    .get(key)
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.parse::<f64>().ok())
            };
            if let (Some(i), Some(tp), Some(lra)) =
                (get("input_i"), get("input_tp"), get("input_lra"))
            {
                return Some(LoudnessReport {
                    integrated_lufs: i,
                    true_peak_dbtp: tp,
                    loudness_range_lu: lra,
                });
            }
        }
        let pos = stderr[..stderr.len() - candidate.len()].rfind('{')?;
        candidate = &stderr[pos..=end];
    }
}

/// Measures integrated loudness / true peak / LRA of a file's audio.
pub fn measure_loudness(tools: &FfmpegTools, path: &Path) -> Result<LoudnessReport, MediaError> {
    let output = tools
        .ffmpeg_command()
        .args(["-hide_banner", "-nostats"])
        .arg("-i")
        .arg(path)
        .args([
            "-vn",
            "-af",
            "loudnorm=I=-14:TP=-1.5:LRA=11:print_format=json",
            "-f",
            "null",
            "-",
        ])
        .output()
        .map_err(|e| MediaError::Io(e.to_string()))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_loudnorm_json(&stderr).ok_or_else(|| {
        MediaError::ExportFailed(format!(
            "ラウドネスを測定できませんでした: {}",
            stderr.lines().last().unwrap_or("")
        ))
    })
}
