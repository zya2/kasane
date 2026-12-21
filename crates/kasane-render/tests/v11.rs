//! v0.11: thickness for 2D images / video — front source
//! texture, edge-stretch side walls, source back cap, opaque
//! slab fast path, alpha-shape geometry cache for video.
use kasane_core::*;
use kasane_render::{render_frame, Frame, RenderOptions, SourceProvider};
use std::sync::Arc;

struct FnProvider(Box<dyn Fn(f64) -> Frame>);
impl SourceProvider for FnProvider {
    fn layer_frame(
        &mut self,
        _p: &Project,
        _c: &Composition,
        _l: &Layer,
        t: f64,
    ) -> Option<Arc<Frame>> {
        Some(Arc::new((self.0)(t)))
    }
}

fn base_project() -> (Project, Id) {
    let mut project = Project::new("v11-test".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp_mut(comp_id).unwrap();
    comp.width = 640;
    comp.height = 360;
    comp.duration_frames = 90;
    comp.background = [0.0, 0.0, 0.0, 1.0];
    (project, comp_id)
}

/// Opaque picture: left half red, right half blue.
fn red_blue(w: u32, h: u32) -> Frame {
    let mut f = Frame::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let c = if x < w / 2 {
                [0.9, 0.1, 0.1, 1.0]
            } else {
                [0.1, 0.2, 0.95, 1.0]
            };
            f.set_pixel(x, y, c);
        }
    }
    f
}

fn add_picture(project: &mut Project, comp_id: Id, w: f64, h: f64) -> Id {
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(
        0,
        "picture".into(),
        LayerKind::Image { asset: 999 },
        &comp,
    );
    layer.id = project.alloc_id();
    layer.is_3d = true;
    layer.transform.anchor = [Property::new(w / 2.0), Property::new(h / 2.0), Property::new(0.0)];
    layer.transform.position = [Property::new(320.0), Property::new(180.0), Property::new(0.0)];
    layer.material.ambient = 1.6;
    layer.extrusion.enabled = true;
    layer.extrusion.depth = Property::new(70.0);
    layer.extrusion.bevel = Property::new(0.0);
    // Matte card finish, no environment wash, so hue
    // assertions measure the artwork itself.
    layer.extrusion.front.metallic = 0.0;
    layer.extrusion.front.roughness = 0.9;
    layer.extrusion.side.metallic = 0.0;
    layer.extrusion.side.roughness = 0.9;
    layer.extrusion.reflection = Property::new(0.0);
    layer.extrusion.env_intensity = Property::new(0.0);
    let id = layer.id;
    project.comp_mut(comp_id).unwrap().layers.insert(0, layer);
    id
}

fn layer_mut<'a>(project: &'a mut Project, comp_id: Id, id: Id) -> &'a mut Layer {
    project
        .comp_mut(comp_id)
        .unwrap()
        .layers
        .iter_mut()
        .find(|l| l.id == id)
        .unwrap()
}

fn render(project: &Project, comp_id: Id, t: f64, provider: &mut FnProvider) -> Frame {
    render_frame(project, comp_id, t, provider, RenderOptions::default()).unwrap()
}

#[test]
fn opaque_picture_is_a_slab_not_a_grid() {
    let src = red_blue(800, 450);
    let mut data = ExtrusionData::default();
    data.enabled = true;
    data.depth = Property::new(60.0);
    data.bevel = Property::new(6.0);
    let scene = kasane_render::extrude::build_extrusion_scene(&src, &data, 0.0);
    // Front + bevel rings + 4 walls + back: a handful of
    // quads, not the ~100k-cell grid the silhouette path
    // would build for this size.
    assert!(
        scene.triangle_count() <= 40,
        "slab tris {}",
        scene.triangle_count()
    );
    assert_eq!(scene.materials.len(), 4);
    assert!(scene.materials[0].base_texture.is_some(), "front texture");
    assert!(scene.bounds_min[2] <= -5.9, "front z {}", scene.bounds_min[2]);
    assert!(scene.bounds_max[2] >= 59.9, "back z {}", scene.bounds_max[2]);
    assert!(scene.bounds_max[0] >= 799.0 && scene.bounds_max[1] >= 449.0);
    let mats: Vec<usize> = scene.meshes.iter().map(|m| m.material).collect();
    for m in 0..4 {
        assert!(mats.contains(&m), "material {m} present");
    }
}

#[test]
fn front_source_texture_matches_picture() {
    let (mut project, comp_id) = base_project();
    let id = add_picture(&mut project, comp_id, 240.0, 150.0);
    layer_mut(&mut project, comp_id, id).extrusion.front_texture = true;
    let mut provider = FnProvider(Box::new(|_| red_blue(240, 150)));
    let f = render(&project, comp_id, 0.0, &mut provider);
    let left = f.pixel(260, 180);
    let right = f.pixel(380, 180);
    assert!(left[0] > left[2] + 0.15, "left is red: {left:?}");
    assert!(right[2] > right[0] + 0.15, "right is blue: {right:?}");

    // Material front mode: flat colour, picture not shown.
    let layer = layer_mut(&mut project, comp_id, id);
    layer.extrusion.front_texture = false;
    layer.extrusion.front.color = [0.1, 0.9, 0.2, 1.0];
    let f = render(&project, comp_id, 0.0, &mut provider);
    let left = f.pixel(260, 180);
    let right = f.pixel(380, 180);
    assert!(left[1] > left[0] + 0.15 && left[1] > left[2] + 0.15, "left green: {left:?}");
    assert!(right[1] > right[0] + 0.15 && right[1] > right[2] + 0.15, "right green: {right:?}");
}

#[test]
fn edge_stretch_side_carries_edge_colours() {
    // Front in flat grey material, back in side material:
    // any saturated red/blue pixel can only be a side wall.
    let saturated = |f: &Frame| -> usize {
        let mut n = 0;
        for y in 60..300 {
            for x in 120..520 {
                let p = f.pixel(x, y);
                if (p[0] > 0.3 && p[0] > p[1] + 0.25) || (p[2] > 0.3 && p[2] > p[0] + 0.2) {
                    n += 1;
                }
            }
        }
        n
    };
    let (mut project, comp_id) = base_project();
    let id = add_picture(&mut project, comp_id, 240.0, 150.0);
    {
        let layer = layer_mut(&mut project, comp_id, id);
        layer.extrusion.front_texture = false;
        layer.extrusion.front.color = [0.55, 0.55, 0.55, 1.0];
        layer.extrusion.side_mode = ExtrudeSideMode::EdgeStretch;
        layer.transform.rotation[1] = Property::new(58.0);
    }
    let mut provider = FnProvider(Box::new(|_| red_blue(240, 150)));
    let f = render(&project, comp_id, 0.0, &mut provider);
    let stretched = saturated(&f);
    assert!(stretched > 300, "edge-stretch side pixels {stretched}");

    // Material side mode (gold): no saturated picture colours.
    layer_mut(&mut project, comp_id, id).extrusion.side_mode = ExtrudeSideMode::Material;
    let f = render(&project, comp_id, 0.0, &mut provider);
    let material = saturated(&f);
    assert!(material < stretched / 4, "material side pixels {material}");
}

#[test]
fn cutout_side_uvs_sample_inside_the_silhouette() {
    // Alpha cut-out: filled rect with red left / blue right.
    let mut src = Frame::new(160, 160);
    for y in 30..130 {
        for x in 30..130 {
            let c = if x < 80 { [0.9, 0.1, 0.1, 1.0] } else { [0.1, 0.2, 0.95, 1.0] };
            src.set_pixel(x, y, c);
        }
    }
    let mut data = ExtrusionData::default();
    data.enabled = true;
    data.depth = Property::new(50.0);
    data.bevel = Property::new(0.0);
    data.detail = 4.0;
    data.side_mode = ExtrudeSideMode::EdgeStretch;
    let scene = kasane_render::extrude::build_extrusion_scene(&src, &data, 0.0);
    assert!(scene.materials[2].base_texture.is_some(), "side texture");
    let side = scene.meshes.iter().find(|m| m.material == 2).expect("side mesh");
    // Every side UV must land inside the filled rect (with a
    // small tolerance), never on the transparent surround.
    for v in side.vertices.iter() {
        let (x, y) = (v.uv[0] * 160.0, v.uv[1] * 160.0);
        assert!(
            (29.0..=131.0).contains(&x) && (29.0..=131.0).contains(&y),
            "side uv inside silhouette: ({x}, {y})"
        );
    }
}

#[test]
fn video_front_updates_while_geometry_is_reused() {
    // Same alpha (opaque), picture changes with time.
    let (mut project, comp_id) = base_project();
    let id = add_picture(&mut project, comp_id, 240.0, 150.0);
    layer_mut(&mut project, comp_id, id).extrusion.front_texture = true;
    let mut provider = FnProvider(Box::new(|t| {
        let mut f = Frame::new(240, 150);
        let c = if t < 30.0 { [0.9, 0.1, 0.1, 1.0] } else { [0.1, 0.2, 0.95, 1.0] };
        for y in 0..150 {
            for x in 0..240 {
                f.set_pixel(x, y, c);
            }
        }
        f
    }));
    let f0 = render(&project, comp_id, 0.0, &mut provider);
    let f1 = render(&project, comp_id, 40.0, &mut provider);
    let p0 = f0.pixel(320, 180);
    let p1 = f1.pixel(320, 180);
    assert!(p0[0] > p0[2] + 0.15, "frame 0 red: {p0:?}");
    assert!(p1[2] > p1[0] + 0.15, "frame 40 blue: {p1:?}");

    // Geometry cache: identical alpha shape, different RGB ->
    // the very same vertex buffer is reused.
    let mut data = ExtrusionData::default();
    data.enabled = true;
    data.side_mode = ExtrudeSideMode::EdgeStretch;
    let a = kasane_render::extrude::build_extrusion_scene(&red_blue(240, 150), &data, 0.0);
    let mut green = Frame::new(240, 150);
    for y in 0..150 {
        for x in 0..240 {
            green.set_pixel(x, y, [0.1, 0.9, 0.2, 1.0]);
        }
    }
    let b = kasane_render::extrude::build_extrusion_scene(&green, &data, 0.0);
    assert!(
        Arc::ptr_eq(&a.meshes[0].vertices, &b.meshes[0].vertices),
        "geometry reused across video frames"
    );
    assert_ne!(a.textures[0].rgba, b.textures[0].rgba, "texture refreshed");
}

#[test]
fn alpha_silhouette_follows_changing_video() {
    // Growing disc: silhouette mesh must track the alpha.
    let disc = |r: f64| {
        let mut f = Frame::new(200, 200);
        for y in 0..200 {
            for x in 0..200 {
                let dx = x as f64 - 100.0;
                let dy = y as f64 - 100.0;
                if dx * dx + dy * dy <= r * r {
                    f.set_pixel(x, y, [0.95, 0.8, 0.1, 1.0]);
                }
            }
        }
        f
    };
    let (mut project, comp_id) = base_project();
    let id = add_picture(&mut project, comp_id, 200.0, 200.0);
    {
        let layer = layer_mut(&mut project, comp_id, id);
        layer.extrusion.detail = 3.0;
        layer.extrusion.side_mode = ExtrudeSideMode::EdgeStretch;
        layer.transform.rotation[1] = Property::new(35.0);
    }
    let mut provider = FnProvider(Box::new(move |t| disc(if t < 30.0 { 30.0 } else { 80.0 })));
    let yellow = |f: &Frame| -> usize {
        let mut n = 0;
        for y in 40..320 {
            for x in 140..500 {
                let p = f.pixel(x, y);
                if p[0] > 0.3 && p[1] > 0.2 && p[2] < 0.25 {
                    n += 1;
                }
            }
        }
        n
    };
    let small = yellow(&render(&project, comp_id, 0.0, &mut provider));
    let big = yellow(&render(&project, comp_id, 40.0, &mut provider));
    assert!(big > small * 2, "silhouette grew: {small} -> {big}");
}

#[test]
fn back_source_reads_correctly_from_behind() {
    let (mut project, comp_id) = base_project();
    let id = add_picture(&mut project, comp_id, 240.0, 150.0);
    {
        let layer = layer_mut(&mut project, comp_id, id);
        layer.extrusion.back_mode = ExtrudeBackMode::Source;
        layer.transform.rotation[1] = Property::new(180.0);
    }
    let mut provider = FnProvider(Box::new(|_| red_blue(240, 150)));
    let f = render(&project, comp_id, 0.0, &mut provider);
    // Seen from behind, the artwork still reads left-to-right:
    // red (artwork left) on the viewer's left.
    let left = f.pixel(260, 180);
    let right = f.pixel(380, 180);
    assert!(left[0] > left[2] + 0.15, "back left red: {left:?}");
    assert!(right[2] > right[0] + 0.15, "back right blue: {right:?}");
}

#[test]
fn old_extrusion_json_keeps_legacy_modes() {
    // Pre-v0.11 project JSON has no side_mode / back_mode.
    let data: ExtrusionData =
        serde_json::from_str(r#"{"enabled":true,"front_texture":false}"#).unwrap();
    assert_eq!(data.side_mode, ExtrudeSideMode::Material);
    assert_eq!(data.back_mode, ExtrudeBackMode::SideMaterial);
    // Legacy look: side and back are flat material colour,
    // back takes the side colour, no side texture.
    let src = red_blue(120, 90);
    let scene = kasane_render::extrude::build_extrusion_scene(&src, &data, 0.0);
    assert!(scene.materials[2].base_texture.is_none());
    assert!(scene.materials[3].base_texture.is_none());
    assert_eq!(scene.materials[3].base_color, scene.materials[2].base_color);
    assert!(scene.textures.is_empty(), "no texture needed in legacy modes");
}

/// Manual performance probe (not run in CI):
/// `cargo test --release -p kasane-render --test v11 bench -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_extrusion_video() {
    use std::time::Instant;
    // Alpha-changing video: disc moving across 640x360.
    let frame_at = |i: usize| {
        let mut f = Frame::new(640, 360);
        let cx = 120.0 + (i % 60) as f64 * 6.0;
        for y in 0..360 {
            for x in 0..640 {
                let dx = x as f64 - cx;
                let dy = y as f64 - 180.0;
                if dx * dx + dy * dy <= 110.0 * 110.0 {
                    f.set_pixel(x, y, [0.9, 0.3, 0.2, 1.0]);
                }
            }
        }
        f
    };
    let mut data = ExtrusionData::default();
    data.enabled = true;
    data.depth = Property::new(60.0);
    data.bevel = Property::new(4.0);
    data.side_mode = ExtrudeSideMode::EdgeStretch;
    data.back_mode = ExtrudeBackMode::Source;
    // Pre-generate so frame synthesis is not in the timing.
    let frames: Vec<Frame> = (0..60).map(frame_at).collect();
    let started = Instant::now();
    let mut tris = 0;
    for f in &frames {
        let scene = kasane_render::extrude::build_extrusion_scene(f, &data, 0.0);
        tris = scene.triangle_count();
    }
    println!(
        "alpha video mesh rebuild: {:.2}ms/frame ({} tris, 640x360 detail {})",
        started.elapsed().as_secs_f64() * 1000.0 / 60.0,
        tris,
        data.detail
    );
    // Opaque video: geometry cached, texture refresh only.
    let frames: Vec<Frame> = (0..12)
        .map(|i| {
            let mut f = red_blue(1280, 720);
            f.set_pixel(i as u32, 0, [1.0, 1.0, 1.0, 1.0]);
            f
        })
        .collect();
    let started = Instant::now();
    for i in 0..60 {
        let scene =
            kasane_render::extrude::build_extrusion_scene(&frames[i % frames.len()], &data, 0.0);
        tris = scene.triangle_count();
    }
    println!(
        "opaque video slab scene: {:.2}ms/frame ({} tris, 1280x720)",
        started.elapsed().as_secs_f64() * 1000.0 / 60.0,
        tris
    );
}
