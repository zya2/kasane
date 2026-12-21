//! Kasane media layer: FFmpeg I/O, decoding, text, audio, export.

pub mod audio;
pub mod collect;
pub mod deliver;
pub mod demo;
pub mod demo_v03;
pub mod demo_v04;
pub mod demo_v05;
pub mod demo_v06;
pub mod demo_v07;
pub mod demo_v08;
pub mod demo_v09;
pub mod demo_v10;
pub mod demo_v11;
pub mod export;
pub mod footage;
pub mod interp;
pub mod provider;
pub mod proxy;
pub mod queue;
pub mod masterpiece;
pub mod model_loader;
pub mod repro;
pub mod text;
pub mod tools;
pub mod tracking;

pub use collect::{collect_files, collect_files_report, CollectReport};
pub use deliver::{DeliverPreset, ExportReport, LoudnessReport};
pub use export::{export_mp4, export_mp4_parallel, ExportFormat, ExportSettings};
pub use queue::{JobState, QueueEvent};
pub use model_loader::{load_model, model_info};
pub use interp::{blend_frames, estimate_translation, flow_interpolate};
pub use provider::{freeze_frame_to_png, MediaProvider};
pub use tools::{find_tools, probe_media, FfmpegTools, MediaInfo};

#[derive(Debug)]
pub enum MediaError {
    FfmpegNotFound,
    ProbeFailed(String),
    DecodeFailed(String),
    ExportFailed(String),
    Cancelled,
    Io(String),
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MediaError::FfmpegNotFound => {
                write!(f, "FFmpegが見つかりません（exeと同じフォルダに ffmpeg.exe / ffprobe.exe を置くか、PATHを通してください）")
            }
            MediaError::ProbeFailed(s) => write!(f, "メディア情報を取得できません: {s}"),
            MediaError::DecodeFailed(s) => write!(f, "{s}"),
            MediaError::ExportFailed(s) => write!(f, "書き出しに失敗: {s}"),
            MediaError::Cancelled => write!(f, "書き出しをキャンセルしました"),
            MediaError::Io(s) => write!(f, "{s}"),
        }
    }
}
impl std::error::Error for MediaError {}
