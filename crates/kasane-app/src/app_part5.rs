impl App {
    // ---------- tracking / stabilize / roto ----------

    pub fn open_track_dialog(&mut self, mode: TrackMode) {
        let Some(layer_id) = self.selected_layer else {
            self.status = "先に動画レイヤーを選択してください".into();
            return;
        };
        let Some(comp) = self.comp() else { return };
        let Some(layer) = comp.layer(layer_id) else { return };
        let asset_id = match &layer.kind {
            LayerKind::Video { asset, .. } => Some(*asset),
            LayerKind::Image { asset } if mode == TrackMode::Roto => Some(*asset),
            _ => None,
        };
        let Some(asset_id) = asset_id else {
            self.status = match mode {
                TrackMode::Roto => "簡易ロトは画像/動画レイヤーで使えます".into(),
                _ => "トラッキング/スタビライズは動画レイヤーで使えます".into(),
            };
            return;
        };
        if let Some(asset) = self.editor.project.asset(asset_id) {
            self.track_point = (asset.width as f64 / 2.0, asset.height as f64 / 2.0);
        }
        self.track_mode = mode;
        self.track_layer = Some(layer_id);
        self.track_dialog = true;
    }

    fn track_dialog(&mut self, ctx: &egui::Context) {
        if !self.track_dialog {
            return;
        }
        let Some(layer_id) = self.track_layer else {
            self.track_dialog = false;
            return;
        };
        let layer_info = self.comp().and_then(|c| {
            c.layer(layer_id)
                .map(|l| (l.name.clone(), l.in_frame, l.out_frame, matches!(l.kind, LayerKind::Video { .. })))
        });
        let Some((layer_name, in_frame, out_frame, is_video)) = layer_info else {
            self.track_dialog = false;
            return;
        };
        let running = self.track_rx.is_some();
        let mut open = true;
        let mut start = false;
        let mut cancel = false;
        egui::Window::new(format!("{}: {}", self.track_mode.label(), layer_name))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for mode in [TrackMode::Track, TrackMode::Stabilize, TrackMode::Roto] {
                        let enabled = is_video || mode == TrackMode::Roto;
                        if ui
                            .add_enabled(enabled, egui::SelectableLabel::new(self.track_mode == mode, mode.label()))
                            .clicked()
                        {
                            self.track_mode = mode;
                        }
                    }
                });
                ui.label(format!(
                    "範囲: レイヤーのイン/アウト（{in_frame:.0}f 〜 {out_frame:.0}f）"
                ));
                match self.track_mode {
                    TrackMode::Track | TrackMode::Stabilize => {
                        ui.horizontal(|ui| {
                            ui.label("追跡点（素材px） X");
                            ui.add(egui::DragValue::new(&mut self.track_point.0).speed(1.0));
                            ui.label("Y");
                            ui.add(egui::DragValue::new(&mut self.track_point.1).speed(1.0));
                        });
                        ui.horizontal(|ui| {
                            ui.label("テンプレート半径");
                            ui.add(egui::DragValue::new(&mut self.track_template_radius).range(4..=128));
                            ui.label("探索半径");
                            ui.add(egui::DragValue::new(&mut self.track_search_radius).range(4..=256));
                        });
                        ui.label(match self.track_mode {
                            TrackMode::Track => "結果はヌルレイヤー「トラック: <名前>」の位置キーフレームになります",
                            _ => "追跡結果の逆補正をこのレイヤーの位置キーフレームへ適用します（基準は最初の点）",
                        });
                    }
                    TrackMode::Roto => {
                        ui.horizontal(|ui| {
                            ui.label("シード点（素材px） X");
                            ui.add(egui::DragValue::new(&mut self.track_point.0).speed(1.0));
                            ui.label("Y");
                            ui.add(egui::DragValue::new(&mut self.track_point.1).speed(1.0));
                        });
                        ui.horizontal(|ui| {
                            ui.label("色の許容");
                            ui.add(
                                egui::DragValue::new(&mut self.roto_tolerance)
                                    .range(0.01..=1.0)
                                    .speed(0.01),
                            );
                            ui.label("サンプル間隔（f、0=現在フレームのみ）");
                            ui.add(egui::DragValue::new(&mut self.roto_sample_interval).range(0..=300));
                        });
                        ui.label("シード色の領域からマスクパスを生成します。間隔サンプルは1枚のマスクのキーフレームになり、頂点数が違っても間が補間されます。");
                    }
                }
                ui.horizontal(|ui| {
                    if running {
                        ui.spinner();
                        let elapsed = self
                            .track_started
                            .map(|t| t.elapsed().as_secs_f64())
                            .unwrap_or(0.0);
                        ui.label(format!("解析中… {elapsed:.0}秒"));
                        if ui.button("キャンセル").clicked() {
                            cancel = true;
                        }
                    } else {
                        if ui.button("実行").clicked() {
                            start = true;
                        }
                        if ui.button("閉じる").clicked() {
                            self.track_dialog = false;
                        }
                    }
                });
            });
        if !open {
            self.track_dialog = false;
        }
        if cancel {
            self.track_cancel.store(true, Ordering::Relaxed);
            self.status = "解析をキャンセルしました（結果は破棄されます）".into();
        }
        if start {
            self.start_tracking();
        }
    }

    fn start_tracking(&mut self) {
        let Some(layer_id) = self.track_layer else { return };
        let Some(comp) = self.comp() else { return };
        let Some(layer) = comp.layer(layer_id).cloned() else { return };
        let asset_id = match &layer.kind {
            LayerKind::Video { asset, .. } | LayerKind::Image { asset } => *asset,
            _ => return,
        };
        let Some(asset) = self.editor.project.asset(asset_id).cloned() else {
            return;
        };
        let Some(tools) = self.tools.clone() else {
            self.status = "解析にはFFmpegが必要です".into();
            return;
        };
        let mode = self.track_mode;
        let point = self.track_point;
        let comp_id = self.comp_id;
        let fps = comp.fps.max(1.0);
        let (tx, rx) = mpsc::channel::<TrackMsg>();
        self.track_rx = Some(rx);
        self.track_cancel.store(false, Ordering::Relaxed);
        self.track_started = Some(Instant::now());
        self.status = format!("{}を解析中…", mode.label());
        match mode {
            TrackMode::Track | TrackMode::Stabilize => {
                let in_frame = layer.in_frame;
                let frames = ((layer.out_frame - layer.in_frame).round() as usize).max(1);
                let start_sec = layer.source_frame_at(in_frame) / fps;
                let scale_factor = layer.transform.scale[0].eval(in_frame) / 100.0;
                let pos = layer.transform.position_at(in_frame);
                let base_pos = (pos.x, pos.y);
                let (template_radius, search_radius) =
                    (self.track_template_radius, self.track_search_radius);
                let asset_path = PathBuf::from(&asset.path);
                std::thread::spawn(move || {
                    let result = kasane_media::tracking::track_point(
                        &tools,
                        &asset_path,
                        start_sec,
                        fps,
                        frames,
                        point,
                        template_radius,
                        search_radius,
                    )
                    .map_err(|e| e.to_string());
                    let _ = tx.send(TrackMsg::Points {
                        mode,
                        layer_id,
                        comp_id,
                        in_frame,
                        scale_factor,
                        base_pos,
                        result,
                    });
                });
            }
            TrackMode::Roto => {
                let tolerance = self.roto_tolerance;
                let interval = self.roto_sample_interval;
                let current = self.playhead.clamp(layer.in_frame, (layer.out_frame - 1.0).max(layer.in_frame));
                let is_image = matches!(layer.kind, LayerKind::Image { .. });
                std::thread::spawn(move || {
                    let mut frames = vec![current];
                    if interval > 0 && !is_image {
                        let mut f = layer.in_frame;
                        while f < layer.out_frame {
                            if (f - current).abs() > 0.5 {
                                frames.push(f);
                            }
                            f += interval as f64;
                        }
                    }
                    let mut masks: Vec<(f64, Vec<(f64, f64)>)> = Vec::new();
                    let mut first_error: Option<String> = None;
                    for frame in frames {
                        let sec = if is_image {
                            0.0
                        } else {
                            layer.source_frame_at(frame) / fps
                        };
                        let Some(src) = extract_frame_scaled(&tools, &asset, sec, 640, 640) else {
                            if first_error.is_none() {
                                first_error = Some("フレームを取得できませんでした".into());
                            }
                            continue;
                        };
                        let sx = asset.width.max(1) as f64 / src.width.max(1) as f64;
                        let sy = asset.height.max(1) as f64 / src.height.max(1) as f64;
                        let seed = (point.0 / sx, point.1 / sy);
                        let polygon = kasane_media::tracking::color_roto_polygon(&src, seed, tolerance);
                        if polygon.len() < 3 {
                            if first_error.is_none() {
                                first_error = Some("領域が検出できませんでした（許容を上げてください）".into());
                            }
                            continue;
                        }
                        masks.push((
                            frame,
                            polygon.iter().map(|(x, y)| (x * sx, y * sy)).collect(),
                        ));
                    }
                    let result = if masks.is_empty() {
                        Err(first_error.unwrap_or_else(|| "ロトに失敗しました".into()))
                    } else {
                        Ok(masks)
                    };
                    let _ = tx.send(TrackMsg::Roto {
                        layer_id,
                        comp_id,
                        masks: result,
                    });
                });
            }
        }
    }

    fn poll_track(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.track_rx else { return };
        match rx.try_recv() {
            Ok(msg) => {
                self.track_rx = None;
                self.track_started = None;
                if self.track_cancel.load(Ordering::Relaxed) {
                    self.track_cancel.store(false, Ordering::Relaxed);
                    return;
                }
                self.apply_track_msg(msg);
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(200)),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.track_rx = None;
                self.track_started = None;
            }
        }
    }

    fn apply_track_msg(&mut self, msg: TrackMsg) {
        match msg {
            TrackMsg::Points {
                mode,
                layer_id,
                comp_id,
                in_frame,
                scale_factor,
                base_pos,
                result,
            } => {
                let points = match result {
                    Ok(points) if !points.is_empty() => points,
                    Ok(_) => {
                        self.status = "追跡点が得られませんでした".into();
                        return;
                    }
                    Err(e) => {
                        self.status = format!("トラッキング失敗: {e}");
                        return;
                    }
                };
                let Some(comp) = self.editor.project.comp(comp_id).cloned() else {
                    return;
                };
                let layer_name = comp
                    .layer(layer_id)
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                let (x0, y0, _) = points[0];
                self.checkpoint();
                match mode {
                    TrackMode::Track => {
                        let mut null = Layer::new(
                            0,
                            format!("トラック: {layer_name}"),
                            LayerKind::Null,
                            &comp,
                        );
                        if let Some(src) = comp.layer(layer_id) {
                            null.in_frame = src.in_frame;
                            null.out_frame = src.out_frame;
                        }
                        for (i, (x, y, _conf)) in points.iter().enumerate() {
                            let frame = in_frame + i as f64;
                            null.transform.position[0]
                                .set_keyframe(frame, base_pos.0 + (x - x0) * scale_factor);
                            null.transform.position[1]
                                .set_keyframe(frame, base_pos.1 + (y - y0) * scale_factor);
                        }
                        let id = self.editor.add_layer(comp_id, null);
                        self.selected_layer = Some(id);
                        self.status = format!(
                            "トラッキング完了: ヌル「トラック: {layer_name}」に{}点のキーフレームを作成",
                            points.len()
                        );
                    }
                    TrackMode::Stabilize => {
                        if let Some(c) = self.editor.project.comp_mut(comp_id) {
                            if let Some(layer) = c.layer_mut(layer_id) {
                                for axis in 0..2 {
                                    layer.transform.position[axis]
                                        .keyframes
                                        .retain(|k| k.time < in_frame || k.time >= in_frame + points.len() as f64);
                                }
                                for (i, (x, y, _conf)) in points.iter().enumerate() {
                                    let frame = in_frame + i as f64;
                                    layer.transform.position[0].set_keyframe(
                                        frame,
                                        base_pos.0 - (x - x0) * scale_factor,
                                    );
                                    layer.transform.position[1].set_keyframe(
                                        frame,
                                        base_pos.1 - (y - y0) * scale_factor,
                                    );
                                }
                            }
                        }
                        self.status = format!(
                            "スタビライズ完了: {}点の逆補正を位置キーフレームへ適用",
                            points.len()
                        );
                    }
                    TrackMode::Roto => {}
                }
                self.mark_dirty();
            }
            TrackMsg::Roto {
                layer_id,
                comp_id,
                masks,
            } => {
                let masks = match masks {
                    Ok(masks) => masks,
                    Err(e) => {
                        self.status = format!("簡易ロト失敗: {e}");
                        return;
                    }
                };
                self.checkpoint();
                let count = masks.len();
                let mask_id = self.editor.project.alloc_id();
                if let Some(comp) = self.editor.project.comp_mut(comp_id) {
                    if let Some(layer) = comp.layer_mut(layer_id) {
                        layer.masks.retain(|m| !m.name.starts_with("ロト"));
                        let mut sorted = masks;
                        sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                        let shape_of = |polygon: &Vec<(f64, f64)>| MaskShape::Path {
                            points: polygon
                                .iter()
                                .map(|(x, y)| ([*x, *y], [0.0, 0.0], [0.0, 0.0]))
                                .collect(),
                            closed: true,
                        };
                        let mut mask = Mask {
                            id: mask_id,
                            name: "ロト（簡易）".into(),
                            mode: MaskMode::Add,
                            shape: shape_of(&sorted[0].1),
                            feather: 2.0,
                            expansion: 0.0,
                            keyframes: Vec::new(),
                            vertex_feathers: Vec::new(),
                            enabled: true,
                        };
                        for (frame, polygon) in &sorted {
                            mask.shape = shape_of(polygon);
                            mask.set_keyframe(*frame);
                        }
                        mask.shape = shape_of(&sorted[0].1);
                        layer.masks.push(mask);
                    }
                }
                self.status = if count > 1 {
                    format!("簡易ロト完了: {count}点のマスクキーフレームを作成（間は補間されます）")
                } else {
                    "簡易ロト完了: 現在フレームのマスクを作成".into()
                };
                self.mark_dirty();
            }
        }
    }

    // ---------- proxies ----------

    pub fn generate_proxy_for(&mut self, asset_id: Id) {
        if self.proxy_busy.contains(&asset_id) {
            return;
        }
        let Some(asset) = self.editor.project.asset(asset_id).cloned() else {
            return;
        };
        if asset.kind != AssetKind::Video {
            self.status = "プロキシは動画素材で生成できます".into();
            return;
        }
        let Some(tools) = self.tools.clone() else {
            self.status = "プロキシ生成にはFFmpegが必要です".into();
            return;
        };
        let tx = self.proxy_tx.clone();
        self.proxy_busy.insert(asset_id);
        self.status = format!("プロキシを生成中: {}", asset.name);
        std::thread::spawn(move || {
            let result = kasane_media::proxy::generate_proxy(&tools, &asset)
                .map_err(|e| e.to_string());
            let _ = tx.send((asset_id, result));
        });
    }

    fn poll_proxy(&mut self, ctx: &egui::Context) {
        let mut done = Vec::new();
        while let Ok(msg) = self.proxy_rx.try_recv() {
            done.push(msg);
        }
        for (asset_id, result) in done {
            self.proxy_busy.remove(&asset_id);
            match result {
                Ok(path) => {
                    self.status = format!("プロキシを生成しました: {}", path.display());
                    self.provider.clear_caches();
                    self.dirty = true;
                }
                Err(e) => self.status = format!("プロキシ生成に失敗: {e}"),
            }
        }
        if !self.proxy_busy.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }
}

