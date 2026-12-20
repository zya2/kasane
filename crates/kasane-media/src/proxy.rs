//! Video proxies (Kirihari-style): a low-resolution copy of a
//! video asset used for preview only. Export always reads the
//! original (see `MediaProvider::use_proxies`).
//!
//! Proxy location: a `.kasane-proxy` folder next to the asset,
//! named `<original file name>.proxy.mp4`
//! (e.g. `clip.mp4` → `.kasane-proxy/clip.mp4.proxy.mp4`), so
//! same-stem assets with different extensions never collide.

use crate::tools::FfmpegTools;
use crate::MediaError;
use kasane_core::Asset;
use std::path::{Path, PathBuf};

/// Long-edge cap for proxy video.
pub const PROXY_LONG_EDGE: u32 = 960;

pub fn proxy_path_for(asset_path: &Path) -> PathBuf {
    let dir = asset_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let name = asset_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "asset".to_string());
    dir.join(".kasane-proxy").join(format!("{name}.proxy.mp4"))
}

/// True when a usable proxy exists: non-empty and not older than
/// the source file (a replaced source invalidates its proxy).
pub fn proxy_exists(asset_path: &Path) -> bool {
    let proxy = proxy_path_for(asset_path);
    let Ok(meta) = std::fs::metadata(&proxy) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    if let (Ok(proxy_mtime), Ok(src_meta)) = (meta.modified(), std::fs::metadata(asset_path)) {
        if let Ok(src_mtime) = src_meta.modified() {
            if proxy_mtime < src_mtime {
                return false;
            }
        }
    }
    true
}

/// Generate (or regenerate) the proxy for `asset`: long edge
/// capped at [`PROXY_LONG_EDGE`], libx264 veryfast, no audio.
/// Written to a temp file first and renamed into place, so a
/// failed/interrupted encode never leaves a half proxy that
/// `proxy_exists` would accept. Returns the proxy path.
pub fn generate_proxy(tools: &FfmpegTools, asset: &Asset) -> Result<PathBuf, MediaError> {
    let src = Path::new(&asset.path);
    if !src.is_file() {
        return Err(MediaError::Io(format!(
            "素材ファイルが見つかりません: {}",
            src.display()
        )));
    }
    let out = proxy_path_for(src);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| MediaError::Io(format!("{} を作成できません: {e}", dir.display())))?;
    }
    static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = out.with_extension(format!("tmp-{}-{n}.mp4", std::process::id()));
    // Scale so the long edge is at most 960, aspect preserved,
    // even dimensions for yuv420p (-2). Never upscales.
    let vf = format!(
        "scale=w='if(gt(iw,ih),min({PROXY_LONG_EDGE},iw),-2)':h='if(gt(iw,ih),-2,min({PROXY_LONG_EDGE},ih))'"
    );
    let output = tools
        .ffmpeg_command()
        .args(["-y", "-v", "error", "-i"])
        .arg(src)
        .args([
            "-an",
            "-vf",
            &vf,
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(&tmp)
        .output()
        .map_err(|e| MediaError::Io(format!("FFmpegを起動できません: {e}")))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(MediaError::ExportFailed(format!(
            "プロキシ生成に失敗: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    std::fs::rename(&tmp, &out).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        MediaError::Io(format!("{} への保存に失敗: {e}", out.display()))
    })?;
    Ok(out)
}
