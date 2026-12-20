//! Audio decode (via FFmpeg), waveform peaks, comp mixdown.

use crate::tools::{FileStamp, FfmpegTools};
use crate::MediaError;
use kasane_core::*;
use std::collections::HashMap;
use std::path::Path;

pub const SAMPLE_RATE: u32 = 48000;

#[derive(Debug, Clone)]
pub struct AudioData {
    pub sample_rate: u32,
    /// Interleaved stereo f32.
    pub samples: Vec<f32>,
    /// File this data was decoded from (path + size + mtime).
    /// Cache lookups compare it against the asset's current file
    /// so a path swap / file replacement re-decodes instead of
    /// serving stale audio (audit H-15). `None` for synthesised
    /// or mixed-down data, which is never cached per asset.
    pub source: Option<FileStamp>,
}

impl Default for AudioData {
    fn default() -> Self {
        AudioData {
            sample_rate: SAMPLE_RATE,
            samples: Vec::new(),
            source: None,
        }
    }
}

impl AudioData {
    pub fn duration_sec(&self) -> f64 {
        self.samples.len() as f64 / 2.0 / self.sample_rate as f64
    }
    /// Peak (max abs) per bucket, for waveform display.
    pub fn peaks(&self, buckets: usize) -> Vec<f32> {
        if buckets == 0 || self.samples.is_empty() {
            return vec![0.0; buckets];
        }
        let frames = self.samples.len() / 2;
        (0..buckets)
            .map(|b| {
                let start = b * frames / buckets;
                let end = ((b + 1) * frames / buckets).max(start + 1).min(frames);
                let mut peak = 0.0f32;
                for i in start..end {
                    peak = peak
                        .max(self.samples[i * 2].abs())
                        .max(self.samples[i * 2 + 1].abs());
                }
                peak
            })
            .collect()
    }
}

pub fn decode_audio(tools: &FfmpegTools, path: &Path) -> Result<AudioData, MediaError> {
    let output = tools
        .ffmpeg_command()
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-vn",
            "-ac",
            "2",
            "-ar",
            &SAMPLE_RATE.to_string(),
            "-f",
            "f32le",
            "pipe:1",
        ])
        .output()
        .map_err(|e| MediaError::Io(e.to_string()))?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err(MediaError::DecodeFailed(format!(
            "{} の音声を読み取れませんでした",
            path.display()
        )));
    }
    let samples: Vec<f32> = output
        .stdout
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    Ok(AudioData {
        sample_rate: SAMPLE_RATE,
        samples,
        source: Some(FileStamp::for_path(path)),
    })
}

/// Mix all audible layers of a comp into one stereo buffer covering
/// the comp duration. Volume keyframes are honoured; time remap is
/// not applied to audio in v0.1 (documented limitation).
pub fn mix_comp_audio(
    tools: &FfmpegTools,
    project: &Project,
    comp: &Composition,
    cache: &mut HashMap<Id, AudioData>,
) -> Result<AudioData, MediaError> {
    let fps = if comp.fps.is_finite() && comp.fps >= 1.0 { comp.fps } else { 30.0 };
    let total_frames = ((comp.duration_frames as f64 / fps * SAMPLE_RATE as f64).ceil() as usize)
        .min(SAMPLE_RATE as usize * 60 * 60 * 4);
    let mut out = vec![0.0f32; total_frames * 2];
    mix_into(tools, project, comp, cache, &mut out, 0, 1.0, 0);
    for s in &mut out {
        *s = s.clamp(-1.0, 1.0);
    }
    Ok(AudioData { sample_rate: SAMPLE_RATE, samples: out, source: None })
}

#[allow(clippy::too_many_arguments)]
fn mix_into(
    tools: &FfmpegTools,
    project: &Project,
    comp: &Composition,
    cache: &mut HashMap<Id, AudioData>,
    out: &mut [f32],
    offset_frames: i64,
    gain: f32,
    depth: u32,
) {
    if depth > 16 {
        return;
    }
    let fps = if comp.fps.is_finite() && comp.fps >= 1.0 { comp.fps } else { 30.0 };
    let any_solo = comp.layers.iter().any(|l| l.solo && l.visible);
    for layer in &comp.layers {
        if !layer.visible {
            continue;
        }
        if any_solo && !layer.solo {
            continue;
        }
        // Precomp audio recurses with the layer's timing/gain.
        if let LayerKind::Comp { comp: inner_id } = layer.kind {
            if let Some(inner) = project.comp(inner_id) {
                let inner = inner.clone();
                let inner_total =
                    (inner.duration_frames as f64 / fps * SAMPLE_RATE as f64).ceil() as usize;
                let mut buf = vec![0.0f32; inner_total.min(out.len() / 2) * 2];
                mix_into(tools, project, &inner, cache, &mut buf, 0, 1.0, depth + 1);
                let start = offset_frames
                    + (layer.in_frame / fps * SAMPLE_RATE as f64) as i64
                    - (layer.start_offset / fps * SAMPLE_RATE as f64) as i64;
                let vol = (layer.volume.eval(layer.in_frame) / 100.0) as f32 * gain;
                for i in 0..(buf.len() / 2) {
                    let dst = start + i as i64;
                    if dst < 0 || (dst as usize) * 2 + 1 >= out.len() {
                        continue;
                    }
                    out[dst as usize * 2] += buf[i * 2] * vol;
                    out[dst as usize * 2 + 1] += buf[i * 2 + 1] * vol;
                }
            }
            continue;
        }
        let asset_id = match &layer.kind {
            LayerKind::Audio { asset } => Some(*asset),
            LayerKind::Video { asset, include_audio: true } => Some(*asset),
            _ => None,
        };
        let Some(asset_id) = asset_id else { continue };
        let Some(asset) = project.asset(asset_id) else { continue };
        // H-15: a cached entry is only valid for the exact file
        // (path + size + mtime) it was decoded from; an asset
        // whose path was swapped re-decodes.
        let stamp = FileStamp::for_path(Path::new(&asset.path));
        let fresh = cache
            .get(&asset_id)
            .map(|d| d.source.as_ref() == Some(&stamp))
            .unwrap_or(false);
        if !fresh {
            match decode_audio(tools, Path::new(&asset.path)) {
                Ok(data) => {
                    cache.insert(asset_id, data);
                }
                Err(_) => continue,
            }
        }
        let data = &cache[&asset_id];
        let start_frame = offset_frames + (layer.in_frame / fps * SAMPLE_RATE as f64) as i64;
        let src_offset = (layer.start_offset / fps * SAMPLE_RATE as f64) as i64;
        let end_frame = offset_frames + (layer.out_frame / fps * SAMPLE_RATE as f64) as i64;
        let src_frames = (data.samples.len() / 2) as i64;
        let total = (out.len() / 2) as i64;
        for frame in start_frame.max(0)..end_frame.min(total) {
            let src = frame - start_frame + src_offset;
            if src < 0 || src >= src_frames {
                continue;
            }
            let comp_frame = (frame - offset_frames) as f64 * fps / SAMPLE_RATE as f64;
            // Volume expression honoured via baking at comp frame.
            let vol = (layer.volume.eval(comp_frame) / 100.0) as f32 * gain;
            if vol.abs() < 1e-6 {
                continue;
            }
            let (o, s) = ((frame * 2) as usize, (src * 2) as usize);
            out[o] += data.samples[s] * vol;
            out[o + 1] += data.samples[s + 1] * vol;
        }
    }
}

/// Write 16-bit PCM WAV (for export muxing).
pub fn write_wav(path: &Path, audio: &AudioData) -> Result<(), MediaError> {
    let data_len = (audio.samples.len() * 2) as u32;
    let mut bytes: Vec<u8> = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&2u16.to_le_bytes()); // stereo
    bytes.extend_from_slice(&audio.sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(audio.sample_rate * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for s in &audio.samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, bytes).map_err(|e| MediaError::Io(e.to_string()))
}

/// Simple onset detection for beat markers: short-window energy
/// flux with an adaptive threshold and a minimum interval.
/// Returns onset times in seconds.
pub fn detect_onsets(samples: &[f32], sample_rate: u32) -> Vec<f64> {
    let hop = (sample_rate as usize / 100).max(1); // 10ms
    let frames = samples.len() / 2;
    if frames < hop * 4 {
        return Vec::new();
    }
    let mut energy: Vec<f32> = Vec::new();
    let mut i = 0;
    while i + hop <= frames {
        let mut sum = 0.0f32;
        for j in i..i + hop {
            let m = (samples[j * 2] + samples[j * 2 + 1]) * 0.5;
            sum += m * m;
        }
        energy.push((sum / hop as f32).sqrt());
        i += hop;
    }
    let mut onsets = Vec::new();
    let min_gap = 18usize; // 180ms
    let mut last = 0usize;
    for idx in 2..energy.len() {
        let flux = energy[idx] - energy[idx - 2];
        // Adaptive threshold from the local mean.
        let lo = idx.saturating_sub(50);
        let mean: f32 = energy[lo..idx].iter().sum::<f32>() / (idx - lo).max(1) as f32;
        if flux > 0.08 && energy[idx] > mean * 1.6 + 0.03 && idx - last >= min_gap {
            // Local maximum of flux.
            let next_flux = if idx + 1 < energy.len() {
                energy[idx + 1] - energy[idx - 1]
            } else {
                0.0
            };
            if flux >= next_flux {
                onsets.push(idx as f64 * hop as f64 / sample_rate as f64);
                last = idx;
            }
        }
    }
    onsets
}
