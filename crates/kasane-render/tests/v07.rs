//! v0.7: 3D array repeater (poster rows in depth) and plane
//! back-face modes for camera orbit shots.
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
    let mut project = Project::new("v07-test".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp_mut(comp_id).unwrap();
    comp.width = 640;
    comp.height = 360;
    comp.duration_frames = 60;
    comp.background = [0.0, 0.0, 0.0, 1.0];
    (project, comp_id)
}

fn add_poster(project: &mut Project, comp_id: Id, pos: (f64, f64, f64)) -> Id {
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
    layer.is_3d = true;
    layer.transform.anchor = [
        Property::new(40.0),
        Property::new(60.0),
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

fn yellow_at(f: &Frame, x: u32, y: u32) -> bool {
    let p = f.pixel(x, y);
    p[0] > 0.8 && p[1] > 0.6 && p[2] < 0.3
}

#[test]
fn array3d_places_three_posters_in_depth() {
    let (mut project, comp_id) = base_project();
    let id = add_poster(&mut project, comp_id, (160.0, 180.0, 0.0));
    let layer = project
        .comp_mut(comp_id)
        .unwrap()
        .layers
        .iter_mut()
        .find(|l| l.id == id)
        .unwrap();
    layer.repeater.enabled = true;
    layer.repeater.mode = RepeaterMode::Array3d;
    layer.repeater.array_count = Property::new(3.0);
    // Step right and back: three posters receding, like the
    // circled flyer row in the reference frames.
    layer.repeater.array_offset = [
        Property::new(150.0),
        Property::new(0.0),
        Property::new(300.0),
    ];
    let f = render(&project, comp_id, 0.0);
    assert!(yellow_at(&f, 160, 180), "front poster");
    assert!(yellow_at(&f, 310, 180), "middle poster");
    // Third copy is farther: projected centre moves toward the
    // comp centre and shrinks, but must still be visible.
    let mut found = false;
    for x in 380..560 {
        if yellow_at(&f, x, 180) {
            found = true;
            break;
        }
    }
    assert!(found, "back poster visible");
}

#[test]
fn array3d_fractional_count_fades_last_copy() {
    let (mut project, comp_id) = base_project();
    let id = add_poster(&mut project, comp_id, (160.0, 180.0, 0.0));
    let layer = project
        .comp_mut(comp_id)
        .unwrap()
        .layers
        .iter_mut()
        .find(|l| l.id == id)
        .unwrap();
    layer.repeater.enabled = true;
    layer.repeater.mode = RepeaterMode::Array3d;
    layer.repeater.array_count = Property::new(1.5);
    layer.repeater.array_offset = [
        Property::new(200.0),
        Property::new(0.0),
        Property::new(0.0),
    ];
    let f = render(&project, comp_id, 0.0);
    assert!(yellow_at(&f, 160, 180));
    let half = f.pixel(360, 180);
    assert!(
        half[0] > 0.35 && half[0] < 0.65,
        "second copy at half opacity: {half:?}"
    );
}

#[test]
fn array3d_count_is_keyframable() {
    let (mut project, comp_id) = base_project();
    let id = add_poster(&mut project, comp_id, (120.0, 180.0, 0.0));
    let layer = project
        .comp_mut(comp_id)
        .unwrap()
        .layers
        .iter_mut()
        .find(|l| l.id == id)
        .unwrap();
    layer.repeater.enabled = true;
    layer.repeater.mode = RepeaterMode::Array3d;
    layer.repeater.array_offset = [
        Property::new(180.0),
        Property::new(0.0),
        Property::new(0.0),
    ];
    layer.repeater.array_count = Property::new(1.0);
    layer.repeater.array_count.set_keyframe(0.0, 1.0);
    layer.repeater.array_count.set_keyframe(10.0, 3.0);
    let f0 = render(&project, comp_id, 0.0);
    assert!(!yellow_at(&f0, 480, 180), "no third copy at t=0");
    let f10 = render(&project, comp_id, 10.0);
    assert!(yellow_at(&f10, 480, 180), "third copy grown in by t=10");
}

#[test]
fn array3d_rotation_increment_turns_copies() {
    let (mut project, comp_id) = base_project();
    let id = add_poster(&mut project, comp_id, (160.0, 180.0, 0.0));
    let layer = project
        .comp_mut(comp_id)
        .unwrap()
        .layers
        .iter_mut()
        .find(|l| l.id == id)
        .unwrap();
    layer.repeater.enabled = true;
    layer.repeater.mode = RepeaterMode::Array3d;
    layer.repeater.array_count = Property::new(2.0);
    layer.repeater.array_offset = [
        Property::new(220.0),
        Property::new(0.0),
        Property::new(0.0),
    ];
    layer.repeater.array_rotation = [
        Property::new(0.0),
        Property::new(80.0),
        Property::new(0.0),
    ];
    let f = render(&project, comp_id, 0.0);
    // Second copy is nearly edge-on: centre column still hits,
    // 30px to its side does not (unrotated half-width is 40).
    assert!(yellow_at(&f, 380, 180));
    assert!(!yellow_at(&f, 410, 180), "edge-on copy is narrow");
}

#[test]
fn backface_modes_when_camera_orbits_behind() {
    for (mode, expect_yellow, expect_white) in [
        (BackfaceMode::Mirror, true, false),
        (BackfaceMode::Hide, false, false),
        (BackfaceMode::Color, false, true),
    ] {
        let (mut project, comp_id) = base_project();
        let id = add_poster(&mut project, comp_id, (320.0, 180.0, 0.0));
        let layer = project
            .comp_mut(comp_id)
            .unwrap()
            .layers
            .iter_mut()
            .find(|l| l.id == id)
            .unwrap();
        // Turn the plane around: camera sees its back.
        layer.transform.rotation[1] = Property::new(180.0);
        layer.backface = mode;
        layer.backface_color = [1.0, 1.0, 1.0, 1.0];
        let f = render(&project, comp_id, 0.0);
        assert_eq!(yellow_at(&f, 320, 180), expect_yellow, "mode {mode:?}");
        let p = f.pixel(320, 180);
        assert_eq!(p[0] > 0.9 && p[1] > 0.9 && p[2] > 0.9, expect_white, "mode {mode:?} {p:?}");
    }
}

// ---------- true extrusion (logo) ----------

struct RingProvider;
impl SourceProvider for RingProvider {
    fn layer_frame(
        &mut self,
        _p: &Project,
        _c: &Composition,
        _l: &Layer,
        _t: f64,
    ) -> Option<std::sync::Arc<Frame>> {
        // Yellow ring (donut) with a transparent hole.
        let mut f = Frame::new(120, 120);
        for y in 0..120 {
            for x in 0..120 {
                let dx = x as f64 - 60.0;
                let dy = y as f64 - 60.0;
                let d = (dx * dx + dy * dy).sqrt();
                if (25.0..=55.0).contains(&d) {
                    f.set_pixel(x, y, [1.0, 0.85, 0.0, 1.0]);
                }
            }
        }
        Some(std::sync::Arc::new(f))
    }
    fn asset_frame(
        &mut self,
        _p: &Project,
        _c: &Composition,
        _a: &Asset,
        _t: f64,
    ) -> Option<std::sync::Arc<Frame>> {
        Some(std::sync::Arc::new(Frame::filled(64, 32, [0.0, 1.0, 0.0, 1.0])))
    }
}

fn extruded_ring(project: &mut Project, comp_id: Id) -> Id {
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(
        0,
        "ring logo".into(),
        LayerKind::Image { asset: 999 },
        &comp,
    );
    layer.id = project.alloc_id();
    layer.is_3d = true;
    layer.transform.anchor = [Property::new(60.0), Property::new(60.0), Property::new(0.0)];
    layer.transform.position = [Property::new(320.0), Property::new(180.0), Property::new(0.0)];
    layer.extrusion.enabled = true;
    layer.extrusion.depth = Property::new(60.0);
    layer.extrusion.bevel = Property::new(6.0);
    layer.extrusion.detail = 3.0;
    let id = layer.id;
    project.comp_mut(comp_id).unwrap().layers.insert(0, layer);
    id
}

fn render_ring(project: &Project, comp_id: Id, t: f64) -> Frame {
    render_frame(project, comp_id, t, &mut RingProvider, RenderOptions::default()).unwrap()
}

#[test]
fn extrusion_mesh_has_front_side_back_and_hole() {
    let mut src = Frame::new(120, 120);
    for y in 0..120 {
        for x in 0..120 {
            let dx = x as f64 - 60.0;
            let dy = y as f64 - 60.0;
            let d = (dx * dx + dy * dy).sqrt();
            if (25.0..=55.0).contains(&d) {
                src.set_pixel(x, y, [1.0, 0.85, 0.0, 1.0]);
            }
        }
    }
    let mut data = ExtrusionData::default();
    data.enabled = true;
    data.depth = Property::new(60.0);
    data.bevel = Property::new(6.0);
    let scene = kasane_render::extrude::build_extrusion_scene(&src, &data, 0.0);
    assert!(scene.triangle_count() > 200, "tris {}", scene.triangle_count());
    assert_eq!(scene.materials.len(), 4);
    // Bounds span bevel front (-6) to back (+60).
    assert!(scene.bounds_min[2] <= -5.9, "front z {}", scene.bounds_min[2]);
    assert!(scene.bounds_max[2] >= 59.9, "back z {}", scene.bounds_max[2]);
    // Front, bevel and side meshes all present.
    let mats: Vec<usize> = scene.meshes.iter().map(|m| m.material).collect();
    assert!(mats.contains(&0) && mats.contains(&1) && mats.contains(&2) && mats.contains(&3));
}

#[test]
fn extrusion_renders_hole_and_side_when_rotated() {
    let (mut project, comp_id) = base_project();
    extruded_ring(&mut project, comp_id);
    let f = render_ring(&project, comp_id, 0.0);
    // Ring body yellow, hole shows background.
    let top = f.pixel(320, 140);
    assert!(top[0] > 0.35 && top[1] > 0.25 && top[2] < 0.35, "ring top lit: {top:?}");
    let hole = f.pixel(320, 180);
    assert!(hole[0] < 0.2 && hole[1] < 0.2, "hole is empty: {hole:?}");
    // Rotate Y: side wall (darker gold) becomes visible.
    let layer = &mut project.comp_mut(comp_id).unwrap().layers[0];
    layer.transform.rotation[1] = Property::new(55.0);
    let f2 = render_ring(&project, comp_id, 0.0);
    let mut side_pixels = 0;
    for y in 100..260 {
        for x in 200..460 {
            let p = f2.pixel(x, y);
            if p[0] > 0.25 && p[0] < 0.85 && p[1] > 0.15 && p[1] < 0.65 && p[2] < 0.25 {
                side_pixels += 1;
            }
        }
    }
    assert!(side_pixels > 200, "side wall pixels {side_pixels}");
}

#[test]
fn extrusion_depth_is_keyframable() {
    let (mut project, comp_id) = base_project();
    extruded_ring(&mut project, comp_id);
    let layer = &mut project.comp_mut(comp_id).unwrap().layers[0];
    layer.transform.rotation[1] = Property::new(70.0);
    layer.extrusion.depth = Property::new(0.0);
    layer.extrusion.depth.set_keyframe(0.0, 0.0);
    layer.extrusion.depth.set_keyframe(10.0, 160.0);
    let count_lit = |f: &Frame| {
        let mut n = 0;
        for y in 60..300 {
            for x in 120..540 {
                let p = f.pixel(x, y);
                if p[0] > 0.2 && p[1] > 0.12 {
                    n += 1;
                }
            }
        }
        n
    };
    let thin = count_lit(&render_ring(&project, comp_id, 0.0));
    let deep = count_lit(&render_ring(&project, comp_id, 10.0));
    assert!(deep > thin + 500, "deep {deep} vs thin {thin}");
}
