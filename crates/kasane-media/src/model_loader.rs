//! 3D model loading (glTF/GLB, OBJ+MTL, STL) into the
//! renderer-neutral [`ModelScene`] from kasane-core.
//!
//! Coordinate conversion: source formats are y-up / z-toward-viewer,
//! Kasane world space is x-right / y-down / z-away. The conversion
//! F = diag(1, -1, -1) (180° rotation about x) is applied
//! consistently everywhere instead of as a root-node matrix, so the
//! node hierarchy, animation and skinning stay coherent:
//!
//! - vertex positions and normals: `(x, -y, -z)`
//! - node / animation translations: `(x, -y, -z)`
//! - node / animation rotation quaternions: conjugation
//!   `F·R·F⁻¹`, i.e. `(x, y, z, w) -> (x, -y, -z, w)`
//! - scales: unchanged (diagonal matrices commute with F)
//! - inverse bind matrices: `F·IBM·F` (F = F⁻¹), elementwise sign
//!   flips by `F[row] * F[col]`
//! - triangle winding is flipped (`a, b, c -> a, c, b`) to match
//!   the renderer's screen-space (y-down) front-face convention;
//!   vertex normals are *not* negated, they stay outward.
//!
//! `bounds_min/max` are the AABB in converted scene space after
//! node world transforms (skinned meshes use their bind pose).
//! Non-fatal problems (missing textures, dropped features, huge
//! models) are collected in [`ModelScene::warnings`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use kasane_core::model3d::{
    AnimChannel, AnimPath, ModelAnimation, ModelMaterial, ModelMesh, ModelNode, ModelScene,
    ModelSkin, ModelTexture, ModelVertex,
};

/// Triangle count above which a warning (not an error) is issued.
const HUGE_TRIANGLE_COUNT: usize = 2_000_000;
/// Longest texture edge kept after load-time downscaling.
const MAX_TEXTURE_EDGE: u32 = 2048;

/// Load a 3D model by file extension: `glb` / `gltf` / `obj` / `stl`
/// (case-insensitive).
pub fn load_model(path: &Path) -> Result<ModelScene, String> {
    if !path.is_file() {
        return Err(format!(
            "モデルファイルが見つかりません: {}",
            path.display()
        ));
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mut scene = match ext.as_str() {
        "glb" | "gltf" => load_gltf(path)?,
        "obj" => load_obj(path)?,
        "stl" => load_stl(path)?,
        _ => {
            return Err(format!(
                "対応していないモデル形式です: {}（対応: .glb / .gltf / .obj / .stl）",
                path.display()
            ))
        }
    };
    finalize(&mut scene)?;
    Ok(scene)
}

/// Human-readable metadata summary (counts, size, animations).
pub fn model_info(scene: &ModelScene) -> String {
    let size = scene.size();
    let mut out = format!(
        "頂点数: {} / 三角形数: {}\nマテリアル: {} / テクスチャ: {} / ノード: {} / スキン: {}\nサイズ: {:.3} × {:.3} × {:.3}（最大寸法 {:.3}）",
        scene.vertex_count(),
        scene.triangle_count(),
        scene.materials.len(),
        scene.textures.len(),
        scene.nodes.len(),
        scene.skins.len(),
        size[0],
        size[1],
        size[2],
        scene.original_size,
    );
    if !scene.animations.is_empty() {
        let list: Vec<String> = scene
            .animations
            .iter()
            .map(|a| format!("{} ({:.2}秒)", a.name, a.duration))
            .collect();
        out.push_str(&format!("\nアニメーション: {}", list.join(", ")));
    }
    if !scene.warnings.is_empty() {
        out.push_str(&format!("\n警告: {}件", scene.warnings.len()));
    }
    out
}

// ---------------------------------------------------------------------
// Small math / sanitising helpers
// ---------------------------------------------------------------------

fn finite(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn finite3(v: [f32; 3]) -> [f32; 3] {
    [finite(v[0]), finite(v[1]), finite(v[2])]
}

/// Source (y-up) -> Kasane (y-down, z-away) for points/directions.
fn flip3(v: [f32; 3]) -> [f32; 3] {
    [v[0], -v[1], -v[2]]
}

/// Quaternion conjugation by F = diag(1, -1, -1).
fn flip_quat(q: [f32; 4]) -> [f32; 4] {
    normalize_quat([q[0], -q[1], -q[2], q[3]])
}

fn normalize_quat(q: [f32; 4]) -> [f32; 4] {
    let q = [finite(q[0]), finite(q[1]), finite(q[2]), finite(q[3])];
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len < 1e-12 {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        [q[0] / len, q[1] / len, q[2] / len, q[3] / len]
    }
}

fn normalize3(v: [f32; 3]) -> Option<[f32; 3]> {
    let v = finite3(v);
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1e-12 {
        None
    } else {
        Some([v[0] / len, v[1] / len, v[2] / len])
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Column-major 4x4 matrices as `[f32; 16]` (glTF / ModelSkin order).
type Mat4 = [f32; 16];

const IDENTITY: Mat4 = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    // a * b (b applied first), column-major.
    let mut out = [0.0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    out
}

fn mat_from_trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Mat4 {
    let [x, y, z, w] = normalize_quat(q);
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz) = (x * y, x * z, y * z);
    let (wx, wy, wz) = (w * x, w * y, w * z);
    // Rotation columns, each scaled by the matching scale component.
    [
        (1.0 - 2.0 * (yy + zz)) * s[0],
        2.0 * (xy + wz) * s[0],
        2.0 * (xz - wy) * s[0],
        0.0,
        2.0 * (xy - wz) * s[1],
        (1.0 - 2.0 * (xx + zz)) * s[1],
        2.0 * (yz + wx) * s[1],
        0.0,
        2.0 * (xz + wy) * s[2],
        2.0 * (yz - wx) * s[2],
        (1.0 - 2.0 * (xx + yy)) * s[2],
        0.0,
        t[0],
        t[1],
        t[2],
        1.0,
    ]
}

fn mat_transform_point(m: &Mat4, p: [f32; 3]) -> [f32; 3] {
    let x = m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12];
    let y = m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13];
    let z = m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14];
    let w = m[3] * p[0] + m[7] * p[1] + m[11] * p[2] + m[15];
    if w.abs() > 1e-12 && (w - 1.0).abs() > 1e-12 {
        [finite(x / w), finite(y / w), finite(z / w)]
    } else {
        [finite(x), finite(y), finite(z)]
    }
}

/// World matrix per node (parent chain, cycle-guarded).
fn world_matrices(nodes: &[ModelNode]) -> Vec<Mat4> {
    fn compute(nodes: &[ModelNode], idx: usize, out: &mut [Option<Mat4>], depth: usize) {
        if out[idx].is_some() || depth > nodes.len() + 1 {
            return;
        }
        let node = &nodes[idx];
        let local = mat_from_trs(node.translation, node.rotation, node.scale);
        let world = match node.parent {
            Some(p) if p < nodes.len() && p != idx => {
                compute(nodes, p, out, depth + 1);
                match out[p] {
                    Some(pw) => mat_mul(&pw, &local),
                    None => local, // parent cycle: treat as root
                }
            }
            _ => local,
        };
        out[idx] = Some(world);
    }
    let mut out: Vec<Option<Mat4>> = vec![None; nodes.len()];
    for i in 0..nodes.len() {
        compute(nodes, i, &mut out, 0);
    }
    out.into_iter().map(|m| m.unwrap_or(IDENTITY)).collect()
}

// ---------------------------------------------------------------------
// Shared mesh finishing / scene finalising
// ---------------------------------------------------------------------

/// Smooth (area-weighted) normals in source space from source winding.
fn smooth_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![[0.0f32; 3]; positions.len()];
    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= positions.len() || b >= positions.len() || c >= positions.len() {
            continue;
        }
        let n = cross(
            sub(positions[b], positions[a]),
            sub(positions[c], positions[a]),
        );
        for i in [a, b, c] {
            acc[i][0] += n[0];
            acc[i][1] += n[1];
            acc[i][2] += n[2];
        }
    }
    acc.into_iter()
        .map(|n| normalize3(n).unwrap_or([0.0, 0.0, 1.0]))
        .collect()
}

struct RawMesh {
    name: String,
    /// Source-space (y-up) positions.
    positions: Vec<[f32; 3]>,
    /// Source-space normals; `None` (or zero entries) -> computed.
    normals: Option<Vec<[f32; 3]>>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
    /// Source-winding triangle indices.
    indices: Vec<u32>,
    material: usize,
    node: usize,
    skin: Option<usize>,
}

/// Convert a raw source-space mesh to a Kasane-space [`ModelMesh`]:
/// sanitise, fill normals, flip coordinates and winding, drop
/// triangles with out-of-range indices (counted into `warnings`).
fn finish_mesh(raw: RawMesh, warnings: &mut Vec<String>) -> Option<ModelMesh> {
    let n = raw.positions.len();
    if n == 0 || raw.indices.len() < 3 {
        return None;
    }
    let positions: Vec<[f32; 3]> = raw.positions.iter().map(|p| finite3(*p)).collect();

    let provided = raw.normals.filter(|v| v.len() == n);
    let need_computed = match &provided {
        None => true,
        Some(v) => v.iter().any(|n| normalize3(*n).is_none()),
    };
    let computed = if need_computed {
        smooth_normals(&positions, &raw.indices)
    } else {
        Vec::new()
    };

    let mut vertices = Vec::with_capacity(n);
    for i in 0..n {
        let normal_src = match &provided {
            Some(v) => normalize3(v[i])
                .unwrap_or_else(|| computed.get(i).copied().unwrap_or([0.0, 0.0, 1.0])),
            None => computed[i],
        };
        let mut weights = raw.weights.get(i).copied().unwrap_or([0.0; 4]);
        weights = weights.map(finite);
        let wsum: f32 = weights.iter().sum();
        if wsum > 1e-6 && (wsum - 1.0).abs() > 1e-4 {
            weights = weights.map(|w| w / wsum);
        }
        vertices.push(ModelVertex {
            position: flip3(positions[i]),
            normal: flip3(normal_src),
            uv: raw
                .uvs
                .get(i)
                .map(|uv| [finite(uv[0]), finite(uv[1])])
                .unwrap_or([0.0; 2]),
            color: raw.colors.get(i).map(|c| c.map(finite)).unwrap_or([1.0; 4]),
            joints: raw.joints.get(i).copied().unwrap_or([0; 4]),
            weights,
        });
    }

    let mut indices = Vec::with_capacity(raw.indices.len());
    let mut dropped = 0usize;
    for tri in raw.indices.chunks_exact(3) {
        if tri.iter().any(|&i| i as usize >= n) {
            dropped += 1;
            continue;
        }
        // Flip winding for the y-down screen convention.
        indices.extend_from_slice(&[tri[0], tri[2], tri[1]]);
    }
    if dropped > 0 {
        warnings.push(format!(
            "メッシュ「{}」: 範囲外インデックスの三角形{}個を破棄しました",
            raw.name, dropped
        ));
    }
    if indices.is_empty() {
        return None;
    }
    Some(ModelMesh {
        name: raw.name,
        vertices: vertices.into(),
        indices: indices.into(),
        material: raw.material,
        node: raw.node,
        skin: raw.skin,
    })
}

/// Validate indices of material/node references, compute bounds
/// (node world transforms; bind pose for skinned meshes),
/// `original_size`, and the huge-model warning.
fn finalize(scene: &mut ModelScene) -> Result<(), String> {
    if scene.meshes.is_empty() || scene.triangle_count() == 0 {
        return Err("モデル内に三角形メッシュが見つかりませんでした".to_string());
    }
    if scene.materials.is_empty() {
        scene.materials.push(ModelMaterial::default());
    }
    if scene.nodes.is_empty() {
        scene.nodes.push(ModelNode::default());
    }
    for mesh in &mut scene.meshes {
        if mesh.material >= scene.materials.len() {
            mesh.material = 0;
        }
        if mesh.node >= scene.nodes.len() {
            mesh.node = 0;
        }
        if let Some(s) = mesh.skin {
            if s >= scene.skins.len() {
                mesh.skin = None;
            }
        }
    }

    let worlds = world_matrices(&scene.nodes);
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for mesh in &scene.meshes {
        // Bind-pose joint matrices for skinned meshes.
        let joint_mats: Option<Vec<Mat4>> = mesh.skin.and_then(|s| {
            let skin = scene.skins.get(s)?;
            Some(
                skin.joints
                    .iter()
                    .enumerate()
                    .map(|(i, &joint)| {
                        let jw = worlds.get(joint).copied().unwrap_or(IDENTITY);
                        let ibm = skin.inverse_bind.get(i).copied().unwrap_or(IDENTITY);
                        mat_mul(&jw, &ibm)
                    })
                    .collect(),
            )
        });
        for v in mesh.vertices.iter() {
            let p = match &joint_mats {
                Some(jm) if v.weights.iter().sum::<f32>() > 1e-6 => {
                    let mut acc = [0.0f32; 3];
                    for k in 0..4 {
                        if v.weights[k] == 0.0 {
                            continue;
                        }
                        if let Some(m) = jm.get(v.joints[k] as usize) {
                            let q = mat_transform_point(m, v.position);
                            acc[0] += q[0] * v.weights[k];
                            acc[1] += q[1] * v.weights[k];
                            acc[2] += q[2] * v.weights[k];
                        }
                    }
                    acc
                }
                _ => mat_transform_point(&worlds[mesh.node], v.position),
            };
            for axis in 0..3 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
        }
    }
    if min[0].is_finite() {
        scene.bounds_min = min;
        scene.bounds_max = max;
    }
    let size = scene.size();
    scene.original_size = size[0].max(size[1]).max(size[2]).max(0.0) as f64;

    let tris = scene.triangle_count();
    if tris > HUGE_TRIANGLE_COUNT {
        scene.warnings.push(format!(
            "三角形数が{}個と非常に多いため、プレビュー/書き出しが重くなる可能性があります（簡略化はしていません）",
            tris
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------
// Texture decoding
// ---------------------------------------------------------------------

fn texture_from_image(img: image::DynamicImage) -> ModelTexture {
    let (w, h) = (img.width(), img.height());
    let img = if w.max(h) > MAX_TEXTURE_EDGE {
        let scale = MAX_TEXTURE_EDGE as f64 / w.max(h) as f64;
        let nw = ((w as f64 * scale).round() as u32).max(1);
        let nh = ((h as f64 * scale).round() as u32).max(1);
        img.resize_exact(nw, nh, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    ModelTexture {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    }
}

fn decode_texture_bytes(
    bytes: &[u8],
    label: &str,
    warnings: &mut Vec<String>,
) -> Option<ModelTexture> {
    match image::load_from_memory(bytes) {
        Ok(img) => Some(texture_from_image(img)),
        Err(e) => {
            warnings.push(format!(
                "テクスチャをデコードできませんでした（{}）: {}",
                label, e
            ));
            None
        }
    }
}

fn decode_texture_file(
    path: &Path,
    label: &str,
    warnings: &mut Vec<String>,
) -> Option<ModelTexture> {
    // Extension-based format first (TGA has no magic bytes),
    // then content sniffing.
    let decoded = match image::ImageReader::open(path) {
        Ok(reader) => reader.decode().or_else(|_| {
            image::ImageReader::open(path)
                .map_err(image::ImageError::IoError)
                .and_then(|r| r.with_guessed_format().map_err(image::ImageError::IoError))
                .and_then(|r| r.decode())
        }),
        Err(e) => Err(image::ImageError::IoError(e)),
    };
    match decoded {
        Ok(img) => Some(texture_from_image(img)),
        Err(e) => {
            warnings.push(format!(
                "テクスチャを読み込めませんでした（{}: {}）: {}",
                label,
                path.display(),
                e
            ));
            None
        }
    }
}

/// Minimal base64 decoder for `data:` URIs (standard alphabet,
/// whitespace tolerant, padding optional).
fn decode_base64(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut nbits = 0;
    for &c in s.as_bytes() {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        acc = (acc << 6) | val(c)?;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            out.push((acc >> nbits) as u8);
        }
    }
    Some(out)
}

/// Percent-decode a URI path segment string (`%20` etc.).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------------
// glTF / GLB
// ---------------------------------------------------------------------

fn load_gltf(path: &Path) -> Result<ModelScene, String> {
    let mut warnings: Vec<String> = Vec::new();
    let file = std::fs::File::open(path)
        .map_err(|e| format!("モデルを開けません: {}: {}", path.display(), e))?;
    let mut reader = std::io::BufReader::new(file);
    let gltf = match gltf::Gltf::from_reader(&mut reader) {
        Ok(g) => g,
        Err(gltf::Error::Validation(_)) => {
            // Real-world exporters sometimes emit slightly invalid
            // files; retry without validation rather than failing.
            use std::io::{Seek, SeekFrom};
            reader
                .seek(SeekFrom::Start(0))
                .map_err(|e| format!("モデルを読み直せません: {}", e))?;
            warnings.push(
                "glTFバリデーションに問題がありましたが、検証なしで読み込みを継続しました"
                    .to_string(),
            );
            gltf::Gltf::from_reader_without_validation(&mut reader)
                .map_err(|e| format!("glTFを読み込めません: {}: {:?}", path.display(), e))?
        }
        Err(e) => return Err(format!("glTFを読み込めません: {}: {:?}", path.display(), e)),
    };
    let doc = &gltf.document;
    let base = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let buffers = gltf::import_buffers(doc, Some(&base), gltf.blob.clone())
        .map_err(|e| format!("glTFバッファを読み込めません: {:?}", e))?;
    let buffer_data = |buf: gltf::Buffer| buffers.get(buf.index()).map(|d| &d.0[..]);

    for ext in doc.extensions_used() {
        match ext {
            "KHR_draco_mesh_compression" => warnings.push(
                "Draco圧縮メッシュ（KHR_draco_mesh_compression）には未対応のため、該当プリミティブは読み込めない場合があります"
                    .to_string(),
            ),
            "EXT_meshopt_compression" => warnings.push(
                "meshopt圧縮（EXT_meshopt_compression）には未対応のため、正しく読み込めない場合があります"
                    .to_string(),
            ),
            "KHR_materials_pbrSpecularGlossiness" => warnings.push(
                "Specular-Glossinessマテリアル（KHR_materials_pbrSpecularGlossiness）はMetallic-Roughnessとして近似します"
                    .to_string(),
            ),
            "KHR_texture_transform" => warnings.push(
                "テクスチャ変換（KHR_texture_transform）は無視されます".to_string(),
            ),
            "KHR_materials_unlit" => warnings.push(
                "Unlitマテリアル（KHR_materials_unlit）は通常のPBRとして扱います".to_string(),
            ),
            _ => {}
        }
    }

    // --- nodes -------------------------------------------------------
    let node_count = doc.nodes().count();
    let mut parents: Vec<Option<usize>> = vec![None; node_count];
    for node in doc.nodes() {
        for child in node.children() {
            if child.index() < node_count {
                parents[child.index()] = Some(node.index());
            }
        }
    }
    let mut nodes: Vec<ModelNode> = Vec::with_capacity(node_count);
    for node in doc.nodes() {
        let (t, r, s) = match node.transform() {
            gltf::scene::Transform::Decomposed {
                translation,
                rotation,
                scale,
            } => (translation, rotation, scale),
            gltf::scene::Transform::Matrix { matrix } => {
                // Warn when decomposition loses shear.
                let cols: [[f32; 3]; 3] = [
                    [matrix[0][0], matrix[0][1], matrix[0][2]],
                    [matrix[1][0], matrix[1][1], matrix[1][2]],
                    [matrix[2][0], matrix[2][1], matrix[2][2]],
                ];
                let lens: Vec<f32> = cols
                    .iter()
                    .map(|c| (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt())
                    .collect();
                let mut shear = false;
                for a in 0..3 {
                    for b in (a + 1)..3 {
                        if lens[a] > 1e-12 && lens[b] > 1e-12 {
                            let dot = (cols[a][0] * cols[b][0]
                                + cols[a][1] * cols[b][1]
                                + cols[a][2] * cols[b][2])
                                / (lens[a] * lens[b]);
                            if dot.abs() > 1e-3 {
                                shear = true;
                            }
                        }
                    }
                }
                if shear {
                    warnings.push(format!(
                        "ノード「{}」の行列にシアーが含まれるため、TRS分解で近似しました",
                        node.name().unwrap_or("")
                    ));
                }
                if lens.iter().any(|l| *l < 1e-12) {
                    warnings.push(format!(
                        "ノード「{}」の行列にゼロスケールが含まれるため、平行移動のみ適用しました",
                        node.name().unwrap_or("")
                    ));
                    (
                        [matrix[3][0], matrix[3][1], matrix[3][2]],
                        [0.0, 0.0, 0.0, 1.0],
                        [1.0, 1.0, 1.0],
                    )
                } else {
                    node.transform().decomposed()
                }
            }
        };
        nodes.push(ModelNode {
            name: node
                .name()
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("node{}", node.index())),
            parent: parents[node.index()],
            translation: flip3(finite3(t)),
            rotation: flip_quat(r),
            scale: [
                if s[0].is_finite() { s[0] } else { 1.0 },
                if s[1].is_finite() { s[1] } else { 1.0 },
                if s[2].is_finite() { s[2] } else { 1.0 },
            ],
        });
    }

    // --- reachable nodes (default scene) -----------------------------
    let scene_count = doc.scenes().count();
    if scene_count > 1 {
        warnings.push(format!(
            "シーンが{}個ありますが、デフォルトシーンのみ読み込みます",
            scene_count
        ));
    }
    let mut reachable: HashSet<usize> = HashSet::new();
    if let Some(scene) = doc.default_scene().or_else(|| doc.scenes().next()) {
        let mut stack: Vec<usize> = scene.nodes().map(|n| n.index()).collect();
        while let Some(idx) = stack.pop() {
            if !reachable.insert(idx) {
                continue;
            }
            if let Some(node) = doc.nodes().nth(idx) {
                stack.extend(node.children().map(|c| c.index()));
            }
        }
    }
    if reachable.is_empty() {
        reachable = (0..node_count).collect();
    }

    // --- materials & textures ----------------------------------------
    let mut referenced_materials: HashSet<usize> = HashSet::new();
    let mut needs_default_material = false;
    for node in doc.nodes() {
        if let Some(mesh) = node.mesh() {
            for prim in mesh.primitives() {
                match prim.material().index() {
                    Some(i) => {
                        referenced_materials.insert(i);
                    }
                    None => needs_default_material = true,
                }
            }
        }
    }

    let mut textures: Vec<ModelTexture> = Vec::new();
    // glTF image index -> our texture index (None = failed/missing).
    let mut image_cache: HashMap<usize, Option<usize>> = HashMap::new();
    let mut warned_uv_set = false;
    let mut load_texture = |info: &gltf::texture::Info,
                            textures: &mut Vec<ModelTexture>,
                            warnings: &mut Vec<String>|
     -> Option<usize> {
        if info.tex_coord() != 0 && !warned_uv_set {
            warned_uv_set = true;
            warnings
                .push("UVセット1以降を参照するテクスチャがありますが、UV0で代用します".to_string());
        }
        let image = info.texture().source();
        let idx = image.index();
        if let Some(cached) = image_cache.get(&idx) {
            return *cached;
        }
        let decoded = match image.source() {
            gltf::image::Source::View { view, mime_type } => {
                let label = format!("埋め込み画像#{} ({})", idx, mime_type);
                match buffers.get(view.buffer().index()) {
                    Some(data) => {
                        let start = view.offset().min(data.0.len());
                        let end = (view.offset() + view.length()).min(data.0.len());
                        if end > start {
                            decode_texture_bytes(&data.0[start..end], &label, warnings)
                        } else {
                            warnings.push(format!("テクスチャのデータ範囲が不正です（{}）", label));
                            None
                        }
                    }
                    None => {
                        warnings.push(format!("テクスチャのバッファがありません（{}）", label));
                        None
                    }
                }
            }
            gltf::image::Source::Uri { uri, .. } => {
                if let Some(rest) = uri.strip_prefix("data:") {
                    match rest.split_once(',') {
                        Some((meta, payload)) if meta.contains("base64") => {
                            match decode_base64(payload) {
                                Some(bytes) => decode_texture_bytes(
                                    &bytes,
                                    &format!("data URI画像#{}", idx),
                                    warnings,
                                ),
                                None => {
                                    warnings.push(format!(
                                        "data URIテクスチャをデコードできませんでした（画像#{}）",
                                        idx
                                    ));
                                    None
                                }
                            }
                        }
                        _ => {
                            warnings.push(format!(
                                "対応していないdata URIテクスチャです（画像#{}）",
                                idx
                            ));
                            None
                        }
                    }
                } else {
                    let rel = percent_decode(uri);
                    let file_path = base.join(rel.replace('\\', "/"));
                    if file_path.is_file() {
                        decode_texture_file(&file_path, "外部テクスチャ", warnings)
                    } else {
                        warnings.push(format!(
                            "テクスチャファイルが見つかりません: {}",
                            file_path.display()
                        ));
                        None
                    }
                }
            }
        };
        let result = decoded.map(|tex| {
            textures.push(tex);
            textures.len() - 1
        });
        image_cache.insert(idx, result);
        result
    };

    let mut materials: Vec<ModelMaterial> = Vec::new();
    let mut any_blend = false;
    let mut any_normal_or_occlusion = false;
    for (mat_idx, mat) in doc.materials().enumerate() {
        let pbr = mat.pbr_metallic_roughness();
        let referenced = referenced_materials.contains(&mat_idx);
        let (base_tex, mr_tex, emissive_tex) = if referenced {
            (
                pbr.base_color_texture()
                    .and_then(|i| load_texture(&i, &mut textures, &mut warnings)),
                pbr.metallic_roughness_texture()
                    .and_then(|i| load_texture(&i, &mut textures, &mut warnings)),
                mat.emissive_texture()
                    .and_then(|i| load_texture(&i, &mut textures, &mut warnings)),
            )
        } else {
            (None, None, None)
        };
        if mat.normal_texture().is_some() || mat.occlusion_texture().is_some() {
            any_normal_or_occlusion = true;
        }
        let alpha_cutoff = match mat.alpha_mode() {
            gltf::material::AlphaMode::Mask => mat.alpha_cutoff().unwrap_or(0.5),
            gltf::material::AlphaMode::Blend => {
                any_blend = true;
                0.0
            }
            gltf::material::AlphaMode::Opaque => 0.0,
        };
        materials.push(ModelMaterial {
            name: mat
                .name()
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("material{}", mat_idx)),
            base_color: pbr.base_color_factor().map(finite),
            metallic: finite(pbr.metallic_factor()).clamp(0.0, 1.0),
            roughness: finite(pbr.roughness_factor()).clamp(0.0, 1.0),
            emissive: mat.emissive_factor().map(finite),
            base_texture: base_tex,
            metallic_roughness_texture: mr_tex,
            emissive_texture: emissive_tex,
            double_sided: mat.double_sided(),
            alpha_cutoff: finite(alpha_cutoff),
        });
    }
    if any_blend {
        warnings.push(
            "半透明（alphaMode=BLEND）のマテリアルがあります。描画順によっては透け方が変わる場合があります"
                .to_string(),
        );
    }
    if any_normal_or_occlusion {
        warnings.push("法線マップ/オクルージョンマップは無視されます".to_string());
    }
    let default_material = if needs_default_material || materials.is_empty() {
        materials.push(ModelMaterial {
            name: "(マテリアルなし)".to_string(),
            ..ModelMaterial::default()
        });
        materials.len() - 1
    } else {
        0
    };

    // --- skins ---------------------------------------------------------
    let mut skins: Vec<ModelSkin> = Vec::new();
    for skin in doc.skins() {
        let joints: Vec<usize> = skin.joints().map(|j| j.index()).collect();
        let mut inverse_bind: Vec<Mat4> = skin
            .reader(buffer_data)
            .read_inverse_bind_matrices()
            .map(|iter| {
                iter.map(|cols| {
                    // [[f32;4];4] columns -> flat column-major, then
                    // F * IBM * F sign flips.
                    const F: [f32; 4] = [1.0, -1.0, -1.0, 1.0];
                    let mut m = [0.0f32; 16];
                    for c in 0..4 {
                        for r in 0..4 {
                            m[c * 4 + r] = finite(cols[c][r]) * F[r] * F[c];
                        }
                    }
                    m
                })
                .collect()
            })
            .unwrap_or_default();
        if inverse_bind.is_empty() {
            inverse_bind = vec![IDENTITY; joints.len()];
        } else if inverse_bind.len() != joints.len() {
            warnings.push(format!(
                "スキン「{}」の逆バインド行列数（{}）がジョイント数（{}）と一致しないため調整しました",
                skin.name().unwrap_or(""),
                inverse_bind.len(),
                joints.len()
            ));
            inverse_bind.resize(joints.len(), IDENTITY);
        }
        skins.push(ModelSkin {
            joints,
            inverse_bind,
        });
    }

    // If the default scene contains no mesh at all but other nodes
    // do, fall back to every node rather than loading nothing.
    let reachable_has_mesh = doc
        .nodes()
        .any(|n| reachable.contains(&n.index()) && n.mesh().is_some());
    if !reachable_has_mesh && doc.nodes().any(|n| n.mesh().is_some()) {
        warnings.push(
            "デフォルトシーン内にメッシュがなかったため、シーン外のノードも対象にしました"
                .to_string(),
        );
        reachable = (0..node_count).collect();
    }

    // --- meshes --------------------------------------------------------
    let mut meshes: Vec<ModelMesh> = Vec::new();
    let mut warned_morph = false;
    let mut warned_non_triangle = false;
    for node in doc.nodes() {
        if !reachable.contains(&node.index()) {
            continue;
        }
        let Some(mesh) = node.mesh() else { continue };
        let skin_index = node.skin().map(|s| s.index());
        for (prim_idx, prim) in mesh.primitives().enumerate() {
            let name = mesh
                .name()
                .map(|s| s.to_string())
                .unwrap_or_else(|| nodes[node.index()].name.clone());
            let name = if mesh.primitives().count() > 1 {
                format!("{}#{}", name, prim_idx)
            } else {
                name
            };
            if prim.morph_targets().count() > 0 && !warned_morph {
                warned_morph = true;
                warnings.push("モーフターゲットは無視されます".to_string());
            }
            let reader = prim.reader(buffer_data);
            let Some(positions) = reader.read_positions() else {
                warnings.push(format!(
                    "メッシュ「{}」にPOSITIONがないためスキップしました",
                    name
                ));
                continue;
            };
            let positions: Vec<[f32; 3]> = positions.collect();
            let normals: Option<Vec<[f32; 3]>> = reader.read_normals().map(|it| it.collect());
            let uvs: Vec<[f32; 2]> = reader
                .read_tex_coords(0)
                .map(|it| it.into_f32().collect())
                .unwrap_or_default();
            let colors: Vec<[f32; 4]> = reader
                .read_colors(0)
                .map(|it| it.into_rgba_f32().collect())
                .unwrap_or_default();
            let joints: Vec<[u16; 4]> = reader
                .read_joints(0)
                .map(|it| it.into_u16().collect())
                .unwrap_or_default();
            let weights: Vec<[f32; 4]> = reader
                .read_weights(0)
                .map(|it| it.into_f32().collect())
                .unwrap_or_default();
            if skin_index.is_some() && (joints.is_empty() || weights.is_empty()) {
                warnings.push(format!(
                    "メッシュ「{}」はスキン付きですがJOINTS_0/WEIGHTS_0がありません",
                    name
                ));
            }
            if let Some(skin) = skin_index.and_then(|s| skins.get(s)) {
                let bad_joint = joints
                    .iter()
                    .zip(weights.iter())
                    .any(|(j, w)| (0..4).any(|k| w[k] > 0.0 && j[k] as usize >= skin.joints.len()));
                if bad_joint {
                    warnings.push(format!(
                        "メッシュ「{}」にスキンのジョイント数を超えるJOINTS_0があります",
                        name
                    ));
                }
            }
            let raw_indices: Vec<u32> = match reader.read_indices() {
                Some(it) => it.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            let indices: Vec<u32> = match prim.mode() {
                gltf::mesh::Mode::Triangles => raw_indices,
                gltf::mesh::Mode::TriangleStrip => {
                    let mut out = Vec::new();
                    for i in 0..raw_indices.len().saturating_sub(2) {
                        let (a, b, c) = if i % 2 == 0 {
                            (raw_indices[i], raw_indices[i + 1], raw_indices[i + 2])
                        } else {
                            (raw_indices[i + 1], raw_indices[i], raw_indices[i + 2])
                        };
                        if a != b && b != c && a != c {
                            out.extend_from_slice(&[a, b, c]);
                        }
                    }
                    out
                }
                gltf::mesh::Mode::TriangleFan => {
                    let mut out = Vec::new();
                    if raw_indices.len() >= 3 {
                        for i in 1..raw_indices.len() - 1 {
                            let (a, b, c) = (raw_indices[0], raw_indices[i], raw_indices[i + 1]);
                            if a != b && b != c && a != c {
                                out.extend_from_slice(&[a, b, c]);
                            }
                        }
                    }
                    out
                }
                _ => {
                    if !warned_non_triangle {
                        warned_non_triangle = true;
                        warnings.push(
                            "三角形以外のプリミティブ（点・線）はスキップしました".to_string(),
                        );
                    }
                    continue;
                }
            };
            let material = prim.material().index().unwrap_or(default_material);
            if let Some(m) = finish_mesh(
                RawMesh {
                    name,
                    positions,
                    normals,
                    uvs,
                    colors,
                    joints,
                    weights,
                    indices,
                    material,
                    node: node.index(),
                    skin: skin_index,
                },
                &mut warnings,
            ) {
                meshes.push(m);
            }
        }
    }
    // --- animations ----------------------------------------------------
    let mut animations: Vec<ModelAnimation> = Vec::new();
    for anim in doc.animations() {
        let mut channels: Vec<AnimChannel> = Vec::new();
        let mut duration = 0.0f32;
        let mut warned_cubic = false;
        let mut warned_morph_anim = false;
        for channel in anim.channels() {
            let property = channel.target().property();
            let path = match property {
                gltf::animation::Property::Translation => AnimPath::Translation,
                gltf::animation::Property::Rotation => AnimPath::Rotation,
                gltf::animation::Property::Scale => AnimPath::Scale,
                gltf::animation::Property::MorphTargetWeights => {
                    if !warned_morph_anim {
                        warned_morph_anim = true;
                        warnings.push(format!(
                            "アニメーション「{}」のモーフウェイトチャンネルは無視されます",
                            anim.name().unwrap_or("")
                        ));
                    }
                    continue;
                }
            };
            let reader = channel.reader(buffer_data);
            let Some(inputs) = reader.read_inputs() else {
                continue;
            };
            let times: Vec<f32> = inputs.map(finite).collect();
            let Some(outputs) = reader.read_outputs() else {
                continue;
            };
            use gltf::animation::util::ReadOutputs;
            let mut values: Vec<[f32; 4]> = match outputs {
                ReadOutputs::Translations(it) => it.map(|v| [v[0], -v[1], -v[2], 0.0]).collect(),
                ReadOutputs::Scales(it) => it.map(|v| [v[0], v[1], v[2], 0.0]).collect(),
                ReadOutputs::Rotations(it) => it.into_f32().map(flip_quat).collect(),
                ReadOutputs::MorphTargetWeights(_) => continue,
            };
            let interpolation = channel.sampler().interpolation();
            let step = matches!(interpolation, gltf::animation::Interpolation::Step);
            if matches!(interpolation, gltf::animation::Interpolation::CubicSpline) {
                if !warned_cubic {
                    warned_cubic = true;
                    warnings.push(format!(
                        "アニメーション「{}」のCUBICSPLINE補間は接線を落として線形補間で近似します",
                        anim.name().unwrap_or("")
                    ));
                }
                // Output layout per key: in-tangent, value, out-tangent.
                values = values.into_iter().skip(1).step_by(3).collect();
            }
            let count = times.len().min(values.len());
            if count == 0 {
                continue;
            }
            let mut pairs: Vec<(f32, [f32; 4])> = times
                .into_iter()
                .zip(values)
                .take(count)
                .map(|(t, v)| (t, v.map(finite)))
                .collect();
            pairs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let target_node = channel.target().node().index();
            if target_node >= node_count {
                warnings.push(format!(
                    "アニメーション「{}」の対象ノード{}が存在しないためチャンネルをスキップしました",
                    anim.name().unwrap_or(""),
                    target_node
                ));
                continue;
            }
            duration = duration.max(pairs.last().map(|p| p.0).unwrap_or(0.0));
            channels.push(AnimChannel {
                node: target_node,
                path,
                times: pairs.iter().map(|p| p.0).collect(),
                values: pairs.into_iter().map(|p| p.1).collect(),
                step,
            });
        }
        animations.push(ModelAnimation {
            name: anim
                .name()
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("アニメーション{}", anim.index() + 1)),
            duration,
            channels,
        });
    }

    Ok(ModelScene {
        meshes,
        materials,
        textures,
        nodes,
        animations,
        skins,
        warnings,
        ..ModelScene::default()
    })
}

// ---------------------------------------------------------------------
// OBJ + MTL
// ---------------------------------------------------------------------

/// Strip MTL texture options (`map_Kd -s 1 1 1 tex.png`): when the
/// value starts with an option flag, the file name is the last
/// token; otherwise the whole value is the (possibly spaced) name.
fn mtl_texture_name(value: &str) -> String {
    let value = value.trim().trim_matches('"');
    if value.starts_with('-') {
        value
            .split_whitespace()
            .last()
            .unwrap_or(value)
            .trim_matches('"')
            .to_string()
    } else {
        value.to_string()
    }
}

fn load_obj(path: &Path) -> Result<ModelScene, String> {
    let mut warnings: Vec<String> = Vec::new();
    let base = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let options = tobj::LoadOptions {
        single_index: true,
        triangulate: true,
        ignore_points: true,
        ignore_lines: true,
        ..Default::default()
    };
    let (models, materials_result) = tobj::load_obj(path, &options)
        .map_err(|e| format!("OBJを読み込めません: {}: {}", path.display(), e))?;
    let mtl_materials = match materials_result {
        Ok(m) => m,
        Err(e) => {
            warnings.push(format!(
                "MTLを読み込めませんでした（{}）。デフォルトマテリアルで継続します",
                e
            ));
            Vec::new()
        }
    };

    let mut textures: Vec<ModelTexture> = Vec::new();
    let mut texture_cache: HashMap<String, Option<usize>> = HashMap::new();
    let mut load_texture = |raw_name: &str,
                            textures: &mut Vec<ModelTexture>,
                            warnings: &mut Vec<String>|
     -> Option<usize> {
        let name = mtl_texture_name(raw_name);
        if let Some(cached) = texture_cache.get(&name) {
            return *cached;
        }
        let normalized = name.replace('\\', "/");
        let mut candidates: Vec<PathBuf> = vec![base.join(&normalized)];
        if let Some(file_name) = Path::new(&normalized).file_name() {
            candidates.push(base.join(file_name));
        }
        candidates.push(PathBuf::from(&normalized));
        let found = candidates.iter().find(|p| p.is_file());
        let result = match found {
            Some(p) => decode_texture_file(p, "MTLテクスチャ", warnings).map(|tex| {
                textures.push(tex);
                textures.len() - 1
            }),
            None => {
                warnings.push(format!("テクスチャファイルが見つかりません: {}", name));
                None
            }
        };
        texture_cache.insert(name, result);
        result
    };

    let mut materials: Vec<ModelMaterial> = Vec::new();
    for m in &mtl_materials {
        let diffuse = m.diffuse.unwrap_or([0.8, 0.8, 0.8]);
        let alpha = m
            .dissolve
            .or_else(|| {
                m.unknown_param
                    .get("Tr")
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .map(|tr| 1.0 - tr)
            })
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        // PBR MTL extensions (Pr/Pm) win; otherwise approximate
        // roughness from Blinn-Phong shininess Ns: sqrt(2/(Ns+2)).
        let roughness = m
            .unknown_param
            .get("Pr")
            .and_then(|v| v.trim().parse::<f32>().ok())
            .map(|r| r.clamp(0.0, 1.0))
            .or_else(|| {
                m.shininess
                    .map(|ns| (2.0 / (finite(ns).max(0.0) + 2.0)).sqrt().clamp(0.05, 1.0))
            })
            .unwrap_or(0.6);
        let metallic = m
            .unknown_param
            .get("Pm")
            .and_then(|v| v.trim().parse::<f32>().ok())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.0);
        let base_texture = m
            .diffuse_texture
            .as_deref()
            .and_then(|t| load_texture(t, &mut textures, &mut warnings));
        // map_Pr is a grayscale roughness map; the glTF-style
        // metallic-roughness slot reads roughness from G, which a
        // grayscale image satisfies.
        let mr_texture = m
            .unknown_param
            .get("map_Pr")
            .and_then(|t| load_texture(t, &mut textures, &mut warnings));
        let emissive_texture = m
            .unknown_param
            .get("map_Ke")
            .and_then(|t| load_texture(t, &mut textures, &mut warnings));
        materials.push(ModelMaterial {
            name: if m.name.is_empty() {
                format!("material{}", materials.len())
            } else {
                m.name.clone()
            },
            base_color: [
                finite(diffuse[0]),
                finite(diffuse[1]),
                finite(diffuse[2]),
                alpha,
            ],
            metallic,
            roughness,
            emissive: m.emissive.unwrap_or([0.0; 3]).map(finite),
            base_texture,
            metallic_roughness_texture: mr_texture,
            emissive_texture,
            // OBJ has no sidedness; many exports rely on seeing
            // back faces, so default to double-sided.
            double_sided: true,
            alpha_cutoff: 0.0,
        });
    }
    let default_material = {
        materials.push(ModelMaterial {
            name: "(マテリアルなし)".to_string(),
            double_sided: true,
            ..ModelMaterial::default()
        });
        materials.len() - 1
    };

    let root_name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "OBJ".to_string());
    let nodes = vec![ModelNode {
        name: root_name.clone(),
        ..ModelNode::default()
    }];

    let mut meshes: Vec<ModelMesh> = Vec::new();
    for model in &models {
        let mesh = &model.mesh;
        let count = mesh.positions.len() / 3;
        if count == 0 || mesh.indices.len() < 3 {
            continue;
        }
        let positions: Vec<[f32; 3]> = mesh
            .positions
            .chunks_exact(3)
            .map(|c| [c[0], c[1], c[2]])
            .collect();
        let normals: Option<Vec<[f32; 3]>> = if mesh.normals.len() == mesh.positions.len() {
            Some(
                mesh.normals
                    .chunks_exact(3)
                    .map(|c| [c[0], c[1], c[2]])
                    .collect(),
            )
        } else {
            None
        };
        // OBJ UV origin is bottom-left; flip v for image rows.
        let uvs: Vec<[f32; 2]> = if mesh.texcoords.len() == count * 2 {
            mesh.texcoords
                .chunks_exact(2)
                .map(|c| [c[0], 1.0 - c[1]])
                .collect()
        } else {
            Vec::new()
        };
        let colors: Vec<[f32; 4]> = if mesh.vertex_color.len() == mesh.positions.len() {
            mesh.vertex_color
                .chunks_exact(3)
                .map(|c| [c[0], c[1], c[2], 1.0])
                .collect()
        } else {
            Vec::new()
        };
        let material = mesh
            .material_id
            .filter(|&i| i < mtl_materials.len())
            .unwrap_or(default_material);
        let name = if model.name.is_empty() {
            root_name.clone()
        } else {
            model.name.clone()
        };
        if let Some(m) = finish_mesh(
            RawMesh {
                name,
                positions,
                normals,
                uvs,
                colors,
                joints: Vec::new(),
                weights: Vec::new(),
                indices: mesh.indices.to_vec(),
                material,
                node: 0,
                skin: None,
            },
            &mut warnings,
        ) {
            meshes.push(m);
        }
    }

    Ok(ModelScene {
        meshes,
        materials,
        textures,
        nodes,
        warnings,
        ..ModelScene::default()
    })
}

// ---------------------------------------------------------------------
// STL
// ---------------------------------------------------------------------

fn load_stl(path: &Path) -> Result<ModelScene, String> {
    let mut warnings: Vec<String> = Vec::new();
    let file = std::fs::File::open(path)
        .map_err(|e| format!("モデルを開けません: {}: {}", path.display(), e))?;
    let mut reader = std::io::BufReader::new(file);
    let stl = stl_io::read_stl(&mut reader)
        .map_err(|e| format!("STLを読み込めません: {}: {}", path.display(), e))?;

    // STL is a facet soup: expand to per-face vertices so shading
    // stays flat (shared-vertex smooth normals would round edges).
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(stl.faces.len() * 3);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(stl.faces.len() * 3);
    let mut indices: Vec<u32> = Vec::with_capacity(stl.faces.len() * 3);
    let mut degenerate = 0usize;
    for face in &stl.faces {
        let verts: Vec<[f32; 3]> = face
            .vertices
            .iter()
            .map(|&i| {
                stl.vertices
                    .get(i)
                    .map(|v| finite3(v.0))
                    .unwrap_or([0.0; 3])
            })
            .collect();
        let n = normalize3(cross(sub(verts[1], verts[0]), sub(verts[2], verts[0])))
            .or_else(|| normalize3(face.normal.0))
            .unwrap_or([0.0, 0.0, 1.0]);
        if verts[0] == verts[1] || verts[1] == verts[2] || verts[0] == verts[2] {
            degenerate += 1;
        }
        let base_idx = positions.len() as u32;
        positions.extend_from_slice(&verts);
        normals.extend_from_slice(&[n, n, n]);
        indices.extend_from_slice(&[base_idx, base_idx + 1, base_idx + 2]);
    }
    if degenerate > 0 {
        warnings.push(format!("退化した三角形が{}個あります", degenerate));
    }

    let root_name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "STL".to_string());
    let mut meshes = Vec::new();
    if let Some(m) = finish_mesh(
        RawMesh {
            name: root_name.clone(),
            positions,
            normals: Some(normals),
            uvs: Vec::new(),
            colors: Vec::new(),
            joints: Vec::new(),
            weights: Vec::new(),
            indices,
            material: 0,
            node: 0,
            skin: None,
        },
        &mut warnings,
    ) {
        meshes.push(m);
    }

    Ok(ModelScene {
        meshes,
        materials: vec![ModelMaterial {
            name: "(STLデフォルト)".to_string(),
            ..ModelMaterial::default()
        }],
        nodes: vec![ModelNode {
            name: root_name,
            ..ModelNode::default()
        }],
        warnings,
        ..ModelScene::default()
    })
}
