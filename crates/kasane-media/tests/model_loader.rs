//! Model loader tests: hand-generated minimal GLB / glTF+bin,
//! OBJ+MTL and STL (binary/ASCII) fixtures.

use std::path::PathBuf;

use kasane_media::model_loader::{load_model, model_info};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kasane-model-loader-test-{}-{}",
        std::process::id(),
        name
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

fn approx3(a: [f32; 3], b: [f32; 3]) -> bool {
    approx(a[0], b[0]) && approx(a[1], b[1]) && approx(a[2], b[2])
}

// --- minimal PNG encoder (RGBA8, stored zlib blocks) ----------------

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_data = kind.to_vec();
    crc_data.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_data).to_be_bytes());
}

fn make_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut raw = Vec::new();
    for _ in 0..height {
        raw.push(0u8); // filter: none
        for _ in 0..width {
            raw.extend_from_slice(&rgba);
        }
    }
    // zlib stream of stored (uncompressed) blocks.
    let mut zlib = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(chunk) = chunks.next() {
        zlib.push(if chunks.peek().is_none() { 1 } else { 0 });
        zlib.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(chunk.len() as u16)).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    let mut adler_a = 1u32;
    let mut adler_b = 0u32;
    for &b in &raw {
        adler_a = (adler_a + b as u32) % 65521;
        adler_b = (adler_b + adler_a) % 65521;
    }
    zlib.extend_from_slice(&((adler_b << 16) | adler_a).to_be_bytes());

    let mut png = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8bit RGBA
    png_chunk(&mut png, b"IHDR", &ihdr);
    png_chunk(&mut png, b"IDAT", &zlib);
    png_chunk(&mut png, b"IEND", &[]);
    png
}

// --- glTF binary builder ---------------------------------------------

#[derive(Default)]
struct BinBuilder {
    bin: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
}

impl BinBuilder {
    fn add_view(&mut self, bytes: &[u8]) -> usize {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let offset = self.bin.len();
        self.bin.extend_from_slice(bytes);
        self.views.push(format!(
            r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
            offset,
            bytes.len()
        ));
        self.views.len() - 1
    }

    fn add_accessor(
        &mut self,
        view: usize,
        component_type: u32,
        count: usize,
        ty: &str,
        min_max: Option<(&str, &str)>,
    ) -> usize {
        let mm = match min_max {
            Some((min, max)) => format!(r#","min":{},"max":{}"#, min, max),
            None => String::new(),
        };
        self.accessors.push(format!(
            r#"{{"bufferView":{},"componentType":{},"count":{},"type":"{}"{}}}"#,
            view, component_type, count, ty, mm
        ));
        self.accessors.len() - 1
    }

    fn f32_accessor(&mut self, data: &[f32], ty: &str, min_max: Option<(&str, &str)>) -> usize {
        let comps = match ty {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            _ => unreachable!(),
        };
        let mut bytes = Vec::new();
        for v in data {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let view = self.add_view(&bytes);
        self.add_accessor(view, 5126, data.len() / comps, ty, min_max)
    }

    fn u16_accessor(&mut self, data: &[u16], ty: &str) -> usize {
        let comps = if ty == "VEC4" { 4 } else { 1 };
        let mut bytes = Vec::new();
        for v in data {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let view = self.add_view(&bytes);
        self.add_accessor(view, 5123, data.len() / comps, ty, None)
    }

    fn u32_accessor(&mut self, data: &[u32]) -> usize {
        let mut bytes = Vec::new();
        for v in data {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let view = self.add_view(&bytes);
        self.add_accessor(view, 5125, data.len(), "SCALAR", None)
    }

    fn u8_view(&mut self, data: &[u8]) -> usize {
        self.add_view(data)
    }

    /// Fill `{VIEWS}` / `{ACCESSORS}` / `{BINLEN}` placeholders.
    fn json(&self, template: &str) -> String {
        template
            .replace("{VIEWS}", &self.views.join(","))
            .replace("{ACCESSORS}", &self.accessors.join(","))
            .replace("{BINLEN}", &self.bin.len().to_string())
    }

    fn glb(&self, template: &str) -> Vec<u8> {
        let mut json = self.json(template).into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let mut bin = self.bin.clone();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut out = Vec::new();
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&json);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&bin);
        out
    }
}

// --- GLB: triangle + material + embedded texture + skin + animation --

#[test]
fn glb_triangle_material_skin_animation() {
    let dir = temp_dir("glb");
    let mut b = BinBuilder::default();
    let pos = b.f32_accessor(
        &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 3.0, 0.0],
        "VEC3",
        Some(("[0,0,0]", "[2,3,0]")),
    );
    let uv = b.f32_accessor(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0], "VEC2", None);
    let color = b.f32_accessor(
        &[1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0],
        "VEC4",
        None,
    );
    // JOINTS_0 as u8 VEC4, WEIGHTS_0 as f32 VEC4.
    let joints_view = b.u8_view(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let joints = b.add_accessor(joints_view, 5121, 3, "VEC4", None);
    let weights = b.f32_accessor(
        &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        "VEC4",
        None,
    );
    let indices = b.u16_accessor(&[0, 1, 2], "SCALAR");
    let png = make_png(2, 2, [255, 0, 0, 255]);
    let image_view = b.u8_view(&png);
    // Inverse bind matrix: translation (0,-2,0), column-major.
    let mut ibm = [0.0f32; 16];
    ibm[0] = 1.0;
    ibm[5] = 1.0;
    ibm[10] = 1.0;
    ibm[13] = -2.0;
    ibm[15] = 1.0;
    let ibm_acc = b.f32_accessor(&ibm, "MAT4", None);
    let times_t = b.f32_accessor(&[0.0, 1.0], "SCALAR", None);
    let trans_out = b.f32_accessor(&[0.0, 1.0, 0.0, 0.0, 3.0, 2.0], "VEC3", None);
    let times_r = b.f32_accessor(&[0.0, 2.0], "SCALAR", None);
    let s45 = (std::f32::consts::FRAC_PI_4).sin();
    let c45 = (std::f32::consts::FRAC_PI_4).cos();
    let rot_out = b.f32_accessor(&[0.0, 0.0, 0.0, 1.0, 0.0, s45, 0.0, c45], "VEC4", None);

    let template = format!(
        r#"{{
          "asset": {{"version": "2.0"}},
          "scene": 0,
          "scenes": [{{"nodes": [0]}}],
          "nodes": [
            {{"name": "root", "translation": [10,0,0], "children": [1,2]}},
            {{"name": "meshNode", "translation": [0,1,0], "mesh": 0, "skin": 0}},
            {{"name": "joint", "translation": [0,2,0]}}
          ],
          "meshes": [{{"name": "tri", "primitives": [{{
            "attributes": {{"POSITION": {pos}, "TEXCOORD_0": {uv}, "COLOR_0": {color},
                            "JOINTS_0": {joints}, "WEIGHTS_0": {weights}}},
            "indices": {indices}, "material": 0
          }}]}}],
          "materials": [{{
            "name": "red",
            "pbrMetallicRoughness": {{
              "baseColorFactor": [1, 0.5, 0.25, 1],
              "baseColorTexture": {{"index": 0}},
              "metallicFactor": 0.5, "roughnessFactor": 0.25
            }},
            "emissiveFactor": [0.1, 0, 0],
            "doubleSided": true,
            "alphaMode": "MASK", "alphaCutoff": 0.3
          }}],
          "textures": [{{"source": 0}}],
          "images": [{{"bufferView": {image_view}, "mimeType": "image/png"}}],
          "skins": [{{"joints": [2], "inverseBindMatrices": {ibm_acc}, "skeleton": 2}}],
          "animations": [{{
            "name": "move",
            "samplers": [
              {{"input": {times_t}, "output": {trans_out}, "interpolation": "LINEAR"}},
              {{"input": {times_r}, "output": {rot_out}, "interpolation": "STEP"}}
            ],
            "channels": [
              {{"sampler": 0, "target": {{"node": 1, "path": "translation"}}}},
              {{"sampler": 1, "target": {{"node": 1, "path": "rotation"}}}}
            ]
          }}],
          "buffers": [{{"byteLength": {{BINLEN}}}}],
          "bufferViews": [{{VIEWS}}],
          "accessors": [{{ACCESSORS}}]
        }}"#
    );
    let path = dir.join("tri.glb");
    std::fs::write(&path, b.glb(&template)).unwrap();

    let scene = load_model(&path).unwrap();
    assert!(scene.warnings.is_empty(), "warnings: {:?}", scene.warnings);
    assert_eq!(scene.nodes.len(), 3);
    assert!(approx3(scene.nodes[0].translation, [10.0, 0.0, 0.0]));
    assert!(approx3(scene.nodes[1].translation, [0.0, -1.0, 0.0])); // y flipped
    assert_eq!(scene.nodes[1].parent, Some(0));
    assert_eq!(scene.nodes[2].parent, Some(0));

    assert_eq!(scene.meshes.len(), 1);
    let mesh = &scene.meshes[0];
    assert_eq!(mesh.name, "tri");
    assert_eq!(mesh.node, 1);
    assert_eq!(mesh.skin, Some(0));
    assert_eq!(&*mesh.indices, &[0, 2, 1]); // winding flipped
    assert!(approx3(mesh.vertices[0].position, [0.0, 0.0, 0.0]));
    assert!(approx3(mesh.vertices[1].position, [2.0, 0.0, 0.0]));
    assert!(approx3(mesh.vertices[2].position, [0.0, -3.0, 0.0])); // y flipped
                                                                   // No NORMAL attribute: computed, source +z -> Kasane -z.
    for v in mesh.vertices.iter() {
        assert!(approx3(v.normal, [0.0, 0.0, -1.0]), "normal {:?}", v.normal);
        assert_eq!(v.joints, [0, 0, 0, 0]);
        assert!(approx(v.weights[0], 1.0));
    }
    assert_eq!(mesh.vertices[1].uv, [1.0, 0.0]);
    assert_eq!(mesh.vertices[2].color, [0.0, 0.0, 1.0, 1.0]);

    let mat = &scene.materials[mesh.material];
    assert_eq!(mat.name, "red");
    assert_eq!(mat.base_color, [1.0, 0.5, 0.25, 1.0]);
    assert!(approx(mat.metallic, 0.5) && approx(mat.roughness, 0.25));
    assert_eq!(mat.emissive, [0.1, 0.0, 0.0]);
    assert!(mat.double_sided);
    assert!(approx(mat.alpha_cutoff, 0.3));
    let tex = &scene.textures[mat.base_texture.unwrap()];
    assert_eq!((tex.width, tex.height), (2, 2));
    assert_eq!(&tex.rgba[0..4], &[255, 0, 0, 255]);

    assert_eq!(scene.skins.len(), 1);
    assert_eq!(scene.skins[0].joints, vec![2]);
    // F * IBM * F: y translation -2 -> +2.
    assert!(approx(scene.skins[0].inverse_bind[0][13], 2.0));

    // Bind-pose bounds: joint world (10,-2,0) * IBM (0,+2,0)
    // = translation (10,0,0) applied to converted vertices.
    assert!(
        approx3(scene.bounds_min, [10.0, -3.0, 0.0]),
        "{:?}",
        scene.bounds_min
    );
    assert!(
        approx3(scene.bounds_max, [12.0, 0.0, 0.0]),
        "{:?}",
        scene.bounds_max
    );
    assert!(approx(scene.original_size as f32, 3.0));

    assert_eq!(scene.animations.len(), 1);
    let anim = &scene.animations[0];
    assert_eq!(anim.name, "move");
    assert!(approx(anim.duration, 2.0));
    assert_eq!(anim.channels.len(), 2);
    let t = &anim.channels[0];
    assert_eq!(t.node, 1);
    assert!(!t.step);
    assert_eq!(t.times, vec![0.0, 1.0]);
    assert!(approx3(
        [t.values[0][0], t.values[0][1], t.values[0][2]],
        [0.0, -1.0, 0.0]
    ));
    assert!(approx3(
        [t.values[1][0], t.values[1][1], t.values[1][2]],
        [0.0, -3.0, -2.0]
    ));
    let r = &anim.channels[1];
    assert!(r.step);
    // Quaternion (x,y,z,w) -> (x,-y,-z,w).
    assert!(approx(r.values[1][1], -s45) && approx(r.values[1][3], c45));

    let info = model_info(&scene);
    assert!(info.contains("三角形数: 1"), "{}", info);
    assert!(info.contains("move (2.00秒)"), "{}", info);
}

// --- glTF + external bin: matrix node, missing texture, cubic spline,
//     out-of-range index, non-triangle primitive ----------------------

#[test]
fn gltf_external_missing_texture_and_warnings() {
    let dir = temp_dir("gltf");
    let mut b = BinBuilder::default();
    let pos = b.f32_accessor(
        &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        "VEC3",
        Some(("[0,0,0]", "[1,1,0]")),
    );
    let normal = b.f32_accessor(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0], "VEC3", None);
    let indices = b.u32_accessor(&[0, 1, 2, 0, 1, 99]); // second tri invalid
    let line_indices = b.u32_accessor(&[0, 1]);
    let times = b.f32_accessor(&[0.0, 1.0], "SCALAR", None);
    // CUBICSPLINE: in-tangent, value, out-tangent per key.
    let cubic_out = b.f32_accessor(
        &[
            0.0, 0.0, 0.0, // in
            0.0, 0.0, 0.0, // value key0
            0.0, 1.0, 0.0, // out
            0.0, 0.0, 0.0, // in
            0.0, 2.0, 0.0, // value key1
            0.0, 0.0, 0.0, // out
        ],
        "VEC3",
        None,
    );
    let template = format!(
        r#"{{
          "asset": {{"version": "2.0"}},
          "scene": 0,
          "scenes": [{{"nodes": [0]}}],
          "nodes": [
            {{"name": "matrixNode", "children": [1],
              "matrix": [2,0,0,0, 0,2,0,0, 0,0,2,0, 1,2,3,1]}},
            {{"name": "meshNode", "mesh": 0}}
          ],
          "meshes": [{{"primitives": [
            {{"attributes": {{"POSITION": {pos}, "NORMAL": {normal}}},
              "indices": {indices}, "material": 0}},
            {{"attributes": {{"POSITION": {pos}}},
              "indices": {line_indices}, "mode": 1}}
          ]}}],
          "materials": [{{
            "name": "m",
            "pbrMetallicRoughness": {{"baseColorTexture": {{"index": 0}}}}
          }}],
          "textures": [{{"source": 0}}],
          "images": [{{"uri": "missing.png"}}],
          "animations": [{{
            "name": "cubic",
            "samplers": [{{"input": {times}, "output": {cubic_out},
                           "interpolation": "CUBICSPLINE"}}],
            "channels": [{{"sampler": 0,
                           "target": {{"node": 1, "path": "translation"}}}}]
          }}],
          "buffers": [{{"uri": "scene.bin", "byteLength": {{BINLEN}}}}],
          "bufferViews": [{{VIEWS}}],
          "accessors": [{{ACCESSORS}}]
        }}"#
    );
    std::fs::write(dir.join("scene.bin"), &b.bin).unwrap();
    let path = dir.join("scene.gltf");
    std::fs::write(&path, b.json(&template)).unwrap();

    let scene = load_model(&path).unwrap();
    assert_eq!(scene.meshes.len(), 1); // line primitive skipped
    assert_eq!(scene.triangle_count(), 1); // invalid tri dropped
    let mesh = &scene.meshes[0];
    for v in mesh.vertices.iter() {
        assert!(approx3(v.normal, [0.0, 0.0, -1.0]));
    }
    // Matrix node decomposed + converted: T(1,-2,-3), scale 2.
    assert!(approx3(scene.nodes[0].translation, [1.0, -2.0, -3.0]));
    assert!(approx3(scene.nodes[0].scale, [2.0, 2.0, 2.0]));
    assert!(
        approx3(scene.bounds_min, [1.0, -4.0, -3.0]),
        "{:?}",
        scene.bounds_min
    );
    assert!(
        approx3(scene.bounds_max, [3.0, -2.0, -3.0]),
        "{:?}",
        scene.bounds_max
    );

    let mat = &scene.materials[mesh.material];
    assert_eq!(mat.base_texture, None); // missing file -> no texture

    let anim = &scene.animations[0];
    assert_eq!(anim.channels.len(), 1);
    assert!(!anim.channels[0].step);
    assert!(approx3(
        [
            anim.channels[0].values[1][0],
            anim.channels[0].values[1][1],
            anim.channels[0].values[1][2]
        ],
        [0.0, -2.0, 0.0]
    ));

    let warnings = scene.warnings.join("\n");
    assert!(warnings.contains("missing.png"), "{}", warnings);
    assert!(warnings.contains("範囲外"), "{}", warnings);
    assert!(warnings.contains("CUBICSPLINE"), "{}", warnings);
    assert!(warnings.contains("点・線"), "{}", warnings);
}

// --- OBJ + MTL --------------------------------------------------------

#[test]
fn obj_mtl_textures_colors_and_missing() {
    let dir = temp_dir("obj");
    std::fs::write(dir.join("tex.png"), make_png(4, 2, [0, 255, 0, 255])).unwrap();
    std::fs::write(
        dir.join("model.mtl"),
        "newmtl red\nKd 1 0 0\nNs 100\nd 0.5\nmap_Kd tex.png\n\nnewmtl ghost\nKd 0 1 0\nmap_Kd nope.png\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("model.obj"),
        "mtllib model.mtl\no Quad\n\
         v 0 0 0 1 0 0\nv 2 0 0 0 1 0\nv 2 2 0 0 0 1\nv 0 2 0 1 1 1\n\
         vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
         usemtl red\nf 1/1 2/2 3/3 4/4\n\
         usemtl ghost\nf 1/1 3/3 4/4\n",
    )
    .unwrap();

    let scene = load_model(&dir.join("model.obj")).unwrap();
    assert_eq!(scene.nodes.len(), 1); // single root
    assert_eq!(scene.meshes.len(), 2); // split by material
    assert_eq!(scene.triangle_count(), 3);
    assert!(
        approx3(scene.bounds_min, [0.0, -2.0, 0.0]),
        "{:?}",
        scene.bounds_min
    );
    assert!(
        approx3(scene.bounds_max, [2.0, 0.0, 0.0]),
        "{:?}",
        scene.bounds_max
    );
    assert!(approx(scene.original_size as f32, 2.0));

    let red = scene
        .materials
        .iter()
        .find(|m| m.name == "red")
        .expect("red material");
    assert_eq!(red.base_color, [1.0, 0.0, 0.0, 0.5]);
    assert!(approx(red.roughness, (2.0f32 / 102.0).sqrt()));
    assert!(red.double_sided);
    let tex = &scene.textures[red.base_texture.unwrap()];
    assert_eq!((tex.width, tex.height), (4, 2));

    let ghost = scene
        .materials
        .iter()
        .find(|m| m.name == "ghost")
        .expect("ghost material");
    assert_eq!(ghost.base_texture, None);
    assert!(
        scene.warnings.iter().any(|w| w.contains("nope.png")),
        "{:?}",
        scene.warnings
    );

    // Vertex colours + flipped UV v + computed normals.
    let first = &scene.meshes[0];
    assert!(first
        .vertices
        .iter()
        .any(|v| v.color == [1.0, 0.0, 0.0, 1.0]));
    assert!(first.vertices.iter().any(|v| v.uv == [0.0, 1.0])); // vt (0,0) -> v=1
    for v in first.vertices.iter() {
        assert!(approx3(v.normal, [0.0, 0.0, -1.0]), "{:?}", v.normal);
    }
}

#[test]
fn obj_non_finite_position_is_zeroed() {
    let dir = temp_dir("obj-nan");
    std::fs::write(
        dir.join("nan.obj"),
        "v 0 0 0\nv 1 NaN 0\nv 0 1 0\nf 1 2 3\n",
    )
    .unwrap();
    let scene = load_model(&dir.join("nan.obj")).unwrap();
    assert_eq!(scene.triangle_count(), 1);
    assert!(scene.meshes[0]
        .vertices
        .iter()
        .all(|v| v.position.iter().all(|c| c.is_finite())));
}

#[test]
fn obj_texture_downscaled_to_2048() {
    let dir = temp_dir("obj-big-tex");
    std::fs::write(dir.join("big.png"), make_png(3000, 10, [0, 0, 255, 255])).unwrap();
    std::fs::write(dir.join("m.mtl"), "newmtl m\nKd 1 1 1\nmap_Kd big.png\n").unwrap();
    std::fs::write(
        dir.join("m.obj"),
        "mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl m\nf 1/1 2/2 3/3\n",
    )
    .unwrap();
    let scene = load_model(&dir.join("m.obj")).unwrap();
    assert_eq!(scene.textures.len(), 1);
    assert_eq!(scene.textures[0].width, 2048);
    assert_eq!(scene.textures[0].height, 7);
}

// --- STL ---------------------------------------------------------------

#[test]
fn stl_binary() {
    let dir = temp_dir("stl-bin");
    let mut data = vec![0u8; 80];
    data.extend_from_slice(&1u32.to_le_bytes());
    for v in [
        0.0f32, 0.0, 1.0, // facet normal
        0.0, 0.0, 0.0, // v0
        1.0, 0.0, 0.0, // v1
        0.0, 1.0, 0.0, // v2
    ] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    data.extend_from_slice(&0u16.to_le_bytes());
    let path = dir.join("tri.stl");
    std::fs::write(&path, data).unwrap();

    let scene = load_model(&path).unwrap();
    assert_eq!(scene.triangle_count(), 1);
    assert_eq!(scene.meshes.len(), 1);
    let mesh = &scene.meshes[0];
    assert_eq!(&*mesh.indices, &[0, 2, 1]);
    assert!(approx3(mesh.vertices[2].position, [0.0, -1.0, 0.0]));
    for v in mesh.vertices.iter() {
        assert!(approx3(v.normal, [0.0, 0.0, -1.0]));
    }
    assert!(approx3(scene.bounds_min, [0.0, -1.0, 0.0]));
    assert!(approx3(scene.bounds_max, [1.0, 0.0, 0.0]));
    assert_eq!(scene.materials.len(), 1);
    assert_eq!(scene.nodes.len(), 1);
}

#[test]
fn stl_ascii() {
    let dir = temp_dir("stl-ascii");
    let path = dir.join("tri.stl");
    std::fs::write(
        &path,
        "solid tri\n facet normal 0 0 1\n  outer loop\n   vertex 0 0 0\n   vertex 2 0 0\n   vertex 0 2 0\n  endloop\n endfacet\nendsolid tri\n",
    )
    .unwrap();
    let scene = load_model(&path).unwrap();
    assert_eq!(scene.triangle_count(), 1);
    assert!(approx3(scene.bounds_min, [0.0, -2.0, 0.0]));
    assert!(approx3(scene.bounds_max, [2.0, 0.0, 0.0]));
    assert!(approx(scene.original_size as f32, 2.0));
}

// --- errors ------------------------------------------------------------

#[test]
fn unsupported_and_missing_files_error() {
    let dir = temp_dir("errors");
    let path = dir.join("model.fbx");
    std::fs::write(&path, b"junk").unwrap();
    let err = load_model(&path).unwrap_err();
    assert!(err.contains("対応していない"), "{}", err);

    let err = load_model(&dir.join("nope.glb")).unwrap_err();
    assert!(err.contains("見つかりません"), "{}", err);
}
