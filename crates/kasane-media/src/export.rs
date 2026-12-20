//! Export: render frames with the shared renderer and encode
//! them as MP4 (H.264 + AAC), a PNG sequence, GIF, or an
//! alpha-preserving ProRes 4444 MOV / PNG sequence
//! ([`ExportFormat`]), optionally restricted to a frame range.
//! Progress + cancel supported; cancelling removes the partial
//! output (for sequences, the frames written by that run; the
//! folder and any pre-existing files stay).
//!
//! Two entry points (names kept from v0.1; both honour
//! `settings.format` and `settings.frame_range`):
//! - [`export_mp4`]: sequential, renders on the caller's provider.
//! - [`export_mp4_parallel`]: frame-parallel across worker threads
//!   (each with its own [`MediaProvider`]), frames written in
//!   order with a bounded number in flight.
//!
//! Export always reads original assets, never proxies.

use crate::audio;
use crate::deliver::{
    encoder_args, list_encoders, pick_encoder, scale_filter, should_retry_cpu, DeliverPreset,
    ExportReport,
};
use crate::provider::MediaProvider;
use crate::tools::FfmpegTools;
use crate::MediaError;
use kasane_core::*;
use kasane_render::{render_frame, RenderOptions};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::Duration;

/// Output format for an export job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    /// H.264 MP4 (+ AAC audio). The deliver-page default.
    #[default]
    Mp4,
    /// PNG sequence in a folder: `frame_00000.png`,
    /// `frame_00001.png`, ... numbered from 0 within the
    /// exported range. Alpha is preserved (transparent
    /// background); no audio.
    PngSequence,
    /// Animated GIF (single-pass palettegen/paletteuse, looping,
    /// fps capped at 30). No audio, no alpha beyond GIF's
    /// 1-bit transparency.
    Gif,
    /// ProRes 4444 MOV (`prores_ks`, `yuva444p10le`) with alpha
    /// preserved (+ PCM audio when present).
    AlphaMov,
    /// PNG sequence with alpha preserved. Same encoding as
    /// [`ExportFormat::PngSequence`]; listed separately so the
    /// UI can offer "alpha" explicitly.
    AlphaPngSequence,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 5] = [
        ExportFormat::Mp4,
        ExportFormat::PngSequence,
        ExportFormat::Gif,
        ExportFormat::AlphaMov,
        ExportFormat::AlphaPngSequence,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            ExportFormat::Mp4 => "MP4（H.264）",
            ExportFormat::PngSequence => "PNG連番",
            ExportFormat::Gif => "GIF",
            ExportFormat::AlphaMov => "アルファ付きMOV（ProRes 4444）",
            ExportFormat::AlphaPngSequence => "アルファ付きPNG連番",
        }
    }

    /// File extension for single-file formats; `None` for
    /// sequences (the output path is a folder).
    pub fn extension(&self) -> Option<&'static str> {
        match self {
            ExportFormat::Mp4 => Some("mp4"),
            ExportFormat::Gif => Some("gif"),
            ExportFormat::AlphaMov => Some("mov"),
            ExportFormat::PngSequence | ExportFormat::AlphaPngSequence => None,
        }
    }

    pub fn is_sequence(&self) -> bool {
        matches!(
            self,
            ExportFormat::PngSequence | ExportFormat::AlphaPngSequence
        )
    }

    /// Whether the comp background is rendered transparent.
    pub fn preserves_alpha(&self) -> bool {
        matches!(
            self,
            ExportFormat::PngSequence
                | ExportFormat::AlphaMov
                | ExportFormat::AlphaPngSequence
        )
    }

    /// Whether this format can carry the comp audio.
    pub fn includes_audio(&self) -> bool {
        matches!(self, ExportFormat::Mp4 | ExportFormat::AlphaMov)
    }

    /// Encoder name reported in `ExportReport` for formats that
    /// do not go through H.264 encoder selection.
    fn report_encoder(&self) -> &'static str {
        match self {
            ExportFormat::Mp4 => "libx264",
            ExportFormat::Gif => "gif",
            ExportFormat::AlphaMov => "prores_ks",
            ExportFormat::PngSequence | ExportFormat::AlphaPngSequence => "png",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExportSettings {
    /// libx264 CRF (Kirihari default 18).
    pub crf: u32,
    /// libx264 preset (Kirihari default "medium").
    pub preset: String,
    pub include_audio: bool,
    /// `None` = auto-select QSV → NVENC → libx264 (Kirihari).
    pub encoder: Option<String>,
    /// AAC bitrate (preset: 192, high quality: 320).
    pub audio_bitrate_kbps: u32,
    /// Normalise to -14 LUFS (YouTube) with single-pass loudnorm.
    pub loudnorm: bool,
    /// Job-only output resolution; `None` = comp resolution.
    /// Rendering stays at comp size; frames are scaled (cover +
    /// centre-crop when the aspect differs) in the encode step.
    pub target_resolution: Option<(u32, u32)>,
    /// Output format (default MP4).
    pub format: ExportFormat,
    /// Frame range to render, `(start, end)` with `end`
    /// exclusive, in comp frames. `None` = whole comp. Values
    /// are clamped to the comp; audio is cut to the same range.
    pub frame_range: Option<(i64, i64)>,
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            crf: 18,
            preset: "medium".into(),
            include_audio: true,
            encoder: None,
            audio_bitrate_kbps: 192,
            loudnorm: false,
            target_resolution: None,
            format: ExportFormat::Mp4,
            frame_range: None,
        }
    }
}

impl ExportSettings {
    /// Settings for a deliver preset. `encoder_override` is the
    /// deliver page's ComboBox choice (`None` = 自動); the
    /// high-quality preset forces libx264 like Kirihari unless
    /// the user explicitly picked another encoder afterwards.
    pub fn for_preset(preset: DeliverPreset, encoder_override: Option<String>, loudnorm: bool) -> ExportSettings {
        ExportSettings {
            encoder: encoder_override.or_else(|| preset.encoder().map(|e| e.to_string())),
            audio_bitrate_kbps: preset.audio_kbps(),
            loudnorm,
            target_resolution: preset.resolution(),
            ..ExportSettings::default()
        }
    }
}

fn comp_or_err(project: &Project, comp_id: Id) -> Result<Composition, MediaError> {
    project
        .comp(comp_id)
        .cloned()
        .ok_or_else(|| MediaError::Io("コンポジションが見つかりません".into()))
}

/// Resolve `settings.frame_range` against the comp duration:
/// clamped `(start, end_exclusive)`, at least one frame.
fn resolve_range(
    comp: &Composition,
    settings: &ExportSettings,
) -> Result<(i64, i64), MediaError> {
    let duration = comp.duration_frames.max(1);
    let (start, end) = match settings.frame_range {
        None => (0, duration),
        Some((s, e)) => (s.clamp(0, duration), e.clamp(0, duration)),
    };
    if end <= start {
        return Err(MediaError::ExportFailed(format!(
            "書き出し範囲が空です（{start}〜{end}フレーム）"
        )));
    }
    Ok((start, end))
}

/// The project to render. For alpha formats every comp's
/// background alpha is zeroed in a clone (the renderer fills
/// with the comp background, and precomps fill with theirs), so
/// uncovered pixels stay transparent.
fn effective_project<'a>(
    project: &'a Project,
    settings: &ExportSettings,
) -> std::borrow::Cow<'a, Project> {
    if settings.format.preserves_alpha() {
        let mut cloned = project.clone();
        for comp in &mut cloned.compositions {
            comp.background[3] = 0.0;
        }
        std::borrow::Cow::Owned(cloned)
    } else {
        std::borrow::Cow::Borrowed(project)
    }
}

/// Audio mixdown to a temp WAV next to the output, if the comp has
/// audio, the format carries audio and settings ask for it. The
/// mix is cut to the exported frame range.
fn prepare_wav(
    tools: &FfmpegTools,
    project: &Project,
    comp: &Composition,
    out_path: &Path,
    settings: &ExportSettings,
    range: (i64, i64),
    audio_cache: &mut HashMap<Id, audio::AudioData>,
) -> Result<Option<PathBuf>, MediaError> {
    if !settings.include_audio || !settings.format.includes_audio() {
        return Ok(None);
    }
    let has_audio = comp.layers.iter().any(|l| {
        matches!(l.kind, LayerKind::Audio { .. })
            || matches!(
                l.kind,
                LayerKind::Video {
                    include_audio: true,
                    ..
                }
            )
    });
    if !has_audio {
        return Ok(None);
    }
    let mut mix = audio::mix_comp_audio(tools, project, comp, audio_cache)?;
    // Cut to the exported range (whole-comp range = no-op).
    let fps = if comp.fps > 0.0 { comp.fps } else { 30.0 };
    let sr = mix.sample_rate as f64;
    let start_sample = ((range.0 as f64 / fps * sr).round() as usize).min(mix.samples.len() / 2);
    let end_sample = ((range.1 as f64 / fps * sr).round() as usize).min(mix.samples.len() / 2);
    if start_sample > 0 || end_sample < mix.samples.len() / 2 {
        mix.samples = mix.samples[start_sample * 2..end_sample.max(start_sample) * 2].to_vec();
    }
    static WAV_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WAV_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = out_path.with_extension(format!("kasane-audio-{}-{n}.wav", std::process::id()));
    audio::write_wav(&path, &mix)?;
    Ok(Some(path))
}

/// Spawn FFmpeg for the single-file formats (MP4 / GIF /
/// AlphaMov), reading raw RGBA frames on stdin. PNG sequences
/// do not use FFmpeg (see `FrameSink`).
fn spawn_ffmpeg(
    tools: &FfmpegTools,
    comp: &Composition,
    settings: &ExportSettings,
    encoder: &str,
    wav_path: &Option<PathBuf>,
    out_path: &Path,
) -> Result<Child, MediaError> {
    let mut cmd = tools.ffmpeg_command();
    cmd.args([
        "-y",
        "-v",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &format!("{}x{}", comp.width, comp.height),
        "-r",
        &format!("{}", comp.fps),
        "-i",
        "pipe:0",
    ]);
    if let Some(wav) = wav_path {
        cmd.arg("-i").arg(wav);
    }
    // Job resolution only: scale (cover + centre-crop for a
    // different aspect) after rendering; comp size is untouched.
    match settings.format {
        ExportFormat::Mp4 => {
            // No target = pad odd comps to even for yuv420p.
            let vf = scale_filter(comp.width, comp.height, settings.target_resolution);
            cmd.args(["-vf", &vf]);
            cmd.args(["-c:v", encoder, "-pix_fmt", "yuv420p"]);
            cmd.args(encoder_args(encoder, settings.crf, &settings.preset));
        }
        ExportFormat::AlphaMov => {
            // ProRes 4444 with alpha. Pad odd comps to even with
            // transparent black so the alpha edge stays clean.
            let vf = match settings.target_resolution {
                Some(_) => scale_filter(comp.width, comp.height, settings.target_resolution),
                None => "pad=ceil(iw/2)*2:ceil(ih/2)*2:color=black@0".to_string(),
            };
            cmd.args(["-vf", &vf]);
            cmd.args([
                "-c:v",
                "prores_ks",
                "-profile:v",
                "4444",
                "-pix_fmt",
                "yuva444p10le",
                "-vendor",
                "apl0",
            ]);
        }
        ExportFormat::Gif => {
            // Single-pass palette: split, generate an optimised
            // palette from the stream, apply it. fps is capped
            // at 30 (frames are dropped by the fps filter; the
            // renderer still renders every comp frame).
            let gif_fps = comp.fps.min(30.0).max(1.0);
            let scale = match settings.target_resolution {
                Some(_) => scale_filter(comp.width, comp.height, settings.target_resolution),
                None => "null".to_string(),
            };
            let vf = format!(
                "fps={gif_fps},{scale},split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5"
            );
            cmd.args(["-vf", &vf]);
            cmd.args(["-c:v", "gif", "-loop", "0"]);
        }
        ExportFormat::PngSequence | ExportFormat::AlphaPngSequence => {
            return Err(MediaError::ExportFailed(
                "PNG連番はFFmpegを使いません".into(),
            ));
        }
    }
    if wav_path.is_some() {
        if settings.loudnorm {
            // Single-pass loudnorm to -14 LUFS / -1.5 dBTP /
            // LRA 11 (YouTube target, same as Kirihari);
            // loudnorm upsamples to 192kHz internally.
            // aformat pins the channel layout: FFmpeg 4.4's
            // loudnorm emits an unknown layout and the following
            // aresample fails to negotiate ("Cannot select
            // channel layout"); newer FFmpeg accepts it too.
            cmd.args([
                "-af",
                "loudnorm=I=-14:TP=-1.5:LRA=11,aformat=channel_layouts=stereo,aresample=48000",
            ]);
        }
        match settings.format {
            ExportFormat::AlphaMov => {
                // PCM in MOV (edit-friendly, no AAC priming
                // offset). No -shortest: the WAV is already cut
                // to the exact frame range.
                cmd.args(["-c:a", "pcm_s16le"]);
            }
            _ => {
                cmd.args([
                    "-c:a",
                    "aac",
                    "-b:a",
                    &format!("{}k", settings.audio_bitrate_kbps),
                    "-shortest",
                ]);
            }
        }
    }
    if settings.format == ExportFormat::Mp4 {
        cmd.args(["-movflags", "+faststart"]);
    }
    cmd.arg(out_path);
    cmd.stdin(Stdio::piped());
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::piped());
    cmd.spawn()
        .map_err(|e| MediaError::Io(format!("FFmpegを起動できません: {e}")))
}

fn finish_ffmpeg(
    child: Child,
    wav_path: &Option<PathBuf>,
    out_path: &Path,
    cancelled: bool,
) -> Result<(), MediaError> {
    let output = child
        .wait_with_output()
        .map_err(|e| MediaError::Io(e.to_string()))?;
    if let Some(wav) = wav_path {
        let _ = std::fs::remove_file(wav);
    }
    if cancelled {
        let _ = std::fs::remove_file(out_path);
        return Err(MediaError::Cancelled);
    }
    if !output.status.success() {
        return Err(MediaError::ExportFailed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

/// Where rendered RGBA frames go: an FFmpeg child's stdin for
/// single-file formats, or `frame_00000.png`-style files in a
/// folder for PNG sequences (numbered from 0 within the
/// exported range). Pre-existing sequence files with the same
/// names are overwritten; extra files from an earlier, longer
/// export are left alone (AE behaviour).
enum FrameSink {
    Ffmpeg {
        child: Child,
        stdin: std::process::ChildStdin,
        wav_path: Option<PathBuf>,
    },
    PngSequence {
        dir: PathBuf,
        width: u32,
        height: u32,
        target_resolution: Option<(u32, u32)>,
        written: Vec<PathBuf>,
    },
}

impl FrameSink {
    fn create(
        tools: &FfmpegTools,
        comp: &Composition,
        settings: &ExportSettings,
        encoder: &str,
        wav_path: Option<PathBuf>,
        out_path: &Path,
    ) -> Result<FrameSink, MediaError> {
        if settings.format.is_sequence() {
            if out_path.is_file() {
                return Err(MediaError::ExportFailed(format!(
                    "PNG連番の出力先はフォルダです: {}",
                    out_path.display()
                )));
            }
            std::fs::create_dir_all(out_path).map_err(|e| {
                MediaError::Io(format!("{} を作成できません: {e}", out_path.display()))
            })?;
            Ok(FrameSink::PngSequence {
                dir: out_path.to_path_buf(),
                width: comp.width,
                height: comp.height,
                target_resolution: settings.target_resolution,
                written: Vec::new(),
            })
        } else {
            let mut child = spawn_ffmpeg(tools, comp, settings, encoder, &wav_path, out_path)?;
            let stdin = child.stdin.take().ok_or_else(|| {
                MediaError::ExportFailed("ffmpegの標準入力を開けません".into())
            })?;
            Ok(FrameSink::Ffmpeg {
                child,
                stdin,
                wav_path,
            })
        }
    }

    /// Write the `seq_index`-th exported frame (0-based within
    /// the range) as comp-sized RGBA8.
    fn write_frame(&mut self, seq_index: usize, rgba: &[u8]) -> Result<(), String> {
        match self {
            FrameSink::Ffmpeg { stdin, .. } => stdin
                .write_all(rgba)
                .map_err(|e| format!("FFmpegへの書き込みに失敗: {e}")),
            FrameSink::PngSequence {
                dir,
                width,
                height,
                target_resolution,
                written,
            } => {
                let (bytes, w, h) = match target_resolution {
                    Some((tw, th)) if (*tw, *th) != (*width, *height) => (
                        resize_rgba_cover(rgba, *width, *height, *tw, *th),
                        *tw,
                        *th,
                    ),
                    _ => (rgba.to_vec(), *width, *height),
                };
                let path = dir.join(format!("frame_{seq_index:05}.png"));
                let img = image::RgbaImage::from_raw(w, h, bytes)
                    .ok_or_else(|| "PNG変換に失敗".to_string())?;
                img.save(&path).map_err(|e| e.to_string())?;
                written.push(path);
                Ok(())
            }
        }
    }

    /// Finish the export. On cancel/failure the partial output
    /// is removed: the single file for FFmpeg formats, or the
    /// sequence frames written by this run (folder and
    /// pre-existing files stay).
    fn finish(self, out_path: &Path, cancelled: bool) -> Result<(), MediaError> {
        match self {
            FrameSink::Ffmpeg {
                child,
                stdin,
                wav_path,
            } => {
                drop(stdin);
                finish_ffmpeg(child, &wav_path, out_path, cancelled)
            }
            FrameSink::PngSequence { written, .. } => {
                if cancelled {
                    for path in &written {
                        let _ = std::fs::remove_file(path);
                    }
                    return Err(MediaError::Cancelled);
                }
                Ok(())
            }
        }
    }

    /// Remove partial output after a failure (same policy as
    /// cancel), best effort.
    fn discard(self, out_path: &Path) {
        match self {
            FrameSink::Ffmpeg {
                child,
                stdin,
                wav_path,
            } => {
                drop(stdin);
                let _ = finish_ffmpeg(child, &wav_path, out_path, true);
            }
            FrameSink::PngSequence { written, .. } => {
                for path in &written {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }
}

/// Cover-scale + centre-crop RGBA8 to `tw`x`th` (sequence
/// equivalent of the FFmpeg scale filter used for video).
fn resize_rgba_cover(rgba: &[u8], w: u32, h: u32, tw: u32, th: u32) -> Vec<u8> {
    let frame = kasane_render::Frame::from_rgba8(w, h, rgba);
    let scale = (tw as f64 / w.max(1) as f64).max(th as f64 / h.max(1) as f64);
    let sw = ((w as f64 * scale).ceil() as u32).max(tw);
    let sh = ((h as f64 * scale).ceil() as u32).max(th);
    let scaled = frame.scaled(sw, sh);
    let mut out = kasane_render::Frame::new(tw, th);
    let ox = (sw - tw) / 2;
    let oy = (sh - th) / 2;
    for y in 0..th {
        for x in 0..tw {
            out.set_pixel(x, y, scaled.pixel(x + ox, y + oy));
        }
    }
    out.to_rgba8()
}

/// Sequential export in `settings.format`. `progress(done,
/// total)` is called per frame (total = frames in the exported
/// range); set `cancel` to abort (partial output is removed).
fn export_once(
    tools: &FfmpegTools,
    project: &Project,
    comp_id: Id,
    provider: &mut MediaProvider,
    out_path: &Path,
    settings: &ExportSettings,
    encoder: &str,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(), MediaError> {
    let comp = comp_or_err(project, comp_id)?;
    let range = resolve_range(&comp, settings)?;
    let total = (range.1 - range.0) as usize;
    let project = effective_project(project, settings);
    // Export always reads originals, never proxies.
    let saved_use_proxies = provider.use_proxies;
    provider.use_proxies = false;
    let result = (|| {
        let wav_path = prepare_wav(
            tools,
            &project,
            &comp,
            out_path,
            settings,
            range,
            &mut provider.audio_cache,
        )?;
        let mut sink = FrameSink::create(tools, &comp, settings, encoder, wav_path, out_path)?;
        let mut cancelled = false;
        let mut failure: Option<MediaError> = None;
        for seq in 0..total {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            let frame_idx = range.0 + seq as i64;
            let frame = match render_frame(
                &project,
                comp_id,
                frame_idx as f64,
                provider,
                RenderOptions {
                    scale: 1.0,
                    motion_blur: None,
                },
            ) {
                Some(f) => f,
                None => {
                    failure = Some(MediaError::Io("レンダリングに失敗".into()));
                    break;
                }
            };
            if let Err(e) = sink.write_frame(seq, &frame.to_rgba8()) {
                failure = Some(MediaError::ExportFailed(e));
                break;
            }
            progress(seq + 1, total);
        }
        if let Some(err) = failure {
            if settings.format.is_sequence() {
                sink.discard(out_path);
                Err(err)
            } else {
                // For an FFmpeg write failure the child's stderr
                // is usually the root cause.
                match sink.finish(out_path, false) {
                    Err(MediaError::ExportFailed(stderr)) if !stderr.trim().is_empty() => {
                        let _ = std::fs::remove_file(out_path);
                        Err(MediaError::ExportFailed(stderr))
                    }
                    _ => {
                        let _ = std::fs::remove_file(out_path);
                        Err(err)
                    }
                }
            }
        } else {
            sink.finish(out_path, cancelled)
        }
    })();
    provider.use_proxies = saved_use_proxies;
    result
}

/// Frame-parallel export in `settings.format`.
///
/// `workers` render threads each own a fresh [`MediaProvider`]
/// (built from a clone of `tools`), render frames pulled from a
/// shared counter, and hand RGBA buffers to the calling thread,
/// which writes them strictly in frame order.
/// `workers == 0` means `available_parallelism`.
///
/// Memory is bounded: a worker may not start a frame more than
/// `workers * 2` frames ahead of the frame currently being
/// written, so at most `workers * 2` RGBA buffers (plus each
/// worker's render working set) are in flight — e.g. 8 workers at
/// 1920x1080 hold at most 16 x 8.3 MB of finished frames.
///
/// `progress(done, total)` is called on the calling thread as
/// frames are written, in order. Setting `cancel` stops workers
/// at the next frame boundary (a frame already rendering
/// finishes), removes the partial output and returns
/// [`MediaError::Cancelled`].
fn export_parallel_once(
    tools: &FfmpegTools,
    project: &Project,
    comp_id: Id,
    out_path: &Path,
    settings: &ExportSettings,
    encoder: &str,
    workers: usize,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(), MediaError> {
    let comp = comp_or_err(project, comp_id)?;
    let range = resolve_range(&comp, settings)?;
    let total = (range.1 - range.0) as usize;
    let project_cow = effective_project(project, settings);
    let project = &*project_cow;
    let workers = if workers == 0 {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
    } else {
        workers
    }
    .clamp(1, 32)
    .min(total);
    let in_flight_cap = workers * 2;

    // Audio mixdown on a throwaway provider (workers build their
    // own; the caller's provider is not involved at all).
    let mut audio_provider = MediaProvider::new(Some(tools.clone()));
    let wav_path = prepare_wav(
        tools,
        project,
        &comp,
        out_path,
        settings,
        range,
        &mut audio_provider.audio_cache,
    )?;
    drop(audio_provider);

    let mut sink = FrameSink::create(tools, &comp, settings, encoder, wav_path, out_path)?;

    let next_index = AtomicUsize::new(0);
    let next_write = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    // Gate for the in-flight bound: workers wait here while they
    // are too far ahead of the writer.
    let gate = Mutex::new(());
    let gate_cv = Condvar::new();
    let (tx, rx) = mpsc::sync_channel::<(usize, Result<Vec<u8>, String>)>(in_flight_cap);

    let mut written = 0usize;
    let mut failure: Option<MediaError> = None;
    let mut write_failed = false;

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let next_index = &next_index;
            let next_write = &next_write;
            let stop = &stop;
            let gate = &gate;
            let gate_cv = &gate_cv;
            scope.spawn(move || {
                let mut provider = MediaProvider::new(Some(tools.clone()));
                loop {
                    if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let idx = next_index.fetch_add(1, Ordering::Relaxed);
                    if idx >= total {
                        return;
                    }
                    // Bounded lookahead: do not start rendering
                    // more than in_flight_cap frames ahead of the
                    // writer. The frame the writer needs next is
                    // always already claimed by some worker (claims
                    // are in order), so this cannot deadlock.
                    {
                        let mut guard = gate.lock().unwrap_or_else(|e| e.into_inner());
                        while idx >= next_write.load(Ordering::Relaxed) + in_flight_cap
                            && !stop.load(Ordering::Relaxed)
                            && !cancel.load(Ordering::Relaxed)
                        {
                            let (g, _) = gate_cv
                                .wait_timeout(guard, Duration::from_millis(50))
                                .unwrap();
                            guard = g;
                        }
                    }
                    if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let result = render_frame(
                        project,
                        comp_id,
                        (range.0 + idx as i64) as f64,
                        &mut provider,
                        RenderOptions {
                            scale: 1.0,
                            motion_blur: None,
                        },
                    )
                    .map(|frame| frame.to_rgba8())
                    .ok_or_else(|| "レンダリングに失敗".to_string());
                    if tx.send((idx, result)).is_err() {
                        return;
                    }
                }
            });
        }
        // Only worker clones of tx remain: rx disconnects when all
        // workers have exited.
        drop(tx);

        let mut pending: HashMap<usize, Vec<u8>> = HashMap::new();
        loop {
            if written >= total {
                break;
            }
            if failure.is_none() && cancel.load(Ordering::Relaxed) {
                failure = Some(MediaError::Cancelled);
                stop.store(true, Ordering::Relaxed);
                gate_cv.notify_all();
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok((idx, result)) => match result {
                    Ok(bytes) => {
                        if failure.is_none() {
                            pending.insert(idx, bytes);
                            while let Some(bytes) = pending.remove(&written) {
                                if sink.write_frame(written, &bytes).is_err() {
                                    write_failed = true;
                                    stop.store(true, Ordering::Relaxed);
                                    gate_cv.notify_all();
                                    break;
                                }
                                written += 1;
                                next_write.store(written, Ordering::Relaxed);
                                gate_cv.notify_all();
                                progress(written, total);
                            }
                            if write_failed {
                                // Drain remaining results until the
                                // workers notice `stop` and exit.
                                failure = Some(MediaError::ExportFailed(
                                    "書き出し先への書き込みに失敗".into(),
                                ));
                            }
                        }
                        // On failure: discard, keep draining so
                        // workers blocked on the bounded channel
                        // can exit.
                    }
                    Err(msg) => {
                        if failure.is_none() {
                            failure = Some(MediaError::Io(msg));
                            stop.store(true, Ordering::Relaxed);
                            gate_cv.notify_all();
                        }
                    }
                },
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // Loop re-checks cancel; workers may simply be
                    // rendering a slow frame.
                    if failure.is_some() && next_index.load(Ordering::Relaxed) >= total {
                        // All frames claimed; if every worker has
                        // exited the channel will disconnect. Keep
                        // waiting for that (or in-flight results).
                        continue;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        // Scope exit joins the workers. If we broke out because
        // all frames are written, workers see idx >= total (or
        // stop) and exit; set stop so gate-waiters wake at once.
        stop.store(true, Ordering::Relaxed);
        gate_cv.notify_all();
    });

    if let Some(err) = failure {
        // Clean up partial output, then report our error
        // (cancel / render failure / write failure). For an
        // FFmpeg write failure the child's stderr is usually
        // the root cause.
        let cancelled = matches!(err, MediaError::Cancelled);
        if settings.format.is_sequence() {
            sink.discard(out_path);
            return Err(err);
        }
        match sink.finish(out_path, cancelled) {
            Err(MediaError::ExportFailed(stderr))
                if write_failed && !stderr.trim().is_empty() =>
            {
                let _ = std::fs::remove_file(out_path);
                return Err(MediaError::ExportFailed(stderr));
            }
            _ => {
                if !cancelled {
                    let _ = std::fs::remove_file(out_path);
                }
                return Err(err);
            }
        }
    }
    if written < total {
        sink.discard(out_path);
        return Err(MediaError::Io(format!(
            "書き出しが途中で終了しました（{written}/{total}フレーム）"
        )));
    }
    sink.finish(out_path, false)
}

/// Picks the encoder for `settings` from what ffmpeg offers.
fn choose_encoder(
    tools: &FfmpegTools,
    settings: &ExportSettings,
) -> Result<(String, std::collections::HashSet<String>), MediaError> {
    let available = list_encoders(tools)?;
    let encoder = pick_encoder(&available, settings.encoder.as_deref()).ok_or_else(|| {
        MediaError::ExportFailed(
            "利用できるH.264エンコーダがありません（h264_qsv / h264_nvenc / libx264）".into(),
        )
    })?;
    Ok((encoder, available))
}

/// Export `comp_id` in `settings.format` (sequential render;
/// name kept from when MP4 was the only format). For MP4 the
/// encoder is auto-selected QSV → NVENC → libx264 unless
/// `settings.encoder` names one; a hardware failure retries
/// once with libx264 and the report says so (Kirihari's
/// behaviour). Other formats report their fixed encoder
/// ("png" / "gif" / "prores_ks"). Cancellation removes the
/// partial output and never retries.
pub fn export_mp4(
    tools: &FfmpegTools,
    project: &Project,
    comp_id: Id,
    provider: &mut MediaProvider,
    out_path: &Path,
    settings: &ExportSettings,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<ExportReport, MediaError> {
    if settings.format != ExportFormat::Mp4 {
        export_once(
            tools,
            project,
            comp_id,
            provider,
            out_path,
            settings,
            settings.format.report_encoder(),
            cancel,
            progress,
        )?;
        return Ok(ExportReport {
            encoder: settings.format.report_encoder().into(),
            retried_with_cpu: false,
            output_path: out_path.to_path_buf(),
        });
    }
    let (encoder, available) = choose_encoder(tools, settings)?;
    match export_once(
        tools, project, comp_id, provider, out_path, settings, &encoder, cancel, progress,
    ) {
        Ok(()) => Ok(ExportReport {
            encoder,
            retried_with_cpu: false,
            output_path: out_path.to_path_buf(),
        }),
        Err(MediaError::Cancelled) => Err(MediaError::Cancelled),
        Err(first) => {
            if should_retry_cpu(&encoder, &available, cancel.load(Ordering::Relaxed)) {
                export_once(
                    tools, project, comp_id, provider, out_path, settings, "libx264", cancel,
                    progress,
                )?;
                Ok(ExportReport {
                    encoder: "libx264".into(),
                    retried_with_cpu: true,
                    output_path: out_path.to_path_buf(),
                })
            } else {
                Err(first)
            }
        }
    }
}

/// Frame-parallel export with the same encoder selection and
/// libx264 fallback as [`export_mp4`]. Note the fallback
/// re-renders from frame 0 (rendering and encoding are separate
/// stages; a hardware encoder usually fails at startup, before
/// many frames are rendered).
pub fn export_mp4_parallel(
    tools: &FfmpegTools,
    project: &Project,
    comp_id: Id,
    out_path: &Path,
    settings: &ExportSettings,
    workers: usize,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<ExportReport, MediaError> {
    if settings.format != ExportFormat::Mp4 {
        export_parallel_once(
            tools,
            project,
            comp_id,
            out_path,
            settings,
            settings.format.report_encoder(),
            workers,
            cancel,
            progress,
        )?;
        return Ok(ExportReport {
            encoder: settings.format.report_encoder().into(),
            retried_with_cpu: false,
            output_path: out_path.to_path_buf(),
        });
    }
    let (encoder, available) = choose_encoder(tools, settings)?;
    match export_parallel_once(
        tools, project, comp_id, out_path, settings, &encoder, workers, cancel, progress,
    ) {
        Ok(()) => Ok(ExportReport {
            encoder,
            retried_with_cpu: false,
            output_path: out_path.to_path_buf(),
        }),
        Err(MediaError::Cancelled) => Err(MediaError::Cancelled),
        Err(first) => {
            if should_retry_cpu(&encoder, &available, cancel.load(Ordering::Relaxed)) {
                export_parallel_once(
                    tools, project, comp_id, out_path, settings, "libx264", workers, cancel,
                    progress,
                )?;
                Ok(ExportReport {
                    encoder: "libx264".into(),
                    retried_with_cpu: true,
                    output_path: out_path.to_path_buf(),
                })
            } else {
                Err(first)
            }
        }
    }
}
