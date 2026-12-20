use kasane_core::expr::*;
use kasane_core::*;

fn setup() -> (Project, Id, Id, Id) {
    let mut project = Project::new("expr".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp(comp_id).unwrap().clone();
    let mut parent = Layer::new(0, "親".into(), LayerKind::Null, &comp);
    parent.id = project.alloc_id();
    parent.transform.position[0] = Property::new(500.0);
    let parent_id = parent.id;
    let mut child = Layer::new(0, "子".into(), LayerKind::Null, &comp);
    child.id = project.alloc_id();
    child.parent = Some(parent_id);
    child.transform.position[0] = Property::animated(&[(0.0, 0.0), (30.0, 300.0)]);
    let child_id = child.id;
    let c = project.comp_mut(comp_id).unwrap();
    c.layers.push(child);
    c.layers.push(parent);
    (project, comp_id, parent_id, child_id)
}

fn set_expr(project: &mut Project, comp_id: Id, layer_id: Id, path: PropPath, src: &str) {
    let layer = project.comp_mut(comp_id).unwrap().layer_mut(layer_id).unwrap();
    layer.prop_mut(path).unwrap().expression = Some(src.into());
}

#[test]
fn time_value_and_math() {
    let (mut p, comp, _parent, child) = setup();
    set_expr(&mut p, comp, child, PropPath::Position(0), "value + time * 60");
    // t=30 frames @30fps: value 300 + 1s*60
    let v = eval_property(&p, comp, child, PropPath::Position(0), 30.0).unwrap();
    assert!((v - 360.0).abs() < 1e-9, "{v}");
    set_expr(&mut p, comp, child, PropPath::Position(0), "clamp(linear(frame, 0, 30, 0, 100), 0, 50)");
    let v = eval_property(&p, comp, child, PropPath::Position(0), 30.0).unwrap();
    assert!((v - 50.0).abs() < 1e-9);
}

#[test]
fn wiggle_is_deterministic_and_bounded() {
    let (mut p, comp, _parent, child) = setup();
    set_expr(&mut p, comp, child, PropPath::Position(0), "wiggle(2, 30)");
    let a = eval_property(&p, comp, child, PropPath::Position(0), 17.0).unwrap();
    let b = eval_property(&p, comp, child, PropPath::Position(0), 17.0).unwrap();
    assert_eq!(a, b);
    let base = 170.0;
    assert!((a - base).abs() <= 30.0, "{a}");
    // Varies over time.
    let vals: Vec<f64> = (0..30)
        .map(|t| eval_property(&p, comp, child, PropPath::Position(0), t as f64).unwrap())
        .collect();
    assert!(vals.iter().any(|v| (v - vals[0]).abs() > 1.0));
}

#[test]
fn loop_out_cycle_and_pingpong() {
    let (mut p, comp, _parent, child) = setup();
    set_expr(&mut p, comp, child, PropPath::Position(0), "loopOut(\"cycle\")");
    // Keyframes 0->300 over 30f; at 45f cycles to 15f = 150.
    let v = eval_property(&p, comp, child, PropPath::Position(0), 45.0).unwrap();
    assert!((v - 150.0).abs() < 1e-9, "{v}");
    set_expr(&mut p, comp, child, PropPath::Position(0), "loopOut(\"pingpong\")");
    let v = eval_property(&p, comp, child, PropPath::Position(0), 45.0).unwrap();
    assert!((v - 150.0).abs() < 1e-9, "{v}");
    let v = eval_property(&p, comp, child, PropPath::Position(0), 60.0).unwrap();
    assert!((v - 0.0).abs() < 1e-9, "{v}");
}

#[test]
fn parent_and_layer_references() {
    let (mut p, comp, _parent, child) = setup();
    set_expr(&mut p, comp, child, PropPath::Position(1), "parent.position.x + 10");
    let v = eval_property(&p, comp, child, PropPath::Position(1), 0.0).unwrap();
    assert!((v - 510.0).abs() < 1e-9);
    set_expr(&mut p, comp, child, PropPath::Position(1), "layer(\"親\").position.x * 2");
    let v = eval_property(&p, comp, child, PropPath::Position(1), 0.0).unwrap();
    assert!((v - 1000.0).abs() < 1e-9);
}

#[test]
fn cycle_is_reported_not_recursed() {
    let (mut p, comp, parent, child) = setup();
    set_expr(&mut p, comp, child, PropPath::Position(0), "layer(\"親\").position.x");
    set_expr(&mut p, comp, parent, PropPath::Position(0), "layer(\"子\").position.x");
    let err = eval_property(&p, comp, child, PropPath::Position(0), 0.0).unwrap_err();
    assert!(err.contains("循環"), "{err}");
    // Baking falls back instead of panicking.
    let baked = project_with_expressions(&p, comp, 0.0);
    assert!(baked.comp(comp).is_some());
}

#[test]
fn validation_catches_errors() {
    assert!(validate_expression("wiggle(2, 30)").is_ok());
    assert!(validate_expression("loopOut(\"cycle\")").is_ok());
    assert!(validate_expression("parent.position.x + sin(time)").is_ok());
    assert!(validate_expression("wiggle(2,").is_err());
    assert!(validate_expression("unknownFn(1)").is_err());
    assert!(validate_expression("bogus + 1").is_err());
    assert!(validate_expression("").is_err());
    let (mut p, comp, _parent, child) = setup();
    set_expr(&mut p, comp, child, PropPath::Position(0), "1 / 0");
    assert!(eval_property(&p, comp, child, PropPath::Position(0), 0.0).is_err());
}

#[test]
fn baking_applies_to_clone_only() {
    let (mut p, comp, _parent, child) = setup();
    set_expr(&mut p, comp, child, PropPath::Position(0), "value + 100");
    let baked = project_with_expressions(&p, comp, 30.0);
    let layer = baked.comp(comp).unwrap().layer(child).unwrap();
    assert!((layer.transform.position[0].eval(30.0) - 400.0).abs() < 1e-9);
    // Original untouched.
    let orig = p.comp(comp).unwrap().layer(child).unwrap();
    assert!(orig.transform.position[0].expression.is_some());
}
