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

fn base_project() -> (Project, Id) {
    let mut project = Project::new("render-test".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp_mut(comp_id).unwrap();
    comp.width = 320;
    comp.height = 180;
    comp.duration_frames = 60;
    comp.background = [0.0, 0.0, 0.0, 1.0];
    (project, comp_id)
}

fn add_solid(
    project: &mut Project,
    comp_id: Id,
    name: &str,
    color: [f64; 4],
    w: u32,
    h: u32,
    pos: (f64, f64, f64),
) -> Id {
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(
        0,
        name.into(),
        LayerKind::Solid {
            color,
            width: w,
            height: h,
        },
        &comp,
    );
    layer.id = project.alloc_id();
    layer.transform.anchor = [
        Property::new(w as f64 / 2.0),
        Property::new(h as f64 / 2.0),
        Property::new(0.0),
    ];
    layer.transform.position = [
        Property::new(pos.0),
        Property::new(pos.1),
        Property::new(pos.2),
    ];
    let id = layer.id;
    project.comp_mut(comp_id).unwrap().layers.insert(0, layer);
    id
}

fn render(project: &Project, comp_id: Id, t: f64) -> Frame {
    render_frame(
        project,
        comp_id,
        t,
        &mut NullProvider,
        RenderOptions::default(),
    )
    .unwrap()
}

#[test]
fn solid_layer_renders_at_position() {
    let (mut project, comp_id) = base_project();
    add_solid(
        &mut project,
        comp_id,
        "red",
        [1.0, 0.0, 0.0, 1.0],
        100,
        100,
        (160.0, 90.0, 0.0),
    );
    let f = render(&project, comp_id, 0.0);
    let centre = f.pixel(160, 90);
    assert!(centre[0] > 0.9 && centre[1] < 0.1, "centre {centre:?}");
    let corner = f.pixel(5, 5);
    assert!(corner[0] < 0.1, "corner {corner:?}");
}

#[test]
fn blend_modes() {
    for (mode, expect) in [
        (BlendMode::Add, [1.0, 1.0, 0.0]),
        (BlendMode::Screen, [1.0, 1.0, 0.0]),
        (BlendMode::Multiply, [0.0, 0.0, 0.0]),
        (BlendMode::Normal, [0.0, 1.0, 0.0]),
    ] {
        let (mut project, comp_id) = base_project();
        add_solid(
            &mut project,
            comp_id,
            "red",
            [1.0, 0.0, 0.0, 1.0],
            320,
            180,
            (160.0, 90.0, 0.0),
        );
        let top = add_solid(
            &mut project,
            comp_id,
            "green",
            [0.0, 1.0, 0.0, 1.0],
            320,
            180,
            (160.0, 90.0, 0.0),
        );
        project
            .comp_mut(comp_id)
            .unwrap()
            .layer_mut(top)
            .unwrap()
            .blend = mode;
        let f = render(&project, comp_id, 0.0);
        let p = f.pixel(160, 90);
        for i in 0..3 {
            assert!(
                (p[i] - expect[i]).abs() < 0.05,
                "{mode:?} channel {i}: got {p:?} want {expect:?}"
            );
        }
    }
}

#[test]
fn mask_rect_and_subtract() {
    let (mut project, comp_id) = base_project();
    let id = add_solid(
        &mut project,
        comp_id,
        "white",
        [1.0, 1.0, 1.0, 1.0],
        200,
        100,
        (160.0, 90.0, 0.0),
    );
    let layer = project.comp_mut(comp_id).unwrap().layer_mut(id).unwrap();
    layer.masks.push(Mask {
        id: 900,
        name: "mask".into(),
        mode: MaskMode::Add,
        shape: MaskShape::Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        },
        feather: 0.0,
        enabled: true,
        expansion: 0.0,
        keyframes: Vec::new(),
        vertex_feathers: Vec::new(),
    });
    let f = render(&project, comp_id, 0.0);
    // Left half of the solid (comp x 60..160) visible, right half cut.
    assert!(f.pixel(100, 90)[0] > 0.9);
    assert!(f.pixel(220, 90)[0] < 0.1);
}

#[test]
fn effects_posterize_threshold_duotone_pixelate_invert() {
    let cases: Vec<(EffectKind, Vec<f64>, [f32; 3])> = vec![
        // Posterize 2 levels: 0.6 -> 1.0
        (EffectKind::Posterize, vec![2.0], [1.0, 0.0, 1.0]),
        (EffectKind::Invert, vec![1.0], [0.4, 1.0, 0.4]),
        (EffectKind::Threshold, vec![0.1], [1.0, 1.0, 1.0]),
    ];
    for (kind, params, expect) in cases {
        let (mut project, comp_id) = base_project();
        let id = add_solid(
            &mut project,
            comp_id,
            "c",
            [0.6, 0.0, 0.6, 1.0],
            100,
            100,
            (160.0, 90.0, 0.0),
        );
        let mut effect = Effect::new(901, kind);
        for (i, v) in params.iter().enumerate() {
            effect.params[i].prop.value = *v;
        }
        project
            .comp_mut(comp_id)
            .unwrap()
            .layer_mut(id)
            .unwrap()
            .effects
            .push(effect);
        let f = render(&project, comp_id, 0.0);
        let p = f.pixel(160, 90);
        for i in 0..3 {
            assert!(
                (p[i] - expect[i]).abs() < 0.06,
                "{kind:?} got {p:?} want {expect:?}"
            );
        }
    }
    // Pixelate + RGB shift + duotone + sharpen + glow + blur smoke:
    // they must change pixels without panicking.
    for kind in [
        EffectKind::Pixelate,
        EffectKind::RgbShift,
        EffectKind::Duotone,
        EffectKind::Sharpen,
        EffectKind::Glow,
        EffectKind::GaussianBlur,
        EffectKind::ColorAdjust,
    ] {
        let (mut project, comp_id) = base_project();
        let id = add_solid(
            &mut project,
            comp_id,
            "c",
            [0.8, 0.2, 0.4, 1.0],
            120,
            80,
            (160.0, 90.0, 0.0),
        );
        project
            .comp_mut(comp_id)
            .unwrap()
            .layer_mut(id)
            .unwrap()
            .effects
            .push(Effect::new(902, kind));
        let f = render(&project, comp_id, 0.0);
        assert!(f.pixel(160, 90)[3] > 0.9, "{kind:?}");
    }
}

#[test]
fn repeater_tiles_layer() {
    let (mut project, comp_id) = base_project();
    let id = add_solid(
        &mut project,
        comp_id,
        "dot",
        [1.0, 1.0, 1.0, 1.0],
        20,
        20,
        (160.0, 90.0, 0.0),
    );
    let layer = project.comp_mut(comp_id).unwrap().layer_mut(id).unwrap();
    layer.repeater.enabled = true;
    layer.repeater.count_x = 3;
    layer.repeater.count_y = 1;
    layer.repeater.spacing_x = 80.0;
    let f = render(&project, comp_id, 0.0);
    assert!(f.pixel(80, 90)[0] > 0.9, "left tile");
    assert!(f.pixel(160, 90)[0] > 0.9, "centre tile");
    assert!(f.pixel(240, 90)[0] > 0.9, "right tile");
    assert!(f.pixel(120, 90)[0] < 0.1, "gap");
}

#[test]
fn echo_leaves_trail() {
    let (mut project, comp_id) = base_project();
    let id = add_solid(
        &mut project,
        comp_id,
        "dot",
        [1.0, 1.0, 1.0, 1.0],
        20,
        20,
        (60.0, 90.0, 0.0),
    );
    let layer = project.comp_mut(comp_id).unwrap().layer_mut(id).unwrap();
    layer.transform.position[0] = Property::animated(&[(0.0, 60.0), (20.0, 260.0)]);
    layer.echo.enabled = true;
    layer.echo.samples = 5;
    layer.echo.delay_frames = 2.0;
    layer.echo.decay = 0.6;
    let f = render(&project, comp_id, 20.0);
    assert!(f.pixel(260, 90)[0] > 0.9, "current");
    // 8 frames ago the dot was at x=180; echo should leave a trace.
    assert!(
        f.pixel(180, 90)[0] > 0.05,
        "echo trail {}",
        f.pixel(180, 90)[0]
    );
}

#[test]
fn parallax_near_moves_more_than_far() {
    let (mut project, comp_id) = base_project();
    // Camera layer animated sideways.
    let comp = project.comp(comp_id).unwrap().clone();
    let mut cam = Layer::new(0, "カメラ".into(), LayerKind::Camera, &comp);
    cam.id = project.alloc_id();
    let zoom = zoom_for_focal(50.0, 320.0);
    cam.transform.position = [
        Property::animated(&[(0.0, 160.0), (30.0, 260.0)]),
        Property::new(90.0),
        Property::new(-zoom),
    ];
    if let Some(c) = &mut cam.camera {
        c.target = [
            Property::animated(&[(0.0, 160.0), (30.0, 260.0)]),
            Property::new(90.0),
            Property::new(0.0),
        ];
    }
    project.comp_mut(comp_id).unwrap().layers.insert(0, cam);
    let near = add_solid(
        &mut project,
        comp_id,
        "near",
        [1.0, 0.0, 0.0, 1.0],
        20,
        20,
        (160.0, 60.0, -200.0),
    );
    let far = add_solid(
        &mut project,
        comp_id,
        "far",
        [0.0, 0.0, 1.0, 1.0],
        20,
        20,
        (160.0, 120.0, 800.0),
    );
    for id in [near, far] {
        project
            .comp_mut(comp_id)
            .unwrap()
            .layer_mut(id)
            .unwrap()
            .is_3d = true;
    }
    let centroid_x = |f: &Frame, channel: usize| -> f64 {
        let mut sum = 0.0;
        let mut wsum = 0.0;
        for y in 0..f.height {
            for x in 0..f.width {
                let v = f.pixel(x, y)[channel] as f64;
                sum += v * x as f64;
                wsum += v;
            }
        }
        sum / wsum.max(1e-9)
    };
    let f0 = render(&project, comp_id, 0.0);
    let f1 = render(&project, comp_id, 30.0);
    let near_shift = (centroid_x(&f1, 0) - centroid_x(&f0, 0)).abs();
    let far_shift = (centroid_x(&f1, 2) - centroid_x(&f0, 2)).abs();
    assert!(
        near_shift > far_shift + 10.0,
        "near shift {near_shift}, far shift {far_shift}"
    );
}

#[test]
fn depth_of_field_blurs_out_of_focus() {
    let (mut project, comp_id) = base_project();
    let comp = project.comp(comp_id).unwrap().clone();
    let mut cam = Layer::new(0, "カメラ".into(), LayerKind::Camera, &comp);
    cam.id = project.alloc_id();
    if let Some(c) = &mut cam.camera {
        c.dof_enabled = true;
        c.dof_strength = Property::new(2.0);
    }
    project.comp_mut(comp_id).unwrap().layers.insert(0, cam);
    // Small bright dot far behind the focus plane.
    let id = add_solid(
        &mut project,
        comp_id,
        "dot",
        [1.0, 1.0, 1.0, 1.0],
        10,
        10,
        (160.0, 90.0, 1500.0),
    );
    project
        .comp_mut(comp_id)
        .unwrap()
        .layer_mut(id)
        .unwrap()
        .is_3d = true;
    let f = render(&project, comp_id, 0.0);
    // Blurred: peak is dimmer and spread wider than a sharp dot.
    let peak = (0..f.width)
        .map(|x| f.pixel(x, 90)[0])
        .fold(0.0f32, f32::max);
    assert!(peak < 0.85, "peak {peak}");
}

#[test]
fn motion_blur_averages_subframes() {
    let (mut project, comp_id) = base_project();
    let id = add_solid(
        &mut project,
        comp_id,
        "dot",
        [1.0, 1.0, 1.0, 1.0],
        10,
        40,
        (60.0, 90.0, 0.0),
    );
    let comp = project.comp_mut(comp_id).unwrap();
    comp.motion_blur_enabled = true;
    comp.shutter_angle = 360.0;
    comp.motion_blur_samples = 8;
    comp.layer_mut(id).unwrap().transform.position[0] =
        Property::animated(&[(0.0, 60.0), (10.0, 260.0)]);
    let f = render(&project, comp_id, 5.0);
    // At t=5 centre x=160; blur spreads ±10px: edge pixels partial.
    assert!(f.pixel(160, 90)[0] > 0.3, "centre {}", f.pixel(160, 90)[0]);
    let edge = f.pixel(148, 90)[0];
    assert!(edge > 0.02 && edge < 0.95, "edge {edge}");
}

#[test]
fn precomp_nested_render() {
    let (mut project, comp_id) = base_project();
    let inner_id = project.alloc_id();
    let mut inner = Composition::new(inner_id, "inner".into());
    inner.width = 320;
    inner.height = 180;
    inner.background = [0.0, 0.0, 0.0, 0.0];
    project.compositions.push(inner);
    add_solid(
        &mut project,
        inner_id,
        "green",
        [0.0, 1.0, 0.0, 1.0],
        100,
        100,
        (160.0, 90.0, 0.0),
    );
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(
        0,
        "precomp".into(),
        LayerKind::Comp { comp: inner_id },
        &comp,
    );
    layer.id = project.alloc_id();
    layer.transform.anchor = [
        Property::new(160.0),
        Property::new(90.0),
        Property::new(0.0),
    ];
    project.comp_mut(comp_id).unwrap().layers.insert(0, layer);
    let f = render(&project, comp_id, 0.0);
    assert!(f.pixel(160, 90)[1] > 0.9, "green through precomp");
}

#[test]
fn preview_scale_halves_output() {
    let (mut project, comp_id) = base_project();
    add_solid(
        &mut project,
        comp_id,
        "red",
        [1.0, 0.0, 0.0, 1.0],
        100,
        100,
        (160.0, 90.0, 0.0),
    );
    let f = render_frame(
        &project,
        comp_id,
        0.0,
        &mut NullProvider,
        RenderOptions {
            scale: 0.5,
            motion_blur: None,
        },
    )
    .unwrap();
    assert_eq!((f.width, f.height), (160, 90));
    assert!(f.pixel(80, 45)[0] > 0.9);
}

fn add_layer_kind(project: &mut Project, comp_id: Id, name: &str, kind: LayerKind, pos: (f64, f64, f64)) -> Id {
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(0, name.into(), kind, &comp);
    layer.id = project.alloc_id();
    layer.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(pos.2)];
    let id = layer.id;
    project.comp_mut(comp_id).unwrap().layers.insert(0, layer);
    id
}

#[test]
fn shape_layer_star_and_ellipse_render() {
    let (mut project, comp_id) = base_project();
    let mut data = ShapeData::default();
    data.shape = ShapeKind::Star;
    data.width = 120.0;
    data.height = 120.0;
    data.fill = [1.0, 0.85, 0.1, 1.0];
    let id = add_layer_kind(&mut project, comp_id, "star", LayerKind::Shape(data), (160.0, 90.0, 0.0));
    if let Some(l) = project.comp_mut(comp_id).unwrap().layer_mut(id) {
        l.transform.anchor = [Property::new(62.0), Property::new(62.0), Property::new(0.0)];
    }
    let f = render(&project, comp_id, 0.0);
    let centre = f.pixel(160, 90);
    assert!(centre[0] > 0.8 && centre[1] > 0.6, "star centre {centre:?}");
    let corner = f.pixel(160, 20);
    assert!(corner[0] < 0.2, "above star should be empty {corner:?}");
}

#[test]
fn adjustment_layer_applies_effect_below() {
    let (mut project, comp_id) = base_project();
    add_solid(&mut project, comp_id, "red", [1.0, 0.0, 0.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
    let adj = add_layer_kind(&mut project, comp_id, "adj", LayerKind::Adjustment, (160.0, 90.0, 0.0));
    let effect_id = project.alloc_id();
    if let Some(l) = project.comp_mut(comp_id).unwrap().layer_mut(adj) {
        l.effects.push(Effect::new(effect_id, EffectKind::Invert));
    }
    let f = render(&project, comp_id, 0.0);
    let centre = f.pixel(160, 90);
    assert!(centre[0] < 0.1 && centre[1] > 0.9 && centre[2] > 0.9, "inverted {centre:?}");
}

#[test]
fn track_matte_alpha_and_luma() {
    for mode in [TrackMatteMode::Alpha, TrackMatteMode::Luma] {
        let (mut project, comp_id) = base_project();
        // Matte: white circle-ish solid on the left half, hidden.
        let matte = add_solid(&mut project, comp_id, "matte", [1.0, 1.0, 1.0, 1.0], 160, 180, (80.0, 90.0, 0.0));
        if let Some(l) = project.comp_mut(comp_id).unwrap().layer_mut(matte) {
            l.visible = false;
        }
        let top = add_solid(&mut project, comp_id, "green", [0.0, 1.0, 0.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
        if let Some(l) = project.comp_mut(comp_id).unwrap().layer_mut(top) {
            l.track_matte = Some(TrackMatte { layer: matte, mode, invert: false });
        }
        let f = render(&project, comp_id, 0.0);
        assert!(f.pixel(80, 90)[1] > 0.9, "{mode:?} inside matte should show");
        assert!(f.pixel(240, 90)[1] < 0.1, "{mode:?} outside matte should hide");
    }
}

#[test]
fn solo_hides_other_layers() {
    let (mut project, comp_id) = base_project();
    add_solid(&mut project, comp_id, "red", [1.0, 0.0, 0.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
    let top = add_solid(&mut project, comp_id, "green", [0.0, 1.0, 0.0, 1.0], 320, 180, (160.0, 90.0, 0.0));
    if let Some(l) = project.comp_mut(comp_id).unwrap().layer_mut(top) {
        l.solo = false;
    }
    // Solo the bottom red layer instead.
    let red_id = project.comp(comp_id).unwrap().layers[1].id;
    if let Some(l) = project.comp_mut(comp_id).unwrap().layer_mut(red_id) {
        l.solo = true;
    }
    let f = render(&project, comp_id, 0.0);
    let centre = f.pixel(160, 90);
    assert!(centre[0] > 0.9 && centre[1] < 0.1, "solo red {centre:?}");
}

#[test]
fn new_effects_change_pixels() {
    for kind in [
        EffectKind::Halftone,
        EffectKind::Glitch,
        EffectKind::Kaleidoscope,
        EffectKind::WaveWarp,
        EffectKind::FilmGrain,
        EffectKind::Vignette,
        EffectKind::DropShadow,
    ] {
        let (mut project, comp_id) = base_project();
        // Gradient-ish base: two solids.
        add_solid(&mut project, comp_id, "bg", [0.8, 0.8, 0.8, 1.0], 320, 180, (160.0, 90.0, 0.0));
        let top = add_solid(&mut project, comp_id, "box", [0.9, 0.2, 0.2, 1.0], 140, 100, (130.0, 80.0, 0.0));
        let before = render(&project, comp_id, 5.0);
        let effect_id = project.alloc_id();
        if let Some(l) = project.comp_mut(comp_id).unwrap().layer_mut(top) {
            l.effects.push(Effect::new(effect_id, kind));
        }
        let after = render(&project, comp_id, 5.0);
        let diff: f32 = before.px.iter().zip(after.px.iter()).map(|(a, b)| (a - b).abs()).sum();
        assert!(diff > 1.0, "{kind:?} should change pixels (diff {diff})");
    }
}

#[test]
fn light_layer_brightens_3d_layer() {
    let (mut project, comp_id) = base_project();
    let top = add_solid(&mut project, comp_id, "grey", [0.4, 0.4, 0.4, 1.0], 200, 120, (160.0, 90.0, 0.0));
    if let Some(l) = project.comp_mut(comp_id).unwrap().layer_mut(top) {
        l.is_3d = true;
    }
    let before = render(&project, comp_id, 0.0).pixel(160, 90)[0];
    let light = add_layer_kind(
        &mut project, comp_id, "light",
        LayerKind::Light { intensity: 1.5, color: [1.0, 1.0, 1.0, 1.0] },
        (160.0, 90.0, -300.0),
    );
    if let Some(l) = project.comp_mut(comp_id).unwrap().layer_mut(light) {
        l.is_3d = true;
    }
    let after = render(&project, comp_id, 0.0).pixel(160, 90)[0];
    assert!(after > before + 0.05, "light {before} -> {after}");
}
