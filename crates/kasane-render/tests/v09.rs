//! v0.9 cloth simulation: model registration, constraint / pin /
//! wind behaviour via `cloth_mesh_points`, determinism of
//! `apply_cloth` across scrubbing, keyframed wind, alpha shape.
//! Times are layer-local frames (30 fps reference).

use kasane_core::*;
use kasane_render::cloth::{apply_cloth, cloth_mesh_points};
use kasane_render::effects::{apply_effect, is_neutral};
use kasane_render::Frame;

// Parameter indices (see EffectKind::Cloth::param_defs).
const WIND_X: usize = 0;
const TURBULENCE: usize = 3;
const GRAVITY: usize = 4;
const PIN_MODE: usize = 8;
const PIN_RELEASE: usize = 9;
const START: usize = 10;
const GRID: usize = 11;
const REGION_TOP: usize = 19;
const REGION_BOTTOM: usize = 20;
const REGION_FEATHER: usize = 21;

/// Cloth effect with static parameter overrides. Each test uses a
/// distinct id so the thread-local sim cache never shares state
/// between tests.
fn cloth(id: Id, overrides: &[(usize, f64)]) -> Effect {
    let mut e = Effect::new(id, EffectKind::Cloth);
    for &(i, v) in overrides {
        e.params[i].prop = Property::new(v);
    }
    e
}

fn mean_x(pts: &[(f64, f64)]) -> f64 {
    pts.iter().map(|p| p.0).sum::<f64>() / pts.len() as f64
}

fn mean_y(pts: &[(f64, f64)]) -> f64 {
    pts.iter().map(|p| p.1).sum::<f64>() / pts.len() as f64
}

#[test]
fn cloth_registered_with_fixed_params() {
    assert_eq!(EffectKind::ALL.len(), 30);
    assert!(EffectKind::ALL.contains(&EffectKind::Cloth));
    assert_eq!(EffectKind::Cloth.label(), "布シミュレーション");
    assert_eq!(EffectKind::Cloth.category(), "ディストーション");
    let defs = EffectKind::Cloth.param_defs();
    assert_eq!(defs.len(), 27);
    // Index order is an API contract with the GUI / demo.
    let expected: [(&str, f64, f64, f64); 27] = [
        ("風 X", 500.0, -4000.0, 4000.0),
        ("風 Y", 0.0, -4000.0, 4000.0),
        ("風 Z", 0.0, -4000.0, 4000.0),
        ("乱流", 0.7, 0.0, 3.0),
        ("重力", 600.0, -4000.0, 4000.0),
        ("硬さ", 0.85, 0.0, 1.0),
        ("減衰", 0.02, 0.0, 0.5),
        ("質量", 1.0, 0.1, 10.0),
        ("ピン留め", 0.0, 0.0, 5.0),
        ("ピン解除フレーム", -1.0, -1.0, 3600.0),
        ("開始フレーム", 0.0, -300.0, 3600.0),
        ("グリッド", 28.0, 4.0, 64.0),
        ("シード", 1.0, 0.0, 999.0),
        ("陰影", 0.65, 0.0, 1.0),
        ("初速 X", 0.0, -2000.0, 2000.0),
        ("初速 Y", 0.0, -2000.0, 2000.0),
        ("初速 Z", 0.0, -2000.0, 2000.0),
        ("余白", 420.0, 0.0, 2048.0),
        ("うねり", 1.0, 0.0, 4.0),
        ("適用範囲 上", 0.0, 0.0, 1.0),
        ("適用範囲 下", 1.0, 0.0, 1.0),
        ("範囲ぼかし", 0.15, 0.0, 0.5),
        ("範囲モード", 0.0, 0.0, 1.0),
        ("自己衝突", 1.0, 0.0, 1.0),
        ("最大伸び", 1.35, 1.0, 3.0),
        ("境界滑らかさ", 1.0, 0.0, 2.0),
        ("衝突厚み", 0.0, 0.0, 100.0),
    ];
    for (def, exp) in defs.iter().zip(expected.iter()) {
        assert_eq!(def, exp);
    }
    let e = Effect::new(1, EffectKind::Cloth);
    assert_eq!(e.params.len(), 27);
    assert!(e.cloth_pins.is_empty());
}

#[test]
fn cloth_pins_json_compat() {
    // Older project files have no cloth_pins field at all.
    let old: Effect =
        serde_json::from_str(r#"{"id":7,"kind":"Cloth","enabled":true,"params":[]}"#).unwrap();
    assert!(old.cloth_pins.is_empty());
    // Pins round-trip.
    let mut e = Effect::new(8, EffectKind::Cloth);
    e.cloth_pins = vec![[0.25, 0.5], [1.0, 0.0]];
    let text = serde_json::to_string(&e).unwrap();
    let back: Effect = serde_json::from_str(&text).unwrap();
    assert_eq!(back.cloth_pins, e.cloth_pins);
    assert_eq!(back.params.len(), 27);
}

#[test]
fn cloth_neutral_rules() {
    // Before / at the start frame: neutral even with forces.
    let e = cloth(101, &[(START, 30.0)]);
    assert!(is_neutral(&e, 0.0));
    assert!(is_neutral(&e, 30.0));
    assert!(!is_neutral(&e, 31.0)); // default wind + gravity
                                    // No wind, no gravity, no initial velocity: neutral.
    let e = cloth(102, &[(WIND_X, 0.0), (GRAVITY, 0.0)]);
    assert!(is_neutral(&e, 90.0));
    // Gravity alone is enough to move it.
    let e = cloth(103, &[(WIND_X, 0.0)]);
    assert!(!is_neutral(&e, 90.0));
}

#[test]
fn top_pin_gravity_does_not_stretch() {
    // Pinned top edge, gravity only: after 2 s the bottom edge
    // hangs at (nearly) its rest length, not stretched out.
    let e = cloth(
        201,
        &[
            (WIND_X, 0.0),
            (TURBULENCE, 0.0),
            (GRAVITY, 600.0),
            (PIN_MODE, 1.0),
        ],
    );
    let (cols, rows, pts) = cloth_mesh_points(&e, 320, 240, 60.0);
    assert_eq!(cols, 29); // グリッド 28 + 1
    assert_eq!(rows, 22); // round(28 * 240/320) = 21 cells + 1
    let bottom: Vec<(f64, f64)> = pts[(rows - 1) * cols..].to_vec();
    let rest_bottom = 239.0;
    assert!(
        mean_y(&bottom) > rest_bottom * 0.92 && mean_y(&bottom) < rest_bottom * 1.08,
        "bottom y {} vs rest {rest_bottom}",
        mean_y(&bottom)
    );
    // Top row is pinned exactly at rest.
    for (i, p) in pts[..cols].iter().enumerate() {
        assert_eq!(p.1, 0.0);
        assert_eq!(p.0, i as f64 / 28.0 * 319.0);
    }
}

#[test]
fn unpinned_wind_moves_whole_cloth() {
    let e = cloth(
        202,
        &[
            (WIND_X, 800.0),
            (TURBULENCE, 0.0),
            (GRAVITY, 0.0),
            (PIN_MODE, 0.0),
        ],
    );
    let (_, _, rest) = cloth_mesh_points(&e, 320, 240, 0.0);
    let (_, _, pts) = cloth_mesh_points(&e, 320, 240, 30.0); // 1 s
    let shift = mean_x(&pts) - mean_x(&rest);
    assert!(shift > 200.0, "mean x shift {shift}");
    // The cloth keeps its shape while translating (no explosion).
    let width = pts.iter().map(|p| p.0).fold(f64::MIN, f64::max)
        - pts.iter().map(|p| p.0).fold(f64::MAX, f64::min);
    assert!((width - 319.0).abs() < 32.0, "width {width}");
}

#[test]
fn free_pin_particle_is_immobile() {
    let mut e = cloth(203, &[(PIN_MODE, 0.0), (GRID, 10.0)]);
    e.cloth_pins = vec![[0.5, 0.0]]; // top-centre particle
    let (cols, _rows, pts) = cloth_mesh_points(&e, 200, 200, 90.0);
    assert_eq!(cols, 11);
    let pin = pts[5]; // row 0, column 5 = centre
    assert_eq!(pin, (99.5, 0.0));
    // ...while the unpinned corners have blown away from rest.
    assert!(pts[0].1 > 5.0 || (pts[0].0 - 0.0).abs() > 5.0);
}

#[test]
fn pin_release_lets_cloth_fall() {
    let base = [
        (WIND_X, 0.0),
        (TURBULENCE, 0.0),
        (GRAVITY, 600.0),
        (PIN_MODE, 1.0),
    ];
    // Held forever: mean y stays at rest height.
    let held = cloth(204, &base);
    let (_, _, pts) = cloth_mesh_points(&held, 320, 240, 90.0);
    let held_y = mean_y(&pts);
    assert!((held_y - 119.5).abs() < 12.0, "held mean y {held_y}");
    // Released at frame 30: by frame 90 (2 s of falling) the whole
    // cloth is well below where it started.
    let mut over = base.to_vec();
    over.push((PIN_RELEASE, 30.0));
    let released = cloth(205, &over);
    let (_, _, pts) = cloth_mesh_points(&released, 320, 240, 90.0);
    let fallen_y = mean_y(&pts);
    assert!(
        fallen_y > held_y + 150.0,
        "fallen mean y {fallen_y} vs held {held_y}"
    );
}

#[test]
fn keyframed_wind_accelerates_later() {
    // Wind ramps 0 -> 2400 between frames 30 and 90; displacement
    // per 30-frame interval must grow (history-aware stepping).
    let mut e = cloth(206, &[(TURBULENCE, 0.0), (GRAVITY, 0.0), (PIN_MODE, 0.0)]);
    e.params[WIND_X].prop = Property::animated(&[(0.0, 0.0), (30.0, 0.0), (90.0, 2400.0)]);
    let x = |t: f64| mean_x(&cloth_mesh_points(&e, 320, 240, t).2);
    let (x0, x30, x60, x90) = (x(0.0), x(30.0), x(60.0), x(90.0));
    assert!((x30 - x0).abs() < 1.0, "no wind yet: {x0} -> {x30}");
    assert!(x60 - x30 > 20.0, "wind picking up: {x30} -> {x60}");
    assert!(
        x90 - x60 > (x60 - x30) * 1.5,
        "accelerating: {} then {}",
        x60 - x30,
        x90 - x60
    );
}

#[test]
fn apply_cloth_deterministic_across_scrubbing() {
    let e = cloth(207, &[(PIN_MODE, 2.0)]); // left edge pinned, default wind
    let render = |t: f64| {
        let mut f = Frame::filled(320, 240, [0.8, 0.3, 0.2, 1.0]);
        apply_cloth(&mut f, &e, t, 0.0);
        f.px
    };
    let first = render(60.0); // t = 2 s, from scratch
    let _mid = render(30.0); // scrub back to 1 s
    let again = render(60.0); // forward again (incremental path)
    assert_eq!(first, again);
    // And it actually moved: not the flat source.
    let flat = Frame::filled(320, 240, [0.8, 0.3, 0.2, 1.0]).px;
    assert_ne!(first, flat);
    // Some cloth pixels survive inside the frame.
    let opaque = first.chunks_exact(4).filter(|p| p[3] > 0.5).count();
    assert!(opaque > 10_000, "opaque px {opaque}");
}

#[test]
fn alpha_shape_circle_stays_round() {
    // Circular alpha in a square layer, padded: after simulating,
    // the layer-rect corners must still be transparent (the cloth
    // follows the alpha shape, not the rectangle).
    let pad = 80.0;
    let size = 240 + 160;
    let mut src = Frame::new(size, size);
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f64 - 200.0, y as f64 - 200.0);
            if dx * dx + dy * dy < 90.0 * 90.0 {
                src.set_pixel(x, y, [0.2, 0.6, 0.9, 1.0]);
            }
        }
    }
    // Pin the top of the disc itself (the layer's top row is
    // transparent here, so an edge pin would hold nothing).
    let mut e = cloth(208, &[(PIN_MODE, 0.0), (GRID, 24.0)]);
    e.cloth_pins = vec![[0.5, 0.125]];
    let mut f = src.clone();
    apply_cloth(&mut f, &e, 45.0, pad);
    // Layer rect is 80..320 on both axes; its corners are far
    // outside the circle and must stay transparent.
    for (x, y) in [(85, 85), (315, 85), (85, 315), (315, 315)] {
        assert_eq!(f.pixel(x, y)[3], 0.0, "corner ({x},{y}) filled");
    }
    // The disc itself is still drawn (most of its area survives).
    let total_alpha: f32 = f.px.chunks_exact(4).map(|p| p[3]).sum();
    assert!(total_alpha > 8_000.0, "total alpha {total_alpha}");
}

#[test]
fn cloth_spills_into_pad() {
    // Unpinned cloth blown +x must draw into the pad region
    // beyond the original layer rect.
    let e = cloth(
        209,
        &[
            (WIND_X, 900.0),
            (TURBULENCE, 0.0),
            (GRAVITY, 0.0),
            (PIN_MODE, 0.0),
        ],
    );
    let pad = 200.0;
    let mut f = Frame::new(200 + 400, 150 + 400);
    // Fill only the layer rect (200..400 x 200..350).
    for y in 200..350 {
        for x in 200..400 {
            f.set_pixel(x, y, [1.0, 1.0, 1.0, 1.0]);
        }
    }
    apply_cloth(&mut f, &e, 30.0, pad);
    // Right pad region (x >= 400) now contains cloth.
    let spill = (200..350)
        .flat_map(|y| (400..600).map(move |x| (x, y)))
        .filter(|&(x, y)| f.pixel(x, y)[3] > 0.5)
        .count();
    assert!(spill > 1_000, "spill px {spill}");
}

/// Mean displacement from rest of one particle row.
fn row_disp(pts: &[(f64, f64)], cols: usize, rows: usize, j: usize, w: f64, h: f64) -> f64 {
    pts[j * cols..(j + 1) * cols]
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let rx = i as f64 / (cols - 1) as f64 * (w - 1.0);
            let ry = j as f64 / (rows - 1) as f64 * (h - 1.0);
            ((p.0 - rx).powi(2) + (p.1 - ry).powi(2)).sqrt()
        })
        .sum::<f64>()
        / cols as f64
}

#[test]
fn region_hem_only_moves() {
    // 適用範囲 0.55..1.0: the body above stays exactly at rest,
    // the hem below flutters.
    let e = cloth(
        301,
        &[
            (REGION_TOP, 0.55),
            (REGION_BOTTOM, 1.0),
            (REGION_FEATHER, 0.15),
        ],
    );
    let (cols, rows, pts) = cloth_mesh_points(&e, 320, 480, 60.0);
    assert_eq!(row_disp(&pts, cols, rows, 0, 320.0, 480.0), 0.0);
    assert_eq!(row_disp(&pts, cols, rows, rows / 4, 320.0, 480.0), 0.0);
    assert_eq!(row_disp(&pts, cols, rows, rows / 2, 320.0, 480.0), 0.0);
    let hem = row_disp(&pts, cols, rows, rows - 1, 320.0, 480.0);
    assert!(hem > 20.0, "hem displacement {hem}");
    // Feather zone moves less than the fully-free hem (smooth
    // boundary, no crease).
    let feather = row_disp(&pts, cols, rows, rows * 3 / 5, 320.0, 480.0);
    assert!(feather < hem, "feather {feather} vs hem {hem}");
}

#[test]
fn region_hair_only_moves() {
    // 適用範囲 0..0.35: hair moves, everything below is fixed.
    let e = cloth(
        302,
        &[
            (WIND_X, 300.0),
            (GRAVITY, 200.0),
            (REGION_TOP, 0.0),
            (REGION_BOTTOM, 0.35),
            (REGION_FEATHER, 0.15),
        ],
    );
    let (cols, rows, pts) = cloth_mesh_points(&e, 320, 480, 60.0);
    let hair = row_disp(&pts, cols, rows, 0, 320.0, 480.0);
    assert!(hair > 10.0, "hair displacement {hair}");
    assert_eq!(row_disp(&pts, cols, rows, rows / 2, 320.0, 480.0), 0.0);
    assert_eq!(row_disp(&pts, cols, rows, rows - 1, 320.0, 480.0), 0.0);
}

#[test]
fn floating_undulation_moves_slowly_and_smoothly() {
    // Weak wind + turbulence, slow undulation, hem region: the
    // body is still, the hem sways continuously in small steps
    // (no jumps, no frozen cloth) over several seconds.
    let e = cloth(
        303,
        &[
            (WIND_X, 80.0),
            (TURBULENCE, 0.7),
            (GRAVITY, 120.0),
            (18, 0.15), // うねり
            (REGION_TOP, 0.55),
            (REGION_BOTTOM, 1.0),
            (REGION_FEATHER, 0.15),
        ],
    );
    let mut prev_bottom: Option<(f64, f64)> = None;
    let mut total_path = 0.0;
    for t in [30.0, 45.0, 60.0, 75.0, 90.0, 105.0] {
        let (cols, rows, pts) = cloth_mesh_points(&e, 320, 480, t);
        assert_eq!(row_disp(&pts, cols, rows, rows / 4, 320.0, 480.0), 0.0);
        let bottom = &pts[(rows - 1) * cols..];
        let mean = (mean_x(bottom), mean_y(bottom));
        if let Some(prev) = prev_bottom {
            let step = ((mean.0 - prev.0).powi(2) + (mean.1 - prev.1).powi(2)).sqrt();
            assert!(
                (0.3..25.0).contains(&step),
                "t={t}: hem step {step} px per 0.5 s (want slow, smooth, moving)"
            );
            total_path += step;
        }
        prev_bottom = Some(mean);
    }
    assert!(total_path > 15.0, "hem total path {total_path}");
}

#[test]
fn atmospheric_fog_moves_colour_toward_haze() {
    assert!(EffectKind::ALL.contains(&EffectKind::AtmosphericFog));
    assert_eq!(EffectKind::AtmosphericFog.label(), "大気遠近（霞み）");
    assert_eq!(EffectKind::AtmosphericFog.category(), "カラー補正");
    assert_eq!(EffectKind::AtmosphericFog.param_defs().len(), 8);

    let fog = [0.82f32, 0.83, 0.80];
    let dist = |p: [f32; 4]| {
        (0..3).map(|i| (p[i] - fog[i]).powi(2)).sum::<f32>().sqrt()
    };
    let mut f = Frame::filled(16, 16, [0.9, 0.1, 0.1, 1.0]);
    let before = dist(f.pixel(8, 8));
    let e = Effect::new(401, EffectKind::AtmosphericFog);
    assert!(!is_neutral(&e, 0.0));
    apply_effect(&mut f, &e, 0.0);
    let after = dist(f.pixel(8, 8));
    assert!(after < before * 0.8, "distance {before} -> {after}");
    assert_eq!(f.pixel(8, 8)[3], 1.0, "alpha untouched");
    // Zero amount is neutral and a no-op.
    let mut e0 = Effect::new(402, EffectKind::AtmosphericFog);
    e0.params[0].prop = Property::new(0.0);
    assert!(is_neutral(&e0, 0.0));
    let mut g = Frame::filled(4, 4, [0.9, 0.1, 0.1, 1.0]);
    apply_effect(&mut g, &e0, 0.0);
    assert_eq!(g.pixel(2, 2), [0.9, 0.1, 0.1, 1.0]);
}
