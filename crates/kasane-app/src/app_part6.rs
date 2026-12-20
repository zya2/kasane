/// AE-style tool button with a vector-drawn icon (no emoji, no tofu).
impl App {
    /// 3D model layer settings: material overrides, environment
    /// reflection source (layer / asset / precomp — video
    /// reflects moving footage), embedded animation.
    fn model_inspector(&mut self, ui: &mut egui::Ui, layer_id: Id, asset_id: Id, data: &ModelData) {
        let data = data.clone();
        let mut edit = |app: &mut Self, f: &dyn Fn(&mut ModelData)| {
            app.edit_layer(layer_id, |l| {
                if let LayerKind::Model { data, .. } = &mut l.kind {
                    f(data);
                }
            });
        };
        ui.label(egui::RichText::new("3Dモデル").strong());
        if let Some(asset) = self.editor.project.asset(asset_id) {
            ui.label(egui::RichText::new(format!(
                "{}  {}面 {}頂点",
                asset.name, asset.width, asset.height
            )).small().color(TEXT_DIM));
            if asset.width > 500_000 {
                ui.label(egui::RichText::new(
                    "面数が多いモデルです。プレビュー解像度を下げると軽くなります",
                ).small().color(egui::Color32::from_rgb(230, 180, 90)));
            }
        }
        ui.horizontal(|ui| {
            let mut v = data.normalize;
            if ui.checkbox(&mut v, "サイズ正規化（600px）").changed() {
                edit(self, &|d| d.normalize = v);
            }
            let mut wf = data.wireframe;
            if ui.checkbox(&mut wf, "ワイヤーフレーム").changed() {
                edit(self, &|d| d.wireframe = wf);
            }
        });
        ui.horizontal(|ui| {
            let mut unit = data.unit_scale;
            ui.label("単位スケール");
            if ui.add(egui::DragValue::new(&mut unit).range(0.0001..=10000.0).speed(0.01)).changed() {
                edit(self, &|d| d.unit_scale = unit);
            }
        });
        // Material overrides.
        ui.horizontal(|ui| {
            let mut use_tint = data.use_tint;
            if ui.checkbox(&mut use_tint, "色を上書き").changed() {
                edit(self, &|d| d.use_tint = use_tint);
            }
            let mut c = [data.tint[0] as f32, data.tint[1] as f32, data.tint[2] as f32];
            if ui.color_edit_button_rgb(&mut c).changed() {
                edit(self, &|d| {
                    d.tint = [c[0] as f64, c[1] as f64, c[2] as f64, 1.0];
                    d.use_tint = true;
                });
            }
        });
        let t = self.playhead;
        for (label, value, range, apply) in [
            ("金属度", data.metallic.eval(t), -1.0..=1.0, 0usize),
            ("粗さ", data.roughness.eval(t), -1.0..=1.0, 1usize),
            ("反射の強さ", data.reflection.eval(t), 0.0..=3.0, 2usize),
            ("環境ライト", data.env_intensity.eval(t), 0.0..=3.0, 3usize),
            ("環境の回転", data.env_rotation.eval(t), -360.0..=360.0, 4usize),
        ] {
            ui.horizontal(|ui| {
                ui.label(label);
                let mut v = value;
                if ui.add(egui::DragValue::new(&mut v).range(range).speed(0.01)).changed() {
                    self.edit_layer(layer_id, |l| {
                        if let LayerKind::Model { data, .. } = &mut l.kind {
                            let prop = match apply {
                                0 => &mut data.metallic,
                                1 => &mut data.roughness,
                                2 => &mut data.reflection,
                                3 => &mut data.env_intensity,
                                _ => &mut data.env_rotation,
                            };
                            prop.set_value_at(t, v);
                        }
                    });
                }
                if apply <= 1 && value < 0.0 {
                    ui.label(egui::RichText::new("モデル既定").small().color(TEXT_DIM));
                }
            });
        }
        ui.label(egui::RichText::new(
            "金属度・粗さは -1 でモデル既定。キーフレームはタイムラインの「3Dモデル」で",
        ).small().color(TEXT_DIM));
        // Environment source.
        ui.label(egui::RichText::new("環境反射（光・動画の映り込み）").strong());
        let comp = self.comp();
        let current_label = match data.env_source {
            EnvSource::None => "なし（スタジオ環境）".to_string(),
            EnvSource::Layer(id) => comp
                .as_ref()
                .and_then(|c| c.layer(id))
                .map(|l| format!("レイヤー: {}", l.name))
                .unwrap_or_else(|| "レイヤー: （不明）".into()),
            EnvSource::Asset(id) => self
                .editor
                .project
                .asset(id)
                .map(|a| format!("素材: {}", a.name))
                .unwrap_or_else(|| "素材: （不明）".into()),
            EnvSource::Comp(id) => self
                .editor
                .project
                .comp(id)
                .map(|c| format!("コンポ: {}", c.name))
                .unwrap_or_else(|| "コンポ: （不明）".into()),
        };
        let mut chosen: Option<EnvSource> = None;
        egui::ComboBox::from_id_salt("model-env-source")
            .selected_text(current_label)
            .width(260.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(data.env_source == EnvSource::None, "なし（スタジオ環境）").clicked() {
                    chosen = Some(EnvSource::None);
                }
                if let Some(comp) = &comp {
                    for other in &comp.layers {
                        if other.id == layer_id || !other.kind.is_visual() {
                            continue;
                        }
                        let src = EnvSource::Layer(other.id);
                        if ui.selectable_label(data.env_source == src,
                            format!("レイヤー: {}", other.name)).clicked() {
                            chosen = Some(src);
                        }
                    }
                }
                for asset in &self.editor.project.assets {
                    if !matches!(asset.kind, AssetKind::Image | AssetKind::Video) {
                        continue;
                    }
                    let src = EnvSource::Asset(asset.id);
                    if ui.selectable_label(data.env_source == src,
                        format!("素材: {}", asset.name)).clicked() {
                        chosen = Some(src);
                    }
                }
                for other_comp in &self.editor.project.compositions {
                    if other_comp.id == self.comp_id {
                        continue;
                    }
                    let src = EnvSource::Comp(other_comp.id);
                    if ui.selectable_label(data.env_source == src,
                        format!("コンポ: {}", other_comp.name)).clicked() {
                        chosen = Some(src);
                    }
                }
            });
        if let Some(src) = chosen {
            edit(self, &|d| d.env_source = src);
        }
        ui.horizontal(|ui| {
            ui.label("環境の形");
            for mode in [EnvMode::Equirect, EnvMode::Flat] {
                if ui.selectable_label(data.env_mode == mode, mode.label()).clicked() {
                    edit(self, &|d| d.env_mode = mode);
                }
            }
        });
        ui.label(egui::RichText::new(
            "動画素材・動画レイヤー・プリコンポーズを指定すると、動く映像がモデルに映り込みます",
        ).small().color(TEXT_DIM));
        // Embedded animation.
        ui.label(egui::RichText::new("内蔵アニメーション").strong());
        ui.horizontal(|ui| {
            let mut clip = data.anim_clip;
            ui.label("クリップ");
            if ui.add(egui::DragValue::new(&mut clip).range(-1..=64)).changed() {
                edit(self, &|d| d.anim_clip = clip);
            }
            ui.label(egui::RichText::new("-1 = 静止").small().color(TEXT_DIM));
            let mut loop_ = data.anim_loop;
            if ui.checkbox(&mut loop_, "ループ").changed() {
                edit(self, &|d| d.anim_loop = loop_);
            }
        });
        ui.horizontal(|ui| {
            let mut offset = data.anim_offset_sec;
            ui.label("オフセット");
            if ui.add(egui::DragValue::new(&mut offset).range(-60.0..=60.0).speed(0.05).suffix(" 秒")).changed() {
                edit(self, &|d| d.anim_offset_sec = offset);
            }
            let mut speed = data.anim_speed;
            ui.label("速度");
            if ui.add(egui::DragValue::new(&mut speed).range(-4.0..=4.0).speed(0.05)).changed() {
                edit(self, &|d| d.anim_speed = speed);
            }
        });
        ui.label(egui::RichText::new(
            "影は下のマテリアル欄「影を落とす／受ける」、光はライトレイヤーで",
        ).small().color(TEXT_DIM));
    }

    // ---------- footage preview / source monitor ----------

    pub fn reset_footage_state(&mut self) {
        self.selected_asset = None;
        self.source_asset = None;
        self.source_playing = false;
        self.source_anchor = None;
        self.footage_viewer = false;
        self.thumbnails.clear();
        self.thumb_pending.clear();
        self.source_texture = None;
        self.source_meta = None;
        self.source_peaks.clear();
        self.show_deliver = false;
    }

    fn poll_thumbnails(&mut self, ctx: &egui::Context) {
        let mut got = false;
        while let Ok((id, frame)) = self.thumb_rx.try_recv() {
            self.thumb_pending.remove(&id);
            if let Some((w, h, rgba)) = frame {
                let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                self.thumbnails.insert(
                    id,
                    ctx.load_texture(format!("thumb-{id}"), image, egui::TextureOptions::LINEAR),
                );
                got = true;
            }
        }
        if got {
            ctx.request_repaint();
        }
    }

    fn ensure_thumbnail(&mut self, asset: &Asset) {
        if asset.kind == AssetKind::Audio
            || self.thumbnails.contains_key(&asset.id)
            || self.thumb_pending.contains(&asset.id)
        {
            return;
        }
        // Models thumbnail without FFmpeg; other kinds need it.
        let tools = self.tools.clone();
        if tools.is_none() && asset.kind != AssetKind::Model {
            return;
        }
        self.thumb_pending.insert(asset.id);
        let tx = self.thumb_tx.clone();
        let asset = asset.clone();
        std::thread::spawn(move || {
            let frame = match &tools {
                Some(tools) => thumbnail_frame_cached(tools, &asset),
                None => kasane_media::model_loader::load_model(std::path::Path::new(&asset.path))
                    .ok()
                    .map(|scene| {
                        kasane_render::model_render::render_model_preview(
                            &scene, 232, 130, -28.0, 16.0, false,
                        )
                    }),
            }
            .map(|f| (f.width, f.height, f.to_rgba8()));
            let _ = tx.send((asset.id, frame));
        });
    }

    pub fn source_duration(&self, asset: &Asset) -> f64 {
        if asset.kind == AssetKind::Image
            || (asset.kind == AssetKind::Model && asset.duration_sec <= 0.0)
        {
            10.0
        } else {
            asset.duration_sec.max(0.0)
        }
    }

    /// Select an asset and load it into the source monitor
    /// (Kirihari: single click selects, double click opens).
    pub fn load_source(&mut self, asset_id: Id, open_viewer: bool) {
        let Some(asset) = self.editor.project.asset(asset_id).cloned() else {
            return;
        };
        if self.source_asset != Some(asset_id) {
            self.source_asset = Some(asset_id);
            self.source_t = 0.0;
            self.source_in = 0.0;
            self.source_out = match asset.kind {
                AssetKind::Image => 5.0,
                AssetKind::Model if asset.duration_sec <= 0.0 => 5.0,
                _ => asset.duration_sec,
            };
            self.source_playing = false;
            self.source_anchor = None;
            self.source_texture = None;
            self.source_meta = None;
            self.audio.stop();
        }
        self.selected_asset = Some(asset_id);
        if open_viewer {
            self.footage_viewer = true;
            self.show_deliver = false;
        }
        // Metadata (codec/size/...) via ffprobe, cached per asset.
        if self.source_meta.as_ref().map(|(id, _)| *id) != Some(asset_id) {
            if asset.kind == AssetKind::Model {
                let size_bytes = std::fs::metadata(&asset.path).map(|m| m.len()).unwrap_or(0);
                self.source_meta = Some((asset_id, AssetMeta {
                    kind: AssetKind::Model,
                    width: asset.width,
                    height: asset.height,
                    fps: 0.0,
                    duration_sec: asset.duration_sec,
                    has_audio: false,
                    video_codec: std::path::Path::new(&asset.path)
                        .extension().and_then(|e| e.to_str()).unwrap_or("")
                        .to_ascii_uppercase(),
                    audio_codec: String::new(),
                    size_bytes,
                    path: asset.path.clone(),
                }));
            } else if let Some(tools) = self.tools.clone() {
                if let Ok(meta) = asset_meta(&tools, &asset) {
                    self.source_meta = Some((asset_id, meta));
                }
            }
        }
    }

    pub fn set_source_in(&mut self) {
        let Some(asset) = self.source_asset.and_then(|id| self.editor.project.asset(id).cloned()) else { return };
        let duration = self.source_duration(&asset);
        self.source_in = self.source_t;
        if self.source_out <= self.source_in {
            self.source_out = (self.source_in + 1.0).min(duration);
        }
        self.status = format!("ソース I 点: {}", fmt_time(self.source_in));
    }

    pub fn set_source_out(&mut self) {
        self.source_out = self.source_t;
        if self.source_out <= self.source_in {
            self.source_in = (self.source_out - 1.0).max(0.0);
        }
        self.status = format!("ソース O 点: {}", fmt_time(self.source_out));
    }

    pub fn toggle_source_play(&mut self) {
        let Some(asset) = self.source_asset.and_then(|id| self.editor.project.asset(id).cloned()) else { return };
        if self.source_playing {
            self.source_playing = false;
            self.source_anchor = None;
            self.audio.stop();
            return;
        }
        // Source and comp playback are exclusive.
        self.playing = false;
        if self.source_t >= self.source_out && self.source_out > self.source_in {
            self.source_t = self.source_in;
        }
        self.source_playing = true;
        self.source_anchor = Some((Instant::now(), self.source_t));
        if asset.has_audio && self.audio.available {
            if let Some(tools) = self.tools.clone() {
                if !self.provider.audio_cache.contains_key(&asset.id) {
                    if let Ok(data) = kasane_media::audio::decode_audio(&tools, std::path::Path::new(&asset.path)) {
                        self.provider.audio_cache.insert(asset.id, data);
                    }
                }
                if let Some(data) = self.provider.audio_cache.get(&asset.id) {
                    let start = (self.source_t * kasane_media::audio::SAMPLE_RATE as f64) as usize;
                    self.audio.play(data.samples.clone(), start);
                }
            }
        }
    }

    fn update_source_clock(&mut self, ctx: &egui::Context) {
        if !self.source_playing {
            return;
        }
        let Some(asset) = self.source_asset.and_then(|id| self.editor.project.asset(id).cloned()) else {
            self.source_playing = false;
            return;
        };
        if let Some((anchor, t0)) = self.source_anchor {
            self.source_t = t0 + anchor.elapsed().as_secs_f64();
        }
        let limit = if self.source_out > self.source_in {
            self.source_out
        } else {
            self.source_duration(&asset)
        };
        if self.source_t >= limit {
            self.source_t = limit;
            self.source_playing = false;
            self.source_anchor = None;
            self.audio.stop();
        }
        ctx.request_repaint();
    }

    fn source_peaks_for(&mut self, asset: &Asset) -> Option<Vec<f32>> {
        if let Some(peaks) = self.source_peaks.get(&asset.id) {
            return Some(peaks.clone());
        }
        let tools = self.tools.clone()?;
        if !self.provider.audio_cache.contains_key(&asset.id) {
            let data = kasane_media::audio::decode_audio(&tools, std::path::Path::new(&asset.path)).ok()?;
            self.provider.audio_cache.insert(asset.id, data);
        }
        let peaks = self.provider.audio_cache.get(&asset.id)?.peaks(600);
        self.source_peaks.insert(asset.id, peaks.clone());
        Some(peaks)
    }

    fn source_texture_for(&mut self, ctx: &egui::Context, asset: &Asset) -> Option<egui::TextureHandle> {
        let key_t = if asset.kind == AssetKind::Image {
            0
        } else if asset.kind == AssetKind::Model {
            // Orbit angles + wireframe as the cache key.
            ((self.model_yaw * 2.0).round() as i64) * 100000
                + ((self.model_pitch * 2.0).round() as i64) * 10
                + self.model_wireframe as i64
        } else {
            (self.source_t * 30.0).round() as i64
        };
        if let Some((id, t, tex)) = &self.source_texture {
            if *id == asset.id && *t == key_t {
                return Some(tex.clone());
            }
        }
        let frame = if asset.kind == AssetKind::Model {
            let scene = self.provider.model_scene(asset)?;
            let rendered = kasane_render::model_render::render_model_preview(
                &scene, 640, 400, self.model_yaw, self.model_pitch, self.model_wireframe,
            );
            let mut out = kasane_render::Frame::filled(640, 400, [0.10, 0.10, 0.11, 1.0]);
            for (dst, src) in out.px.chunks_exact_mut(4).zip(rendered.px.chunks_exact(4)) {
                let a = src[3].clamp(0.0, 1.0);
                for i in 0..3 {
                    dst[i] = src[i] * a + dst[i] * (1.0 - a);
                }
                dst[3] = 1.0;
            }
            out
        } else {
            let tools = self.tools.clone()?;
            extract_frame_scaled(&tools, asset, self.source_t, 854, 480)?
        };
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [frame.width as usize, frame.height as usize],
            &frame.to_rgba8(),
        );
        let tex = ctx.load_texture("source-preview", image, egui::TextureOptions::LINEAR);
        self.source_texture = Some((asset.id, key_t, tex.clone()));
        Some(tex)
    }

    /// Picture / waveform area of the source monitor (Kirihari).
    fn footage_picture(&mut self, ui: &mut egui::Ui, asset: &Asset, height: f32) {
        let duration = self.source_duration(asset).max(0.001);
        let sense = if asset.kind == AssetKind::Model {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::hover()
        };
        let (rect, picture_resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            sense,
        );
        if asset.kind == AssetKind::Model && picture_resp.dragged() {
            let d = picture_resp.drag_delta();
            self.model_yaw += d.x as f64 * 0.5;
            self.model_pitch = (self.model_pitch + d.y as f64 * 0.5).clamp(-85.0, 85.0);
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::BLACK);
        if asset.kind == AssetKind::Audio {
            match self.source_peaks_for(asset) {
                Some(peaks) if !peaks.is_empty() => {
                    let wave = rect.shrink(8.0);
                    let mid = wave.center().y;
                    let half = wave.height() * 0.45;
                    let steps = wave.width().max(1.0) as usize;
                    for i in 0..steps {
                        let bucket = i * peaks.len() / steps;
                        let amp = peaks.get(bucket).copied().unwrap_or(0.0);
                        let x = wave.left() + i as f32;
                        painter.line_segment(
                            [egui::pos2(x, mid - amp * half), egui::pos2(x, mid + amp * half)],
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 200, 140)),
                        );
                    }
                    let px = wave.left() + (self.source_t / duration) as f32 * wave.width();
                    painter.line_segment(
                        [egui::pos2(px, wave.top()), egui::pos2(px, wave.bottom())],
                        egui::Stroke::new(1.5_f32, PLAYHEAD),
                    );
                }
                _ => {
                    painter.text(rect.center(), egui::Align2::CENTER_CENTER, "音声",
                        egui::FontId::proportional(14.0), TEXT_DIM);
                }
            }
        } else {
            let ctx = ui.ctx().clone();
            match self.source_texture_for(&ctx, asset) {
                Some(tex) => {
                    let size = tex.size_vec2();
                    let scale = (rect.width() / size.x).min(rect.height() / size.y);
                    let draw = egui::Rect::from_center_size(rect.center(), size * scale);
                    painter.image(tex.id(), draw,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE);
                }
                None => {
                    painter.text(rect.center(), egui::Align2::CENTER_CENTER,
                        if self.tools.is_none() && asset.kind != AssetKind::Model { "FFmpegが無いためプレビューできません" } else { "プレビューできません" },
                        egui::FontId::proportional(12.0), TEXT_DIM);
                }
            }
        }
    }

    /// Transport + scrub bar with I/O range (Kirihari source monitor).
    fn source_transport(&mut self, ui: &mut egui::Ui, asset: &Asset) {
        let duration = self.source_duration(asset).max(0.001);
        let fps = self.comp().map(|c| c.fps).unwrap_or(30.0);
        ui.horizontal_wrapped(|ui| {
            let label = if self.source_playing { "停止" } else { "再生" };
            if ui.button(label).clicked() {
                self.toggle_source_play();
            }
            ui.label(egui::RichText::new(format!(
                "{} / {}",
                fmt_timecode(self.source_t, fps),
                fmt_timecode(duration, fps)
            )).monospace());
            if ui.button("I点").on_hover_text("イン点 (I)").clicked() {
                self.set_source_in();
            }
            if ui.button("O点").on_hover_text("アウト点 (O)").clicked() {
                self.set_source_out();
            }
        });
        let (bar, bar_resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 22.0),
            egui::Sense::click_and_drag(),
        );
        let painter = ui.painter_at(bar);
        painter.rect_filled(bar, 2.0, egui::Color32::from_rgb(40, 40, 40));
        let x_of = |t: f64| bar.left() + (t / duration) as f32 * bar.width();
        let (in_x, out_x) = (x_of(self.source_in), x_of(self.source_out));
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(in_x, bar.top() + 3.0),
                egui::pos2(out_x, bar.bottom() - 3.0),
            ),
            2.0,
            ACCENT.gamma_multiply(0.55),
        );
        for (x, label) in [(in_x, "I"), (out_x, "O")] {
            painter.line_segment(
                [egui::pos2(x, bar.top()), egui::pos2(x, bar.bottom())],
                egui::Stroke::new(2.0_f32, egui::Color32::WHITE),
            );
            painter.text(egui::pos2(x, bar.top() - 1.0), egui::Align2::CENTER_BOTTOM,
                label, egui::FontId::proportional(9.0), TEXT_DIM);
        }
        let px = x_of(self.source_t);
        painter.line_segment(
            [egui::pos2(px, bar.top()), egui::pos2(px, bar.bottom())],
            egui::Stroke::new(2.0_f32, PLAYHEAD),
        );
        if bar_resp.clicked() || bar_resp.dragged() {
            if let Some(pos) = bar_resp.interact_pointer_pos() {
                let t = ((pos.x - bar.left()) / bar.width()) as f64 * duration;
                self.source_t = t.clamp(0.0, duration);
                if self.source_playing {
                    self.source_anchor = Some((Instant::now(), self.source_t));
                }
            }
        }
        if asset.kind == AssetKind::Model {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("ドラッグで回転").small().color(TEXT_DIM));
                ui.checkbox(&mut self.model_wireframe, "ワイヤーフレーム");
                if ui.small_button("視点リセット").clicked() {
                    self.model_yaw = -28.0;
                    self.model_pitch = 16.0;
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label(format!(
                "I/O: {} 〜 {}（{}）",
                fmt_time(self.source_in),
                fmt_time(self.source_out),
                fmt_time((self.source_out - self.source_in).max(0.0))
            ));
            if ui.button("レイヤーとして追加").clicked() {
                let (i, o) = (self.source_in, self.source_out);
                self.add_asset_layer_range(asset.id, i, o);
                self.footage_viewer = false;
                self.status = format!("{} をレイヤーとして追加しました（I/O反映）", asset.name);
            }
        });
    }

    fn source_meta_lines(&self, ui: &mut egui::Ui, asset: &Asset) {
        let kind = match asset.kind {
            AssetKind::Video => "動画",
            AssetKind::Audio => "音声",
            AssetKind::Image => "画像",
            AssetKind::Model => "3Dモデル",
        };
        let mut line = format!("{kind}");
        if asset.kind == AssetKind::Model {
            line += &format!("  {}面  {}頂点", asset.width, asset.height);
            if asset.duration_sec > 0.0 {
                line += &format!("  アニメーション {}", fmt_time(asset.duration_sec));
            }
        } else if asset.width > 0 {
            line += &format!("  {}x{}", asset.width, asset.height);
        }
        if asset.fps > 0.0 {
            line += &format!("  {:.2}fps", asset.fps);
        }
        if asset.duration_sec > 0.0 && asset.kind != AssetKind::Model {
            line += &format!("  {}", fmt_time(asset.duration_sec));
        }
        if let Some((id, meta)) = &self.source_meta {
            if *id == asset.id {
                let codec = if !meta.video_codec.is_empty() {
                    meta.video_codec.clone()
                } else {
                    meta.audio_codec.clone()
                };
                if !codec.is_empty() {
                    line += &format!("  {codec}");
                }
                if meta.has_audio && !meta.audio_codec.is_empty() && meta.video_codec != meta.audio_codec {
                    line += &format!("+{}", meta.audio_codec);
                }
                line += &format!("  {}", fmt_bytes(meta.size_bytes));
            }
        }
        ui.label(egui::RichText::new(line).small().color(egui::Color32::from_gray(175)));
        ui.label(egui::RichText::new(&asset.path).small().color(TEXT_DIM));
    }

    /// Media bin in the project panel: grid/list + preview
    /// (Kirihari project panel).
    fn asset_bin(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("素材");
            ui.selectable_value(&mut self.media_grid, true, "グリッド");
            ui.selectable_value(&mut self.media_grid, false, "リスト");
            if ui.small_button("読み込み").on_hover_text("素材を読み込む").clicked() {
                self.import_assets();
            }
            ui.label(egui::RichText::new("8bpc").small().color(egui::Color32::from_gray(140)))
                .on_hover_text("色深度: チャンネルあたり8ビット");
        });
        let mut use_proxies = self.provider.use_proxies;
        if ui
            .checkbox(&mut use_proxies, "プレビューにプロキシを使う")
            .on_hover_text("書き出しは常に原寸素材を使います")
            .changed()
        {
            self.provider.use_proxies = use_proxies;
            self.provider.clear_caches();
            self.dirty = true;
            self.save_workspace_now();
        }
        let assets: Vec<Asset> = self.editor.project.assets.clone();
        if assets.is_empty() {
            ui.label(egui::RichText::new("素材がまだありません。\n「読み込み」から動画・音声・画像を取り込んでください。")
                .small().color(egui::Color32::from_gray(130)));
        } else {
            egui::ScrollArea::vertical().max_height(232.0).show(ui, |ui| {
                if self.media_grid {
                    ui.horizontal_wrapped(|ui| {
                        for asset in &assets {
                            self.media_grid_cell(ui, asset);
                        }
                    });
                } else {
                    for asset in &assets {
                        self.media_list_row(ui, asset);
                    }
                }
            });
        }
        // Selected-asset preview (source monitor, compact).
        if let Some(asset) = self.selected_asset
            .and_then(|id| self.editor.project.asset(id).cloned())
        {
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&asset.name).strong());
                if ui.small_button("ソースモニタへ").clicked() {
                    self.load_source(asset.id, true);
                }
            });
            self.footage_picture(ui, &asset, 132.0);
            self.source_transport(ui, &asset);
            self.source_meta_lines(ui, &asset);
        }
        ui.label(egui::RichText::new("ダブルクリックでソースモニタに開きます。I/O点を設定してレイヤー化できます。")
            .small().color(TEXT_DIM));
    }

    fn asset_context_menu(&mut self, ui: &mut egui::Ui, asset: &Asset) {
        if ui.button("ソースモニタへ").clicked() { self.load_source(asset.id, true); ui.close_menu(); }
        if ui.button("レイヤーとして追加").clicked() { self.add_asset_layer(asset.id); ui.close_menu(); }
        if asset.kind == AssetKind::Video {
            let has_proxy = kasane_media::proxy::proxy_exists(Path::new(&asset.path));
            let label = if self.proxy_busy.contains(&asset.id) {
                "プロキシ生成中…"
            } else if has_proxy {
                "プロキシを再生成"
            } else {
                "プロキシを生成"
            };
            if ui.add_enabled(!self.proxy_busy.contains(&asset.id), egui::Button::new(label)).clicked() {
                self.generate_proxy_for(asset.id);
                ui.close_menu();
            }
        }
        if ui.button("素材を削除").clicked() {
            self.checkpoint();
            self.editor.project.assets.retain(|a| a.id != asset.id);
            if self.selected_asset == Some(asset.id) { self.selected_asset = None; }
            if self.source_asset == Some(asset.id) { self.source_asset = None; self.footage_viewer = false; }
            self.thumbnails.remove(&asset.id);
            self.mark_dirty();
            ui.close_menu();
        }
    }

    fn media_grid_cell(&mut self, ui: &mut egui::Ui, asset: &Asset) {
        self.ensure_thumbnail(asset);
        let selected = self.selected_asset == Some(asset.id);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(124.0, 104.0), egui::Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, egui::Color32::from_rgb(42, 42, 42));
        let thumb_rect = egui::Rect::from_min_size(rect.min + egui::vec2(4.0, 4.0), egui::vec2(116.0, 64.0));
        painter.rect_filled(thumb_rect, 2.0, egui::Color32::BLACK);
        if let Some(tex) = self.thumbnails.get(&asset.id) {
            let size = tex.size_vec2();
            let scale = (thumb_rect.width() / size.x).min(thumb_rect.height() / size.y);
            let draw = egui::Rect::from_center_size(thumb_rect.center(), size * scale);
            painter.image(tex.id(), draw,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE);
        } else {
            let label = match asset.kind {
                AssetKind::Video => "動画",
                AssetKind::Audio => "音声",
                AssetKind::Image => "画像",
                AssetKind::Model => "3Dモデル",
            };
            painter.text(thumb_rect.center(), egui::Align2::CENTER_CENTER, label,
                egui::FontId::proportional(12.0), TEXT_DIM);
        }
        let clip_painter = painter.with_clip_rect(rect);
        clip_painter.text(rect.min + egui::vec2(4.0, 72.0), egui::Align2::LEFT_TOP,
            &asset.name, egui::FontId::proportional(11.0),
            egui::Color32::from_rgb(214, 214, 214));
        painter.text(rect.min + egui::vec2(4.0, 88.0), egui::Align2::LEFT_TOP,
            if asset.kind == AssetKind::Model {
                format!("{}面", asset.width)
            } else {
                fmt_time(asset.duration_sec)
            }, egui::FontId::proportional(10.0), TEXT_DIM);
        if asset.kind == AssetKind::Video {
            let label = if self.proxy_busy.contains(&asset.id) {
                Some("プロキシ生成中")
            } else if kasane_media::proxy::proxy_exists(Path::new(&asset.path)) {
                Some("プロキシ有")
            } else {
                None
            };
            if let Some(label) = label {
                painter.text(rect.min + egui::vec2(120.0, 88.0), egui::Align2::RIGHT_TOP,
                    label, egui::FontId::proportional(9.0),
                    egui::Color32::from_rgb(120, 200, 140));
            }
        }
        if selected {
            painter.rect_stroke(rect.shrink(1.0), 2.0, egui::Stroke::new(2.0_f32, ACCENT));
        }
        if response.clicked() {
            self.load_source(asset.id, false);
        }
        if response.double_clicked() {
            self.load_source(asset.id, true);
        }
        response.context_menu(|ui| {
            self.asset_context_menu(ui, asset);
        });
    }

    fn media_list_row(&mut self, ui: &mut egui::Ui, asset: &Asset) {
        self.ensure_thumbnail(asset);
        let selected = self.selected_asset == Some(asset.id);
        ui.horizontal(|ui| {
            if let Some(tex) = self.thumbnails.get(&asset.id) {
                ui.image((tex.id(), egui::vec2(48.0, 27.0)));
            } else {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(48.0, 27.0), egui::Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 2.0, egui::Color32::BLACK);
                let label = match asset.kind {
                    AssetKind::Video => "動画",
                    AssetKind::Audio => "音声",
                    AssetKind::Image => "画像",
                    AssetKind::Model => "3Dモデル",
                };
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, label,
                    egui::FontId::proportional(10.0), TEXT_DIM);
            }
            let kind_label = match asset.kind {
                AssetKind::Video => "動画",
                AssetKind::Audio => "音声",
                AssetKind::Image => "画像",
                AssetKind::Model => "3Dモデル",
            };
            let resp = ui.selectable_label(selected,
                if asset.kind == AssetKind::Model {
                    format!("{}\n{kind_label} {}面", asset.name, asset.width)
                } else {
                    format!("{}\n{kind_label} {}", asset.name, fmt_time(asset.duration_sec))
                });
            if resp.clicked() {
                self.load_source(asset.id, false);
            }
            if resp.double_clicked() {
                self.load_source(asset.id, true);
            }
            if ui.button("追加").clicked() {
                self.add_asset_layer(asset.id);
            }
            if asset.kind == AssetKind::Video {
                if self.proxy_busy.contains(&asset.id) {
                    ui.label(egui::RichText::new("プロキシ生成中").small().color(TEXT_DIM));
                } else if kasane_media::proxy::proxy_exists(Path::new(&asset.path)) {
                    ui.label(egui::RichText::new("プロキシ有").small().color(egui::Color32::from_rgb(120, 200, 140)));
                } else if ui.small_button("プロキシ生成").clicked() {
                    self.generate_proxy_for(asset.id);
                }
            }
            resp.context_menu(|ui| {
                self.asset_context_menu(ui, asset);
            });
        });
        ui.separator();
    }

    /// Footage viewer in the comp area (Kirihari source monitor).
    fn source_monitor_view(&mut self, ui: &mut egui::Ui) {
        let Some(asset) = self.source_asset
            .and_then(|id| self.editor.project.asset(id).cloned())
        else {
            self.footage_viewer = false;
            return;
        };
        ui.horizontal(|ui| {
            ui.heading("ソースモニタ");
            ui.label(&asset.name);
            if ui.button("コンポに戻る").clicked() {
                self.footage_viewer = false;
                self.source_playing = false;
                self.audio.stop();
            }
        });
        let avail = ui.available_size();
        let picture_h = (avail.y - 150.0).max(120.0);
        self.footage_picture(ui, &asset, picture_h);
        self.source_transport(ui, &asset);
        self.source_meta_lines(ui, &asset);
    }

    /// Bottom page bar (Kirihari: page buttons, selected = blue).
    fn page_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("page_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (deliver, label) in [(false, "コンポジション"), (true, "デリバー")] {
                    let selected = self.show_deliver == deliver;
                    let btn = egui::Button::new(label)
                        .fill(if selected { ACCENT } else { egui::Color32::from_rgb(51, 51, 51) })
                        .min_size(egui::vec2(140.0, 26.0));
                    if ui.add(btn).clicked() {
                        self.show_deliver = deliver;
                    }
                }
                if self.queue_running.is_some() {
                    let running = self.export_queue.iter().find(|j| j.state == JobState::Running);
                    let frac = running.map(|j| j.progress as f32).unwrap_or(0.0);
                    ui.add(egui::ProgressBar::new(frac).desired_width(160.0)
                        .text(format!("書き出し {:.0}%", frac * 100.0)));
                    if ui.button("キャンセル").clicked() {
                        self.cancel_queue_job();
                    }
                }
                ui.label(egui::RichText::new(&self.status).small().color(TEXT_DIM));
            });
        });
    }

    // ---------- deliver (Kirihari export page + queue) ----------

    fn ensure_encoders(&mut self) {
        if self.encoders_cache.is_some() {
            return;
        }
        let Some(tools) = self.tools.clone() else {
            self.encoders_cache = Some(Err("FFmpegが見つかりません".to_string()));
            return;
        };
        self.encoders_cache = Some(match list_encoders(&tools) {
            Ok(set) => Ok(ENCODER_PREFERENCE
                .iter()
                .filter(|e| set.contains(**e))
                .map(|e| e.to_string())
                .collect()),
            Err(e) => Err(e.to_string()),
        });
    }

    fn apply_deliver_preset(&mut self, preset: DeliverPreset) {
        // Selection only: the preset resolution applies to each
        // queued job, not to the composition itself.
        self.deliver_preset = preset;
        self.deliver_encoder = preset.encoder().map(|e| e.to_string());
    }

    pub fn enqueue_export_job(&mut self, preset: DeliverPreset, out_path: PathBuf, loudnorm: bool) -> u64 {
        // Avoid two queued jobs writing the same file.
        let mut out_path = out_path;
        if self.export_queue.iter().any(|j| j.out_path == out_path) {
            let stem = out_path.file_stem().map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "output".to_string());
            let ext = out_path.extension().map(|e| e.to_string_lossy().into_owned());
            let slug = preset.slug();
            let make = |suffix: &str| match &ext {
                Some(ext) => out_path.with_file_name(format!("{stem}-{slug}{suffix}.{ext}")),
                None => out_path.with_file_name(format!("{stem}-{slug}{suffix}")),
            };
            let mut candidate = make("");
            let mut n = 2;
            while self.export_queue.iter().any(|j| j.out_path == candidate) {
                candidate = make(&format!("-{n}"));
                n += 1;
            }
            out_path = candidate;
        }
        let comp = self.comp();
        let (cw, ch) = comp.as_ref().map(|c| (c.width, c.height)).unwrap_or((1920, 1080));
        let (ow, oh) = preset.output_resolution(cw, ch);
        let frame_range = if self.deliver_range_enabled {
            Some((
                self.deliver_range_start.min(self.deliver_range_end),
                self.deliver_range_start.max(self.deliver_range_end),
            ))
        } else {
            None
        };
        let range_label = match frame_range {
            Some((a, b)) => format!(" / {a}f〜{b}f"),
            None => String::new(),
        };
        let label = format!(
            "{}（{}x{} / {}{}{}）",
            preset.label(), ow, oh,
            self.deliver_format.label(),
            range_label,
            if loudnorm && self.deliver_format == ExportFormat::Mp4 { " / -14 LUFS" } else { "" }
        );
        let mut settings =
            ExportSettings::for_preset(preset, self.deliver_encoder.clone(), loudnorm);
        settings.format = self.deliver_format;
        settings.frame_range = frame_range;
        let id = self.next_queue_id;
        self.next_queue_id += 1;
        self.export_queue.push(QueueJobUi {
            id,
            label,
            out_path,
            state: JobState::Pending,
            progress: 0.0,
            encoder: None,
            loudness: None,
            loudness_error: None,
            project: self.editor.project.clone(),
            comp_id: self.comp_id,
            settings,
        });
        id
    }

    pub fn start_export_queue(&mut self) {
        if self.queue_running.is_some() {
            return;
        }
        let Some(tools) = self.tools.clone() else {
            self.status = "FFmpegが無いため書き出せません".into();
            return;
        };
        let pending: Vec<ExportJob> = self.export_queue.iter()
            .filter(|j| j.state == JobState::Pending)
            .map(|j| ExportJob {
                project: j.project.clone(),
                comp_id: j.comp_id,
                out_path: j.out_path.clone(),
                settings: j.settings.clone(),
                workers: 0,
            })
            .collect();
        let job_ids: Vec<u64> = self.export_queue.iter()
            .filter(|j| j.state == JobState::Pending)
            .map(|j| j.id)
            .collect();
        if pending.is_empty() {
            self.status = "書き出しキューに待機中のジョブがありません".into();
            return;
        }
        self.playing = false;
        self.source_playing = false;
        self.audio.stop();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop_all = Arc::new(AtomicBool::new(false));
        let cancel_thread = Arc::clone(&cancel);
        let stop_thread = Arc::clone(&stop_all);
        let (tx, rx) = mpsc::channel::<QueueMsg>();
        std::thread::spawn(move || {
            // One job per backend call so loudness can be measured
            // right after each job and a single job can be
            // cancelled without stopping the rest (Kirihari).
            for (pos, job) in pending.iter().enumerate() {
                if stop_thread.load(Ordering::Relaxed) {
                    let _ = tx.send(QueueMsg::Event(QueueEvent::Finished {
                        index: pos,
                        state: JobState::Cancelled,
                    }));
                    continue;
                }
                cancel_thread.store(false, Ordering::Relaxed);
                let event_tx = tx.clone();
                let outcomes = run_export_queue(
                    &tools,
                    std::slice::from_ref(job),
                    &cancel_thread,
                    &mut |event| {
                        let event = match event {
                            QueueEvent::Started { .. } => QueueEvent::Started { index: pos },
                            QueueEvent::Progress { fraction, .. } => {
                                QueueEvent::Progress { index: pos, fraction }
                            }
                            QueueEvent::Finished { state, .. } => {
                                QueueEvent::Finished { index: pos, state }
                            }
                        };
                        let _ = event_tx.send(QueueMsg::Event(event));
                    },
                );
                if let Some(outcome) = outcomes.into_iter().next() {
                    if let Some(report) = &outcome.report {
                        let _ = tx.send(QueueMsg::Report(
                            pos,
                            report.encoder.clone(),
                            report.retried_with_cpu,
                        ));
                    }
                    if outcome.state == JobState::Done && job.settings.loudnorm {
                        let measured = measure_loudness(&tools, &job.out_path)
                            .map_err(|e| e.to_string());
                        let _ = tx.send(QueueMsg::Loudness(pos, measured));
                    }
                }
            }
            let _ = tx.send(QueueMsg::AllDone);
        });
        self.queue_running = Some(QueueRunning { receiver: rx, cancel, stop_all, job_ids });
        self.status = "書き出しキューを実行中…".into();
    }

    fn cancel_queue_job(&mut self) {
        if let Some(running) = &self.queue_running {
            running.cancel.store(true, Ordering::Relaxed);
            self.status = "現在の書き出しジョブをキャンセルしています…".into();
        }
    }

    fn cancel_export_queue(&mut self) {
        if let Some(running) = &self.queue_running {
            running.stop_all.store(true, Ordering::Relaxed);
            running.cancel.store(true, Ordering::Relaxed);
            self.status = "書き出しキュー全体をキャンセルしています…".into();
        }
    }

    fn poll_export_queue(&mut self, ctx: &egui::Context) {
        let Some(running) = &mut self.queue_running else { return };
        let job_ids = running.job_ids.clone();
        let mut messages = Vec::new();
        while let Ok(msg) = running.receiver.try_recv() {
            messages.push(msg);
        }
        let mut all_done = false;
        for msg in messages {
            match msg {
                QueueMsg::Event(event) => {
                    let index = match &event {
                        QueueEvent::Started { index } => *index,
                        QueueEvent::Progress { index, .. } => *index,
                        QueueEvent::Finished { index, .. } => *index,
                    };
                    if let Some(job) = job_ids.get(index)
                        .and_then(|id| self.export_queue.iter_mut().find(|j| j.id == *id))
                    {
                        match event {
                            QueueEvent::Started { .. } => {
                                job.state = JobState::Running;
                                job.progress = 0.0;
                            }
                            QueueEvent::Progress { fraction, .. } => {
                                job.progress = fraction.clamp(0.0, 1.0);
                            }
                            QueueEvent::Finished { state, .. } => {
                                if state == JobState::Done {
                                    job.progress = 1.0;
                                }
                                job.state = state;
                            }
                        }
                    }
                }
                QueueMsg::Report(index, encoder, retried) => {
                    if let Some(job) = job_ids.get(index)
                        .and_then(|id| self.export_queue.iter_mut().find(|j| j.id == *id))
                    {
                        job.encoder = Some(if retried {
                            format!("{encoder}（GPU失敗のためCPUへ自動再試行）")
                        } else {
                            encoder
                        });
                    }
                }
                QueueMsg::Loudness(index, measured) => {
                    if let Some(job) = job_ids.get(index)
                        .and_then(|id| self.export_queue.iter_mut().find(|j| j.id == *id))
                    {
                        match measured {
                            Ok(report) => job.loudness = Some(report),
                            Err(e) => job.loudness_error = Some(e),
                        }
                    }
                }
                QueueMsg::AllDone => all_done = true,
            }
        }
        if all_done {
            self.queue_running = None;
            let done = self.export_queue.iter().filter(|j| j.state == JobState::Done).count();
            let failed = self.export_queue.iter()
                .filter(|j| matches!(j.state, JobState::Failed(_))).count();
            self.status = format!("書き出しキュー完了（完了 {done} 件 / 失敗 {failed} 件）");
        } else {
            ctx.request_repaint();
        }
    }

    fn deliver_page(&mut self, ui: &mut egui::Ui) {
        self.ensure_encoders();
        ui.heading("デリバー（書き出し）");
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.label("プリセットと出力先を選んで「キューに追加」すると、ジョブが順番に書き出されます（例: YouTube 1080p と縦動画を同時に出せます）。プリセット解像度はジョブ側にだけ適用され、コンポジション解像度は変更されません。書き出しは常に原寸素材（プロキシ不使用）です。");
            ui.horizontal_wrapped(|ui| {
                for preset in DeliverPreset::ALL {
                    let selected = self.deliver_preset == preset;
                    let btn = egui::Button::new(format!("{}\n{}", preset.label(), preset.note()))
                        .fill(if selected { ACCENT } else { egui::Color32::from_rgb(51, 51, 51) })
                        .min_size(egui::vec2(210.0, 52.0));
                    if ui.add(btn).clicked() {
                        self.apply_deliver_preset(preset);
                    }
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label("形式:");
                for format in ExportFormat::ALL {
                    if ui
                        .selectable_label(self.deliver_format == format, format.label())
                        .clicked()
                    {
                        self.deliver_format = format;
                        self.deliver_out = None;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.deliver_range_enabled, "フレーム範囲を指定");
                ui.add_enabled(
                    self.deliver_range_enabled,
                    egui::DragValue::new(&mut self.deliver_range_start).range(0..=100000).suffix(" f"),
                );
                ui.label("〜");
                ui.add_enabled(
                    self.deliver_range_enabled,
                    egui::DragValue::new(&mut self.deliver_range_end).range(0..=100000).suffix(" f"),
                );
                if ui.button("コンポ全範囲").clicked() {
                    if let Some(comp) = self.comp() {
                        self.deliver_range_start = 0;
                        self.deliver_range_end = (comp.duration_frames - 1).max(0);
                        self.deliver_range_enabled = true;
                    }
                }
                if ui.button("現在フレームのみ").clicked() {
                    let f = self.playhead.round() as i64;
                    self.deliver_range_start = f;
                    self.deliver_range_end = f;
                    self.deliver_range_enabled = true;
                }
            });
            if let Some(comp) = self.comp() {
                ui.label(format!(
                    "現在のコンポジション: {}（{}x{} / {}fps / 長さ {}）",
                    comp.name,
                    comp.width,
                    comp.height,
                    comp.fps,
                    fmt_timecode(comp.duration_frames as f64 / comp.fps.max(1.0), comp.fps)
                ));
            }
            match &self.encoders_cache {
                Some(Ok(list)) => {
                    let set: std::collections::HashSet<String> = list.iter().cloned().collect();
                    let auto = pick_encoder(&set, None).unwrap_or_else(|| "なし".to_string());
                    ui.label(format!(
                        "利用可能なH.264エンコーダ: {}",
                        if list.is_empty() { "なし".to_string() } else { list.join(", ") }
                    ));
                    ui.label(format!("自動選択: {auto}（QSV → NVENC → libx264、GPU失敗時はCPUへ自動再試行）"));
                    ui.horizontal(|ui| {
                        ui.label("エンコーダ:");
                        let current = self.deliver_encoder.clone().unwrap_or_else(|| "自動".to_string());
                        egui::ComboBox::from_id_salt("deliver_encoder")
                            .selected_text(current)
                            .show_ui(ui, |ui| {
                                if ui.selectable_label(self.deliver_encoder.is_none(), "自動").clicked() {
                                    self.deliver_encoder = None;
                                }
                                for enc in list {
                                    if ui.selectable_label(
                                        self.deliver_encoder.as_deref() == Some(enc.as_str()),
                                        enc,
                                    ).clicked() {
                                        self.deliver_encoder = Some(enc.clone());
                                    }
                                }
                            });
                    });
                }
                Some(Err(e)) => {
                    ui.colored_label(egui::Color32::from_rgb(220, 80, 80), e);
                }
                None => {
                    ui.label("エンコーダを確認中…");
                }
            }
            ui.label(format!("音声ビットレート: {}kbps（プリセット）", self.deliver_preset.audio_kbps()));
            ui.add_enabled(
                self.deliver_format == ExportFormat::Mp4,
                egui::Checkbox::new(
                    &mut self.deliver_loudnorm,
                    "YouTube向け音量（-14 LUFS）にそろえる（完了後に実測値を表示）",
                ),
            );
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("出力先:");
                match &self.deliver_out {
                    Some(p) => ui.label(p.display().to_string()),
                    None => ui.label("（未選択）"),
                };
                if ui.button("選択…").clicked() {
                    if let Some(p) = self.pick_deliver_output() {
                        self.deliver_out = Some(p);
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button("キューに追加").clicked() {
                    let out = match self.deliver_out.clone() {
                        Some(p) => Some(p),
                        None => self.pick_deliver_output(),
                    };
                    if let Some(out) = out {
                        self.deliver_out = Some(out.clone());
                        let preset = self.deliver_preset;
                        let loudnorm = self.deliver_loudnorm;
                        self.enqueue_export_job(preset, out, loudnorm);
                        self.status = "書き出しキューに追加しました".into();
                    }
                }
                let pending = self.export_queue.iter()
                    .filter(|j| j.state == JobState::Pending).count();
                if ui.add_enabled(
                    self.queue_running.is_none() && pending > 0,
                    egui::Button::new(format!("キューを実行（待機 {pending} 件）")),
                ).clicked() {
                    self.start_export_queue();
                }
                if self.queue_running.is_some() {
                    if ui.button("現在のジョブをキャンセル").clicked() {
                        self.cancel_queue_job();
                    }
                    if ui.button("キュー全体をキャンセル").clicked() {
                        self.cancel_export_queue();
                    }
                }
                if ui.button("完了・失敗したジョブを消去").clicked() {
                    self.export_queue.retain(|j| {
                        matches!(j.state, JobState::Pending | JobState::Running)
                    });
                }
            });
            ui.separator();
            ui.heading("書き出しキュー");
            if self.export_queue.is_empty() {
                ui.label("キューは空です。プリセットと出力先を選んで「キューに追加」してください。");
            }
            let mut remove_id: Option<u64> = None;
            let mut cancel_current = false;
            for job in &self.export_queue {
                ui.horizontal(|ui| {
                    let (state_label, colour) = match &job.state {
                        JobState::Pending => ("待機中", TEXT_DIM),
                        JobState::Running => ("書き出し中", ACCENT),
                        JobState::Done => ("完了", egui::Color32::from_rgb(110, 200, 130)),
                        JobState::Failed(_) => ("失敗", egui::Color32::from_rgb(220, 80, 80)),
                        JobState::Cancelled => ("キャンセル", TEXT_DIM),
                    };
                    ui.colored_label(colour, state_label);
                    ui.label(egui::RichText::new(&job.label).strong());
                    ui.label(egui::RichText::new(job.out_path.display().to_string())
                        .size(11.0).color(TEXT_DIM));
                    if job.state == JobState::Running {
                        ui.add(egui::ProgressBar::new(job.progress as f32)
                            .desired_width(180.0)
                            .text(format!("{:.0}%", job.progress * 100.0)));
                        if ui.button("キャンセル").clicked() {
                            cancel_current = true;
                        }
                    } else if ui.button("削除").clicked() {
                        remove_id = Some(job.id);
                    }
                });
                if let Some(encoder) = &job.encoder {
                    ui.label(egui::RichText::new(format!("　エンコーダ: {encoder}"))
                        .size(11.0).color(TEXT_DIM));
                }
                if let Some(loudness) = &job.loudness {
                    ui.label(format!(
                        "　実測ラウドネス: {:.1} LUFS / トゥルーピーク {:.1} dBTP / LRA {:.1} LU",
                        loudness.integrated_lufs,
                        loudness.true_peak_dbtp,
                        loudness.loudness_range_lu
                    ));
                }
                if let Some(e) = &job.loudness_error {
                    ui.colored_label(egui::Color32::from_rgb(230, 170, 60),
                        format!("　ラウドネス測定失敗: {e}"));
                }
                if let JobState::Failed(e) = &job.state {
                    ui.colored_label(egui::Color32::from_rgb(220, 80, 80), format!("　{e}"));
                }
            }
            if cancel_current {
                self.cancel_queue_job();
            }
            if let Some(id) = remove_id {
                self.export_queue.retain(|j| j.id != id);
            }
        });
    }
}

pub fn tool_button(ui: &mut egui::Ui, tool: Tool, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(26.0, 24.0), egui::Sense::click());
    let painter = ui.painter_at(rect);
    if selected {
        painter.rect_filled(rect, 2.0, egui::Color32::from_rgb(58, 58, 58));
        painter.rect_stroke(rect, 2.0, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(110, 110, 110)));
    } else if response.hovered() {
        painter.rect_filled(rect, 2.0, egui::Color32::from_rgb(48, 48, 48));
    }
    let c = rect.center();
    let col = if selected { egui::Color32::from_rgb(235, 235, 235) } else { egui::Color32::from_rgb(190, 190, 190) };
    let stroke = egui::Stroke::new(1.2_f32, col);
    match tool {
        Tool::Select => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x - 4.0, c.y - 7.0),
                    egui::pos2(c.x + 6.0, c.y + 2.0),
                    egui::pos2(c.x + 1.0, c.y + 3.0),
                    egui::pos2(c.x + 4.0, c.y + 8.0),
                    egui::pos2(c.x + 1.0, c.y + 9.0),
                    egui::pos2(c.x - 2.0, c.y + 4.0),
                    egui::pos2(c.x - 4.0, c.y + 7.0),
                ],
                col,
                egui::Stroke::NONE,
            ));
        }
        Tool::Hand => {
            // Simplified hand: palm + fingers.
            painter.rect_stroke(egui::Rect::from_min_max(egui::pos2(c.x - 5.0, c.y - 1.0), egui::pos2(c.x + 5.0, c.y + 8.0)), 3.0, stroke);
            for i in 0..4 {
                let x = c.x - 4.5 + i as f32 * 3.0;
                painter.line_segment([egui::pos2(x, c.y - 1.0), egui::pos2(x, c.y - 7.0 + (i % 2) as f32)], stroke);
            }
            painter.line_segment([egui::pos2(c.x - 5.0, c.y + 3.0), egui::pos2(c.x - 8.0, c.y - 1.0)], stroke);
        }
        Tool::Zoom => {
            painter.circle_stroke(egui::pos2(c.x - 2.0, c.y - 2.0), 6.0, stroke);
            painter.line_segment([egui::pos2(c.x + 2.5, c.y + 2.5), egui::pos2(c.x + 8.0, c.y + 8.0)], stroke);
            painter.line_segment([egui::pos2(c.x - 5.0, c.y - 2.0), egui::pos2(c.x + 1.0, c.y - 2.0)], stroke);
            painter.line_segment([egui::pos2(c.x - 2.0, c.y - 5.0), egui::pos2(c.x - 2.0, c.y + 1.0)], stroke);
        }
        Tool::Camera => {
            painter.rect_stroke(egui::Rect::from_min_max(egui::pos2(c.x - 8.0, c.y - 5.0), egui::pos2(c.x + 2.0, c.y + 6.0)), 1.0, stroke);
            painter.add(egui::Shape::convex_polygon(
                vec![egui::pos2(c.x + 2.0, c.y - 2.0), egui::pos2(c.x + 9.0, c.y - 6.0), egui::pos2(c.x + 9.0, c.y + 7.0), egui::pos2(c.x + 2.0, c.y + 3.0)],
                egui::Color32::TRANSPARENT,
                stroke,
            ));
        }
        Tool::Pen => {
            painter.line_segment([egui::pos2(c.x - 6.0, c.y + 7.0), egui::pos2(c.x + 4.0, c.y - 7.0)], stroke);
            painter.circle_filled(egui::pos2(c.x - 6.0, c.y + 7.0), 2.0, col);
            painter.circle_stroke(egui::pos2(c.x + 4.0, c.y - 7.0), 2.5, stroke);
            painter.line_segment([egui::pos2(c.x - 6.0, c.y + 7.0), egui::pos2(c.x + 2.0, c.y + 7.0)], egui::Stroke::new(1.0_f32, col));
        }
        Tool::RotoBrush => {
            // Brush: handle + bristle blob.
            painter.line_segment([egui::pos2(c.x + 7.0, c.y - 8.0), egui::pos2(c.x - 1.0, c.y + 1.0)], egui::Stroke::new(2.2_f32, col));
            painter.add(egui::Shape::convex_polygon(
                vec![egui::pos2(c.x - 1.0, c.y + 1.0), egui::pos2(c.x - 7.0, c.y + 8.0), egui::pos2(c.x + 3.0, c.y + 6.0)],
                col,
                egui::Stroke::NONE,
            ));
        }
        Tool::Text => {
            painter.text(c, egui::Align2::CENTER_CENTER, "T", egui::FontId::proportional(17.0), col);
        }
        Tool::Shape => {
            painter.rect_stroke(egui::Rect::from_min_max(egui::pos2(c.x - 8.0, c.y - 6.0), egui::pos2(c.x + 1.0, c.y + 3.0)), 0.0, stroke);
            painter.circle_stroke(egui::pos2(c.x + 4.0, c.y + 4.0), 5.0, stroke);
        }
    }
    response.on_hover_text(tool.label())
}

/// Panel tab header in AE style: flat tabs, active tab lighter
/// with a blue top rule, inactive tabs sunk into the panel.
pub fn panel_tabs<T: Copy + PartialEq>(ui: &mut egui::Ui, current: &mut T, tabs: &[(T, &str)]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        for (value, label) in tabs {
            let selected = *current == *value;
            let text = egui::RichText::new(*label)
                .small()
                .color(if selected { egui::Color32::from_rgb(238, 238, 238) } else { egui::Color32::from_gray(150) });
            let btn = egui::Button::new(text)
                .fill(if selected { egui::Color32::from_rgb(52, 52, 52) } else { egui::Color32::from_rgb(36, 36, 36) })
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(24, 24, 24)))
                .rounding(egui::Rounding { nw: 2.0, ne: 2.0, sw: 0.0, se: 0.0 });
            let resp = ui.add(btn);
            if selected {
                let r = resp.rect;
                ui.painter().line_segment(
                    [egui::pos2(r.left(), r.top() + 0.5), egui::pos2(r.right(), r.top() + 0.5)],
                    egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(46, 115, 207)),
                );
            }
            if resp.clicked() {
                *current = *value;
            }
        }
    });
    ui.separator();
}
