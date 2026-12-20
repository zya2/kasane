//! SourceProvider implementation: image/video/text decoding with
//! small caches. Video frames are extracted with FFmpeg fast seek;
//! sequential export therefore re-seeks per frame (v0.1 limitation,
//! acceptable for short comps).

use crate::audio::AudioData;
use crate::interp;
use crate::text;
use crate::tools::{FileStamp, FfmpegTools};
use kasane_core::*;
use kasane_render::{Frame, SourceProvider};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Cache key for asset-derived data (audit H-15): asset id plus
/// the file identity (path + size + mtime), so swapping an
/// asset's path or replacing the file on disk never serves the
/// old picture.
pub type AssetCacheKey = (Id, FileStamp);

pub fn asset_cache_key(asset: &Asset) -> AssetCacheKey {
    (asset.id, FileStamp::for_path(Path::new(&asset.path)))
}

/// Which frame of a video asset a cached entry holds: an
/// extracted source frame, or a slow-motion frame interpolated
/// between `floor` and `floor + 1` at `frac_q / 256` of the
/// interval. Quantising the fraction bounds the number of
/// distinct interpolated entries per frame pair (motion-blur
/// samples and time-remap curves revisit near-identical
/// fractions) while keeping the timing error under 1/512 of a
/// frame. `mode`: 0 = frame blend, 1 = optical flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum VideoFrameKey {
    Source(i64),
    Interpolated { floor: i64, frac_q: u16, mode: u8 },
}

/// Slow-motion interpolation mode, mapped from
/// `kasane_core::SlowMoMode` at the layer boundary so this
/// crate does not depend on that enum's derives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InterpMode {
    Blend,
    Flow,
}

impl InterpMode {
    fn cache_tag(self) -> u8 {
        match self {
            InterpMode::Blend => 0,
            InterpMode::Flow => 1,
        }
    }
}

/// Split a fractional source frame into `(floor, frac_q)` for
/// interpolation, or `None` when it is (near-)integral and the
/// plain source frame should be served: fraction within 0.001
/// of either neighbouring integer. Negative frames clamp to 0
/// (extraction already clamps seek time to 0).
fn slowmo_split(source_frame: f64) -> Option<(i64, u16)> {
    if !source_frame.is_finite() {
        return None;
    }
    let src = source_frame.max(0.0);
    let floor = src.floor();
    let frac = src - floor;
    if frac <= 0.001 || frac >= 0.999 {
        return None;
    }
    let frac_q = (frac * 256.0).round().clamp(1.0, 255.0) as u16;
    Some((floor as i64, frac_q))
}

pub struct MediaProvider {
    pub tools: Option<FfmpegTools>,
    /// When true, video frames are extracted from the asset's
    /// proxy file (see [`crate::proxy`]) when one exists,
    /// scaled back to the asset dimensions so layer geometry
    /// does not change. Preview only: export forces this off.
    pub use_proxies: bool,
    images: HashMap<AssetCacheKey, Arc<Frame>>,
    video_frames: HashMap<(AssetCacheKey, VideoFrameKey), Arc<Frame>>,
    text_cache: HashMap<u64, (TextData, Option<i64>, Arc<Frame>)>,
    /// Decoded audio per asset id. Entries carry their source
    /// [`FileStamp`] and are re-decoded when the asset's file
    /// changes (see `audio::mix_comp_audio` /
    /// [`MediaProvider::audio_for`]).
    pub audio_cache: HashMap<Id, AudioData>,
    /// Loaded 3D model scenes (None = load failed, cached so a
    /// broken file is not re-parsed every frame).
    models: HashMap<AssetCacheKey, Option<Arc<ModelScene>>>,
}

impl MediaProvider {
    pub fn new(tools: Option<FfmpegTools>) -> MediaProvider {
        MediaProvider {
            tools,
            use_proxies: false,
            images: HashMap::new(),
            video_frames: HashMap::new(),
            text_cache: HashMap::new(),
            audio_cache: HashMap::new(),
            models: HashMap::new(),
        }
    }

    pub fn clear_caches(&mut self) {
        self.images.clear();
        self.video_frames.clear();
        self.text_cache.clear();
        self.audio_cache.clear();
        self.models.clear();
    }

    /// Decoded audio for `asset`, re-decoding when the cached
    /// entry came from a different file (path swap / replaced
    /// file). Prefer this over poking `audio_cache` directly.
    pub fn audio_for(&mut self, asset: &Asset) -> Option<&AudioData> {
        let stamp = FileStamp::for_path(Path::new(&asset.path));
        let fresh = self
            .audio_cache
            .get(&asset.id)
            .map(|d| d.source.as_ref() == Some(&stamp))
            .unwrap_or(false);
        if !fresh {
            let tools = self.tools.as_ref()?;
            let data = crate::audio::decode_audio(tools, Path::new(&asset.path)).ok()?;
            self.audio_cache.insert(asset.id, data);
        }
        self.audio_cache.get(&asset.id)
    }

    fn image_frame(&mut self, asset: &Asset) -> Option<Arc<Frame>> {
        let key = asset_cache_key(asset);
        if let Some(f) = self.images.get(&key) {
            return Some(f.clone());
        }
        let frame = Arc::new(decode_image(self.tools.as_ref(), Path::new(&asset.path))?);
        self.images.insert(key, frame.clone());
        Some(frame)
    }

    /// Resolve the actual source file: the proxy when enabled
    /// and present, otherwise the asset itself. Returns the
    /// path, whether it is a proxy, and the cache key following
    /// the file actually read, so toggling proxies or
    /// regenerating one never serves stale frames.
    fn resolve_video_source(&self, asset: &Asset) -> (PathBuf, bool, AssetCacheKey) {
        let proxy: Option<PathBuf> = if self.use_proxies {
            let p = crate::proxy::proxy_path_for(Path::new(&asset.path));
            if crate::proxy::proxy_exists(Path::new(&asset.path)) {
                Some(p)
            } else {
                None
            }
        } else {
            None
        };
        let is_proxy = proxy.is_some();
        let source_path = proxy.unwrap_or_else(|| PathBuf::from(&asset.path));
        let key = (asset.id, FileStamp::for_path(&source_path));
        (source_path, is_proxy, key)
    }

    /// Insert into the video-frame cache, capping by
    /// approximate bytes: 96 cached 1080p f32 frames would be
    /// >3 GB. Sequential export only revisits nearby frames
    /// (motion blur / echo / slow motion), so a few large
    /// frames do. Interpolated frames share the same budget.
    fn cache_video_frame(
        &mut self,
        asset: &Asset,
        key: (AssetCacheKey, VideoFrameKey),
        frame: Arc<Frame>,
    ) {
        let frame_bytes = (asset.width as usize * asset.height as usize * 16).max(1);
        let max_entries = (96 * 1024 * 1024 / frame_bytes).clamp(4, 96);
        if self.video_frames.len() >= max_entries {
            self.video_frames.clear();
        }
        self.video_frames.insert(key, frame);
    }

    /// Extract (or fetch from cache) the exact integer source
    /// frame `frame` from an already-resolved source file.
    fn video_frame_exact(
        &mut self,
        asset: &Asset,
        source_path: &Path,
        is_proxy: bool,
        asset_key: &AssetCacheKey,
        frame: i64,
        comp_fps: f64,
    ) -> Option<Arc<Frame>> {
        let key = (asset_key.clone(), VideoFrameKey::Source(frame));
        if let Some(f) = self.video_frames.get(&key) {
            return Some(f.clone());
        }
        let tools = self.tools.as_ref()?;
        // Source time is in comp frames: a 60fps clip in a 30fps
        // comp plays at real speed, not half speed. Seek to the
        // integer frame's time so a cache key always means the
        // same extracted picture.
        let fps = if comp_fps > 0.0 { comp_fps } else { 30.0 };
        let sec = (frame.max(0) as f64 / fps).max(0.0);
        // Proxy frames are scaled back to the asset dimensions
        // during extraction, so the returned frame size (and
        // therefore layer geometry) is identical either way.
        let frame_img = Arc::new(if is_proxy {
            extract_video_frame_scaled(tools, source_path, sec, asset.width, asset.height)?
        } else {
            extract_video_frame(tools, source_path, sec, asset.width, asset.height)?
        });
        self.cache_video_frame(asset, key, frame_img.clone());
        Some(frame_img)
    }

    fn video_frame(
        &mut self,
        asset: &Asset,
        source_frame: f64,
        comp_fps: f64,
    ) -> Option<Arc<Frame>> {
        let (source_path, is_proxy, asset_key) = self.resolve_video_source(asset);
        let frame = if source_frame.is_finite() {
            source_frame.round() as i64
        } else {
            0
        };
        self.video_frame_exact(
            asset,
            &source_path,
            is_proxy,
            &asset_key,
            frame,
            comp_fps,
        )
    }

    /// Slow-motion frame: at a non-integral source frame,
    /// interpolate between the floor and ceil source frames
    /// (frame blend or optical flow); integral frames are
    /// served exactly like [`MediaProvider::video_frame`]. If
    /// one neighbour cannot be extracted (e.g. ceil is past the
    /// end of the clip) the other neighbour is served instead
    /// of failing the layer.
    fn video_frame_slowmo(
        &mut self,
        asset: &Asset,
        source_frame: f64,
        comp_fps: f64,
        mode: InterpMode,
    ) -> Option<Arc<Frame>> {
        let Some((floor, frac_q)) = slowmo_split(source_frame) else {
            return self.video_frame(asset, source_frame, comp_fps);
        };
        let (source_path, is_proxy, asset_key) = self.resolve_video_source(asset);
        let key = (
            asset_key.clone(),
            VideoFrameKey::Interpolated {
                floor,
                frac_q,
                mode: mode.cache_tag(),
            },
        );
        if let Some(f) = self.video_frames.get(&key) {
            return Some(f.clone());
        }
        let a = self.video_frame_exact(
            asset,
            &source_path,
            is_proxy,
            &asset_key,
            floor,
            comp_fps,
        );
        let b = self.video_frame_exact(
            asset,
            &source_path,
            is_proxy,
            &asset_key,
            floor + 1,
            comp_fps,
        );
        let (a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => return Some(a),
            (None, Some(b)) => return Some(b),
            (None, None) => return None,
        };
        let u = frac_q as f64 / 256.0;
        let frame = Arc::new(match mode {
            InterpMode::Blend => interp::blend_frames(&a, &b, u),
            InterpMode::Flow => interp::flow_interpolate(&a, &b, u),
        });
        self.cache_video_frame(asset, key, frame.clone());
        Some(frame)
    }

}

impl SourceProvider for MediaProvider {
    fn layer_frame(
        &mut self,
        project: &Project,
        comp: &Composition,
        layer: &Layer,
        t: f64,
    ) -> Option<Arc<Frame>> {
        match &layer.kind {
            LayerKind::Image { asset } => {
                let asset = project.asset(*asset)?.clone();
                self.image_frame(&asset)
            }
            LayerKind::Video { asset, .. } => {
                let src = layer.source_frame_at(t);
                let asset = project.asset(*asset)?.clone();
                match layer.slowmo {
                    SlowMoMode::Off => self.video_frame(&asset, src, comp.fps),
                    SlowMoMode::FrameBlend => {
                        self.video_frame_slowmo(&asset, src, comp.fps, InterpMode::Blend)
                    }
                    SlowMoMode::OpticalFlow => {
                        self.video_frame_slowmo(&asset, src, comp.fps, InterpMode::Flow)
                    }
                }
            }
            LayerKind::Text(data) => {
                // Hash key + equality check on hit, instead of
                // formatting the whole TextData with {:?} per call
                // (per layer, per motion-blur sample, per frame).
                let progress = if data.animator.enabled {
                    Some((data.animator.progress.eval(t) * 10.0).round() as i64)
                } else {
                    None
                };
                let key = text_hash(data, progress);
                if let Some((cached, cached_progress, f)) = self.text_cache.get(&key) {
                    if cached == data && *cached_progress == progress {
                        return Some(f.clone());
                    }
                }
                let frame = Arc::new(match progress {
                    Some(_) => {
                        text::rasterize_animated_text(data, data.animator.progress.eval(t))?
                    }
                    None => text::rasterize_text(data)?,
                });
                if self.text_cache.len() > 96 {
                    self.text_cache.clear();
                }
                self.text_cache
                    .insert(key, (data.clone(), progress, frame.clone()));
                Some(frame)
            }
            _ => None,
        }
    }

    fn model_scene(&mut self, asset: &Asset) -> Option<Arc<ModelScene>> {
        let key = asset_cache_key(asset);
        if let Some(cached) = self.models.get(&key) {
            return cached.clone();
        }
        let loaded = crate::model_loader::load_model(Path::new(&asset.path))
            .ok()
            .map(Arc::new);
        if self.models.len() > 32 {
            self.models.clear();
        }
        self.models.insert(key, loaded.clone());
        loaded
    }

    fn asset_frame(
        &mut self,
        _project: &Project,
        comp: &Composition,
        asset: &Asset,
        t: f64,
    ) -> Option<Arc<Frame>> {
        match asset.kind {
            AssetKind::Image => {
                let asset = asset.clone();
                self.image_frame(&asset)
            }
            AssetKind::Video => {
                let asset = asset.clone();
                // Environment video loops over its duration.
                let fps = if comp.fps > 0.0 { comp.fps } else { 30.0 };
                let dur_frames = asset.duration_sec * fps;
                let src = if dur_frames > 1.0 {
                    t.rem_euclid(dur_frames)
                } else {
                    t
                };
                self.video_frame(&asset, src, comp.fps)
            }
            _ => None,
        }
    }
}

pub fn decode_image(tools: Option<&FfmpegTools>, path: &Path) -> Option<Frame> {
    if let Ok(img) = image::open(path) {
        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        return Some(Frame::from_rgba8(w, h, rgba.as_raw()));
    }
    // Fallback: FFmpeg handles webp/bmp/etc.
    let tools = tools?;
    let info = crate::tools::probe_media(tools, path).ok()?;
    extract_video_frame(tools, path, 0.0, info.width, info.height)
}

pub fn extract_video_frame(
    tools: &FfmpegTools,
    path: &Path,
    sec: f64,
    width: u32,
    height: u32,
) -> Option<Frame> {
    extract_frame_impl(tools, path, sec, width, height, false)
}

/// Like [`extract_video_frame`], but scales the decoded frame to
/// exactly `width`x`height` in FFmpeg. Used for proxies: the
/// low-resolution proxy is scaled back to the asset dimensions
/// so layer geometry matches the original.
pub fn extract_video_frame_scaled(
    tools: &FfmpegTools,
    path: &Path,
    sec: f64,
    width: u32,
    height: u32,
) -> Option<Frame> {
    extract_frame_impl(tools, path, sec, width, height, true)
}

fn extract_frame_impl(
    tools: &FfmpegTools,
    path: &Path,
    sec: f64,
    width: u32,
    height: u32,
    scale: bool,
) -> Option<Frame> {
    if width == 0 || height == 0 {
        return None;
    }
    let mut cmd = tools.ffmpeg_command();
    cmd.args(["-v", "error", "-ss", &format!("{:.4}", sec.max(0.0)), "-i"])
        .arg(path)
        .args(["-frames:v", "1"]);
    if scale {
        cmd.args(["-vf", &format!("scale={width}:{height}:flags=bilinear")]);
    }
    let output = cmd
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .output()
        .ok()?;
    let expected = (width * height * 4) as usize;
    if output.stdout.len() < expected {
        return None;
    }
    Some(Frame::from_rgba8(width, height, &output.stdout[..expected]))
}

/// Extract a single frame at `sec` from a video asset and
/// write it as a PNG — the freeze-frame background plate for
/// plate compositing (clean-plate removal, set extension).
/// Parent directories of `out` are created. The frame goes
/// through the usual 8-bit RGBA extraction, so >8-bit sources
/// are truncated to 8 bits in the plate.
pub fn freeze_frame_to_png(
    tools: &FfmpegTools,
    asset_path: &Path,
    sec: f64,
    out: &Path,
) -> Result<(), crate::MediaError> {
    if !sec.is_finite() {
        return Err(crate::MediaError::DecodeFailed(
            "フリーズフレームの時刻が不正です".into(),
        ));
    }
    let info = crate::tools::probe_media(tools, asset_path)?;
    if info.width == 0 || info.height == 0 {
        return Err(crate::MediaError::DecodeFailed(format!(
            "{} の映像サイズを取得できません",
            asset_path.display()
        )));
    }
    let frame = extract_video_frame(tools, asset_path, sec.max(0.0), info.width, info.height)
        .ok_or_else(|| {
            crate::MediaError::DecodeFailed(format!(
                "{} のフレーム（{:.3}秒）を取得できません",
                asset_path.display(),
                sec.max(0.0)
            ))
        })?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| crate::MediaError::Io(e.to_string()))?;
        }
    }
    save_png(&frame, out)
}

pub fn save_png(frame: &Frame, path: &Path) -> Result<(), crate::MediaError> {
    let img = image::RgbaImage::from_raw(frame.width, frame.height, frame.to_rgba8())
        .ok_or_else(|| crate::MediaError::Io("PNG変換に失敗".into()))?;
    img.save(path)
        .map_err(|e| crate::MediaError::Io(e.to_string()))
}

/// FNV-1a over every TextData field that affects rasterisation.
/// Collisions are harmless: callers verify equality on a hit.
fn text_hash(data: &TextData, progress_bucket: Option<i64>) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x100000001b3);
    };
    for b in data.text.bytes().chain(data.font_family.bytes()) {
        mix(b as u64);
    }
    mix(data.text.len() as u64);
    mix(data.size.to_bits());
    for c in data
        .color
        .iter()
        .chain(data.stroke_color.iter())
        .chain(data.shadow_color.iter())
    {
        mix(c.to_bits());
    }
    mix(data.stroke_width.to_bits());
    mix(data.align as u64);
    mix(data.line_spacing.to_bits());
    mix(data.tracking.to_bits());
    mix(data.shadow_offset[0].to_bits());
    mix(data.shadow_offset[1].to_bits());
    mix(data.shadow_blur.to_bits());
    let a = &data.animator;
    mix(a.enabled as u64);
    mix(a.offset_x.to_bits());
    mix(a.offset_y.to_bits());
    mix(a.opacity_from.to_bits());
    mix(a.scale_from.to_bits());
    mix(a.range_start.to_bits());
    mix(a.range_end.to_bits());
    if let Some(p) = progress_bucket {
        mix(p as u64 ^ 0x9e3779b97f4a7c15);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slowmo_split_quantises_fraction() {
        assert_eq!(slowmo_split(10.0), None);
        assert_eq!(slowmo_split(10.0005), None);
        assert_eq!(slowmo_split(10.9995), None);
        assert_eq!(slowmo_split(10.5), Some((10, 128)));
        assert_eq!(slowmo_split(10.25), Some((10, 64)));
        // Negative frames clamp to frame 0, which is integral.
        assert_eq!(slowmo_split(-3.5), None);
        assert_eq!(slowmo_split(f64::NAN), None);
    }

    #[test]
    fn interpolated_cache_key_never_collides_with_source() {
        let src = VideoFrameKey::Source(10);
        let blend = VideoFrameKey::Interpolated {
            floor: 10,
            frac_q: 128,
            mode: InterpMode::Blend.cache_tag(),
        };
        let flow = VideoFrameKey::Interpolated {
            floor: 10,
            frac_q: 128,
            mode: InterpMode::Flow.cache_tag(),
        };
        assert_ne!(src, blend);
        assert_ne!(blend, flow);
    }
}
