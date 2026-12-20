use kasane_core::*;

fn editor_with_two() -> (Editor, Id, Id, Id) {
    let mut editor = Editor::new(Project::new("audit".into()));
    let comp_id = editor.project.active_comp.unwrap();
    let comp = editor.project.comp(comp_id).unwrap().clone();
    let mut a = Layer::new(0, "A".into(), LayerKind::Null, &comp);
    a.id = editor.project.alloc_id();
    let a_id = a.id;
    let mut b = Layer::new(0, "B".into(), LayerKind::Null, &comp);
    b.id = editor.project.alloc_id();
    b.parent = Some(a_id);
    b.track_matte = Some(TrackMatte { layer: a_id, mode: TrackMatteMode::Alpha, invert: false });
    b.transform.position[0] = Property::animated(&[(0.0, 0.0), (10.0, 100.0)]);
    b.transform.position[0].expression = Some("wiggle(2, 10)".into());
    let b_id = b.id;
    let c = editor.project.comp_mut(comp_id).unwrap();
    c.layers.push(b);
    c.layers.push(a);
    (editor, comp_id, a_id, b_id)
}

#[test]
fn delete_clears_parent_and_matte() {
    let (mut editor, comp, a, b) = editor_with_two();
    editor.delete_layer(comp, a);
    let layer = editor.project.comp(comp).unwrap().layer(b).unwrap();
    assert_eq!(layer.parent, None);
    assert_eq!(layer.track_matte, None);
}

#[test]
fn duplicate_preserves_keyframes_and_expression() {
    let (mut editor, comp, _a, b) = editor_with_two();
    let copy_id = editor.duplicate_layer(comp, b).unwrap();
    assert_ne!(copy_id, b);
    let copy = editor.project.comp(comp).unwrap().layer(copy_id).unwrap();
    assert_eq!(copy.transform.position[0].keyframes.len(), 2);
    assert_eq!(copy.transform.position[0].expression.as_deref(), Some("wiggle(2, 10)"));
}

#[test]
fn load_sanitizes_corrupt_values() {
    let (editor, comp, a, _b) = editor_with_two();
    let mut project = editor.project.clone();
    project.active_comp = Some(999_999);
    {
        let c = project.comp_mut(comp).unwrap();
        c.width = 0;
        c.fps = 0.0;
        c.duration_frames = 0;
        c.layers[0].parent = Some(888_888);
        c.layers[0].in_frame = 50.0;
        c.layers[0].out_frame = 10.0;
        c.layers[0].transform.position[0].keyframes.push(Keyframe {
            time: 1.0e18,
            value: 1.0,
            interp: Interpolation::Linear,
            in_tangent: None,
            out_tangent: None,
        });
        let _ = a;
    }
    let dir = std::env::temp_dir().join("kasane-audit-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("corrupt.kasane");
    std::fs::write(&path, serde_json::to_string(&project).unwrap()).unwrap();
    let loaded = io::load_project(&path).unwrap();
    assert!(loaded.active_comp.is_some());
    let c = loaded.comp(loaded.active_comp.unwrap()).unwrap();
    assert!(c.width >= 16 && c.fps >= 1.0 && c.duration_frames >= 1);
    assert_eq!(c.layers[0].parent, None);
    assert!(c.layers[0].out_frame >= c.layers[0].in_frame);
}

#[test]
fn v02_shaped_json_loads() {
    // Serialize a current project, then strip every field added in
    // v0.3 to emulate a v0.2 file.
    let (editor, _comp, _a, _b) = editor_with_two();
    let mut value: serde_json::Value = serde_json::to_value(&editor.project).unwrap();
    fn strip(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(map) => {
                for key in [
                    "expression", "trim_start", "trim_end", "trim_offset",
                    "freeze_enabled", "freeze_frame", "radial_count",
                    "radial_radius", "radial_start_deg",
                ] {
                    map.remove(key);
                }
                for child in map.values_mut() {
                    strip(child);
                }
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    let dir = std::env::temp_dir().join("kasane-audit-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("v02.kasane");
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    let loaded = io::load_project(&path).unwrap();
    assert_eq!(loaded.compositions[0].layers.len(), 2);
}

#[test]
fn non_finite_save_still_reopens() {
    let (editor, comp, _a, b) = editor_with_two();
    let mut project = editor.project.clone();
    project.comp_mut(comp).unwrap().layer_mut(b).unwrap().transform.position[0].value = f64::INFINITY;
    let dir = std::env::temp_dir().join("kasane-audit-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("inf.kasane");
    io::save_project(&project, &path).unwrap();
    let loaded = io::load_project(&path).unwrap();
    let v = loaded.comp(comp).unwrap().layer(b).unwrap().transform.position[0].value;
    assert!(v.is_finite());
}

#[test]
fn precompose_rewires_outer_references() {
    let (mut editor, comp, a, b) = editor_with_two();
    // b's parent/matte point at a; precompose a alone.
    let pre = editor.precompose(comp, &[a], "pre".into()).unwrap();
    let layer = editor.project.comp(comp).unwrap().layer(b).unwrap();
    assert_eq!(layer.parent, Some(pre));
    assert_eq!(layer.track_matte.map(|m| m.layer), Some(pre));
    assert!(editor.project.validate().is_empty(), "{:?}", editor.project.validate());
}
