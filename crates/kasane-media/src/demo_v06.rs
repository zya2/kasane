//! v0.6 demo: 3D models with light + video reflection.
//!
//! Generates its own assets (no external files): a metallic
//! torus knot as GLB (with a node rotation animation), a chrome
//! sphere as OBJ+MTL, and an equirect-style environment video
//! rendered by Kasane itself (moving colour bands, blurred +
//! contrast-boosted per the AE environment-light recipe). The
//! main comp reflects that video in both models while a light
//! sweeps and shadows move on the floor.

use crate::tools::FfmpegTools;
use crate::MediaError;
use kasane_core::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

// ---------- procedural torus knot -> GLB ----------

fn torus_knot(p: f32, q: f32, tubular: usize, radial: usize, tube: f32)
    -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u32>)
{
    let centre = |t: f32| -> [f32; 3] {
        let r = 2.0 + (q * t).cos();
        [r * (p * t).cos(), r * (p * t).sin(), (q * t).sin()]
    };
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    // Parallel-transport frames (a fixed up vector flips the
    // frame where the tangent crosses it, slicing the tube).
    let tangent_at = |t: f32| -> [f32; 3] {
        let c = centre(t);
        let c2 = centre(t + 0.01);
        norm3([c2[0] - c[0], c2[1] - c[1], c2[2] - c[2]])
    };
    let mut frames: Vec<([f32; 3], [f32; 3])> = Vec::new();
    {
        let t0 = tangent_at(0.0);
        let up = if t0[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
        let mut n1 = norm3(cross3(up, t0));
        for i in 0..=tubular {
            let t = i as f32 / tubular as f32 * std::f32::consts::TAU;
            let tangent = tangent_at(t);
            // Project previous normal onto the plane normal to
            // the tangent (parallel transport, no flips).
            let d = n1[0] * tangent[0] + n1[1] * tangent[1] + n1[2] * tangent[2];
            n1 = norm3([
                n1[0] - tangent[0] * d,
                n1[1] - tangent[1] * d,
                n1[2] - tangent[2] * d,
            ]);
            let n2 = cross3(tangent, n1);
            frames.push((n1, n2));
        }
        // Distribute the closure twist so the seam ring matches.
        let (first_n1, _) = frames[0];
        let (last_n1, last_n2) = frames[tubular];
        let twist = (last_n1[0] * first_n1[0] + last_n1[1] * first_n1[1] + last_n1[2] * first_n1[2])
            .clamp(-1.0, 1.0)
            .acos()
            * {
                let s = last_n2[0] * first_n1[0] + last_n2[1] * first_n1[1] + last_n2[2] * first_n1[2];
                if s < 0.0 { -1.0 } else { 1.0 }
            };
        for i in 0..=tubular {
            let a = -twist * i as f32 / tubular as f32;
            let (n1, n2) = frames[i];
            frames[i] = (
                [
                    n1[0] * a.cos() + n2[0] * a.sin(),
                    n1[1] * a.cos() + n2[1] * a.sin(),
                    n1[2] * a.cos() + n2[2] * a.sin(),
                ],
                [
                    -n1[0] * a.sin() + n2[0] * a.cos(),
                    -n1[1] * a.sin() + n2[1] * a.cos(),
                    -n1[2] * a.sin() + n2[2] * a.cos(),
                ],
            );
        }
    }
    for i in 0..=tubular {
        let t = i as f32 / tubular as f32 * std::f32::consts::TAU;
        let c = centre(t);
        let (n1, n2) = frames[i];
        for j in 0..=radial {
            let a = j as f32 / radial as f32 * std::f32::consts::TAU;
            let dir = [
                n1[0] * a.cos() + n2[0] * a.sin(),
                n1[1] * a.cos() + n2[1] * a.sin(),
                n1[2] * a.cos() + n2[2] * a.sin(),
            ];
            positions.push([
                c[0] + dir[0] * tube,
                c[1] + dir[1] * tube,
                c[2] + dir[2] * tube,
            ]);
            normals.push(dir);
            uvs.push([i as f32 / tubular as f32 * 6.0, j as f32 / radial as f32]);
        }
    }
    let mut indices = Vec::new();
    let ring = (radial + 1) as u32;
    for i in 0..tubular as u32 {
        for j in 0..radial as u32 {
            let a = i * ring + j;
            let b = a + ring;
            indices.extend([a, b, a + 1, b, b + 1, a + 1]);
        }
    }
    (positions, normals, uvs, indices)
}

fn norm3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-9);
    [v[0] / l, v[1] / l, v[2] / l]
}
fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Minimal GLB writer: one mesh, PBR material, node rotation
/// animation (2s, Y axis) so embedded animation is exercised.
fn write_glb(path: &Path) -> Result<(), MediaError> {
    let (positions, normals, uvs, indices) = torus_knot(2.0, 3.0, 220, 36, 0.62);
    let mut bin: Vec<u8> = Vec::new();
    let mut push_f32 = |bin: &mut Vec<u8>, data: &[f32]| -> (usize, usize) {
        let offset = bin.len();
        for v in data {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        (offset, data.len() * 4)
    };
    let pos_flat: Vec<f32> = positions.iter().flat_map(|p| *p).collect();
    let (pos_off, pos_len) = push_f32(&mut bin, &pos_flat);
    let nrm_flat: Vec<f32> = normals.iter().flat_map(|p| *p).collect();
    let (nrm_off, nrm_len) = push_f32(&mut bin, &nrm_flat);
    let uv_flat: Vec<f32> = uvs.iter().flat_map(|p| *p).collect();
    let (uv_off, uv_len) = push_f32(&mut bin, &uv_flat);
    let idx_off = bin.len();
    for i in &indices {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    let idx_len = indices.len() * 4;
    // Animation: times + quaternions (Y rotation 0 -> 360deg).
    let times = [0.0f32, 1.0, 2.0];
    let (time_off, time_len) = push_f32(&mut bin, &times);
    let mut quats: Vec<f32> = Vec::new();
    for k in 0..3 {
        let a = k as f32 * std::f32::consts::PI; // 0, 180, 360
        quats.extend([0.0, (a / 2.0).sin(), 0.0, (a / 2.0).cos()]);
    }
    let (quat_off, quat_len) = push_f32(&mut bin, &quats);
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &positions {
        for i in 0..3 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    let json = serde_json::json!({
        "asset": {"version": "2.0", "generator": "Kasane demo generator"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": "TorusKnot"}],
        "meshes": [{"name": "TorusKnot", "primitives": [{
            "attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2},
            "indices": 3, "material": 0
        }]}],
        "materials": [{
            "name": "GoldMetal",
            "pbrMetallicRoughness": {
                "baseColorFactor": [1.0, 0.78, 0.35, 1.0],
                "metallicFactor": 1.0,
                "roughnessFactor": 0.18
            },
            "doubleSided": true
        }],
        "animations": [{
            "name": "Spin",
            "channels": [{"sampler": 0, "target": {"node": 0, "path": "rotation"}}],
            "samplers": [{"input": 4, "output": 5, "interpolation": "LINEAR"}]
        }],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": positions.len(),
             "type": "VEC3", "min": min, "max": max},
            {"bufferView": 1, "componentType": 5126, "count": normals.len(), "type": "VEC3"},
            {"bufferView": 2, "componentType": 5126, "count": uvs.len(), "type": "VEC2"},
            {"bufferView": 3, "componentType": 5125, "count": indices.len(), "type": "SCALAR"},
            {"bufferView": 4, "componentType": 5126, "count": 3, "type": "SCALAR",
             "min": [0.0], "max": [2.0]},
            {"bufferView": 5, "componentType": 5126, "count": 3, "type": "VEC4"}
        ],
        "bufferViews": [
            {"buffer": 0, "byteOffset": pos_off, "byteLength": pos_len},
            {"buffer": 0, "byteOffset": nrm_off, "byteLength": nrm_len},
            {"buffer": 0, "byteOffset": uv_off, "byteLength": uv_len},
            {"buffer": 0, "byteOffset": idx_off, "byteLength": idx_len},
            {"buffer": 0, "byteOffset": time_off, "byteLength": time_len},
            {"buffer": 0, "byteOffset": quat_off, "byteLength": quat_len}
        ],
        "buffers": [{"byteLength": bin.len()}]
    });
    let mut json_bytes = serde_json::to_vec(&json).map_err(|e| MediaError::Io(e.to_string()))?;
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out: Vec<u8> = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    std::fs::write(path, out).map_err(|e| MediaError::Io(e.to_string()))
}

/// Chrome sphere as OBJ + MTL.
fn write_obj_sphere(dir: &Path) -> Result<PathBuf, MediaError> {
    let (lat, lon) = (48usize, 72usize);
    let mut obj = String::from("mtllib chrome-sphere.mtl\no ChromeSphere\nusemtl Chrome\n");
    for i in 0..=lat {
        let theta = i as f32 / lat as f32 * std::f32::consts::PI;
        for j in 0..=lon {
            let phi = j as f32 / lon as f32 * std::f32::consts::TAU;
            let p = [
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            ];
            obj += &format!("v {:.6} {:.6} {:.6}\n", p[0], p[1], p[2]);
            obj += &format!("vn {:.6} {:.6} {:.6}\n", p[0], p[1], p[2]);
            obj += &format!("vt {:.4} {:.4}\n", j as f32 / lon as f32, i as f32 / lat as f32);
        }
    }
    let ring = (lon + 1) as u32;
    for i in 0..lat as u32 {
        for j in 0..lon as u32 {
            let a = i * ring + j + 1;
            let b = a + ring;
            obj += &format!("f {a}/{a}/{a} {b}/{b}/{b} {}/{}/{}\n", a + 1, a + 1, a + 1);
            obj += &format!("f {b}/{b}/{b} {}/{}/{} {}/{}/{}\n",
                b + 1, b + 1, b + 1, a + 1, a + 1, a + 1);
        }
    }
    let mtl = "newmtl Chrome\nKd 1.0 1.0 1.0\nKs 1.0 1.0 1.0\nNs 900\nillum 2\n";
    std::fs::write(dir.join("chrome-sphere.mtl"), mtl)
        .map_err(|e| MediaError::Io(e.to_string()))?;
    let path = dir.join("chrome-sphere.obj");
    std::fs::write(&path, obj).map_err(|e| MediaError::Io(e.to_string()))?;
    Ok(path)
}

/// Environment video: moving colour bands + bright blobs,
/// blurred and contrast-boosted (the AE recipe), rendered by
/// Kasane and encoded to MP4. 2:1 equirect layout.
fn build_env_video(dir: &Path, tools: &FfmpegTools) -> Result<PathBuf, MediaError> {
    let mut project = Project::new("env".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "環境マップ（動画反射用）".into();
        comp.width = 1024;
        comp.height = 512;
        comp.fps = 30.0;
        comp.duration_frames = 180;
        comp.background = [0.02, 0.02, 0.05, 1.0];
    }
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layers: Vec<Layer> = Vec::new();
    let mut mk = |project: &mut Project, name: &str, kind: LayerKind, anchor: (f64, f64)| {
        let mut l = Layer::new(project.alloc_id(), name.into(), kind, &comp);
        l.transform.anchor = [Property::new(anchor.0), Property::new(anchor.1), Property::new(0.0)];
        l
    };
    // Gradient backdrop.
    let mut grad = mk(&mut project, "グラデーション",
        LayerKind::Solid { color: [0.05, 0.05, 0.12, 1.0], width: 1024, height: 512 },
        (512.0, 256.0));
    grad.transform.position = [Property::new(512.0), Property::new(256.0), Property::new(0.0)];
    let mut e = Effect::new(project.alloc_id(), EffectKind::FourColorGradient);
    for (i, v) in [0.05,0.1,0.5, 0.6,0.05,0.7, 0.0,0.5,0.6, 0.5,0.2,0.05, 1.0]
        .iter().enumerate()
    {
        e.params[i].prop = Property::new(*v);
    }
    grad.effects.push(e);
    layers.push(grad);
    // Moving bright bands / blobs (these become light streaks).
    let blobs = [
        ([1.0, 0.85, 0.4, 1.0], 180.0, 140.0, 60.0, 964.0),
        ([0.3, 0.9, 1.0, 1.0], 120.0, 320.0, 964.0, 60.0),
        ([1.0, 0.25, 0.6, 1.0], 150.0, 230.0, 200.0, 820.0),
        ([0.5, 1.0, 0.5, 1.0], 90.0, 90.0, 850.0, 150.0),
    ];
    for (i, (color, size, y, x0, x1)) in blobs.iter().enumerate() {
        let mut blob = mk(&mut project, &format!("光の帯{}", i + 1),
            LayerKind::Shape(ShapeData {
                shape: ShapeKind::Ellipse, width: *size * 2.2, height: *size,
                fill: *color, ..Default::default()
            }), (size * 1.1, size / 2.0));
        blob.transform.position = [
            Property::animated(&[(0.0, *x0), (180.0, *x1)]),
            Property::new(*y),
            Property::new(0.0),
        ];
        layers.insert(0, blob);
    }
    // Adjustment: strong blur + contrast + exposure (recipe).
    let mut adj = mk(&mut project, "ブラー＋コントラスト",
        LayerKind::Adjustment, (0.0, 0.0));
    let mut blur = Effect::new(project.alloc_id(), EffectKind::GaussianBlur);
    blur.params[0].prop = Property::new(26.0);
    adj.effects.push(blur);
    let mut cc = Effect::new(project.alloc_id(), EffectKind::ColorAdjust);
    cc.params[0].prop = Property::new(0.16); // brightness
    cc.params[1].prop = Property::new(0.45); // contrast
    cc.params[2].prop = Property::new(0.35); // saturation
    adj.effects.push(cc);
    layers.insert(0, adj);
    project.comp_mut(comp_id).unwrap().layers = layers;

    let out = dir.join("env-video.mp4");
    let settings = crate::ExportSettings {
        encoder: Some("libx264".into()),
        preset: "veryfast".into(),
        include_audio: false,
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    crate::export::export_mp4_parallel(
        tools, &project, comp_id, &out, &settings, 0, &cancel, &mut |_, _| {},
    )?;
    Ok(out)
}

pub fn build_demo_v06(
    dir: &Path,
    tools: &FfmpegTools,
) -> Result<(Project, PathBuf), MediaError> {
    std::fs::create_dir_all(dir).map_err(|e| MediaError::Io(e.to_string()))?;
    let glb_path = dir.join("torus-knot.glb");
    write_glb(&glb_path)?;
    let obj_path = write_obj_sphere(dir)?;
    let env_path = build_env_video(dir, tools)?;

    let mut project = Project::new("Kasane v0.6 デモ".into());
    let comp_id = project.active_comp.unwrap();
    {
        let comp = project.comp_mut(comp_id).unwrap();
        comp.name = "v0.6 3Dモデル＋動画反射".into();
        comp.width = 1280;
        comp.height = 720;
        comp.fps = 30.0;
        comp.duration_frames = 180;
        comp.background = [0.03, 0.03, 0.05, 1.0];
        comp.markers = vec![
            Marker { frame: 0.0, label: "動画反射".into() },
            Marker { frame: 90.0, label: "ライト移動・影".into() },
        ];
    }
    let mut add_asset = |project: &mut Project, path: &Path| -> Result<Id, MediaError> {
        let info = crate::tools::probe_media(tools, path)?;
        let id = project.alloc_id();
        project.assets.push(Asset {
            id,
            name: path.file_name().unwrap().to_string_lossy().to_string(),
            path: path.to_string_lossy().to_string(),
            kind: info.kind,
            width: info.width,
            height: info.height,
            duration_sec: info.duration_sec,
            fps: info.fps,
            has_audio: info.has_audio,
        });
        Ok(id)
    };
    let knot_asset = add_asset(&mut project, &glb_path)?;
    let sphere_asset = add_asset(&mut project, &obj_path)?;
    let env_asset = add_asset(&mut project, &env_path)?;

    let comp = project.comp(comp_id).unwrap().clone();
    let mut layers: Vec<Layer> = Vec::new();
    let mut mk = |project: &mut Project, name: &str, kind: LayerKind| {
        Layer::new(project.alloc_id(), name.into(), kind, &comp)
    };

    // Title.
    let mut title = mk(&mut project, "3Dモデルに動画を反射",
        LayerKind::Text(TextData {
            text: "3Dモデルに動画を反射".into(),
            size: 54.0,
            color: [1.0, 1.0, 1.0, 1.0],
            stroke_width: 6.0,
            stroke_color: [0.0, 0.0, 0.0, 0.85],
            ..Default::default()
        }));
    title.transform.anchor = [Property::new(360.0), Property::new(40.0), Property::new(0.0)];
    title.transform.position = [Property::new(640.0), Property::new(84.0), Property::new(0.0)];
    layers.push(title);

    // Camera on a null rig, slow orbit.
    let mut camera = mk(&mut project, "カメラ", LayerKind::Camera);
    camera.is_3d = true;
    if let Some(cam) = &mut camera.camera {
        cam.target = [Property::new(640.0), Property::new(380.0), Property::new(0.0)];
    }
    let mut rig = mk(&mut project, "カメラリグ（ヌル）", LayerKind::Null);
    rig.is_3d = true;
    rig.transform.position = [Property::new(640.0), Property::new(380.0), Property::new(0.0)];
    rig.transform.rotation[1] = Property::animated(&[(0.0, -14.0), (180.0, 14.0)]);
    camera.parent = Some(rig.id);
    // Camera local position relative to the rig.
    let zoom = zoom_for_focal(50.0, 1280.0);
    camera.transform.position = [Property::new(0.0), Property::new(0.0), Property::new(-zoom)];

    // Sweeping light.
    let mut light = mk(&mut project, "ライト",
        LayerKind::Light { intensity: 1.7, color: [1.0, 0.96, 0.9, 1.0] });
    light.is_3d = true;
    light.transform.position = [
        Property::animated(&[(0.0, 240.0), (90.0, 1040.0), (180.0, 240.0)]),
        Property::new(120.0),
        Property::new(-620.0),
    ];

    // Torus knot (GLB, embedded spin animation + video env).
    let mut knot_data = ModelData::default();
    knot_data.env_source = EnvSource::Asset(env_asset);
    knot_data.env_mode = EnvMode::Equirect;
    knot_data.anim_clip = 0;
    knot_data.anim_speed = 0.5;
    let mut knot = mk(&mut project, "トーラスノット（GLB）",
        LayerKind::Model { asset: knot_asset, data: Box::new(knot_data) });
    knot.transform.position = [Property::new(450.0), Property::new(345.0), Property::new(0.0)];
    knot.transform.scale = [Property::new(78.0), Property::new(78.0), Property::new(78.0)];
    knot.transform.rotation[0] = Property::animated(&[(0.0, 18.0), (180.0, 18.0)]);
    knot.material.casts_shadow = true;

    // Chrome sphere (OBJ, roughness keyframed mirror -> satin).
    let mut sphere_data = ModelData::default();
    sphere_data.env_source = EnvSource::Asset(env_asset);
    sphere_data.env_mode = EnvMode::Equirect;
    sphere_data.metallic = Property::new(1.0);
    sphere_data.roughness = Property::animated(&[(0.0, 0.03), (90.0, 0.45), (180.0, 0.03)]);
    sphere_data.env_rotation = Property::animated(&[(0.0, 0.0), (180.0, 120.0)]);
    let mut sphere = mk(&mut project, "クローム球（OBJ）",
        LayerKind::Model { asset: sphere_asset, data: Box::new(sphere_data) });
    sphere.transform.position = [Property::new(880.0), Property::new(365.0), Property::new(60.0)];
    sphere.transform.scale = [Property::new(52.0), Property::new(52.0), Property::new(52.0)];
    sphere.material.casts_shadow = true;

    // Floor receiving shadows.
    let mut floor = mk(&mut project, "床（影を受ける）",
        LayerKind::Solid { color: [0.32, 0.36, 0.46, 1.0], width: 1600, height: 900 });
    floor.is_3d = true;
    floor.transform.anchor = [Property::new(800.0), Property::new(450.0), Property::new(0.0)];
    floor.transform.position = [Property::new(640.0), Property::new(665.0), Property::new(170.0)];
    floor.transform.rotation[0] = Property::new(72.0);
    floor.material.receives_shadow = true;
    floor.material.ambient = 0.5;

    // Backdrop wall.
    let mut wall = mk(&mut project, "背景",
        LayerKind::Solid { color: [0.10, 0.11, 0.17, 1.0], width: 1600, height: 900 });
    wall.is_3d = true;
    wall.transform.anchor = [Property::new(800.0), Property::new(450.0), Property::new(0.0)];
    wall.transform.position = [Property::new(640.0), Property::new(360.0), Property::new(420.0)];
    wall.material.receives_shadow = true;
    wall.material.ambient = 0.6;

    layers.extend([camera, rig, light, knot, sphere, floor, wall]);
    project.comp_mut(comp_id).unwrap().layers = layers;
    let path = dir.join("demo-v06.kasane");
    kasane_core::io::save_project(&project, &path)
        .map_err(|e| MediaError::Io(e.to_string()))?;
    Ok((project, path))
}
