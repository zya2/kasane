impl App {
    fn render_preview(&mut self, ctx: &egui::Context) {
        let key = (
            (self.playhead * 100.0) as i64,
            (self.preview_scale * 100.0) as i64,
            self.comp_id,
        );
        if !self.dirty && key == self.rendered_key && self.texture.is_some() {
            return;
        }
        let project = self.editor.project.clone();
        if let Some(frame) = render_frame(
            &project,
            self.comp_id,
            self.playhead,
            &mut self.provider,
            RenderOptions {
                scale: self.preview_scale,
                motion_blur: None,
            },
        ) {
            self.ram_cache.insert((self.comp_id, self.playhead.round() as i64, (self.preview_scale * 100.0) as i64));
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width as usize, frame.height as usize],
                &frame.to_rgba8(),
            );
            self.last_frame = Some(frame);
            match &mut self.texture {
                Some(tex) => tex.set(image, egui::TextureOptions::LINEAR),
                None => {
                    self.texture =
                        Some(ctx.load_texture("comp-preview", image, egui::TextureOptions::LINEAR));
                }
            }
            self.rendered_key = key;
            self.dirty = false;
        }
    }

    fn comp_bottom_bar(&mut self, ui: &mut egui::Ui, comp: &Composition) {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("view_mode")
                .selected_text(self.view_mode.label())
                .width(150.0)
                .show_ui(ui, |ui| {
                    for mode in ViewMode::ALL {
                        if ui.selectable_label(self.view_mode == mode, mode.label()).clicked() {
                            self.view_mode = mode;
                        }
                    }
                });
            ui.separator();
            ui.label("解像度");
            for (label, scale) in [("フル", 1.0), ("1/2", 0.5), ("1/4", 0.25)] {
                if ui.selectable_label((self.preview_scale - scale).abs() < 0.01, label).clicked() {
                    self.preview_scale = scale;
                    self.dirty = true;
                }
            }
            ui.separator();
            if ui.selectable_label(self.show_grid, "グリッド").clicked() {
                self.show_grid = !self.show_grid;
            }
            if ui.selectable_label(self.show_safe, "セーフマージン").clicked() {
                self.show_safe = !self.show_safe;
            }
            if ui.selectable_label(self.show_transparency, "透明グリッド").on_hover_text("透明部分を市松で表示").clicked() {
                self.show_transparency = !self.show_transparency;
            }
            if self.view_mode.is_3d() {
                egui::ComboBox::from_id_salt("view_filter")
                    .selected_text(match self.view_filter { 0 => "アクティブのみ", 1 => "選択+親子", _ => "全表示" })
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for (v, label) in [(0u8, "アクティブのみ"), (1, "選択+親子"), (2, "全表示")] {
                            if ui.selectable_label(self.view_filter == v, label).clicked() {
                                self.view_filter = v;
                            }
                        }
                    });
            }
            if ui.button("スナップショット").on_hover_text("現在のフレームをPNG保存").clicked() {
                self.save_snapshot();
            }
            ui.separator();
            ui.label(format!("{:.0}%", self.view_zoom * 100.0));
            ui.monospace(format!("{:.0}f", self.playhead));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "{}x{}  {:.2}fps  {}レイヤー",
                        comp.width, comp.height, comp.fps, comp.layers.len()
                    ))
                    .small()
                    .color(egui::Color32::from_gray(165)),
                );
            });
        });
    }

    fn save_snapshot(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG画像", &["png"])
            .set_file_name(format!("kasane-frame-{:.0}.png", self.playhead))
            .save_file()
        else {
            return;
        };
        let project = self.editor.project.clone();
        if let Some(frame) = render_frame(
            &project,
            self.comp_id,
            self.playhead,
            &mut self.provider,
            RenderOptions { scale: 1.0, motion_blur: None },
        ) {
            match kasane_media::provider::save_png(&frame, &path) {
                Ok(()) => self.status = format!("スナップショット保存: {}", path.display()),
                Err(e) => self.status = format!("保存失敗: {e}"),
            }
        }
    }

    fn comp_view(&mut self, ui: &mut egui::Ui) {
        let Some(comp) = self.comp() else {
            ui.label("コンポジションがありません");
            return;
        };
        // Reserve the bottom toolbar first so nothing overlaps it
        // (v0.1 bug: comp info text was drawn over the timeline).
        let avail = ui.available_size();
        let toolbar_h = 30.0;
        let view_h = (avail.y - toolbar_h).max(80.0);
        ui.allocate_ui_with_layout(
            egui::vec2(avail.x, view_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                if self.view_mode.is_3d() {
                    self.view_3d(ui, &comp);
                } else {
                    self.comp_view_camera(ui, &comp);
                }
            },
        );
        ui.allocate_ui_with_layout(
            egui::vec2(avail.x, toolbar_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                self.comp_bottom_bar(ui, &comp);
            },
        );
    }

    fn comp_view_camera(&mut self, ui: &mut egui::Ui, comp: &Composition) {
        self.render_preview(ui.ctx());
        let avail = ui.available_size();
        let (rect, response) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(30, 30, 30));

        let fit = (rect.width() / comp.width as f32).min(rect.height() / comp.height as f32);
        let scale = fit * self.view_zoom;
        let comp_size = egui::vec2(comp.width as f32 * scale, comp.height as f32 * scale);
        let origin = rect.center() - comp_size / 2.0 + self.view_pan;
        let comp_rect = egui::Rect::from_min_size(origin, comp_size);
        let to_screen = |p: (f64, f64)| {
            egui::pos2(origin.x + p.0 as f32 * scale, origin.y + p.1 as f32 * scale)
        };

        if self.show_transparency {
            let cell = 12.0f32;
            let mut yy = comp_rect.top();
            let mut row = 0;
            while yy < comp_rect.bottom() {
                let mut xx = comp_rect.left();
                let mut col = 0;
                while xx < comp_rect.right() {
                    let c = if (row + col) % 2 == 0 { egui::Color32::from_gray(150) } else { egui::Color32::from_gray(105) };
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(xx, yy), egui::pos2((xx + cell).min(comp_rect.right()), (yy + cell).min(comp_rect.bottom()))),
                        0.0, c,
                    );
                    xx += cell;
                    col += 1;
                }
                yy += cell;
                row += 1;
            }
        }
        if let Some(tex) = &self.texture {
            painter.image(
                tex.id(),
                comp_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        painter.rect_stroke(comp_rect, 0.0, egui::Stroke::new(1.0_f32, egui::Color32::from_gray(90)));
        if self.show_grid {
            let step = 100.0f32 * scale;
            if step > 6.0 {
                let mut x = comp_rect.left();
                while x <= comp_rect.right() {
                    painter.line_segment(
                        [egui::pos2(x, comp_rect.top()), egui::pos2(x, comp_rect.bottom())],
                        egui::Stroke::new(0.5_f32, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
                    );
                    x += step;
                }
                let mut y = comp_rect.top();
                while y <= comp_rect.bottom() {
                    painter.line_segment(
                        [egui::pos2(comp_rect.left(), y), egui::pos2(comp_rect.right(), y)],
                        egui::Stroke::new(0.5_f32, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
                    );
                    y += step;
                }
            }
        }
        if self.show_safe {
            for frac in [0.05f32, 0.10] {
                let inset = egui::vec2(comp_rect.width() * frac, comp_rect.height() * frac);
                painter.rect_stroke(
                    comp_rect.shrink2(inset),
                    0.0,
                    egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(255, 220, 80, 160)),
                );
            }
        }

        let project = self.editor.project.clone();
        let mut handle_pos: Option<egui::Pos2> = None;
        // Viewer control points: mask path vertices, corner pin and
        // mesh warp grid points of the selected layer.
        let mut control_screen: Vec<(ControlTarget, egui::Pos2)> = Vec::new();
        if let Some(layer_id) = self.selected_layer {
            if let Some(layer) = comp.layer(layer_id) {
                if let Some(corners) = projected_corners(&project, comp, layer, self.playhead) {
                    let pts: Vec<egui::Pos2> = corners.iter().map(|c| to_screen(*c)).collect();
                    for i in 0..4 {
                        painter.line_segment(
                            [pts[i], pts[(i + 1) % 4]],
                            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(80, 180, 255)),
                        );
                    }
                    handle_pos = Some(pts[2]);
                    painter.rect_filled(
                        egui::Rect::from_center_size(pts[2], egui::vec2(9.0, 9.0)),
                        0.0,
                        egui::Color32::from_rgb(80, 180, 255),
                    );
                    let anchor_world = comp
                        .world_matrix(layer_id, self.playhead)
                        .transform_point(layer.transform.anchor_at(self.playhead));
                    let cam = comp.camera_basis(self.playhead);
                    let (ax, ay, _) = cam.project_world(anchor_world, comp.width as f64, comp.height as f64);
                    let ap = to_screen((ax, ay));
                    painter.circle_stroke(ap, 6.0, egui::Stroke::new(1.5_f32, egui::Color32::YELLOW));
                }
                // Control points in layer-local coordinates.
                let world = comp.world_matrix(layer_id, self.playhead);
                let cam = comp.camera_basis(self.playhead);
                let local_to_screen = |lx: f64, ly: f64| {
                    let wp = world.transform_point(Vec3::new(lx, ly, 0.0));
                    let (cx, cy, _) =
                        cam.project_world(wp, comp.width as f64, comp.height as f64);
                    to_screen((cx, cy))
                };
                let (src_w, src_h) =
                    kasane_render::renderer::source_size(&project, layer).unwrap_or((0.0, 0.0));
                // Mask path vertices.
                for mask in &layer.masks {
                    if !mask.enabled {
                        continue;
                    }
                    if let MaskShape::Path { points, closed } = &mask.shape {
                        let pts: Vec<egui::Pos2> =
                            points.iter().map(|(p, _, _)| local_to_screen(p[0], p[1])).collect();
                        let stroke = egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(255, 210, 60));
                        for i in 0..pts.len().saturating_sub(1) {
                            painter.line_segment([pts[i], pts[i + 1]], stroke);
                        }
                        if *closed && pts.len() > 2 {
                            painter.line_segment([*pts.last().unwrap(), pts[0]], stroke);
                        }
                        for (i, pos) in pts.iter().enumerate() {
                            painter.rect_filled(
                                egui::Rect::from_center_size(*pos, egui::vec2(8.0, 8.0)),
                                0.0,
                                egui::Color32::from_rgb(255, 210, 60),
                            );
                            control_screen.push((
                                ControlTarget::MaskVertex { layer: layer_id, mask: mask.id, index: i },
                                *pos,
                            ));
                        }
                    }
                }
                // v0.8: evaluated mask outline (keyframe
                // interpolation), onion skin and roto strokes.
                for mask in &layer.masks {
                    if !mask.enabled {
                        continue;
                    }
                    if !mask.keyframes.is_empty() {
                        let ev = mask.eval_at(self.playhead);
                        let pts: Vec<egui::Pos2> =
                            ev.polygon.iter().map(|(x, y)| local_to_screen(*x, *y)).collect();
                        let stroke = egui::Stroke::new(1.4_f32, egui::Color32::from_rgb(80, 220, 255));
                        for i in 0..pts.len() {
                            painter.line_segment([pts[i], pts[(i + 1) % pts.len()]], stroke);
                        }
                    }
                    if self.onion_skin {
                        for dt in -self.onion_range..=self.onion_range {
                            if dt == 0 { continue; }
                            let ev = mask.eval_at(self.playhead + dt as f64);
                            let pts: Vec<egui::Pos2> =
                                ev.polygon.iter().map(|(x, y)| local_to_screen(*x, *y)).collect();
                            let fade = 1.0 - (dt.abs() as f32) / (self.onion_range as f32 + 1.0);
                            let col = if dt < 0 {
                                egui::Color32::from_rgba_unmultiplied(255, 90, 90, (160.0 * fade) as u8)
                            } else {
                                egui::Color32::from_rgba_unmultiplied(90, 255, 140, (160.0 * fade) as u8)
                            };
                            let stroke = egui::Stroke::new(1.0_f32, col);
                            for i in 0..pts.len() {
                                painter.line_segment([pts[i], pts[(i + 1) % pts.len()]], stroke);
                            }
                        }
                    }
                }
                if layer.roto.enabled || self.tool == Tool::RotoBrush {
                    let draw_stroke = |pts_local: &[[f64; 2]], radius: f64, erase: bool, alpha: u8| {
                        let col = if erase {
                            egui::Color32::from_rgba_unmultiplied(255, 80, 80, alpha)
                        } else {
                            egui::Color32::from_rgba_unmultiplied(255, 170, 60, alpha)
                        };
                        let pts: Vec<egui::Pos2> =
                            pts_local.iter().map(|p| local_to_screen(p[0], p[1])).collect();
                        let w = (radius as f32 * scale).max(1.0);
                        for i in 0..pts.len().saturating_sub(1) {
                            painter.line_segment([pts[i], pts[i + 1]], egui::Stroke::new(w, col.gamma_multiply(0.35)));
                        }
                        for pos in &pts {
                            painter.circle_filled(*pos, 2.0, col);
                        }
                    };
                    if self.onion_skin {
                        for dt in [-self.onion_range, self.onion_range] {
                            for st in layer.roto.strokes_at(self.playhead + dt as f64) {
                                draw_stroke(&st.points, st.radius, st.erase, 70);
                            }
                        }
                    }
                    for st in layer.roto.strokes_at(self.playhead) {
                        draw_stroke(&st.points, st.radius, st.erase, 200);
                    }
                    if let Some(pts) = &self.roto_painting {
                        draw_stroke(pts, self.roto_brush_radius, self.roto_brush_erase, 255);
                    }
                }
                // Corner pin / mesh warp control points (param offsets
                // from the base grid positions).
                for effect in &layer.effects {
                    if !effect.enabled {
                        continue;
                    }
                    let (bases, color): (Vec<(f64, f64)>, egui::Color32) = match effect.kind {
                        EffectKind::CornerPin => (
                            vec![(0.0, 0.0), (src_w, 0.0), (src_w, src_h), (0.0, src_h)],
                            egui::Color32::from_rgb(80, 220, 255),
                        ),
                        EffectKind::MeshWarp => (
                            (0..3)
                                .flat_map(|row| {
                                    (0..3).map(move |col| {
                                        (src_w * col as f64 / 2.0, src_h * row as f64 / 2.0)
                                    })
                                })
                                .collect(),
                            egui::Color32::from_rgb(255, 120, 220),
                        ),
                        _ => continue,
                    };
                    let pts: Vec<egui::Pos2> = bases
                        .iter()
                        .enumerate()
                        .map(|(i, (bx, by))| {
                            local_to_screen(
                                bx + effect.param_at(i * 2, self.playhead),
                                by + effect.param_at(i * 2 + 1, self.playhead),
                            )
                        })
                        .collect();
                    let stroke = egui::Stroke::new(1.0_f32, color.gamma_multiply(0.7));
                    if effect.kind == EffectKind::CornerPin {
                        for i in 0..4 {
                            painter.line_segment([pts[i], pts[(i + 1) % 4]], stroke);
                        }
                    } else {
                        for row in 0..3 {
                            for col in 0..2 {
                                painter.line_segment(
                                    [pts[row * 3 + col], pts[row * 3 + col + 1]],
                                    stroke,
                                );
                                painter.line_segment(
                                    [pts[col * 3 + row], pts[(col + 1) * 3 + row]],
                                    stroke,
                                );
                            }
                        }
                    }
                    for (i, pos) in pts.iter().enumerate() {
                        painter.circle_filled(*pos, 5.0, color);
                        painter.circle_stroke(*pos, 5.0, egui::Stroke::new(1.0_f32, egui::Color32::WHITE));
                        control_screen.push((
                            ControlTarget::EffectPoint { layer: layer_id, effect: effect.id, point: i },
                            *pos,
                        ));
                    }
                }
                // v0.9: cloth wireframe + pins.
                for effect in &layer.effects {
                    if !effect.enabled || effect.kind != EffectKind::Cloth {
                        continue;
                    }
                    if self.show_cloth_wire && src_w > 1.0 && src_h > 1.0 {
                        let comp_fps = self
                            .editor
                            .project
                            .active_comp
                            .and_then(|id| self.editor.project.comp(id))
                            .map(|c| c.fps)
                            .unwrap_or(30.0);
                        let (cols, rows, pts) = kasane_render::cloth::cloth_mesh_points_ctx(
                            effect,
                            src_w as u32,
                            src_h as u32,
                            self.playhead,
                            kasane_render::cloth::ClothContext {
                                fps: comp_fps,
                                phase_frames: 0.0,
                            },
                        );
                        let screen: Vec<egui::Pos2> =
                            pts.iter().map(|(x, y)| local_to_screen(*x, *y)).collect();
                        let stroke = egui::Stroke::new(
                            0.8_f32,
                            egui::Color32::from_rgba_unmultiplied(120, 230, 255, 150),
                        );
                        if cols > 1 && rows > 1 && screen.len() == cols * rows {
                            for r in 0..rows {
                                for c in 0..cols - 1 {
                                    painter.line_segment(
                                        [screen[r * cols + c], screen[r * cols + c + 1]],
                                        stroke,
                                    );
                                }
                            }
                            for r in 0..rows - 1 {
                                for c in 0..cols {
                                    painter.line_segment(
                                        [screen[r * cols + c], screen[(r + 1) * cols + c]],
                                        stroke,
                                    );
                                }
                            }
                        }
                    }
                    // Pins: mode edge pins + arbitrary pins.
                    let pin_mode = effect.param_at(8, self.playhead).round() as i64;
                    let mut pin_pts: Vec<(f64, f64)> = Vec::new();
                    match pin_mode {
                        1 => pin_pts.extend((0..=8).map(|i| (src_w * i as f64 / 8.0, 0.0))),
                        2 => pin_pts.extend((0..=8).map(|i| (0.0, src_h * i as f64 / 8.0))),
                        3 => pin_pts.extend((0..=8).map(|i| (src_w, src_h * i as f64 / 8.0))),
                        4 => pin_pts.extend((0..=8).map(|i| (src_w * i as f64 / 8.0, src_h))),
                        5 => pin_pts.extend([(0.0, 0.0), (src_w, 0.0), (src_w, src_h), (0.0, src_h)]),
                        _ => {}
                    }
                    for pin in &effect.cloth_pins {
                        pin_pts.push((pin[0] * src_w, pin[1] * src_h));
                    }
                    for (x, y) in pin_pts {
                        let pos = local_to_screen(x, y);
                        painter.circle_filled(pos, 5.0, egui::Color32::from_rgb(255, 90, 90));
                        painter.circle_stroke(pos, 5.0, egui::Stroke::new(1.2_f32, egui::Color32::WHITE));
                    }
                }
            }
        }

        let pointer = response.interact_pointer_pos();
        // Click tools.
        if response.clicked() {
            if let Some(pos) = pointer {
                let comp_pos = (
                    ((pos.x - origin.x) / scale) as f64,
                    ((pos.y - origin.y) / scale) as f64,
                );
                if self.cloth_pin_mode {
                    if let Some(layer_id) = self.selected_layer {
                        let local = comp_to_layer_local(comp, layer_id, self.playhead, comp_pos);
                        let (sw, sh) = comp.layer(layer_id)
                            .and_then(|l| kasane_render::renderer::source_size(&self.editor.project, l))
                            .unwrap_or((0.0, 0.0));
                        if sw > 1.0 && sh > 1.0 {
                            let pin = [
                                (local[0] / sw).clamp(0.0, 1.0),
                                (local[1] / sh).clamp(0.0, 1.0),
                            ];
                            let mut added = false;
                            self.edit_layer(layer_id, |l| {
                                if let Some(e) = l.effects.iter_mut()
                                    .find(|e| e.enabled && e.kind == EffectKind::Cloth)
                                {
                                    e.cloth_pins.push(pin);
                                    added = true;
                                }
                            });
                            self.status = if added {
                                format!("布ピン追加: ({:.2}, {:.2})", pin[0], pin[1])
                            } else {
                                "布エフェクトがありません（先にエフェクト「布シミュレーション」を追加）".into()
                            };
                        }
                    } else {
                        self.status = "布ピン: 先にレイヤーを選択してください".into();
                    }
                } else if let Some((lid, eid)) = self.eyedropper.take() {
                    if let Some(frame) = &self.last_frame {
                        let fx = (comp_pos.0 * self.preview_scale).round() as i64;
                        let fy = (comp_pos.1 * self.preview_scale).round() as i64;
                        if fx >= 0 && fy >= 0 && fx < frame.width as i64 && fy < frame.height as i64 {
                            let px = frame.pixel(fx as u32, fy as u32);
                            self.edit_layer(lid, |l| {
                                if let Some(e) = l.effects.iter_mut().find(|e| e.id == eid) {
                                    for (i, v) in px.iter().take(3).enumerate() {
                                        if let Some(param) = e.params.get_mut(i) {
                                            param.prop.value = *v as f64;
                                            param.prop.animated = false;
                                        }
                                    }
                                }
                            });
                            self.status = format!("キー色を取得: R{:.2} G{:.2} B{:.2}", px[0], px[1], px[2]);
                        }
                    }
                } else { match self.tool {
                    Tool::Zoom => {
                        let alt = ui.input(|i| i.modifiers.alt);
                        self.view_zoom = (self.view_zoom * if alt { 0.8 } else { 1.25 }).clamp(0.1, 8.0);
                    }
                    Tool::Text | Tool::Shape => {
                        self.add_simple_layer(if self.tool == Tool::Text { "text" } else { "shape" });
                        if let Some(id) = self.selected_layer {
                            let t = self.playhead;
                            if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                                if let Some(l) = c.layer_mut(id) {
                                    l.transform.position[0].set_value_at(t, comp_pos.0);
                                    l.transform.position[1].set_value_at(t, comp_pos.1);
                                }
                            }
                            self.mark_dirty();
                        }
                        self.tool = Tool::Select;
                    }
                    Tool::Pen => {
                        if let Some(id) = self.selected_layer {
                            self.add_mask(id, "path");
                            self.status = "ベジェマスクを追加しました（頂点はコンポビューでドラッグ編集できます）".into();
                        } else {
                            self.status = "マスクを追加するレイヤーを選択してください".into();
                        }
                    }
                    _ => {}
                } }
            }
        }
        if response.drag_started() {
            self.editor.begin_transaction();
            self.drag_mode = DragMode::None;
            if let Some(pos) = pointer {
                if response.dragged_by(egui::PointerButton::Middle) || self.tool == Tool::Hand {
                    self.drag_mode = DragMode::ViewPan;
                } else if self.tool == Tool::Camera {
                    self.drag_mode = DragMode::CameraPan;
                } else if self.tool == Tool::RotoBrush {
                    if let Some(layer_id) = self.selected_layer {
                        let comp_pos = (
                            ((pos.x - origin.x) / scale) as f64,
                            ((pos.y - origin.y) / scale) as f64,
                        );
                        let local = comp_to_layer_local(comp, layer_id, self.playhead, comp_pos);
                        self.drag_mode = DragMode::RotoPaint;
                        self.drag_layer = Some(layer_id);
                        self.roto_painting = Some(vec![local]);
                    } else {
                        self.status = "ロトブラシ: 先にレイヤーを選択してください".into();
                    }
                } else if self.tool == Tool::Select {
                    let locked = self
                        .selected_layer
                        .and_then(|id| comp.layer(id))
                        .map(|l| l.locked)
                        .unwrap_or(false);
                    if !locked {
                        let mut best: Option<(ControlTarget, f32)> = None;
                        for (target, cpos) in &control_screen {
                            let dist = pos.distance(*cpos);
                            if dist < 12.0 && best.map(|(_, d)| dist < d).unwrap_or(true) {
                                best = Some((*target, dist));
                            }
                        }
                        if let Some((target, _)) = best {
                            self.drag_mode = DragMode::ControlPoint;
                            self.control_drag = Some(target);
                            self.drag_layer = self.selected_layer;
                        }
                    }
                    if self.drag_mode == DragMode::None {
                    if let (Some(hp), Some(layer_id)) = (handle_pos, self.selected_layer) {
                        if pos.distance(hp) < 12.0 {
                            self.drag_mode = DragMode::Scale;
                            self.drag_layer = Some(layer_id);
                        }
                    }
                    if self.drag_mode == DragMode::None {
                        let comp_pos = (
                            ((pos.x - origin.x) / scale) as f64,
                            ((pos.y - origin.y) / scale) as f64,
                        );
                        let mut hit: Option<Id> = None;
                        for layer in &comp.layers {
                            if !layer.kind.is_visual() || !layer.active_at(self.playhead) {
                                continue;
                            }
                            if let Some(corners) = projected_corners(&project, comp, layer, self.playhead) {
                                if point_in_quad(comp_pos, &corners) {
                                    hit = Some(layer.id);
                                    break;
                                }
                            }
                        }
                        if let Some(id) = hit {
                            self.selected_layer = Some(id);
                            self.drag_layer = Some(id);
                            let locked = comp.layer(id).map(|l| l.locked).unwrap_or(false);
                            if !locked {
                                self.drag_mode = DragMode::Move;
                            }
                        } else {
                            self.selected_layer = None;
                        }
                    }
                    }
                }
            }
        }
        if response.dragged() {
            let delta = response.drag_delta();
            let comp_delta = egui::vec2(delta.x / scale, delta.y / scale);
            match self.drag_mode {
                DragMode::ViewPan => {
                    self.view_pan += delta;
                }
                DragMode::CameraPan => {
                    self.move_camera(comp_delta, 0.0);
                }
                DragMode::Move => {
                    if let Some(layer_id) = self.drag_layer {
                        let t = self.playhead;
                        if let Some(comp_mut) = self.editor.project.comp_mut(self.comp_id) {
                            if let Some(layer) = comp_mut.layer_mut(layer_id) {
                                for (axis, d) in [(0usize, comp_delta.x), (1usize, comp_delta.y)] {
                                    let cur = layer.transform.position[axis].eval(t);
                                    layer.transform.position[axis].set_value_at(t, cur + d as f64);
                                }
                            }
                        }
                        self.dirty = true;
                    }
                }
                DragMode::Scale => {
                    if let Some(layer_id) = self.drag_layer {
                        let t = self.playhead;
                        if let Some(comp_mut) = self.editor.project.comp_mut(self.comp_id) {
                            if let Some(layer) = comp_mut.layer_mut(layer_id) {
                                let factor = 1.0 + (comp_delta.x as f64) / 200.0;
                                let axes = if matches!(layer.kind, LayerKind::Model { .. }) { 3 } else { 2 };
                                for axis in 0..axes {
                                    let cur = layer.transform.scale[axis].eval(t);
                                    layer.transform.scale[axis].set_value_at(t, (cur * factor).max(1.0));
                                }
                            }
                        }
                        self.dirty = true;
                    }
                }
                DragMode::ControlPoint => {
                    if let Some(target) = self.control_drag {
                        let layer_id = match target {
                            ControlTarget::MaskVertex { layer, .. } => layer,
                            ControlTarget::EffectPoint { layer, .. } => layer,
                        };
                        // Comp-space delta -> layer-local delta via
                        // the inverse of the world basis (exact for
                        // 2D layers, close enough under a camera).
                        let world = comp.world_matrix(layer_id, self.playhead);
                        let bx = world.basis_x();
                        let by = world.basis_y();
                        let det = bx.x * by.y - by.x * bx.y;
                        let (dx, dy) = (comp_delta.x as f64, comp_delta.y as f64);
                        let (lx, ly) = if det.abs() > 1e-9 {
                            (
                                (by.y * dx - by.x * dy) / det,
                                (-bx.y * dx + bx.x * dy) / det,
                            )
                        } else {
                            (dx, dy)
                        };
                        let t = self.playhead;
                        if let Some(comp_mut) = self.editor.project.comp_mut(self.comp_id) {
                            if let Some(layer) = comp_mut.layer_mut(layer_id) {
                                match target {
                                    ControlTarget::MaskVertex { mask, index, .. } => {
                                        if let Some(m) =
                                            layer.masks.iter_mut().find(|m| m.id == mask)
                                        {
                                            if let MaskShape::Path { points, .. } = &mut m.shape {
                                                if let Some(pt) = points.get_mut(index) {
                                                    pt.0[0] += lx;
                                                    pt.0[1] += ly;
                                                }
                                            }
                                        }
                                    }
                                    ControlTarget::EffectPoint { effect, point, .. } => {
                                        if let Some(e) =
                                            layer.effects.iter_mut().find(|e| e.id == effect)
                                        {
                                            for (axis, d) in [(0usize, lx), (1usize, ly)] {
                                                if let Some(param) =
                                                    e.params.get_mut(point * 2 + axis)
                                                {
                                                    let cur = param.prop.eval(t);
                                                    param.prop.set_value_at(t, cur + d);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        self.dirty = true;
                    }
                }
                DragMode::RotoPaint => {
                    if let (Some(layer_id), Some(pos)) = (self.drag_layer, pointer) {
                        let comp_pos = (
                            ((pos.x - origin.x) / scale) as f64,
                            ((pos.y - origin.y) / scale) as f64,
                        );
                        let local = comp_to_layer_local(comp, layer_id, self.playhead, comp_pos);
                        if let Some(pts) = &mut self.roto_painting {
                            let far = pts.last().map(|p| {
                                (p[0] - local[0]).hypot(p[1] - local[1]) > 2.0
                            }).unwrap_or(true);
                            if far {
                                pts.push(local);
                            }
                        }
                    }
                }
                DragMode::None => {}
            }
        }
        if response.drag_stopped() {
            if self.drag_mode == DragMode::RotoPaint {
                if let (Some(layer_id), Some(pts)) = (self.drag_layer, self.roto_painting.take()) {
                    if !pts.is_empty() {
                        let frame = self.playhead.round();
                        let radius = self.roto_brush_radius;
                        let erase = self.roto_brush_erase;
                        if let Some(comp_mut) = self.editor.project.comp_mut(self.comp_id) {
                            if let Some(layer) = comp_mut.layer_mut(layer_id) {
                                layer.roto.enabled = true;
                                layer.roto.strokes.push(kasane_core::RotoStroke {
                                    frame,
                                    points: pts,
                                    radius,
                                    erase,
                                    feather: radius * 0.25,
                                });
                            }
                        }
                        self.status = format!("ロトストロークを追加（{frame:.0}f）");
                    }
                }
            }
            self.editor.end_transaction();
            let edited = matches!(
                self.drag_mode,
                DragMode::Move | DragMode::Scale | DragMode::ControlPoint | DragMode::CameraPan | DragMode::RotoPaint
            );
            self.drag_mode = DragMode::None;
            self.drag_layer = None;
            self.control_drag = None;
            if edited {
                self.mark_dirty();
            }
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.1 {
                if self.tool == Tool::Camera {
                    self.checkpoint();
                    self.move_camera(egui::Vec2::ZERO, -scroll as f64 * 2.0);
                    self.mark_dirty();
                } else {
                    self.view_zoom = (self.view_zoom * (1.0 + scroll / 400.0)).clamp(0.1, 8.0);
                }
            }
        }
    }

    /// Editor 3D view (AE front/top/left/right/custom): layers as
    /// translucent planes with wireframes, axis gizmos, camera
    /// frustum and a floor grid. Projection math is the same
    /// CameraBasis the renderer uses.
    fn view_3d(&mut self, ui: &mut egui::Ui, comp: &Composition) {
        let avail = ui.available_size();
        let (rect, response) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(26, 26, 26));

        let center = Vec3::new(comp.width as f64 / 2.0, comp.height as f64 / 2.0, 0.0);
        let dist = self.orbit_dist.max(400.0);
        let basis = match self.view_mode {
            ViewMode::Front => CameraBasis::look_at(
                center.add(Vec3::new(0.0, 0.0, -dist)), center, 0.0, dist,
            ),
            ViewMode::Top => CameraBasis {
                position: center.add(Vec3::new(0.0, -dist, 0.0)),
                right: Vec3::new(1.0, 0.0, 0.0),
                up: Vec3::new(0.0, 0.0, -1.0),
                forward: Vec3::new(0.0, 1.0, 0.0),
                zoom: dist,
            },
            ViewMode::Left => CameraBasis {
                position: center.add(Vec3::new(-dist, 0.0, 0.0)),
                right: Vec3::new(0.0, 0.0, 1.0),
                up: Vec3::new(0.0, -1.0, 0.0),
                forward: Vec3::new(1.0, 0.0, 0.0),
                zoom: dist,
            },
            ViewMode::Right => CameraBasis {
                position: center.add(Vec3::new(dist, 0.0, 0.0)),
                right: Vec3::new(0.0, 0.0, -1.0),
                up: Vec3::new(0.0, -1.0, 0.0),
                forward: Vec3::new(-1.0, 0.0, 0.0),
                zoom: dist,
            },
            _ => {
                let yaw = self.orbit_yaw.to_radians();
                let pitch = self.orbit_pitch.to_radians();
                let pos = center.add(Vec3::new(
                    dist * yaw.sin() * pitch.cos(),
                    -dist * pitch.sin(),
                    -dist * yaw.cos() * pitch.cos(),
                ));
                CameraBasis::look_at(pos, center, 0.0, dist)
            }
        };
        let fit = (rect.width() / comp.width as f32).min(rect.height() / comp.height as f32) * 0.92;
        let to_screen = |p: Vec3| -> Option<egui::Pos2> {
            let cam = basis.to_camera(p);
            if cam.z < 10.0 {
                return None;
            }
            let (sx, sy) = basis.project(cam, comp.width as f64, comp.height as f64);
            Some(egui::pos2(
                rect.center().x + (sx as f32 - comp.width as f32 / 2.0) * fit,
                rect.center().y + (sy as f32 - comp.height as f32 / 2.0) * fit,
            ))
        };
        let line3d = |a: Vec3, b: Vec3, stroke: egui::Stroke| {
            if let (Some(pa), Some(pb)) = (to_screen(a), to_screen(b)) {
                painter.line_segment([pa, pb], stroke);
            }
        };

        // Floor grid (XZ plane at comp bottom) + comp frame at z=0.
        let grid_col = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 36);
        let mut gx = -1000.0;
        while gx <= comp.width as f64 + 1000.0 {
            line3d(
                Vec3::new(gx, comp.height as f64, -1000.0),
                Vec3::new(gx, comp.height as f64, 2000.0),
                egui::Stroke::new(0.5_f32, grid_col),
            );
            gx += 250.0;
        }
        let mut gz = -1000.0;
        while gz <= 2000.0 {
            line3d(
                Vec3::new(-1000.0, comp.height as f64, gz),
                Vec3::new(comp.width as f64 + 1000.0, comp.height as f64, gz),
                egui::Stroke::new(0.5_f32, grid_col),
            );
            gz += 250.0;
        }
        let frame_corners = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(comp.width as f64, 0.0, 0.0),
            Vec3::new(comp.width as f64, comp.height as f64, 0.0),
            Vec3::new(0.0, comp.height as f64, 0.0),
        ];
        for i in 0..4 {
            line3d(frame_corners[i], frame_corners[(i + 1) % 4],
                egui::Stroke::new(1.0_f32, egui::Color32::from_gray(120)));
        }

        // Layers far-to-near.
        let project = self.editor.project.clone();
        let family: HashSet<Id> = {
            let mut set = HashSet::new();
            if let Some(sel) = self.selected_layer {
                set.insert(sel);
                let mut cur = comp.layer(sel).and_then(|l| l.parent);
                while let Some(pid) = cur {
                    set.insert(pid);
                    cur = comp.layer(pid).and_then(|l| l.parent);
                }
                for l in &comp.layers {
                    if l.parent == Some(sel) { set.insert(l.id); }
                }
            }
            set
        };
        let mut layers: Vec<&Layer> = comp.layers.iter().filter(|l| match self.view_filter {
            0 => l.active_at(self.playhead) || matches!(l.kind, LayerKind::Camera | LayerKind::Null),
            1 => family.contains(&l.id) || matches!(l.kind, LayerKind::Camera),
            _ => true,
        }).collect();
        layers.sort_by(|a, b| {
            let da = basis.to_camera(comp.world_matrix(a.id, self.playhead).origin()).z;
            let db = basis.to_camera(comp.world_matrix(b.id, self.playhead).origin()).z;
            db.partial_cmp(&da).unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut hit_quads: Vec<(Id, [(f64, f64); 4])> = Vec::new();
        let mut axis_ends: Vec<(usize, egui::Pos2, egui::Pos2)> = Vec::new();
        for layer in layers {
            let world = comp.world_matrix(layer.id, self.playhead);
            let origin = world.origin();
            let selected = self.selected_layer == Some(layer.id);
            let is_gizmo = matches!(layer.kind, LayerKind::Null | LayerKind::Camera | LayerKind::Light { .. });
            if layer.kind.is_visual() {
                let (w, h) = kasane_render::renderer::source_size(&project, layer)
                    .unwrap_or((300.0, 200.0));
                if matches!(layer.kind, LayerKind::Model { .. }) {
                    // Bounding box (600px normalised cube approx).
                    let half = NORMALIZED_SIZE / 2.0;
                    let mut box_pts: Vec<Option<egui::Pos2>> = Vec::new();
                    for (x, y, z) in [
                        (-half,-half,-half),(half,-half,-half),(half,half,-half),(-half,half,-half),
                        (-half,-half,half),(half,-half,half),(half,half,half),(-half,half,half),
                    ] {
                        box_pts.push(to_screen(world.transform_point(Vec3::new(x, y, z))));
                    }
                    let edge_col = if selected {
                        egui::Color32::from_rgb(255, 210, 60)
                    } else {
                        egui::Color32::from_rgb(90, 200, 220)
                    };
                    for (a, b) in [(0,1),(1,2),(2,3),(3,0),(4,5),(5,6),(6,7),(7,4),(0,4),(1,5),(2,6),(3,7)] {
                        if let (Some(pa), Some(pb)) = (box_pts[a], box_pts[b]) {
                            painter.line_segment([pa, pb],
                                egui::Stroke::new(if selected { 1.8_f32 } else { 1.0_f32 }, edge_col));
                        }
                    }
                    // Front face as hit quad + label.
                    if let (Some(p0), Some(p1), Some(p2), Some(p3)) =
                        (box_pts[0], box_pts[1], box_pts[2], box_pts[3])
                    {
                        hit_quads.push((layer.id, [
                            (p0.x as f64, p0.y as f64), (p1.x as f64, p1.y as f64),
                            (p2.x as f64, p2.y as f64), (p3.x as f64, p3.y as f64),
                        ]));
                        painter.text(
                            egui::pos2((p0.x + p2.x) / 2.0, (p0.y + p2.y) / 2.0),
                            egui::Align2::CENTER_CENTER,
                            format!("{} (3Dモデル)", layer.name),
                            egui::FontId::proportional(11.0),
                            if selected { egui::Color32::from_rgb(255, 220, 120) }
                            else { egui::Color32::from_gray(220) },
                        );
                    }
                } else {
                // Extruded logo: draw the solid box (front bevel
                // plane to back plane) behind the front quad.
                if layer.extrusion.enabled {
                    let t = self.playhead;
                    let depth = layer.extrusion.depth.eval(t).clamp(0.0, 4000.0);
                    let bevel = layer.extrusion.bevel.eval(t).clamp(0.0, 400.0);
                    let box_corners = [
                        (0.0, 0.0, -bevel), (w, 0.0, -bevel), (w, h, -bevel), (0.0, h, -bevel),
                        (0.0, 0.0, depth), (w, 0.0, depth), (w, h, depth), (0.0, h, depth),
                    ];
                    let bpts: Vec<Option<egui::Pos2>> = box_corners
                        .iter()
                        .map(|(x, y, z)| to_screen(world.transform_point(Vec3::new(*x, *y, *z))))
                        .collect();
                    let edge_col = if selected {
                        egui::Color32::from_rgb(255, 210, 60)
                    } else {
                        egui::Color32::from_rgb(255, 170, 60)
                    };
                    for (a, b) in [(0,1),(1,2),(2,3),(3,0),(4,5),(5,6),(6,7),(7,4),(0,4),(1,5),(2,6),(3,7)] {
                        if let (Some(pa), Some(pb)) = (bpts[a], bpts[b]) {
                            painter.line_segment([pa, pb],
                                egui::Stroke::new(if selected { 1.8_f32 } else { 1.0_f32 }, edge_col));
                        }
                    }
                }
                let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
                let pts: Vec<Option<egui::Pos2>> = corners
                    .iter()
                    .map(|(x, y)| to_screen(world.transform_point(Vec3::new(*x, *y, 0.0))))
                    .collect();
                if pts.iter().all(|p| p.is_some()) {
                    let pts: Vec<egui::Pos2> = pts.into_iter().map(|p| p.unwrap()).collect();
                    let fill = match &layer.kind {
                        LayerKind::Text(_) => egui::Color32::from_rgba_unmultiplied(150, 100, 220, 70),
                        LayerKind::Shape(_) => egui::Color32::from_rgba_unmultiplied(230, 80, 130, 70),
                        LayerKind::Video { .. } => egui::Color32::from_rgba_unmultiplied(70, 160, 90, 70),
                        _ => egui::Color32::from_rgba_unmultiplied(70, 130, 210, 70),
                    };
                    let fill = if layer.visible { fill } else { egui::Color32::from_rgba_unmultiplied(120, 120, 120, 35) };
                    painter.add(egui::Shape::convex_polygon(pts.clone(), fill, egui::Stroke::NONE));
                    let edge_col = if selected {
                        egui::Color32::from_rgb(255, 210, 60)
                    } else if layer.is_3d {
                        egui::Color32::from_rgb(200, 200, 200)
                    } else {
                        egui::Color32::from_gray(130)
                    };
                    for i in 0..4 {
                        painter.line_segment(
                            [pts[i], pts[(i + 1) % 4]],
                            egui::Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, edge_col),
                        );
                    }
                    hit_quads.push((layer.id, [
                        (pts[0].x as f64, pts[0].y as f64),
                        (pts[1].x as f64, pts[1].y as f64),
                        (pts[2].x as f64, pts[2].y as f64),
                        (pts[3].x as f64, pts[3].y as f64),
                    ]));
                    let centroid = egui::pos2(
                        pts.iter().map(|p| p.x).sum::<f32>() / 4.0,
                        pts.iter().map(|p| p.y).sum::<f32>() / 4.0,
                    );
                    // 3D array copies as wireframe planes so the
                    // depth row is visible while arranging.
                    if layer.repeater.enabled && layer.repeater.mode == RepeaterMode::Array3d {
                        let t = self.playhead;
                        let count = layer.repeater.array_count.eval(t).clamp(0.0, 64.0);
                        let n = count.ceil() as u32;
                        let offset = Vec3::new(
                            layer.repeater.array_offset[0].eval(t),
                            layer.repeater.array_offset[1].eval(t),
                            layer.repeater.array_offset[2].eval(t),
                        );
                        let rot = [
                            layer.repeater.array_rotation[0].eval(t),
                            layer.repeater.array_rotation[1].eval(t),
                            layer.repeater.array_rotation[2].eval(t),
                        ];
                        let scale_step = layer.repeater.array_scale.eval(t).clamp(0.01, 4.0);
                        let anchor = layer.transform.anchor_at(t);
                        for i in 1..n {
                            let k = i as f64;
                            let sc = scale_step.powf(k);
                            let m = world
                                .mul(Mat4::translation(offset.scale(k)))
                                .mul(Mat4::translation(anchor))
                                .mul(Mat4::rotation_z(rot[2] * k))
                                .mul(Mat4::rotation_y(rot[1] * k))
                                .mul(Mat4::rotation_x(rot[0] * k))
                                .mul(Mat4::scaling(Vec3::new(sc, sc, 1.0)))
                                .mul(Mat4::translation(anchor.scale(-1.0)));
                            let cpts: Vec<Option<egui::Pos2>> = corners
                                .iter()
                                .map(|(x, y)| to_screen(m.transform_point(Vec3::new(*x, *y, 0.0))))
                                .collect();
                            if cpts.iter().all(|p| p.is_some()) {
                                let cpts: Vec<egui::Pos2> =
                                    cpts.into_iter().map(|p| p.unwrap()).collect();
                                painter.add(egui::Shape::convex_polygon(
                                    cpts.clone(),
                                    egui::Color32::from_rgba_unmultiplied(255, 200, 60, 28),
                                    egui::Stroke::NONE,
                                ));
                                for j in 0..4 {
                                    painter.line_segment(
                                        [cpts[j], cpts[(j + 1) % 4]],
                                        egui::Stroke::new(
                                            1.0_f32,
                                            egui::Color32::from_rgb(255, 200, 60),
                                        ),
                                    );
                                }
                                hit_quads.push((layer.id, [
                                    (cpts[0].x as f64, cpts[0].y as f64),
                                    (cpts[1].x as f64, cpts[1].y as f64),
                                    (cpts[2].x as f64, cpts[2].y as f64),
                                    (cpts[3].x as f64, cpts[3].y as f64),
                                ]));
                            }
                        }
                    }
                    painter.text(
                        centroid,
                        egui::Align2::CENTER_CENTER,
                        format!("{}{}", layer.name, if layer.is_3d { "" } else { " (2D)" }),
                        egui::FontId::proportional(11.0),
                        if selected { egui::Color32::from_rgb(255, 220, 120) } else { egui::Color32::from_gray(220) },
                    );
                }
                }
            }
            // Axis gizmo for selected / null / camera / light.
            if selected || is_gizmo {
                if let Some(o) = to_screen(origin) {
                    let axes = [
                        (world.basis_x().normalize(), egui::Color32::from_rgb(235, 70, 70)),
                        (world.basis_y().normalize(), egui::Color32::from_rgb(90, 210, 90)),
                        (world.basis_z().normalize(), egui::Color32::from_rgb(90, 140, 255)),
                    ];
                    for (axis, (dir, col)) in axes.iter().enumerate() {
                        let end_world = origin.add(dir.scale(170.0));
                        if let Some(e) = to_screen(end_world) {
                            painter.line_segment([o, e], egui::Stroke::new(1.8_f32, *col));
                            painter.circle_filled(e, 4.0, *col);
                            if selected {
                                axis_ends.push((axis, o, e));
                            }
                        }
                    }
                    painter.circle_filled(o, 3.5, egui::Color32::WHITE);
                    let tag = match &layer.kind {
                        LayerKind::Camera => "カメラ",
                        LayerKind::Light { .. } => "ライト",
                        LayerKind::Null => "ヌル",
                        _ => "",
                    };
                    if !tag.is_empty() {
                        painter.text(
                            o + egui::vec2(8.0, -8.0),
                            egui::Align2::LEFT_BOTTOM,
                            format!("{tag} {}", layer.name),
                            egui::FontId::proportional(11.0),
                            egui::Color32::from_gray(225),
                        );
                    }
                    // Camera frustum: lines toward the comp frame.
                    if matches!(layer.kind, LayerKind::Camera) {
                        for corner in frame_corners {
                            line3d(origin, corner,
                                egui::Stroke::new(0.7_f32, egui::Color32::from_rgba_unmultiplied(255, 200, 80, 110)));
                        }
                    }
                }
            }
        }
        painter.text(
            rect.left_top() + egui::vec2(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            format!("{}  ドラッグ: オービット / ホイール: ドリー / 軸ドラッグ: XYZ移動", self.view_mode.label()),
            egui::FontId::proportional(11.0),
            egui::Color32::from_gray(170),
        );

        // Interaction.
        let pointer = response.interact_pointer_pos();
        if response.drag_started() {
            self.editor.begin_transaction();
            self.axis_drag = None;
            self.drag_mode = DragMode::None;
            if let Some(pos) = pointer {
                for (axis, _o, e) in &axis_ends {
                    if pos.distance(*e) < 14.0 {
                        self.axis_drag = Some(*axis);
                        self.drag_layer = self.selected_layer;
                        break;
                    }
                }
                if self.axis_drag.is_none() {
                    // Select topmost (nearest) plane under the cursor.
                    let mut hit = None;
                    for (id, quad) in hit_quads.iter().rev() {
                        if point_in_quad((pos.x as f64, pos.y as f64), quad) {
                            hit = Some(*id);
                            break;
                        }
                    }
                    if let Some(id) = hit {
                        self.selected_layer = Some(id);
                    }
                    self.drag_mode = DragMode::ViewPan; // orbit
                }
            }
        }
        if response.dragged() {
            let delta = response.drag_delta();
            if let (Some(axis), Some(layer_id)) = (self.axis_drag, self.drag_layer) {
                // Project the screen delta onto the axis direction.
                if let Some((_, o, e)) = axis_ends.iter().find(|(a, _, _)| *a == axis) {
                    let axis_screen = (*e - *o).normalized();
                    let along = delta.dot(axis_screen) / fit.max(0.01);
                    let t = self.playhead;
                    if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                        if let Some(l) = c.layer_mut(layer_id) {
                            if !l.locked {
                                let cur = l.transform.position[axis].eval(t);
                                l.transform.position[axis].set_value_at(t, cur + along as f64);
                            }
                        }
                    }
                    self.dirty = true;
                }
            } else if self.drag_mode == DragMode::ViewPan {
                if !matches!(self.view_mode, ViewMode::Custom1 | ViewMode::Custom2 | ViewMode::Custom3) {
                    // Orbiting from an ortho view switches to custom,
                    // seeding yaw/pitch from that view (AE behaviour).
                    match self.view_mode {
                        ViewMode::Top => { self.orbit_yaw = 0.0; self.orbit_pitch = 80.0; }
                        ViewMode::Left => { self.orbit_yaw = -80.0; self.orbit_pitch = 0.0; }
                        ViewMode::Right => { self.orbit_yaw = 80.0; self.orbit_pitch = 0.0; }
                        _ => { self.orbit_yaw = 0.0; self.orbit_pitch = 0.0; }
                    }
                    self.view_mode = ViewMode::Custom1;
                }
                self.orbit_yaw -= delta.x as f64 * 0.35;
                self.orbit_pitch = (self.orbit_pitch + delta.y as f64 * 0.35).clamp(-85.0, 85.0);
            }
        }
        if response.drag_stopped() {
            self.editor.end_transaction();
            self.axis_drag = None;
            self.drag_mode = DragMode::None;
            self.drag_layer = None;
            self.mark_dirty();
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.1 {
                self.orbit_dist = (self.orbit_dist * (1.0 - scroll as f64 / 500.0)).clamp(500.0, 12000.0);
            }
        }
    }

    fn move_camera(&mut self, delta_xy: egui::Vec2, delta_z: f64) {
        let comp_id = self.comp_id;
        let t = self.playhead;
        let Some(comp) = self.editor.project.comp(comp_id).cloned() else {
            return;
        };
        let Some(cam_id) = comp.active_camera().map(|l| l.id) else {
            self.status = "カメラレイヤーがありません（カメラを追加してください）".into();
            return;
        };
        if let Some(comp_mut) = self.editor.project.comp_mut(comp_id) {
            if let Some(layer) = comp_mut.layer_mut(cam_id) {
                for (axis, d) in [
                    (0usize, delta_xy.x as f64),
                    (1, delta_xy.y as f64),
                    (2, delta_z),
                ] {
                    if d.abs() > 0.0 {
                        let cur = layer.transform.position[axis].eval(t);
                        layer.transform.position[axis].set_value_at(t, cur + d);
                    }
                }
                if let Some(cam) = &mut layer.camera {
                    if cam.use_target {
                        for (axis, d) in [(0usize, delta_xy.x as f64), (1, delta_xy.y as f64)] {
                            if d.abs() > 0.0 {
                                let cur = cam.target[axis].eval(t);
                                cam.target[axis].set_value_at(t, cur + d);
                            }
                        }
                    }
                }
            }
        }
        self.dirty = true;
    }
}

pub fn point_in_quad(p: (f64, f64), quad: &[(f64, f64); 4]) -> bool {
    // Same-side test for convex quads (projected rectangles).
    let mut sign = 0.0f64;
    for i in 0..4 {
        let a = quad[i];
        let b = quad[(i + 1) % 4];
        let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        if cross.abs() < 1e-9 {
            continue;
        }
        if sign == 0.0 {
            sign = cross;
        } else if cross * sign < 0.0 {
            return false;
        }
    }
    true
}



/// Comp-space point -> layer-local coordinates via the inverse
/// world basis (exact for 2D layers, approximate under a camera).
fn comp_to_layer_local(comp: &Composition, layer_id: Id, t: f64, comp_pos: (f64, f64)) -> [f64; 2] {
    let world = comp.world_matrix(layer_id, t);
    let origin = world.origin();
    let bx = world.basis_x();
    let by = world.basis_y();
    let det = bx.x * by.y - by.x * bx.y;
    let (dx, dy) = (comp_pos.0 - origin.x, comp_pos.1 - origin.y);
    if det.abs() > 1e-9 {
        [
            (by.y * dx - by.x * dy) / det,
            (-bx.y * dx + bx.x * dy) / det,
        ]
    } else {
        [dx, dy]
    }
}
