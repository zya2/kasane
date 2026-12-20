//! The compositor: layer stack -> frame.
//!
//! Preview and export call the same `render_frame`; only
//! `RenderOptions::scale` and motion-blur sampling differ.

use crate::effects;
use crate::model_render::{default_env_frame, render_model, EnvMap, ModelLight, ModelShade};
use crate::frame::Frame;
use kasane_core::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Weak};

/// Supplies source pixels for asset/text layers. Implemented by
/// kasane-media (FFmpeg decode, font rasterising). Solid and
/// precomp layers are handled by the renderer itself.
pub trait SourceProvider {
    fn layer_frame(
        &mut self,
        project: &Project,
        comp: &Composition,
        layer: &Layer,
        t: f64,
    ) -> Option<Arc<Frame>>;

    /// Loaded 3D model scene for a model asset (cached by the
    /// provider). Default: no model support.
    fn model_scene(&mut self, _asset: &Asset) -> Option<Arc<ModelScene>> {
        None
    }

    /// Raw frame of an image/video asset at comp frame `t`
    /// (environment-map source for model layers).
    fn asset_frame(
        &mut self,
        _project: &Project,
        _comp: &Composition,
        _asset: &Asset,
        _t: f64,
    ) -> Option<Arc<Frame>> {
        None
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    /// Output scale relative to comp size (1.0, 0.5, 0.25...).
    pub scale: f64,
    /// None = follow comp setting.
    pub motion_blur: Option<bool>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions {
            scale: 1.0,
            motion_blur: None,
        }
    }
}

pub struct CpuRenderer;

impl CpuRenderer {
    pub fn render(
        &self,
        project: &Project,
        comp_id: Id,
        t: f64,
        provider: &mut dyn SourceProvider,
        options: RenderOptions,
    ) -> Option<Frame> {
        render_frame(project, comp_id, t, provider, options)
    }
}

pub fn render_frame(
    project: &Project,
    comp_id: Id,
    t: f64,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
) -> Option<Frame> {
    let comp = project.comp(comp_id)?;
    if kasane_core::expr::comp_has_expressions(comp) {
        let baked = kasane_core::expr::project_with_expressions(project, comp_id, t);
        let baked_comp = baked.comp(comp_id)?.clone();
        return Some(render_comp(&baked, &baked_comp, t, provider, options, 0));
    }
    Some(render_comp(project, comp, t, provider, options, 0))
}

pub fn render_comp(
    project: &Project,
    comp: &Composition,
    t: f64,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
    depth: u32,
) -> Frame {
    let mb = options.motion_blur.unwrap_or(comp.motion_blur_enabled);
    if mb && comp.motion_blur_samples > 1 && depth == 0 {
        let n = comp.motion_blur_samples.max(2);
        let span = comp.shutter_angle / 360.0; // in frames
        let mut acc: Option<Frame> = None;
        for i in 0..n {
            let offset = (i as f64 / (n - 1) as f64 - 0.5) * span;
            let f = render_comp_single(project, comp, t + offset, provider, options, depth, Some(t));
            match &mut acc {
                None => {
                    let mut a = Frame::new(f.width, f.height);
                    accumulate(&mut a, &f);
                    acc = Some(a);
                }
                Some(a) => accumulate(a, &f),
            }
        }
        let mut out = acc.unwrap();
        let inv = 1.0 / n as f32;
        for c in out.px.chunks_exact_mut(4) {
            if c[3] > 1e-6 {
                c[0] /= c[3];
                c[1] /= c[3];
                c[2] /= c[3];
            }
            c[3] *= inv;
        }
        out
    } else {
        render_comp_single(project, comp, t, provider, options, depth, None)
    }
}

fn accumulate(acc: &mut Frame, f: &Frame) {
    for (a, s) in acc.px.chunks_exact_mut(4).zip(f.px.chunks_exact(4)) {
        a[0] += s[0] * s[3];
        a[1] += s[1] * s[3];
        a[2] += s[2] * s[3];
        a[3] += s[3];
    }
}

fn render_comp_single(
    project: &Project,
    comp: &Composition,
    t: f64,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
    depth: u32,
    mb_center: Option<f64>,
) -> Frame {
    let scale = options.scale.clamp(0.05, 4.0);
    let out_w = ((comp.width as f64 * scale).round() as u32).max(1);
    let out_h = ((comp.height as f64 * scale).round() as u32).max(1);
    let mut out = Frame::filled(out_w, out_h, comp.background);
    if depth > 16 {
        return out;
    }
    let camera = comp.camera_basis(t);

    // Bottom-to-top order; runs of 3D layers are depth-sorted
    // (far first), a 2D layer breaks the run (AE behaviour).
    let mut order: Vec<&Layer> = Vec::new();
    let mut run: Vec<&Layer> = Vec::new();
    fn flush<'a>(
        run: &mut Vec<&'a Layer>,
        order: &mut Vec<&'a Layer>,
        comp: &Composition,
        camera: &CameraBasis,
        t: f64,
    ) {
        // Depth per layer once, not per sort comparison (each
        // world_matrix walks the parent chain).
        let mut keyed: Vec<(f64, &Layer)> = run
            .drain(..)
            .map(|l| (camera.to_camera(comp.world_matrix(l.id, t).origin()).z, l))
            .collect();
        keyed.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        order.extend(keyed.into_iter().map(|(_, l)| l));
    }
    // Guide layers never render, so a soloed guide must not hide
    // everything else either.
    let any_solo = comp
        .layers
        .iter()
        .any(|l| l.solo && l.visible && !l.guide);
    // Track-matte sources are not drawn normally (AE behaviour).
    let matte_sources: std::collections::HashSet<Id> = comp
        .layers
        .iter()
        .filter_map(|l| l.track_matte.map(|m| m.layer))
        .collect();
    for layer in comp.layers.iter().rev() {
        // Guide layers are timeline-only: not drawn, not soloed,
        // not adjustment-applied. They still work as parents
        // (world_matrix walks the chain regardless of guide).
        if layer.guide {
            continue;
        }
        if !layer.kind.is_visual() && !matches!(layer.kind, LayerKind::Adjustment) {
            continue;
        }
        if matte_sources.contains(&layer.id) {
            continue;
        }
        // Invisible / out-of-range layers neither draw nor break a
        // 3D depth-sort run.
        if !layer.active_at(t) && !(layer.echo.enabled && layer.visible) {
            continue;
        }
        if any_solo && !layer.solo && !matches!(layer.kind, LayerKind::Adjustment) {
            continue;
        }
        if layer.is_3d {
            run.push(layer);
        } else {
            flush(&mut run, &mut order, comp, &camera, t);
            order.push(layer);
        }
    }
    flush(&mut run, &mut order, comp, &camera, t);

    // Projected shadows: caster silhouettes + lights are collected
    // once; each receiving layer darkens right after it is drawn
    // (masked by its own alpha), so layers above the receiver
    // still cover the shadow and draw order is preserved.
    let (shadow_casters, shadow_lights) = collect_shadow_casters(
        project, comp, &order, t, mb_center, &camera, provider, options, depth,
        out.width, out.height,
    );
    // Depth buffer shared by consecutive 3D layers (planes and
    // models intersect correctly per-pixel, AE Advanced 3D
    // style). A 2D layer or adjustment breaks the run and clears
    // it, matching the depth-sort run behaviour above.
    let mut depth_buf = vec![f32::INFINITY; (out.width * out.height) as usize];

    for (order_idx, layer) in order.iter().enumerate() {
        let layer = *layer;
        // Per-layer motion blur switch: frozen at the centre time.
        let lt_raw = match mb_center {
            Some(center) if !layer.motion_blur => center,
            _ => t,
        };
        // Posterize Time: quantise this layer's sample time, so
        // source, transform and effect evaluation all freeze
        // between posterised steps.
        let lt = posterized_time(layer, comp.fps, lt_raw);
        if !layer.active_at(lt) && !(layer.echo.enabled && layer.visible) {
            continue;
        }
        if !layer.is_3d || matches!(layer.kind, LayerKind::Adjustment) {
            depth_buf.iter_mut().for_each(|d| *d = f32::INFINITY);
        }
        if matches!(layer.kind, LayerKind::Adjustment) {
            // Effects apply to everything accumulated below.
            // Posterize Time on an adjustment layer quantises the
            // effect evaluation time (lt); layers below were
            // already drawn at comp time, so their motion is not
            // frozen by it (put Posterize Time on those layers).
            let opacity = comp.world_opacity(layer.id, lt);
            if opacity > 0.001
                && layer.effects.iter().any(|e| !effects::is_neutral(e, lt))
            {
                if opacity >= 0.999 {
                    // Full opacity: apply in place, no full-frame clone.
                    for effect in &layer.effects {
                        effects::apply_effect(&mut out, effect, lt);
                    }
                } else {
                    let before = out.clone();
                    for effect in &layer.effects {
                        effects::apply_effect(&mut out, effect, lt);
                    }
                    for (dst, src) in out.px.chunks_exact_mut(4).zip(before.px.chunks_exact(4)) {
                        for c in 0..4 {
                            dst[c] = src[c] + (dst[c] - src[c]) * opacity as f32;
                        }
                    }
                }
            }
            continue;
        }
        // Shadows falling on this layer from casters in front of it.
        let shadow_jobs = shadow_jobs_for(
            project, comp, layer, order_idx, lt, &camera, scale,
            out.width, out.height, &shadow_casters, &shadow_lights,
        );
        if let Some(matte) = layer.track_matte {
            if let Some(matte_layer) = comp.layer(matte.layer) {
                let mut layer_buf = Frame::new(out.width, out.height);
                let mut layer_depth = vec![f32::INFINITY; (out.width * out.height) as usize];
                draw_layer(
                    project, comp, layer, lt, &camera, provider, options, depth,
                    &mut layer_buf, &mut layer_depth,
                );
                let mut matte_buf = Frame::new(out.width, out.height);
                // Matte layer is rendered even if hidden (AE behaviour
                // when used as a track matte source is approximated by
                // drawing it regardless of the eye switch). A guide
                // matte source is the exception: guides never render,
                // so the matte stays empty. The matte layer's own
                // Posterize Time quantises its sample time.
                if !matte_layer.guide {
                    let mut matte_clone = matte_layer.clone();
                    matte_clone.visible = true;
                    matte_clone.track_matte = None;
                    let matte_t = posterized_time(matte_layer, comp.fps, lt);
                    let mut matte_depth =
                        vec![f32::INFINITY; (out.width * out.height) as usize];
                    draw_layer(
                        project, comp, &matte_clone, matte_t, &camera, provider, options, depth,
                        &mut matte_buf, &mut matte_depth,
                    );
                }
                let mut receiver_mask: Vec<f32> = if shadow_jobs.is_empty() {
                    Vec::new()
                } else {
                    vec![0.0; (out.width * out.height) as usize]
                };
                for (idx, (dst, (src, m))) in out.px.chunks_exact_mut(4).zip(
                    layer_buf
                        .px
                        .chunks_exact(4)
                        .zip(matte_buf.px.chunks_exact(4)),
                ).enumerate() {
                    let mut k = match matte.mode {
                        TrackMatteMode::Alpha => m[3],
                        TrackMatteMode::Luma => {
                            (0.2126 * m[0] + 0.7152 * m[1] + 0.0722 * m[2]) * m[3]
                        }
                    };
                    if matte.invert {
                        k = 1.0 - k;
                    }
                    let sa = (src[3] * k).clamp(0.0, 1.0);
                    if !receiver_mask.is_empty() {
                        receiver_mask[idx] = sa;
                    }
                    if sa > 0.001 {
                        let blended = blend_pixel(
                            [dst[0], dst[1], dst[2], dst[3]],
                            [src[0], src[1], src[2], src[3]],
                            sa as f64,
                            layer.blend,
                        );
                        dst.copy_from_slice(&blended);
                    }
                }
                apply_shadow_jobs(&mut out, &receiver_mask, &shadow_jobs);
                continue;
            }
        }
        draw_layer(
            project, comp, layer, lt, &camera, provider, options, depth, &mut out,
            &mut depth_buf,
        );
        if !shadow_jobs.is_empty() {
            // Receiver coverage mask: redraw the layer alone into
            // a transparent buffer (blend forced to Normal; alpha
            // accumulation is blend-independent) and darken `out`
            // where the shadow silhouette lands on it.
            let mut mask_buf = Frame::new(out.width, out.height);
            let mut mask_clone = layer.clone();
            mask_clone.blend = BlendMode::Normal;
            mask_clone.track_matte = None;
            let mut mask_depth = vec![f32::INFINITY; (out.width * out.height) as usize];
            draw_layer(
                project, comp, &mask_clone, lt, &camera, provider, options, depth,
                &mut mask_buf, &mut mask_depth,
            );
            let receiver_mask: Vec<f32> = mask_buf
                .px
                .chunks_exact(4)
                .map(|p| p[3].clamp(0.0, 1.0))
                .collect();
            apply_shadow_jobs(&mut out, &receiver_mask, &shadow_jobs);
        }
    }
    out
}


// ---------- posterize time ----------

/// Sample time for a layer after Posterize Time effects: the
/// layer's clock is quantised to the effect's frame rate, anchored
/// at the layer's in-point so the first visible frame is exact.
/// A rate at/above the comp rate is neutral. Multiple effects
/// quantise in stack order.
fn posterized_time(layer: &Layer, comp_fps: f64, t: f64) -> f64 {
    if comp_fps <= 0.0 || !comp_fps.is_finite() || !t.is_finite() {
        return t;
    }
    let mut qt = t;
    for effect in &layer.effects {
        if !effect.enabled || effect.kind != EffectKind::PosterizeTime {
            continue;
        }
        let fps = effect.param_at(0, t);
        if fps.is_finite() && fps > 0.0 && fps < comp_fps {
            let step = comp_fps / fps;
            qt = layer.in_frame + ((qt - layer.in_frame) / step).floor() * step;
        }
    }
    qt
}

// ---------- projected shadows ----------
//
// Simplified shadow: a casts_shadow 3D layer's silhouette is
// projected from each light onto a receiving layer behind it
// (ray through the caster centre onto the receiver's depth
// plane gives offset + magnification; the silhouette is blurred
// and darkened by distance). Applied immediately after the
// receiver draws, masked by the receiver's alpha, so draw order
// is preserved: layers above the receiver cover its shadow.

struct ShadowCaster {
    order_idx: usize,
    silhouette: Arc<Frame>,
    /// Alpha bbox in output pixels (x0, y0, x1, y1), inclusive.
    bbox: (i64, i64, i64, i64),
    centre_out: (f64, f64),
    cam: Vec3,
    world: Vec3,
}

struct ShadowLight {
    cam: Vec3,
    world: Vec3,
    intensity: f64,
}

struct ShadowJob {
    silhouette: Arc<Frame>,
    bbox: (i64, i64, i64, i64),
    centre_out: (f64, f64),
    offset: (f64, f64),
    /// Shadow magnification relative to the caster silhouette.
    k: f64,
    blur: f64,
    strength: f64,
}

fn project_cam(cam: Vec3, camera: &CameraBasis, scale: f64, out_w: u32, out_h: u32) -> (f64, f64) {
    let z = cam.z.max(1e-6);
    (
        out_w as f64 / 2.0 + cam.x * camera.zoom * scale / z,
        out_h as f64 / 2.0 + cam.y * camera.zoom * scale / z,
    )
}

/// World position of a layer's source centre (falls back to the
/// layer origin when the source size is unknown).
fn layer_centre_world(project: &Project, comp: &Composition, layer: &Layer, t: f64) -> Vec3 {
    let world = comp.world_matrix(layer.id, t);
    if matches!(layer.kind, LayerKind::Model { .. }) {
        // Model local origin is its centre (normalised bounds).
        return world.origin();
    }
    match source_size(project, layer) {
        Some((w, h)) => world.transform_point(Vec3::new(w / 2.0, h / 2.0, 0.0)),
        None => world.origin(),
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_shadow_casters(
    project: &Project,
    comp: &Composition,
    order: &[&Layer],
    t: f64,
    mb_center: Option<f64>,
    camera: &CameraBasis,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
    depth: u32,
    out_w: u32,
    out_h: u32,
) -> (Vec<ShadowCaster>, Vec<ShadowLight>) {
    let lights: Vec<ShadowLight> = comp
        .layers
        .iter()
        .filter(|l| {
            matches!(l.kind, LayerKind::Light { .. }) && l.visible && !l.guide && l.active_at(t)
        })
        .map(|l| {
            let world = comp
                .world_matrix(l.id, t)
                .transform_point(l.transform.anchor_at(t));
            let intensity = match l.kind {
                LayerKind::Light { intensity, .. } => intensity,
                _ => 1.0,
            };
            ShadowLight { cam: camera.to_camera(world), world, intensity }
        })
        .collect();
    if lights.is_empty()
        || !order
            .iter()
            .any(|l| l.material.receives_shadow && l.kind.is_visual())
    {
        return (Vec::new(), Vec::new());
    }
    let scale = options.scale.clamp(0.05, 4.0);
    let mut casters = Vec::new();
    for (order_idx, layer) in order.iter().enumerate() {
        let layer = *layer;
        if !layer.is_3d || !layer.material.casts_shadow || !layer.kind.is_visual() {
            continue;
        }
        let lt_raw = match mb_center {
            Some(center) if !layer.motion_blur => center,
            _ => t,
        };
        let lt = posterized_time(layer, comp.fps, lt_raw);
        if !layer.active_at(lt) && !(layer.echo.enabled && layer.visible) {
            continue;
        }
        let world = layer_centre_world(project, comp, layer, lt);
        let cam = camera.to_camera(world);
        if cam.z <= 8.0 {
            continue;
        }
        // Silhouette: the caster alone on transparency. Blend is
        // forced to Normal (alpha coverage is what matters) and
        // any track matte is ignored for the shadow shape.
        let mut silhouette = Frame::new(out_w, out_h);
        let mut clone = layer.clone();
        clone.blend = BlendMode::Normal;
        clone.track_matte = None;
        let mut silhouette_depth = vec![f32::INFINITY; (out_w * out_h) as usize];
        MODEL_SILHOUETTE.with(|f| f.set(true));
        draw_layer(
            project, comp, &clone, lt, camera, provider, options, depth,
            &mut silhouette, &mut silhouette_depth,
        );
        MODEL_SILHOUETTE.with(|f| f.set(false));
        let mut bbox = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for y in 0..silhouette.height {
            let row = (y * silhouette.width * 4) as usize;
            for x in 0..silhouette.width {
                if silhouette.px[row + (x * 4) as usize + 3] > 0.001 {
                    bbox.0 = bbox.0.min(x as i64);
                    bbox.1 = bbox.1.min(y as i64);
                    bbox.2 = bbox.2.max(x as i64);
                    bbox.3 = bbox.3.max(y as i64);
                }
            }
        }
        if bbox.0 == i64::MAX {
            continue;
        }
        casters.push(ShadowCaster {
            order_idx,
            silhouette: Arc::new(silhouette),
            bbox,
            centre_out: project_cam(cam, camera, scale, out_w, out_h),
            cam,
            world,
        });
    }
    (casters, lights)
}

#[allow(clippy::too_many_arguments)]
thread_local! {
    /// Set while rendering shadow-caster silhouettes so model
    /// layers shade flat white instead of full PBR + env.
    static MODEL_SILHOUETTE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn shadow_jobs_for(
    project: &Project,
    comp: &Composition,
    layer: &Layer,
    order_idx: usize,
    lt: f64,
    camera: &CameraBasis,
    scale: f64,
    out_w: u32,
    out_h: u32,
    casters: &[ShadowCaster],
    lights: &[ShadowLight],
) -> Vec<ShadowJob> {
    if casters.is_empty()
        || lights.is_empty()
        || layer.guide
        || !layer.material.receives_shadow
        || !layer.kind.is_visual()
    {
        return Vec::new();
    }
    let receiver_world = layer_centre_world(project, comp, layer, lt);
    let receiver_cam = camera.to_camera(receiver_world);
    if receiver_cam.z <= 8.0 {
        return Vec::new();
    }
    let mut jobs = Vec::new();
    for caster in casters {
        // Only casters drawn in front of this receiver.
        if caster.order_idx <= order_idx {
            continue;
        }
        // Receiver must be behind the caster; a coplanar receiver
        // (same z, behind in the stack) gets a nominal gap so the
        // shadow still offsets visibly, while a receiver clearly
        // in front of the caster receives nothing.
        let receiver_depth = if receiver_cam.z > caster.cam.z {
            receiver_cam.z
        } else if receiver_cam.z > caster.cam.z - 1.0 {
            caster.cam.z + 150.0
        } else {
            continue;
        };
        let gap = receiver_depth - caster.cam.z;
        for light in lights {
            // Light must be in front of the caster to throw its
            // shadow backward onto the receiver.
            if light.cam.z >= caster.cam.z - 1.0 {
                continue;
            }
            // Ray light -> caster centre, extended to the
            // receiver depth plane (camera space).
            let s = ((receiver_depth - light.cam.z) / (caster.cam.z - light.cam.z))
                .clamp(1.0, 4.0);
            let q = light.cam.add(caster.cam.sub(light.cam).scale(s));
            if q.z <= 8.0 {
                continue;
            }
            let q_out = project_cam(q, camera, scale, out_w, out_h);
            let offset = (
                q_out.0 - caster.centre_out.0,
                q_out.1 - caster.centre_out.1,
            );
            let k = (s * caster.cam.z / q.z).clamp(0.25, 4.0);
            let blur = ((2.0 + gap * 0.03) * scale).clamp(0.0, 64.0);
            let dist_lc = caster.world.sub(light.world).length();
            let strength = (0.6
                * light.intensity.clamp(0.0, 2.0)
                * 900.0
                / (900.0 + dist_lc)
                * 300.0
                / (300.0 + gap * 0.5))
            .clamp(0.0, 0.85);
            if strength <= 0.003 {
                continue;
            }
            jobs.push(ShadowJob {
                silhouette: caster.silhouette.clone(),
                bbox: caster.bbox,
                centre_out: caster.centre_out,
                offset,
                k,
                blur,
                strength,
            });
        }
    }
    jobs
}

/// Darken `out` by each shadow job, masked by receiver alpha.
fn apply_shadow_jobs(out: &mut Frame, receiver_mask: &[f32], jobs: &[ShadowJob]) {
    if receiver_mask.is_empty() || jobs.is_empty() {
        return;
    }
    let (ow, oh) = (out.width as i64, out.height as i64);
    for job in jobs {
        let sc = (
            job.centre_out.0 + job.offset.0,
            job.centre_out.1 + job.offset.1,
        );
        let margin = job.blur * 3.0 + 2.0;
        let x0 = ((sc.0 + (job.bbox.0 as f64 - job.centre_out.0) * job.k - margin).floor() as i64)
            .clamp(0, ow);
        let x1 = ((sc.0 + (job.bbox.2 as f64 + 1.0 - job.centre_out.0) * job.k + margin).ceil()
            as i64)
            .clamp(0, ow);
        let y0 = ((sc.1 + (job.bbox.1 as f64 - job.centre_out.1) * job.k - margin).floor() as i64)
            .clamp(0, oh);
        let y1 = ((sc.1 + (job.bbox.3 as f64 + 1.0 - job.centre_out.1) * job.k + margin).ceil()
            as i64)
            .clamp(0, oh);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        // Shadow alpha crop (silhouette resampled at the shadow
        // position/magnification), then blurred by distance.
        let mut crop = Frame::new((x1 - x0) as u32, (y1 - y0) as u32);
        for y in y0..y1 {
            let sy = job.centre_out.1 + ((y as f64 + 0.5) - sc.1) / job.k;
            for x in x0..x1 {
                let sx = job.centre_out.0 + ((x as f64 + 0.5) - sc.0) / job.k;
                let a = job.silhouette.sample(sx - 0.5, sy - 0.5)[3] * job.strength as f32;
                if a > 0.0005 {
                    crop.set_pixel((x - x0) as u32, (y - y0) as u32, [0.0, 0.0, 0.0, a]);
                }
            }
        }
        if job.blur >= 0.5 {
            effects::blur(&mut crop, job.blur);
        }
        let stride = (out.width * 4) as usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = (y * ow + x) as usize;
                let m = receiver_mask.get(idx).copied().unwrap_or(0.0);
                if m <= 0.001 {
                    continue;
                }
                let s = crop.pixel((x - x0) as u32, (y - y0) as u32)[3].clamp(0.0, 1.0);
                if s <= 0.001 {
                    continue;
                }
                let factor = (1.0 - s * m).clamp(0.0, 1.0);
                let i = (y as usize) * stride + (x as usize) * 4;
                out.px[i] *= factor;
                out.px[i + 1] *= factor;
                out.px[i + 2] *= factor;
            }
        }
    }
}


/// Distance-linked haze amount for a layer whose centre is at
/// `centre_world` (v0.10): the first enabled 大気遠近 effect
/// with 距離連動 on gives
/// `霞み量 + 距離霞み * (distance - 基準距離) / 1000`, clamped
/// to 0..1. None when no such effect (authored amount used).
fn distance_fog_amount(
    layer: &Layer,
    t: f64,
    camera: &CameraBasis,
    centre_world: Vec3,
) -> Option<f64> {
    let effect = layer.effects.iter().find(|e| {
        e.enabled && e.kind == EffectKind::AtmosphericFog && e.param_at(5, t) >= 0.5
    })?;
    let distance = camera.to_camera(centre_world).z;
    let amount = effect.param_at(0, t)
        + effect.param_at(7, t) * (distance - effect.param_at(6, t)) / 1000.0;
    Some(amount.clamp(0.0, 1.0))
}

/// Haze settings for direct cloth drawing: the layer's first
/// enabled 大気遠近 effect (distance amount already resolved).
fn fog_settings(layer: &Layer, t: f64, amount_override: Option<f64>) -> Option<crate::cloth::FogSettings> {
    let effect = layer
        .effects
        .iter()
        .find(|e| e.enabled && e.kind == EffectKind::AtmosphericFog)?;
    Some(crate::cloth::FogSettings {
        amount: amount_override.unwrap_or_else(|| effect.param_at(0, t)),
        color: [effect.param_at(1, t), effect.param_at(2, t), effect.param_at(3, t)],
        contrast_loss: effect.param_at(4, t),
    })
}

/// Index of the cloth effect when the layer can take the
/// direct comp-space cloth path (v0.10 depth integration):
/// 3D layer, exactly one enabled cloth effect, nothing after
/// it except haze / posterize-time, no spill effects before
/// it (they need the padded layer-local path), mirror/hide
/// backface. Everything else keeps the layer-local path.
fn direct_cloth_index(layer: &Layer, t: f64) -> Option<usize> {
    if !layer.is_3d || matches!(layer.backface, BackfaceMode::Color | BackfaceMode::Asset) {
        return None;
    }
    let cloth: Vec<usize> = layer
        .effects
        .iter()
        .enumerate()
        .filter(|(_, e)| e.enabled && e.kind == EffectKind::Cloth)
        .map(|(i, _)| i)
        .collect();
    if cloth.len() != 1 {
        return None;
    }
    let idx = cloth[0];
    for (i, e) in layer.effects.iter().enumerate() {
        if !e.enabled || i == idx || effects::is_neutral(e, t) {
            continue;
        }
        if i > idx
            && !matches!(
                e.kind,
                EffectKind::AtmosphericFog | EffectKind::PosterizeTime
            )
        {
            return None;
        }
        if i < idx
            && matches!(
                e.kind,
                EffectKind::Glow
                    | EffectKind::DropShadow
                    | EffectKind::RgbShift
                    | EffectKind::Extrude
                    | EffectKind::CornerPin
                    | EffectKind::MeshWarp
                    | EffectKind::TurbulentDisplace
            )
        {
            return None;
        }
    }
    Some(idx)
}

#[allow(clippy::too_many_arguments)]
fn draw_layer(
    project: &Project,
    comp: &Composition,
    layer: &Layer,
    t: f64,
    camera: &CameraBasis,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
    depth: u32,
    out: &mut Frame,
    depth_buf: &mut [f32],
) {
    // Guide layers never render (also covers matte-source use;
    // parent transforms are unaffected).
    if layer.guide {
        return;
    }
    // Echo: oldest sample first so the current state lands on top.
    let echo_samples: Vec<(f64, f64)> = if layer.echo.enabled && layer.echo.samples > 1 {
        (0..layer.echo.samples)
            .rev()
            .map(|k| {
                (
                    t - k as f64 * layer.echo.delay_frames,
                    layer.echo.decay.powi(k as i32),
                )
            })
            .collect()
    } else {
        vec![(t, 1.0)]
    };

    for (sample_t, echo_factor) in echo_samples {
        if !layer.active_at(sample_t) {
            continue;
        }
        // Opacity first: invisible samples should not decode or
        // run effects at all.
        let opacity = comp.world_opacity(layer.id, sample_t) * echo_factor;
        if opacity <= 0.001 {
            continue;
        }
        if matches!(layer.kind, LayerKind::Model { .. }) {
            draw_model_layer(
                project, comp, layer, sample_t, camera, provider, options, depth,
                opacity, out, depth_buf,
            );
            continue;
        }
        if layer.extrusion.enabled && layer.is_3d {
            draw_extruded_layer(
                project, comp, layer, sample_t, camera, provider, options, depth,
                opacity, out, depth_buf,
            );
            continue;
        }
        let Some(src_arc) = layer_source(project, comp, layer, sample_t, provider, options, depth)
        else {
            continue;
        };
        // Clone only when masks/effects/DoF will mutate the source;
        // otherwise warp straight from the cached Arc.
        let dof_radius = dof_radius(comp, layer, camera, sample_t);
        // Light from the layer centre (world origin is the local
        // top-left, which skews diffuse/specular direction).
        let centre_world = comp
            .world_matrix(layer.id, sample_t)
            .transform_point(Vec3::new(
                src_arc.width as f64 / 2.0,
                src_arc.height as f64 / 2.0,
                0.0,
            ));
        let light = light_factor(comp, layer, sample_t, camera, centre_world);
        // Light is applied during warp sampling, not baked into
        // the mutated source: it changes every subframe and would
        // defeat the mutated-source cache.
        let world = comp.world_matrix(layer.id, sample_t);
        let anchor = layer.transform.anchor_at(sample_t);
        let mut cells = repeater_cells(layer, sample_t);
        if layer.is_3d && cells.len() > 1 {
            let centre = Vec3::new(src_arc.width as f64 / 2.0, src_arc.height as f64 / 2.0, 0.0);
            cells.sort_by(|a, b| {
                let za = camera
                    .to_camera(world.mul(Mat4::translation(a.offset)).transform_point(centre))
                    .z;
                let zb = camera
                    .to_camera(world.mul(Mat4::translation(b.offset)).transform_point(centre))
                    .z;
                zb.partial_cmp(&za).unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        // v0.10: 3D cloth layers draw their mesh directly in
        // comp space against the shared depth buffer when the
        // effect stack allows it (see direct_cloth_index).
        let direct_cloth = if dof_radius <= 0.5 {
            direct_cloth_index(layer, sample_t)
        } else {
            None
        };
        if let Some(cloth_idx) = direct_cloth {
            // Source with masks/roto + pre-cloth effects applied.
            // A distance-linked haze effect is deferred to the
            // draw (per-copy amount), wherever it sits.
            let mut src = (*src_arc).clone();
            apply_masks(&mut src, layer, 0.0, sample_t);
            apply_roto(&mut src, layer, 0.0, sample_t);
            let base_ctx = effects::EffectContext {
                cloth: crate::cloth::ClothContext {
                    fps: comp.fps,
                    phase_frames: 0.0,
                },
                fog_amount: None,
            };
            for (i, effect) in layer.effects.iter().enumerate() {
                if i >= cloth_idx {
                    break;
                }
                if effect.kind == EffectKind::AtmosphericFog
                    && effect.param_at(5, sample_t) >= 0.5
                {
                    continue;
                }
                effects::apply_effect_ctx(&mut src, effect, sample_t, 0.0, base_ctx);
            }
            let cloth_effect = &layer.effects[cloth_idx];
            for cell in cells {
                let m = world
                    .mul(Mat4::translation(cell.offset))
                    .mul(Mat4::translation(anchor))
                    .mul(Mat4::rotation_z(cell.rotation[2]))
                    .mul(Mat4::rotation_y(cell.rotation[1]))
                    .mul(Mat4::rotation_x(cell.rotation[0]))
                    .mul(Mat4::scaling(Vec3::new(cell.scale, cell.scale, 1.0)))
                    .mul(Mat4::translation(anchor.scale(-1.0)));
                if layer.backface == BackfaceMode::Hide {
                    let normal = m.basis_z().normalize().scale(-1.0);
                    let centre_w = m.transform_point(Vec3::new(
                        src.width as f64 / 2.0,
                        src.height as f64 / 2.0,
                        0.0,
                    ));
                    if normal.length() >= 0.5
                        && normal.dot(camera.position.sub(centre_w)) < 0.0
                    {
                        continue;
                    }
                }
                let cell_centre = m.transform_point(Vec3::new(
                    src.width as f64 / 2.0,
                    src.height as f64 / 2.0,
                    0.0,
                ));
                let fog_amount =
                    distance_fog_amount(layer, sample_t, camera, cell_centre);
                // Haze applies in the draw only when it sits
                // after the cloth or is distance-linked.
                let fog = layer
                    .effects
                    .iter()
                    .enumerate()
                    .find(|(_, e)| e.enabled && e.kind == EffectKind::AtmosphericFog)
                    .and_then(|(i, e)| {
                        if i > cloth_idx || e.param_at(5, sample_t) >= 0.5 {
                            fog_settings(layer, sample_t, fog_amount)
                        } else {
                            None
                        }
                    });
                crate::cloth::draw_cloth_comp(
                    &src,
                    cloth_effect,
                    sample_t,
                    crate::cloth::ClothContext {
                        fps: comp.fps,
                        phase_frames: cell.phase_frames,
                    },
                    m,
                    camera,
                    options.scale,
                    opacity * cell.opacity,
                    layer.blend,
                    light as f32,
                    fog,
                    out,
                    depth_buf,
                );
            }
            continue;
        }
        // Per-copy source: array copies differ by cloth phase
        // and distance haze (v0.10); the mutated-source cache
        // keys on both, so identical copies still share.
        let needs_mutation = layer.masks.iter().any(|m| m.enabled)
            || roto_active(layer, sample_t)
            || layer
                .effects
                .iter()
                .any(|e| !effects::is_neutral(e, sample_t))
            || layer.effects.iter().any(|e| {
                e.enabled
                    && e.kind == EffectKind::AtmosphericFog
                    && e.param_at(5, sample_t) >= 0.5
            });
        for cell in cells {
            let cell_centre_local = Vec3::new(
                src_arc.width as f64 / 2.0,
                src_arc.height as f64 / 2.0,
                0.0,
            );
            let cell_centre_world = world
                .mul(Mat4::translation(cell.offset))
                .transform_point(cell_centre_local);
            let ctx = effects::EffectContext {
                cloth: crate::cloth::ClothContext {
                    fps: comp.fps,
                    phase_frames: cell.phase_frames,
                },
                fog_amount: distance_fog_amount(layer, sample_t, camera, cell_centre_world),
            };
            let (mut src_owned, pad) = if needs_mutation {
                mutated_source(&src_arc, layer, sample_t, ctx)
            } else {
                (src_arc.clone(), 0.0)
            };
            if dof_radius > 0.5 {
                src_owned = dof_blurred(&src_owned, dof_radius);
            }
            let src: &Frame = &src_owned;
            // Rotate/scale each copy around the layer anchor, then
            // offset it: copy centre lands at position + offset.
            let m = world
                .mul(Mat4::translation(Vec3::new(-pad, -pad, 0.0)))
                .mul(Mat4::translation(cell.offset))
                .mul(Mat4::translation(anchor))
                .mul(Mat4::rotation_z(cell.rotation[2]))
                .mul(Mat4::rotation_y(cell.rotation[1]))
                .mul(Mat4::rotation_x(cell.rotation[0]))
                .mul(Mat4::scaling(Vec3::new(cell.scale, cell.scale, 1.0)))
                .mul(Mat4::translation(anchor.scale(-1.0)));
            // Back face: judged per copy (orientation includes
            // the array rotation increment).
            let back_src_owned: Option<Arc<Frame>> = if layer.is_3d
                && layer.backface != BackfaceMode::Mirror
                && layer.backface != BackfaceMode::Hide
            {
                match layer.backface {
                    BackfaceMode::Color => {
                        let mut f = Frame::filled(
                            src.width,
                            src.height,
                            layer.backface_color,
                        );
                        for (dst, src_px) in f
                            .px
                            .chunks_exact_mut(4)
                            .zip(src.px.chunks_exact(4))
                        {
                            dst[3] = layer.backface_color[3] as f32 * src_px[3];
                        }
                        Some(Arc::new(f))
                    }
                    BackfaceMode::Asset => layer
                        .backface_asset
                        .and_then(|id| project.asset(id).cloned())
                        .and_then(|asset| {
                            provider.asset_frame(project, comp, &asset, sample_t)
                        })
                        .map(|f| {
                            let mut f = if f.width == src.width && f.height == src.height {
                                (*f).clone()
                            } else {
                                f.scaled(src.width, src.height)
                            };
                            for (dst, src_px) in f
                                .px
                                .chunks_exact_mut(4)
                                .zip(src.px.chunks_exact(4))
                            {
                                dst[3] *= src_px[3];
                            }
                            Arc::new(f)
                        }),
                    _ => None,
                }
            } else {
                None
            };
            let cell_src: &Frame = if layer.is_3d && layer.backface != BackfaceMode::Mirror {
                let normal = m.basis_z().normalize().scale(-1.0);
                let centre_w = m.transform_point(Vec3::new(
                    src.width as f64 / 2.0,
                    src.height as f64 / 2.0,
                    0.0,
                ));
                let view = camera.position.sub(centre_w);
                let facing_front = normal.length() < 0.5 || normal.dot(view) >= 0.0;
                if facing_front {
                    src
                } else {
                    match layer.backface {
                        BackfaceMode::Hide => continue,
                        _ => back_src_owned.as_deref().unwrap_or(src),
                    }
                }
            } else {
                src
            };
            warp_layer(
                cell_src,
                m,
                camera,
                comp,
                options.scale,
                opacity * cell.opacity,
                layer.blend,
                light as f32,
                out,
                if layer.is_3d { Some(&mut *depth_buf) } else { None },
            );
        }
    }
}


// ---------- 3D model layers ----------

/// Environment image for a model layer at time `t`: the chosen
/// layer / asset / precomp rendered/sampled this frame (so video
/// reflects moving footage), or the built-in studio environment
/// when no source is set. Returns None only when a chosen source
/// cannot be produced (missing asset etc.), in which case the
/// caller falls back to the studio environment as well.
#[allow(clippy::too_many_arguments)]
fn env_frame_for(
    project: &Project,
    comp: &Composition,
    layer: &Layer,
    data: &ModelData,
    t: f64,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
    depth: u32,
) -> Option<Arc<Frame>> {
    if depth > 4 {
        return None;
    }
    match data.env_source {
        EnvSource::None => None,
        EnvSource::Asset(asset_id) => {
            let asset = project.asset(asset_id)?.clone();
            provider.asset_frame(project, comp, &asset, t)
        }
        EnvSource::Layer(layer_id) => {
            if layer_id == layer.id {
                return None;
            }
            let target = comp.layer(layer_id)?.clone();
            if target.guide {
                return None;
            }
            if let LayerKind::Model { asset, data: inner } = &target.kind {
                // Another model as environment: render it alone
                // (studio env, no recursion into its own source).
                let asset = project.asset(*asset)?.clone();
                let mut inner_data = (**inner).clone();
                inner_data.env_source = EnvSource::None;
                let mut clone = target.clone();
                clone.kind = LayerKind::Model {
                    asset: asset.id,
                    data: Box::new(inner_data),
                };
                let mut buf = Frame::new(comp.width, comp.height);
                let mut dbuf = vec![f32::INFINITY; (comp.width * comp.height) as usize];
                let camera = comp.camera_basis(t);
                draw_model_layer(
                    project, comp, &clone, t, &camera, provider,
                    RenderOptions { scale: 1.0, motion_blur: Some(false) },
                    depth + 1, 1.0, &mut buf, &mut dbuf,
                );
                return Some(Arc::new(buf));
            }
            let mut clone = target.clone();
            clone.visible = true;
            clone.track_matte = None;
            layer_source(project, comp, &clone, t, provider, options, depth + 1)
        }
        EnvSource::Comp(comp_id) => {
            if comp_id == comp.id {
                return None;
            }
            let mut fake = layer.clone();
            fake.kind = LayerKind::Comp { comp: comp_id };
            fake.in_frame = 0.0;
            fake.start_offset = 0.0;
            fake.time_remap_enabled = false;
            fake.freeze_enabled = false;
            layer_source(project, comp, &fake, t, provider, options, depth + 1)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_model_layer(
    project: &Project,
    comp: &Composition,
    layer: &Layer,
    t: f64,
    camera: &CameraBasis,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
    depth: u32,
    opacity: f64,
    out: &mut Frame,
    depth_buf: &mut [f32],
) {
    let LayerKind::Model { asset, data } = &layer.kind else {
        return;
    };
    let Some(asset) = project.asset(*asset).cloned() else {
        return;
    };
    let Some(scene) = provider.model_scene(&asset) else {
        return;
    };
    let data = (**data).clone();
    draw_mesh_layer(
        project, comp, layer, t, camera, provider, options, depth, opacity, out,
        depth_buf, &scene, &data, true,
    );
}

/// Extruded logo: mesh the layer's own artwork alpha and draw
/// it through the model pipeline (lights, shadows, env/video
/// reflection, shared depth buffer, array copies).
#[allow(clippy::too_many_arguments)]
fn draw_extruded_layer(
    project: &Project,
    comp: &Composition,
    layer: &Layer,
    t: f64,
    camera: &CameraBasis,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
    depth: u32,
    opacity: f64,
    out: &mut Frame,
    depth_buf: &mut [f32],
) {
    let Some(src) = layer_source(project, comp, layer, t, provider, options, depth) else {
        return;
    };
    // Masks/roto/effects shape the silhouette before meshing.
    let needs_mutation = layer.masks.iter().any(|m| m.enabled)
        || roto_active(layer, t)
        || layer.effects.iter().any(|e| !effects::is_neutral(e, t));
    let (src, _pad) = if needs_mutation {
        mutated_source(
            &src,
            layer,
            t,
            effects::EffectContext {
                cloth: crate::cloth::ClothContext {
                    fps: comp.fps,
                    phase_frames: 0.0,
                },
                fog_amount: None,
            },
        )
    } else {
        (src, 0.0)
    };
    let scene = crate::extrude::extrusion_scene(&src, &layer.extrusion, t);
    let mut data = ModelData::default();
    data.normalize = false;
    data.unit_scale = 1.0;
    data.anim_clip = -1;
    data.metallic = Property::new(-1.0);
    data.roughness = Property::new(-1.0);
    data.reflection = layer.extrusion.reflection.clone();
    data.env_intensity = layer.extrusion.env_intensity.clone();
    data.env_source = layer.extrusion.env_source;
    data.env_mode = layer.extrusion.env_mode;
    data.env_rotation = layer.extrusion.env_rotation.clone();
    draw_mesh_layer(
        project, comp, layer, t, camera, provider, options, depth, opacity, out,
        depth_buf, &scene, &data, false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_mesh_layer(
    project: &Project,
    comp: &Composition,
    layer: &Layer,
    t: f64,
    camera: &CameraBasis,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
    depth: u32,
    opacity: f64,
    out: &mut Frame,
    depth_buf: &mut [f32],
    scene: &ModelScene,
    data: &ModelData,
    apply_masks_effects: bool,
) {
    // Lights (point lights; colour applied for models).
    let lights: Vec<ModelLight> = comp
        .layers
        .iter()
        .filter(|l| {
            matches!(l.kind, LayerKind::Light { .. }) && l.visible && !l.guide && l.active_at(t)
        })
        .map(|l| {
            let (intensity, color) = match l.kind {
                LayerKind::Light { intensity, color } => (intensity, color),
                _ => (1.0, [1.0; 4]),
            };
            ModelLight {
                position: comp
                    .world_matrix(l.id, t)
                    .transform_point(l.transform.anchor_at(t)),
                color: [color[0] as f32, color[1] as f32, color[2] as f32],
                intensity: intensity as f32,
            }
        })
        .collect();
    // Environment map (video/layer/comp source sampled now, or
    // the studio default). Mip chain is rebuilt per frame from
    // the sampled image; at preview scales the source is small.
    let env_src = env_frame_for(project, comp, layer, data, t, provider, options, depth)
        .unwrap_or_else(default_env_frame);
    let env = EnvMap::new(&env_src, data.env_mode, data.env_rotation.eval(t));
    // Animation time in seconds.
    let anim_time = if data.anim_clip >= 0 {
        scene
            .animations
            .get(data.anim_clip as usize)
            .map(|clip| {
                let local = (t - layer.in_frame) / comp.fps.max(1.0);
                let mut at = local * data.anim_speed + data.anim_offset_sec;
                if clip.duration > 0.0 {
                    if data.anim_loop {
                        at = at.rem_euclid(clip.duration as f64);
                    } else {
                        at = at.clamp(0.0, clip.duration as f64);
                    }
                }
                at as f32
            })
    } else {
        None
    };
    let world = comp.world_matrix(layer.id, t);
    let anchor = layer.transform.anchor_at(t);
    let dof = dof_radius(comp, layer, camera, t);
    let mut model_cells = repeater_cells(layer, t);
    if model_cells.len() > 1 {
        model_cells.sort_by(|a, b| {
            let za = camera
                .to_camera(world.mul(Mat4::translation(a.offset)).origin())
                .z;
            let zb = camera
                .to_camera(world.mul(Mat4::translation(b.offset)).origin())
                .z;
            zb.partial_cmp(&za).unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    for cell in model_cells {
        let cell_opacity = cell.opacity;
        let m = world
            .mul(Mat4::translation(cell.offset))
            .mul(Mat4::translation(anchor))
            .mul(Mat4::rotation_z(cell.rotation[2]))
            .mul(Mat4::rotation_y(cell.rotation[1]))
            .mul(Mat4::rotation_x(cell.rotation[0]))
            .mul(Mat4::scaling(Vec3::new(cell.scale, cell.scale, cell.scale)))
            .mul(Mat4::translation(anchor.scale(-1.0)));
        let silhouette = MODEL_SILHOUETTE.with(|f| f.get());
        let shade = ModelShade {
            data,
            t,
            opacity: (opacity * cell_opacity) as f32,
            lights: &lights,
            env: if silhouette { None } else { Some(&env) },
            ambient: layer.material.ambient as f32,
            diffuse: layer.material.diffuse as f32,
            metallic_override: data.metallic.eval(t) as f32,
            roughness_override: data.roughness.eval(t) as f32,
            reflection: data.reflection.eval(t) as f32,
            env_intensity: data.env_intensity.eval(t) as f32,
            silhouette,
        };
        let (mut buf, model_depth) = render_model(
            &scene,
            m,
            camera,
            out.width,
            out.height,
            options.scale,
            anim_time,
            &shade,
        );
        // Masks (authored around the model centre) and effects
        // apply to the rendered buffer; depth stays the model's.
        // Extruded layers already applied them to the source
        // before meshing, so they skip this pass.
        if apply_masks_effects {
            // Model masks/roto are authored around the model
            // centre, which sits at the comp centre in `buf`.
            apply_masks(&mut buf, layer, out.width as f64 / 2.0, t);
            apply_roto(&mut buf, layer, out.width as f64 / 2.0, t);
            for effect in &layer.effects {
                if !effects::is_neutral(effect, t) {
                    // Per-copy cloth phase + distance haze (v0.10).
                    let cell_centre = world
                        .mul(Mat4::translation(cell.offset))
                        .transform_point(Vec3::ZERO);
                    let ctx = effects::EffectContext {
                        cloth: crate::cloth::ClothContext {
                            fps: comp.fps,
                            phase_frames: cell.phase_frames,
                        },
                        fog_amount: distance_fog_amount(layer, t, camera, cell_centre),
                    };
                    effects::apply_effect_ctx(&mut buf, effect, t, 0.0, ctx);
                }
            }
        }
        if dof > 0.5 {
            effects::blur(&mut buf, dof);
        }
        // Composite with the shared depth buffer so planes and
        // models occlude each other per-pixel.
        for idx in 0..(out.width * out.height) as usize {
            let i = idx * 4;
            let sa = buf.px[i + 3].clamp(0.0, 1.0);
            if sa <= 0.001 {
                continue;
            }
            let z = model_depth[idx];
            if z > depth_buf[idx] + 0.5 {
                continue;
            }
            let dst = [out.px[i], out.px[i + 1], out.px[i + 2], out.px[i + 3]];
            let src = [buf.px[i], buf.px[i + 1], buf.px[i + 2], buf.px[i + 3]];
            let blended = blend_pixel(dst, src, sa as f64, layer.blend);
            out.px[i..i + 4].copy_from_slice(&blended);
            if sa > 0.5 && layer.blend == BlendMode::Normal {
                depth_buf[idx] = z;
            }
        }
    }
}

// ---------- mutated-source cache ----------
//
// Applying masks/effects/DoF/light to a layer source is the most
// expensive part of rendering, and the same result is requested
// repeatedly: motion-blur subframes (4-8x), echo samples (up to
// 7x in the demo), preview redraws. When the effect parameters
// at the sample time are unchanged, the mutated frame is
// identical, so cache it per thread keyed by source identity +
// evaluated parameters. Keyframed parameters simply miss.

thread_local! {
    static MUTATED_CACHE: RefCell<Vec<(MutatedKey, Weak<Frame>, Arc<Frame>, f64)>> =
        RefCell::new(Vec::new());
}

#[derive(PartialEq)]
struct MutatedKey {
    src_ptr: usize,
    width: u32,
    height: u32,
    /// Evaluated effect parameters (+ time terms for the
    /// time-dependent effects). DoF and light are applied outside
    /// the cache since they vary per subframe.
    params: Vec<u64>,
    mask_hash: u64,
}

fn mutated_key(
    src: &Arc<Frame>,
    layer: &Layer,
    t: f64,
    ctx: effects::EffectContext,
) -> MutatedKey {
    let mut params = Vec::with_capacity(layer.effects.len() * 4 + 2);
    for effect in &layer.effects {
        params.push(effect.kind as u64 | ((effect.enabled as u64) << 8));
        for i in 0..effect.params.len() {
            params.push(effect.param_at(i, t).to_bits());
        }
        match effect.kind {
            // Seed/phase terms derived from t inside apply_effect.
            EffectKind::Glitch | EffectKind::FilmGrain => params.push(t.floor().to_bits()),
            EffectKind::WaveWarp => params.push(t.to_bits()),
            // Cloth state depends on the whole history since the
            // start frame, not just the parameters at t; the free
            // pins are not parameters, so hash them in too.
            EffectKind::Cloth => {
                params.push(t.to_bits());
                params.push(ctx.cloth.fps.to_bits());
                params.push(ctx.cloth.phase_frames.to_bits());
                params.push(effect.cloth_pins.len() as u64);
                for pin in &effect.cloth_pins {
                    params.push(pin[0].to_bits());
                    params.push(pin[1].to_bits());
                }
            }
            EffectKind::AtmosphericFog => {
                params.push(ctx.fog_amount.map(|a| a.to_bits()).unwrap_or(0));
            }
            _ => {}
        }
    }
    let mask_hash = if layer.masks.is_empty() && !layer.roto.enabled {
        0
    } else {
        // Masks/roto are few and small; hashing their Debug form
        // is cheaper than re-applying them. The Debug form covers
        // keyframes, expansion and vertex feathers. Time enters
        // the hash only when the result can actually change with
        // it (keyframed masks or an enabled rotobrush), so static
        // masks keep hitting the cache across subframes while
        // animated ones can never serve a stale shape.
        let time_dependent = layer.roto.enabled
            || layer.masks.iter().any(|m| m.enabled && !m.keyframes.is_empty());
        let text = format!(
            "{:?}|{:?}|{}",
            layer.masks,
            layer.roto,
            if time_dependent { t.to_bits() } else { 0 }
        );
        let mut h: u64 = 0xcbf29ce484222325;
        for b in text.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    };
    MutatedKey {
        src_ptr: Arc::as_ptr(src) as usize,
        width: src.width,
        height: src.height,
        params,
        mask_hash,
    }
}

fn mutated_source(
    src_arc: &Arc<Frame>,
    layer: &Layer,
    t: f64,
    ctx: effects::EffectContext,
) -> (Arc<Frame>, f64) {
    let key = mutated_key(src_arc, layer, t, ctx);
    let hit = MUTATED_CACHE.with(|cache| {
        let cache = cache.borrow();
        cache.iter().find_map(|(k, weak, frame, pad)| {
            // Weak upgrade + ptr_eq proves the cached entry was
            // derived from this exact source allocation (a reused
            // address for a different frame cannot match while
            // the original is still alive, and if it died the
            // Weak fails to upgrade).
            if *k == key {
                if let Some(alive) = weak.upgrade() {
                    if Arc::ptr_eq(&alive, src_arc) {
                        return Some((frame.clone(), *pad));
                    }
                }
            }
            None
        })
    });
    if let Some(hit) = hit {
        return hit;
    }

    let mut src = (**src_arc).clone();
    // Effects that spill outside the layer (glow, drop shadow,
    // RGB shift) need transparent padding, with the warp matrix
    // shifted back by the same amount. Displacement effects
    // (corner pin / mesh warp / turbulent) pad by their maximum
    // displacement so outward warps are not clipped at the
    // layer bounds.
    let max_abs_param = |e: &Effect, n: usize| -> f64 {
        (0..n).map(|i| e.param_at(i, t).abs()).fold(0.0, f64::max)
    };
    let mut pad = 0.0f64;
    for e in &layer.effects {
        if effects::is_neutral(e, t) { continue; }
        pad = pad.max(match e.kind {
            EffectKind::Glow | EffectKind::DropShadow | EffectKind::RgbShift => 72.0,
            EffectKind::Extrude => e.param_at(0, t).clamp(0.0, 220.0) + 4.0,
            EffectKind::CornerPin => max_abs_param(e, 8) + 2.0,
            EffectKind::MeshWarp => max_abs_param(e, 18) + 2.0,
            EffectKind::TurbulentDisplace => e.param_at(0, t).abs() + 2.0,
            // Cloth spills into the authored margin (余白).
            EffectKind::Cloth => e.param_at(17, t).clamp(0.0, 2048.0),
            _ => 0.0,
        });
    }
    // Bound the padded allocation for extreme authored offsets.
    pad = pad.min(2048.0);
    if pad > 0.0 {
        src = pad_frame(&src, pad.ceil() as u32);
        pad = pad.ceil();
    }
    apply_masks(&mut src, layer, pad, t);
    // Rotobrush matte after masks, before effects (AE order:
    // the matte shapes the layer, effects then work on it).
    apply_roto(&mut src, layer, pad, t);
    for effect in &layer.effects {
        effects::apply_effect_ctx(&mut src, effect, t, pad, ctx);
    }
    let frame = Arc::new(src);
    // Cache unless huge (a full-screen mutated frame is 33 MB at
    // 1080p; a handful of those per worker is still fine, an
    // unbounded list is not).
    if frame.px.len() <= 16 * 1024 * 1024 {
        MUTATED_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.retain(|(_, weak, _, _)| weak.strong_count() > 0);
            // Entry cap + byte cap (16M f32 = 64 MB per thread).
            let total_px: usize = cache.iter().map(|(_, _, f, _)| f.px.len()).sum();
            if cache.len() >= 64 || total_px > 16 * 1024 * 1024 {
                cache.clear();
            }
            cache.push((key, Arc::downgrade(src_arc), frame.clone(), pad));
        });
    }
    (frame, pad)
}

thread_local! {
    static DOF_CACHE: RefCell<Vec<(usize, i64, Weak<Frame>, Arc<Frame>)>> =
        RefCell::new(Vec::new());
}

fn dof_blurred(src: &Arc<Frame>, radius: f64) -> Arc<Frame> {
    let r = radius.round().max(1.0) as i64;
    let ptr = Arc::as_ptr(src) as usize;
    let hit = DOF_CACHE.with(|cache| {
        cache.borrow().iter().find_map(|(p, cr, weak, frame)| {
            if *p == ptr && *cr == r {
                if let Some(alive) = weak.upgrade() {
                    if Arc::ptr_eq(&alive, src) {
                        return Some(frame.clone());
                    }
                }
            }
            None
        })
    });
    if let Some(frame) = hit {
        return frame;
    }
    let mut blurred = (**src).clone();
    effects::blur(&mut blurred, radius);
    let frame = Arc::new(blurred);
    if frame.px.len() <= 16 * 1024 * 1024 {
        DOF_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.retain(|(_, _, weak, _)| weak.strong_count() > 0);
            let total_px: usize = cache.iter().map(|(_, _, _, f)| f.px.len()).sum();
            if cache.len() >= 64 || total_px > 16 * 1024 * 1024 {
                cache.clear();
            }
            cache.push((ptr, r, Arc::downgrade(src), frame.clone()));
        });
    }
    frame
}

fn dof_radius(comp: &Composition, layer: &Layer, camera: &CameraBasis, t: f64) -> f64 {
    if !layer.is_3d {
        return 0.0;
    }
    let Some(cam_layer) = comp.active_camera() else {
        return 0.0;
    };
    let Some(cam) = &cam_layer.camera else {
        return 0.0;
    };
    if !cam.dof_enabled {
        return 0.0;
    }
    let world = comp.world_matrix(layer.id, t);
    let dist = camera.to_camera(world.origin()).z;
    let focus = cam.focus_distance.eval(t).max(1.0);
    let strength = cam.dof_strength.eval(t);
    (strength * (dist - focus).abs() / focus * 48.0).clamp(0.0, 64.0)
}

/// One repeater copy: layer-local offset, XYZ rotation
/// increment already accumulated (deg), scale and opacity.
struct RepeaterCell {
    offset: Vec3,
    rotation: [f64; 3],
    scale: f64,
    opacity: f64,
    /// Copy index (0 = original) and cloth phase offset in
    /// frames for this copy (Array3d: index * 配列 布の位相ずれ).
    index: usize,
    phase_frames: f64,
}

fn repeater_cells(layer: &Layer, t: f64) -> Vec<RepeaterCell> {
    let r = &layer.repeater;
    let single = || {
        vec![RepeaterCell {
            offset: Vec3::ZERO,
            rotation: [0.0; 3],
            scale: 1.0,
            opacity: 1.0,
            index: 0,
            phase_frames: 0.0,
        }]
    };
    if !r.enabled {
        return single();
    }
    match r.mode {
        RepeaterMode::Array3d => {
            // Count is a Property: fractional part fades the
            // last copy in, so keyframing count grows the row.
            let count_f = r.array_count.eval(t);
            if !count_f.is_finite() || count_f <= 0.0 {
                return Vec::new();
            }
            let count_f = count_f.min(256.0);
            let n = count_f.ceil() as u32;
            let offset = Vec3::new(
                r.array_offset[0].eval(t),
                r.array_offset[1].eval(t),
                r.array_offset[2].eval(t),
            );
            let rotation = [
                r.array_rotation[0].eval(t),
                r.array_rotation[1].eval(t),
                r.array_rotation[2].eval(t),
            ];
            let phase_step = r.array_phase.eval(t);
            let phase_step = if phase_step.is_finite() {
                phase_step.clamp(-3600.0, 3600.0)
            } else {
                0.0
            };
            let scale_step = r.array_scale.eval(t);
            let scale_step = if scale_step.is_finite() {
                scale_step.clamp(0.01, 4.0)
            } else {
                1.0
            };
            (0..n)
                .map(|i| {
                    let k = i as f64;
                    let fade = (count_f - k).clamp(0.0, 1.0);
                    RepeaterCell {
                        offset: offset.scale(k),
                        rotation: [
                            rotation[0] * k,
                            rotation[1] * k,
                            rotation[2] * k,
                        ],
                        scale: scale_step.powf(k),
                        opacity: r.opacity_decay.powf(k) * fade,
                        index: i as usize,
                        phase_frames: phase_step * k,
                    }
                })
                .filter(|c| c.opacity > 0.001)
                .collect()
        }
        RepeaterMode::Radial => {
            let n = r.radial_count.clamp(1, 256);
            if n <= 1 {
                return single();
            }
            (0..n)
                .map(|i| {
                    let a = (r.radial_start_deg + 360.0 * i as f64 / n as f64).to_radians();
                    RepeaterCell {
                        offset: Vec3::new(
                            a.cos() * r.radial_radius,
                            a.sin() * r.radial_radius,
                            0.0,
                        ),
                        rotation: [0.0, 0.0, a.to_degrees() + 90.0 + r.rotation_step * i as f64],
                        scale: r.scale_decay.powf(i as f64),
                        opacity: r.opacity_decay.powf(i as f64),
                        index: i as usize,
                        phase_frames: 0.0,
                    }
                })
                .collect()
        }
        RepeaterMode::Grid => {
            if r.count_x <= 1 && r.count_y <= 1 {
                return single();
            }
            let mut cells = Vec::new();
            let mut cell_index = 0usize;
            let cx = (r.count_x as f64 - 1.0) / 2.0;
            let cy = (r.count_y as f64 - 1.0) / 2.0;
            for j in 0..r.count_y {
                for i in 0..r.count_x {
                    let dx = i as f64 - cx;
                    let dy = j as f64 - cy;
                    let step = dx.abs().max(dy.abs());
                    cells.push(RepeaterCell {
                        offset: Vec3::new(dx * r.spacing_x, dy * r.spacing_y, 0.0),
                        rotation: [0.0, 0.0, r.rotation_step * step],
                        scale: r.scale_decay.powf(step),
                        opacity: r.opacity_decay.powf(step),
                        index: cell_index,
                        phase_frames: 0.0,
                    });
                    cell_index += 1;
                }
            }
            cells
        }
    }
}

fn layer_source(
    project: &Project,
    comp: &Composition,
    layer: &Layer,
    t: f64,
    provider: &mut dyn SourceProvider,
    options: RenderOptions,
    depth: u32,
) -> Option<Arc<Frame>> {
    match &layer.kind {
        LayerKind::Solid {
            color,
            width,
            height,
        } => Some(cached_solid(*width, *height, *color)),
        LayerKind::Comp { comp: inner_id } => {
            let inner_owned;
            let project_owned;
            let inner_t = layer.source_frame_at(t);
            let (project, inner) = if project
                .comp(*inner_id)
                .map(kasane_core::expr::comp_has_expressions)
                .unwrap_or(false)
            {
                project_owned = kasane_core::expr::project_with_expressions(project, *inner_id, inner_t);
                inner_owned = project_owned.comp(*inner_id)?.clone();
                (&project_owned, &inner_owned)
            } else {
                (project, project.comp(*inner_id)?)
            };
            // Render the precomp at the same output scale so nested
            // previews stay cheap; coordinates are comp pixels.
            let mut frame = render_comp(
                project,
                inner,
                inner_t,
                provider,
                RenderOptions {
                    scale: options.scale,
                    motion_blur: Some(false),
                },
                depth + 1,
            );
            if (options.scale - 1.0).abs() > 1e-9 {
                frame = frame.scaled(inner.width, inner.height);
            }
            Some(Arc::new(frame))
        }
        LayerKind::Shape(data) => Some(cached_shape(data, t)),
        LayerKind::Particles(data) => Some(Arc::new(rasterize_particles(data, comp, layer, t))),
        LayerKind::Null
        | LayerKind::Camera
        | LayerKind::Audio { .. }
        | LayerKind::Adjustment
        | LayerKind::Light { .. } => None,
        _ => provider.layer_frame(project, comp, layer, t),
    }
}

// ---------- source caches ----------
//
// Solid and shape sources are pure functions of their parameters
// and are re-requested every frame (x motion-blur samples x echo
// samples). Cache them per thread: parallel export workers each
// get their own cache, no locking on the hot path. Returned
// frames are shared via Arc; callers that mutate clone first
// (draw_layer already does), so sharing is safe.

thread_local! {
    static SOLID_CACHE: RefCell<HashMap<(u32, u32, [u64; 4]), Arc<Frame>>> =
        RefCell::new(HashMap::new());
    static SHAPE_CACHE: RefCell<HashMap<u64, (ShapeData, [u64; 3], Arc<Frame>)>> =
        RefCell::new(HashMap::new());
}

fn cached_solid(width: u32, height: u32, color: [f64; 4]) -> Arc<Frame> {
    let key = (
        width,
        height,
        [
            color[0].to_bits(),
            color[1].to_bits(),
            color[2].to_bits(),
            color[3].to_bits(),
        ],
    );
    SOLID_CACHE.with(|cache| {
        if let Some(f) = cache.borrow().get(&key) {
            return f.clone();
        }
        let frame = Arc::new(Frame::filled(width, height, color));
        let mut cache = cache.borrow_mut();
        // Solids can be full-screen (33 MB at 1080p f32): keep few.
        if cache.len() >= 8 {
            cache.clear();
        }
        cache.insert(key, frame.clone());
        frame
    })
}

fn shape_key(data: &ShapeData) -> u64 {
    // FNV-1a over every field; equality is verified on a hit, so a
    // hash collision only costs a re-rasterise, never wrong pixels.
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x100000001b3);
    };
    mix(data.shape as u64);
    mix(data.width.to_bits());
    mix(data.height.to_bits());
    for c in data.fill.iter().chain(data.stroke.iter()) {
        mix(c.to_bits());
    }
    mix(data.stroke_width.to_bits());
    mix(data.points as u64);
    mix(data.inner_ratio.to_bits());
    mix(data.corner_radius.to_bits());
    h
}

fn cached_shape(data: &ShapeData, t: f64) -> Arc<Frame> {
    let trim = [
        data.trim_start.eval(t).to_bits(),
        data.trim_end.eval(t).to_bits(),
        data.trim_offset.eval(t).to_bits(),
    ];
    let mut key = shape_key(data);
    for v in trim {
        key ^= v.wrapping_mul(0x100000001b3);
        key = key.wrapping_mul(0x100000001b3);
    }
    SHAPE_CACHE.with(|cache| {
        if let Some((cached, cached_trim, frame)) = cache.borrow().get(&key) {
            if cached == data && *cached_trim == trim {
                return frame.clone();
            }
        }
        let frame = Arc::new(rasterize_shape_at(data, t));
        let mut cache = cache.borrow_mut();
        if cache.len() >= 32 {
            cache.clear();
        }
        cache.insert(key, (data.clone(), trim, frame.clone()));
        frame
    })
}

/// Natural pixel size of a layer's source (for GUI hit-testing).
pub fn source_size(project: &Project, layer: &Layer) -> Option<(f64, f64)> {
    match &layer.kind {
        LayerKind::Image { asset } | LayerKind::Video { asset, .. } => project
            .asset(*asset)
            .map(|a| (a.width as f64, a.height as f64)),
        LayerKind::Solid { width, height, .. } => Some((*width as f64, *height as f64)),
        LayerKind::Shape(data) => Some((
            data.width + data.stroke_width * 2.0,
            data.height + data.stroke_width * 2.0,
        )),
        LayerKind::Particles(_) => Some((PARTICLE_FRAME as f64, PARTICLE_FRAME as f64)),
        LayerKind::Model { .. } => Some((NORMALIZED_SIZE, NORMALIZED_SIZE)),
        LayerKind::Adjustment => Some((project.active_comp().map(|c| c.width).unwrap_or(1920) as f64,
            project.active_comp().map(|c| c.height).unwrap_or(1080) as f64)),
        LayerKind::Comp { comp } => project
            .comp(*comp)
            .map(|c| (c.width as f64, c.height as f64)),
        LayerKind::Text(data) => {
            // Rough estimate; exact raster size comes from media.
            let lines = data.text.lines().count().max(1) as f64;
            let longest = data
                .text
                .lines()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(1) as f64;
            Some((
                longest * data.size + data.stroke_width * 2.0 + 32.0,
                lines * data.size * data.line_spacing + data.stroke_width * 2.0 + 32.0,
            ))
        }
        _ => None,
    }
}

/// Projected comp-space corners of a layer (TL, TR, BR, BL).
pub fn projected_corners(
    project: &Project,
    comp: &Composition,
    layer: &Layer,
    t: f64,
) -> Option<[(f64, f64); 4]> {
    let (w, h) = source_size(project, layer)?;
    let camera = comp.camera_basis(t);
    let world = comp.world_matrix(layer.id, t);
    // Model local origin is the model centre, unlike plane
    // layers whose source rect starts at the origin.
    let corners = if matches!(layer.kind, LayerKind::Model { .. }) {
        [
            (-w / 2.0, -h / 2.0),
            (w / 2.0, -h / 2.0),
            (w / 2.0, h / 2.0),
            (-w / 2.0, h / 2.0),
        ]
    } else {
        [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]
    };
    let mut out = [(0.0, 0.0); 4];
    for (i, (x, y)) in corners.iter().enumerate() {
        let p = world.transform_point(Vec3::new(*x, *y, 0.0));
        let (sx, sy, _) = camera.project_world(p, comp.width as f64, comp.height as f64);
        out[i] = (sx, sy);
    }
    Some(out)
}

// ---------- masks ----------

/// True when the rotobrush matte will change pixels at `t`
/// (enabled and a keyframe exists at or before `t`).
fn roto_active(layer: &Layer, t: f64) -> bool {
    layer.roto.enabled && !layer.roto.strokes_at(t).is_empty()
}

/// Masks are authored in original layer coordinates; `pad` is the
/// transparent border around that rect in `frame`, so mask tests
/// shift by -pad (previously masks drifted by the pad amount
/// whenever a spill/displacement effect added padding).
///
/// v0.8 evaluation is signed-distance based: for the evaluated
/// polygon at time `t`, with `d` the signed distance to the edge
/// (positive inside), alpha = clamp(0.5 + (d + expansion) /
/// max(feather_at, 1)). `feather_at` interpolates the vertex
/// feathers of the nearest edge, so feather can vary around the
/// mask; feather 0 still gets a 1px antialiased edge. Add masks
/// combine with max, Subtract masks multiply, as before.
fn apply_masks(frame: &mut Frame, layer: &Layer, pad: f64, t: f64) {
    let masks: Vec<&Mask> = layer.masks.iter().filter(|m| m.enabled).collect();
    if masks.is_empty() {
        return;
    }
    let has_add = masks.iter().any(|m| m.mode == MaskMode::Add);
    let mut alpha =
        vec![if has_add { 0.0f32 } else { 1.0f32 }; (frame.width * frame.height) as usize];
    let w = frame.width as usize;
    for mask in masks {
        let evaluated = mask.eval_at(t);
        let poly = &evaluated.polygon;
        if poly.len() < 3 {
            continue;
        }
        let edges = polygon_edges(poly, &evaluated.vertex_feathers, evaluated.feather);
        let max_feather = evaluated
            .vertex_feathers
            .iter()
            .copied()
            .fold(evaluated.feather, f64::max)
            .max(0.0);
        // Scan only the polygon bbox plus the distance over
        // which alpha can be non-zero (feather + |expansion|).
        // Outside it the mask value is 0, identity for both modes.
        let (bx0, by0, bx1, by1) = polygon_bbox(poly);
        let margin = max_feather + mask.expansion.abs() + 1.0;
        let x0 = ((bx0 + pad - margin).floor() as i64).clamp(0, frame.width as i64);
        let x1 = ((bx1 + pad + margin).ceil() as i64).clamp(0, frame.width as i64);
        let y0 = ((by0 + pad - margin).floor() as i64).clamp(0, frame.height as i64);
        let y1 = ((by1 + pad + margin).ceil() as i64).clamp(0, frame.height as i64);
        for y in y0..y1 {
            let py = y as f64 + 0.5 - pad;
            let row = y as usize * w;
            for x in x0..x1 {
                let px = x as f64 + 0.5 - pad;
                let (d, feather_at) = signed_distance(&edges, px, py);
                let mv = (0.5 + (d + mask.expansion) / feather_at.max(1.0)).clamp(0.0, 1.0) as f32;
                if mv <= 0.0 {
                    continue;
                }
                let idx = row + x as usize;
                match mask.mode {
                    MaskMode::Add => alpha[idx] = alpha[idx].max(mv),
                    MaskMode::Subtract => alpha[idx] *= 1.0 - mv,
                }
            }
        }
    }
    for (i, chunk) in frame.px.chunks_exact_mut(4).enumerate() {
        chunk[3] *= alpha[i];
    }
}

/// One polygon edge with its end-vertex feathers and bbox (the
/// bbox gives a cheap distance lower bound for early rejection
/// when the polygon has many edges).
struct MaskEdge {
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    feather_a: f64,
    feather_b: f64,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

fn polygon_edges(poly: &[(f64, f64)], vertex_feathers: &[f64], feather: f64) -> Vec<MaskEdge> {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let (ax, ay) = poly[i];
            let (bx, by) = poly[(i + 1) % n];
            MaskEdge {
                ax,
                ay,
                bx,
                by,
                feather_a: vertex_feathers.get(i).copied().unwrap_or(feather),
                feather_b: vertex_feathers.get((i + 1) % n).copied().unwrap_or(feather),
                min_x: ax.min(bx),
                min_y: ay.min(by),
                max_x: ax.max(bx),
                max_y: ay.max(by),
            }
        })
        .collect()
}

/// Signed distance to the polygon (positive inside, even-odd
/// rule) plus the feather interpolated along the nearest edge.
fn signed_distance(edges: &[MaskEdge], px: f64, py: f64) -> (f64, f64) {
    let mut inside = false;
    let mut best_d2 = f64::INFINITY;
    let mut best_feather = 0.0;
    for e in edges {
        // Even-odd crossing test (cheap, runs for every edge).
        if (e.ay > py) != (e.by > py) {
            let x_int = e.ax + (py - e.ay) / (e.by - e.ay) * (e.bx - e.ax);
            if px < x_int {
                inside = !inside;
            }
        }
        // Early rejection: distance to the edge bbox is a lower
        // bound for the distance to the edge itself.
        let dx = (e.min_x - px).max(px - e.max_x).max(0.0);
        let dy = (e.min_y - py).max(py - e.max_y).max(0.0);
        if dx * dx + dy * dy >= best_d2 {
            continue;
        }
        let (ex, ey) = (e.bx - e.ax, e.by - e.ay);
        let len2 = ex * ex + ey * ey;
        let u = if len2 > 1e-12 {
            (((px - e.ax) * ex + (py - e.ay) * ey) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (cx, cy) = (e.ax + ex * u, e.ay + ey * u);
        let d2 = (px - cx).powi(2) + (py - cy).powi(2);
        if d2 < best_d2 {
            best_d2 = d2;
            best_feather = e.feather_a + (e.feather_b - e.feather_a) * u;
        }
    }
    let d = best_d2.sqrt();
    (if inside { d } else { -d }, best_feather.max(0.0))
}

fn polygon_bbox(poly: &[(f64, f64)]) -> (f64, f64, f64, f64) {
    let mut bbox = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in poly {
        bbox.0 = bbox.0.min(x);
        bbox.1 = bbox.1.min(y);
        bbox.2 = bbox.2.max(x);
        bbox.3 = bbox.3.max(y);
    }
    if bbox.0 == f64::MAX {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        bbox
    }
}

/// Rotobrush matte (v0.8): multiply alpha by the stroke coverage
/// at time `t`. When any paint stroke exists only the painted
/// region survives; erase strokes then cut back into it. With
/// erase strokes only, they simply remove alpha. Coverage is a
/// smoothstep over the distance to the stroke polyline, centred
/// on the brush radius with the stroke feather as transition
/// width (minimum 1px for antialiasing). Coordinates follow the
/// mask convention: layer-local, shifted by `pad` in `frame`
/// (model layers pass comp-centre as `pad`, like masks).
fn apply_roto(frame: &mut Frame, layer: &Layer, pad: f64, t: f64) {
    if !layer.roto.enabled {
        return;
    }
    let strokes = layer.roto.strokes_at(t);
    if strokes.is_empty() {
        return;
    }
    let has_paint = strokes.iter().any(|s| !s.erase);
    let mut alpha = vec![
        if has_paint { 0.0f32 } else { 1.0f32 };
        (frame.width * frame.height) as usize
    ];
    // Paint first (max coverage), then erase (multiply down),
    // regardless of authored order.
    for pass_erase in [false, true] {
        for stroke in strokes.iter().filter(|s| s.erase == pass_erase) {
            apply_roto_stroke(&mut alpha, frame.width, frame.height, stroke, pad);
        }
    }
    for (i, chunk) in frame.px.chunks_exact_mut(4).enumerate() {
        chunk[3] *= alpha[i];
    }
}

fn apply_roto_stroke(alpha: &mut [f32], width: u32, height: u32, stroke: &RotoStroke, pad: f64) {
    if stroke.points.is_empty() {
        return;
    }
    let feather = stroke.feather.max(1.0);
    let reach = stroke.radius.max(0.0) + feather / 2.0 + 1.0;
    let (mut bx0, mut by0, mut bx1, mut by1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in &stroke.points {
        bx0 = bx0.min(p[0]);
        by0 = by0.min(p[1]);
        bx1 = bx1.max(p[0]);
        by1 = by1.max(p[1]);
    }
    let x0 = ((bx0 + pad - reach).floor() as i64).clamp(0, width as i64);
    let x1 = ((bx1 + pad + reach).ceil() as i64).clamp(0, width as i64);
    let y0 = ((by0 + pad - reach).floor() as i64).clamp(0, height as i64);
    let y1 = ((by1 + pad + reach).ceil() as i64).clamp(0, height as i64);
    // Segments with bboxes for the same early rejection as masks.
    // A single-point stroke is a dot (degenerate segment).
    let segments: Vec<([f64; 2], [f64; 2])> = if stroke.points.len() == 1 {
        vec![(stroke.points[0], stroke.points[0])]
    } else {
        stroke
            .points
            .windows(2)
            .map(|pair| (pair[0], pair[1]))
            .collect()
    };
    let inner = stroke.radius - feather / 2.0;
    let outer = stroke.radius + feather / 2.0;
    let w = width as usize;
    for y in y0..y1 {
        let py = y as f64 + 0.5 - pad;
        let row = y as usize * w;
        for x in x0..x1 {
            let px = x as f64 + 0.5 - pad;
            let mut best_d2 = f64::INFINITY;
            for (a, b) in &segments {
                let dx = (a[0].min(b[0]) - px).max(px - a[0].max(b[0])).max(0.0);
                let dy = (a[1].min(b[1]) - py).max(py - a[1].max(b[1])).max(0.0);
                if dx * dx + dy * dy >= best_d2 {
                    continue;
                }
                let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
                let len2 = ex * ex + ey * ey;
                let u = if len2 > 1e-12 {
                    (((px - a[0]) * ex + (py - a[1]) * ey) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let d2 = (px - (a[0] + ex * u)).powi(2) + (py - (a[1] + ey * u)).powi(2);
                if d2 < best_d2 {
                    best_d2 = d2;
                    if best_d2 <= inner.max(0.0).powi(2) && inner >= 0.0 {
                        break; // fully covered, no need to look further
                    }
                }
            }
            let dist = best_d2.sqrt();
            if dist >= outer {
                continue;
            }
            let coverage = if dist <= inner {
                1.0f32
            } else {
                let u = ((dist - inner) / feather).clamp(0.0, 1.0);
                (1.0 - u * u * (3.0 - 2.0 * u)) as f32
            };
            let idx = row + x as usize;
            if stroke.erase {
                alpha[idx] *= 1.0 - coverage;
            } else {
                alpha[idx] = alpha[idx].max(coverage);
            }
        }
    }
}

pub fn point_in_mask(shape: &MaskShape, x: f64, y: f64) -> bool {
    match shape {
        MaskShape::Rect { x: rx, y: ry, w, h } => {
            x >= *rx && x <= rx + w && y >= *ry && y <= ry + h
        }
        MaskShape::Ellipse { x: rx, y: ry, w, h } => {
            let cx = rx + w / 2.0;
            let cy = ry + h / 2.0;
            let dx = (x - cx) / (w / 2.0).max(1e-9);
            let dy = (y - cy) / (h / 2.0).max(1e-9);
            dx * dx + dy * dy <= 1.0
        }
        MaskShape::Path { points, closed } => {
            let poly = flatten_path(points, *closed);
            point_in_polygon(&poly, x, y)
        }
    }
}

pub fn flatten_path(points: &[([f64; 2], [f64; 2], [f64; 2])], closed: bool) -> Vec<(f64, f64)> {
    if points.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let n = points.len();
    let segments = if closed { n } else { n - 1 };
    for i in 0..segments {
        let (p0, _, out_h) = points[i];
        let (p1, in_h, _) = points[(i + 1) % n];
        let c1 = [p0[0] + out_h[0], p0[1] + out_h[1]];
        let c2 = [p1[0] + in_h[0], p1[1] + in_h[1]];
        let steps = 24;
        for s in 0..steps {
            let u = s as f64 / steps as f64;
            let v = 1.0 - u;
            let x = v * v * v * p0[0]
                + 3.0 * v * v * u * c1[0]
                + 3.0 * v * u * u * c2[0]
                + u * u * u * p1[0];
            let y = v * v * v * p0[1]
                + 3.0 * v * v * u * c1[1]
                + 3.0 * v * u * u * c2[1]
                + u * u * u * p1[1];
            out.push((x, y));
        }
    }
    out
}

fn point_in_polygon(poly: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut inside = false;
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > y) != (yj > y) {
            let x_int = xi + (y - yi) / (yj - yi) * (xj - xi);
            if x < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

// ---------- warp + blend ----------

#[derive(Clone, Copy)]
struct Vertex {
    cam: Vec3, // camera space
    u: f64,
    v: f64,
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn warp_layer(
    src: &Frame,
    world: Mat4,
    camera: &CameraBasis,
    comp: &Composition,
    scale: f64,
    opacity: f64,
    blend: BlendMode,
    light: f32,
    out: &mut Frame,
    depth_buf: Option<&mut [f32]>,
) {
    let (sw, sh) = (src.width as f64, src.height as f64);
    let corners = [(0.0, 0.0), (sw, 0.0), (sw, sh), (0.0, sh)];
    let mut poly: Vec<Vertex> = corners
        .iter()
        .map(|(x, y)| {
            let p = world.transform_point(Vec3::new(*x, *y, 0.0));
            Vertex {
                cam: camera.to_camera(p),
                u: *x,
                v: *y,
            }
        })
        .collect();
    // Near-plane clip (z >= 8px in front of the camera).
    poly = clip_near(&poly, 8.0);
    if poly.len() < 3 {
        return;
    }
    let zoom = camera.zoom * scale;
    let (ow, oh) = (out.width as f64, out.height as f64);
    let project = |v: &Vertex| -> (f64, f64, f64) {
        (
            ow / 2.0 + v.cam.x * zoom / v.cam.z,
            oh / 2.0 + v.cam.y * zoom / v.cam.z,
            v.cam.z,
        )
    };
    let _ = comp;
    if opacity <= 0.001 {
        return;
    }
    // Blend mode as a const generic so the inner loop has no
    // per-pixel mode branch.
    match blend {
        BlendMode::Normal => {
            rasterize_fan::<0>(src, &poly, &project, opacity as f32, light, out, depth_buf)
        }
        BlendMode::Screen => {
            rasterize_fan::<1>(src, &poly, &project, opacity as f32, light, out, depth_buf)
        }
        BlendMode::Multiply => {
            rasterize_fan::<2>(src, &poly, &project, opacity as f32, light, out, depth_buf)
        }
        BlendMode::Add => {
            rasterize_fan::<3>(src, &poly, &project, opacity as f32, light, out, depth_buf)
        }
    }
}

fn clip_near(poly: &[Vertex], near: f64) -> Vec<Vertex> {
    let mut out = Vec::new();
    if poly.is_empty() {
        return out;
    }
    let mut prev = poly[poly.len() - 1];
    let mut prev_in = prev.cam.z >= near;
    for &cur in poly {
        let cur_in = cur.cam.z >= near;
        if cur_in != prev_in {
            let f = (near - prev.cam.z) / (cur.cam.z - prev.cam.z);
            out.push(Vertex {
                cam: prev.cam.add(cur.cam.sub(prev.cam).scale(f)),
                u: prev.u + (cur.u - prev.u) * f,
                v: prev.v + (cur.v - prev.v) * f,
            });
        }
        if cur_in {
            out.push(cur);
        }
        prev = cur;
        prev_in = cur_in;
    }
    out
}

fn rasterize_fan<const MODE: u8>(
    src: &Frame,
    poly: &[Vertex],
    project: &dyn Fn(&Vertex) -> (f64, f64, f64),
    opacity: f32,
    light: f32,
    out: &mut Frame,
    mut depth_buf: Option<&mut [f32]>,
) {
    for i in 1..poly.len() - 1 {
        let tri = [poly[0], poly[i], poly[i + 1]];
        rasterize_triangle::<MODE>(
            src, &tri, project, opacity, light, out,
            depth_buf.as_deref_mut(),
        );
    }
}

/// Scanline triangle rasterizer with incremental
/// perspective-correct attribute interpolation.
///
/// `1/z`, `u/z` and `v/z` are affine functions of screen x/y, so
/// per row we evaluate them once at the span start and step by
/// their x-gradient per pixel: one reciprocal per pixel instead
/// of the old seven f64 divisions, and only pixels inside the
/// triangle's row span are visited (the old code scanned the
/// full bounding box of each of the quad's two triangles).
fn rasterize_triangle<const MODE: u8>(
    src: &Frame,
    tri: &[Vertex; 3],
    project: &dyn Fn(&Vertex) -> (f64, f64, f64),
    opacity: f32,
    light: f32,
    out: &mut Frame,
    mut depth_buf: Option<&mut [f32]>,
) {
    let p = [project(&tri[0]), project(&tri[1]), project(&tri[2])];
    let min_y = p[0].1.min(p[1].1).min(p[2].1).floor().max(0.0) as i64;
    let max_y = p[0]
        .1
        .max(p[1].1)
        .max(p[2].1)
        .ceil()
        .min(out.height as f64 - 1.0) as i64;
    if max_y < min_y || out.width == 0 {
        return;
    }
    let (dx1, dy1) = (p[1].0 - p[0].0, p[1].1 - p[0].1);
    let (dx2, dy2) = (p[2].0 - p[0].0, p[2].1 - p[0].1);
    let denom = dx1 * dy2 - dx2 * dy1;
    if denom.abs() < 1e-9 {
        return;
    }
    let inv_denom = 1.0 / denom;
    // Constant-z (fronto-parallel) layers interpolate u/v
    // directly, no per-pixel reciprocal at all.
    let affine = (p[0].2 - p[1].2).abs() <= p[0].2.abs() * 1e-9
        && (p[0].2 - p[2].2).abs() <= p[0].2.abs() * 1e-9;
    let attr = |i: usize| -> (f64, f64, f64) {
        if affine {
            (1.0, tri[i].u, tri[i].v)
        } else {
            let iz = 1.0 / p[i].2;
            (iz, tri[i].u * iz, tri[i].v * iz)
        }
    };
    let a0 = attr(0);
    let a1 = attr(1);
    let a2 = attr(2);
    let grad = |v0: f64, v1: f64, v2: f64| -> (f64, f64) {
        (
            ((v1 - v0) * dy2 - (v2 - v0) * dy1) * inv_denom,
            (dx1 * (v2 - v0) - dx2 * (v1 - v0)) * inv_denom,
        )
    };
    let (giz_x, giz_y) = grad(a0.0, a1.0, a2.0);
    let (gu_x, gu_y) = grad(a0.1, a1.1, a2.1);
    let (gv_x, gv_y) = grad(a0.2, a1.2, a2.2);

    let out_w = out.width as i64;
    let stride = (out.width * 4) as usize;
    for y in min_y..=max_y {
        let fy = y as f64 + 0.5;
        // Row span: intersect the triangle edges with y = fy.
        let mut xl = f64::MAX;
        let mut xr = f64::MIN;
        for i in 0..3 {
            let a = p[i];
            let b = p[(i + 1) % 3];
            if (a.1 <= fy && b.1 > fy) || (b.1 <= fy && a.1 > fy) {
                let x = a.0 + (fy - a.1) / (b.1 - a.1) * (b.0 - a.0);
                xl = xl.min(x);
                xr = xr.max(x);
            }
        }
        if xr < xl {
            continue;
        }
        // NB: clamp each end only toward the screen; clamping
        // both ends into range would paint a spurious column at
        // x=0 / x=width-1 for spans entirely off-screen.
        let x_start = ((xl - 0.5 - 1e-6).ceil() as i64).max(0);
        let x_end = ((xr - 0.5 + 1e-6).floor() as i64).min(out_w - 1);
        if x_end < x_start {
            continue;
        }
        let fx0 = x_start as f64 + 0.5;
        let rel_x = fx0 - p[0].0;
        let rel_y = fy - p[0].1;
        let mut iz = a0.0 + giz_x * rel_x + giz_y * rel_y;
        let mut uu = a0.1 + gu_x * rel_x + gu_y * rel_y;
        let mut vv = a0.2 + gv_x * rel_x + gv_y * rel_y;
        let row_start = (y as usize) * stride;
        let row = &mut out.px[row_start..row_start + stride];

        for x in x_start..=x_end {
            let (u, v) = if affine {
                (uu, vv)
            } else if iz > 0.0 {
                let inv = 1.0 / iz;
                (uu * inv, vv * inv)
            } else {
                iz += giz_x;
                uu += gu_x;
                vv += gv_x;
                continue;
            };
            let mut s = src.sample_f32((u - 0.5) as f32, (v - 0.5) as f32);
            if light != 1.0 {
                // Point-light brightness (was a full-source pass;
                // sampling-time application differs only in where
                // the 0..1 clamp lands relative to bilinear
                // filtering, far below perception).
                s[0] = (s[0] * light).clamp(0.0, 1.0);
                s[1] = (s[1] * light).clamp(0.0, 1.0);
                s[2] = (s[2] * light).clamp(0.0, 1.0);
            }
            let sa = s[3] * opacity;
            if sa > 0.001 {
                // Shared 3D depth buffer: nearer surface wins,
                // whichever layer drew first. Depth is written
                // only for mostly-opaque pixels so transparent
                // fringes do not punch holes in layers behind.
                let mut visible = true;
                if let Some(db) = depth_buf.as_deref_mut() {
                    let z = if affine { p[0].2 } else if iz > 0.0 { 1.0 / iz } else { f64::MAX };
                    let didx = (y as usize) * (out_w as usize) + x as usize;
                    if (z as f32) > db[didx] + 0.5 {
                        visible = false;
                    } else if sa > 0.5 && MODE == 0 {
                        db[didx] = z as f32;
                    }
                }
                if visible {
                    let i = (x * 4) as usize;
                    let dst = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                    let blended = blend_pixel_mode::<MODE>(dst, s, sa);
                    row[i..i + 4].copy_from_slice(&blended);
                }
            }
            iz += giz_x;
            uu += gu_x;
            vv += gv_x;
        }
    }
}

#[inline]
fn blend_pixel(dst: [f32; 4], src: [f32; 4], sa: f64, blend: BlendMode) -> [f32; 4] {
    match blend {
        BlendMode::Normal => blend_pixel_mode::<0>(dst, src, sa as f32),
        BlendMode::Screen => blend_pixel_mode::<1>(dst, src, sa as f32),
        BlendMode::Multiply => blend_pixel_mode::<2>(dst, src, sa as f32),
        BlendMode::Add => blend_pixel_mode::<3>(dst, src, sa as f32),
    }
}

/// MODE: 0 Normal, 1 Screen, 2 Multiply, 3 Add. Opaque-destination
/// and opaque-source fast paths avoid the general division; the
/// result differs from the general formula by < 0.001.
#[inline]
fn blend_pixel_mode<const MODE: u8>(dst: [f32; 4], src: [f32; 4], sa: f32) -> [f32; 4] {
    let sa = sa.clamp(0.0, 1.0);
    let da = dst[3];
    if MODE == 3 {
        let mut out = dst;
        for i in 0..3 {
            out[i] = dst[i] + src[i] * sa;
        }
        out[3] = da + sa * (1.0 - da);
        return out;
    }
    if MODE == 0 && sa >= 0.999 {
        return [src[0], src[1], src[2], 1.0];
    }
    let mut b = [0.0f32; 3];
    for i in 0..3 {
        b[i] = match MODE {
            0 => src[i],
            1 => 1.0 - (1.0 - dst[i]) * (1.0 - src[i]),
            _ => dst[i] * src[i],
        };
    }
    if da >= 0.999 {
        let inv_sa = 1.0 - sa;
        return [
            b[0] * sa + dst[0] * inv_sa,
            b[1] * sa + dst[1] * inv_sa,
            b[2] * sa + dst[2] * inv_sa,
            1.0,
        ];
    }
    let out_a = sa + da * (1.0 - sa);
    if out_a < 1e-6 {
        return [0.0; 4];
    }
    let inv_out_a = 1.0 / out_a;
    let dst_k = da * (1.0 - sa);
    [
        (b[0] * sa + dst[0] * dst_k) * inv_out_a,
        (b[1] * sa + dst[1] * dst_k) * inv_out_a,
        (b[2] * sa + dst[2] * dst_k) * inv_out_a,
        out_a,
    ]
}

/// Point-light brightness for 3D layers, honouring the layer
/// material: ambient floor + per-light diffuse (N·L) and specular
/// (half-vector Blinn approximation, N·H ^ shininess), with the
/// historical distance falloff. No light layers (or a 2D layer)
/// returns exactly 1.0, so unlit comps look unchanged. Brightness
/// only: light colour is not applied (warp sampling is scalar).
fn light_factor(
    comp: &Composition,
    layer: &Layer,
    t: f64,
    camera: &CameraBasis,
    pos: Vec3,
) -> f64 {
    if !layer.is_3d {
        return 1.0;
    }
    let is_light = |l: &Layer| {
        matches!(l.kind, LayerKind::Light { .. }) && l.visible && !l.guide && l.active_at(t)
    };
    if !comp.layers.iter().any(is_light) {
        return 1.0;
    }
    let sanitize = |v: f64, default: f64, lo: f64, hi: f64| {
        if v.is_finite() { v.clamp(lo, hi) } else { default }
    };
    let mat = layer.material;
    let ambient = sanitize(mat.ambient, 0.35, 0.0, 2.0);
    let diffuse = sanitize(mat.diffuse, 1.0, 0.0, 2.0);
    let specular = sanitize(mat.specular, 0.0, 0.0, 2.0);
    let shininess = sanitize(mat.shininess, 24.0, 1.0, 512.0);

    let world = comp.world_matrix(layer.id, t);
    // Layer plane normal: local +z points away from the default
    // camera, so the visible face normal is -basis_z. Layers are
    // double-sided: flip toward the camera when seen from behind.
    let view = camera.position.sub(pos).normalize();
    let view = if view.length() < 0.5 { Vec3::new(0.0, 0.0, -1.0) } else { view };
    let mut normal = world.basis_z().normalize().scale(-1.0);
    if normal.length() < 0.5 {
        normal = view;
    } else if normal.dot(view) < 0.0 {
        normal = normal.scale(-1.0);
    }

    let mut total = ambient;
    for light in comp.layers.iter().filter(|l| is_light(l)) {
        let intensity = match light.kind {
            LayerKind::Light { intensity, .. } => intensity,
            _ => 1.0,
        };
        // Light point = its anchor position in world space.
        let lp = comp
            .world_matrix(light.id, t)
            .transform_point(light.transform.anchor_at(t));
        let to_light = lp.sub(pos);
        let dist = to_light.length().max(1.0);
        let l_dir = if to_light.length() < 1e-9 {
            view
        } else {
            to_light.normalize()
        };
        let falloff = 900.0 / (900.0 + dist);
        let ndl = normal.dot(l_dir).max(0.0);
        let half = l_dir.add(view).normalize();
        let ndh = if half.length() < 0.5 {
            0.0
        } else {
            normal.dot(half).max(0.0)
        };
        let spec = specular * ndh.powf(shininess);
        total += intensity * falloff * (diffuse * ndl + spec);
    }
    total.clamp(0.0, 3.0)
}

/// Rasterise a shape layer (fill + stroke) at authored size.
pub fn rasterize_shape(data: &ShapeData) -> Frame {
    rasterize_shape_at(data, 0.0)
}

pub fn rasterize_shape_at(data: &ShapeData, t: f64) -> Frame {
    let pad = data.stroke_width.ceil() as u32 + 2;
    let w = (data.width.ceil() as u32 + pad * 2).max(1);
    let h = (data.height.ceil() as u32 + pad * 2).max(1);
    let mut frame = Frame::new(w, h);
    let cx = w as f64 / 2.0;
    let cy = h as f64 / 2.0;
    // Star/polygon outline once, not rebuilt (with trig and a Vec
    // allocation) for every pixel as before. The shrunk outline
    // used for stroke/fill separation is the same polygon scaled
    // toward the centre by the shrink amount per axis.
    let outline: Option<Vec<(f64, f64)>> = match data.shape {
        ShapeKind::Star | ShapeKind::Polygon => {
            let n = data.points.max(3) as usize;
            let steps = if data.shape == ShapeKind::Star { n * 2 } else { n };
            let mut poly = Vec::with_capacity(steps);
            for i in 0..steps {
                let a = -std::f64::consts::FRAC_PI_2
                    + i as f64 * std::f64::consts::TAU / steps as f64;
                let ratio = if data.shape == ShapeKind::Star && i % 2 == 1 {
                    data.inner_ratio.clamp(0.05, 1.0)
                } else {
                    1.0
                };
                poly.push((ratio * a.cos(), ratio * a.sin()));
            }
            Some(poly)
        }
        _ => None,
    };
    let inside = |x: f64, y: f64, shrink: f64| -> bool {
        let hw = (data.width / 2.0 - shrink).max(0.0);
        let hh = (data.height / 2.0 - shrink).max(0.0);
        let dx = x - cx;
        let dy = y - cy;
        match data.shape {
            ShapeKind::Rect => {
                let r = data.corner_radius.min(hw).min(hh);
                let qx = dx.abs() - (hw - r);
                let qy = dy.abs() - (hh - r);
                if r <= 0.5 {
                    dx.abs() <= hw && dy.abs() <= hh
                } else if qx <= 0.0 || qy <= 0.0 {
                    dx.abs() <= hw && dy.abs() <= hh
                } else {
                    qx * qx + qy * qy <= r * r
                }
            }
            ShapeKind::Ellipse => {
                let ex = dx / hw.max(1e-9);
                let ey = dy / hh.max(1e-9);
                ex * ex + ey * ey <= 1.0
            }
            ShapeKind::Star | ShapeKind::Polygon => {
                // Point-in-polygon in normalised outline space.
                let poly = outline.as_ref().unwrap();
                let (nx, ny) = (dx / hw.max(1e-9), dy / hh.max(1e-9));
                point_in_polygon(poly, nx, ny)
            }
        }
    };
    let fill = [
        data.fill[0] as f32,
        data.fill[1] as f32,
        data.fill[2] as f32,
        data.fill[3] as f32,
    ];
    let stroke = [
        data.stroke[0] as f32,
        data.stroke[1] as f32,
        data.stroke[2] as f32,
        data.stroke[3] as f32,
    ];
    // Trim paths: stroke drawn only along the [start, end]
    // portion of the outline (parameterised by angle from top,
    // clockwise — exact for ellipse/star/polygon, a close
    // approximation for rect).
    let trim_start = data.trim_start.eval(t) / 100.0;
    let trim_end = data.trim_end.eval(t) / 100.0;
    let trim_offset = data.trim_offset.eval(t) / 100.0;
    let trim_active = trim_start > 0.001 || trim_end < 0.999;
    let in_trim = |fx: f64, fy: f64| -> bool {
        if !trim_active { return true; }
        let mut u = (fx - cx).atan2(-(fy - cy)) / std::f64::consts::TAU;
        if u < 0.0 { u += 1.0; }
        let mut rel = (u - trim_offset - trim_start) % 1.0;
        if rel < 0.0 { rel += 1.0; }
        let span = trim_end - trim_start;
        if span >= 1.0 { return true; }
        if span <= 0.0 { return false; }
        rel <= span
    };
    let stride = (w * 4) as usize;
    for y in 0..h {
        let fy = y as f64 + 0.5;
        let row = (y as usize) * stride;
        for x in 0..w {
            let fx = x as f64 + 0.5;
            let i = row + (x * 4) as usize;
            if trim_active {
                // Outline band only (fill suppressed while trimming,
                // like a trim-path stroke in AE).
                let band = data.stroke_width.max(6.0);
                if inside(fx, fy, 0.0) && !inside(fx, fy, band) && in_trim(fx, fy) {
                    let col = if data.stroke_width > 0.5 { stroke } else { fill };
                    frame.px[i..i + 4].copy_from_slice(&col);
                }
            } else if data.stroke_width > 0.5 && inside(fx, fy, 0.0) && !inside(fx, fy, data.stroke_width)
            {
                frame.px[i..i + 4].copy_from_slice(&stroke);
            } else if inside(fx, fy, data.stroke_width.max(0.0)) {
                frame.px[i..i + 4].copy_from_slice(&fill);
            }
        }
    }
    frame
}

// ---------- particles ----------

pub const PARTICLE_FRAME: u32 = 1200;

fn particle_hash(seed: u64, index: u64, salt: u64) -> f64 {
    let mut h = seed ^ index.wrapping_mul(0x9e3779b97f4a7c15) ^ salt.wrapping_mul(0xbf58476d1ce4e5b9);
    h ^= h >> 29;
    h = h.wrapping_mul(0x94d049bb133111eb);
    h ^= h >> 32;
    (h % 1_000_000) as f64 / 1_000_000.0
}

/// Analytic deterministic particles: particle i spawns at
/// i/rate seconds; position is a closed-form function of age,
/// so scrubbing to any frame reproduces exactly.
pub fn rasterize_particles(data: &ParticleData, comp: &Composition, layer: &Layer, t: f64) -> Frame {
    let mut frame = Frame::new(PARTICLE_FRAME, PARTICLE_FRAME);
    let fps = comp.fps.max(0.001);
    let t_sec = ((t - layer.in_frame) / fps).max(0.0);
    let rate = data.rate.clamp(0.0, 2000.0);
    let life = data.life_sec.clamp(0.01, 30.0);
    if rate <= 0.0 {
        return frame;
    }
    let centre = PARTICLE_FRAME as f64 / 2.0;
    let first = ((t_sec - life) * rate).floor().max(0.0) as u64;
    let last = (t_sec * rate).floor().max(0.0) as u64;
    let count = (last.saturating_sub(first)).min(6000);
    for k in 0..=count {
        let i = first + k;
        let spawn = i as f64 / rate;
        let age = t_sec - spawn;
        if age < 0.0 || age > life {
            continue;
        }
        let u = age / life;
        let r1 = particle_hash(data.seed, i, 1);
        let r2 = particle_hash(data.seed, i, 2);
        let r3 = particle_hash(data.seed, i, 3);
        let r4 = particle_hash(data.seed, i, 4);
        let ang = (data.direction_deg + (r1 - 0.5) * data.spread_deg).to_radians();
        let speed = data.speed * (0.55 + 0.7 * r2);
        let ex = (r3 - 0.5) * data.emitter_w;
        let ey = (r4 - 0.5) * data.emitter_h;
        let x = centre + ex + ang.cos() * speed * age;
        let y = centre + ey + ang.sin() * speed * age + 0.5 * data.gravity * age * age;
        let size = (data.size + (data.size_end - data.size) * u).max(0.5);
        let alpha = (data.color[3] * (1.0 - u) * (u * 12.0).min(1.0)).clamp(0.0, 1.0) as f32;
        if alpha <= 0.001 {
            continue;
        }
        let r = size / 2.0;
        let x0 = (x - r).floor() as i64;
        let x1 = (x + r).ceil() as i64;
        let y0 = (y - r).floor() as i64;
        let y1 = (y + r).ceil() as i64;
        for py in y0..=y1 {
            if py < 0 || py >= PARTICLE_FRAME as i64 { continue; }
            for px in x0..=x1 {
                if px < 0 || px >= PARTICLE_FRAME as i64 { continue; }
                let dx = px as f64 + 0.5 - x;
                let dy = py as f64 + 0.5 - y;
                let inside = match data.shape {
                    1 => dx.abs() <= r && dy.abs() <= r,
                    2 => {
                        // 5-point star via angular radius modulation.
                        let a = dy.atan2(dx);
                        let rr = r * (0.55 + 0.45 * (a * 5.0).cos().abs());
                        dx * dx + dy * dy <= rr * rr
                    }
                    _ => dx * dx + dy * dy <= r * r,
                };
                if !inside { continue; }
                let idx = ((py as u32 * PARTICLE_FRAME + px as u32) * 4) as usize;
                let da = frame.px[idx + 3];
                let out_a = alpha + da * (1.0 - alpha);
                if out_a > 1e-6 {
                    for c in 0..3 {
                        frame.px[idx + c] = (data.color[c] as f32 * alpha
                            + frame.px[idx + c] * da * (1.0 - alpha)) / out_a;
                    }
                    frame.px[idx + 3] = out_a;
                }
            }
        }
    }
    frame
}

fn pad_frame(src: &Frame, pad: u32) -> Frame {
    let mut out = Frame::new(src.width + pad * 2, src.height + pad * 2);
    let src_stride = (src.width * 4) as usize;
    let dst_stride = (out.width * 4) as usize;
    for y in 0..src.height as usize {
        let s = y * src_stride;
        let d = (y + pad as usize) * dst_stride + (pad as usize) * 4;
        out.px[d..d + src_stride].copy_from_slice(&src.px[s..s + src_stride]);
    }
    out
}

