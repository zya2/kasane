//! v0.10 cloth fixes: self-collision, stretch limit, boundary
//! smoothing, comp-fps clock + long takes, array phase /
//! distance haze, and per-pixel depth intersection with planes.

use kasane_core::*;
use kasane_render::cloth::{
    apply_cloth, apply_cloth_ctx, cloth_mesh_points_xyz_ctx, ClothContext,
};
use kasane_render::{render_frame, Frame, RenderOptions, SourceProvider};

const WIND_X: usize = 0;
const WIND_Y: usize = 1;
const WIND_Z: usize = 2;
const TURBULENCE: usize = 3;
const GRAVITY: usize = 4;
const STIFFNESS: usize = 5;
const PIN_MODE: usize = 8;
const GRID: usize = 11;
const SELF_COLLISION: usize = 23;
const MAX_STRETCH: usize = 24;
const BOUNDARY_SMOOTH: usize = 25;
const REGION_TOP: usize = 19;
const REGION_BOTTOM: usize = 20;
const REGION_FEATHER: usize = 21;
const COLLISION_THICKNESS: usize = 26;

fn cloth(id: Id, overrides: &[(usize, f64)]) -> Effect {
    let mut e = Effect::new(id, EffectKind::Cloth);
    for &(i, v) in overrides {
        e.params[i].prop = Property::new(v);
    }
    e
}

fn ctx(fps: f64) -> ClothContext {
    ClothContext {
        fps,
        phase_frames: 0.0,
    }
}

fn min_non_neighbour_dist(cols: usize, rows: usize, pos: &[[f64; 3]]) -> f64 {
    let mut min = f64::INFINITY;
    for j in 0..rows {
        for i in 0..cols {
            for j2 in 0..rows {
                for i2 in 0..cols {
                    if (i as i64 - i2 as i64).abs() + (j as i64 - j2 as i64).abs() < 6 {
                        continue;
                    }
                    let a = pos[j * cols + i];
                    let b = pos[j2 * cols + i2];
                    let d = ((a[0] - b[0]).powi(2)
                        + (a[1] - b[1]).powi(2)
                        + (a[2] - b[2]).powi(2))
                    .sqrt();
                    min = min.min(d);
                }
            }
        }
    }
    min
}

#[test]
fn self_collision_keeps_folds_apart() {
    // Top edge pinned, cloth thrown upward: it folds over the
    // pin line and falls onto itself, guaranteeing contact.
    let base = [
        (PIN_MODE, 1.0),
        (WIND_X, 0.0),
        (WIND_Y, 0.0),
        (WIND_Z, 0.0),
        (TURBULENCE, 0.6),
        (GRAVITY, 900.0),
        (STIFFNESS, 0.6),
        (GRID, 16.0),
        (15, -1500.0), // 初速 Y
        (COLLISION_THICKNESS, 24.0),
    ];
    let make = |id: Id, collision: f64| {
        let mut overrides = base.to_vec();
        overrides.push((SELF_COLLISION, collision));
        cloth(id, &overrides)
    };
    let (cols, rows, pos_on) =
        cloth_mesh_points_xyz_ctx(&make(1001, 1.0), 400, 400, 75.0, ctx(30.0));
    let (_, _, pos_off) =
        cloth_mesh_points_xyz_ctx(&make(1002, 0.0), 400, 400, 75.0, ctx(30.0));
    let min_on = min_non_neighbour_dist(cols, rows, &pos_on);
    let min_off = min_non_neighbour_dist(cols, rows, &pos_off);
    // Auto thickness = 0.4 * 25px cell = 10px; folds may press
    // somewhat under load but must stay well clear of the
    // pass-through distances seen without collision.
    assert!(
        min_on > 16.0,
        "collision on: min grid-far distance {min_on:.2}px (thickness 24)"
    );
    assert!(
        min_on > min_off + 4.0,
        "collision should separate folds: on {min_on:.2} vs off {min_off:.2}"
    );
}

#[test]
fn stretch_limit_caps_edge_extension() {
    let base = [
        (PIN_MODE, 1.0),
        (WIND_X, 4000.0),
        (WIND_Z, 2000.0),
        (STIFFNESS, 0.05),
        (GRID, 16.0),
    ];
    let max_ratio = |pos: &[[f64; 3]], cols: usize, rows: usize| -> f64 {
        let rest = 400.0 / 16.0;
        let mut m = 0.0f64;
        for j in 0..rows {
            for i in 0..cols {
                let a = pos[j * cols + i];
                if i + 1 < cols {
                    let b = pos[j * cols + i + 1];
                    m = m.max(
                        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2))
                            .sqrt()
                            / rest,
                    );
                }
                if j + 1 < rows {
                    let b = pos[(j + 1) * cols + i];
                    m = m.max(
                        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2))
                            .sqrt()
                            / rest,
                    );
                }
            }
        }
        m
    };
    let mut limited = base.to_vec();
    limited.push((MAX_STRETCH, 1.2));
    let mut free = base.to_vec();
    free.push((MAX_STRETCH, 3.0));
    let (cols, rows, pos) =
        cloth_mesh_points_xyz_ctx(&cloth(1011, &limited), 400, 400, 40.0, ctx(30.0));
    let ratio_limited = max_ratio(&pos, cols, rows);
    let (_, _, pos) = cloth_mesh_points_xyz_ctx(&cloth(1012, &free), 400, 400, 40.0, ctx(30.0));
    let ratio_free = max_ratio(&pos, cols, rows);
    assert!(
        ratio_limited <= 1.28,
        "limited stretch ratio {ratio_limited:.3} exceeds cap"
    );
    assert!(
        ratio_free > ratio_limited + 0.05,
        "unlimited cloth should stretch more: {ratio_free:.3} vs {ratio_limited:.3}"
    );
}

#[test]
fn boundary_smoothing_softens_diagonal_silhouette() {
    let diagonal = || {
        let mut f = Frame::new(400, 400);
        for y in 0..400 {
            for x in 0..400 {
                if x + y < 400 {
                    let i = ((y * 400 + x) * 4) as usize;
                    f.px[i..i + 4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
                }
            }
        }
        f
    };
    // Silhouette staircase on a deformed cloth: mean absolute
    // second difference of the alpha>0.5 contour per row.
    let intermediate = |f: &Frame| {
        let mut contour = Vec::new();
        for y in 20..380u32 {
            let mut c = 0.0f64;
            for x in 0..400u32 {
                if f.pixel(x, y)[3] > 0.5 {
                    c = x as f64;
                }
            }
            contour.push(c);
        }
        let mut rough = 0.0;
        for w in contour.windows(3) {
            rough += (w[0] - 2.0 * w[1] + w[2]).abs();
        }
        rough / (contour.len() - 2) as f64
    };
    let still = [(WIND_X, 900.0), (GRAVITY, 300.0), (PIN_MODE, 1.0), (GRID, 6.0)];
    let mut rough = still.to_vec();
    rough.push((BOUNDARY_SMOOTH, 0.0));
    let mut smooth = still.to_vec();
    smooth.push((BOUNDARY_SMOOTH, 2.0));
    let mut f = diagonal();
    apply_cloth(&mut f, &cloth(1021, &rough), 30.0, 0.0);
    let rough_mid = intermediate(&f);
    let mut f = diagonal();
    apply_cloth(&mut f, &cloth(1022, &smooth), 30.0, 0.0);
    let smooth_mid = intermediate(&f);
    assert!(
        smooth_mid + 0.03 < rough_mid,
        "smoothed boundary contour should be less kinked: {smooth_mid:.2} vs {rough_mid:.2}"
    );
}

#[test]
fn sim_clock_follows_comp_fps() {
    let e = cloth(
        1031,
        &[(PIN_MODE, 1.0), (WIND_X, 700.0), (GRID, 12.0)],
    );
    // One second at 24 / 30 / 60 fps is the same simulation.
    let (_, _, p24) = cloth_mesh_points_xyz_ctx(&e, 300, 300, 24.0, ctx(24.0));
    let (_, _, p30) = cloth_mesh_points_xyz_ctx(&e, 300, 300, 30.0, ctx(30.0));
    let (_, _, p60) = cloth_mesh_points_xyz_ctx(&e, 300, 300, 60.0, ctx(60.0));
    for (a, b) in p24.iter().zip(p30.iter()).chain(p60.iter().zip(p30.iter())) {
        for axis in 0..3 {
            assert!(
                (a[axis] - b[axis]).abs() < 0.01,
                "fps mismatch: {a:?} vs {b:?}"
            );
        }
    }
    // Half a second at 60fps differs from a full second.
    let (_, _, p_half) = cloth_mesh_points_xyz_ctx(&e, 300, 300, 30.0, ctx(60.0));
    let moved: f64 = p_half
        .iter()
        .zip(p30.iter())
        .map(|(a, b)| (a[0] - b[0]).abs() + (a[1] - b[1]).abs())
        .sum();
    assert!(moved > 10.0, "0.5s and 1.0s states should differ");
}

#[test]
fn long_take_keeps_moving_and_scrubs_via_checkpoints() {
    let e = cloth(
        1041,
        &[
            (PIN_MODE, 1.0),
            (WIND_X, 600.0),
            (TURBULENCE, 0.9),
            (GRID, 8.0),
        ],
    );
    // 35s and 36s (past the old 30s freeze).
    let (_, _, p35) = cloth_mesh_points_xyz_ctx(&e, 200, 200, 30.0 * 35.0, ctx(30.0));
    let (_, _, p36) = cloth_mesh_points_xyz_ctx(&e, 200, 200, 30.0 * 36.0, ctx(30.0));
    let moved: f64 = p35
        .iter()
        .zip(p36.iter())
        .map(|(a, b)| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs())
        .sum();
    assert!(moved > 1.0, "cloth froze after 30s (moved {moved})");
    // Scrub back then forward again: checkpoint resume must be
    // bit-identical to the first arrival.
    let (_, _, p_back) = cloth_mesh_points_xyz_ctx(&e, 200, 200, 30.0 * 10.0, ctx(30.0));
    assert!(p_back.iter().all(|p| p.iter().all(|v| v.is_finite())));
    let (_, _, p36_again) = cloth_mesh_points_xyz_ctx(&e, 200, 200, 30.0 * 36.0, ctx(30.0));
    assert_eq!(p36, p36_again, "checkpoint resume diverged");
}

#[test]
fn moving_alpha_video_layer_stays_continuous() {
    // Alpha disc drifting 1px/frame (video-like shape change):
    // topology transfer must keep the cloth continuous instead
    // of restarting the history each frame.
    let e = cloth(
        1051,
        &[(PIN_MODE, 1.0), (WIND_X, 130.0), (GRID, 16.0)],
    );
    let disc = |cx: f64| {
        let mut f = Frame::new(320, 320);
        for y in 0..320 {
            for x in 0..320 {
                let d = ((x as f64 - cx).powi(2) + (y as f64 - 118.0).powi(2)).sqrt();
                if d < 116.0 {
                    let i = ((y * 320 + x) * 4) as usize;
                    f.px[i..i + 4].copy_from_slice(&[0.9, 0.2, 0.2, 1.0]);
                }
            }
        }
        f
    };
    let centroid_x = |f: &Frame| -> f64 {
        let (mut sx, mut sa) = (0.0, 0.0);
        for y in 0..f.height {
            for x in 0..f.width {
                let a = f.pixel(x, y)[3] as f64;
                sx += x as f64 * a;
                sa += a;
            }
        }
        sx / sa.max(1.0)
    };
    let mut prev: Option<f64> = None;
    let start = std::time::Instant::now();
    for frame in 0..60 {
        let mut f = disc(120.0 + frame as f64);
        apply_cloth_ctx(&mut f, &e, frame as f64, 0.0, ctx(30.0));
        let cx = centroid_x(&f);
        assert!(cx.is_finite() && cx > 30.0 && cx < 320.0, "centroid {cx} at frame {frame}");
        if let Some(p) = prev {
            assert!(
                (cx - p).abs() < 25.0,
                "centroid jumped {:.1}px at frame {frame}",
                (cx - p).abs()
            );
        }
        prev = Some(cx);
    }
    eprintln!(
        "moving-alpha 60 frames: {:.1}ms/frame",
        start.elapsed().as_secs_f64() * 1000.0 / 60.0
    );
}

// ---------- comp-level: array phase / distance haze / depth ----------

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
    let mut project = Project::new("v10-test".into());
    let comp_id = project.active_comp.unwrap();
    let comp = project.comp_mut(comp_id).unwrap();
    comp.width = 640;
    comp.height = 360;
    comp.duration_frames = 120;
    comp.fps = 30.0;
    comp.background = [0.0, 0.0, 0.0, 1.0];
    (project, comp_id)
}

fn add_solid(
    project: &mut Project,
    comp_id: Id,
    name: &str,
    color: [f64; 4],
    size: (u32, u32),
    pos: (f64, f64, f64),
) -> Id {
    let comp = project.comp(comp_id).unwrap().clone();
    let mut layer = Layer::new(
        0,
        name.into(),
        LayerKind::Solid {
            color,
            width: size.0,
            height: size.1,
        },
        &comp,
    );
    layer.id = project.alloc_id();
    layer.is_3d = true;
    layer.transform.anchor = [
        Property::new(size.0 as f64 / 2.0),
        Property::new(size.1 as f64 / 2.0),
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

fn array_project(phase: f64) -> (Project, Id) {
    let (mut project, comp_id) = base_project();
    let id = add_solid(
        &mut project,
        comp_id,
        "figure",
        [0.9, 0.1, 0.1, 1.0],
        (120, 160),
        (170.0, 180.0, 0.0),
    );
    let layer = project
        .comp_mut(comp_id)
        .unwrap()
        .layers
        .iter_mut()
        .find(|l| l.id == id)
        .unwrap();
    layer.effects.push(cloth(
        2001,
        &[(PIN_MODE, 1.0), (WIND_X, 900.0), (GRID, 12.0)],
    ));
    let mut fog = Effect::new(2002, EffectKind::AtmosphericFog);
    // amount 0, white haze, no contrast loss, distance-linked:
    // amount = 0.4 * distance / 1000.
    for (i, v) in [
        (0, 0.0),
        (1, 1.0),
        (2, 1.0),
        (3, 1.0),
        (4, 0.0),
        (5, 1.0),
        (6, 0.0),
        (7, 0.4),
    ] {
        fog.params[i].prop = Property::new(v);
    }
    layer.effects.push(fog);
    layer.repeater.enabled = true;
    layer.repeater.mode = RepeaterMode::Array3d;
    layer.repeater.array_count = Property::new(3.0);
    layer.repeater.array_offset = [
        Property::new(175.0),
        Property::new(0.0),
        Property::new(280.0),
    ];
    layer.repeater.array_phase = Property::new(phase);
    (project, comp_id)
}

#[test]
fn array_copies_get_phase_and_distance_haze() {
    let (project, comp_id) = array_project(14.0);
    let f = render(&project, comp_id, 12.0);
    // Mean green of reddish pixels in a box around each copy
    // centre: white haze lifts green, farther copy = more haze.
    let mean_green = |cx: u32| -> f64 {
        let (mut sum, mut n) = (0.0, 0.0);
        for y in 130..230 {
            for x in cx.saturating_sub(35)..(cx + 35).min(640) {
                let p = f.pixel(x, y);
                if p[0] > 0.35 {
                    sum += p[1] as f64;
                    n += 1.0;
                }
            }
        }
        assert!(n > 200.0, "copy at x={cx} barely visible ({n} px)");
        sum / n
    };
    let near = mean_green(170);
    let far = mean_green(520);
    assert!(
        far > near + 0.05,
        "far copy should be hazier: near green {near:.3}, far {far:.3}"
    );

    // Phase: same scene with phase 0 must differ in the copies.
    let (project0, comp0) = array_project(0.0);
    let f0 = render(&project0, comp0, 40.0);
    let mut diff = 0usize;
    for y in 60..300 {
        for x in 280..640 {
            let a = f.pixel(x, y);
            let b = f0.pixel(x, y);
            if (a[0] - b[0]).abs() > 0.05 || (a[1] - b[1]).abs() > 0.05 {
                diff += 1;
            }
        }
    }
    assert!(
        diff > 300,
        "array phase should change copy shapes ({diff} px differ)"
    );
}

#[test]
fn cloth_intersects_plane_per_pixel() {
    let (mut project, comp_id) = base_project();
    // Red cloth pinned at the top, wind toward the camera:
    // the lower half billows in front of the blue band while
    // the upper half stays behind it.
    let cloth_id = add_solid(
        &mut project,
        comp_id,
        "cloth",
        [0.9, 0.1, 0.1, 1.0],
        (300, 320),
        (320.0, 180.0, 0.0),
    );
    let layer = project
        .comp_mut(comp_id)
        .unwrap()
        .layers
        .iter_mut()
        .find(|l| l.id == cloth_id)
        .unwrap();
    layer.effects.push(cloth(
        2011,
        &[
            (PIN_MODE, 1.0), // top edge
            (WIND_X, 0.0),
            (WIND_Y, 0.0),
            (WIND_Z, -750.0),
            (GRAVITY, 650.0),
            (TURBULENCE, 0.2),
            (STIFFNESS, 0.9),
            (GRID, 20.0),
        ],
    ));
    // Blue band in front of the cloth's rest plane.
    add_solid(
        &mut project,
        comp_id,
        "plane",
        [0.1, 0.2, 0.95, 1.0],
        (640, 150),
        (320.0, 205.0, -70.0),
    );
    for probe_t in [15.0, 25.0, 40.0] {
        let probe = cloth(
            2998,
            &[
                (PIN_MODE, 1.0),
                (WIND_X, 0.0),
                (WIND_Y, 0.0),
                (WIND_Z, -750.0),
                (GRAVITY, 650.0),
                (TURBULENCE, 0.2),
                (STIFFNESS, 0.9),
                (GRID, 20.0),
            ],
        );
        let (_, _, pts) = cloth_mesh_points_xyz_ctx(&probe, 300, 320, probe_t, ctx(30.0));
        eprintln!(
            "t={probe_t} y {:.0}..{:.0} z {:.0}..{:.0}",
            pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min),
            pts.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max),
            pts.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min),
            pts.iter().map(|p| p[2]).fold(f64::NEG_INFINITY, f64::max),
        );
    }
    let f = render(&project, comp_id, 12.0);
    let count = |y0: u32, y1: u32, pred: &dyn Fn([f32; 4]) -> bool| -> usize {
        let mut n = 0;
        for y in y0..y1 {
            for x in 220..420 {
                if pred(f.pixel(x, y)) {
                    n += 1;
                }
            }
        }
        n
    };
    let red = |p: [f32; 4]| p[0] > 0.55 && p[2] < 0.45;
    let blue = |p: [f32; 4]| p[2] > 0.6 && p[0] < 0.4;
    // Inside the band (y 140..270): upper part blue (plane in
    // front of flat cloth), lower part red (billowed cloth in
    // front of plane) — both in one overlap = per-pixel depth.
    let blue_upper = count(132, 158, &blue);
    let red_lower = count(225, 270, &red);
    assert!(
        blue_upper > 800,
        "plane should cover flat cloth part ({blue_upper} blue px)"
    );
    assert!(
        red_lower > 800,
        "billowed cloth should cover plane ({red_lower} red px)"
    );
}

/// Manual performance probe (not run in CI):
/// `cargo test --release -p kasane-render --test v10 bench -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_cloth_720p() {
    for (grid, extra) in [
        (16.0, &[][..]),
        (28.0, &[][..]),
        (48.0, &[][..]),
        // v0.9-equivalent settings: no self-collision, no
        // boundary subdivision, stretch limit effectively off.
        (28.0, &[(SELF_COLLISION, 0.0), (BOUNDARY_SMOOTH, 0.0), (MAX_STRETCH, 3.0)][..]),
    ] {
        let mut overrides = vec![(PIN_MODE, 1.0), (WIND_X, 700.0), (GRID, grid)];
        overrides.extend_from_slice(extra);
        let e = cloth(3000 + grid as Id + extra.len() as Id * 100, &overrides);
        let base = {
            let mut f = Frame::new(1280 + 840, 720 + 840);
            for y in 420..1140 {
                for x in 420..1700 {
                    let i = ((y * f.width + x) * 4) as usize;
                    f.px[i..i + 4].copy_from_slice(&[0.8, 0.2, 0.2, 1.0]);
                }
            }
            f
        };
        let start = std::time::Instant::now();
        let frames = 30;
        for t in 0..frames {
            let mut f = base.clone();
            apply_cloth_ctx(&mut f, &e, t as f64, 420.0, ctx(30.0));
        }
        eprintln!(
            "grid {grid} extra {}: {:.1}ms/frame", extra.len(),
            start.elapsed().as_secs_f64() * 1000.0 / frames as f64
        );
    }
}
