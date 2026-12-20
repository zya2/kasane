use kasane_core::*;
use kasane_render::{render_frame, Frame, RenderOptions, SourceProvider};

struct NullProvider;
impl SourceProvider for NullProvider {
    fn layer_frame(&mut self, _p: &Project, _c: &Composition, _l: &Layer, _t: f64)
        -> Option<std::sync::Arc<Frame>> { None }
}

fn base() -> (Project, Id) {
    let mut project = Project::new("v03".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp_mut(comp_id).unwrap();
    comp.width = 320;
    comp.height = 180;
    comp.duration_frames = 90;
    comp.background = [0.0, 0.0, 0.0, 1.0];
    (project, comp_id)
}

fn add_layer(project: &mut Project, comp_id: Id, name: &str, kind: LayerKind, pos: (f64, f64)) -> Id {
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(0, name.into(), kind, &comp);
    layer.id = project.alloc_id();
    layer.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(0.0)];
    let id = layer.id;
    project.comp_mut(comp_id).unwrap().layers.insert(0, layer);
    id
}

fn add_solid(p: &mut Project, c: Id, color: [f64; 4], w: u32, h: u32, pos: (f64, f64)) -> Id {
    let id = add_layer(p, c, "solid", LayerKind::Solid { color, width: w, height: h }, pos);
    let l = p.comp_mut(c).unwrap().layer_mut(id).unwrap();
    l.transform.anchor = [Property::new(w as f64 / 2.0), Property::new(h as f64 / 2.0), Property::new(0.0)];
    id
}

fn add_effect(p: &mut Project, c: Id, layer: Id, kind: EffectKind) -> Id {
    let eid = p.alloc_id();
    p.comp_mut(c).unwrap().layer_mut(layer).unwrap().effects.push(Effect::new(eid, kind));
    eid
}

fn render(p: &Project, c: Id, t: f64) -> Frame {
    render_frame(p, c, t, &mut NullProvider, RenderOptions::default()).unwrap()
}

#[test]
fn chroma_key_removes_green_keeps_red() {
    let (mut p, c) = base();
    // Background blue, foreground green with a red centre square
    // simulated by two solids: green full, red small on top is
    // wrong order for keying; instead key the green layer over blue.
    add_solid(&mut p, c, [0.0, 0.0, 1.0, 1.0], 320, 180, (160.0, 90.0));
    let green = add_solid(&mut p, c, [0.0, 1.0, 0.0, 1.0], 200, 120, (160.0, 90.0));
    add_effect(&mut p, c, green, EffectKind::ChromaKey);
    let f = render(&p, c, 0.0);
    let centre = f.pixel(160, 90);
    assert!(centre[2] > 0.8 && centre[1] < 0.3, "keyed to blue: {centre:?}");
}

#[test]
fn luma_and_hue_keys() {
    let (mut p, c) = base();
    add_solid(&mut p, c, [0.0, 0.0, 1.0, 1.0], 320, 180, (160.0, 90.0));
    let dark = add_solid(&mut p, c, [0.05, 0.05, 0.05, 1.0], 200, 120, (160.0, 90.0));
    add_effect(&mut p, c, dark, EffectKind::LumaKey);
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[2] > 0.8, "dark keyed out: {:?}", f.pixel(160, 90));

    let (mut p, c) = base();
    add_solid(&mut p, c, [0.0, 0.0, 1.0, 1.0], 320, 180, (160.0, 90.0));
    let green = add_solid(&mut p, c, [0.0, 1.0, 0.0, 1.0], 200, 120, (160.0, 90.0));
    add_effect(&mut p, c, green, EffectKind::HueKey);
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[2] > 0.8, "green hue keyed: {:?}", f.pixel(160, 90));
}

#[test]
fn extrude_adds_side_pixels() {
    let (mut p, c) = base();
    let red = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 80, 80, (160.0, 90.0));
    let before = render(&p, c, 0.0);
    add_effect(&mut p, c, red, EffectKind::Extrude);
    let after = render(&p, c, 0.0);
    let count = |f: &Frame| f.px.chunks_exact(4).filter(|px| px[0] + px[1] + px[2] > 0.15).count();
    assert!(count(&after) > count(&before) + 500, "extrude grows silhouette");
}

#[test]
fn corner_pin_and_mesh_warp_move_pixels() {
    let (mut p, c) = base();
    let red = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 200, 120, (160.0, 90.0));
    let eid = add_effect(&mut p, c, red, EffectKind::CornerPin);
    // Pull top-left corner right/down.
    let l = p.comp_mut(c).unwrap().layer_mut(red).unwrap();
    let e = l.effects.iter_mut().find(|e| e.id == eid).unwrap();
    e.params[0].prop = Property::new(80.0);
    e.params[1].prop = Property::new(50.0);
    let f = render(&p, c, 0.0);
    assert!(f.pixel(70, 40)[0] < 0.2, "corner pulled away: {:?}", f.pixel(70, 40));
    assert!(f.pixel(200, 120)[0] > 0.8);

    let (mut p, c) = base();
    let red = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 200, 120, (160.0, 90.0));
    let eid = add_effect(&mut p, c, red, EffectKind::MeshWarp);
    let l = p.comp_mut(c).unwrap().layer_mut(red).unwrap();
    let e = l.effects.iter_mut().find(|e| e.id == eid).unwrap();
    e.params[8].prop = Property::new(60.0); // centre X offset
    let f = render(&p, c, 0.0);
    // Centre content shifted right: left-of-centre becomes empty-ish
    // relative to a plain render.
    let plain = {
        let (mut p2, c2) = base();
        add_solid(&mut p2, c2, [1.0, 0.0, 0.0, 1.0], 200, 120, (160.0, 90.0));
        render(&p2, c2, 0.0)
    };
    assert_ne!(f.px, plain.px);
}

#[test]
fn trim_path_draws_partial_outline() {
    let (mut p, c) = base();
    let mut shape = ShapeData::default();
    shape.shape = ShapeKind::Ellipse;
    shape.width = 160.0;
    shape.height = 160.0;
    shape.fill = [1.0, 1.0, 1.0, 1.0];
    shape.stroke = [1.0, 0.0, 0.0, 1.0];
    shape.stroke_width = 10.0;
    shape.trim_end = Property::animated(&[(0.0, 0.0), (30.0, 100.0)]);
    let id = add_layer(&mut p, c, "ring", LayerKind::Shape(shape), (160.0, 90.0));
    let l = p.comp_mut(c).unwrap().layer_mut(id).unwrap();
    l.transform.anchor = [Property::new(90.0), Property::new(90.0), Property::new(0.0)];
    let early = render(&p, c, 3.0);
    let late = render(&p, c, 30.0);
    let red_count = |f: &Frame| f.px.chunks_exact(4).filter(|px| px[0] > 0.7 && px[1] < 0.3).count();
    assert!(red_count(&late) > red_count(&early) + 200,
        "trim grows: {} -> {}", red_count(&early), red_count(&late));
}

#[test]
fn particles_deterministic_and_move() {
    let (mut p, c) = base();
    let id = add_layer(&mut p, c, "particles", LayerKind::Particles(ParticleData::default()), (160.0, 120.0));
    let l = p.comp_mut(c).unwrap().layer_mut(id).unwrap();
    l.transform.anchor = [Property::new(600.0), Property::new(600.0), Property::new(0.0)];
    let a = render(&p, c, 30.0);
    let b = render(&p, c, 30.0);
    assert_eq!(a.px, b.px, "same frame, same particles");
    let later = render(&p, c, 60.0);
    assert_ne!(a.px, later.px);
    let lit = a.px.chunks_exact(4).filter(|px| px[0] > 0.3).count();
    assert!(lit > 50, "particles visible: {lit}");
}

#[test]
fn radial_repeater_places_copies_around() {
    let (mut p, c) = base();
    let id = add_solid(&mut p, c, [1.0, 1.0, 0.0, 1.0], 30, 30, (160.0, 90.0));
    let l = p.comp_mut(c).unwrap().layer_mut(id).unwrap();
    l.repeater.enabled = true;
    l.repeater.mode = RepeaterMode::Radial;
    l.repeater.radial_count = 6;
    l.repeater.radial_radius = 70.0;
    let f = render(&p, c, 0.0);
    // Copy at angle 0 sits right of centre.
    assert!(f.pixel(230, 90)[0] > 0.7, "radial copy: {:?}", f.pixel(230, 90));
    assert!(f.pixel(90, 90)[0] > 0.7, "opposite copy");
}

#[test]
fn expression_moves_layer_in_render() {
    let (mut p, c) = base();
    let id = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 60, 60, (80.0, 90.0));
    let l = p.comp_mut(c).unwrap().layer_mut(id).unwrap();
    l.transform.position[0].expression = Some("value + frame * 2".into());
    let f0 = render(&p, c, 0.0);
    let f30 = render(&p, c, 30.0);
    assert!(f0.pixel(80, 90)[0] > 0.8);
    assert!(f30.pixel(140, 90)[0] > 0.8, "moved by expression");
    assert!(f30.pixel(80, 90)[0] < 0.2);
}

#[test]
fn freeze_frame_holds_source_time() {
    let (mut p, c) = base();
    // Precomp with a moving solid; freeze the precomp layer.
    let inner_id = p.alloc_id();
    let mut inner = Composition::new(inner_id, "inner".into());
    inner.width = 320;
    inner.height = 180;
    inner.duration_frames = 90;
    p.compositions.push(inner);
    let solid = add_solid(&mut p, inner_id, [1.0, 0.0, 0.0, 1.0], 60, 60, (60.0, 90.0));
    let l = p.comp_mut(inner_id).unwrap().layer_mut(solid).unwrap();
    l.transform.position[0] = Property::animated(&[(0.0, 60.0), (60.0, 260.0)]);
    let comp_layer = add_layer(&mut p, c, "precomp", LayerKind::Comp { comp: inner_id }, (160.0, 90.0));
    let l = p.comp_mut(c).unwrap().layer_mut(comp_layer).unwrap();
    l.transform.anchor = [Property::new(160.0), Property::new(90.0), Property::new(0.0)];
    l.freeze_enabled = true;
    l.freeze_frame = 0.0;
    let f = render(&p, c, 60.0);
    assert!(f.pixel(60, 90)[0] > 0.8, "frozen at start position");
    assert!(f.pixel(260, 90)[0] < 0.2);
}

#[test]
fn motion_blur_adjustment_only_affects_below() {
    // Invert adjustment between green (above) and red (below):
    // centre must stay green with and without motion blur.
    let build = |mb: bool| {
        let (mut p, c) = base();
        p.comp_mut(c).unwrap().motion_blur_enabled = mb;
        p.comp_mut(c).unwrap().motion_blur_samples = 4;
        add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 320, 180, (160.0, 90.0));
        let adj = add_layer(&mut p, c, "adj", LayerKind::Adjustment, (160.0, 90.0));
        add_effect(&mut p, c, adj, EffectKind::Invert);
        add_solid(&mut p, c, [0.0, 1.0, 0.0, 1.0], 100, 100, (160.0, 90.0));
        render(&p, c, 10.0).pixel(160, 90)
    };
    let plain = build(false);
    let blurred = build(true);
    assert!(plain[1] > 0.9, "{plain:?}");
    assert!(blurred[1] > 0.9 && blurred[0] < 0.1, "MB must not invert above: {blurred:?}");
}

#[test]
fn matte_source_is_not_drawn_normally() {
    let (mut p, c) = base();
    let matte = add_solid(&mut p, c, [1.0, 1.0, 1.0, 1.0], 160, 180, (80.0, 90.0));
    let top = add_solid(&mut p, c, [0.0, 1.0, 0.0, 1.0], 320, 180, (160.0, 90.0));
    // Matte source left visible on purpose (AE hides it in render).
    p.comp_mut(c).unwrap().layer_mut(top).unwrap().track_matte =
        Some(TrackMatte { layer: matte, mode: TrackMatteMode::Alpha, invert: false });
    let f = render(&p, c, 0.0);
    assert!(f.pixel(80, 90)[1] > 0.9, "inside matte green");
    assert!(f.pixel(240, 90)[0] < 0.1, "matte white must not show: {:?}", f.pixel(240, 90));
}
