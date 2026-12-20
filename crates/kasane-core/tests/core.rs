use kasane_core::*;

fn approx(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() < eps
}

#[test]
fn linear_and_hold_interpolation() {
    let mut p = Property::animated(&[(0.0, 0.0), (10.0, 100.0)]);
    assert!(approx(p.eval(5.0), 50.0, 1e-9));
    assert!(approx(p.eval(-5.0), 0.0, 1e-9));
    assert!(approx(p.eval(99.0), 100.0, 1e-9));
    p.keyframes[0].interp = Interpolation::Hold;
    assert!(approx(p.eval(9.9), 0.0, 1e-9));
    assert!(approx(p.eval(10.0), 100.0, 1e-9));
}

#[test]
fn easy_ease_endpoints_midpoint_and_velocity() {
    let mut p = Property::animated(&[(0.0, 0.0), (30.0, 300.0)]);
    p.easy_ease(0);
    p.easy_ease(1);
    assert!(approx(p.eval(0.0), 0.0, 1e-6));
    assert!(approx(p.eval(30.0), 300.0, 1e-6));
    // Symmetric ease: midpoint is half value, ends are slow.
    assert!(approx(p.eval(15.0), 150.0, 1.0));
    assert!(p.velocity(1.0) < p.velocity(15.0));
    assert!(p.velocity(29.0) < p.velocity(15.0));
    assert!(p.velocity(15.0) > 10.0); // faster than linear average
}

#[test]
fn bezier_handles_shape_curve() {
    let mut p = Property::animated(&[(0.0, 0.0), (10.0, 100.0)]);
    p.keyframes[0].interp = Interpolation::Bezier;
    p.keyframes[0].out_tangent = Some(Tangent { dt: 9.0, dv: 0.0 });
    p.keyframes[1].in_tangent = Some(Tangent {
        dt: -1.0,
        dv: -90.0,
    });
    // Slow start: at t=5 value well below linear 50.
    assert!(p.eval(5.0) < 25.0, "got {}", p.eval(5.0));
    assert!(approx(p.eval(10.0), 100.0, 1e-6));
}

#[test]
fn set_keyframe_replaces_and_sorts() {
    let mut p = Property::new(1.0);
    p.set_keyframe(10.0, 5.0);
    p.set_keyframe(0.0, 2.0);
    p.set_keyframe(10.0, 7.0);
    assert_eq!(p.keyframes.len(), 2);
    assert!(approx(p.eval(10.0), 7.0, 1e-9));
    assert!(p.remove_keyframe_at(0.0));
    assert!(p.remove_keyframe_at(10.0));
    assert!(!p.animated);
}

fn project_with_layers() -> (Editor, Id, Id, Id) {
    let mut editor = Editor::new(Project::new("test".into()));
    let comp_id = editor.project.active_comp.unwrap();
    let comp = editor.project.comp(comp_id).unwrap().clone();
    let null = editor.add_layer(
        comp_id,
        Layer::new(0, "ヌル".into(), LayerKind::Null, &comp),
    );
    let solid = editor.add_layer(
        comp_id,
        Layer::new(
            0,
            "単色".into(),
            LayerKind::Solid {
                color: [1.0, 0.0, 0.0, 1.0],
                width: 100,
                height: 100,
            },
            &comp,
        ),
    );
    (editor, comp_id, null, solid)
}

#[test]
fn parent_world_transform() {
    let (mut editor, comp_id, null, solid) = project_with_layers();
    assert!(editor.set_parent(comp_id, solid, Some(null)));
    // Move parent +100 x; child world origin follows.
    let comp = editor.project.comp_mut(comp_id).unwrap();
    let before = comp.world_matrix(solid, 0.0).origin();
    comp.layer_mut(null).unwrap().transform.position[0].value += 100.0;
    let after = comp.world_matrix(solid, 0.0).origin();
    assert!(approx(after.x - before.x, 100.0, 1e-6));
}

#[test]
fn parent_cycle_rejected() {
    let (mut editor, comp_id, null, solid) = project_with_layers();
    assert!(editor.set_parent(comp_id, solid, Some(null)));
    assert!(!editor.set_parent(comp_id, null, Some(solid)));
    assert!(!editor.set_parent(comp_id, null, Some(null)));
}

#[test]
fn undo_redo_and_transaction() {
    let (mut editor, comp_id, _null, solid) = project_with_layers();
    editor.checkpoint();
    editor
        .project
        .comp_mut(comp_id)
        .unwrap()
        .layer_mut(solid)
        .unwrap()
        .name = "変更後".into();
    assert!(editor.undo());
    assert_eq!(
        editor
            .project
            .comp(comp_id)
            .unwrap()
            .layer(solid)
            .unwrap()
            .name,
        "単色"
    );
    assert!(editor.redo());
    assert_eq!(
        editor
            .project
            .comp(comp_id)
            .unwrap()
            .layer(solid)
            .unwrap()
            .name,
        "変更後"
    );
    // Transaction: many mutations, one undo.
    editor.begin_transaction();
    for i in 0..10 {
        editor
            .project
            .comp_mut(comp_id)
            .unwrap()
            .layer_mut(solid)
            .unwrap()
            .transform
            .position[0]
            .value = i as f64;
    }
    editor.end_transaction();
    assert!(editor.undo());
    let v = editor
        .project
        .comp(comp_id)
        .unwrap()
        .layer(solid)
        .unwrap()
        .transform
        .position[0]
        .value;
    assert!(approx(v, 960.0, 1e-9));
}

#[test]
fn precompose_replaces_layers() {
    let (mut editor, comp_id, null, solid) = project_with_layers();
    let new_layer = editor
        .precompose(comp_id, &[solid], "プリコンポーズ 1".into())
        .unwrap();
    let comp = editor.project.comp(comp_id).unwrap();
    assert_eq!(comp.layers.len(), 2); // null + precomp layer
    assert!(comp.layer(null).is_some());
    assert!(matches!(
        comp.layer(new_layer).unwrap().kind,
        LayerKind::Comp { .. }
    ));
    assert!(editor.project.validate().is_empty());
}

#[test]
fn camera_projection_center_and_parallax() {
    let mut project = Project::new("cam".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp_mut(comp_id).unwrap();
    comp.width = 1920;
    comp.height = 1080;
    let cam = comp.camera_basis(0.0);
    // Centre of comp projects to centre of frame.
    let (x, y, z) = cam.project_world(Vec3::new(960.0, 540.0, 0.0), 1920.0, 1080.0);
    assert!(approx(x, 960.0, 1e-6) && approx(y, 540.0, 1e-6));
    assert!(z > 0.0);
    // A point 100px right at z=0 moves 100px; the same point deeper
    // (z=1000) moves less: parallax.
    let (near_x, _, _) = cam.project_world(Vec3::new(1060.0, 540.0, 0.0), 1920.0, 1080.0);
    let (far_x, _, _) = cam.project_world(Vec3::new(1060.0, 540.0, 1000.0), 1920.0, 1080.0);
    assert!(approx(near_x - 960.0, 100.0, 0.5));
    assert!(far_x - 960.0 < 80.0, "far offset {}", far_x - 960.0);
    // Zoom: 50mm on 1920 wide = 2666.7px.
    assert!(approx(zoom_for_focal(50.0, 1920.0), 2666.67, 0.1));
}

#[test]
fn json_roundtrip_and_missing_assets() {
    let (editor, _comp_id, _null, _solid) = project_with_layers();
    let dir = std::env::temp_dir().join("kasane-core-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("roundtrip.kasane");
    kasane_core::io::save_project(&editor.project, &path).unwrap();
    let loaded = kasane_core::io::load_project(&path).unwrap();
    assert_eq!(loaded.name, editor.project.name);
    assert_eq!(loaded.compositions.len(), 1);
    assert_eq!(loaded.compositions[0].layers.len(), 2);
    assert!(kasane_core::io::missing_assets(&loaded).is_empty());

    let mut with_asset = loaded.clone();
    with_asset.assets.push(Asset {
        id: 999,
        name: "missing.png".into(),
        path: "/nonexistent/missing.png".into(),
        kind: AssetKind::Image,
        width: 10,
        height: 10,
        duration_sec: 0.0,
        fps: 0.0,
        has_audio: false,
    });
    assert_eq!(kasane_core::io::missing_assets(&with_asset).len(), 1);
}

#[test]
fn time_remap_source_frame() {
    let (mut editor, comp_id, _null, solid) = project_with_layers();
    let comp = editor.project.comp_mut(comp_id).unwrap();
    let layer = comp.layer_mut(solid).unwrap();
    layer.in_frame = 10.0;
    layer.start_offset = 5.0;
    assert!(approx(layer.source_frame_at(20.0), 15.0, 1e-9));
    layer.time_remap_enabled = true;
    layer.time_remap = Property::animated(&[(0.0, 0.0), (30.0, 10.0)]); // slow motion
    assert!(approx(layer.source_frame_at(30.0), 10.0, 1e-9));
    assert!(approx(layer.source_frame_at(15.0), 5.0, 1e-9));
}

#[test]
fn effect_param_defs_cover_all_kinds() {
    for kind in EffectKind::ALL {
        let e = Effect::new(1, kind);
        assert_eq!(e.params.len(), kind.param_defs().len());
        assert!(!kind.label().is_empty());
    }
}

#[test]
fn relative_asset_paths_roundtrip() {
    // Regression: demo generated into a relative dir stored
    // "demo-out/character.png" in demo-out/demo.kasane, which then
    // resolved to demo-out/demo-out/... on load.
    let dir = std::env::temp_dir().join("kasane-relative-test");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("img.png"), b"fake").unwrap();
    let mut project = Project::new("rel".into());
    project.assets.push(Asset {
        id: 42,
        name: "img.png".into(),
        path: dir.join("img.png").to_string_lossy().to_string(),
        kind: AssetKind::Image,
        width: 1,
        height: 1,
        duration_sec: 0.0,
        fps: 0.0,
        has_audio: false,
    });
    let path = dir.join("p.kasane");
    kasane_core::io::save_project(&project, &path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("\"img.png\""),
        "stored path should be bare relative: {text}"
    );
    let loaded = kasane_core::io::load_project(&path).unwrap();
    assert!(kasane_core::io::missing_assets(&loaded).is_empty());
}

#[test]
fn v01_project_json_still_loads() {
    // Minimal v0.1-shaped JSON: no solo/motion_blur/track_matte/
    // animator fields. Serde defaults must fill them.
    let json = r#"{
      "version": 1, "name": "old", "assets": [],
      "compositions": [{
        "id": 1, "name": "c", "width": 320, "height": 180, "fps": 30.0,
        "duration_frames": 60, "background": [0,0,0,1],
        "layers": [{
          "id": 2, "name": "t",
          "kind": {"Text": {"text": "あ", "font_family": "", "size": 48.0,
            "color": [1,1,1,1], "stroke_color": [0,0,0,1], "stroke_width": 0.0,
            "align": 1, "line_spacing": 1.2, "tracking": 0.0,
            "shadow_color": [0,0,0,0.6], "shadow_offset": [6,6], "shadow_blur": 4.0}},
          "visible": true, "locked": false, "is_3d": false, "parent": null,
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
          "time_remap": {"value":0,"animated":false,"keyframes":[]}
        }],
        "markers": [], "motion_blur_enabled": false,
        "shutter_angle": 180.0, "motion_blur_samples": 8
      }],
      "active_comp": 1, "next_id": 3
    }"#;
    let project: Project = serde_json::from_str(json).expect("v0.1 json loads");
    let layer = &project.compositions[0].layers[0];
    assert!(!layer.solo);
    assert!(layer.motion_blur);
    assert!(layer.track_matte.is_none());
}
