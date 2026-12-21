use kasane_core::*;
use kasane_render::{render_frame, Frame, RenderOptions, SourceProvider};
use std::sync::Arc;

fn cube_scene(metallic: f32, roughness: f32) -> ModelScene {
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        ([0.0, 0.0, -1.0], [[-1.0,-1.0,-1.0],[1.0,-1.0,-1.0],[1.0,1.0,-1.0],[-1.0,1.0,-1.0]]),
        ([0.0, 0.0, 1.0], [[1.0,-1.0,1.0],[-1.0,-1.0,1.0],[-1.0,1.0,1.0],[1.0,1.0,1.0]]),
        ([1.0, 0.0, 0.0], [[1.0,-1.0,-1.0],[1.0,-1.0,1.0],[1.0,1.0,1.0],[1.0,1.0,-1.0]]),
        ([-1.0, 0.0, 0.0], [[-1.0,-1.0,1.0],[-1.0,-1.0,-1.0],[-1.0,1.0,-1.0],[-1.0,1.0,1.0]]),
        ([0.0, -1.0, 0.0], [[-1.0,-1.0,1.0],[1.0,-1.0,1.0],[1.0,-1.0,-1.0],[-1.0,-1.0,-1.0]]),
        ([0.0, 1.0, 0.0], [[-1.0,1.0,-1.0],[1.0,1.0,-1.0],[1.0,1.0,1.0],[-1.0,1.0,1.0]]),
    ];
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (normal, corners) in faces {
        let base = vertices.len() as u32;
        for c in corners {
            vertices.push(ModelVertex { position: c, normal, ..Default::default() });
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    ModelScene {
        meshes: vec![ModelMesh {
            name: "cube".into(), vertices: vertices.into(), indices: indices.into(), material: 0, node: 0, skin: None,
        }],
        materials: vec![ModelMaterial {
            base_color: [1.0, 1.0, 1.0, 1.0], metallic, roughness,
            ..Default::default()
        }],
        nodes: vec![ModelNode::default()],
        bounds_min: [-1.0; 3],
        bounds_max: [1.0; 3],
        original_size: 2.0,
        ..Default::default()
    }
}

struct ModelProvider {
    scene: Arc<ModelScene>,
    env_color: [f64; 4],
}
impl SourceProvider for ModelProvider {
    fn layer_frame(&mut self, _p: &Project, _c: &Composition, _l: &Layer, _t: f64)
        -> Option<Arc<Frame>> { None }
    fn model_scene(&mut self, _a: &Asset) -> Option<Arc<ModelScene>> {
        Some(self.scene.clone())
    }
    fn asset_frame(&mut self, _p: &Project, _c: &Composition, _a: &Asset, t: f64)
        -> Option<Arc<Frame>> {
        // "Video" environment: red before frame 15, blue after.
        let c = if t < 15.0 { [1.0, 0.05, 0.05, 1.0] } else { [0.05, 0.05, 1.0, 1.0] };
        let _ = self.env_color;
        Some(Arc::new(Frame::filled(128, 64, c)))
    }
}

fn base() -> (Project, Id, Id) {
    let mut project = Project::new("v06".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.width = 320;
        comp.height = 180;
        comp.fps = 30.0;
        comp.duration_frames = 90;
        comp.background = [0.0, 0.0, 0.0, 1.0];
    }
    let asset_id = project.alloc_id();
    project.assets.push(Asset {
        id: asset_id, name: "cube.glb".into(), path: "cube.glb".into(),
        kind: AssetKind::Model, width: 12, height: 24,
        duration_sec: 0.0, fps: 0.0, has_audio: false,
    });
    (project, comp_id, asset_id)
}

fn add_model(p: &mut Project, c: Id, asset: Id, pos: (f64, f64, f64), data: ModelData) -> Id {
    let comp = p.comp(c).unwrap().clone();
    let mut layer = Layer::new(0, "model".into(),
        LayerKind::Model { asset, data: Box::new(data) }, &comp);
    layer.id = p.alloc_id();
    layer.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(pos.2)];
    layer.transform.scale = [Property::new(25.0), Property::new(25.0), Property::new(25.0)];
    let id = layer.id;
    p.comp_mut(c).unwrap().layers.insert(0, layer);
    id
}

fn add_solid(p: &mut Project, c: Id, color: [f64; 4], pos: (f64, f64, f64), is_3d: bool) -> Id {
    let comp = p.comp(c).unwrap().clone();
    let mut layer = Layer::new(0, "solid".into(),
        LayerKind::Solid { color, width: 320, height: 180 }, &comp);
    layer.id = p.alloc_id();
    layer.is_3d = is_3d;
    layer.transform.position = [Property::new(pos.0), Property::new(pos.1), Property::new(pos.2)];
    layer.transform.anchor = [Property::new(160.0), Property::new(90.0), Property::new(0.0)];
    let id = layer.id;
    p.comp_mut(c).unwrap().layers.insert(0, layer);
    id
}

fn render(p: &Project, c: Id, t: f64, provider: &mut ModelProvider) -> Frame {
    render_frame(p, c, t, provider, RenderOptions::default()).unwrap()
}

#[test]
fn model_renders_and_reflects_video_env() {
    let (mut p, c, asset) = base();
    let env_asset = p.alloc_id();
    p.assets.push(Asset {
        id: env_asset, name: "env.mp4".into(), path: "env.mp4".into(),
        kind: AssetKind::Video, width: 128, height: 64,
        duration_sec: 3.0, fps: 30.0, has_audio: false,
    });
    let mut data = ModelData::default();
    data.env_source = EnvSource::Asset(env_asset);
    data.env_mode = EnvMode::Flat;
    add_model(&mut p, c, asset, (160.0, 90.0, 0.0), data);
    let mut provider = ModelProvider {
        scene: Arc::new(cube_scene(1.0, 0.05)),
        env_color: [0.0; 4],
    };
    let red = render(&p, c, 0.0, &mut provider).pixel(160, 90);
    let blue = render(&p, c, 30.0, &mut provider).pixel(160, 90);
    assert!(red[0] > red[2] * 1.8, "red env reflection: {red:?}");
    assert!(blue[2] > blue[0] * 1.8, "blue env reflection: {blue:?}");
}

#[test]
fn depth_integration_plane_intersects_model() {
    // A 3D plane slicing through the cube centre: the half of
    // the cube in front of the plane must cover it, the half
    // behind must be covered. Plane is green, cube is white
    // matte lit by studio env; check centre vs cube edge.
    let (mut p, c, asset) = base();
    // Backdrop first (bottom), then cube, then slicing plane on
    // top of the stack but at z=0 through the cube centre.
    add_solid(&mut p, c, [0.1, 0.1, 0.1, 1.0], (160.0, 90.0, 400.0), true);
    let model = add_model(&mut p, c, asset, (160.0, 90.0, 0.0), ModelData::default());
    // Rotate the cube so its visible surface depth varies
    // across the silhouette (a front-facing cube face would
    // correctly occlude a centre plane everywhere).
    {
        let l = p.comp_mut(c).unwrap().layer_mut(model).unwrap();
        l.transform.rotation[1] = Property::new(38.0);
        l.transform.scale = [Property::new(18.0), Property::new(18.0), Property::new(18.0)];
    }
    // Plane rotated around Y so it cuts diagonally: left part in
    // front of the cube, right part behind it.
    let plane = add_solid(&mut p, c, [0.0, 1.0, 0.0, 1.0], (160.0, 90.0, 0.0), true);
    p.comp_mut(c).unwrap().layer_mut(plane).unwrap()
        .transform.rotation[1] = Property::new(-55.0);
    let mut provider = ModelProvider {
        scene: Arc::new(cube_scene(0.0, 0.7)),
        env_color: [0.0; 4],
    };
    let f = render(&p, c, 0.0, &mut provider);
    // Scan the centre row: both green (plane in front) and
    // non-green cube pixels must appear inside the cube span,
    // proving per-pixel depth rather than painter order.
    let row: Vec<[f32; 4]> = (110..210).map(|x| f.pixel(x, 90)).collect();
    let green = row.iter().filter(|px| px[1] > 0.7 && px[0] < 0.3).count();
    let cube = row.iter().filter(|px| px[0] > 0.25 && px[1] < 0.75).count();
    assert!(green > 5, "plane-in-front pixels: {green}");
    assert!(cube > 5, "cube-in-front pixels: {cube}");
}

#[test]
fn model_casts_shadow_on_plane() {
    let (mut p, c, asset) = base();
    // Receiving plane behind, model in front, light in front.
    let plane = add_solid(&mut p, c, [0.85, 0.85, 0.85, 1.0], (160.0, 90.0, 300.0), true);
    let model = add_model(&mut p, c, asset, (160.0, 90.0, 0.0), ModelData::default());
    p.comp_mut(c).unwrap().layer_mut(model).unwrap().material.casts_shadow = true;
    let comp = p.comp(c).unwrap().clone();
    let mut light = Layer::new(0, "light".into(),
        LayerKind::Light { intensity: 1.6, color: [1.0, 1.0, 1.0, 1.0] }, &comp);
    light.id = p.alloc_id();
    light.is_3d = true;
    light.transform.position = [Property::new(60.0), Property::new(20.0), Property::new(-500.0)];
    p.comp_mut(c).unwrap().layers.insert(0, light);
    let _ = plane;
    let mut provider = ModelProvider {
        scene: Arc::new(cube_scene(0.0, 0.7)),
        env_color: [0.0; 4],
    };
    let f = render(&p, c, 0.0, &mut provider);
    // Somewhere on the plane (away from the cube itself) must be
    // measurably darker than the lit plane corners.
    let corner = f.pixel(75, 25)[0];
    let mut darkest = 1.0f32;
    for y in 15..165 {
        for x in 65..255 {
            // Skip the cube region roughly.
            if (120..200).contains(&x) && (50..130).contains(&y) {
                continue;
            }
            darkest = darkest.min(f.pixel(x, y)[0]);
        }
    }
    assert!(darkest < corner - 0.08,
        "shadow darkens plane: corner {corner} darkest {darkest}");
}
