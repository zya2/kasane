use kasane_core::*;
use kasane_render::{render_frame, Frame, RenderOptions, SourceProvider};

struct NullProvider;
impl SourceProvider for NullProvider {
    fn layer_frame(&mut self, _p: &Project, _c: &Composition, _l: &Layer, _t: f64)
        -> Option<std::sync::Arc<Frame>> { None }
}

/// Source whose colour encodes the sample time (posterize test).
struct TimeProvider;
impl SourceProvider for TimeProvider {
    fn layer_frame(&mut self, _p: &Project, _c: &Composition, _l: &Layer, t: f64)
        -> Option<std::sync::Arc<Frame>> {
        Some(std::sync::Arc::new(Frame::filled(
            100, 100, [(t / 60.0).clamp(0.0, 1.0), 0.0, 0.0, 1.0],
        )))
    }
}

fn base() -> (Project, Id) {
    let mut project = Project::new("v05".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp_mut(comp_id).unwrap();
    comp.width = 320;
    comp.height = 180;
    comp.fps = 30.0;
    comp.duration_frames = 90;
    comp.background = [0.0, 0.0, 0.0, 1.0];
    (project, comp_id)
}

fn add_layer(p: &mut Project, c: Id, name: &str, kind: LayerKind, pos: (f64, f64, f64)) -> Id {
    let comp = p.comp(c).unwrap().clone();
    let mut layer = Layer::new(0, name.into(), kind, &comp);
    layer.id = p.alloc_id();
    layer.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(pos.2)];
    let id = layer.id;
    p.comp_mut(c).unwrap().layers.insert(0, layer);
    id
}

fn add_solid(p: &mut Project, c: Id, color: [f64; 4], w: u32, h: u32, pos: (f64, f64, f64)) -> Id {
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

fn set_param(p: &mut Project, c: Id, layer: Id, effect: Id, idx: usize, value: f64) {
    let l = p.comp_mut(c).unwrap().layer_mut(layer).unwrap();
    let e = l.effects.iter_mut().find(|e| e.id == effect).unwrap();
    e.params[idx].prop = Property::new(value);
}

fn render(p: &Project, c: Id, t: f64) -> Frame {
    render_frame(p, c, t, &mut NullProvider, RenderOptions::default()).unwrap()
}

fn diff(a: &Frame, b: &Frame) -> f32 {
    a.px.iter().zip(b.px.iter()).map(|(x, y)| (x - y).abs()).sum()
}

// ---------- guide / shy ----------

#[test]
fn guide_not_drawn_shy_drawn() {
    let (mut p, c) = base();
    add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
    let guide = add_solid(&mut p, c, [0.0, 1.0, 0.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
    p.comp_mut(c).unwrap().layer_mut(guide).unwrap().guide = true;
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[0] > 0.9 && f.pixel(160, 90)[1] < 0.1, "guide hidden: {:?}", f.pixel(160, 90));

    // Shy is timeline-only: still renders.
    let l = p.comp_mut(c).unwrap().layer_mut(guide).unwrap();
    l.guide = false;
    l.shy = true;
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[1] > 0.9, "shy still drawn: {:?}", f.pixel(160, 90));
}

#[test]
fn guide_solo_and_adjustment_do_not_affect_render() {
    let (mut p, c) = base();
    add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
    let guide = add_solid(&mut p, c, [0.0, 1.0, 0.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
    let l = p.comp_mut(c).unwrap().layer_mut(guide).unwrap();
    l.guide = true;
    l.solo = true;
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[0] > 0.9, "solo guide must not hide others: {:?}", f.pixel(160, 90));

    // Guide adjustment layer: effect not applied.
    let adj = add_layer(&mut p, c, "adj", LayerKind::Adjustment, (160.0, 90.0, 0.0));
    add_effect(&mut p, c, adj, EffectKind::Invert);
    p.comp_mut(c).unwrap().layer_mut(adj).unwrap().guide = true;
    let f = render(&p, c, 0.0);
    assert!(f.pixel(160, 90)[0] > 0.9 && f.pixel(160, 90)[1] < 0.1, "guide adjustment inert: {:?}", f.pixel(160, 90));
}

#[test]
fn guide_parent_transform_still_applies() {
    let (mut p, c) = base();
    let child = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 60, 60, (0.0, 0.0, 0.0));
    let parent = add_layer(&mut p, c, "null", LayerKind::Null, (200.0, 90.0, 0.0));
    p.comp_mut(c).unwrap().layer_mut(parent).unwrap().guide = true;
    p.comp_mut(c).unwrap().layer_mut(child).unwrap().parent = Some(parent);
    let f = render(&p, c, 0.0);
    assert!(f.pixel(200, 90)[0] > 0.9, "child follows guide parent: {:?}", f.pixel(200, 90));
    assert!(f.pixel(60, 90)[0] < 0.1);
}

#[test]
fn guide_matte_source_not_drawn() {
    let (mut p, c) = base();
    let matte = add_solid(&mut p, c, [1.0, 1.0, 1.0, 1.0], 160, 180, (80.0, 90.0, 0.0));
    p.comp_mut(c).unwrap().layer_mut(matte).unwrap().guide = true;
    let top = add_solid(&mut p, c, [0.0, 1.0, 0.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
    p.comp_mut(c).unwrap().layer_mut(top).unwrap().track_matte =
        Some(TrackMatte { layer: matte, mode: TrackMatteMode::Alpha, invert: false });
    let f = render(&p, c, 0.0);
    // Guide matte produces no matte: green is hidden, white guide
    // itself never shows.
    assert!(f.pixel(80, 90)[1] < 0.1 && f.pixel(80, 90)[0] < 0.1, "guide matte empty: {:?}", f.pixel(80, 90));
}

// ---------- material / light ----------

fn material_pixel(material: Material, light_pos: Option<(f64, f64, f64)>) -> [f32; 4] {
    let (mut p, c) = base();
    let id = add_solid(&mut p, c, [0.4, 0.4, 0.4, 1.0], 200, 120, (160.0, 90.0, 0.0));
    let l = p.comp_mut(c).unwrap().layer_mut(id).unwrap();
    l.is_3d = true;
    l.material = material;
    if let Some(pos) = light_pos {
        let light = add_layer(
            &mut p, c, "light",
            LayerKind::Light { intensity: 1.5, color: [1.0, 1.0, 1.0, 1.0] },
            pos,
        );
        p.comp_mut(c).unwrap().layer_mut(light).unwrap().is_3d = true;
    }
    render(&p, c, 0.0).pixel(160, 90)
}

#[test]
fn material_ambient_diffuse_specular() {
    let front = Some((160.0, 90.0, -300.0));
    // Default material + front light brightens (historical look).
    assert!(material_pixel(Material::default(), front)[0] > 0.5);
    // All responses zero: black under light.
    let dead = Material { ambient: 0.0, diffuse: 0.0, specular: 0.0, ..Material::default() };
    assert!(material_pixel(dead, front)[0] < 0.02, "dead material {:?}", material_pixel(dead, front));
    // Ambient only: exactly the ambient response, direction-free.
    let ambient = Material { ambient: 1.0, diffuse: 0.0, specular: 0.0, ..Material::default() };
    let px = material_pixel(ambient, front)[0];
    assert!((0.35..0.45).contains(&px), "ambient only {px}");
    // Specular only, light/camera aligned with the normal: highlight.
    let spec = Material { ambient: 0.0, diffuse: 0.0, specular: 1.0, shininess: 24.0, ..Material::default() };
    assert!(material_pixel(spec, front)[0] > 0.2, "specular {:?}", material_pixel(spec, front));
    // Light behind the layer: diffuse term vanishes, ambient remains.
    let behind = material_pixel(Material::default(), Some((160.0, 90.0, 300.0)))[0];
    assert!(behind < 0.25, "behind light {behind}");
    // No light: material is irrelevant, look unchanged.
    let unlit = material_pixel(dead, None)[0];
    assert!((unlit - 0.4).abs() < 0.02, "unlit unchanged {unlit}");
}

// ---------- shadows ----------

fn shadow_frame(casts: bool, receives: bool, light_x: f64, caster_z: f64) -> Frame {
    let (mut p, c) = base();
    let bg = add_solid(&mut p, c, [1.0, 1.0, 1.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
    p.comp_mut(c).unwrap().layer_mut(bg).unwrap().material.receives_shadow = receives;
    let caster = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 100, 100, (160.0, 90.0, caster_z));
    let l = p.comp_mut(c).unwrap().layer_mut(caster).unwrap();
    l.is_3d = true;
    l.material.casts_shadow = casts;
    let light = add_layer(
        &mut p, c, "light",
        LayerKind::Light { intensity: 1.0, color: [1.0, 1.0, 1.0, 1.0] },
        (light_x, 30.0, -400.0),
    );
    p.comp_mut(c).unwrap().layer_mut(light).unwrap().is_3d = true;
    render(&p, c, 0.0)
}

#[test]
fn shadow_casts_onto_receiving_layer() {
    // Light top-left in front: shadow falls bottom-right of caster.
    let f = shadow_frame(true, true, 60.0, -100.0);
    let shadow = f.pixel(250, 120)[0];
    assert!(shadow < 0.8 && shadow > 0.3, "shadow darkens bg: {shadow}");
    assert!(f.pixel(10, 10)[0] > 0.95, "far corner lit");
    assert!(f.pixel(160, 90)[0] > 0.9 && f.pixel(160, 90)[1] < 0.2, "caster itself red");

    // Casts off / receives off: no shadow.
    assert!(shadow_frame(false, true, 60.0, -100.0).pixel(250, 120)[0] > 0.95, "casts off");
    assert!(shadow_frame(true, false, 60.0, -100.0).pixel(250, 120)[0] > 0.95, "receives off");

    // Moving the light to the right moves the shadow to the left.
    let f = shadow_frame(true, true, 260.0, -100.0);
    assert!(f.pixel(70, 120)[0] < 0.8, "shadow moved left: {:?}", f.pixel(70, 120));
    assert!(f.pixel(250, 120)[0] > 0.95, "right side now lit");

    // Coplanar caster/receiver (same z, caster in front in the
    // stack) still offsets a visible shadow.
    let f = shadow_frame(true, true, 60.0, 0.0);
    assert!(f.pixel(225, 140)[0] < 0.85, "coplanar shadow: {:?}", f.pixel(225, 140));
}

// ---------- corner pin / mesh padding + mask alignment ----------

#[test]
fn corner_pin_outward_not_clipped() {
    let (mut p, c) = base();
    let id = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 100, 100, (160.0, 90.0, 0.0));
    // Original bounds x 110..210, y 40..140.
    let eid = add_effect(&mut p, c, id, EffectKind::CornerPin);
    for (i, v) in [-40.0, -40.0, 40.0, -40.0, 40.0, 40.0, -40.0, 40.0].iter().enumerate() {
        set_param(&mut p, c, id, eid, i, *v);
    }
    let f = render(&p, c, 0.0);
    assert!(f.pixel(80, 20)[0] > 0.8, "expanded corner shows: {:?}", f.pixel(80, 20));
    assert!(f.pixel(240, 160)[0] > 0.8, "expanded BR shows: {:?}", f.pixel(240, 160));
    assert!(f.pixel(60, 20)[0] < 0.1, "outside quad empty");
}

#[test]
fn mesh_warp_outward_not_clipped() {
    let (mut p, c) = base();
    let id = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 100, 100, (160.0, 90.0, 0.0));
    let eid = add_effect(&mut p, c, id, EffectKind::MeshWarp);
    // Push every edge control point outward by 40px.
    for i in [0usize, 6, 12] { set_param(&mut p, c, id, eid, i, -40.0); } // left column X
    for i in [4usize, 10, 16] { set_param(&mut p, c, id, eid, i, 40.0); } // right column X
    for i in [1usize, 3, 5] { set_param(&mut p, c, id, eid, i, -40.0); } // top row Y
    for i in [13usize, 15, 17] { set_param(&mut p, c, id, eid, i, 40.0); } // bottom row Y
    let f = render(&p, c, 0.0);
    assert!(f.pixel(85, 90)[0] > 0.8, "mesh expands left: {:?}", f.pixel(85, 90));
    assert!(f.pixel(235, 90)[0] > 0.8, "mesh expands right: {:?}", f.pixel(235, 90));
    assert!(f.pixel(55, 90)[0] < 0.1, "beyond expansion empty");
}

#[test]
fn mask_stays_aligned_when_effect_pads() {
    let (mut p, c) = base();
    // Solid x 60..260; mask keeps the left half (local x 0..100,
    // comp x 60..160). Glow adds 72px padding: the mask must not
    // drift right by the pad amount.
    let id = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 200, 100, (160.0, 90.0, 0.0));
    p.comp_mut(c).unwrap().layer_mut(id).unwrap().masks.push(Mask {
        id: 900,
        name: "mask".into(),
        mode: MaskMode::Add,
        shape: MaskShape::Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 },
        feather: 0.0,
        enabled: true,
        expansion: 0.0,
        keyframes: Vec::new(),
        vertex_feathers: Vec::new(),
    });
    add_effect(&mut p, c, id, EffectKind::Glow);
    let f = render(&p, c, 0.0);
    assert!(f.pixel(100, 90)[0] > 0.7, "inside mask visible: {:?}", f.pixel(100, 90));
    assert!(f.pixel(200, 90)[0] < 0.3, "mask boundary not shifted by pad: {:?}", f.pixel(200, 90));
}

// ---------- new effects ----------

#[test]
fn fractal_noise_draws_inside_alpha_and_is_deterministic() {
    let build = |opacity: f64, evolution: f64| {
        let (mut p, c) = base();
        let id = add_solid(&mut p, c, [0.5, 0.5, 0.5, 1.0], 200, 120, (160.0, 90.0, 0.0));
        let eid = add_effect(&mut p, c, id, EffectKind::FractalNoise);
        set_param(&mut p, c, id, eid, 5, opacity);
        set_param(&mut p, c, id, eid, 4, evolution);
        render(&p, c, 0.0)
    };
    let plain = {
        let (mut p, c) = base();
        add_solid(&mut p, c, [0.5, 0.5, 0.5, 1.0], 200, 120, (160.0, 90.0, 0.0));
        render(&p, c, 0.0)
    };
    let noisy = build(1.0, 0.0);
    assert!(diff(&plain, &noisy) > 10.0, "fractal changes pixels");
    let (mut lo, mut hi) = (1.0f32, 0.0f32);
    for y in 40..140 {
        for x in 70..250 {
            let v = noisy.pixel(x, y)[0];
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    assert!(lo < 0.4 && hi > 0.6, "noise has range {lo}..{hi}");
    // Neutral at opacity 0; deterministic; evolution morphs.
    assert_eq!(build(0.0, 0.0).px, plain.px, "opacity 0 neutral");
    assert_eq!(build(1.0, 0.0).px, noisy.px, "deterministic");
    assert!(diff(&noisy, &build(1.0, 5.0)) > 10.0, "evolution changes field");

    // Works on an adjustment layer over an empty solid, and does
    // not resurrect fully transparent pixels.
    let (mut p, c) = base();
    add_solid(&mut p, c, [0.5, 0.5, 0.5, 1.0], 320, 180, (160.0, 90.0, 0.0));
    let adj = add_layer(&mut p, c, "adj", LayerKind::Adjustment, (160.0, 90.0, 0.0));
    add_effect(&mut p, c, adj, EffectKind::FractalNoise);
    assert!(diff(&render(&p, c, 0.0), &plain) > 10.0, "fractal on adjustment");

    let (mut p, c) = base();
    let id = add_solid(&mut p, c, [1.0, 1.0, 1.0, 0.0], 200, 120, (160.0, 90.0, 0.0));
    add_effect(&mut p, c, id, EffectKind::FractalNoise);
    assert!(render(&p, c, 0.0).pixel(160, 90)[0] < 0.1, "alpha respected");
}

#[test]
fn turbulent_displace_moves_edges() {
    let build = |amount: f64| {
        let (mut p, c) = base();
        add_solid(&mut p, c, [0.8, 0.8, 0.8, 1.0], 320, 180, (160.0, 90.0, 0.0));
        let id = add_solid(&mut p, c, [0.9, 0.2, 0.2, 1.0], 140, 100, (160.0, 90.0, 0.0));
        let eid = add_effect(&mut p, c, id, EffectKind::TurbulentDisplace);
        set_param(&mut p, c, id, eid, 0, amount);
        set_param(&mut p, c, id, eid, 1, 60.0);
        render(&p, c, 0.0)
    };
    assert!(diff(&build(0.0), &build(30.0)) > 5.0, "turbulent displaces");
    let plain = {
        let (mut p, c) = base();
        add_solid(&mut p, c, [0.8, 0.8, 0.8, 1.0], 320, 180, (160.0, 90.0, 0.0));
        add_solid(&mut p, c, [0.9, 0.2, 0.2, 1.0], 140, 100, (160.0, 90.0, 0.0));
        render(&p, c, 0.0)
    };
    assert_eq!(build(0.0).px, plain.px, "amount 0 neutral");
}

#[test]
fn four_color_gradient_corners() {
    let build = |opacity: f64| {
        let (mut p, c) = base();
        let id = add_solid(&mut p, c, [1.0, 1.0, 1.0, 1.0], 200, 120, (160.0, 90.0, 0.0));
        let eid = add_effect(&mut p, c, id, EffectKind::FourColorGradient);
        set_param(&mut p, c, id, eid, 12, opacity);
        render(&p, c, 0.0)
    };
    let f = build(1.0);
    let tl = f.pixel(65, 35);
    assert!(tl[0] > 0.85 && tl[1] < 0.35 && tl[2] < 0.4, "TL red-ish {tl:?}");
    let tr = f.pixel(255, 35);
    assert!(tr[2] > 0.8 && tr[0] < 0.4, "TR blue-ish {tr:?}");
    let br = f.pixel(255, 145);
    assert!(br[0] > 0.85 && br[1] > 0.7 && br[2] < 0.4, "BR yellow-ish {br:?}");
    let bl = f.pixel(65, 145);
    assert!(bl[2] > 0.7 && bl[1] < 0.4, "BL violet-ish {bl:?}");
    let plain = {
        let (mut p, c) = base();
        add_solid(&mut p, c, [1.0, 1.0, 1.0, 1.0], 200, 120, (160.0, 90.0, 0.0));
        render(&p, c, 0.0)
    };
    assert_eq!(build(0.0).px, plain.px, "opacity 0 neutral");
}

#[test]
fn lens_flare_additive_core_and_ghosts() {
    let build = |brightness: f64, pos_x: f64| {
        let (mut p, c) = base();
        let id = add_solid(&mut p, c, [0.05, 0.05, 0.05, 1.0], 320, 180, (160.0, 90.0, 0.0));
        let eid = add_effect(&mut p, c, id, EffectKind::LensFlare);
        set_param(&mut p, c, id, eid, 0, pos_x);
        set_param(&mut p, c, id, eid, 2, brightness);
        render(&p, c, 0.0)
    };
    let f = build(1.0, 50.0);
    assert!(f.pixel(160, 90)[0] > 0.8, "flare core bright: {:?}", f.pixel(160, 90));
    assert!(f.pixel(5, 5)[0] < 0.3, "corner stays dark: {:?}", f.pixel(5, 5));
    // Offset flare: bright spot moves, ghosts appear toward centre.
    let f = build(1.0, 25.0);
    assert!(f.pixel(80, 90)[0] > 0.8, "offset core: {:?}", f.pixel(80, 90));
    assert!(f.pixel(160, 90)[0] > 0.1, "ghost toward centre: {:?}", f.pixel(160, 90));
    let plain = {
        let (mut p, c) = base();
        add_solid(&mut p, c, [0.05, 0.05, 0.05, 1.0], 320, 180, (160.0, 90.0, 0.0));
        render(&p, c, 0.0)
    };
    assert_eq!(build(0.0, 50.0).px, plain.px, "brightness 0 neutral");
}

// ---------- posterize time ----------

#[test]
fn posterize_time_freezes_transform() {
    let build = |fps: Option<f64>| {
        let (mut p, c) = base();
        let id = add_solid(&mut p, c, [1.0, 0.0, 0.0, 1.0], 60, 60, (60.0, 90.0, 0.0));
        p.comp_mut(c).unwrap().layer_mut(id).unwrap().transform.position[0] =
            Property::animated(&[(0.0, 60.0), (60.0, 260.0)]);
        if let Some(fps) = fps {
            let eid = add_effect(&mut p, c, id, EffectKind::PosterizeTime);
            set_param(&mut p, c, id, eid, 0, fps);
        }
        (p, c)
    };
    // 6fps in a 30fps comp: 5-frame steps anchored at in-point.
    let (p, c) = build(Some(6.0));
    assert_eq!(render(&p, c, 6.0).px, render(&p, c, 9.0).px, "held between steps");
    assert_ne!(render(&p, c, 9.0).px, render(&p, c, 11.0).px, "advances at step");
    // Without the effect those frames differ; at/above comp fps
    // the effect is neutral.
    let (p, c) = build(None);
    assert_ne!(render(&p, c, 6.0).px, render(&p, c, 9.0).px);
    let plain7 = render(&p, c, 7.0);
    let (p, c) = build(Some(30.0));
    assert_eq!(render(&p, c, 7.0).px, plain7.px, "comp fps neutral");
    let (p, c) = build(Some(60.0));
    assert_eq!(render(&p, c, 7.0).px, plain7.px, "above comp fps neutral");
}

#[test]
fn posterize_time_freezes_source_and_adjustment_effects() {
    // Source frame time is quantised too (provider sees held t).
    let (mut p, c) = base();
    let id = add_layer(&mut p, c, "img", LayerKind::Image { asset: 999 }, (160.0, 90.0, 0.0));
    p.comp_mut(c).unwrap().layer_mut(id).unwrap().transform.anchor =
        [Property::new(50.0), Property::new(50.0), Property::new(0.0)];
    let eid = add_effect(&mut p, c, id, EffectKind::PosterizeTime);
    set_param(&mut p, c, id, eid, 0, 6.0);
    let render_t = |t: f64| {
        render_frame(&p, c, t, &mut TimeProvider, RenderOptions::default()).unwrap()
    };
    assert_eq!(render_t(6.0).px, render_t(9.0).px, "source held");
    assert_ne!(render_t(9.0).px, render_t(11.0).px, "source advances");

    // Adjustment layer: its own effect evaluation time is held
    // (film grain seed), even though layers below are not frozen.
    let (mut p, c) = base();
    add_solid(&mut p, c, [0.5, 0.5, 0.5, 1.0], 320, 180, (160.0, 90.0, 0.0));
    let adj = add_layer(&mut p, c, "adj", LayerKind::Adjustment, (160.0, 90.0, 0.0));
    add_effect(&mut p, c, adj, EffectKind::FilmGrain);
    let eid = add_effect(&mut p, c, adj, EffectKind::PosterizeTime);
    set_param(&mut p, c, adj, eid, 0, 6.0);
    assert_eq!(render(&p, c, 6.0).px, render(&p, c, 9.0).px, "adjustment grain held");
    assert_ne!(render(&p, c, 9.0).px, render(&p, c, 11.0).px, "adjustment grain advances");
}
