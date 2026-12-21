//! Kasane GUI (egui). Layout: top bar / project panel / comp view /
//! inspector / timeline (+ graph editor). Every control is wired.

use crate::audio_player::AudioPlayer;
use eframe::egui;
use kasane_core::*;
use kasane_media::deliver::{list_encoders, measure_loudness, pick_encoder, ENCODER_PREFERENCE};
use kasane_media::footage::{
    asset_meta, extract_frame_scaled, fmt_bytes, fmt_time, fmt_timecode, source_layer_timing,
    thumbnail_frame_cached, AssetMeta,
};
use kasane_media::queue::{run_export_queue, ExportJob};
use kasane_media::{
    find_tools, probe_media, DeliverPreset, ExportFormat, ExportSettings, FfmpegTools, JobState,
    LoudnessReport, MediaProvider, QueueEvent,
};
use kasane_render::{projected_corners, render_frame, RenderOptions, SourceProvider};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Kirihari accent blue (deliver preset cards / queue / page bar).
pub const ACCENT: egui::Color32 = egui::Color32::from_rgb(38, 128, 235);
pub const TEXT_DIM: egui::Color32 = egui::Color32::from_rgb(154, 154, 154);
pub const PLAYHEAD: egui::Color32 = egui::Color32::from_rgb(229, 72, 77);

pub struct QueueJobUi {
    pub id: u64,
    pub label: String,
    pub out_path: PathBuf,
    pub state: JobState,
    pub progress: f64,
    pub encoder: Option<String>,
    pub loudness: Option<LoudnessReport>,
    pub loudness_error: Option<String>,
    pub project: Project,
    pub comp_id: Id,
    pub settings: ExportSettings,
}

pub enum QueueMsg {
    Event(QueueEvent),
    Report(usize, String, bool),
    Loudness(usize, Result<LoudnessReport, String>),
    AllDone,
}

pub struct QueueRunning {
    pub receiver: mpsc::Receiver<QueueMsg>,
    pub cancel: Arc<AtomicBool>,
    pub stop_all: Arc<AtomicBool>,
    pub job_ids: Vec<u64>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Select,
    Hand,
    Zoom,
    Camera,
    Pen,
    RotoBrush,
    Text,
    Shape,
}
impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "選択ツール (V)",
            Tool::Hand => "手のひらツール (H)",
            Tool::Zoom => "ズームツール (Z)",
            Tool::Camera => "カメラツール (C)",
            Tool::Pen => "ペンツール (G): 選択レイヤーにマスク追加",
            Tool::RotoBrush => "ロトブラシツール (B): ドラッグでアルファマットを塗る",
            Tool::Text => "文字ツール (T): クリックでテキスト追加",
            Tool::Shape => "シェイプツール (Q): クリックでシェイプ追加",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum ViewMode {
    ActiveCamera,
    Front,
    Top,
    Left,
    Right,
    Custom1,
    Custom2,
    Custom3,
}
impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::ActiveCamera => "アクティブカメラ",
            ViewMode::Front => "フロント",
            ViewMode::Top => "トップ",
            ViewMode::Left => "レフト",
            ViewMode::Right => "ライト",
            ViewMode::Custom1 => "カスタムビュー 1",
            ViewMode::Custom2 => "カスタムビュー 2",
            ViewMode::Custom3 => "カスタムビュー 3",
        }
    }
    pub const ALL: [ViewMode; 8] = [
        ViewMode::ActiveCamera, ViewMode::Front, ViewMode::Top, ViewMode::Left,
        ViewMode::Right, ViewMode::Custom1, ViewMode::Custom2, ViewMode::Custom3,
    ];
    pub fn is_3d(self) -> bool { self != ViewMode::ActiveCamera }
}

#[derive(Clone, Copy, PartialEq)]
pub enum LeftTab { Project, Effects }
#[derive(Clone, Copy, PartialEq)]
pub enum RightTab { EffectControls, Character, Info }

/// Action waiting on the unsaved-changes confirmation dialog.
#[derive(Clone)]
pub enum PendingAction {
    New,
    OpenDialog,
    OpenPath(PathBuf),
    Demo,
    DemoV07,
    Quit,
}

/// Named set of effects saved from a layer (effect preset).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct EffectPreset {
    pub name: String,
    pub effects: Vec<Effect>,
}

/// Persisted workspace layout + app settings (workspace.json).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceState {
    pub left_width: f32,
    pub right_width: f32,
    pub timeline_height: f32,
    pub tl_zoom: f32,
    /// Autosave interval in minutes (0 = disabled).
    pub autosave_min: u32,
    pub use_proxies: bool,
    pub hide_shy: bool,
}
impl Default for WorkspaceState {
    fn default() -> Self {
        WorkspaceState {
            left_width: 272.0,
            right_width: 288.0,
            timeline_height: 330.0,
            tl_zoom: 6.0,
            autosave_min: 5,
            use_proxies: false,
            hide_shy: false,
        }
    }
}

/// Per-user data folder for Kasane settings (recent projects,
/// workspace, effect presets, untitled autosave).
/// Windows: %APPDATA%\Kasane, else $XDG_DATA_HOME/kasane or
/// ~/.local/share/kasane. KASANE_DATA_DIR overrides (tests).
pub fn app_data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("KASANE_DATA_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("Kasane");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("kasane");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/kasane");
    }
    std::env::temp_dir().join("kasane-data")
}

#[derive(Clone, Copy, PartialEq)]
pub enum TrackMode {
    Track,
    Stabilize,
    Roto,
}
impl TrackMode {
    pub fn label(self) -> &'static str {
        match self {
            TrackMode::Track => "トラッキング",
            TrackMode::Stabilize => "スタビライズ",
            TrackMode::Roto => "簡易ロト",
        }
    }
}

/// Result delivered from the tracking/roto worker thread.
pub enum TrackMsg {
    Points {
        mode: TrackMode,
        layer_id: Id,
        comp_id: Id,
        in_frame: f64,
        scale_factor: f64,
        base_pos: (f64, f64),
        result: Result<Vec<(f64, f64, f64)>, String>,
    },
    Roto {
        layer_id: Id,
        comp_id: Id,
        /// (comp frame, polygon in source px); current frame first.
        masks: Result<Vec<(f64, Vec<(f64, f64)>)>, String>,
    },
}

/// Viewer control point being dragged (mask vertex / corner pin /
/// mesh warp grid point).
#[derive(Clone, Copy, PartialEq)]
pub enum ControlTarget {
    MaskVertex { layer: Id, mask: Id, index: usize },
    EffectPoint { layer: Id, effect: Id, point: usize },
}

pub struct App {
    pub editor: Editor,
    pub provider: MediaProvider,
    pub tools: Option<FfmpegTools>,
    pub project_path: Option<PathBuf>,
    pub comp_id: Id,
    pub playhead: f64,
    pub playing: bool,
    pub last_tick: Instant,
    pub preview_scale: f64,
    pub texture: Option<egui::TextureHandle>,
    pub rendered_key: (i64, i64, Id),
    pub dirty: bool,
    pub selected_layer: Option<Id>,
    pub selected_prop: Option<(Id, PropPath)>,
    pub selected_keyframes: Vec<(Id, PropPath, f64)>,
    pub expanded_layers: HashSet<Id>,
    pub expanded_groups: HashSet<(Id, String)>,
    pub show_graph: bool,
    pub graph_speed: bool,
    pub tl_zoom: f32,
    pub tl_scroll: f32,
    pub status: String,
    pub tool: Tool,
    pub view_zoom: f32,
    pub view_pan: egui::Vec2,
    // Deliver (Kirihari-style export page + queue).
    pub show_deliver: bool,
    pub deliver_preset: DeliverPreset,
    pub deliver_encoder: Option<String>,
    pub deliver_loudnorm: bool,
    pub deliver_out: Option<PathBuf>,
    pub encoders_cache: Option<Result<Vec<String>, String>>,
    pub export_queue: Vec<QueueJobUi>,
    pub next_queue_id: u64,
    pub queue_running: Option<QueueRunning>,
    // Footage preview / source monitor (Kirihari media bin).
    pub media_grid: bool,
    pub selected_asset: Option<Id>,
    pub source_asset: Option<Id>,
    pub source_t: f64,
    pub source_in: f64,
    pub source_out: f64,
    pub source_playing: bool,
    pub source_anchor: Option<(Instant, f64)>,
    pub footage_viewer: bool,
    pub thumbnails: HashMap<Id, egui::TextureHandle>,
    pub thumb_pending: HashSet<Id>,
    pub thumb_tx: mpsc::Sender<(Id, Option<(u32, u32, Vec<u8>)>)>,
    pub thumb_rx: mpsc::Receiver<(Id, Option<(u32, u32, Vec<u8>)>)>,
    pub source_texture: Option<(Id, i64, egui::TextureHandle)>,
    /// Model viewer orbit (source monitor, 3D model assets).
    pub model_yaw: f64,
    pub model_pitch: f64,
    pub model_wireframe: bool,
    pub source_meta: Option<(Id, AssetMeta)>,
    pub source_peaks: HashMap<Id, Vec<f32>>,
    pub audio: AudioPlayer,
    pub audio_mix_cache: Option<(String, Vec<f32>)>,
    pub waveform_cache: HashMap<Id, Vec<f32>>,
    pub comp_dialog: bool,
    pub comp_draft: Option<Composition>,
    pub families: Vec<String>,
    pub drag_layer: Option<Id>,
    pub drag_mode: DragMode,
    pub tl_drag: crate::timeline::TlDrag,
    pub view_mode: ViewMode,
    pub orbit_yaw: f64,
    pub orbit_pitch: f64,
    pub orbit_dist: f64,
    pub left_tab: LeftTab,
    pub right_tab: RightTab,
    pub effect_search: String,
    pub show_grid: bool,
    pub show_safe: bool,
    pub axis_drag: Option<usize>,
    pub show_transparency: bool,
    /// 3D view filter: 0 = active at playhead, 1 = selected+family, 2 = all.
    pub view_filter: u8,
    /// RAM preview cache: (comp, frame, scale%) rendered frames.
    pub ram_cache: HashSet<(Id, i64, i64)>,
    pub eyedropper: Option<(Id, Id)>,
    pub last_frame: Option<kasane_render::Frame>,
    pub expr_draft: String,
    pub expr_target: Option<(Id, PropPath)>,
    // --- v0.5: document state / persistence ---
    /// Document has unsaved changes (separate from preview `dirty`).
    pub unsaved: bool,
    pub pending_action: Option<PendingAction>,
    pub allow_close: bool,
    pub last_title: String,
    pub recent_projects: Vec<PathBuf>,
    pub workspace: WorkspaceState,
    pub workspace_epoch: u32,
    pub workspace_dirty_since: Option<Instant>,
    pub last_autosave: Instant,
    pub autosave_note: String,
    pub show_shortcuts: bool,
    pub effect_presets: Vec<EffectPreset>,
    pub preset_name_draft: String,
    pub preset_replace: bool,
    pub collect_rx: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    // --- v0.5: deliver format / range ---
    pub deliver_format: ExportFormat,
    pub deliver_range_enabled: bool,
    pub deliver_range_start: i64,
    pub deliver_range_end: i64,
    // --- v0.5: tracking / roto / proxy ---
    pub track_dialog: bool,
    pub track_mode: TrackMode,
    pub track_layer: Option<Id>,
    pub track_point: (f64, f64),
    pub track_template_radius: u32,
    pub track_search_radius: u32,
    pub roto_tolerance: f64,
    pub roto_sample_interval: i64,
    pub track_rx: Option<mpsc::Receiver<TrackMsg>>,
    pub track_cancel: Arc<AtomicBool>,
    pub track_started: Option<Instant>,
    pub proxy_tx: mpsc::Sender<(Id, Result<PathBuf, String>)>,
    pub proxy_rx: mpsc::Receiver<(Id, Result<PathBuf, String>)>,
    pub proxy_busy: HashSet<Id>,
    pub control_drag: Option<ControlTarget>,
    // --- v0.8: roto brush / onion skin ---
    pub onion_skin: bool,
    pub onion_range: i64,
    pub roto_brush_radius: f64,
    pub roto_brush_erase: bool,
    pub roto_painting: Option<Vec<[f64; 2]>>,
    // --- v0.9: cloth simulation ---
    pub cloth_pin_mode: bool,
    pub show_cloth_wire: bool,
    /// Verification-screenshot flag: start with the extrusion
    /// inspector section expanded.
    pub extrude_inspector_open: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum DragMode {
    None,
    Move,
    Scale,
    CameraPan,
    ViewPan,
    ControlPoint,
    RotoPaint,
}

fn load_workspace() -> WorkspaceState {
    let path = app_data_dir().join("workspace.json");
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn load_recent() -> Vec<PathBuf> {
    let path = app_data_dir().join("recent.json");
    let list: Vec<String> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    list.into_iter().map(PathBuf::from).take(10).collect()
}

fn load_presets() -> Vec<EffectPreset> {
    let path = app_data_dir().join("effect-presets.json");
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_json<T: serde::Serialize>(file_name: &str, value: &T) {
    let dir = app_data_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        if let Ok(text) = serde_json::to_string_pretty(value) {
            let _ = std::fs::write(dir.join(file_name), text);
        }
    }
}

impl App {
    pub fn new() -> App {
        let tools = find_tools().ok();
        let project = Project::new("無題".into());
        let comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
        let status = if tools.is_none() {
            "FFmpegが見つかりません。動画/音声/書き出しには ffmpeg.exe・ffprobe.exe をexeと同じフォルダに置いてください".into()
        } else {
            "素材を読み込むか、「デモを開く」から始めてください".into()
        };
        let (thumb_tx, thumb_rx) = mpsc::channel();
        let (proxy_tx, proxy_rx) = mpsc::channel();
        let workspace = load_workspace();
        let recent_projects = load_recent();
        let effect_presets = load_presets();
        let mut provider = MediaProvider::new(tools.clone());
        provider.use_proxies = workspace.use_proxies;
        App {
            editor: Editor::new(project),
            provider,
            tools,
            project_path: None,
            comp_id,
            playhead: 0.0,
            playing: false,
            last_tick: Instant::now(),
            preview_scale: 0.5,
            texture: None,
            rendered_key: (i64::MIN, 0, 0),
            dirty: true,
            selected_layer: None,
            selected_prop: None,
            selected_keyframes: Vec::new(),
            expanded_layers: HashSet::new(),
            expanded_groups: HashSet::new(),
            show_graph: false,
            graph_speed: false,
            tl_zoom: workspace.tl_zoom,
            tl_scroll: 0.0,
            status,
            tool: Tool::Select,
            view_zoom: 1.0,
            view_pan: egui::Vec2::ZERO,
            show_deliver: false,
            deliver_preset: DeliverPreset::Youtube1080,
            deliver_encoder: None,
            deliver_loudnorm: true,
            deliver_out: None,
            encoders_cache: None,
            export_queue: Vec::new(),
            next_queue_id: 1,
            queue_running: None,
            media_grid: true,
            selected_asset: None,
            source_asset: None,
            source_t: 0.0,
            source_in: 0.0,
            source_out: 0.0,
            source_playing: false,
            source_anchor: None,
            footage_viewer: false,
            thumbnails: HashMap::new(),
            thumb_pending: HashSet::new(),
            thumb_tx: thumb_tx.clone(),
            thumb_rx,
            source_texture: None,
            model_yaw: -28.0,
            model_pitch: 16.0,
            model_wireframe: false,
            source_meta: None,
            source_peaks: HashMap::new(),
            audio: AudioPlayer::new(),
            audio_mix_cache: None,
            waveform_cache: HashMap::new(),
            comp_dialog: false,
            comp_draft: None,
            families: kasane_media::text::available_families(),
            drag_layer: None,
            drag_mode: DragMode::None,
            tl_drag: crate::timeline::TlDrag::None,
            view_mode: ViewMode::ActiveCamera,
            orbit_yaw: -32.0,
            orbit_pitch: 24.0,
            orbit_dist: 3200.0,
            left_tab: LeftTab::Project,
            right_tab: RightTab::EffectControls,
            effect_search: String::new(),
            show_grid: false,
            show_safe: false,
            axis_drag: None,
            show_transparency: false,
            view_filter: 0,
            ram_cache: HashSet::new(),
            eyedropper: None,
            last_frame: None,
            expr_draft: String::new(),
            expr_target: None,
            unsaved: false,
            pending_action: None,
            allow_close: false,
            last_title: String::new(),
            recent_projects,
            workspace,
            workspace_epoch: 0,
            workspace_dirty_since: None,
            last_autosave: Instant::now(),
            autosave_note: String::new(),
            show_shortcuts: false,
            effect_presets,
            preset_name_draft: String::new(),
            preset_replace: false,
            collect_rx: None,
            deliver_format: ExportFormat::Mp4,
            deliver_range_enabled: false,
            deliver_range_start: 0,
            deliver_range_end: 0,
            track_dialog: false,
            track_mode: TrackMode::Track,
            track_layer: None,
            track_point: (0.0, 0.0),
            track_template_radius: 24,
            track_search_radius: 48,
            roto_tolerance: 0.25,
            roto_sample_interval: 0,
            track_rx: None,
            track_cancel: Arc::new(AtomicBool::new(false)),
            track_started: None,
            proxy_tx,
            proxy_rx,
            proxy_busy: HashSet::new(),
            control_drag: None,
            onion_skin: false,
            onion_range: 4,
            roto_brush_radius: 40.0,
            roto_brush_erase: false,
            roto_painting: None,
            cloth_pin_mode: false,
            show_cloth_wire: false,
            extrude_inspector_open: false,
        }
    }

    pub fn comp(&self) -> Option<Composition> {
        self.editor.project.comp(self.comp_id).cloned()
    }

    pub fn checkpoint(&mut self) {
        self.editor.checkpoint();
        self.dirty = true;
        self.unsaved = true;
        self.audio_mix_cache = None;
        self.ram_cache.clear();
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.unsaved = true;
        self.audio_mix_cache = None;
        self.ram_cache.clear();
    }

    // ---------- file operations ----------

    /// After Undo/Redo: re-point UI state at things that still exist.
    fn sync_after_history(&mut self) {
        let project = &self.editor.project;
        if project.comp(self.comp_id).is_none() {
            self.comp_id = project
                .active_comp
                .filter(|id| project.comp(*id).is_some())
                .or_else(|| project.compositions.first().map(|c| c.id))
                .unwrap_or(0);
        }
        if let Some(comp) = self.comp() {
            if self.selected_layer.map(|id| comp.layer(id).is_none()).unwrap_or(false) {
                self.selected_layer = None;
                self.selected_prop = None;
                self.selected_keyframes.clear();
            }
            self.playhead = self.playhead.clamp(0.0, (comp.duration_frames as f64 - 1.0).max(0.0));
        }
        self.mark_dirty();
    }

    fn new_project(&mut self) {
        self.editor = Editor::new(Project::new("無題".into()));
        self.comp_id = self.editor.project.active_comp.or_else(|| self.editor.project.compositions.first().map(|c| c.id)).unwrap_or(0);
        self.project_path = None;
        self.playhead = 0.0;
        self.selected_layer = None;
        self.provider.clear_caches();
        self.waveform_cache.clear();
        self.reset_footage_state();
        self.mark_dirty();
        self.unsaved = false;
        self.last_autosave = Instant::now();
        self.status = "新規プロジェクトを作成しました".into();
    }

    fn open_project(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Kasaneプロジェクト", &["kasane"])
            .pick_file()
        else {
            return;
        };
        self.open_project_path(path);
    }

    fn save_project(&mut self, save_as: bool) -> bool {
        let path = if save_as || self.project_path.is_none() {
            match rfd::FileDialog::new()
                .add_filter("Kasaneプロジェクト", &["kasane"])
                .set_file_name(format!("{}.kasane", self.editor.project.name))
                .save_file()
            {
                Some(p) => p,
                None => return false,
            }
        } else {
            self.project_path.clone().unwrap()
        };
        match kasane_core::io::save_project(&self.editor.project, &path) {
            Ok(()) => {
                self.status = format!("保存しました: {}", path.display());
                self.project_path = Some(path.clone());
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.push_recent(path);
                true
            }
            Err(e) => {
                self.status = format!("保存できませんでした: {e}");
                false
            }
        }
    }

    fn push_recent(&mut self, path: PathBuf) {
        self.recent_projects.retain(|p| p != &path);
        self.recent_projects.insert(0, path);
        self.recent_projects.truncate(10);
        let list: Vec<String> = self
            .recent_projects
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        save_json("recent.json", &list);
    }

    /// Entry point for actions that replace/close the document:
    /// asks first when there are unsaved changes.
    pub fn request_action(&mut self, action: PendingAction) {
        if self.unsaved {
            self.pending_action = Some(action);
        } else {
            self.execute_action(action);
        }
    }

    fn execute_action(&mut self, action: PendingAction) {
        match action {
            PendingAction::New => self.new_project(),
            PendingAction::OpenDialog => self.open_project(),
            PendingAction::OpenPath(path) => self.open_project_path(path),
            PendingAction::Demo => self.open_demo(),
            PendingAction::DemoV07 => self.open_demo_v07(),
            PendingAction::Quit => {
                self.save_workspace_now();
                self.allow_close = true;
            }
        }
    }

    /// Unsaved-changes confirmation (保存して続行/保存せず続行/キャンセル).
    fn unsaved_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_action.clone() else {
            return;
        };
        let mut decision: Option<bool> = None; // Some(true)=proceed
        let mut save_first = false;
        egui::Window::new("未保存の変更")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(format!(
                    "「{}」には保存されていない変更があります。",
                    self.editor.project.name
                ));
                ui.horizontal(|ui| {
                    if ui.button("保存して続行").clicked() {
                        save_first = true;
                        decision = Some(true);
                    }
                    if ui.button("保存せず続行").clicked() {
                        decision = Some(true);
                    }
                    if ui.button("キャンセル").clicked() {
                        decision = Some(false);
                    }
                });
            });
        match decision {
            Some(true) => {
                if save_first && !self.save_project(false) {
                    // Save dialog cancelled/failed: stay in the document.
                    self.pending_action = None;
                    return;
                }
                self.pending_action = None;
                let quit = matches!(action, PendingAction::Quit);
                self.execute_action(action);
                if quit {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Some(false) => self.pending_action = None,
            None => {}
        }
    }

    // ---------- autosave / collect ----------

    fn autosave_path(&self) -> PathBuf {
        if let Some(path) = &self.project_path {
            let stem = path
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "project".into());
            let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
            dir.join(format!("{stem}.autosave.kasane"))
        } else {
            let safe: String = self
                .editor
                .project
                .name
                .chars()
                .map(|c| if "/\\:*?\"<>|".contains(c) { '_' } else { c })
                .collect();
            app_data_dir()
                .join("autosave")
                .join(format!("{safe}.autosave.kasane"))
        }
    }

    fn do_autosave(&mut self) {
        let path = self.autosave_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match kasane_core::io::save_project(&self.editor.project, &path) {
            Ok(()) => {
                self.autosave_note = format!(
                    "自動保存: {}",
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                );
            }
            Err(e) => self.autosave_note = format!("自動保存失敗: {e}"),
        }
        self.last_autosave = Instant::now();
    }

    fn tick_autosave(&mut self, ctx: &egui::Context) {
        let interval = self.workspace.autosave_min;
        if interval == 0 {
            return;
        }
        ctx.request_repaint_after(Duration::from_secs(10));
        if self.unsaved && self.last_autosave.elapsed() >= Duration::from_secs(interval as u64 * 60) {
            self.do_autosave();
        }
    }

    fn collect_assets(&mut self) {
        let Some(dest) = rfd::FileDialog::new()
            .set_title("素材収集先フォルダ")
            .pick_folder()
        else {
            return;
        };
        let project = self.editor.project.clone();
        let (tx, rx) = mpsc::channel();
        self.collect_rx = Some(rx);
        self.status = "素材を収集しています…".into();
        std::thread::spawn(move || {
            let result = kasane_media::collect::collect_files(&project, &dest)
                .map_err(|e| e.to_string());
            let _ = tx.send(result);
        });
    }

    fn poll_collect(&mut self) {
        let Some(rx) = &self.collect_rx else { return };
        match rx.try_recv() {
            Ok(Ok(path)) => {
                self.status = format!("素材を収集しました: {}", path.display());
                self.collect_rx = None;
            }
            Ok(Err(e)) => {
                self.status = format!("素材収集に失敗: {e}");
                self.collect_rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.collect_rx = None,
        }
    }

    // ---------- workspace persistence ----------

    pub fn save_workspace_now(&mut self) {
        self.workspace.tl_zoom = self.tl_zoom;
        self.workspace.use_proxies = self.provider.use_proxies;
        save_json("workspace.json", &self.workspace);
        self.workspace_dirty_since = None;
    }

    /// Record a layout/settings change; written out debounced.
    pub fn workspace_changed(&mut self) {
        if self.workspace_dirty_since.is_none() {
            self.workspace_dirty_since = Some(Instant::now());
        }
    }

    fn tick_workspace_save(&mut self) {
        if let Some(since) = self.workspace_dirty_since {
            if since.elapsed() >= Duration::from_millis(800) {
                self.save_workspace_now();
            }
        }
    }

    pub fn reset_workspace(&mut self) {
        let autosave_min = self.workspace.autosave_min;
        self.workspace = WorkspaceState {
            autosave_min,
            ..WorkspaceState::default()
        };
        self.tl_zoom = self.workspace.tl_zoom;
        self.provider.use_proxies = self.workspace.use_proxies;
        self.workspace_epoch += 1;
        self.dirty = true;
        self.save_workspace_now();
        self.status = "ワークスペースをリセットしました".into();
    }

    fn import_assets(&mut self) {
        let Some(paths) = rfd::FileDialog::new()
            .add_filter(
                "メディア",
                &[
                    "png", "jpg", "jpeg", "webp", "bmp", "gif", "mp4", "mov", "mkv", "webm", "avi",
                    "wav", "mp3", "m4a", "ogg", "flac", "glb", "gltf", "obj", "stl",
                ],
            )
            .pick_files()
        else {
            return;
        };
        let tools = self.tools.clone();
        self.checkpoint();
        let mut added = 0;
        for path in paths {
            // 3D models probe natively (no FFmpeg needed).
            let probed = if kasane_media::tools::is_model_path(&path) {
                kasane_media::tools::probe_model(&path)
            } else if let Some(tools) = &tools {
                probe_media(tools, &path)
            } else {
                self.status = "素材読み込みにはFFmpegが必要です".into();
                continue;
            };
            match probed {
                Ok(info) => {
                    let id = self.editor.project.alloc_id();
                    self.editor.project.assets.push(Asset {
                        id,
                        name: path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "素材".into()),
                        path: path.to_string_lossy().to_string(),
                        kind: info.kind,
                        width: info.width,
                        height: info.height,
                        duration_sec: info.duration_sec,
                        fps: info.fps,
                        has_audio: info.has_audio,
                    });
                    added += 1;
                }
                Err(e) => self.status = format!("読み込めませんでした: {e}"),
            }
        }
        if added > 0 {
            self.status = format!("素材を{added}件読み込みました（ダブルクリックでソースモニタへ）");
        }
        self.mark_dirty();
    }

    pub fn open_project_path(&mut self, path: std::path::PathBuf) {
        match kasane_core::io::load_project(&path) {
            Ok(project) => {
                let missing = kasane_core::io::missing_assets(&project);
                self.comp_id = project
                    .active_comp
                    .or_else(|| project.compositions.first().map(|c| c.id))
                    .unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path.clone());
                self.playhead = 0.0;
                self.selected_layer = None;
                self.provider.clear_caches();
                self.waveform_cache.clear();
                self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.push_recent(path);
                self.status = if missing.is_empty() {
                    "プロジェクトを開きました".into()
                } else {
                    format!("開きましたが欠損素材があります: {}", missing.join(", "))
                };
            }
            Err(e) => self.status = format!("開けませんでした: {e}"),
        }
    }

    pub fn open_demo(&mut self) {
        let dir = std::env::temp_dir().join("kasane-demo");
        match kasane_media::demo::build_demo(&dir) {
            Ok((project, path)) => {
                self.comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path);
                self.playhead = 0.0;
                self.selected_layer = None;
                self.provider.clear_caches();
                self.waveform_cache.clear();
        self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.status = "デモを開きました（再生ボタンで確認できます）".into();
            }
            Err(e) => self.status = format!("デモ生成に失敗: {e}"),
        }
    }

    pub fn open_demo_v04(&mut self) {
        let dir = std::env::temp_dir().join("kasane-demo-v04");
        match kasane_media::demo_v04::build_demo_v04(&dir) {
            Ok((project, path)) => {
                self.comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path);
                self.playhead = 0.0;
                self.selected_layer = None;
                self.provider.clear_caches();
                self.waveform_cache.clear();
                self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.status = "v0.4デモを開きました（素材クリックでプレビュー、ダブルクリックでソースモニタ）".into();
            }
            Err(e) => self.status = format!("デモ生成に失敗: {e}"),
        }
    }

    pub fn open_demo_v06(&mut self) {
        let dir = std::env::temp_dir().join("kasane-demo-v06");
        let tools = match self.tools.clone() {
            Some(t) => t,
            None => {
                self.status = "v0.6デモ生成にはFFmpegが必要です".into();
                return;
            }
        };
        match kasane_media::demo_v06::build_demo_v06(&dir, &tools) {
            Ok((project, path)) => {
                self.comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path);
                self.playhead = 45.0;
                self.selected_layer = None;
                self.provider.clear_caches();
                self.waveform_cache.clear();
                self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.status = "v0.6デモを開きました（3Dモデル＋動画反射。モデルレイヤーを選ぶと環境ソースを変更できます）".into();
            }
            Err(e) => self.status = format!("デモ生成に失敗: {e}"),
        }
    }

    pub fn open_demo_v07(&mut self) {
        let dir = std::env::temp_dir().join("kasane-demo-v07");
        let tools = match self.tools.clone() {
            Some(t) => t,
            None => {
                self.status = "v0.7デモ生成にはFFmpegが必要です".into();
                return;
            }
        };
        match kasane_media::demo_v07::build_demo_v07(&dir, &tools) {
            Ok((project, path)) => {
                self.comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path);
                self.playhead = 105.0;
                self.selected_layer = None;
                self.provider.clear_caches();
                self.waveform_cache.clear();
                self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.status = "v0.7デモを開きました（2.5D看板群＋Array3dポスター配列。再生でカメラが回り込みます）".into();
            }
            Err(e) => self.status = format!("デモ生成に失敗: {e}"),
        }
    }

    pub fn open_demo_v08(&mut self) {
        let dir = std::env::temp_dir().join("kasane-demo-v08");
        let tools = match self.tools.clone() {
            Some(t) => t,
            None => {
                self.status = "v0.8デモ生成にはFFmpegが必要です".into();
                return;
            }
        };
        match kasane_media::demo_v08::build_demo_v08(&dir, &tools) {
            Ok((project, path)) => {
                self.comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path);
                self.playhead = 95.0;
                self.selected_layer = self.editor.project.comp(self.comp_id)
                    .and_then(|c| c.layers.iter().find(|l| l.name.starts_with("女性プレート")).map(|l| l.id));
                self.onion_skin = true;
                self.provider.clear_caches();
                self.waveform_cache.clear();
                self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.status = "v0.8デモを開きました（プレート合成＋ロト＋オプティカルフロー・スローモーション）".into();
            }
            Err(e) => self.status = format!("デモ生成に失敗: {e}"),
        }
    }


    pub fn open_demo_v09(&mut self) {
        let dir = std::env::temp_dir().join("kasane-demo-v09");
        let tools = match self.tools.clone() {
            Some(t) => t,
            None => {
                self.status = "v0.9デモ生成にはFFmpegが必要です".into();
                return;
            }
        };
        match kasane_media::demo_v09::build_demo_v09(&dir, &tools) {
            Ok((project, path)) => {
                self.comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path);
                self.playhead = 42.0;
                self.selected_layer = self.editor.project.comp(self.comp_id)
                    .and_then(|c| c.layers.iter().find(|l| l.name.starts_with("女性プレート")).map(|l| l.id));
                self.show_cloth_wire = true;
                self.provider.clear_caches();
                self.waveform_cache.clear();
                self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.status = "v0.9デモを開きました（布シミュレーション。フレーム50でピン解除、風に飛ばされます）".into();
            }
            Err(e) => self.status = format!("デモ生成に失敗: {e}"),
        }
    }

    pub fn open_demo_v10(&mut self) {
        let dir = std::env::temp_dir().join("kasane-demo-v10");
        let tools = match self.tools.clone() {
            Some(t) => t,
            None => {
                self.status = "v0.10デモ生成にはFFmpegが必要です".into();
                return;
            }
        };
        match kasane_media::demo_v10::build_demo_v10(&dir, &tools) {
            Ok((project, path)) => {
                self.comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path);
                self.playhead = 42.0;
                self.selected_layer = self.editor.project.comp(self.comp_id)
                    .and_then(|c| c.layers.iter().find(|l| l.name.starts_with("女性プレート")).map(|l| l.id));
                self.show_cloth_wire = true;
                self.provider.clear_caches();
                self.waveform_cache.clear();
                self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.status = "v0.10デモを開きました（布の制限修正。自己衝突・配列位相・距離霞み）".into();
            }
            Err(e) => self.status = format!("デモ生成に失敗: {e}"),
        }
    }

    pub fn open_demo_v11(&mut self) {
        let dir = std::env::temp_dir().join("kasane-demo-v11");
        let tools = match self.tools.clone() {
            Some(t) => t,
            None => {
                self.status = "v0.11デモ生成にはFFmpegが必要です".into();
                return;
            }
        };
        match kasane_media::demo_v11::build_demo_v11(&dir, &tools) {
            Ok((project, path)) => {
                self.comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path);
                self.playhead = 24.0;
                self.selected_layer = self.editor.project.comp(self.comp_id)
                    .and_then(|c| c.layers.iter().find(|l| l.name.starts_with("写真カード")).map(|l| l.id));
                self.show_cloth_wire = false;
                self.provider.clear_caches();
                self.waveform_cache.clear();
                self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.status = "v0.11デモを開きました（画像・動画に厚み。写真カード／切り抜き／動画スラブ）".into();
            }
            Err(e) => self.status = format!("デモ生成に失敗: {e}"),
        }
    }

    pub fn open_demo_v05(&mut self) {
        let dir = std::env::temp_dir().join("kasane-demo-v05");
        match kasane_media::demo_v05::build_demo_v05(&dir) {
            Ok((project, path)) => {
                self.comp_id = project.active_comp.or_else(|| project.compositions.first().map(|c| c.id)).unwrap_or(0);
                self.editor = Editor::new(project);
                self.project_path = Some(path);
                self.playhead = 45.0;
                self.selected_layer = None;
                self.provider.clear_caches();
                self.waveform_cache.clear();
                self.reset_footage_state();
                self.preview_scale = 0.5;
                self.mark_dirty();
                self.unsaved = false;
                self.last_autosave = Instant::now();
                self.status = "v0.5デモを開きました（新エフェクト／ガイド／シャイ／マーカー／影）".into();
            }
            Err(e) => self.status = format!("デモ生成に失敗: {e}"),
        }
    }

    /// Quick export (menu): queue one job with the current
    /// deliver settings and run the queue (Kirihari behaviour).
    fn start_export(&mut self) {
        let Some(out) = self.pick_deliver_output() else {
            return;
        };
        let preset = self.deliver_preset;
        let loudnorm = self.deliver_loudnorm;
        self.deliver_out = Some(out.clone());
        self.enqueue_export_job(preset, out, loudnorm);
        self.show_deliver = true;
        self.start_export_queue();
    }

    /// Output picker matching the selected export format
    /// (sequences choose a folder).
    fn pick_deliver_output(&self) -> Option<PathBuf> {
        let name = &self.editor.project.name;
        match self.deliver_format {
            ExportFormat::Mp4 => rfd::FileDialog::new()
                .set_title("MP4の出力先")
                .add_filter("MP4", &["mp4"])
                .set_file_name(format!("{name}.mp4"))
                .save_file(),
            ExportFormat::Gif => rfd::FileDialog::new()
                .set_title("GIFの出力先")
                .add_filter("GIF", &["gif"])
                .set_file_name(format!("{name}.gif"))
                .save_file(),
            ExportFormat::AlphaMov => rfd::FileDialog::new()
                .set_title("アルファ付きMOVの出力先")
                .add_filter("MOV", &["mov"])
                .set_file_name(format!("{name}.mov"))
                .save_file(),
            ExportFormat::PngSequence | ExportFormat::AlphaPngSequence => {
                rfd::FileDialog::new()
                    .set_title("PNG連番の出力フォルダ")
                    .pick_folder()
            }
        }
    }

    // ---------- playback ----------

    pub fn toggle_play(&mut self) {
        if self.playing {
            self.playing = false;
            self.audio.stop();
            return;
        }
        self.source_playing = false;
        self.source_anchor = None;
        let Some(comp) = self.comp() else { return };
        if self.playhead >= comp.duration_frames as f64 - 1.0 {
            self.playhead = 0.0;
        }
        self.playing = true;
        self.last_tick = Instant::now();
        // Audio mixdown (cached until the project changes).
        if self.audio.available {
            if let Some(tools) = self.tools.clone() {
                let key = format!("{}:{}", self.comp_id, self.editor.project.next_id);
                let mix = match &self.audio_mix_cache {
                    Some((k, samples)) if *k == key => Some(samples.clone()),
                    _ => {
                        let project = self.editor.project.clone();
                        match kasane_media::audio::mix_comp_audio(
                            &tools,
                            &project,
                            &comp,
                            &mut self.provider.audio_cache,
                        ) {
                            Ok(data) => {
                                self.audio_mix_cache = Some((key, data.samples.clone()));
                                Some(data.samples)
                            }
                            Err(_) => None,
                        }
                    }
                };
                if let Some(samples) = mix {
                    let start = (self.playhead / comp.fps * kasane_media::audio::SAMPLE_RATE as f64)
                        as usize;
                    self.audio.play(samples, start);
                }
            }
        }
    }

    fn advance_playback(&mut self, ctx: &egui::Context) {
        if !self.playing {
            return;
        }
        let Some(comp) = self.comp() else { return };
        if let Some(pos) = self.audio.position() {
            self.playhead = pos as f64 / kasane_media::audio::SAMPLE_RATE as f64 * comp.fps;
        } else {
            let now = Instant::now();
            let dt = now.duration_since(self.last_tick).as_secs_f64();
            self.last_tick = now;
            self.playhead += dt * comp.fps;
        }
        if self.playhead >= comp.duration_frames as f64 {
            self.playhead = comp.duration_frames as f64 - 1.0;
            self.playing = false;
            self.audio.stop();
        }
        ctx.request_repaint();
    }

    // ---------- layer creation ----------

    pub fn add_asset_layer(&mut self, asset_id: Id) {
        let dur = self.editor.project.asset(asset_id).map(|a| a.duration_sec).unwrap_or(0.0);
        self.add_asset_layer_range(asset_id, 0.0, dur);
    }

    /// Layer from the source monitor range: in/out seconds are
    /// reflected as layer in/out + start_offset.
    pub fn add_asset_layer_range(&mut self, asset_id: Id, src_in: f64, src_out: f64) {
        let Some(comp) = self.comp() else { return };
        let Some(asset) = self.editor.project.asset(asset_id).cloned() else {
            return;
        };
        self.checkpoint();
        let kind = match asset.kind {
            AssetKind::Image => LayerKind::Image { asset: asset_id },
            AssetKind::Video => LayerKind::Video {
                asset: asset_id,
                include_audio: asset.has_audio,
            },
            AssetKind::Audio => LayerKind::Audio { asset: asset_id },
            AssetKind::Model => LayerKind::Model {
                asset: asset_id,
                data: Box::new(ModelData::default()),
            },
        };
        let mut layer = Layer::new(0, asset.name.clone(), kind, &comp);
        // Model width/height are triangle/vertex counts, not
        // pixels: anchor stays at the model centre (0,0,0) and
        // the renderer normalises to 600px.
        if asset.width > 0 && asset.kind != AssetKind::Model {
            layer.transform.anchor = [
                Property::new(asset.width as f64 / 2.0),
                Property::new(asset.height as f64 / 2.0),
                Property::new(0.0),
            ];
            // Fit oversized footage into the comp.
            let fit = (comp.width as f64 / asset.width as f64)
                .min(comp.height as f64 / asset.height as f64)
                .min(1.0);
            if fit < 1.0 {
                layer.transform.scale = [
                    Property::new(fit * 100.0),
                    Property::new(fit * 100.0),
                    Property::new(100.0),
                ];
            }
        }
        let (in_f, out_f, offset) = source_layer_timing(
            asset.kind,
            comp.fps,
            self.playhead,
            comp.duration_frames as f64,
            asset.duration_sec,
            src_in,
            src_out,
        );
        layer.in_frame = in_f;
        layer.out_frame = out_f;
        layer.start_offset = offset;
        let id = self.editor.add_layer(self.comp_id, layer);
        self.selected_layer = Some(id);
        self.mark_dirty();
    }

    pub fn add_simple_layer(&mut self, kind_name: &str) {
        let Some(comp) = self.comp() else { return };
        self.checkpoint();
        let (name, kind) = match kind_name {
            "text" => ("テキスト".to_string(), LayerKind::Text(TextData::default())),
            "solid" => (
                "単色".to_string(),
                LayerKind::Solid {
                    color: [0.2, 0.4, 0.9, 1.0],
                    width: comp.width,
                    height: comp.height,
                },
            ),
            "null" => ("ヌル".to_string(), LayerKind::Null),
            "camera" => ("カメラ".to_string(), LayerKind::Camera),
            "shape" => ("シェイプ".to_string(), LayerKind::Shape(ShapeData::default())),
            "adjustment" => ("調整レイヤー".to_string(), LayerKind::Adjustment),
            "light" => (
                "ライト".to_string(),
                LayerKind::Light { intensity: 1.0, color: [1.0, 1.0, 1.0, 1.0] },
            ),
            "particles" => ("パーティクル".to_string(), LayerKind::Particles(ParticleData::default())),
            _ => return,
        };
        let mut layer = Layer::new(0, name, kind, &comp);
        match &layer.kind {
            LayerKind::Text(data) => {
                let (w, h) = kasane_media::text::measure_text(data);
                layer.transform.anchor = [
                    Property::new(w / 2.0),
                    Property::new(h / 2.0),
                    Property::new(0.0),
                ];
            }
            LayerKind::Solid { width, height, .. } => {
                layer.transform.anchor = [
                    Property::new(*width as f64 / 2.0),
                    Property::new(*height as f64 / 2.0),
                    Property::new(0.0),
                ];
            }
            LayerKind::Shape(data) => {
                layer.is_3d = true;
                layer.transform.anchor = [
                    Property::new(data.width / 2.0 + data.stroke_width),
                    Property::new(data.height / 2.0 + data.stroke_width),
                    Property::new(0.0),
                ];
            }
            LayerKind::Adjustment => {
                layer.transform.anchor = [
                    Property::new(comp.width as f64 / 2.0),
                    Property::new(comp.height as f64 / 2.0),
                    Property::new(0.0),
                ];
            }
            LayerKind::Light { .. } => {
                layer.is_3d = true;
                layer.transform.position[2] = Property::new(-600.0);
            }
            LayerKind::Particles(_) => {
                layer.is_3d = true;
                layer.transform.anchor = [
                    Property::new(kasane_render::renderer::PARTICLE_FRAME as f64 / 2.0),
                    Property::new(kasane_render::renderer::PARTICLE_FRAME as f64 / 2.0),
                    Property::new(0.0),
                ];
            }
            _ => {}
        }
        let id = self.editor.add_layer(self.comp_id, layer);
        self.selected_layer = Some(id);
        self.mark_dirty();
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Window close: confirm when unsaved, persist workspace.
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.unsaved {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if self.pending_action.is_none() {
                    self.pending_action = Some(PendingAction::Quit);
                }
            } else {
                self.save_workspace_now();
            }
        }
        // Title bar with unsaved marker.
        let title = format!(
            "{}{} - Kasane v{}",
            self.editor.project.name,
            if self.unsaved { " *" } else { "" },
            env!("CARGO_PKG_VERSION")
        );
        if title != self.last_title {
            self.last_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        self.poll_export_queue(ctx);
        self.poll_thumbnails(ctx);
        self.poll_collect();
        self.poll_track(ctx);
        self.poll_proxy(ctx);
        self.tick_autosave(ctx);
        self.tick_workspace_save();
        self.advance_playback(ctx);
        self.update_source_clock(ctx);
        self.handle_keys(ctx);
        self.top_bar(ctx);
        self.page_bar(ctx);
        if self.show_deliver {
            // Kirihari deliver page takes the whole workspace.
            egui::CentralPanel::default().show(ctx, |ui| {
                self.deliver_page(ui);
            });
        } else {
            self.project_panel(ctx);
            self.inspector_panel(ctx);
            self.timeline_panel(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                if self.footage_viewer && self.source_asset.is_some() {
                    self.source_monitor_view(ui);
                } else {
                    self.comp_view(ui);
                }
            });
        }
        self.comp_settings_dialog(ctx);
        self.unsaved_dialog(ctx);
        self.shortcuts_dialog(ctx);
        self.track_dialog(ctx);
    }
}


// app.rs分割（GitHubコネクタの単体ファイル上限対策）。実体は app_part*.rs
include!("app_part2.rs");
include!("app_part3.rs");
include!("app_part4.rs");
include!("app_part5.rs");
include!("app_part6.rs");
