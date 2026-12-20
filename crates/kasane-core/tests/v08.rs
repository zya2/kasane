//! v0.8 core: mask keyframe interpolation (arc-length resample +
//! start-vertex alignment), variable feather, rotobrush data,
//! slow-mo mode, and old-JSON compatibility.
use kasane_core::*;

fn mask(shape: MaskShape) -> Mask {
    Mask {
        id: 1,
        name: "mask".into(),
        mode: MaskMode::Add,
        shape,
        feather: 0.0,
        enabled: true,
        expansion: 0.0,
        keyframes: Vec::new(),
        vertex_feathers: Vec::new(),
    }
}

fn path(points: &[(f64, f64)]) -> MaskShape {
    MaskShape::Path {
        points: points
            .iter()
            .map(|&(x, y)| ([x, y], [0.0, 0.0], [0.0, 0.0]))
            .collect(),
        closed: true,
    }
}

fn bbox(poly: &[(f64, f64)]) -> (f64, f64, f64, f64) {
    poly.iter().fold(
        (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
        |(x0, y0, x1, y1), &(x, y)| (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
    )
}

fn area(poly: &[(f64, f64)]) -> f64 {
    let n = poly.len();
    let sum: f64 = (0..n)
        .map(|i| {
            let (ax, ay) = poly[i];
            let (bx, by) = poly[(i + 1) % n];
            ax * by - bx * ay
        })
        .sum();
    (sum / 2.0).abs()
}

#[test]
fn static_mask_evaluates_to_polygon() {
    let m = mask(MaskShape::Rect { x: 10.0, y: 20.0, w: 100.0, h: 50.0 });
    let ev = m.eval_at(123.0);
    assert_eq!(ev.polygon.len(), 4);
    assert_eq!(ev.vertex_feathers.len(), 4);
    assert_eq!(bbox(&ev.polygon), (10.0, 20.0, 110.0, 70.0));

    let m = mask(MaskShape::Ellipse { x: 0.0, y: 0.0, w: 100.0, h: 60.0 });
    let ev = m.eval_at(0.0);
    assert_eq!(ev.polygon.len(), 48);
    assert_eq!(ev.vertex_feathers.len(), 48);
}

#[test]
fn interpolation_between_different_vertex_counts() {
    // Rect (4 vertices) -> ellipse (48): resampled to 48.
    let mut m = mask(MaskShape::Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 });
    m.set_keyframe(0.0);
    m.shape = MaskShape::Ellipse { x: 100.0, y: 0.0, w: 100.0, h: 100.0 };
    m.feather = 20.0;
    m.set_keyframe(10.0);

    // Ends are held outside the range, unresampled.
    assert_eq!(m.eval_at(-5.0).polygon.len(), 4);
    assert_eq!(m.eval_at(99.0).polygon.len(), 48);
    assert_eq!(bbox(&m.eval_at(-5.0).polygon), (0.0, 0.0, 100.0, 100.0));

    let mid = m.eval_at(5.0);
    assert_eq!(mid.polygon.len(), 48);
    assert_eq!(mid.vertex_feathers.len(), 48);
    // Halfway between the two shapes: bbox centre x ~100.
    let (x0, _, x1, _) = bbox(&mid.polygon);
    assert!((x0 - 50.0).abs() < 2.0, "mid x0 {x0}");
    assert!((x1 - 150.0).abs() < 2.0, "mid x1 {x1}");
    // Feather interpolates too.
    assert!((mid.feather - 10.0).abs() < 1e-9);
    assert!(mid.vertex_feathers.iter().all(|f| (f - 10.0).abs() < 1e-9));
}

#[test]
fn interpolation_aligns_start_vertices() {
    // Same square, but the second keyframe starts at the
    // opposite corner and is shifted +10 in x. Without rotation
    // alignment the midpoint would collapse into a bowtie.
    let mut m = mask(path(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]));
    m.set_keyframe(0.0);
    m.shape = path(&[(110.0, 100.0), (10.0, 100.0), (10.0, 0.0), (110.0, 0.0)]);
    m.set_keyframe(10.0);

    let mid = m.eval_at(5.0);
    let (x0, y0, x1, y1) = bbox(&mid.polygon);
    assert!((x0 - 5.0).abs() < 1.0, "x0 {x0}");
    assert!((x1 - 105.0).abs() < 1.0, "x1 {x1}");
    assert!((y0 - 0.0).abs() < 1.0, "y0 {y0}");
    assert!((y1 - 100.0).abs() < 1.0, "y1 {y1}");
    assert!(area(&mid.polygon) > 9000.0, "area {}", area(&mid.polygon));
}

#[test]
fn vertex_feathers_interpolate_per_vertex() {
    let mut m = mask(path(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]));
    m.vertex_feathers = vec![0.0, 40.0, 0.0, 40.0];
    m.set_keyframe(0.0);
    m.vertex_feathers = vec![40.0, 0.0, 40.0, 0.0];
    m.set_keyframe(10.0);

    // Static-style evaluation at the keyframe keeps the spread.
    let at0 = m.eval_at(0.0);
    let max0 = at0.vertex_feathers.iter().copied().fold(0.0, f64::max);
    assert!(max0 > 39.0, "keyframe vertex feather max {max0}");

    // Midpoint: every vertex feather is halfway (20).
    let mid = m.eval_at(5.0);
    assert_eq!(mid.vertex_feathers.len(), mid.polygon.len());
    assert!(
        mid.vertex_feathers.iter().all(|f| (f - 20.0).abs() < 2.0),
        "mid feathers {:?}",
        &mid.vertex_feathers[..4]
    );
}

#[test]
fn set_and_remove_keyframe() {
    let mut m = mask(MaskShape::Rect { x: 0.0, y: 0.0, w: 10.0, h: 10.0 });
    m.set_keyframe(10.0);
    m.shape = MaskShape::Rect { x: 50.0, y: 0.0, w: 10.0, h: 10.0 };
    m.set_keyframe(0.0);
    // Sorted by frame.
    assert_eq!(m.keyframes.iter().map(|k| k.frame).collect::<Vec<_>>(), vec![0.0, 10.0]);
    // Same frame replaces instead of duplicating.
    m.shape = MaskShape::Rect { x: 90.0, y: 0.0, w: 10.0, h: 10.0 };
    m.feather = 7.0;
    m.set_keyframe(10.0);
    assert_eq!(m.keyframes.len(), 2);
    assert_eq!(m.keyframes[1].feather, 7.0);
    assert_eq!(bbox(&m.eval_at(10.0).polygon).0, 90.0);

    assert!(m.remove_keyframe(0.0));
    assert!(!m.remove_keyframe(0.0));
    assert_eq!(m.keyframes.len(), 1);
    assert!(m.remove_keyframe(10.0));
    // Back to static evaluation.
    assert_eq!(bbox(&m.eval_at(3.0).polygon).0, 90.0);
}

fn stroke(frame: f64, erase: bool) -> RotoStroke {
    RotoStroke {
        frame,
        points: vec![[10.0, 10.0], [50.0, 10.0]],
        radius: 8.0,
        erase,
        feather: 0.0,
    }
}

#[test]
fn roto_strokes_at_and_propagate() {
    let mut roto = RotoData::default();
    assert!(!roto.enabled);
    assert!(roto.strokes_at(100.0).is_empty());
    assert_eq!(roto.propagate_to(10.0), 0);

    roto.enabled = true;
    roto.strokes.push(stroke(10.0, false));
    roto.strokes.push(stroke(10.0, true));
    roto.strokes.push(stroke(30.0, false));

    // Before the first keyframe: nothing. Between: previous
    // keyframe holds. At/after 30: the 30 group.
    assert!(roto.strokes_at(9.0).is_empty());
    assert_eq!(roto.strokes_at(10.0).len(), 2);
    assert_eq!(roto.strokes_at(29.0).len(), 2);
    assert_eq!(roto.strokes_at(30.0).len(), 1);
    assert_eq!(roto.strokes_at(1000.0).len(), 1);
    assert_eq!(roto.keyframe_frames(), vec![10.0, 30.0]);

    // Propagate the 30 keyframe forward to 40.
    assert_eq!(roto.propagate_to(40.0), 1);
    assert_eq!(roto.strokes_at(40.0).len(), 1);
    assert_eq!(roto.strokes_at(40.0)[0].frame, 40.0);
    assert_eq!(roto.keyframe_frames(), vec![10.0, 30.0, 40.0]);

    // Propagating onto an existing keyframe replaces it with
    // the previous keyframe's strokes (10's two strokes -> 30).
    assert_eq!(roto.propagate_to(30.0), 2);
    assert_eq!(roto.strokes_at(30.0).len(), 2);
    // No earlier keyframe than the first.
    assert_eq!(roto.propagate_to(10.0), 0);
}

#[test]
fn slowmo_mode_defaults_and_labels() {
    assert_eq!(SlowMoMode::default(), SlowMoMode::Off);
    assert_eq!(SlowMoMode::Off.label(), "オフ");
    assert_eq!(SlowMoMode::FrameBlend.label(), "フレームブレンド");
    assert_eq!(SlowMoMode::OpticalFlow.label(), "オプティカルフロー");
}

#[test]
fn old_json_without_v08_fields_loads() {
    let mut project = Project::new("compat".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(
        0,
        "solid".into(),
        LayerKind::Solid { color: [1.0, 0.0, 0.0, 1.0], width: 100, height: 100 },
        &comp,
    );
    layer.id = project.alloc_id();
    layer.masks.push(mask(MaskShape::Rect { x: 0.0, y: 0.0, w: 50.0, h: 50.0 }));
    project.comp_mut(comp_id).unwrap().layers.push(layer);

    let mut value = serde_json::to_value(&project).unwrap();
    // Strip every v0.8 field to simulate a v0.7 file.
    let layers = value["compositions"][0]["layers"].as_array_mut().unwrap();
    for layer in layers.iter_mut() {
        let obj = layer.as_object_mut().unwrap();
        obj.remove("roto");
        obj.remove("slowmo");
        for mask in obj["masks"].as_array_mut().unwrap() {
            let mask = mask.as_object_mut().unwrap();
            mask.remove("expansion");
            mask.remove("keyframes");
            mask.remove("vertex_feathers");
        }
    }
    let loaded: Project = serde_json::from_value(value).unwrap();
    let layer = &loaded.compositions[0].layers[0];
    assert!(!layer.roto.enabled);
    assert!(layer.roto.strokes.is_empty());
    assert_eq!(layer.slowmo, SlowMoMode::Off);
    let mask = &layer.masks[0];
    assert_eq!(mask.expansion, 0.0);
    assert!(mask.keyframes.is_empty());
    assert!(mask.vertex_feathers.is_empty());
    // And it still evaluates.
    assert_eq!(mask.eval_at(0.0).polygon.len(), 4);
}

#[test]
fn v08_fields_round_trip_through_json() {
    let mut m = mask(path(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]));
    m.expansion = -12.5;
    m.vertex_feathers = vec![1.0, 2.0, 3.0, 4.0];
    m.set_keyframe(3.0);
    let json = serde_json::to_string(&m).unwrap();
    let back: Mask = serde_json::from_str(&json).unwrap();
    assert_eq!(back, m);

    // RotoStroke feather is optional in JSON.
    let stroke: RotoStroke = serde_json::from_str(
        r#"{"frame":5.0,"points":[[1,2]],"radius":9.0,"erase":false}"#,
    )
    .unwrap();
    assert_eq!(stroke.feather, 0.0);
}
