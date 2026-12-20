//! Timeline panel + graph editor.

use crate::app::App;
use eframe::egui;
use kasane_core::*;

#[derive(Clone, Copy, PartialEq)]
pub enum TlDrag {
    None,
    Playhead,
    Keyframe {
        layer: Id,
        path: PropPath,
        orig_time: f64,
    },
    LayerBar {
        layer: Id,
        edge: i32,
    }, // -1 in, 0 move, 1 out
    GraphPoint {
        layer: Id,
        path: PropPath,
        orig_time: f64,
    },
    GraphHandle {
        layer: Id,
        path: PropPath,
        kf_time: f64,
        out: bool,
    },
}

enum Row {
    Layer(Id),
    Group(Id, String),
    Channel(Id, PropPath),
}

const ROW_H: f32 = 20.0;
const RULER_H: f32 = 24.0;
const LEFT_W: f32 = 606.0;

impl App {
    fn build_rows(&self, comp: &Composition) -> Vec<Row> {
        let mut rows = Vec::new();
        for layer in &comp.layers {
            if self.workspace.hide_shy && layer.shy {
                continue;
            }
            rows.push(Row::Layer(layer.id));
            if self.expanded_layers.contains(&layer.id) {
                for (group, paths) in layer.channel_groups() {
                    rows.push(Row::Group(layer.id, group.to_string()));
                    if self
                        .expanded_groups
                        .contains(&(layer.id, group.to_string()))
                    {
                        for path in paths {
                            rows.push(Row::Channel(layer.id, path));
                        }
                    }
                }
            }
        }
        rows
    }

    pub fn timeline_panel(&mut self, ctx: &egui::Context) {
        let resp = egui::TopBottomPanel::bottom(format!("timeline-{}", self.workspace_epoch))
            .resizable(true)
            .default_height(self.workspace.timeline_height)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(format!("{:.0}f", self.playhead));
                    ui.label(egui::RichText::new(self.comp().map(|c| c.name).unwrap_or_default()).small().color(egui::Color32::from_gray(190)));
                    if ui
                        .selectable_label(self.show_graph, "グラフエディタ")
                        .clicked()
                    {
                        self.show_graph = !self.show_graph;
                    }
                    if self.show_graph {
                        if ui.selectable_label(!self.graph_speed, "値グラフ").clicked() {
                            self.graph_speed = false;
                        }
                        if ui
                            .selectable_label(self.graph_speed, "速度グラフ")
                            .clicked()
                        {
                            self.graph_speed = true;
                        }
                        if ui.button("ベジェ化").clicked() {
                            self.make_bezier_selected();
                        }
                    }
                    if ui.button("マーカー追加 (M)").clicked() {
                        self.add_marker();
                    }
                    if ui
                        .button("レイヤーマーカー")
                        .on_hover_text("選択レイヤーの現在フレームにマーカー追加")
                        .clicked()
                    {
                        self.add_layer_marker();
                    }
                    let mut hide_shy = self.workspace.hide_shy;
                    if ui
                        .checkbox(&mut hide_shy, "シャイを隠す")
                        .changed()
                    {
                        self.workspace.hide_shy = hide_shy;
                        self.save_workspace_now();
                    }
                    if ui.button("ビート検出").clicked() {
                        self.auto_beat_markers();
                    }
                    if ui.button("キーフレーム追加").clicked() {
                        self.add_keyframe_selected();
                    }
                    ui.label("ズーム");
                    ui.spacing_mut().slider_width = 64.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut self.tl_zoom, 1.0..=40.0)
                                .logarithmic(true)
                                .show_value(false),
                        )
                        .changed()
                    {
                        self.workspace_changed();
                    }
                    if let Some((layer_id, path)) = self.selected_prop {
                        if let Some(comp) = self.comp() {
                            if let Some(layer) = comp.layer(layer_id) {
                                ui.label(format!("選択中: {} / {}", layer.name, path.label()));
                            }
                        }
                    }
                });
                let Some(comp) = self.comp() else { return };
                let rows = self.build_rows(&comp);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        self.timeline_left(ui, &comp, &rows);
                        if self.show_graph {
                            self.graph_canvas(ui, &comp);
                        } else {
                            self.timeline_canvas(ui, &comp, &rows);
                        }
                    });
                });
            });
        let height = resp.response.rect.height();
        if (height - self.workspace.timeline_height).abs() > 0.5 {
            self.workspace.timeline_height = height;
            self.workspace_changed();
        }
    }

    pub fn add_keyframe_selected(&mut self) {
        if let Some((layer_id, path)) = self.selected_prop {
            self.checkpoint();
            let t = self.playhead;
            if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
                if let Some(layer) = comp.layer_mut(layer_id) {
                    if let Some(prop) = layer.prop_mut(path) {
                        let v = prop.eval(t);
                        prop.set_keyframe(t, v);
                    }
                }
            }
            self.selected_keyframes = vec![(layer_id, path, t)];
            self.mark_dirty();
        } else {
            self.status = "先にプロパティ（チャンネル）を選択してください".into();
        }
    }

    fn make_bezier_selected(&mut self) {
        let targets = if !self.selected_keyframes.is_empty() {
            self.selected_keyframes.clone()
        } else if let Some((l, p)) = self.selected_prop {
            vec![(l, p, self.playhead)]
        } else {
            Vec::new()
        };
        if targets.is_empty() {
            return;
        }
        self.checkpoint();
        if let Some(comp) = self.editor.project.comp_mut(self.comp_id) {
            for (layer_id, path, time) in targets {
                if let Some(layer) = comp.layer_mut(layer_id) {
                    if let Some(prop) = layer.prop_mut(path) {
                        if let Some(i) = prop.keyframe_at(time) {
                            prop.keyframes[i].interp = Interpolation::Bezier;
                            if prop.keyframes[i].out_tangent.is_none() {
                                if let Some(next) = prop.keyframes.get(i + 1) {
                                    let span = next.time - prop.keyframes[i].time;
                                    let dv = next.value - prop.keyframes[i].value;
                                    prop.keyframes[i].out_tangent = Some(Tangent {
                                        dt: span / 3.0,
                                        dv: dv / 3.0,
                                    });
                                }
                            }
                            if prop.keyframes[i].in_tangent.is_none() && i > 0 {
                                let span = prop.keyframes[i].time - prop.keyframes[i - 1].time;
                                let dv = prop.keyframes[i].value - prop.keyframes[i - 1].value;
                                prop.keyframes[i].in_tangent = Some(Tangent {
                                    dt: -span / 3.0,
                                    dv: -dv / 3.0,
                                });
                            }
                            if i > 0 {
                                prop.keyframes[i - 1].interp = Interpolation::Bezier;
                            }
                        }
                    }
                }
            }
        }
        self.mark_dirty();
    }

    fn timeline_left(&mut self, ui: &mut egui::Ui, comp: &Composition, rows: &[Row]) {
        ui.spacing_mut().button_padding = egui::vec2(4.0, 1.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.vertical(|ui| {
            ui.set_width(LEFT_W);
            ui.allocate_ui_with_layout(
                egui::vec2(LEFT_W, RULER_H),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let small = |ui: &mut egui::Ui, w: f32, text: &str| {
                        ui.add_sized([w, RULER_H], egui::Label::new(
                            egui::RichText::new(text).small().color(egui::Color32::from_gray(150)),
                        ));
                    };
                    small(ui, 18.0, "");
                    small(ui, 24.0, "#");
                    small(ui, 148.0, "レイヤー名");
                    small(ui, 144.0, "スイッチ");
                    small(ui, 80.0, "モード");
                    small(ui, 90.0, "親とリンク");
                    small(ui, 46.0, "イン");
                    small(ui, 46.0, "長さ");
                },
            );
            for row in rows {
                ui.allocate_ui_with_layout(
                    egui::vec2(LEFT_W, ROW_H),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_height(ROW_H);
                        match row {
                            Row::Layer(layer_id) => self.layer_row(ui, comp, *layer_id),
                            Row::Group(layer_id, group) => {
                                let key = (*layer_id, group.clone());
                                let expanded = self.expanded_groups.contains(&key);
                                ui.add_space(18.0);
                                if ui.button(if expanded { "▼" } else { "▶" }).clicked() {
                                    if expanded {
                                        self.expanded_groups.remove(&key);
                                    } else {
                                        self.expanded_groups.insert(key);
                                    }
                                }
                                ui.label(group);
                            }
                            Row::Channel(layer_id, path) => {
                                self.channel_row(ui, comp, *layer_id, *path)
                            }
                        }
                    },
                );
            }
        });
    }

    fn layer_row(&mut self, ui: &mut egui::Ui, comp: &Composition, layer_id: Id) {
        let Some(layer) = comp.layer(layer_id) else {
            return;
        };
        let index = comp.layer_index(layer_id).unwrap_or(0) + 1;
        let expanded = self.expanded_layers.contains(&layer_id);
        if ui.add_sized([18.0, ROW_H], egui::Button::new(if expanded { "▼" } else { "▶" }).small()).clicked() {
            if expanded {
                self.expanded_layers.remove(&layer_id);
            } else {
                self.expanded_layers.insert(layer_id);
                self.expanded_groups.insert((layer_id, "トランスフォーム".to_string()));
            }
        }
        ui.add_sized([24.0, ROW_H], egui::Label::new(
            egui::RichText::new(format!("{index}")).small().color(egui::Color32::from_gray(160)),
        ));
        let selected = self.selected_layer == Some(layer_id);
        let label = format!("{} {}", layer.kind.label(), layer.name);
        if ui.add_sized([148.0, ROW_H], egui::SelectableLabel::new(selected, egui::RichText::new(label).small())).clicked() {
            self.selected_layer = Some(layer_id);
        }
        // Switches: eye / solo / lock / 3D / motion blur.
        let switch = |ui: &mut egui::Ui, on: bool, glyph: &str, hover: &str| -> bool {
            ui.add_sized([20.0, ROW_H], egui::SelectableLabel::new(on, egui::RichText::new(glyph).small()))
                .on_hover_text(hover)
                .clicked()
        };
        if switch(ui, layer.visible, "目", "表示/非表示") {
            let v = !layer.visible;
            self.checkpoint();
            if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                if let Some(l) = c.layer_mut(layer_id) { l.visible = v; }
            }
            self.mark_dirty();
        }
        if switch(ui, layer.solo, "S", "ソロ") {
            let v = !layer.solo;
            self.checkpoint();
            if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                if let Some(l) = c.layer_mut(layer_id) { l.solo = v; }
            }
            self.mark_dirty();
        }
        if switch(ui, layer.locked, "鍵", "ロック") {
            let v = !layer.locked;
            self.checkpoint();
            if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                if let Some(l) = c.layer_mut(layer_id) { l.locked = v; }
            }
            self.mark_dirty();
        }
        if switch(ui, layer.is_3d, "3D", "3Dレイヤー")
            && !matches!(layer.kind, LayerKind::Model { .. })
        {
            let v = !layer.is_3d;
            self.checkpoint();
            if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                if let Some(l) = c.layer_mut(layer_id) { l.is_3d = v; }
            }
            self.mark_dirty();
        }
        if switch(ui, layer.motion_blur, "残", "モーションブラー") {
            let v = !layer.motion_blur;
            self.checkpoint();
            if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                if let Some(l) = c.layer_mut(layer_id) { l.motion_blur = v; }
            }
            self.mark_dirty();
        }
        if switch(ui, layer.guide, "導", "ガイドレイヤー（書き出しに出ない）") {
            let v = !layer.guide;
            self.checkpoint();
            if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                if let Some(l) = c.layer_mut(layer_id) { l.guide = v; }
            }
            self.mark_dirty();
        }
        if switch(ui, layer.shy, "隠", "シャイレイヤー（タイムラインで隠せる）") {
            let v = !layer.shy;
            self.checkpoint();
            if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                if let Some(l) = c.layer_mut(layer_id) { l.shy = v; }
            }
            self.mark_dirty();
        }
        // Mode column.
        egui::ComboBox::from_id_salt(("mode", layer_id))
            .selected_text(egui::RichText::new(layer.blend.label()).small())
            .width(76.0)
            .show_ui(ui, |ui| {
                for mode in BlendMode::ALL {
                    if ui.selectable_label(layer.blend == mode, mode.label()).clicked() {
                        self.checkpoint();
                        if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                            if let Some(l) = c.layer_mut(layer_id) { l.blend = mode; }
                        }
                        self.mark_dirty();
                    }
                }
            });
        // Parent & link column.
        let parent_name = layer
            .parent
            .and_then(|p| comp.layer(p))
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "なし".into());
        egui::ComboBox::from_id_salt(("parent", layer_id))
            .selected_text(egui::RichText::new(parent_name).small())
            .width(86.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(layer.parent.is_none(), "なし").clicked() {
                    self.checkpoint();
                    self.editor.set_parent(self.comp_id, layer_id, None);
                    self.mark_dirty();
                }
                for other in &comp.layers {
                    if other.id == layer_id {
                        continue;
                    }
                    if ui.selectable_label(layer.parent == Some(other.id), &other.name).clicked() {
                        self.checkpoint();
                        if !self.editor.set_parent(self.comp_id, layer_id, Some(other.id)) {
                            self.status = "親子付けできません（循環になります）".into();
                        }
                        self.mark_dirty();
                    }
                }
            });
        ui.add_sized([46.0, ROW_H], egui::Label::new(
            egui::RichText::new(format!("{:.0}", layer.in_frame)).small().monospace(),
        ));
        ui.add_sized([46.0, ROW_H], egui::Label::new(
            egui::RichText::new(format!("{:.0}", layer.out_frame - layer.in_frame)).small().monospace(),
        ));
    }

    fn channel_row(&mut self, ui: &mut egui::Ui, comp: &Composition, layer_id: Id, path: PropPath) {
        let Some(layer) = comp.layer(layer_id) else {
            return;
        };
        let Some(prop) = layer.prop(path) else { return };
        ui.add_space(28.0);
        if ui
            .selectable_label(prop.animated, "◷")
            .on_hover_text("ストップウォッチ（キーフレーム有効/無効）")
            .clicked()
        {
            self.toggle_animated(layer_id, path);
        }
        let has_expr = prop.expression.as_deref().map(|e| !e.trim().is_empty()).unwrap_or(false);
        if ui
            .selectable_label(has_expr, egui::RichText::new("fx").monospace().small())
            .on_hover_text("エクスプレッション")
            .clicked()
        {
            self.selected_prop = Some((layer_id, path));
            self.selected_layer = Some(layer_id);
            self.expr_target = Some((layer_id, path));
            self.expr_draft = prop.expression.clone().unwrap_or_else(|| "wiggle(2, 30)".into());
            self.right_tab = crate::app::RightTab::EffectControls;
        }
        let selected = self.selected_prop == Some((layer_id, path));
        if ui.selectable_label(selected, path.label()).clicked() {
            self.selected_prop = Some((layer_id, path));
            self.selected_layer = Some(layer_id);
        }
        let mut value = kasane_core::expr::eval_property(
            &self.editor.project, self.comp_id, layer_id, path, self.playhead,
        ).unwrap_or_else(|_| prop.eval(self.playhead));
        let unit = match path {
            PropPath::Opacity | PropPath::Volume | PropPath::Scale(_) | PropPath::TrimStart
            | PropPath::TrimEnd | PropPath::TrimOffset => "%",
            PropPath::Rotation(_) | PropPath::ModelEnvRotation | PropPath::ArrayRotation(_) => "°",
            PropPath::CameraFocal => "mm",
            _ => "",
        };
        let resp = ui.add(
            egui::DragValue::new(&mut value).speed(0.5).max_decimals(2).suffix(unit),
        ).on_hover_text("ドラッグでスクラブ");
        if resp.drag_started() {
            self.editor.begin_transaction();
        }
        if resp.changed() {
            let t = self.playhead;
            if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                if let Some(l) = c.layer_mut(layer_id) {
                    if let Some(p) = l.prop_mut(path) {
                        p.set_value_at(t, value);
                    }
                }
            }
            self.selected_prop = Some((layer_id, path));
            self.dirty = true;
        }
        if resp.drag_stopped() {
            self.editor.end_transaction();
            self.mark_dirty();
        }
        // Prev/next keyframe buttons.
        if ui.button("◀◆").clicked() {
            if let Some(prev) = prop
                .keyframes
                .iter()
                .filter(|k| k.time < self.playhead - 0.01)
                .last()
            {
                self.playhead = prev.time;
            }
        }
        if ui.button("◆▶").clicked() {
            if let Some(next) = prop
                .keyframes
                .iter()
                .find(|k| k.time > self.playhead + 0.01)
            {
                self.playhead = next.time;
            }
        }
    }

    fn frame_to_x(&self, origin_x: f32, frame: f64) -> f32 {
        origin_x + (frame as f32 - self.tl_scroll) * self.tl_zoom
    }
    fn x_to_frame(&self, origin_x: f32, x: f32) -> f64 {
        ((x - origin_x) / self.tl_zoom + self.tl_scroll) as f64
    }

    fn timeline_canvas(&mut self, ui: &mut egui::Ui, comp: &Composition, rows: &[Row]) {
        let width = ui.available_width().max(200.0);
        let height = RULER_H + rows.len() as f32 * ROW_H;
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(32, 32, 32));
        let origin_x = rect.left() + 8.0;
        let duration = comp.duration_frames as f64;

        // Ruler.
        let ruler = egui::Rect::from_min_size(rect.min, egui::vec2(width, RULER_H));
        painter.rect_filled(ruler, 0.0, egui::Color32::from_rgb(45, 45, 45));
        let sec_frames = comp.fps;
        let mut f = 0.0;
        while f <= duration {
            let x = self.frame_to_x(origin_x, f);
            if x >= rect.left() && x <= rect.right() {
                painter.line_segment(
                    [
                        egui::pos2(x, rect.top() + 12.0),
                        egui::pos2(x, rect.top() + RULER_H),
                    ],
                    egui::Stroke::new(1.0_f32, egui::Color32::from_gray(120)),
                );
                painter.text(
                    egui::pos2(x + 2.0, rect.top() + 2.0),
                    egui::Align2::LEFT_TOP,
                    format!("{}s", (f / comp.fps) as i64),
                    egui::FontId::proportional(10.0),
                    egui::Color32::from_gray(180),
                );
            }
            f += sec_frames;
        }
        // RAM preview cache: green segments for rendered frames.
        {
            let scale_key = (self.preview_scale * 100.0) as i64;
            let mut frames: Vec<i64> = self.ram_cache.iter()
                .filter(|(c, _, sc)| *c == comp.id && *sc == scale_key)
                .map(|(_, f, _)| *f)
                .collect();
            frames.sort_unstable();
            for f in frames {
                let x0 = self.frame_to_x(origin_x, f as f64);
                let x1 = self.frame_to_x(origin_x, f as f64 + 1.0);
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x0, rect.top() + RULER_H - 4.0),
                        egui::pos2(x1.max(x0 + 1.0), rect.top() + RULER_H),
                    ),
                    0.0,
                    egui::Color32::from_rgb(70, 170, 80),
                );
            }
        }
        // Markers.
        for marker in &comp.markers {
            let x = self.frame_to_x(origin_x, marker.frame);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(x - 5.0, rect.top()),
                    egui::pos2(x + 5.0, rect.top()),
                    egui::pos2(x, rect.top() + 9.0),
                ],
                egui::Color32::from_rgb(240, 180, 40),
                egui::Stroke::NONE,
            ));
            painter.text(
                egui::pos2(x + 6.0, rect.top()),
                egui::Align2::LEFT_TOP,
                &marker.label,
                egui::FontId::proportional(9.0),
                egui::Color32::from_rgb(240, 200, 90),
            );
        }

        // Rows.
        for (i, row) in rows.iter().enumerate() {
            let y = rect.top() + RULER_H + i as f32 * ROW_H;
            if i % 2 == 0 {
                painter.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(rect.left(), y), egui::vec2(width, ROW_H)),
                    0.0,
                    egui::Color32::from_rgb(38, 38, 38),
                );
            }
            match row {
                Row::Layer(layer_id) => {
                    if let Some(layer) = comp.layer(*layer_id) {
                        let x0 = self.frame_to_x(origin_x, layer.in_frame);
                        let x1 = self.frame_to_x(origin_x, layer.out_frame);
                        let color = match &layer.kind {
                            LayerKind::Audio { .. } => egui::Color32::from_rgb(74, 104, 82),
                            LayerKind::Text(_) => egui::Color32::from_rgb(96, 78, 128),
                            LayerKind::Camera => egui::Color32::from_rgb(150, 124, 66),
                            LayerKind::Null => egui::Color32::from_gray(110),
                            LayerKind::Shape(_) => egui::Color32::from_rgb(138, 76, 96),
                            LayerKind::Adjustment => egui::Color32::from_rgb(90, 90, 90),
                            LayerKind::Light { .. } => egui::Color32::from_rgb(146, 132, 80),
                            LayerKind::Model { .. } => egui::Color32::from_rgb(52, 120, 128),
                            _ => egui::Color32::from_rgb(62, 92, 132),
                        };
                        let bar = egui::Rect::from_min_max(
                            egui::pos2(x0, y + 3.0),
                            egui::pos2(x1.max(x0 + 4.0), y + ROW_H - 3.0),
                        );
                        painter.rect_filled(bar, 1.0, color);
                        if layer.guide {
                            painter.rect_stroke(
                                bar,
                                1.0,
                                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 220, 160)),
                            );
                            painter.text(
                                egui::pos2(x0 + 4.0, y + ROW_H / 2.0),
                                egui::Align2::LEFT_CENTER,
                                "ガイド",
                                egui::FontId::proportional(9.0),
                                egui::Color32::from_rgb(170, 240, 195),
                            );
                        }
                        // Layer markers on the bar.
                        for marker in &layer.markers {
                            let mx = self.frame_to_x(origin_x, marker.frame);
                            let cy = y + ROW_H / 2.0;
                            painter.add(egui::Shape::convex_polygon(
                                vec![
                                    egui::pos2(mx, cy - 5.0),
                                    egui::pos2(mx + 5.0, cy),
                                    egui::pos2(mx, cy + 5.0),
                                    egui::pos2(mx - 5.0, cy),
                                ],
                                egui::Color32::from_rgb(240, 180, 40),
                                egui::Stroke::NONE,
                            ));
                            painter.text(
                                egui::pos2(mx + 7.0, cy),
                                egui::Align2::LEFT_CENTER,
                                &marker.label,
                                egui::FontId::proportional(9.0),
                                egui::Color32::from_rgb(245, 215, 140),
                            );
                        }
                        // Waveform for audio-bearing layers.
                        if matches!(
                            layer.kind,
                            LayerKind::Audio { .. }
                                | LayerKind::Video {
                                    include_audio: true,
                                    ..
                                }
                        ) {
                            if let Some(peaks) = self.waveform_for(layer) {
                                let mid = y + ROW_H / 2.0;
                                for (bi, peak) in peaks.iter().enumerate() {
                                    let fx = layer.in_frame
                                        + (bi as f64 / peaks.len() as f64)
                                            * (layer.out_frame - layer.in_frame);
                                    let x = self.frame_to_x(origin_x, fx);
                                    let h = peak * (ROW_H / 2.0 - 3.0);
                                    painter.line_segment(
                                        [egui::pos2(x, mid - h), egui::pos2(x, mid + h)],
                                        egui::Stroke::new(
                                            1.0_f32,
                                            egui::Color32::from_rgba_unmultiplied(
                                                255, 255, 255, 160,
                                            ),
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
                Row::Channel(layer_id, path) => {
                    if let Some(layer) = comp.layer(*layer_id) {
                        if let Some(prop) = layer.prop(*path) {
                            for kf in &prop.keyframes {
                                let x = self.frame_to_x(origin_x, kf.time);
                                let cy = y + ROW_H / 2.0;
                                let selected = self
                                    .selected_keyframes
                                    .contains(&(*layer_id, *path, kf.time));
                                let color = if selected {
                                    egui::Color32::from_rgb(255, 200, 60)
                                } else {
                                    egui::Color32::from_rgb(220, 220, 220)
                                };
                                painter.add(egui::Shape::convex_polygon(
                                    vec![
                                        egui::pos2(x, cy - 6.0),
                                        egui::pos2(x + 6.0, cy),
                                        egui::pos2(x, cy + 6.0),
                                        egui::pos2(x - 6.0, cy),
                                    ],
                                    color,
                                    egui::Stroke::NONE,
                                ));
                            }
                        }
                    }
                }
                Row::Group(_, _) => {}
            }
        }

        // Playhead.
        let px = self.frame_to_x(origin_x, self.playhead);
        painter.line_segment(
            [egui::pos2(px, rect.top()), egui::pos2(px, rect.bottom())],
            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(70, 150, 240)),
        );

        // Interaction.
        if response.drag_started() {
            self.editor.begin_transaction();
            self.tl_drag = TlDrag::None;
            if let Some(pos) = response.interact_pointer_pos() {
                if pos.y < rect.top() + RULER_H {
                    self.tl_drag = TlDrag::Playhead;
                    self.playhead = self
                        .x_to_frame(origin_x, pos.x)
                        .clamp(0.0, duration - 1.0)
                        .round();
                } else {
                    let row_idx = ((pos.y - rect.top() - RULER_H) / ROW_H) as usize;
                    if let Some(row) = rows.get(row_idx) {
                        match row {
                            Row::Channel(layer_id, path) => {
                                if let Some(layer) = comp.layer(*layer_id) {
                                    if let Some(prop) = layer.prop(*path) {
                                        for kf in &prop.keyframes {
                                            let x = self.frame_to_x(origin_x, kf.time);
                                            if (pos.x - x).abs() < 8.0 {
                                                let shift = ui.input(|i| i.modifiers.shift);
                                                if !shift {
                                                    self.selected_keyframes.clear();
                                                }
                                                self.selected_keyframes
                                                    .push((*layer_id, *path, kf.time));
                                                self.selected_prop = Some((*layer_id, *path));
                                                self.tl_drag = TlDrag::Keyframe {
                                                    layer: *layer_id,
                                                    path: *path,
                                                    orig_time: kf.time,
                                                };
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                            Row::Layer(layer_id) => {
                                if let Some(layer) = comp.layer(*layer_id) {
                                    let x0 = self.frame_to_x(origin_x, layer.in_frame);
                                    let x1 = self.frame_to_x(origin_x, layer.out_frame);
                                    if pos.x >= x0 - 4.0 && pos.x <= x1 + 4.0 {
                                        self.selected_layer = Some(*layer_id);
                                        let edge = if (pos.x - x0).abs() < 6.0 {
                                            -1
                                        } else if (pos.x - x1).abs() < 6.0 {
                                            1
                                        } else {
                                            0
                                        };
                                        if !layer.locked {
                                            self.tl_drag = TlDrag::LayerBar {
                                                layer: *layer_id,
                                                edge,
                                            };
                                        }
                                    }
                                }
                            }
                            Row::Group(_, _) => {}
                        }
                    }
                }
            }
        }
        if response.dragged() {
            let delta_frames = response.drag_delta().x as f64 / self.tl_zoom as f64;
            match self.tl_drag {
                TlDrag::Playhead => {
                    if let Some(pos) = response.interact_pointer_pos() {
                        self.playhead = self
                            .x_to_frame(origin_x, pos.x)
                            .clamp(0.0, duration - 1.0)
                            .round();
                    }
                }
                TlDrag::Keyframe {
                    layer,
                    path,
                    orig_time,
                } => {
                    let new_time = (orig_time + delta_frames).max(0.0).round();
                    if (new_time - orig_time).abs() > 0.01 {
                        if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                            if let Some(l) = c.layer_mut(layer) {
                                if let Some(prop) = l.prop_mut(path) {
                                    if let Some(i) = prop.keyframe_at(orig_time) {
                                        let mut kf = prop.keyframes.remove(i);
                                        kf.time = new_time;
                                        let pos = prop
                                            .keyframes
                                            .iter()
                                            .position(|k| k.time > new_time)
                                            .unwrap_or(prop.keyframes.len());
                                        prop.keyframes.insert(pos, kf);
                                    }
                                }
                            }
                        }
                        self.selected_keyframes = vec![(layer, path, new_time)];
                        self.tl_drag = TlDrag::Keyframe {
                            layer,
                            path,
                            orig_time: new_time,
                        };
                        self.dirty = true;
                    }
                }
                TlDrag::LayerBar { layer, edge } => {
                    if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                        if let Some(l) = c.layer_mut(layer) {
                            match edge {
                                -1 => {
                                    l.in_frame =
                                        (l.in_frame + delta_frames).clamp(0.0, l.out_frame - 1.0);
                                    l.start_offset += delta_frames;
                                }
                                1 => {
                                    l.out_frame =
                                        (l.out_frame + delta_frames).max(l.in_frame + 1.0);
                                }
                                _ => {
                                    l.in_frame = (l.in_frame + delta_frames).max(0.0);
                                    l.out_frame =
                                        (l.out_frame + delta_frames).max(l.in_frame + 1.0);
                                }
                            }
                        }
                    }
                    self.dirty = true;
                }
                _ => {}
            }
        }
        if response.drag_stopped() {
            self.editor.end_transaction();
            let edited = matches!(
                self.tl_drag,
                TlDrag::Keyframe { .. } | TlDrag::LayerBar { .. }
            );
            self.tl_drag = TlDrag::None;
            if edited {
                self.mark_dirty();
            }
        }
        // Right-click a comp marker in the ruler to delete it.
        if response.secondary_clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                if pos.y < rect.top() + RULER_H {
                    let hit = comp
                        .markers
                        .iter()
                        .position(|m| (self.frame_to_x(origin_x, m.frame) - pos.x).abs() < 8.0);
                    if let Some(index) = hit {
                        self.checkpoint();
                        let label = comp.markers[index].label.clone();
                        if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                            if index < c.markers.len() {
                                c.markers.remove(index);
                            }
                        }
                        self.status = format!("コンポマーカー「{label}」を削除しました");
                        self.mark_dirty();
                    }
                }
            }
        }
        // Horizontal scroll with shift+wheel.
        if response.hovered() {
            let (scroll, shift) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.shift));
            if shift && scroll.y.abs() > 0.1 {
                self.tl_scroll = (self.tl_scroll - scroll.y / self.tl_zoom).max(0.0);
            }
        }
    }

    fn waveform_for(&mut self, layer: &Layer) -> Option<Vec<f32>> {
        let asset_id = match &layer.kind {
            LayerKind::Audio { asset } => *asset,
            LayerKind::Video { asset, .. } => *asset,
            _ => return None,
        };
        if let Some(peaks) = self.waveform_cache.get(&asset_id) {
            return Some(peaks.clone());
        }
        let tools = self.tools.clone()?;
        let asset = self.editor.project.asset(asset_id)?.clone();
        if !self.provider.audio_cache.contains_key(&asset_id) {
            let data = kasane_media::audio::decode_audio(&tools, std::path::Path::new(&asset.path))
                .ok()?;
            self.provider.audio_cache.insert(asset_id, data);
        }
        let peaks = self.provider.audio_cache[&asset_id].peaks(600);
        self.waveform_cache.insert(asset_id, peaks.clone());
        Some(peaks)
    }
}
impl App {
    fn graph_canvas(&mut self, ui: &mut egui::Ui, comp: &Composition) {
        let width = ui.available_width().max(200.0);
        let height = 260.0;
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(30, 30, 30));

        let Some((layer_id, path)) = self.selected_prop else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "チャンネルを選択するとグラフが表示されます",
                egui::FontId::proportional(14.0),
                egui::Color32::from_gray(180),
            );
            return;
        };
        let Some(layer) = comp.layer(layer_id) else {
            return;
        };
        let Some(prop) = layer.prop(path).cloned() else {
            return;
        };

        let duration = comp.duration_frames as f64;
        let origin_x = rect.left() + 8.0;
        // Y range from sampled curve.
        let eval = |t: f64| {
            if self.graph_speed {
                prop.velocity(t)
            } else {
                prop.eval(t)
            }
        };
        let (mut ymin, mut ymax) = (f64::MAX, f64::MIN);
        for i in 0..=100 {
            let v = eval(duration * i as f64 / 100.0);
            ymin = ymin.min(v);
            ymax = ymax.max(v);
        }
        if (ymax - ymin).abs() < 1e-6 {
            ymax += 1.0;
            ymin -= 1.0;
        }
        let pad = (ymax - ymin) * 0.15;
        ymin -= pad;
        ymax += pad;
        let y_to_screen = |v: f64| {
            rect.bottom() - 18.0 - ((v - ymin) / (ymax - ymin)) as f32 * (rect.height() - 36.0)
        };
        let screen_to_y = |y: f32| {
            ymin + ((rect.bottom() - 18.0 - y) / (rect.height() - 36.0)) as f64 * (ymax - ymin)
        };

        // Grid + labels.
        for i in 0..=4 {
            let v = ymin + (ymax - ymin) * i as f64 / 4.0;
            let y = y_to_screen(v);
            painter.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                egui::Stroke::new(0.5_f32, egui::Color32::from_gray(60)),
            );
            painter.text(
                egui::pos2(rect.left() + 4.0, y - 6.0),
                egui::Align2::LEFT_TOP,
                format!("{v:.1}"),
                egui::FontId::proportional(10.0),
                egui::Color32::from_gray(160),
            );
        }
        painter.text(
            egui::pos2(rect.left() + 52.0, rect.top() + 2.0),
            egui::Align2::LEFT_TOP,
            format!(
                "{} / {} {}",
                layer.name,
                path.label(),
                if self.graph_speed {
                    "（速度）"
                } else {
                    "（値）"
                }
            ),
            egui::FontId::proportional(12.0),
            egui::Color32::from_gray(210),
        );

        // Curve.
        let mut prev: Option<egui::Pos2> = None;
        for i in 0..=200 {
            let t = duration * i as f64 / 200.0;
            let x = self.frame_to_x(origin_x, t);
            if x < rect.left() || x > rect.right() {
                prev = None;
                continue;
            }
            let p = egui::pos2(x, y_to_screen(eval(t)));
            if let Some(prev) = prev {
                painter.line_segment(
                    [prev, p],
                    egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 170, 60)),
                );
            }
            prev = Some(p);
        }

        // Keyframe points + bezier handles (value graph only).
        let mut handle_points: Vec<(egui::Pos2, f64, bool)> = Vec::new();
        for (i, kf) in prop.keyframes.iter().enumerate() {
            let x = self.frame_to_x(origin_x, kf.time);
            let y = y_to_screen(eval(kf.time));
            let selected = self.selected_keyframes.contains(&(layer_id, path, kf.time));
            painter.circle_filled(
                egui::pos2(x, y),
                if selected { 6.0 } else { 4.5 },
                if selected {
                    egui::Color32::from_rgb(255, 200, 60)
                } else {
                    egui::Color32::WHITE
                },
            );
            if !self.graph_speed && kf.interp == Interpolation::Bezier {
                if let Some(out) = kf.out_tangent {
                    let hx = self.frame_to_x(origin_x, kf.time + out.dt);
                    let hy = y_to_screen(kf.value + out.dv);
                    painter.line_segment(
                        [egui::pos2(x, y), egui::pos2(hx, hy)],
                        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 200, 255)),
                    );
                    painter.circle_filled(
                        egui::pos2(hx, hy),
                        4.0,
                        egui::Color32::from_rgb(120, 200, 255),
                    );
                    handle_points.push((egui::pos2(hx, hy), kf.time, true));
                }
                if i + 1 < prop.keyframes.len() {
                    let next = &prop.keyframes[i + 1];
                    if let Some(inn) = next.in_tangent {
                        let nx = self.frame_to_x(origin_x, next.time);
                        let ny = y_to_screen(next.value);
                        let hx = self.frame_to_x(origin_x, next.time + inn.dt);
                        let hy = y_to_screen(next.value + inn.dv);
                        painter.line_segment(
                            [egui::pos2(nx, ny), egui::pos2(hx, hy)],
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 200, 255)),
                        );
                        painter.circle_filled(
                            egui::pos2(hx, hy),
                            4.0,
                            egui::Color32::from_rgb(120, 200, 255),
                        );
                        handle_points.push((egui::pos2(hx, hy), next.time, false));
                    }
                }
            }
        }

        // Playhead.
        let px = self.frame_to_x(origin_x, self.playhead);
        painter.line_segment(
            [egui::pos2(px, rect.top()), egui::pos2(px, rect.bottom())],
            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(70, 150, 240)),
        );

        // Interaction.
        if response.drag_started() {
            self.editor.begin_transaction();
            self.tl_drag = TlDrag::None;
            if let Some(pos) = response.interact_pointer_pos() {
                // Handles first.
                for (hp, kf_time, out) in &handle_points {
                    if pos.distance(*hp) < 10.0 {
                        self.tl_drag = TlDrag::GraphHandle {
                            layer: layer_id,
                            path,
                            kf_time: *kf_time,
                            out: *out,
                        };
                        break;
                    }
                }
                if self.tl_drag == TlDrag::None {
                    for kf in &prop.keyframes {
                        let x = self.frame_to_x(origin_x, kf.time);
                        let y = y_to_screen(eval(kf.time));
                        if pos.distance(egui::pos2(x, y)) < 10.0 {
                            self.selected_keyframes = vec![(layer_id, path, kf.time)];
                            self.tl_drag = TlDrag::GraphPoint {
                                layer: layer_id,
                                path,
                                orig_time: kf.time,
                            };
                            break;
                        }
                    }
                }
                if self.tl_drag == TlDrag::None {
                    self.tl_drag = TlDrag::Playhead;
                    self.playhead = self
                        .x_to_frame(origin_x, pos.x)
                        .clamp(0.0, duration - 1.0)
                        .round();
                }
            }
        }
        if response.dragged() {
            if let Some(pos) = response.interact_pointer_pos() {
                match self.tl_drag {
                    TlDrag::Playhead => {
                        self.playhead = self
                            .x_to_frame(origin_x, pos.x)
                            .clamp(0.0, duration - 1.0)
                            .round();
                    }
                    TlDrag::GraphPoint {
                        layer,
                        path,
                        orig_time,
                    } => {
                        let new_time = self
                            .x_to_frame(origin_x, pos.x)
                            .clamp(0.0, duration)
                            .round();
                        let new_value = screen_to_y(pos.y);
                        if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                            if let Some(l) = c.layer_mut(layer) {
                                if let Some(prop) = l.prop_mut(path) {
                                    if let Some(i) = prop.keyframe_at(orig_time) {
                                        let mut kf = prop.keyframes.remove(i);
                                        kf.time = new_time;
                                        if !self.graph_speed {
                                            kf.value = new_value;
                                        }
                                        let insert = prop
                                            .keyframes
                                            .iter()
                                            .position(|k| k.time > new_time)
                                            .unwrap_or(prop.keyframes.len());
                                        prop.keyframes.insert(insert, kf);
                                    }
                                }
                            }
                        }
                        self.selected_keyframes = vec![(layer, path, new_time)];
                        self.tl_drag = TlDrag::GraphPoint {
                            layer,
                            path,
                            orig_time: new_time,
                        };
                        self.dirty = true;
                    }
                    TlDrag::GraphHandle {
                        layer,
                        path,
                        kf_time,
                        out,
                    } => {
                        let handle_time = self.x_to_frame(origin_x, pos.x);
                        let handle_value = screen_to_y(pos.y);
                        if let Some(c) = self.editor.project.comp_mut(self.comp_id) {
                            if let Some(l) = c.layer_mut(layer) {
                                if let Some(prop) = l.prop_mut(path) {
                                    if let Some(i) = prop.keyframe_at(kf_time) {
                                        let kf = &mut prop.keyframes[i];
                                        if out {
                                            kf.out_tangent = Some(Tangent {
                                                dt: (handle_time - kf.time).max(0.1),
                                                dv: handle_value - kf.value,
                                            });
                                        } else {
                                            kf.in_tangent = Some(Tangent {
                                                dt: (handle_time - kf.time).min(-0.1),
                                                dv: handle_value - kf.value,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                        self.dirty = true;
                    }
                    _ => {}
                }
            }
        }
        if response.drag_stopped() {
            self.editor.end_transaction();
            let edited = matches!(
                self.tl_drag,
                TlDrag::GraphPoint { .. } | TlDrag::GraphHandle { .. }
            );
            self.tl_drag = TlDrag::None;
            if edited {
                self.mark_dirty();
            }
        }
    }
}
