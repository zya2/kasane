//! v0.8 render: SDF mask evaluation (keyframe interpolation,
//! expansion, per-vertex feather) and the rotobrush matte.
//! Solid is 200x100 centred at (160, 90): comp x 60..260,
//! y 40..140; layer-local (0,0) is comp (60, 40).
use kasane_core::*;
use kasane_render::{render_frame, Frame, RenderOptions, SourceProvider};

struct NullProvider;
impl SourceProvider for NullProvider {
    fn layer_frame(
        &mut self,
        _p: &Project,
        _c: &Composition,
        _l: &Layer,
        _t: f64,
    ) -> Option<std::sync::Arc<Frame>> {
        None
    }
}

fn base() -> (Project, Id, Id) {
    let mut project = Project::new("v08".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.width = 320;
        comp.height = 180;
        comp.duration_frames = 60;
        comp.background = [0.0, 0.0, 0.0, 1.0];
    }
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(
        0,
        "white".into(),
        LayerKind::Solid { color: [1.0, 1.0, 1.0, 1.0], width: 200, height: 100 },
        &comp,
    );
    layer.id = project.alloc_id();
    layer.transform.anchor = [Property::new(100.0), Property::new(50.0), Property::new(0.0)];
    layer.transform.position = [Property::new(160.0), Property::new(90.0), Property::new(0.0)];
    let id = layer.id;
    project.comp_mut(comp_id).unwrap().layers.insert(0, layer);
    (project, comp_id, id)
}

fn render(project: &Project, comp_id: Id, t: f64) -> Frame {
    render_frame(project, comp_id, t, &mut NullProvider, RenderOptions::default()).unwrap()
}

fn rect_mask(x: f64, w: f64) -> Mask {
    Mask {
        id: 900,
        name: "mask".into(),
        mode: MaskMode::Add,
        shape: MaskShape::Rect { x, y: 0.0, w, h: 100.0 },
        feather: 0.0,
        enabled: true,
        expansion: 0.0,
        keyframes: Vec::new(),
        vertex_feathers: Vec::new(),
    }
}

fn layer_mut<'a>(project: &'a mut Project, comp_id: Id, id: Id) -> &'a mut Layer {
    project.comp_mut(comp_id).unwrap().layer_mut(id).unwrap()
}

#[test]
fn interpolated_mask_renders_mid_shape() {
    let (mut p, c, id) = base();
    let mut m = rect_mask(0.0, 100.0);
    m.set_keyframe(0.0);
    m.shape = MaskShape::Rect { x: 100.0, y: 0.0, w: 100.0, h: 100.0 };
    m.set_keyframe(10.0);
    layer_mut(&mut p, c, id).masks.push(m);

    // t=0: left half (comp 60..160) visible.
    let f = render(&p, c, 0.0);
    assert!(f.pixel(100, 90)[0] > 0.9, "t0 left {:?}", f.pixel(100, 90));
    assert!(f.pixel(220, 90)[0] < 0.1, "t0 right {:?}", f.pixel(220, 90));
    // t=5: mask slid to local 50..150 (comp 110..210).
    let f = render(&p, c, 5.0);
    assert!(f.pixel(85, 90)[0] < 0.1, "t5 left cut {:?}", f.pixel(85, 90));
    assert!(f.pixel(160, 90)[0] > 0.9, "t5 centre {:?}", f.pixel(160, 90));
    assert!(f.pixel(235, 90)[0] < 0.1, "t5 right cut {:?}", f.pixel(235, 90));
    // t=10 and back to t=0: no stale mutated-source cache.
    let f = render(&p, c, 10.0);
    assert!(f.pixel(100, 90)[0] < 0.1, "t10 left {:?}", f.pixel(100, 90));
    assert!(f.pixel(220, 90)[0] > 0.9, "t10 right {:?}", f.pixel(220, 90));
    let f = render(&p, c, 0.0);
    assert!(f.pixel(100, 90)[0] > 0.9, "t0 again {:?}", f.pixel(100, 90));
}

#[test]
fn mask_expansion_grows_and_shrinks() {
    let (mut p, c, id) = base();
    // Mask local 50..150 (comp 110..210).
    layer_mut(&mut p, c, id).masks.push(rect_mask(50.0, 100.0));
    let f = render(&p, c, 0.0);
    assert!(f.pixel(90, 90)[0] < 0.1);
    assert!(f.pixel(160, 90)[0] > 0.9);
    assert!(f.pixel(230, 90)[0] < 0.1);

    // +30 expansion: comp 80..240.
    layer_mut(&mut p, c, id).masks[0].expansion = 30.0;
    let f = render(&p, c, 0.0);
    assert!(f.pixel(90, 90)[0] > 0.9, "expanded left {:?}", f.pixel(90, 90));
    assert!(f.pixel(230, 90)[0] > 0.9, "expanded right {:?}", f.pixel(230, 90));
    assert!(f.pixel(70, 90)[0] < 0.1, "beyond expansion {:?}", f.pixel(70, 90));

    // -30 expansion: comp 140..180.
    layer_mut(&mut p, c, id).masks[0].expansion = -30.0;
    let f = render(&p, c, 0.0);
    assert!(f.pixel(120, 90)[0] < 0.1, "shrunk left {:?}", f.pixel(120, 90));
    assert!(f.pixel(160, 90)[0] > 0.9, "shrunk centre {:?}", f.pixel(160, 90));
    assert!(f.pixel(200, 90)[0] < 0.1, "shrunk right {:?}", f.pixel(200, 90));
}

#[test]
fn subtract_mask_with_expansion() {
    let (mut p, c, id) = base();
    let mut m = rect_mask(75.0, 50.0);
    m.mode = MaskMode::Subtract;
    m.expansion = 25.0; // hole grows to local 50..150
    layer_mut(&mut p, c, id).masks.push(m);
    let f = render(&p, c, 0.0);
    assert!(f.pixel(100, 90)[0] > 0.9, "local 40 kept {:?}", f.pixel(100, 90));
    assert!(f.pixel(120, 90)[0] < 0.1, "local 60 in hole {:?}", f.pixel(120, 90));
    assert!(f.pixel(160, 90)[0] < 0.1, "centre in hole {:?}", f.pixel(160, 90));
    assert!(f.pixel(220, 90)[0] > 0.9, "local 160 kept {:?}", f.pixel(220, 90));
}

#[test]
fn sdf_feather_is_centred_on_edge() {
    let (mut p, c, id) = base();
    let mut m = rect_mask(50.0, 100.0);
    m.feather = 40.0;
    layer_mut(&mut p, c, id).masks.push(m);
    let f = render(&p, c, 0.0);
    // Edge at comp 110: alpha ~0.5 there, 0 at 20px outside
    // (comp 90), 1 at 20px inside (comp 130).
    let edge = f.pixel(110, 90)[0];
    assert!((0.35..0.65).contains(&edge), "edge alpha {edge}");
    assert!(f.pixel(90, 90)[0] < 0.05, "outside {:?}", f.pixel(90, 90));
    assert!(f.pixel(130, 90)[0] > 0.95, "inside {:?}", f.pixel(130, 90));
}

#[test]
fn per_vertex_feather_differs_by_edge() {
    let (mut p, c, id) = base();
    // Path rect local 50..150 x 0..100; left vertices feather 0
    // (sharp), right vertices feather 60 (soft).
    let points = [(50.0, 0.0), (150.0, 0.0), (150.0, 100.0), (50.0, 100.0)]
        .iter()
        .map(|&(x, y)| ([x, y], [0.0, 0.0], [0.0, 0.0]))
        .collect();
    let mut m = rect_mask(50.0, 100.0);
    m.shape = MaskShape::Path { points, closed: true };
    m.vertex_feathers = vec![0.0, 60.0, 60.0, 0.0];
    layer_mut(&mut p, c, id).masks.push(m);
    let f = render(&p, c, 0.0);
    // 15px outside the sharp left edge (local 35, comp 95): cut.
    assert!(f.pixel(95, 90)[0] < 0.05, "sharp outside {:?}", f.pixel(95, 90));
    // 15px inside the sharp left edge (local 65, comp 125): full.
    assert!(f.pixel(125, 90)[0] > 0.95, "sharp inside {:?}", f.pixel(125, 90));
    // 15px outside the soft right edge (local 165, comp 225):
    // alpha = 0.5 - 15/60 = 0.25.
    let soft_out = f.pixel(225, 90)[0];
    assert!((0.15..0.35).contains(&soft_out), "soft outside {soft_out}");
    // 15px inside the soft right edge (local 135, comp 195): 0.75.
    let soft_in = f.pixel(195, 90)[0];
    assert!((0.65..0.85).contains(&soft_in), "soft inside {soft_in}");
}

fn roto_stroke(frame: f64, points: Vec<[f64; 2]>, radius: f64, erase: bool) -> RotoStroke {
    RotoStroke { frame, points, radius, erase, feather: 0.0 }
}

#[test]
fn roto_paint_keeps_only_painted_region() {
    let (mut p, c, id) = base();
    let layer = layer_mut(&mut p, c, id);
    layer.roto.enabled = true;
    // Dot at local centre (100, 50), radius 30.
    layer.roto.strokes.push(roto_stroke(0.0, vec![[100.0, 50.0]], 30.0, false));
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[0] > 0.9, "painted centre {:?}", f.pixel(160, 90));
    assert!(f.pixel(185, 90)[0] > 0.9, "inside brush {:?}", f.pixel(185, 90));
    assert!(f.pixel(100, 90)[0] < 0.1, "unpainted {:?}", f.pixel(100, 90));
    assert!(f.pixel(160, 50)[0] < 0.1, "unpainted above {:?}", f.pixel(160, 50));
}

#[test]
fn roto_polyline_and_feather() {
    let (mut p, c, id) = base();
    let layer = layer_mut(&mut p, c, id);
    layer.roto.enabled = true;
    let mut stroke = roto_stroke(0.0, vec![[20.0, 50.0], [180.0, 50.0]], 10.0, false);
    stroke.feather = 20.0;
    layer.roto.strokes.push(stroke);
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[0] > 0.9, "on the line {:?}", f.pixel(160, 90));
    // 10px above the line = at the brush radius: coverage ~0.5.
    let edge = f.pixel(160, 80)[0];
    assert!((0.3..0.7).contains(&edge), "feather edge {edge}");
    // 30px above: outside radius + feather/2.
    assert!(f.pixel(160, 60)[0] < 0.05, "far above {:?}", f.pixel(160, 60));
}

#[test]
fn roto_erase_cuts_paint_and_standalone() {
    // Paint + erase: donut.
    let (mut p, c, id) = base();
    let layer = layer_mut(&mut p, c, id);
    layer.roto.enabled = true;
    layer.roto.strokes.push(roto_stroke(0.0, vec![[100.0, 50.0]], 80.0, false));
    layer.roto.strokes.push(roto_stroke(0.0, vec![[100.0, 50.0]], 20.0, true));
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[0] < 0.1, "erased centre {:?}", f.pixel(160, 90));
    assert!(f.pixel(210, 90)[0] > 0.9, "painted ring {:?}", f.pixel(210, 90));
    assert!(f.pixel(70, 50)[0] < 0.1, "outside paint {:?}", f.pixel(70, 50));

    // Erase only: everything else survives.
    let (mut p, c, id) = base();
    let layer = layer_mut(&mut p, c, id);
    layer.roto.enabled = true;
    layer.roto.strokes.push(roto_stroke(0.0, vec![[100.0, 50.0]], 30.0, true));
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[0] < 0.1, "erased centre {:?}", f.pixel(160, 90));
    assert!(f.pixel(80, 60)[0] > 0.9, "kept corner {:?}", f.pixel(80, 60));
}

#[test]
fn roto_keyframes_hold_and_propagate() {
    let (mut p, c, id) = base();
    {
        let layer = layer_mut(&mut p, c, id);
        layer.roto.enabled = true;
        layer.roto.strokes.push(roto_stroke(10.0, vec![[100.0, 50.0]], 30.0, false));
        assert_eq!(layer.roto.propagate_to(20.0), 1);
    }
    // Before the first keyframe the matte does not apply yet.
    let f = render(&p, c, 0.0);
    assert!(f.pixel(100, 90)[0] > 0.9, "before keyframe {:?}", f.pixel(100, 90));
    // At the keyframe and on the propagated frame it cuts.
    for t in [10.0, 15.0, 20.0, 25.0] {
        let f = render(&p, c, t);
        assert!(f.pixel(160, 90)[0] > 0.9, "t{t} centre {:?}", f.pixel(160, 90));
        assert!(f.pixel(100, 90)[0] < 0.1, "t{t} unpainted {:?}", f.pixel(100, 90));
    }
    // Back before the keyframe: no stale cache.
    let f = render(&p, c, 0.0);
    assert!(f.pixel(100, 90)[0] > 0.9, "t0 again {:?}", f.pixel(100, 90));
}

#[test]
fn roto_disabled_is_ignored() {
    let (mut p, c, id) = base();
    let layer = layer_mut(&mut p, c, id);
    layer.roto.enabled = false;
    layer.roto.strokes.push(roto_stroke(0.0, vec![[100.0, 50.0]], 30.0, false));
    let f = render(&p, c, 0.0);
    assert!(f.pixel(100, 90)[0] > 0.9, "disabled roto {:?}", f.pixel(100, 90));
}
