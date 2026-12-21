impl App {
    fn inspector_panel(&mut self, ctx: &egui::Context) {
        let resp = egui::SidePanel::right(format!("inspector-{}", self.workspace_epoch))
            .resizable(true)
            .default_width(self.workspace.right_width)
            .width_range(220.0..=480.0)
            .show(ctx, |ui| {
                panel_tabs(ui, &mut self.right_tab, &[
                    (RightTab::EffectControls, "エフェクトコントロール"),
                    (RightTab::Character, "文字"),
                    (RightTab::Info, "情報"),
                ]);
                let Some(comp) = self.comp() else { return };
                if self.right_tab == RightTab::Info {
                    self.info_panel(ui, &comp);
                    return;
                }
                let Some(layer_id) = self.selected_layer else {
                    ui.label("レイヤーを選択してください");
                    return;
                };
                let Some(layer) = comp.layer(layer_id).cloned() else {
                    ui.label("レイヤーを選択してください");
                    return;
                };
                egui::ScrollArea::vertical().show(ui, |ui| {
                    match self.right_tab {
                        RightTab::Character => {
                            if let LayerKind::Text(data) = &layer.kind {
                                let data = data.clone();
                                self.text_inspector(ui, layer_id, &data);
                            } else {
                                ui.label("テキストレイヤーを選択すると文字設定が表示されます");
                            }
                        }
                        _ => self.inspector_body(ui, &comp, &layer),
                    }
                });
            });
        let width = resp.response.rect.width();
        if (width - self.workspace.right_width).abs() > 0.5 {
            self.workspace.right_width = width;
            self.workspace_changed();
        }
    }

    fn info_panel(&mut self, ui: &mut egui::Ui, comp: &Composition) {
        egui::Grid::new("info_grid").num_columns(2).show(ui, |ui| {
            ui.label("コンポジション");
            ui.label(&comp.name);
            ui.end_row();
            ui.label("サイズ");
            ui.label(format!("{} x {}", comp.width, comp.height));
            ui.end_row();
            ui.label("フレームレート");
            ui.label(format!("{:.2} fps", comp.fps));
            ui.end_row();
            ui.label("尺");
            ui.label(format!("{} フレーム ({:.2} 秒)", comp.duration_frames, comp.duration_frames as f64 / comp.fps));
            ui.end_row();
            ui.label("レイヤー数");
            ui.label(format!("{}", comp.layers.len()));
            ui.end_row();
            ui.label("現在フレーム");
            ui.label(format!("{:.0}", self.playhead));
            ui.end_row();
            ui.label("ビュー");
            ui.label(self.view_mode.label());
            ui.end_row();
        });
        if let Some(layer_id) = self.selected_layer {
            if let Some(layer) = comp.layer(layer_id) {
                ui.separator();
                ui.label(format!("選択: {}（{}）", layer.name, layer.kind.label()));
                let pos = layer.transform.position_at(self.playhead);
                ui.label(format!("位置 X {:.1}  Y {:.1}  Z {:.1}", pos.x, pos.y, pos.z));
                ui.label(format!("イン {:.0} / アウト {:.0}", layer.in_frame, layer.out_frame));
            }
        }
        ui.separator();
        ui.label(egui::RichText::new(&self.status).small());
    }

    fn edit_layer(&mut self, layer_id: Id, f: impl FnOnce(&mut Layer)) {
        self.checkpoint();
        if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
            if let Some(layer) = comp.layer_mut(layer_id) {
                f(layer);
            }
        }
        self.mark_dirty();
    }

    fn inspector_body(&mut self, ui: &mut egui::Ui, comp: &Composition, layer: &Layer) {
        let layer_id = layer.id;
        self.expression_editor(ui, comp, layer);
        ui.label(format!("{}（{}）", layer.name, layer.kind.label()));
        let mut name = layer.name.clone();
        if ui.text_edit_singleline(&mut name).lost_focus() && name != layer.name {
            let n = name.clone();
            self.edit_layer(layer_id, |l| l.name = n);
        }
        ui.horizontal(|ui| {
            let mut visible = layer.visible;
            if ui.checkbox(&mut visible, "表示").changed() {
                self.edit_layer(layer_id, |l| l.visible = visible);
            }
            let mut locked = layer.locked;
            if ui.checkbox(&mut locked, "ロック").changed() {
                self.edit_layer(layer_id, |l| l.locked = locked);
            }
            let mut is_3d = layer.is_3d;
            let is_model = matches!(layer.kind, LayerKind::Model { .. });
            if ui
                .add_enabled(!is_model, egui::Checkbox::new(&mut is_3d, "3Dレイヤー"))
                .on_disabled_hover_text("3Dモデルは常に3Dです")
                .changed()
            {
                self.edit_layer(layer_id, |l| l.is_3d = is_3d);
            }
        });
        ui.horizontal(|ui| {
            let mut guide = layer.guide;
            if ui
                .checkbox(&mut guide, "ガイド")
                .on_hover_text("ガイドレイヤー（プレビューには出るが書き出しには出ない）")
                .changed()
            {
                self.edit_layer(layer_id, |l| l.guide = guide);
            }
            let mut shy = layer.shy;
            if ui
                .checkbox(&mut shy, "シャイ")
                .on_hover_text("シャイレイヤー（タイムラインで隠せる）")
                .changed()
            {
                self.edit_layer(layer_id, |l| l.shy = shy);
            }
        });
        // Tracking / stabilize / roto entry points.
        if matches!(layer.kind, LayerKind::Video { .. }) {
            ui.horizontal(|ui| {
                if ui.button("トラッキング…").clicked() {
                    self.open_track_dialog(TrackMode::Track);
                }
                if ui.button("スタビライズ…").clicked() {
                    self.open_track_dialog(TrackMode::Stabilize);
                }
                if ui.button("簡易ロト…").clicked() {
                    self.open_track_dialog(TrackMode::Roto);
                }
            });
        } else if matches!(layer.kind, LayerKind::Image { .. }) {
            if ui.button("簡易ロト…").clicked() {
                self.open_track_dialog(TrackMode::Roto);
            }
        }
        // Blend mode + parent.
        ui.horizontal(|ui| {
            ui.label("描画モード");
            egui::ComboBox::from_id_salt("blend")
                .selected_text(layer.blend.label())
                .show_ui(ui, |ui| {
                    for mode in BlendMode::ALL {
                        if ui
                            .selectable_label(layer.blend == mode, mode.label())
                            .clicked()
                        {
                            self.edit_layer(layer_id, |l| l.blend = mode);
                        }
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("親レイヤー");
            let parent_name = layer
                .parent
                .and_then(|p| comp.layer(p))
                .map(|l| l.name.clone())
                .unwrap_or_else(|| "なし".into());
            egui::ComboBox::from_id_salt("parent")
                .selected_text(parent_name)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(layer.parent.is_none(), "なし")
                        .clicked()
                    {
                        self.checkpoint();
                        self.editor.set_parent(self.comp_id, layer_id, None);
                        self.mark_dirty();
                    }
                    for other in &comp.layers {
                        if other.id == layer_id {
                            continue;
                        }
                        if ui
                            .selectable_label(layer.parent == Some(other.id), &other.name)
                            .clicked()
                        {
                            self.checkpoint();
                            if !self
                                .editor
                                .set_parent(self.comp_id, layer_id, Some(other.id))
                            {
                                self.status = "親子付けできません（循環になります）".into();
                            }
                            self.mark_dirty();
                        }
                    }
                });
        });
        // Track matte.
        ui.horizontal(|ui| {
            ui.label("トラックマット");
            let matte_name = layer
                .track_matte
                .and_then(|m| comp.layer(m.layer))
                .map(|l| l.name.clone())
                .unwrap_or_else(|| "なし".into());
            egui::ComboBox::from_id_salt("track_matte")
                .selected_text(matte_name)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(layer.track_matte.is_none(), "なし").clicked() {
                        self.edit_layer(layer_id, |l| l.track_matte = None);
                    }
                    for other in &comp.layers {
                        if other.id == layer_id || !other.kind.is_visual() {
                            continue;
                        }
                        let selected = layer.track_matte.map(|m| m.layer) == Some(other.id);
                        if ui.selectable_label(selected, &other.name).clicked() {
                            let mid = other.id;
                            self.edit_layer(layer_id, |l| {
                                l.track_matte = Some(TrackMatte {
                                    layer: mid,
                                    mode: TrackMatteMode::Alpha,
                                    invert: false,
                                });
                            });
                        }
                    }
                });
        });
        if let Some(matte) = layer.track_matte {
            ui.horizontal(|ui| {
                for (label, mode) in [("アルファ", TrackMatteMode::Alpha), ("輝度", TrackMatteMode::Luma)] {
                    if ui.selectable_label(matte.mode == mode, label).clicked() {
                        self.edit_layer(layer_id, |l| {
                            if let Some(m) = &mut l.track_matte { m.mode = mode; }
                        });
                    }
                }
                let mut invert = matte.invert;
                if ui.checkbox(&mut invert, "反転").changed() {
                    self.edit_layer(layer_id, |l| {
                        if let Some(m) = &mut l.track_matte { m.invert = invert; }
                    });
                }
            });
        }
        // In/out/offset.
        egui::Grid::new("inout").num_columns(2).show(ui, |ui| {
            let mut v = layer.in_frame;
            ui.label("イン点");
            if ui.add(egui::DragValue::new(&mut v).speed(1.0)).changed() {
                self.edit_layer(layer_id, |l| l.in_frame = v.max(0.0));
            }
            ui.end_row();
            let mut v = layer.out_frame;
            ui.label("アウト点");
            if ui.add(egui::DragValue::new(&mut v).speed(1.0)).changed() {
                self.edit_layer(layer_id, |l| l.out_frame = v.max(l.in_frame + 1.0));
            }
            ui.end_row();
            let mut v = layer.start_offset;
            ui.label("開始オフセット");
            if ui.add(egui::DragValue::new(&mut v).speed(1.0)).changed() {
                self.edit_layer(layer_id, |l| l.start_offset = v);
            }
            ui.end_row();
        });

        // Kind-specific.
        match &layer.kind {
            LayerKind::Text(data) => self.text_inspector(ui, layer_id, data),
            LayerKind::Solid {
                color,
                width,
                height,
            } => {
                let mut c = [color[0] as f32, color[1] as f32, color[2] as f32];
                ui.horizontal(|ui| {
                    ui.label("色");
                    if ui.color_edit_button_rgb(&mut c).changed() {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Solid { color, .. } = &mut l.kind {
                                *color = [c[0] as f64, c[1] as f64, c[2] as f64, 1.0];
                            }
                        });
                    }
                });
                let (mut w, mut h) = (*width, *height);
                ui.horizontal(|ui| {
                    ui.label("サイズ");
                    let changed = ui
                        .add(egui::DragValue::new(&mut w).range(1..=7680))
                        .changed()
                        | ui.add(egui::DragValue::new(&mut h).range(1..=4320))
                            .changed();
                    if changed {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Solid { width, height, .. } = &mut l.kind {
                                *width = w;
                                *height = h;
                            }
                        });
                    }
                });
            }
            LayerKind::Camera => {
                if let Some(cam) = &layer.camera {
                    let mut use_target = cam.use_target;
                    if ui
                        .checkbox(&mut use_target, "目標点を使う（2ノード）")
                        .changed()
                    {
                        self.edit_layer(layer_id, |l| {
                            if let Some(c) = &mut l.camera {
                                c.use_target = use_target;
                            }
                        });
                    }
                    let mut dof = cam.dof_enabled;
                    if ui.checkbox(&mut dof, "被写界深度").changed() {
                        self.edit_layer(layer_id, |l| {
                            if let Some(c) = &mut l.camera {
                                c.dof_enabled = dof;
                            }
                        });
                    }
                    ui.label("焦点距離・目標点・フォーカスはタイムラインのカメラオプションでキーフレームできます");
                }
            }
            LayerKind::Shape(data) => {
                let data = data.clone();
                ui.horizontal(|ui| {
                    ui.label("図形");
                    for kind in [ShapeKind::Rect, ShapeKind::Ellipse, ShapeKind::Star, ShapeKind::Polygon] {
                        if ui.selectable_label(data.shape == kind, kind.label()).clicked() {
                            self.edit_layer(layer_id, |l| {
                                if let LayerKind::Shape(d) = &mut l.kind { d.shape = kind; }
                            });
                        }
                    }
                });
                let (mut w, mut h) = (data.width, data.height);
                ui.horizontal(|ui| {
                    ui.label("サイズ");
                    let changed = ui.add(egui::DragValue::new(&mut w).range(1.0..=4000.0)).changed()
                        | ui.add(egui::DragValue::new(&mut h).range(1.0..=4000.0)).changed();
                    if changed {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Shape(d) = &mut l.kind { d.width = w; d.height = h; }
                        });
                    }
                });
                let mut fill = [data.fill[0] as f32, data.fill[1] as f32, data.fill[2] as f32];
                ui.horizontal(|ui| {
                    ui.label("塗り");
                    if ui.color_edit_button_rgb(&mut fill).changed() {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Shape(d) = &mut l.kind {
                                d.fill = [fill[0] as f64, fill[1] as f64, fill[2] as f64, 1.0];
                            }
                        });
                    }
                });
                let mut stroke_c = [data.stroke[0] as f32, data.stroke[1] as f32, data.stroke[2] as f32];
                ui.horizontal(|ui| {
                    ui.label("線");
                    if ui.color_edit_button_rgb(&mut stroke_c).changed() {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Shape(d) = &mut l.kind {
                                d.stroke = [stroke_c[0] as f64, stroke_c[1] as f64, stroke_c[2] as f64, 1.0];
                            }
                        });
                    }
                    let mut sw = data.stroke_width;
                    if ui.add(egui::DragValue::new(&mut sw).range(0.0..=100.0).prefix("幅 ")).changed() {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Shape(d) = &mut l.kind { d.stroke_width = sw; }
                        });
                    }
                });
                if matches!(data.shape, ShapeKind::Star | ShapeKind::Polygon) {
                    let mut points = data.points;
                    if ui.add(egui::DragValue::new(&mut points).range(3..=24).prefix("頂点数 ")).changed() {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Shape(d) = &mut l.kind { d.points = points; }
                        });
                    }
                }
                if data.shape == ShapeKind::Star {
                    let mut inner = data.inner_ratio;
                    if ui.add(egui::DragValue::new(&mut inner).range(0.05..=1.0).speed(0.01).prefix("内半径比 ")).changed() {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Shape(d) = &mut l.kind { d.inner_ratio = inner; }
                        });
                    }
                }
                if data.shape == ShapeKind::Rect {
                    let mut radius = data.corner_radius;
                    if ui.add(egui::DragValue::new(&mut radius).range(0.0..=400.0).prefix("角丸 ")).changed() {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Shape(d) = &mut l.kind { d.corner_radius = radius; }
                        });
                    }
                }
            }
            LayerKind::Particles(data) => {
                let data = data.clone();
                let mut edit = |app: &mut Self, f: &dyn Fn(&mut ParticleData)| {
                    app.edit_layer(layer_id, |l| {
                        if let LayerKind::Particles(d) = &mut l.kind { f(d); }
                    });
                };
                let (mut rate, mut life, mut speed) = (data.rate, data.life_sec, data.speed);
                ui.horizontal(|ui| {
                    ui.label("量/秒");
                    if ui.add(egui::DragValue::new(&mut rate).range(0.0..=2000.0)).changed() { edit(self, &|d| d.rate = rate); }
                    ui.label("寿命");
                    if ui.add(egui::DragValue::new(&mut life).range(0.1..=30.0).speed(0.1).suffix(" 秒")).changed() { edit(self, &|d| d.life_sec = life); }
                });
                let (mut dir, mut spread, mut grav) = (data.direction_deg, data.spread_deg, data.gravity);
                ui.horizontal(|ui| {
                    ui.label("速度");
                    if ui.add(egui::DragValue::new(&mut speed).range(0.0..=2000.0)).changed() { edit(self, &|d| d.speed = speed); }
                    ui.label("重力");
                    if ui.add(egui::DragValue::new(&mut grav).range(-1000.0..=2000.0)).changed() { edit(self, &|d| d.gravity = grav); }
                });
                ui.horizontal(|ui| {
                    ui.label("方向");
                    if ui.add(egui::DragValue::new(&mut dir).range(-360.0..=360.0).suffix("°")).changed() { edit(self, &|d| d.direction_deg = dir); }
                    ui.label("拡散");
                    if ui.add(egui::DragValue::new(&mut spread).range(0.0..=360.0).suffix("°")).changed() { edit(self, &|d| d.spread_deg = spread); }
                });
                let (mut size, mut size_end) = (data.size, data.size_end);
                ui.horizontal(|ui| {
                    ui.label("サイズ");
                    if ui.add(egui::DragValue::new(&mut size).range(1.0..=200.0)).changed() { edit(self, &|d| d.size = size); }
                    ui.label("→");
                    if ui.add(egui::DragValue::new(&mut size_end).range(0.0..=200.0)).changed() { edit(self, &|d| d.size_end = size_end); }
                });
                ui.horizontal(|ui| {
                    ui.label("形");
                    for (v, label) in [(0u8, "円"), (1, "四角"), (2, "星")] {
                        if ui.selectable_label(data.shape == v, label).clicked() { edit(self, &|d| d.shape = v); }
                    }
                    let mut c = [data.color[0] as f32, data.color[1] as f32, data.color[2] as f32];
                    if ui.color_edit_button_rgb(&mut c).changed() {
                        edit(self, &|d| d.color = [c[0] as f64, c[1] as f64, c[2] as f64, 1.0]);
                    }
                });
                let (mut ew, mut eh, mut seed) = (data.emitter_w, data.emitter_h, data.seed);
                ui.horizontal(|ui| {
                    ui.label("発生範囲");
                    let changed = ui.add(egui::DragValue::new(&mut ew).range(0.0..=2000.0)).changed()
                        | ui.add(egui::DragValue::new(&mut eh).range(0.0..=2000.0)).changed();
                    if changed { edit(self, &|d| { d.emitter_w = ew; d.emitter_h = eh; }); }
                    ui.label("シード");
                    if ui.add(egui::DragValue::new(&mut seed).range(0..=99999)).changed() { edit(self, &|d| d.seed = seed); }
                });
            }
            LayerKind::Adjustment => {
                ui.label("下のレイヤー全体にエフェクトを適用します（不透明度で量を調整）");
            }
            LayerKind::Light { intensity, .. } => {
                let mut v = *intensity;
                if ui.add(egui::DragValue::new(&mut v).range(0.0..=4.0).speed(0.05).prefix("強さ ")).changed() {
                    self.edit_layer(layer_id, |l| {
                        if let LayerKind::Light { intensity, .. } = &mut l.kind { *intensity = v; }
                    });
                }
                ui.label("3Dレイヤーの明るさに距離減衰で作用します");
            }
            LayerKind::Video { include_audio, .. } => {
                let mut inc = *include_audio;
                if ui.checkbox(&mut inc, "音声を含める").changed() {
                    self.edit_layer(layer_id, |l| {
                        if let LayerKind::Video { include_audio, .. } = &mut l.kind {
                            *include_audio = inc;
                        }
                    });
                }
            }
            LayerKind::Model { asset, data } => {
                let asset_id = *asset;
                let data = (**data).clone();
                self.model_inspector(ui, layer_id, asset_id, &data);
            }
            _ => {}
        }

        // Freeze frame.
        if matches!(layer.kind, LayerKind::Video { .. } | LayerKind::Comp { .. } | LayerKind::Image { .. }) {
            ui.horizontal(|ui| {
                let mut freeze = layer.freeze_enabled;
                if ui.checkbox(&mut freeze, "フリーズフレーム").changed() {
                    let t = self.playhead;
                    self.edit_layer(layer_id, |l| {
                        l.freeze_enabled = freeze;
                        if freeze { l.freeze_frame = l.source_frame_at(t); }
                    });
                }
                if layer.freeze_enabled {
                    let mut ff = layer.freeze_frame;
                    if ui.add(egui::DragValue::new(&mut ff).speed(1.0).suffix(" f")).changed() {
                        self.edit_layer(layer_id, |l| l.freeze_frame = ff.max(0.0));
                    }
                }
            });
        }

        // Time remap.
        if matches!(
            layer.kind,
            LayerKind::Video { .. } | LayerKind::Audio { .. } | LayerKind::Comp { .. }
        ) {
            let mut enabled = layer.time_remap_enabled;
            if ui.checkbox(&mut enabled, "タイムリマップ有効").changed() {
                let t = self.playhead;
                self.edit_layer(layer_id, |l| {
                    l.time_remap_enabled = enabled;
                    if enabled && l.time_remap.keyframes.is_empty() {
                        let src = (t - l.in_frame) + l.start_offset;
                        l.time_remap.set_keyframe(t, src);
                    }
                });
            }
        }

        // Repeater.
        ui.collapsing("リピーター", |ui| {
            let r = &layer.repeater;
            let mut enabled = r.enabled;
            if ui.checkbox(&mut enabled, "有効").changed() {
                self.edit_layer(layer_id, |l| l.repeater.enabled = enabled);
            }
            ui.horizontal(|ui| {
                for (mode, label) in [(RepeaterMode::Grid, "格子"), (RepeaterMode::Radial, "放射"), (RepeaterMode::Array3d, "3D配列")] {
                    if ui.selectable_label(r.mode == mode, label).clicked() {
                        self.edit_layer(layer_id, |l| l.repeater.mode = mode);
                    }
                }
            });
            if r.mode == RepeaterMode::Radial {
                let (mut n, mut radius, mut start) = (r.radial_count, r.radial_radius, r.radial_start_deg);
                ui.horizontal(|ui| {
                    ui.label("個数");
                    if ui.add(egui::DragValue::new(&mut n).range(1..=256)).changed() {
                        self.edit_layer(layer_id, |l| l.repeater.radial_count = n);
                    }
                    ui.label("半径");
                    if ui.add(egui::DragValue::new(&mut radius).range(0.0..=4000.0).suffix(" px")).changed() {
                        self.edit_layer(layer_id, |l| l.repeater.radial_radius = radius);
                    }
                });
                if ui.add(egui::DragValue::new(&mut start).range(-360.0..=360.0).prefix("開始角 ").suffix("°")).changed() {
                    self.edit_layer(layer_id, |l| l.repeater.radial_start_deg = start);
                }
            }
            if r.mode == RepeaterMode::Array3d {
                // 3D array: copies stepped in XYZ (poster rows in
                // depth). Values are Properties: editing sets the
                // value at the playhead (keyframe if animated);
                // full keyframing is in the timeline 3D配列 group.
                let t = self.playhead;
                let mut count = r.array_count.eval(t);
                ui.horizontal(|ui| {
                    ui.label("個数");
                    if ui.add(egui::DragValue::new(&mut count).range(0.0..=64.0).speed(0.05)).changed() {
                        self.edit_layer(layer_id, |l| l.repeater.array_count.set_value_at(t, count));
                    }
                    ui.label(egui::RichText::new("小数でフェードイン").small().color(TEXT_DIM));
                });
                for (axis, label) in [(0usize, "オフセット X"), (1, "オフセット Y"), (2, "オフセット Z（奥行き）")] {
                    let mut v = r.array_offset[axis].eval(t);
                    ui.horizontal(|ui| {
                        ui.label(label);
                        if ui.add(egui::DragValue::new(&mut v).speed(2.0).suffix(" px")).changed() {
                            self.edit_layer(layer_id, |l| l.repeater.array_offset[axis].set_value_at(t, v));
                        }
                    });
                }
                for (axis, label) in [(0usize, "回転増分 X"), (1, "回転増分 Y"), (2, "回転増分 Z")] {
                    let mut v = r.array_rotation[axis].eval(t);
                    ui.horizontal(|ui| {
                        ui.label(label);
                        if ui.add(egui::DragValue::new(&mut v).speed(0.5).suffix("°")).changed() {
                            self.edit_layer(layer_id, |l| l.repeater.array_rotation[axis].set_value_at(t, v));
                        }
                    });
                }
                let mut sc = r.array_scale.eval(t);
                ui.horizontal(|ui| {
                    ui.label("スケール増分");
                    if ui.add(egui::DragValue::new(&mut sc).range(0.05..=3.0).speed(0.01)).changed() {
                        self.edit_layer(layer_id, |l| l.repeater.array_scale.set_value_at(t, sc));
                    }
                });
                let mut phase = r.array_phase.eval(t);
                ui.horizontal(|ui| {
                    ui.label("布の位相ずれ");
                    if ui.add(egui::DragValue::new(&mut phase).range(-600.0..=600.0).speed(0.2).suffix(" f/枚")).changed() {
                        self.edit_layer(layer_id, |l| l.repeater.array_phase.set_value_at(t, phase));
                    }
                    ui.label(egui::RichText::new("複製ごとに布のうねりをずらす").small().color(TEXT_DIM));
                });
                ui.label(egui::RichText::new("例: 個数3・オフセットZ 160pxでポスターが奥に3枚並びます。キーフレームはタイムラインの「3D配列」で").small().color(TEXT_DIM));
            }
            if r.mode != RepeaterMode::Array3d {
            let (mut cx, mut cy) = (r.count_x, r.count_y);
            ui.horizontal(|ui| {
                ui.label("個数 X/Y");
                let changed = ui
                    .add(egui::DragValue::new(&mut cx).range(1..=32))
                    .changed()
                    | ui.add(egui::DragValue::new(&mut cy).range(1..=32))
                        .changed();
                if changed {
                    self.edit_layer(layer_id, |l| {
                        l.repeater.count_x = cx;
                        l.repeater.count_y = cy;
                    });
                }
            });
            let (mut sx, mut sy) = (r.spacing_x, r.spacing_y);
            ui.horizontal(|ui| {
                ui.label("間隔 X/Y");
                let changed = ui.add(egui::DragValue::new(&mut sx).speed(2.0)).changed()
                    | ui.add(egui::DragValue::new(&mut sy).speed(2.0)).changed();
                if changed {
                    self.edit_layer(layer_id, |l| {
                        l.repeater.spacing_x = sx;
                        l.repeater.spacing_y = sy;
                    });
                }
            });
            let mut rot = r.rotation_step;
            if ui
                .add(
                    egui::DragValue::new(&mut rot)
                        .prefix("回転ステップ ")
                        .suffix("°"),
                )
                .changed()
            {
                self.edit_layer(layer_id, |l| l.repeater.rotation_step = rot);
            }
            let mut sd = r.scale_decay;
            if ui
                .add(
                    egui::DragValue::new(&mut sd)
                        .range(0.1..=2.0)
                        .speed(0.01)
                        .prefix("スケール減衰 "),
                )
                .changed()
            {
                self.edit_layer(layer_id, |l| l.repeater.scale_decay = sd);
            }
            }
            let mut od = r.opacity_decay;
            if ui
                .add(
                    egui::DragValue::new(&mut od)
                        .range(0.0..=1.0)
                        .speed(0.01)
                        .prefix("不透明度減衰 "),
                )
                .changed()
            {
                self.edit_layer(layer_id, |l| l.repeater.opacity_decay = od);
            }
        });

        // Echo.
        ui.collapsing("エコー", |ui| {
            let e = &layer.echo;
            let mut enabled = e.enabled;
            if ui.checkbox(&mut enabled, "有効").changed() {
                self.edit_layer(layer_id, |l| l.echo.enabled = enabled);
            }
            let mut samples = e.samples;
            if ui
                .add(
                    egui::DragValue::new(&mut samples)
                        .range(2..=24)
                        .prefix("サンプル数 "),
                )
                .changed()
            {
                self.edit_layer(layer_id, |l| l.echo.samples = samples);
            }
            let mut delay = e.delay_frames;
            if ui
                .add(
                    egui::DragValue::new(&mut delay)
                        .range(0.1..=30.0)
                        .speed(0.1)
                        .prefix("遅延（フレーム） "),
                )
                .changed()
            {
                self.edit_layer(layer_id, |l| l.echo.delay_frames = delay);
            }
            let mut decay = e.decay;
            if ui
                .add(
                    egui::DragValue::new(&mut decay)
                        .range(0.0..=1.0)
                        .speed(0.01)
                        .prefix("減衰 "),
                )
                .changed()
            {
                self.edit_layer(layer_id, |l| l.echo.decay = decay);
            }
        });

        // Material (3D lighting / shadows).
        ui.collapsing("マテリアル", |ui| {
            let m = &layer.material;
            let (mut ambient, mut diffuse, mut specular, mut shininess) =
                (m.ambient, m.diffuse, m.specular, m.shininess);
            egui::Grid::new("material_grid").num_columns(2).show(ui, |ui| {
                ui.label("環境光");
                if ui.add(egui::DragValue::new(&mut ambient).range(0.0..=2.0).speed(0.01)).changed() {
                    self.edit_layer(layer_id, |l| l.material.ambient = ambient);
                }
                ui.end_row();
                ui.label("拡散");
                if ui.add(egui::DragValue::new(&mut diffuse).range(0.0..=2.0).speed(0.01)).changed() {
                    self.edit_layer(layer_id, |l| l.material.diffuse = diffuse);
                }
                ui.end_row();
                ui.label("鏡面");
                if ui.add(egui::DragValue::new(&mut specular).range(0.0..=2.0).speed(0.01)).changed() {
                    self.edit_layer(layer_id, |l| l.material.specular = specular);
                }
                ui.end_row();
                ui.label("光沢");
                if ui.add(egui::DragValue::new(&mut shininess).range(0.0..=256.0).speed(1.0)).changed() {
                    self.edit_layer(layer_id, |l| l.material.shininess = shininess);
                }
                ui.end_row();
            });
            ui.horizontal(|ui| {
                let mut casts = m.casts_shadow;
                if ui.checkbox(&mut casts, "影を落とす").changed() {
                    self.edit_layer(layer_id, |l| l.material.casts_shadow = casts);
                }
                let mut receives = m.receives_shadow;
                if ui.checkbox(&mut receives, "影を受ける").changed() {
                    self.edit_layer(layer_id, |l| l.material.receives_shadow = receives);
                }
            });
        });

        // True extrusion: alpha silhouette -> 3D mesh. Works
        // for text / shape logos and for image / video /
        // precomp layers (thick card, v0.11).
        egui::CollapsingHeader::new("押し出し（厚み・本物3D）")
            .default_open(self.extrude_inspector_open)
            .show(ui, |ui| {
            let ex = &layer.extrusion;
            let mut enabled = ex.enabled;
            if ui.checkbox(&mut enabled, "有効（輪郭を3Dメッシュ化）").changed() {
                let kind_is_picture = matches!(
                    layer.kind,
                    LayerKind::Image { .. } | LayerKind::Video { .. } | LayerKind::Comp { .. }
                );
                self.edit_layer(layer_id, |l| {
                    l.extrusion.enabled = enabled;
                    if enabled {
                        l.is_3d = true;
                        // First enable on a picture layer with
                        // untouched logo defaults: switch to
                        // card defaults (source front, edge-
                        // stretch sides, source back, matte
                        // finish) so a photo/video gets a
                        // sensible thickness in one click.
                        let untouched = l.extrusion.front
                            == ExtrudeMaterial { color: [1.0, 0.85, 0.1, 1.0], metallic: 0.35, roughness: 0.32 }
                            && l.extrusion.side
                                == ExtrudeMaterial { color: [0.72, 0.48, 0.04, 1.0], metallic: 0.55, roughness: 0.38 }
                            && l.extrusion.bevel_material
                                == ExtrudeMaterial { color: [1.0, 0.93, 0.45, 1.0], metallic: 0.7, roughness: 0.22 }
                            && l.extrusion.side_mode == ExtrudeSideMode::Material
                            && l.extrusion.back_mode == ExtrudeBackMode::SideMaterial;
                        if kind_is_picture && untouched {
                            l.extrusion.front_texture = true;
                            l.extrusion.front.metallic = 0.0;
                            l.extrusion.front.roughness = 0.5;
                            l.extrusion.side_mode = ExtrudeSideMode::EdgeStretch;
                            l.extrusion.side.metallic = 0.05;
                            l.extrusion.side.roughness = 0.6;
                            l.extrusion.back_mode = ExtrudeBackMode::Source;
                            l.extrusion.bevel_material.color = [0.92, 0.92, 0.94, 1.0];
                            l.extrusion.bevel_material.metallic = 0.1;
                            l.extrusion.bevel_material.roughness = 0.4;
                        }
                    }
                });
            }
            if ex.enabled {
                let t = self.playhead;
                let mut depth = ex.depth.eval(t);
                ui.horizontal(|ui| {
                    ui.label("深度");
                    if ui.add(egui::DragValue::new(&mut depth).range(0.0..=600.0).speed(1.0).suffix(" px")).changed() {
                        self.edit_layer(layer_id, |l| l.extrusion.depth.set_value_at(t, depth));
                    }
                });
                let mut bevel = ex.bevel.eval(t);
                ui.horizontal(|ui| {
                    ui.label("ベベル量");
                    if ui.add(egui::DragValue::new(&mut bevel).range(0.0..=80.0).speed(0.5).suffix(" px")).changed() {
                        self.edit_layer(layer_id, |l| l.extrusion.bevel.set_value_at(t, bevel));
                    }
                });
                let mut segments = ex.bevel_segments;
                ui.horizontal(|ui| {
                    ui.label("ベベル分割");
                    if ui.add(egui::DragValue::new(&mut segments).range(1..=8)).changed() {
                        self.edit_layer(layer_id, |l| l.extrusion.bevel_segments = segments);
                    }
                });
                let mut detail = ex.detail;
                ui.horizontal(|ui| {
                    ui.label("輪郭の細かさ（セルpx）");
                    if ui.add(egui::DragValue::new(&mut detail).range(1.0..=16.0).speed(0.25)).changed() {
                        self.edit_layer(layer_id, |l| l.extrusion.detail = detail);
                    }
                });
                let mut threshold = ex.threshold;
                ui.horizontal(|ui| {
                    ui.label("アルファしきい値");
                    if ui.add(egui::DragValue::new(&mut threshold).range(0.01..=0.99).speed(0.01)).changed() {
                        self.edit_layer(layer_id, |l| l.extrusion.threshold = threshold);
                    }
                });
                // Face modes (v0.11): front source/material,
                // side material/edge-stretch, back source/etc.
                ui.horizontal(|ui| {
                    ui.label("前面");
                    if ui.selectable_label(ex.front_texture, "ソース映像").clicked() {
                        self.edit_layer(layer_id, |l| l.extrusion.front_texture = true);
                    }
                    if ui.selectable_label(!ex.front_texture, "マテリアル色").clicked() {
                        self.edit_layer(layer_id, |l| l.extrusion.front_texture = false);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("側面");
                    if ui
                        .selectable_label(ex.side_mode == ExtrudeSideMode::EdgeStretch, "縁引き伸ばし")
                        .on_hover_text("輪郭の縁の色を奥行き方向へ引き伸ばす（厚いカードの切り口）")
                        .clicked()
                    {
                        self.edit_layer(layer_id, |l| l.extrusion.side_mode = ExtrudeSideMode::EdgeStretch);
                    }
                    if ui
                        .selectable_label(ex.side_mode == ExtrudeSideMode::Material, "マテリアル色")
                        .clicked()
                    {
                        self.edit_layer(layer_id, |l| l.extrusion.side_mode = ExtrudeSideMode::Material);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("背面");
                    for (mode, label) in [
                        (ExtrudeBackMode::Source, "ソース映像"),
                        (ExtrudeBackMode::SideMaterial, "側面マテリアル"),
                        (ExtrudeBackMode::FrontMaterial, "前面マテリアル"),
                    ] {
                        if ui.selectable_label(ex.back_mode == mode, label).clicked() {
                            self.edit_layer(layer_id, |l| l.extrusion.back_mode = mode);
                        }
                    }
                });
                for (slot, label) in [(0usize, "前面"), (1, "側面"), (2, "ベベル")] {
                    let mat = match slot {
                        0 => ex.front,
                        1 => ex.side,
                        _ => ex.bevel_material,
                    };
                    ui.horizontal(|ui| {
                        ui.label(label);
                        let mut c = [mat.color[0] as f32, mat.color[1] as f32, mat.color[2] as f32];
                        if ui.color_edit_button_rgb(&mut c).changed() {
                            self.edit_layer(layer_id, |l| {
                                let m = match slot {
                                    0 => &mut l.extrusion.front,
                                    1 => &mut l.extrusion.side,
                                    _ => &mut l.extrusion.bevel_material,
                                };
                                m.color = [c[0] as f64, c[1] as f64, c[2] as f64, 1.0];
                            });
                        }
                        let mut metallic = mat.metallic;
                        if ui.add(egui::DragValue::new(&mut metallic).range(0.0..=1.0).speed(0.01).prefix("金属 ")).changed() {
                            self.edit_layer(layer_id, |l| {
                                let m = match slot {
                                    0 => &mut l.extrusion.front,
                                    1 => &mut l.extrusion.side,
                                    _ => &mut l.extrusion.bevel_material,
                                };
                                m.metallic = metallic;
                            });
                        }
                        let mut roughness = mat.roughness;
                        if ui.add(egui::DragValue::new(&mut roughness).range(0.02..=1.0).speed(0.01).prefix("粗さ ")).changed() {
                            self.edit_layer(layer_id, |l| {
                                let m = match slot {
                                    0 => &mut l.extrusion.front,
                                    1 => &mut l.extrusion.side,
                                    _ => &mut l.extrusion.bevel_material,
                                };
                                m.roughness = roughness;
                            });
                        }
                    });
                }
                // Environment reflection source (video reflects).
                let current = match ex.env_source {
                    EnvSource::None => "なし（スタジオ環境）".to_string(),
                    EnvSource::Asset(id) => self.editor.project.asset(id)
                        .map(|a| format!("素材: {}", a.name))
                        .unwrap_or_else(|| "素材: （不明）".into()),
                    EnvSource::Layer(id) => self.comp().and_then(|c| c.layer(id).map(|l| format!("レイヤー: {}", l.name)))
                        .unwrap_or_else(|| "レイヤー: （不明）".into()),
                    EnvSource::Comp(id) => self.editor.project.comp(id)
                        .map(|c| format!("コンポ: {}", c.name))
                        .unwrap_or_else(|| "コンポ: （不明）".into()),
                };
                let mut chosen: Option<EnvSource> = None;
                ui.label("環境反射（光・動画の映り込み）");
                egui::ComboBox::from_id_salt("extrude-env-source")
                    .selected_text(current)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(ex.env_source == EnvSource::None, "なし（スタジオ環境）").clicked() {
                            chosen = Some(EnvSource::None);
                        }
                        for asset in &self.editor.project.assets {
                            if matches!(asset.kind, AssetKind::Audio | AssetKind::Model) {
                                continue;
                            }
                            if ui.selectable_label(ex.env_source == EnvSource::Asset(asset.id), format!("素材: {}", asset.name)).clicked() {
                                chosen = Some(EnvSource::Asset(asset.id));
                            }
                        }
                        if let Some(comp) = self.comp() {
                            for other in &comp.layers {
                                if other.id == layer_id || !other.kind.is_visual() {
                                    continue;
                                }
                                if ui.selectable_label(ex.env_source == EnvSource::Layer(other.id), format!("レイヤー: {}", other.name)).clicked() {
                                    chosen = Some(EnvSource::Layer(other.id));
                                }
                            }
                        }
                        for comp in &self.editor.project.compositions {
                            if comp.id == self.comp_id {
                                continue;
                            }
                            if ui.selectable_label(ex.env_source == EnvSource::Comp(comp.id), format!("コンポ: {}", comp.name)).clicked() {
                                chosen = Some(EnvSource::Comp(comp.id));
                            }
                        }
                    });
                if let Some(src) = chosen {
                    self.edit_layer(layer_id, |l| l.extrusion.env_source = src);
                }
                let mut reflection = ex.reflection.eval(t);
                ui.horizontal(|ui| {
                    ui.label("反射の強さ");
                    if ui.add(egui::DragValue::new(&mut reflection).range(0.0..=3.0).speed(0.01)).changed() {
                        self.edit_layer(layer_id, |l| l.extrusion.reflection.set_value_at(t, reflection));
                    }
                });
                ui.label(egui::RichText::new("画像・動画・プリコンポーズも厚くできます（不透明素材は矩形スラブ）。深度・ベベルはタイムライン「押し出し（厚み）」でキーフレーム可。影はマテリアル欄で").small().color(TEXT_DIM));
            }
        });

        // Back face (plane layers seen from behind on orbit).
        ui.collapsing("裏面（カメラ回り込み時）", |ui| {
            for (mode, label) in [
                (BackfaceMode::Mirror, "鏡像"),
                (BackfaceMode::Hide, "非表示"),
                (BackfaceMode::Color, "単色"),
                (BackfaceMode::Asset, "別素材"),
            ] {
                if ui.selectable_label(layer.backface == mode, label).clicked() {
                    self.edit_layer(layer_id, |l| l.backface = mode);
                }
            }
            if layer.backface == BackfaceMode::Color {
                let mut c = [
                    layer.backface_color[0] as f32,
                    layer.backface_color[1] as f32,
                    layer.backface_color[2] as f32,
                ];
                ui.horizontal(|ui| {
                    ui.label("裏面色");
                    if ui.color_edit_button_rgb(&mut c).changed() {
                        self.edit_layer(layer_id, |l| {
                            l.backface_color = [c[0] as f64, c[1] as f64, c[2] as f64, 1.0];
                        });
                    }
                });
            }
            if layer.backface == BackfaceMode::Asset {
                let current = layer
                    .backface_asset
                    .and_then(|id| self.editor.project.asset(id))
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| "（未選択）".into());
                let mut chosen: Option<Option<Id>> = None;
                egui::ComboBox::from_id_salt("backface-asset")
                    .selected_text(current)
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(layer.backface_asset.is_none(), "（未選択）").clicked() {
                            chosen = Some(None);
                        }
                        for asset in &self.editor.project.assets {
                            if matches!(asset.kind, AssetKind::Audio | AssetKind::Model) {
                                continue;
                            }
                            if ui
                                .selectable_label(layer.backface_asset == Some(asset.id), &asset.name)
                                .clicked()
                            {
                                chosen = Some(Some(asset.id));
                            }
                        }
                    });
                if let Some(id) = chosen {
                    self.edit_layer(layer_id, |l| l.backface_asset = id);
                }
            }
            ui.label(egui::RichText::new("3D平面を裏から見たときの見え方です").small().color(TEXT_DIM));
        });

        // Layer markers.
        ui.collapsing(format!("レイヤーマーカー（{}）", layer.markers.len()), |ui| {
            if ui.button("現在フレームにマーカー追加").clicked() {
                self.add_layer_marker();
            }
            let mut delete_idx: Option<usize> = None;
            for (i, marker) in layer.markers.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.monospace(format!("{:.0}f", marker.frame));
                    let mut label = marker.label.clone();
                    if ui
                        .add(egui::TextEdit::singleline(&mut label).desired_width(130.0))
                        .lost_focus()
                        && label != marker.label
                    {
                        self.edit_layer(layer_id, |l| {
                            if let Some(m) = l.markers.get_mut(i) {
                                m.label = label.clone();
                            }
                        });
                    }
                    if ui.small_button("移動").on_hover_text("再生ヘッドをこのマーカーへ").clicked() {
                        self.playhead = marker.frame;
                    }
                    if ui.small_button("削除").clicked() {
                        delete_idx = Some(i);
                    }
                });
            }
            if let Some(i) = delete_idx {
                self.edit_layer(layer_id, |l| {
                    if i < l.markers.len() {
                        l.markers.remove(i);
                    }
                });
            }
        });

        self.masks_inspector(ui, layer);
        self.roto_slowmo_inspector(ui, comp, layer);
        self.cloth_inspector(ui, layer);
        self.effects_inspector(ui, layer);
    }

    /// Expression editor for the selected property (AE fx field).
    fn expression_editor(&mut self, ui: &mut egui::Ui, comp: &Composition, layer: &Layer) {
        let Some((lid, path)) = self.selected_prop else { return };
        if lid != layer.id {
            return;
        }
        let current = layer.prop(path).and_then(|p| p.expression.clone());
        if self.expr_target != Some((lid, path)) {
            self.expr_target = Some((lid, path));
            self.expr_draft = current.clone().unwrap_or_default();
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("fx").monospace().color(
                if current.is_some() { egui::Color32::from_rgb(120, 200, 255) } else { egui::Color32::from_gray(150) },
            ));
            ui.label(egui::RichText::new(path.label()).small());
            if let Ok(v) = kasane_core::expr::eval_property(&self.editor.project, self.comp_id, lid, path, self.playhead) {
                ui.monospace(format!("= {v:.2}"));
            }
        });
        let resp = ui.add(
            egui::TextEdit::multiline(&mut self.expr_draft)
                .desired_rows(2)
                .font(egui::TextStyle::Monospace)
                .hint_text("wiggle(2, 30) / loopOut(\"cycle\") / parent.position.x"),
        );
        let draft = self.expr_draft.trim().to_string();
        let error = if draft.is_empty() {
            None
        } else {
            kasane_core::expr::validate_expression(&draft).err()
                .or_else(|| {
                    // Trial-evaluate for reference/cycle errors.
                    let mut trial = self.editor.project.clone();
                    if let Some(c) = trial.comp_mut(self.comp_id) {
                        if let Some(l) = c.layer_mut(lid) {
                            if let Some(p) = l.prop_mut(path) {
                                p.expression = Some(draft.clone());
                            }
                        }
                    }
                    kasane_core::expr::eval_property(&trial, self.comp_id, lid, path, self.playhead).err()
                })
        };
        if let Some(e) = &error {
            ui.label(egui::RichText::new(e).small().color(egui::Color32::from_rgb(240, 110, 110)));
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(error.is_none(), egui::Button::new("適用")).clicked() {
                let expr = if draft.is_empty() { None } else { Some(draft.clone()) };
                self.edit_layer(lid, |l| {
                    if let Some(p) = l.prop_mut(path) {
                        p.expression = expr;
                    }
                });
                self.status = "エクスプレッションを適用しました".into();
            }
            if current.is_some() && ui.button("削除").clicked() {
                self.edit_layer(lid, |l| {
                    if let Some(p) = l.prop_mut(path) {
                        p.expression = None;
                    }
                });
                self.expr_draft.clear();
            }
            for preset in ["wiggle(2, 30)", "loopOut(\"cycle\")", "value + sin(time * 2) * 50"] {
                if ui.small_button(preset).clicked() {
                    self.expr_draft = preset.to_string();
                }
            }
        });
        let _ = resp;
        ui.separator();
        let _ = comp;
    }

    fn text_inspector(&mut self, ui: &mut egui::Ui, layer_id: Id, data: &TextData) {
        let mut text = data.text.clone();
        ui.label("テキスト");
        if ui.text_edit_multiline(&mut text).lost_focus() && text != data.text {
            let t = text.clone();
            self.edit_layer(layer_id, |l| {
                if let LayerKind::Text(d) = &mut l.kind {
                    d.text = t;
                }
            });
            self.reanchor_text(layer_id);
        }
        ui.horizontal(|ui| {
            ui.label("フォント");
            egui::ComboBox::from_id_salt("font")
                .selected_text(if data.font_family.is_empty() {
                    "（自動・日本語優先）".to_string()
                } else {
                    data.font_family.clone()
                })
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(data.font_family.is_empty(), "（自動）")
                        .clicked()
                    {
                        self.edit_layer(layer_id, |l| {
                            if let LayerKind::Text(d) = &mut l.kind {
                                d.font_family = String::new();
                            }
                        });
                    }
                    for family in self.families.clone() {
                        if ui
                            .selectable_label(data.font_family == family, &family)
                            .clicked()
                        {
                            self.edit_layer(layer_id, |l| {
                                if let LayerKind::Text(d) = &mut l.kind {
                                    d.font_family = family.clone();
                                }
                            });
                        }
                    }
                });
        });
        let mut size = data.size;
        if ui
            .add(
                egui::DragValue::new(&mut size)
                    .range(8.0..=600.0)
                    .prefix("サイズ "),
            )
            .changed()
        {
            self.edit_layer(layer_id, |l| {
                if let LayerKind::Text(d) = &mut l.kind {
                    d.size = size;
                }
            });
            self.reanchor_text(layer_id);
        }
        let mut color = [
            data.color[0] as f32,
            data.color[1] as f32,
            data.color[2] as f32,
        ];
        ui.horizontal(|ui| {
            ui.label("文字色");
            if ui.color_edit_button_rgb(&mut color).changed() {
                self.edit_layer(layer_id, |l| {
                    if let LayerKind::Text(d) = &mut l.kind {
                        d.color = [color[0] as f64, color[1] as f64, color[2] as f64, 1.0];
                    }
                });
            }
        });
        let mut stroke_w = data.stroke_width;
        if ui
            .add(
                egui::DragValue::new(&mut stroke_w)
                    .range(0.0..=80.0)
                    .prefix("縁取り幅 "),
            )
            .changed()
        {
            self.edit_layer(layer_id, |l| {
                if let LayerKind::Text(d) = &mut l.kind {
                    d.stroke_width = stroke_w;
                }
            });
            self.reanchor_text(layer_id);
        }
        let mut sc = [
            data.stroke_color[0] as f32,
            data.stroke_color[1] as f32,
            data.stroke_color[2] as f32,
        ];
        ui.horizontal(|ui| {
            ui.label("縁取り色");
            if ui.color_edit_button_rgb(&mut sc).changed() {
                self.edit_layer(layer_id, |l| {
                    if let LayerKind::Text(d) = &mut l.kind {
                        d.stroke_color = [sc[0] as f64, sc[1] as f64, sc[2] as f64, 1.0];
                    }
                });
            }
        });
        let (mut shx, mut shy) = (data.shadow_offset[0], data.shadow_offset[1]);
        ui.horizontal(|ui| {
            ui.label("影オフセット");
            let changed = ui.add(egui::DragValue::new(&mut shx).speed(1.0)).changed()
                | ui.add(egui::DragValue::new(&mut shy).speed(1.0)).changed();
            if changed {
                self.edit_layer(layer_id, |l| {
                    if let LayerKind::Text(d) = &mut l.kind {
                        d.shadow_offset = [shx, shy];
                    }
                });
            }
        });
        let mut shb = data.shadow_blur;
        if ui
            .add(
                egui::DragValue::new(&mut shb)
                    .range(0.0..=60.0)
                    .prefix("影ぼかし "),
            )
            .changed()
        {
            self.edit_layer(layer_id, |l| {
                if let LayerKind::Text(d) = &mut l.kind {
                    d.shadow_blur = shb;
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label("揃え");
            for (label, align) in [("左", 0u8), ("中央", 1), ("右", 2)] {
                if ui.selectable_label(data.align == align, label).clicked() {
                    self.edit_layer(layer_id, |l| {
                        if let LayerKind::Text(d) = &mut l.kind {
                            d.align = align;
                        }
                    });
                }
            }
        });
        self.text_animator_inspector(ui, layer_id, data);
    }

    fn text_animator_inspector(&mut self, ui: &mut egui::Ui, layer_id: Id, data: &TextData) {
        ui.collapsing("テキストアニメーター", |ui| {
            let anim = &data.animator;
            let mut enabled = anim.enabled;
            if ui.checkbox(&mut enabled, "有効（文字単位）").changed() {
                self.edit_layer(layer_id, |l| {
                    if let LayerKind::Text(d) = &mut l.kind {
                        d.animator.enabled = enabled;
                        if enabled && d.animator.progress.keyframes.is_empty() {
                            d.animator.progress = Property::animated(&[(0.0, 0.0), (30.0, 100.0)]);
                        }
                    }
                });
            }
            let (mut ox, mut oy) = (anim.offset_x, anim.offset_y);
            ui.horizontal(|ui| {
                ui.label("初期オフセット");
                let changed = ui.add(egui::DragValue::new(&mut ox).speed(2.0)).changed()
                    | ui.add(egui::DragValue::new(&mut oy).speed(2.0)).changed();
                if changed {
                    self.edit_layer(layer_id, |l| {
                        if let LayerKind::Text(d) = &mut l.kind {
                            d.animator.offset_x = ox;
                            d.animator.offset_y = oy;
                        }
                    });
                }
            });
            let mut op = anim.opacity_from;
            if ui.add(egui::DragValue::new(&mut op).range(0.0..=100.0).prefix("初期不透明度 % ")).changed() {
                self.edit_layer(layer_id, |l| {
                    if let LayerKind::Text(d) = &mut l.kind { d.animator.opacity_from = op; }
                });
            }
            let mut sc = anim.scale_from;
            if ui.add(egui::DragValue::new(&mut sc).range(1.0..=400.0).prefix("初期スケール % ")).changed() {
                self.edit_layer(layer_id, |l| {
                    if let LayerKind::Text(d) = &mut l.kind { d.animator.scale_from = sc; }
                });
            }
            ui.label("進行はタイムライン「テキスト」グループでキーフレームできます");
        });
    }

    fn reanchor_text(&mut self, layer_id: Id) {
        // Keep anchor at text centre after size/content changes
        // (only when anchor is not keyframed).
        let comp_id = self.comp_id;
        if let Some(comp) = self.editor.project.comp_mut(comp_id) {
            if let Some(layer) = comp.layer_mut(layer_id) {
                if let LayerKind::Text(data) = &layer.kind.clone() {
                    let (w, h) = kasane_media::text::measure_text(data);
                    if !layer.transform.anchor[0].animated {
                        layer.transform.anchor[0].value = w / 2.0;
                    }
                    if !layer.transform.anchor[1].animated {
                        layer.transform.anchor[1].value = h / 2.0;
                    }
                }
            }
        }
        self.dirty = true;
    }

    /// v0.8: roto brush, slow-motion interpolation and plate
    /// compositing helpers (freeze plate / plate alignment).
    fn roto_slowmo_inspector(&mut self, ui: &mut egui::Ui, comp: &Composition, layer: &Layer) {
        let layer_id = layer.id;
        ui.collapsing("ロトブラシ / スローモーション / プレート", |ui| {
            ui.horizontal(|ui| {
                let mut enabled = layer.roto.enabled;
                if ui.checkbox(&mut enabled, "ロトマット有効").changed() {
                    self.edit_layer(layer_id, |l| l.roto.enabled = enabled);
                }
                if ui.selectable_label(self.tool == Tool::RotoBrush, "ブラシツール (B)").clicked() {
                    self.tool = Tool::RotoBrush;
                }
            });
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.roto_brush_radius).range(2.0..=300.0).prefix("半径 "));
                ui.checkbox(&mut self.roto_brush_erase, "消しゴム");
            });
            ui.horizontal(|ui| {
                if ui.button("前フレームから伝播").on_hover_text("直前のロトキーフレームのストロークを現在フレームへ複製して修正できます").clicked() {
                    let frame = self.playhead.round();
                    let mut count = 0;
                    self.checkpoint();
                    if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                        if let Some(l) = c.layer_mut(layer_id) {
                            count = l.roto.propagate_to(frame);
                            if count > 0 { l.roto.enabled = true; }
                        }
                    }
                    self.status = if count > 0 {
                        format!("ロトを{frame:.0}fへ伝播（{count}ストローク）")
                    } else {
                        "伝播元のロトキーフレームがありません".into()
                    };
                    self.mark_dirty();
                }
                if ui.button("現在フレームのストローク削除").clicked() {
                    let frame = self.playhead.round();
                    self.edit_layer(layer_id, |l| {
                        l.roto.strokes.retain(|st| (st.frame - frame).abs() > 0.5);
                    });
                }
            });
            let kf = layer.roto.keyframe_frames();
            if !kf.is_empty() {
                let frames: Vec<String> = kf.iter().map(|f| format!("{f:.0}f")).collect();
                ui.label(format!("ロトキー: {}", frames.join(" / ")));
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("スローモーション補間");
                egui::ComboBox::from_id_salt("slowmo")
                    .selected_text(layer.slowmo.label())
                    .show_ui(ui, |ui| {
                        for mode in kasane_core::SlowMoMode::ALL {
                            if ui.selectable_label(layer.slowmo == mode, mode.label()).clicked() {
                                self.edit_layer(layer_id, |l| l.slowmo = mode);
                            }
                        }
                    });
            });
            ui.label("タイムリマップで遅くした動画レイヤーの中間フレームを生成します（オプティカルフローは簡易ブロックマッチング）");
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("背景プレート生成").on_hover_text("現在フレームを静止画素材化して最背面レイヤーにします").clicked() {
                    self.make_freeze_plate(layer_id);
                }
                if ui.button("プレート位置合わせ").on_hover_text("最背面レイヤーとの平行移動量を推定してこのレイヤーを合わせます").clicked() {
                    self.align_plate(layer_id);
                }
            });
            let _ = comp;
        });
    }


    /// v0.9: cloth simulation helpers (pin placement mode,
    /// wireframe toggle, arbitrary pin list). Parameters
    /// themselves live in the effect controls below.
    fn cloth_inspector(&mut self, ui: &mut egui::Ui, layer: &Layer) {
        let layer_id = layer.id;
        let cloth = layer.effects.iter()
            .find(|e| e.enabled && e.kind == EffectKind::Cloth)
            .cloned();
        ui.collapsing("布シミュレーション", |ui| {
            if cloth.is_none() {
                ui.label("エフェクト「布シミュレーション」を追加すると、レイヤーが布のようにうねります。風・重力・硬さは下のエフェクト欄でキーフレームできます。");
                if ui.button("布シミュレーションを追加").clicked() {
                    let id = self.editor.project.alloc_id();
                    self.edit_layer(layer_id, |l| {
                        l.effects.push(Effect::new(id, EffectKind::Cloth));
                    });
                    self.show_cloth_wire = true;
                }
                return;
            }
            let cloth = cloth.unwrap();
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.show_cloth_wire, "ワイヤーフレーム表示");
                if ui.selectable_label(self.cloth_pin_mode, "ピン追加モード")
                    .on_hover_text("ONの間、コンポビューをクリックした位置に布ピンを追加します")
                    .clicked()
                {
                    self.cloth_pin_mode = !self.cloth_pin_mode;
                }
            });
            ui.label("ピン留め（上端/左端など）とピン解除フレームはエフェクト欄のパラメータです。任意ピンは下の一覧で管理します。");
            let mut delete_idx: Option<usize> = None;
            for (i, pin) in cloth.cloth_pins.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.monospace(format!("ピン{}: ({:.2}, {:.2})", i + 1, pin[0], pin[1]));
                    if ui.small_button("削除").clicked() {
                        delete_idx = Some(i);
                    }
                });
            }
            if let Some(i) = delete_idx {
                self.edit_layer(layer_id, |l| {
                    if let Some(e) = l.effects.iter_mut()
                        .find(|e| e.enabled && e.kind == EffectKind::Cloth)
                    {
                        if i < e.cloth_pins.len() {
                            e.cloth_pins.remove(i);
                        }
                    }
                });
            }
            if !cloth.cloth_pins.is_empty() && ui.button("任意ピンを全削除").clicked() {
                self.edit_layer(layer_id, |l| {
                    if let Some(e) = l.effects.iter_mut()
                        .find(|e| e.enabled && e.kind == EffectKind::Cloth)
                    {
                        e.cloth_pins.clear();
                    }
                });
            }
        });
    }

    fn make_freeze_plate(&mut self, layer_id: Id) {
        let Some(comp) = self.comp() else { return };
        let Some(layer) = comp.layer(layer_id).cloned() else { return };
        let asset_id = match &layer.kind {
            LayerKind::Video { asset, .. } | LayerKind::Image { asset } => *asset,
            _ => {
                self.status = "背景プレートは動画/画像レイヤーで使えます".into();
                return;
            }
        };
        let Some(asset) = self.editor.project.asset(asset_id).cloned() else { return };
        let Some(tools) = self.tools.clone() else {
            self.status = "背景プレート生成にはFFmpegが必要です".into();
            return;
        };
        let sec = layer.source_frame_at(self.playhead) / comp.fps.max(1.0);
        let dir = self.project_path.as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| std::env::temp_dir().join("kasane-plates"));
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join(format!("plate-{}-{:.0}f.png", layer.name.replace(['/', '\\', ' '], "_"), self.playhead));
        match kasane_media::provider::freeze_frame_to_png(&tools, std::path::Path::new(&asset.path), sec, &out) {
            Ok(()) => {
                self.checkpoint();
                let imported = kasane_media::tools::probe_media(&tools, &out).map(|info| {
                    let id = self.editor.project.alloc_id();
                    self.editor.project.assets.push(Asset {
                        id,
                        name: out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "背景プレート".into()),
                        path: out.to_string_lossy().to_string(),
                        kind: info.kind,
                        width: info.width,
                        height: info.height,
                        duration_sec: info.duration_sec,
                        fps: info.fps,
                        has_audio: info.has_audio,
                    });
                    id
                }).map_err(|e| e.to_string());
                match imported {
                    Ok(new_asset) => {
                        let mut plate = Layer::new(0, format!("背景プレート {:.0}f", self.playhead), LayerKind::Image { asset: new_asset }, &comp);
                        plate.transform = layer.transform.clone();
                        plate.in_frame = comp.layers.iter().map(|l| l.in_frame).fold(f64::MAX, f64::min).min(0.0);
                        plate.out_frame = comp.duration_frames as f64;
                        let id = self.editor.add_layer(self.comp_id, plate);
                        // Move to back (index 0 = front in this
                        // editor? layers render back-to-front from
                        // the end; verify by moving to last).
                        if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                            if let Some(pos) = c.layers.iter().position(|l| l.id == id) {
                                let l = c.layers.remove(pos);
                                c.layers.push(l);
                            }
                        }
                        self.selected_layer = Some(id);
                        self.status = format!("背景プレートを生成: {}", out.display());
                    }
                    Err(e) => self.status = format!("プレート取り込み失敗: {e}"),
                }
                self.mark_dirty();
            }
            Err(e) => self.status = format!("背景プレート生成失敗: {e}"),
        }
    }

    fn align_plate(&mut self, layer_id: Id) {
        let Some(comp) = self.comp() else { return };
        // Reference = backmost visual layer other than this one.
        let Some(reference) = comp.layers.iter().rev().find(|l| l.id != layer_id && l.kind.is_visual() && l.visible).cloned() else {
            self.status = "位置合わせの基準レイヤーがありません".into();
            return;
        };
        let Some(layer) = comp.layer(layer_id).cloned() else { return };
        let project = self.editor.project.clone();
        let t = self.playhead;
        let a = self.provider.layer_frame(&project, &comp, &reference, t);
        let b = self.provider.layer_frame(&project, &comp, &layer, t);
        let (Some(a), Some(b)) = (a, b) else {
            self.status = "プレートのフレームを取得できません".into();
            return;
        };
        let (dx, dy, score) = kasane_media::interp::estimate_translation(&a, &b);
        if score < 0.3 {
            self.status = format!("位置合わせ: 信頼度が低く中止（score {score:.2}）");
            return;
        }
        self.checkpoint();
        if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
            if let Some(l) = c.layer_mut(layer_id) {
                for (axis, d) in [(0usize, dx), (1usize, dy)] {
                    let cur = l.transform.position[axis].eval(t);
                    l.transform.position[axis].set_value_at(t, cur + d);
                }
            }
        }
        self.status = format!("プレート位置合わせ: dx {dx:.1} dy {dy:.1}（score {score:.2}）");
        self.mark_dirty();
    }

    fn masks_inspector(&mut self, ui: &mut egui::Ui, layer: &Layer) {
        let layer_id = layer.id;
        ui.collapsing(format!("マスク（{}）", layer.masks.len()), |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.onion_skin, "オニオンスキン")
                    .on_hover_text("前後フレームのマスク輪郭を赤（過去）/緑（未来）で重ねて表示");
                ui.add(egui::DragValue::new(&mut self.onion_range).range(1..=30).prefix("±").suffix("f"));
            });
            ui.horizontal(|ui| {
                if ui.button("＋矩形").clicked() {
                    self.add_mask(layer_id, "rect");
                }
                if ui.button("＋楕円").clicked() {
                    self.add_mask(layer_id, "ellipse");
                }
                if ui.button("＋ベジェ").clicked() {
                    self.add_mask(layer_id, "path");
                }
            });
            for mask in &layer.masks {
                ui.separator();
                ui.horizontal(|ui| {
                    let mut enabled = mask.enabled;
                    if ui.checkbox(&mut enabled, &mask.name).changed() {
                        let mid = mask.id;
                        self.edit_layer(layer_id, |l| {
                            if let Some(m) = l.masks.iter_mut().find(|m| m.id == mid) {
                                m.enabled = enabled;
                            }
                        });
                    }
                    let mode_label = match mask.mode {
                        MaskMode::Add => "追加",
                        MaskMode::Subtract => "減算",
                    };
                    if ui.button(mode_label).clicked() {
                        let mid = mask.id;
                        self.edit_layer(layer_id, |l| {
                            if let Some(m) = l.masks.iter_mut().find(|m| m.id == mid) {
                                m.mode = match m.mode {
                                    MaskMode::Add => MaskMode::Subtract,
                                    MaskMode::Subtract => MaskMode::Add,
                                };
                            }
                        });
                    }
                    if ui.button("削除").clicked() {
                        let mid = mask.id;
                        self.edit_layer(layer_id, |l| {
                            l.masks.retain(|m| m.id != mid);
                        });
                    }
                });
                let mut feather = mask.feather;
                if ui
                    .add(
                        egui::DragValue::new(&mut feather)
                            .range(0.0..=100.0)
                            .prefix("ぼかし "),
                    )
                    .changed()
                {
                    let mid = mask.id;
                    self.edit_layer(layer_id, |l| {
                        if let Some(m) = l.masks.iter_mut().find(|m| m.id == mid) {
                            m.feather = feather;
                        }
                    });
                }
                ui.horizontal(|ui| {
                    let mut expansion = mask.expansion;
                    if ui
                        .add(egui::DragValue::new(&mut expansion).range(-100.0..=100.0).speed(0.5).prefix("拡張/収縮 "))
                        .changed()
                    {
                        let mid = mask.id;
                        self.edit_layer(layer_id, |l| {
                            if let Some(m) = l.masks.iter_mut().find(|m| m.id == mid) {
                                m.expansion = expansion;
                            }
                        });
                    }
                    if ui.button("現在フレームにキー").on_hover_text("現在の形状をマスクキーフレームとして記録（頂点数が違っても補間されます）").clicked() {
                        let mid = mask.id;
                        let frame = self.playhead.round();
                        self.edit_layer(layer_id, |l| {
                            if let Some(m) = l.masks.iter_mut().find(|m| m.id == mid) {
                                m.set_keyframe(frame);
                            }
                        });
                        self.status = format!("マスクキーフレームを{frame:.0}fに記録");
                    }
                    if ui.button("キー削除").clicked() {
                        let mid = mask.id;
                        let frame = self.playhead.round();
                        self.edit_layer(layer_id, |l| {
                            if let Some(m) = l.masks.iter_mut().find(|m| m.id == mid) {
                                m.remove_keyframe(frame);
                            }
                        });
                    }
                });
                if !mask.keyframes.is_empty() {
                    let frames: Vec<String> = mask.keyframes.iter().map(|k| format!("{:.0}f", k.frame)).collect();
                    ui.label(format!("キー: {}", frames.join(" / ")));
                }
                match &mask.shape {
                    MaskShape::Rect { x, y, w, h } | MaskShape::Ellipse { x, y, w, h } => {
                        let (mut x, mut y, mut w, mut h) = (*x, *y, *w, *h);
                        ui.horizontal(|ui| {
                            ui.label("X/Y/W/H");
                            let changed = ui.add(egui::DragValue::new(&mut x).speed(2.0)).changed()
                                | ui.add(egui::DragValue::new(&mut y).speed(2.0)).changed()
                                | ui.add(egui::DragValue::new(&mut w).speed(2.0)).changed()
                                | ui.add(egui::DragValue::new(&mut h).speed(2.0)).changed();
                            if changed {
                                let mid = mask.id;
                                self.edit_layer(layer_id, |l| {
                                    if let Some(m) = l.masks.iter_mut().find(|m| m.id == mid) {
                                        match &mut m.shape {
                                            MaskShape::Rect {
                                                x: a,
                                                y: b,
                                                w: c,
                                                h: d,
                                            }
                                            | MaskShape::Ellipse {
                                                x: a,
                                                y: b,
                                                w: c,
                                                h: d,
                                            } => {
                                                *a = x;
                                                *b = y;
                                                *c = w;
                                                *d = h;
                                            }
                                            _ => {}
                                        }
                                    }
                                });
                            }
                        });
                    }
                    MaskShape::Path { points, .. } => {
                        ui.label(format!("ベジェ頂点 {}個（数値編集）", points.len()));
                        for (i, (p, _, _)) in points.iter().enumerate() {
                            let (mut x, mut y) = (p[0], p[1]);
                            let mut vfeather = mask.vertex_feathers.get(i).copied().unwrap_or(mask.feather);
                            ui.horizontal(|ui| {
                                ui.label(format!("頂点{}", i + 1));
                                let changed =
                                    ui.add(egui::DragValue::new(&mut x).speed(2.0)).changed()
                                        | ui.add(egui::DragValue::new(&mut y).speed(2.0)).changed();
                                if ui.add(egui::DragValue::new(&mut vfeather).range(0.0..=200.0).prefix("フェザー ")).changed() {
                                    let mid = mask.id;
                                    let base = mask.feather;
                                    let n = points.len();
                                    self.edit_layer(layer_id, |l| {
                                        if let Some(m) = l.masks.iter_mut().find(|m| m.id == mid) {
                                            if m.vertex_feathers.len() != n {
                                                m.vertex_feathers = vec![base; n];
                                            }
                                            m.vertex_feathers[i] = vfeather;
                                        }
                                    });
                                }
                                if changed {
                                    let mid = mask.id;
                                    self.edit_layer(layer_id, |l| {
                                        if let Some(m) = l.masks.iter_mut().find(|m| m.id == mid) {
                                            if let MaskShape::Path { points, .. } = &mut m.shape {
                                                if let Some(pt) = points.get_mut(i) {
                                                    pt.0 = [x, y];
                                                }
                                            }
                                        }
                                    });
                                }
                            });
                        }
                    }
                }
            }
        });
    }

    fn add_mask(&mut self, layer_id: Id, shape_name: &str) {
        let Some(comp) = self.comp() else { return };
        let Some(layer) = comp.layer(layer_id) else {
            return;
        };
        let (w, h) = kasane_render::renderer::source_size(&self.editor.project, layer)
            .unwrap_or((400.0, 300.0));
        self.checkpoint();
        let mask_id = self.editor.project.alloc_id();
        let shape = match shape_name {
            "ellipse" => MaskShape::Ellipse {
                x: w * 0.2,
                y: h * 0.2,
                w: w * 0.6,
                h: h * 0.6,
            },
            "path" => MaskShape::Path {
                points: vec![
                    ([w * 0.5, h * 0.1], [-w * 0.2, 0.0], [w * 0.2, 0.0]),
                    ([w * 0.9, h * 0.9], [0.0, -h * 0.2], [0.0, h * 0.2]),
                    ([w * 0.1, h * 0.9], [w * 0.2, 0.0], [-w * 0.2, 0.0]),
                ],
                closed: true,
            },
            _ => MaskShape::Rect {
                x: w * 0.2,
                y: h * 0.2,
                w: w * 0.6,
                h: h * 0.6,
            },
        };
        if let Some(comp_mut) = self.editor.project.comp_mut(self.comp_id) {
            if let Some(layer) = comp_mut.layer_mut(layer_id) {
                let n = layer.masks.len() + 1;
                layer.masks.push(Mask {
                    id: mask_id,
                    name: format!("マスク {n}"),
                    mode: MaskMode::Add,
                    shape,
                    feather: 0.0,
                                        expansion: 0.0, keyframes: Vec::new(), vertex_feathers: Vec::new(),
                    enabled: true,
                });
            }
        }
        self.mark_dirty();
    }

    fn effects_inspector(&mut self, ui: &mut egui::Ui, layer: &Layer) {
        let layer_id = layer.id;
        ui.collapsing(
            format!("エフェクト（{}）", layer.effects.len()),
            |ui| {
                ui.horizontal(|ui| {
                    ui.label("追加:");
                    egui::ComboBox::from_id_salt("add_effect")
                        .selected_text("エフェクトを選択")
                        .show_ui(ui, |ui| {
                            for kind in EffectKind::ALL {
                                if ui.selectable_label(false, kind.label()).clicked() {
                                    self.checkpoint();
                                    let effect_id = self.editor.project.alloc_id();
                                    if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
                                        if let Some(l) = comp.layer_mut(layer_id) {
                                            l.effects.push(Effect::new(effect_id, kind));
                                        }
                                    }
                                    self.mark_dirty();
                                }
                            }
                        });
                });
                for (idx, effect) in layer.effects.iter().enumerate() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        let mut enabled = effect.enabled;
                        if ui.checkbox(&mut enabled, effect.kind.label()).changed() {
                            let eid = effect.id;
                            self.edit_layer(layer_id, |l| {
                                if let Some(e) = l.effects.iter_mut().find(|e| e.id == eid) {
                                    e.enabled = enabled;
                                }
                            });
                        }
                        if ui.button("↑").clicked() && idx > 0 {
                            self.edit_layer(layer_id, |l| l.effects.swap(idx, idx - 1));
                        }
                        if ui.button("↓").clicked() && idx + 1 < layer.effects.len() {
                            self.edit_layer(layer_id, |l| l.effects.swap(idx, idx + 1));
                        }
                        if ui.button("削除").clicked() {
                            let eid = effect.id;
                            self.edit_layer(layer_id, |l| {
                                l.effects.retain(|e| e.id != eid);
                            });
                        }
                        if effect.kind == EffectKind::ChromaKey
                            && ui.button("スポイト").on_hover_text("コンポビューをクリックしてキー色を取得").clicked()
                        {
                            self.eyedropper = Some((layer_id, effect.id));
                            self.status = "コンポビューでキー色をクリックしてください".into();
                        }
                    });
                    for (pi, param) in effect.params.iter().enumerate() {
                        let defs = effect.kind.param_defs();
                        let (_, _, min, max) = defs[pi];
                        ui.horizontal(|ui| {
                            let path = PropPath::EffectParam {
                                effect: effect.id,
                                index: pi,
                            };
                            let animated = param.prop.animated;
                            if ui
                                .selectable_label(animated, "●")
                                .on_hover_text("キーフレーム有効/無効")
                                .clicked()
                            {
                                self.toggle_animated(layer_id, path);
                            }
                            ui.label(&param.name);
                            let mut value = param.prop.eval(self.playhead);
                            let resp = ui.add(
                                egui::DragValue::new(&mut value)
                                    .range(min..=max)
                                    .speed((max - min) / 200.0),
                            );
                            if resp.drag_started() {
                                self.editor.begin_transaction();
                            }
                            if resp.changed() {
                                let t = self.playhead;
                                if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
                                    if let Some(l) = comp.layer_mut(layer_id) {
                                        if let Some(p) = l.prop_mut(path) {
                                            p.set_value_at(t, value);
                                        }
                                    }
                                }
                                self.dirty = true;
                            }
                            if resp.drag_stopped() {
                                self.editor.end_transaction();
                                self.mark_dirty();
                            }
                            if ui.button("グラフ").clicked() {
                                self.selected_prop = Some((layer_id, path));
                                self.show_graph = true;
                            }
                        });
                    }
                }
            },
        );
    }

    pub fn toggle_animated(&mut self, layer_id: Id, path: PropPath) {
        self.checkpoint();
        let t = self.playhead;
        if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
            if let Some(layer) = comp.layer_mut(layer_id) {
                if let Some(prop) = layer.prop_mut(path) {
                    if prop.animated {
                        prop.value = prop.eval(t);
                        prop.animated = false;
                        prop.keyframes.clear();
                    } else {
                        let v = prop.value;
                        prop.set_keyframe(t, v);
                    }
                }
            }
        }
        self.selected_prop = Some((layer_id, path));
        self.mark_dirty();
    }
}


