impl App {
    fn handle_keys(&mut self, ctx: &egui::Context) {
        let typing = ctx.memory(|m| m.focused().is_some());
        if typing {
            return;
        }
        let (space, left, right, home, end, delete, f9, m_key, undo, redo, save) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::Home),
                i.key_pressed(egui::Key::End),
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
                i.key_pressed(egui::Key::F9),
                i.key_pressed(egui::Key::M),
                i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                i.modifiers.ctrl
                    && (i.key_pressed(egui::Key::Y)
                        || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                i.modifiers.ctrl && i.key_pressed(egui::Key::S),
            )
        });
        // Source monitor I/O keys (Kirihari) when footage is open.
        let (i_key, o_key) = ctx.input(|i| (i.key_pressed(egui::Key::I), i.key_pressed(egui::Key::O)));
        if self.source_asset.is_some() && (i_key || o_key) {
            if i_key { self.set_source_in(); }
            if o_key { self.set_source_out(); }
            return;
        }
        let Some(comp) = self.comp() else { return };
        if space {
            if self.footage_viewer && self.source_asset.is_some() {
                self.toggle_source_play();
            } else {
                self.toggle_play();
            }
        }
        if left {
            self.playhead = (self.playhead - 1.0).max(0.0);
        }
        if right {
            self.playhead = (self.playhead + 1.0).min(comp.duration_frames as f64 - 1.0);
        }
        if home {
            self.playhead = 0.0;
        }
        if end {
            self.playhead = comp.duration_frames as f64 - 1.0;
        }
        if delete {
            self.delete_selected();
        }
        if f9 {
            self.easy_ease_selected();
        }
        if m_key {
            self.add_marker();
        }
        if undo && self.editor.undo() {
            self.sync_after_history();
        }
        if redo && self.editor.redo() {
            self.sync_after_history();
        }
        if save {
            self.save_project(false);
        }
        let tool_key = ctx.input(|i| {
            if i.key_pressed(egui::Key::V) { Some(Tool::Select) }
            else if i.key_pressed(egui::Key::H) { Some(Tool::Hand) }
            else if i.key_pressed(egui::Key::Z) && !i.modifiers.ctrl { Some(Tool::Zoom) }
            else if i.key_pressed(egui::Key::C) { Some(Tool::Camera) }
            else if i.key_pressed(egui::Key::G) { Some(Tool::Pen) }
            else if i.key_pressed(egui::Key::B) { Some(Tool::RotoBrush) }
            else if i.key_pressed(egui::Key::T) { Some(Tool::Text) }
            else if i.key_pressed(egui::Key::Q) { Some(Tool::Shape) }
            else { None }
        });
        if let Some(tool) = tool_key {
            self.tool = tool;
        }
    }

    pub fn delete_selected(&mut self) {
        if !self.selected_keyframes.is_empty() {
            self.checkpoint();
            let comp_id = self.comp_id;
            let selected = std::mem::take(&mut self.selected_keyframes);
            if let Some(comp) = self.editor.project.comp_mut(comp_id) {
                for (layer_id, path, time) in selected {
                    if let Some(layer) = comp.layer_mut(layer_id) {
                        if let Some(prop) = layer.prop_mut(path) {
                            prop.remove_keyframe_at(time);
                        }
                    }
                }
            }
            self.mark_dirty();
        } else if let Some(layer_id) = self.selected_layer {
            self.checkpoint();
            self.editor.delete_layer(self.comp_id, layer_id);
            self.selected_layer = None;
            self.mark_dirty();
        }
    }

    pub fn easy_ease_selected(&mut self) {
        let targets: Vec<(Id, PropPath, f64)> = if !self.selected_keyframes.is_empty() {
            self.selected_keyframes.clone()
        } else if let Some((layer_id, path)) = self.selected_prop {
            vec![(layer_id, path, self.playhead)]
        } else {
            Vec::new()
        };
        if targets.is_empty() {
            return;
        }
        self.checkpoint();
        let comp_id = self.comp_id;
        if let Some(comp) = self.editor.project.comp_mut(comp_id) {
            for (layer_id, path, time) in targets {
                if let Some(layer) = comp.layer_mut(layer_id) {
                    if let Some(prop) = layer.prop_mut(path) {
                        if let Some(i) = prop.keyframe_at(time) {
                            prop.easy_ease(i);
                        }
                    }
                }
            }
        }
        self.mark_dirty();
        self.status = "イージーイーズ（F9）を適用しました".into();
    }

    pub fn add_marker(&mut self) {
        self.checkpoint();
        let frame = self.playhead;
        if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
            comp.markers.push(Marker {
                frame,
                label: format!("マーカー{}", comp.markers.len() + 1),
            });
            comp.markers
                .sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
        }
        self.mark_dirty();
    }

    fn shortcuts_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let mut open = true;
        egui::Window::new("キーボードショートカット")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("shortcuts")
                    .num_columns(2)
                    .spacing([24.0, 3.0])
                    .show(ui, |ui| {
                        for (key, desc) in [
                            ("Space", "再生 / 停止"),
                            ("← / →", "1フレーム戻る / 進む"),
                            ("Home / End", "先頭 / 末尾へ"),
                            ("Delete / Backspace", "選択キーフレームまたはレイヤーを削除"),
                            ("F9", "イージーイーズ"),
                            ("M", "コンポマーカーを追加"),
                            ("Ctrl+Z", "元に戻す"),
                            ("Ctrl+Y / Ctrl+Shift+Z", "やり直す"),
                            ("Ctrl+S", "保存"),
                            ("I / O", "ソースモニタのイン点 / アウト点"),
                            ("V", "選択ツール"),
                            ("H", "手のひらツール"),
                            ("Z", "ズームツール"),
                            ("C", "カメラツール"),
                            ("G", "ペンツール（マスク追加）"),
                            ("T", "文字ツール"),
                            ("Q", "シェイプツール"),
                        ] {
                            ui.monospace(key);
                            ui.label(desc);
                            ui.end_row();
                        }
                    });
                if ui.button("閉じる").clicked() {
                    self.show_shortcuts = false;
                }
            });
        if !open {
            self.show_shortcuts = false;
        }
    }

    /// Add a marker to the selected layer at the playhead.
    pub fn add_layer_marker(&mut self) {
        let Some(layer_id) = self.selected_layer else {
            self.status = "先にレイヤーを選択してください".into();
            return;
        };
        self.checkpoint();
        let frame = self.playhead;
        if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
            if let Some(layer) = comp.layer_mut(layer_id) {
                let n = layer.markers.len() + 1;
                layer.markers.push(Marker {
                    frame,
                    label: format!("マーカー{n}"),
                });
                layer.markers.sort_by(|a, b| {
                    a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal)
                });
            }
        }
        self.mark_dirty();
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        // AE-style menu bar.
        egui::TopBottomPanel::top("menu_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.menu_button("ファイル", |ui| {
                    if ui.button("新規プロジェクト").clicked() { self.request_action(PendingAction::New); ui.close_menu(); }
                    if ui.button("プロジェクトを開く…").clicked() { self.request_action(PendingAction::OpenDialog); ui.close_menu(); }
                    ui.menu_button("最近使ったプロジェクト", |ui| {
                        if self.recent_projects.is_empty() {
                            ui.label(egui::RichText::new("（なし）").small().color(TEXT_DIM));
                        }
                        let recent = self.recent_projects.clone();
                        let mut prune = false;
                        for path in &recent {
                            let exists = path.exists();
                            let label = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string());
                            let resp = ui
                                .add_enabled(exists, egui::Button::new(&label))
                                .on_hover_text(path.display().to_string());
                            if resp.clicked() {
                                self.request_action(PendingAction::OpenPath(path.clone()));
                                ui.close_menu();
                            }
                        }
                        if recent.iter().any(|p| !p.exists())
                            && ui.button("存在しない項目を除去").clicked()
                        {
                            prune = true;
                        }
                        if prune {
                            self.recent_projects.retain(|p| p.exists());
                            let list: Vec<String> = self
                                .recent_projects
                                .iter()
                                .map(|p| p.to_string_lossy().into_owned())
                                .collect();
                            save_json("recent.json", &list);
                            ui.close_menu();
                        }
                    });
                    if ui.button("保存  Ctrl+S").clicked() { self.save_project(false); ui.close_menu(); }
                    if ui.button("名前を付けて保存…").clicked() { self.save_project(true); ui.close_menu(); }
                    ui.separator();
                    if ui.button("素材を読み込む…").clicked() { self.import_assets(); ui.close_menu(); }
                    if ui.button("素材を収集…").clicked() { self.collect_assets(); ui.close_menu(); }
                    if ui.button("デモを開く").clicked() { self.request_action(PendingAction::Demo); ui.close_menu(); }
                    if ui.button("v0.7デモを開く（2.5D看板群）").clicked() { self.request_action(PendingAction::DemoV07); ui.close_menu(); }
                    ui.separator();
                    ui.menu_button("自動保存", |ui| {
                        for (min, label) in [(0u32, "無効"), (1, "1分ごと"), (5, "5分ごと"), (10, "10分ごと"), (30, "30分ごと")] {
                            if ui.selectable_label(self.workspace.autosave_min == min, label).clicked() {
                                self.workspace.autosave_min = min;
                                self.last_autosave = Instant::now();
                                self.save_workspace_now();
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        if ui.button("今すぐバックアップ保存").clicked() {
                            self.do_autosave();
                            self.status = self.autosave_note.clone();
                            ui.close_menu();
                        }
                    });
                    if ui.button("デリバー（書き出し）").clicked() { self.show_deliver = true; ui.close_menu(); }
                    ui.separator();
                    if ui.button("終了").clicked() {
                        if self.unsaved {
                            self.pending_action = Some(PendingAction::Quit);
                        } else {
                            self.save_workspace_now();
                            self.allow_close = true;
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.close_menu();
                    }
                });
                ui.menu_button("編集", |ui| {
                    if ui.add_enabled(self.editor.can_undo(), egui::Button::new("元に戻す  Ctrl+Z")).clicked() {
                        if self.editor.undo() { self.sync_after_history(); }
                        ui.close_menu();
                    }
                    if ui.add_enabled(self.editor.can_redo(), egui::Button::new("やり直す  Ctrl+Y")).clicked() {
                        if self.editor.redo() { self.sync_after_history(); }
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("複製").clicked() {
                        if let Some(id) = self.selected_layer {
                            self.checkpoint();
                            if let Some(new_id) = self.editor.duplicate_layer(self.comp_id, id) {
                                self.selected_layer = Some(new_id);
                            }
                            self.mark_dirty();
                        }
                        ui.close_menu();
                    }
                    if ui.button("削除  Delete").clicked() { self.delete_selected(); ui.close_menu(); }
                });
                ui.menu_button("コンポジション", |ui| {
                    if ui.button("新規コンポジション").clicked() {
                        self.checkpoint();
                        let id = self.editor.project.alloc_id();
                        let n = self.editor.project.compositions.len() + 1;
                        self.editor.project.compositions.push(Composition::new(id, format!("コンポジション {n}")));
                        self.comp_id = id;
                        self.editor.project.active_comp = Some(id);
                        self.mark_dirty();
                        ui.close_menu();
                    }
                    if ui.button("コンポジション設定…").clicked() {
                        self.comp_draft = self.comp();
                        self.comp_dialog = true;
                        ui.close_menu();
                    }
                    if ui.button("マーカーを追加  M").clicked() { self.add_marker(); ui.close_menu(); }
                    ui.separator();
                    if ui.button("書き出し…").clicked() { self.start_export(); ui.close_menu(); }
                });
                ui.menu_button("書き出し", |ui| {
                    if ui.button("デリバー（書き出し）").clicked() { self.show_deliver = true; ui.close_menu(); }
                    if ui.button("書き出し…").clicked() { self.start_export(); ui.close_menu(); }
                });
                ui.menu_button("レイヤー", |ui| {
                    if ui.button("テキスト").clicked() { self.add_simple_layer("text"); ui.close_menu(); }
                    if ui.button("シェイプ").clicked() { self.add_simple_layer("shape"); ui.close_menu(); }
                    if ui.button("単色").clicked() { self.add_simple_layer("solid"); ui.close_menu(); }
                    if ui.button("調整レイヤー").clicked() { self.add_simple_layer("adjustment"); ui.close_menu(); }
                    if ui.button("ヌルオブジェクト").clicked() { self.add_simple_layer("null"); ui.close_menu(); }
                    if ui.button("カメラ").clicked() { self.add_simple_layer("camera"); ui.close_menu(); }
                    if ui.button("ライト").clicked() { self.add_simple_layer("light"); ui.close_menu(); }
                    if ui.button("パーティクル").clicked() { self.add_simple_layer("particles"); ui.close_menu(); }
                    ui.separator();
                    if ui.button("プリコンポーズ").clicked() {
                        if let Some(id) = self.selected_layer {
                            self.checkpoint();
                            let n = self.editor.project.compositions.len() + 1;
                            if let Some(new_id) = self.editor.precompose(self.comp_id, &[id], format!("プリコンポーズ {n}")) {
                                self.selected_layer = Some(new_id);
                                self.status = "プリコンポーズしました".into();
                            }
                            self.mark_dirty();
                        }
                        ui.close_menu();
                    }
                    if ui.button("前面へ").clicked() {
                        if let Some(id) = self.selected_layer { self.checkpoint(); self.editor.move_layer(self.comp_id, id, -1); self.mark_dirty(); }
                        ui.close_menu();
                    }
                    if ui.button("背面へ").clicked() {
                        if let Some(id) = self.selected_layer { self.checkpoint(); self.editor.move_layer(self.comp_id, id, 1); self.mark_dirty(); }
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("ガイドレイヤー切替").clicked() {
                        if let Some(id) = self.selected_layer {
                            let cur = self.comp().and_then(|c| c.layer(id).map(|l| l.guide)).unwrap_or(false);
                            self.edit_layer(id, |l| l.guide = !cur);
                        } else {
                            self.status = "先にレイヤーを選択してください".into();
                        }
                        ui.close_menu();
                    }
                    if ui.button("シャイレイヤー切替").clicked() {
                        if let Some(id) = self.selected_layer {
                            let cur = self.comp().and_then(|c| c.layer(id).map(|l| l.shy)).unwrap_or(false);
                            self.edit_layer(id, |l| l.shy = !cur);
                        } else {
                            self.status = "先にレイヤーを選択してください".into();
                        }
                        ui.close_menu();
                    }
                    if ui.button("レイヤーマーカーを追加").clicked() { self.add_layer_marker(); ui.close_menu(); }
                    ui.separator();
                    if ui.button("トラッキング…").clicked() { self.open_track_dialog(TrackMode::Track); ui.close_menu(); }
                    if ui.button("スタビライズ…").clicked() { self.open_track_dialog(TrackMode::Stabilize); ui.close_menu(); }
                    if ui.button("簡易ロト…").clicked() { self.open_track_dialog(TrackMode::Roto); ui.close_menu(); }
                });
                ui.menu_button("エフェクト", |ui| {
                    let mut last_category = "";
                    for kind in EffectKind::ALL {
                        if kind.category() != last_category {
                            last_category = kind.category();
                            ui.label(egui::RichText::new(last_category).small().color(egui::Color32::from_gray(150)));
                        }
                        if ui.button(kind.label()).clicked() {
                            self.apply_effect_to_selected(kind);
                            ui.close_menu();
                        }
                    }
                });
                ui.menu_button("アニメーション", |ui| {
                    if ui.button("イージーイーズ  F9").clicked() { self.easy_ease_selected(); ui.close_menu(); }
                    if ui.button("キーフレームを追加").clicked() { self.add_keyframe_selected(); ui.close_menu(); }
                    if ui.button("グラフエディタを表示/非表示").clicked() { self.show_graph = !self.show_graph; ui.close_menu(); }
                    if ui.button("ビートを検出してマーカー追加").clicked() { self.auto_beat_markers(); ui.close_menu(); }
                    ui.separator();
                    if ui.button("エクスプレッションを追加").clicked() {
                        if let Some((lid, path)) = self.selected_prop {
                            self.expr_target = Some((lid, path));
                            self.expr_draft = self.comp()
                                .and_then(|c| c.layer(lid).and_then(|l| l.prop(path)).and_then(|p| p.expression.clone()))
                                .unwrap_or_else(|| "wiggle(2, 30)".into());
                            self.right_tab = RightTab::EffectControls;
                            self.status = "右パネルでエクスプレッションを編集してください".into();
                        } else {
                            self.status = "先にタイムラインでプロパティを選択してください".into();
                        }
                        ui.close_menu();
                    }
                    if ui.button("フリーズフレーム").clicked() {
                        if let Some(id) = self.selected_layer {
                            let t = self.playhead;
                            self.edit_layer(id, |l| {
                                l.freeze_enabled = !l.freeze_enabled;
                                if l.freeze_enabled { l.freeze_frame = l.source_frame_at(t); }
                            });
                        }
                        ui.close_menu();
                    }
                });
                ui.menu_button("表示", |ui| {
                    for mode in ViewMode::ALL {
                        if ui.selectable_label(self.view_mode == mode, mode.label()).clicked() {
                            self.view_mode = mode;
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.selectable_label(self.show_grid, "グリッド").clicked() { self.show_grid = !self.show_grid; }
                    if ui.selectable_label(self.show_safe, "セーフマージン").clicked() { self.show_safe = !self.show_safe; }
                    if ui.button("表示リセット").clicked() {
                        self.view_zoom = 1.0;
                        self.view_pan = egui::Vec2::ZERO;
                        ui.close_menu();
                    }
                });
                ui.menu_button("ウィンドウ", |ui| {
                    if ui.selectable_label(self.left_tab == LeftTab::Project, "プロジェクト").clicked() { self.left_tab = LeftTab::Project; ui.close_menu(); }
                    if ui.selectable_label(self.left_tab == LeftTab::Effects, "エフェクト＆プリセット").clicked() { self.left_tab = LeftTab::Effects; ui.close_menu(); }
                    if ui.selectable_label(self.right_tab == RightTab::EffectControls, "エフェクトコントロール").clicked() { self.right_tab = RightTab::EffectControls; ui.close_menu(); }
                    if ui.selectable_label(self.right_tab == RightTab::Character, "文字").clicked() { self.right_tab = RightTab::Character; ui.close_menu(); }
                    if ui.selectable_label(self.right_tab == RightTab::Info, "情報").clicked() { self.right_tab = RightTab::Info; ui.close_menu(); }
                    ui.separator();
                    if ui.button("ワークスペースをリセット").clicked() { self.reset_workspace(); ui.close_menu(); }
                    if ui.button("キーボードショートカット一覧").clicked() { self.show_shortcuts = true; ui.close_menu(); }
                });
                ui.menu_button("ヘルプ", |ui| {
                    if ui.button("キーボードショートカット一覧").clicked() { self.show_shortcuts = true; ui.close_menu(); }
                    if ui.button("デモを開く").clicked() { self.request_action(PendingAction::Demo); ui.close_menu(); }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new("標準").small().color(egui::Color32::from_gray(190)))
                        .on_hover_text("ワークスペース: 標準");
                    ui.label(egui::RichText::new(format!("Kasane v{}", env!("CARGO_PKG_VERSION"))).small().color(egui::Color32::from_gray(130)));
                });
            });
        });
        // AE-style tool bar + preview controls.
        egui::TopBottomPanel::top("tool_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                for tool in [Tool::Select, Tool::Hand, Tool::Zoom, Tool::Camera, Tool::Pen, Tool::RotoBrush, Tool::Text, Tool::Shape] {
                    if tool_button(ui, tool, self.tool == tool).clicked() {
                        self.tool = tool;
                    }
                }
                ui.separator();
                let comp = self.comp();
                let (fps, duration) = comp.as_ref().map(|c| (c.fps, c.duration_frames)).unwrap_or((30.0, 0));
                if ui.button("|◀").on_hover_text("先頭へ").clicked() { self.playhead = 0.0; }
                if ui.button("◀").on_hover_text("1フレーム戻る").clicked() { self.playhead = (self.playhead - 1.0).max(0.0); }
                if ui.button(if self.playing { "■" } else { "▶" }).on_hover_text("再生/停止 (Space)").clicked() { self.toggle_play(); }
                if ui.button("▶|").on_hover_text("1フレーム進む").clicked() { self.playhead = (self.playhead + 1.0).min(duration as f64 - 1.0); }
                if ui.button("▶▶|").on_hover_text("末尾へ").clicked() { self.playhead = duration as f64 - 1.0; }
                let sec = self.playhead / fps;
                ui.monospace(format!("{:02}:{:05.2}  {:.0} / {}f", (sec / 60.0) as u64, sec % 60.0, self.playhead, duration));
                ui.separator();
                ui.label("解像度");
                for (label, scale) in [("フル", 1.0), ("1/2", 0.5), ("1/4", 0.25)] {
                    if ui.selectable_label((self.preview_scale - scale).abs() < 0.01, label).clicked() {
                        self.preview_scale = scale;
                        self.dirty = true;
                    }
                }
                if let Some(comp) = comp {
                    let mut mb = comp.motion_blur_enabled;
                    if ui.checkbox(&mut mb, "モーションブラー").changed() {
                        self.checkpoint();
                        if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                            c.motion_blur_enabled = mb;
                        }
                        self.mark_dirty();
                    }
                }
                ui.separator();
                ui.label(egui::RichText::new(&self.status).small().color(egui::Color32::from_gray(175)));
                if !self.autosave_note.is_empty() {
                    ui.label(egui::RichText::new(&self.autosave_note).small().color(egui::Color32::from_gray(120)));
                }
            });
        });
    }

    pub fn auto_beat_markers(&mut self) {
        let (Some(tools), Some(comp)) = (self.tools.clone(), self.comp()) else {
            self.status = "ビート検出にはFFmpegとコンポジションが必要です".into();
            return;
        };
        let project = self.editor.project.clone();
        match kasane_media::audio::mix_comp_audio(&tools, &project, &comp, &mut self.provider.audio_cache) {
            Ok(data) => {
                let onsets = kasane_media::audio::detect_onsets(&data.samples, data.sample_rate);
                if onsets.is_empty() {
                    self.status = "ビートが検出できませんでした".into();
                    return;
                }
                self.checkpoint();
                let count = onsets.len();
                if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                    for (i, sec) in onsets.iter().enumerate() {
                        c.markers.push(Marker {
                            frame: (sec * comp.fps).round(),
                            label: format!("ビート{}", i + 1),
                        });
                    }
                    c.markers.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
                }
                self.status = format!("ビートマーカーを{count}個追加しました");
                self.mark_dirty();
            }
            Err(e) => self.status = format!("ビート検出失敗: {e}"),
        }
    }

    pub fn apply_effect_to_selected(&mut self, kind: EffectKind) {
        let Some(layer_id) = self.selected_layer else {
            self.status = "先にレイヤーを選択してください".into();
            return;
        };
        self.checkpoint();
        let effect_id = self.editor.project.alloc_id();
        if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
            if let Some(l) = comp.layer_mut(layer_id) {
                l.effects.push(Effect::new(effect_id, kind));
            }
        }
        self.right_tab = RightTab::EffectControls;
        self.status = format!("{} を適用しました", kind.label());
        self.mark_dirty();
    }

    fn project_panel(&mut self, ctx: &egui::Context) {
        let resp = egui::SidePanel::left(format!("project-{}", self.workspace_epoch))
            .resizable(true)
            .default_width(self.workspace.left_width)
            .width_range(220.0..=460.0)
            .show(ctx, |ui| {
                panel_tabs(ui, &mut self.left_tab, &[(LeftTab::Project, "プロジェクト"), (LeftTab::Effects, "エフェクト＆プリセット")]);
                if self.left_tab == LeftTab::Effects {
                    self.effects_panel(ui);
                    return;
                }
                ui.label(egui::RichText::new(&self.editor.project.name).small().color(egui::Color32::from_gray(170)));
                ui.separator();
                ui.label("コンポジション");
                let comps: Vec<(Id, String)> = self
                    .editor
                    .project
                    .compositions
                    .iter()
                    .map(|c| (c.id, c.name.clone()))
                    .collect();
                for (id, name) in comps {
                    if ui.selectable_label(id == self.comp_id, &name).clicked() {
                        self.comp_id = id;
                        self.editor.project.active_comp = Some(id);
                        self.playhead = 0.0;
                        self.selected_layer = None;
                        self.dirty = true;
                    }
                }
                if ui.button("＋ コンポジション").clicked() {
                    self.checkpoint();
                    let id = self.editor.project.alloc_id();
                    let n = self.editor.project.compositions.len() + 1;
                    self.editor
                        .project
                        .compositions
                        .push(Composition::new(id, format!("コンポジション {n}")));
                    self.comp_id = id;
                    self.editor.project.active_comp = Some(id);
                    self.mark_dirty();
                }
                self.asset_bin(ui);
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("テキスト").clicked() {
                        self.add_simple_layer("text");
                    }
                    if ui.button("単色").clicked() {
                        self.add_simple_layer("solid");
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("ヌル").clicked() {
                        self.add_simple_layer("null");
                    }
                    if ui.button("カメラ").clicked() {
                        self.add_simple_layer("camera");
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("シェイプ").clicked() {
                        self.add_simple_layer("shape");
                    }
                    if ui.button("調整").clicked() {
                        self.add_simple_layer("adjustment");
                    }
                    if ui.button("ライト").clicked() {
                        self.add_simple_layer("light");
                    }
                    if ui.button("粒子").on_hover_text("パーティクル").clicked() {
                        self.add_simple_layer("particles");
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("複製").clicked() {
                        if let Some(id) = self.selected_layer {
                            self.checkpoint();
                            if let Some(new_id) = self.editor.duplicate_layer(self.comp_id, id) {
                                self.selected_layer = Some(new_id);
                            }
                            self.mark_dirty();
                        }
                    }
                    if ui.button("削除").clicked() {
                        if let Some(id) = self.selected_layer {
                            self.checkpoint();
                            self.editor.delete_layer(self.comp_id, id);
                            self.selected_layer = None;
                            self.mark_dirty();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("前面へ").clicked() {
                        if let Some(id) = self.selected_layer {
                            self.checkpoint();
                            self.editor.move_layer(self.comp_id, id, -1);
                            self.mark_dirty();
                        }
                    }
                    if ui.button("背面へ").clicked() {
                        if let Some(id) = self.selected_layer {
                            self.checkpoint();
                            self.editor.move_layer(self.comp_id, id, 1);
                            self.mark_dirty();
                        }
                    }
                });
                if ui.button("プリコンポーズ").clicked() {
                    if let Some(id) = self.selected_layer {
                        self.checkpoint();
                        let n = self.editor.project.compositions.len() + 1;
                        if let Some(new_id) = self.editor.precompose(
                            self.comp_id,
                            &[id],
                            format!("プリコンポーズ {n}"),
                        ) {
                            self.selected_layer = Some(new_id);
                            self.status = "プリコンポーズしました".into();
                        }
                        self.mark_dirty();
                    }
                }
            });
        let width = resp.response.rect.width();
        if (width - self.workspace.left_width).abs() > 0.5 {
            self.workspace.left_width = width;
            self.workspace_changed();
        }
    }

    fn effects_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("検索");
            ui.text_edit_singleline(&mut self.effect_search);
        });
        ui.label(egui::RichText::new("ダブルクリックで選択レイヤーに適用").small().color(egui::Color32::from_gray(150)));
        let query = self.effect_search.clone();
        egui::ScrollArea::vertical()
            .id_salt("effects_list")
            .max_height((ui.available_height() - 190.0).max(120.0))
            .show(ui, |ui| {
            let mut last_category = "";
            for kind in EffectKind::ALL {
                if !query.is_empty() && !kind.label().contains(&query) && !kind.category().contains(&query) {
                    continue;
                }
                if kind.category() != last_category {
                    last_category = kind.category();
                    ui.label(egui::RichText::new(last_category).small().color(egui::Color32::from_gray(150)));
                }
                let resp = ui.selectable_label(false, format!("    {}", kind.label()));
                if resp.double_clicked() {
                    self.apply_effect_to_selected(kind);
                }
                resp.context_menu(|ui| {
                    if ui.button("選択レイヤーに適用").clicked() {
                        self.apply_effect_to_selected(kind);
                        ui.close_menu();
                    }
                });
            }
        });
        ui.separator();
        ui.label(egui::RichText::new("エフェクトプリセット").strong().small());
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.preset_name_draft)
                    .hint_text("プリセット名")
                    .desired_width(130.0),
            );
            if ui.button("選択レイヤーのエフェクトを保存").clicked() {
                self.save_effect_preset();
            }
        });
        ui.checkbox(&mut self.preset_replace, "適用時に既存エフェクトを置換");
        if self.effect_presets.is_empty() {
            ui.label(egui::RichText::new("保存済みプリセットはありません").small().color(TEXT_DIM));
        }
        let presets = self.effect_presets.clone();
        let mut apply_idx: Option<usize> = None;
        let mut delete_idx: Option<usize> = None;
        egui::ScrollArea::vertical()
            .id_salt("preset_list")
            .max_height(150.0)
            .show(ui, |ui| {
                for (i, preset) in presets.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(format!("{}（{}個）", preset.name, preset.effects.len()));
                        if ui.small_button("適用").clicked() {
                            apply_idx = Some(i);
                        }
                        if ui.small_button("削除").clicked() {
                            delete_idx = Some(i);
                        }
                    });
                }
            });
        if let Some(i) = apply_idx {
            self.apply_effect_preset(i);
        }
        if let Some(i) = delete_idx {
            if i < self.effect_presets.len() {
                let removed = self.effect_presets.remove(i);
                save_json("effect-presets.json", &self.effect_presets);
                self.status = format!("プリセット「{}」を削除しました", removed.name);
            }
        }
    }

    fn save_effect_preset(&mut self) {
        let Some(layer_id) = self.selected_layer else {
            self.status = "先にレイヤーを選択してください".into();
            return;
        };
        let Some(layer) = self.comp().and_then(|c| c.layer(layer_id).cloned()) else {
            return;
        };
        if layer.effects.is_empty() {
            self.status = "選択レイヤーにエフェクトがありません".into();
            return;
        }
        let name = if self.preset_name_draft.trim().is_empty() {
            format!("{}のエフェクト", layer.name)
        } else {
            self.preset_name_draft.trim().to_string()
        };
        self.effect_presets.retain(|p| p.name != name);
        self.effect_presets.push(EffectPreset {
            name: name.clone(),
            effects: layer.effects.clone(),
        });
        save_json("effect-presets.json", &self.effect_presets);
        self.preset_name_draft.clear();
        self.status = format!("エフェクトプリセット「{name}」を保存しました");
    }

    fn apply_effect_preset(&mut self, index: usize) {
        let Some(preset) = self.effect_presets.get(index).cloned() else {
            return;
        };
        let Some(layer_id) = self.selected_layer else {
            self.status = "先にレイヤーを選択してください".into();
            return;
        };
        self.checkpoint();
        let mut effects = preset.effects.clone();
        for effect in &mut effects {
            effect.id = self.editor.project.alloc_id();
        }
        let replace = self.preset_replace;
        if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
            if let Some(layer) = comp.layer_mut(layer_id) {
                if replace {
                    layer.effects = effects;
                } else {
                    layer.effects.extend(effects);
                }
            }
        }
        self.right_tab = RightTab::EffectControls;
        self.status = format!(
            "プリセット「{}」を{}しました",
            preset.name,
            if replace { "置換適用" } else { "追加適用" }
        );
        self.mark_dirty();
    }

    fn comp_settings_dialog(&mut self, ctx: &egui::Context) {
        if !self.comp_dialog {
            return;
        }
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        if let Some(draft) = &mut self.comp_draft {
            egui::Window::new("コンポジション設定")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    egui::Grid::new("comp_settings")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("名前");
                            ui.text_edit_singleline(&mut draft.name);
                            ui.end_row();
                            ui.label("幅");
                            ui.add(egui::DragValue::new(&mut draft.width).range(16..=7680));
                            ui.end_row();
                            ui.label("高さ");
                            ui.add(egui::DragValue::new(&mut draft.height).range(16..=4320));
                            ui.end_row();
                            ui.label("フレームレート");
                            ui.add(
                                egui::DragValue::new(&mut draft.fps)
                                    .range(1.0..=120.0)
                                    .speed(0.01),
                            );
                            ui.end_row();
                            ui.label("尺（フレーム）");
                            ui.add(
                                egui::DragValue::new(&mut draft.duration_frames).range(1..=100000),
                            );
                            ui.end_row();
                            ui.label("背景色");
                            let mut color = [
                                draft.background[0] as f32,
                                draft.background[1] as f32,
                                draft.background[2] as f32,
                            ];
                            if ui.color_edit_button_rgb(&mut color).changed() {
                                draft.background =
                                    [color[0] as f64, color[1] as f64, color[2] as f64, 1.0];
                            }
                            ui.end_row();
                            ui.label("シャッター角");
                            ui.add(
                                egui::DragValue::new(&mut draft.shutter_angle).range(0.0..=720.0),
                            );
                            ui.end_row();
                            ui.label("モーションブラー サンプル数");
                            ui.add(
                                egui::DragValue::new(&mut draft.motion_blur_samples).range(2..=32),
                            );
                            ui.end_row();
                        });
                    ui.horizontal(|ui| {
                        if ui.button("適用").clicked() {
                            apply = true;
                        }
                        if ui.button("キャンセル").clicked() {
                            cancel = true;
                        }
                    });
                });
        }
        if apply {
            if let Some(draft) = self.comp_draft.take() {
                self.checkpoint();
                if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
                    let layers = std::mem::take(&mut comp.layers);
                    let markers = std::mem::take(&mut comp.markers);
                    *comp = draft;
                    comp.layers = layers;
                    comp.markers = markers;
                }
                self.mark_dirty();
            }
            self.comp_dialog = false;
        }
        if cancel || !open {
            self.comp_dialog = false;
            self.comp_draft = None;
        }
    }
}

