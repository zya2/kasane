//! v0.7: old project JSON (without array/backface fields)
//! still loads with defaults.
use kasane_core::*;

#[test]
fn old_json_without_v07_fields_loads() {
    let mut project = Project::new("compat".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(
        0,
        "poster".into(),
        LayerKind::Solid {
            color: [1.0, 0.85, 0.0, 1.0],
            width: 80,
            height: 120,
        },
        &comp,
    );
    layer.id = project.alloc_id();
    project.comp_mut(comp_id).unwrap().layers.push(layer);

    let mut value = serde_json::to_value(&project).unwrap();
    // Strip every v0.7 field to simulate a v0.6 file.
    let layers = value["compositions"][0]["layers"].as_array_mut().unwrap();
    for layer in layers.iter_mut() {
        let obj = layer.as_object_mut().unwrap();
        obj.remove("backface");
        obj.remove("backface_color");
        obj.remove("backface_asset");
        let repeater = obj["repeater"].as_object_mut().unwrap();
        repeater.remove("array_count");
        repeater.remove("array_offset");
        repeater.remove("array_rotation");
        repeater.remove("array_scale");
    }
    let loaded: Project = serde_json::from_value(value).unwrap();
    let layer = &loaded.compositions[0].layers[0];
    assert_eq!(layer.backface, BackfaceMode::Mirror);
    assert_eq!(layer.repeater.array_count.eval(0.0), 3.0);
    assert_eq!(layer.repeater.array_offset[2].eval(0.0), 160.0);
}

#[test]
fn array_props_are_animatable_channels() {
    let project = Project::new("channels".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(0, "p".into(), LayerKind::Null, &comp);
    layer.repeater.enabled = true;
    layer.repeater.mode = RepeaterMode::Array3d;
    let groups = layer.channel_groups();
    assert!(groups.iter().any(|(name, _)| *name == "3D配列"));
    assert!(layer.prop(PropPath::ArrayCount).is_some());
    assert!(layer.prop(PropPath::ArrayOffset(2)).is_some());
}
