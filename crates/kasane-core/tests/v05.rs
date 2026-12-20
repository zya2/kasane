use kasane_core::*;

#[test]
fn material_and_layer_defaults() {
    let m = Material::default();
    assert_eq!(m.ambient, 0.35);
    assert_eq!(m.diffuse, 1.0);
    assert_eq!(m.specular, 0.0);
    assert_eq!(m.shininess, 24.0);
    assert!(!m.casts_shadow);
    assert!(m.receives_shadow);

    let comp = Composition::new(1, "c".into());
    let layer = Layer::new(2, "l".into(), LayerKind::Null, &comp);
    assert!(!layer.guide);
    assert!(!layer.shy);
    assert!(layer.markers.is_empty());
    assert_eq!(layer.material, Material::default());
}

#[test]
fn old_json_without_v05_fields_loads() {
    // v0.4-shaped layer JSON: no guide/shy/markers/material.
    let json = r#"{
      "version": 1, "name": "old", "assets": [],
      "compositions": [{
        "id": 1, "name": "c", "width": 320, "height": 180, "fps": 30.0,
        "duration_frames": 60, "background": [0,0,0,1],
        "layers": [{
          "id": 2, "name": "s",
          "kind": {"Solid": {"color": [1,0,0,1], "width": 100, "height": 100}},
          "visible": true, "locked": false, "is_3d": true, "parent": null,
          "in_frame": 0.0, "out_frame": 60.0, "start_offset": 0.0, "blend": "Normal",
          "transform": {
            "anchor": [{"value":0,"animated":false,"keyframes":[]},{"value":0,"animated":false,"keyframes":[]},{"value":0,"animated":false,"keyframes":[]}],
            "position": [{"value":160,"animated":false,"keyframes":[]},{"value":90,"animated":false,"keyframes":[]},{"value":0,"animated":false,"keyframes":[]}],
            "scale": [{"value":100,"animated":false,"keyframes":[]},{"value":100,"animated":false,"keyframes":[]},{"value":100,"animated":false,"keyframes":[]}],
            "rotation": [{"value":0,"animated":false,"keyframes":[]},{"value":0,"animated":false,"keyframes":[]},{"value":0,"animated":false,"keyframes":[]}],
            "opacity": {"value":100,"animated":false,"keyframes":[]}
          },
          "camera": null, "masks": [], "effects": [],
          "volume": {"value":100,"animated":false,"keyframes":[]},
          "repeater": {"enabled":false,"count_x":5,"count_y":3,"spacing_x":320,"spacing_y":320,"rotation_step":0,"scale_decay":1,"opacity_decay":1},
          "echo": {"enabled":false,"samples":5,"delay_frames":2,"decay":0.6},
          "time_remap_enabled": false,
          "time_remap": {"value":0,"animated":false,"keyframes":[]},
          "solo": false, "motion_blur": true, "track_matte": null,
          "freeze_enabled": false, "freeze_frame": 0.0
        }],
        "markers": [], "motion_blur_enabled": false,
        "shutter_angle": 180.0, "motion_blur_samples": 8
      }],
      "active_comp": 1, "next_id": 3
    }"#;
    let project: Project = serde_json::from_str(json).expect("v0.4 json loads");
    let layer = &project.compositions[0].layers[0];
    assert!(!layer.guide);
    assert!(!layer.shy);
    assert!(layer.markers.is_empty());
    assert_eq!(layer.material, Material::default());
}

#[test]
fn v05_fields_roundtrip() {
    let mut project = Project::new("v05".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(
        0,
        "guide".into(),
        LayerKind::Solid { color: [1.0, 0.0, 0.0, 1.0], width: 10, height: 10 },
        &comp,
    );
    layer.id = project.alloc_id();
    layer.guide = true;
    layer.shy = true;
    layer.markers.push(Marker { frame: 12.0, label: "ここ".into() });
    layer.material = Material {
        ambient: 0.1,
        diffuse: 0.8,
        specular: 0.6,
        shininess: 48.0,
        casts_shadow: true,
        receives_shadow: false,
    };
    project.comp_mut(comp_id).unwrap().layers.push(layer);

    let text = serde_json::to_string(&project).unwrap();
    let loaded: Project = serde_json::from_str(&text).unwrap();
    let layer = &loaded.compositions[0].layers[0];
    assert!(layer.guide);
    assert!(layer.shy);
    assert_eq!(layer.markers.len(), 1);
    assert_eq!(layer.markers[0].label, "ここ");
    assert_eq!(layer.markers[0].frame, 12.0);
    assert_eq!(layer.material.ambient, 0.1);
    assert_eq!(layer.material.specular, 0.6);
    assert!(layer.material.casts_shadow);
    assert!(!layer.material.receives_shadow);
}

#[test]
fn partial_material_json_fills_defaults() {
    let m: Material = serde_json::from_str(r#"{"casts_shadow": true}"#).unwrap();
    assert!(m.casts_shadow);
    assert_eq!(m.ambient, 0.35);
    assert_eq!(m.diffuse, 1.0);
    assert_eq!(m.shininess, 24.0);
    assert!(m.receives_shadow);
}

#[test]
fn new_effect_kinds_registered() {
    assert_eq!(EffectKind::ALL.len(), 30);
    let cases = [
        (EffectKind::FractalNoise, "フラクタルノイズ", 6),
        (EffectKind::TurbulentDisplace, "タービュレントディスプレイス", 4),
        (EffectKind::FourColorGradient, "4色グラデーション", 13),
        (EffectKind::LensFlare, "レンズフレア", 4),
        (EffectKind::PosterizeTime, "ポスタライズタイム", 1),
    ];
    for (kind, label, params) in cases {
        assert!(EffectKind::ALL.contains(&kind), "{kind:?} in ALL");
        assert_eq!(kind.label(), label);
        assert_eq!(kind.param_defs().len(), params, "{kind:?} params");
        assert!(!kind.category().is_empty());
        let effect = Effect::new(1, kind);
        assert_eq!(effect.params.len(), params);
        // Defaults lie inside their declared ranges.
        for (name, def, min, max) in kind.param_defs() {
            assert!(def >= min && def <= max, "{kind:?} {name} default in range");
        }
    }
}
