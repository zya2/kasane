//! Kasane（かさね）: After Effects-style 2.5D / motion graphics.
//! GUI-complete single exe; no console window on Windows.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod audio_player;
mod timeline;

use app::App;
use eframe::egui;
use std::path::PathBuf;

const JP_FONT_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\msgothic.ttc",
    r"C:\Windows\Fonts\meiryo.ttc",
    r"C:\Windows\Fonts\meiryob.ttc",
    r"C:\Windows\Fonts\YuGothM.ttc",
    r"C:\Windows\Fonts\YuGothR.ttc",
    r"C:\Windows\Fonts\NotoSansJP-VF.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
];

fn install_japanese_font(ctx: &egui::Context) {
    for path in JP_FONT_CANDIDATES {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let mut definitions = egui::FontDefinitions::default();
        definitions
            .font_data
            .insert("system_jp".to_owned(), egui::FontData::from_owned(bytes));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            definitions
                .families
                .entry(family)
                .or_default()
                .insert(0, "system_jp".to_owned());
        }
        ctx.set_fonts(definitions);
        return;
    }
}

fn apply_theme(ctx: &egui::Context) {
    // AE-style, anti-"AI default": flat stepped greys, square
    // corners (0-2px), 1px borders, every widget state defined,
    // small hierarchical type, no shadows/gradients/glow.
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(4.0, 3.0);
    style.spacing.button_padding = egui::vec2(6.0, 2.0);
    style.spacing.menu_margin = egui::Margin::same(3.0);
    style.spacing.indent = 14.0;
    style.spacing.scroll.bar_width = 10.0;
    style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(12.0));
    style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(11.5));
    style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(11.0));
    style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::proportional(13.0));
    style.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(11.0));
    let mut visuals = egui::Visuals::dark();
    // Stepped greys: panels darkest, controls one step up.
    visuals.panel_fill = egui::Color32::from_rgb(35, 35, 35);        // #232323
    visuals.window_fill = egui::Color32::from_rgb(42, 42, 42);       // #2a2a2a
    visuals.extreme_bg_color = egui::Color32::from_rgb(26, 26, 26);  // #1a1a1a inputs
    visuals.faint_bg_color = egui::Color32::from_rgb(40, 40, 40);
    visuals.code_bg_color = egui::Color32::from_rgb(26, 26, 26);
    visuals.hyperlink_color = egui::Color32::from_rgb(110, 170, 235);
    visuals.warn_fg_color = egui::Color32::from_rgb(235, 180, 80);
    visuals.error_fg_color = egui::Color32::from_rgb(240, 110, 110);
    // AE blue, used sparingly: selection + active panel only.
    visuals.selection.bg_fill = egui::Color32::from_rgb(38, 84, 150);
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(90, 150, 220));
    visuals.window_rounding = egui::Rounding::same(2.0);
    visuals.menu_rounding = egui::Rounding::same(2.0);
    visuals.window_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(18, 18, 18));
    visuals.window_shadow = egui::epaint::Shadow::NONE;
    visuals.popup_shadow = egui::epaint::Shadow::NONE;
    visuals.resize_corner_size = 8.0;
    let border = egui::Color32::from_rgb(22, 22, 22);
    let text = egui::Color32::from_rgb(216, 216, 216);
    // (bg, weak_bg, fg, stroke) per state — all states defined.
    let states = [
        (&mut visuals.widgets.noninteractive, (35, 35, 35), (35, 35, 35), (175, 175, 175)),
        (&mut visuals.widgets.inactive, (51, 51, 51), (45, 45, 45), (205, 205, 205)),
        (&mut visuals.widgets.hovered, (62, 62, 62), (54, 54, 54), (235, 235, 235)),
        (&mut visuals.widgets.active, (38, 84, 150), (38, 84, 150), (255, 255, 255)),
        (&mut visuals.widgets.open, (56, 56, 56), (48, 48, 48), (230, 230, 230)),
    ];
    for (widget, bg, weak, fg) in states {
        widget.bg_fill = egui::Color32::from_rgb(bg.0, bg.1, bg.2);
        widget.weak_bg_fill = egui::Color32::from_rgb(weak.0, weak.1, weak.2);
        widget.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(fg.0, fg.1, fg.2));
        widget.bg_stroke = egui::Stroke::new(1.0_f32, border);
        widget.rounding = egui::Rounding::same(2.0);
        widget.expansion = 0.0;
    }
    let _ = text;
    style.visuals = visuals;
    // Flat scrollbars / sliders, no glow.
    style.spacing.slider_width = 90.0;
    ctx.set_style(style);
}

/// Headless demo: generate the demo project, render stills and
/// export an MP4. Used for verification and first-run samples.
/// Usage: kasane --demo <output-dir>
fn run_demo(dir: PathBuf) -> Result<(), String> {
    run_demo_kind(dir, false)
}

fn run_demo_kind(dir: PathBuf, v03: bool) -> Result<(), String> {
    let (project, project_path) = if v03 {
        kasane_media::demo_v03::build_demo_v03(&dir).map_err(|e| e.to_string())?
    } else {
        kasane_media::demo::build_demo(&dir).map_err(|e| e.to_string())?
    };
    println!("demo project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let tools = kasane_media::find_tools().ok();
    let mut provider = kasane_media::MediaProvider::new(tools.clone());
    let stills: &[(&str, f64)] = if v03 {
        &[
            ("v03-extrude-wiggle-particles.png", 30.0),
            ("v03-chromakey-cornerpin.png", 90.0),
            ("v03-trim-radial-mesh.png", 150.0),
        ]
    } else {
        &[
            ("frame_start.png", 8.0),
            ("frame_mid.png", 45.0),
            ("frame_end.png", 84.0),
        ]
    };
    for (name, t) in stills.iter().copied() {
        let frame = kasane_render::render_frame(
            &project,
            comp_id,
            t,
            &mut provider,
            kasane_render::RenderOptions {
                scale: 1.0,
                motion_blur: None,
            },
        )
        .ok_or("render failed")?;
        let path = dir.join(name);
        kasane_media::provider::save_png(&frame, &path).map_err(|e| e.to_string())?;
        println!(
            "still: {} ({}x{})",
            path.display(),
            frame.width,
            frame.height
        );
    }
    if let Some(tools) = tools {
        let out = dir.join(if v03 { "demo-v03.mp4" } else { "demo.mp4" });
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        kasane_media::export_mp4(
            &tools,
            &project,
            comp_id,
            &mut provider,
            &out,
            &kasane_media::ExportSettings::default(),
            &cancel,
            &mut |done, total| {
                if done % 15 == 0 || done == total {
                    println!("export {done}/{total}");
                }
            },
        )
        .map_err(|e| e.to_string())?;
        println!("movie: {}", out.display());
    } else {
        println!("ffmpeg not found: skipped MP4 export");
    }
    Ok(())
}

/// Headless reproduction: build the target-video reproduction
/// project, render stills and export the full MP4.
/// Usage: kasane --repro <output-dir> <target-video.mp4> [--stills-only]
fn run_repro(dir: PathBuf, target: PathBuf, stills_only: bool) -> Result<(), String> {
    let started = std::time::Instant::now();
    let (project, project_path) =
        kasane_media::repro::build_repro(&dir, &target).map_err(|e| e.to_string())?;
    println!("repro project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let mut provider = kasane_media::MediaProvider::new(Some(tools.clone()));
    for (name, sec) in [
        ("still_01.png", 0.45), ("still_09.png", 4.8), ("still_13.png", 7.4),
        ("still_20.png", 13.3), ("still_28.png", 19.6), ("still_34.png", 23.5),
        ("still_43.png", 29.8), ("still_48.png", 33.3), ("still_50.png", 39.0),
    ] {
        let t0 = std::time::Instant::now();
        let frame = kasane_render::render_frame(
            &project,
            comp_id,
            sec * kasane_media::repro::FPS,
            &mut provider,
            kasane_render::RenderOptions { scale: 1.0, motion_blur: None },
        )
        .ok_or("render failed")?;
        let path = dir.join(name);
        kasane_media::provider::save_png(&frame, &path).map_err(|e| e.to_string())?;
        println!("still {name} ({sec}s) in {:.2}s", t0.elapsed().as_secs_f64());
    }
    if stills_only {
        println!("stills only; total {:.1}s", started.elapsed().as_secs_f64());
        return Ok(());
    }
    let out = dir.join("repro.mp4");
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let export_started = std::time::Instant::now();
    let workers: usize = std::env::var("KASANE_WORKERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    println!("export workers: {workers}");
    kasane_media::export_mp4_parallel(
        &tools,
        &project,
        comp_id,
        &out,
        &kasane_media::ExportSettings { crf: 19, preset: "superfast".into(), include_audio: true, encoder: Some("libx264".into()), ..Default::default() },
        workers,
        &cancel,
        &mut |done, total| {
            if done % 60 == 0 || done == total {
                println!(
                    "export {done}/{total} ({:.1}s elapsed)",
                    export_started.elapsed().as_secs_f64()
                );
            }
        },
    )
    .map_err(|e| e.to_string())?;
    println!(
        "movie: {} (export {:.1}s, total {:.1}s)",
        out.display(),
        export_started.elapsed().as_secs_f64(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

/// Headless v0.4 verification: build the demo, queue two deliver
/// presets (YouTube 1080p + vertical, loudnorm on) and run them.
/// Usage: kasane --demo-v04 <output-dir>
fn run_demo_v04(dir: PathBuf) -> Result<(), String> {
    let (project, project_path) =
        kasane_media::demo_v04::build_demo_v04(&dir).map_err(|e| e.to_string())?;
    println!("demo project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let encoders = kasane_media::deliver::list_encoders(&tools).map_err(|e| e.to_string())?;
    let available: Vec<&str> = kasane_media::deliver::ENCODER_PREFERENCE
        .iter()
        .copied()
        .filter(|e| encoders.contains(*e))
        .collect();
    println!("available H.264 encoders: {}", available.join(", "));
    println!(
        "auto pick: {}",
        kasane_media::deliver::pick_encoder(&encoders, None).unwrap_or_else(|| "none".into())
    );
    let jobs = vec![
        kasane_media::queue::ExportJob {
            project: project.clone(),
            comp_id,
            out_path: dir.join("demo-v04-1080p.mp4"),
            settings: kasane_media::ExportSettings::for_preset(
                kasane_media::DeliverPreset::Youtube1080, None, true),
            workers: 0,
        },
        kasane_media::queue::ExportJob {
            project: project.clone(),
            comp_id,
            out_path: dir.join("demo-v04-vertical.mp4"),
            settings: kasane_media::ExportSettings::for_preset(
                kasane_media::DeliverPreset::Vertical, None, true),
            workers: 0,
        },
    ];
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let outcomes = kasane_media::queue::run_export_queue(&tools, &jobs, &cancel, &mut |event| {
        if let kasane_media::QueueEvent::Finished { index, state } = event {
            println!("job {index}: {state:?}");
        }
    });
    for (job, outcome) in jobs.iter().zip(&outcomes) {
        let report = outcome.report.as_ref().ok_or("job failed")?;
        println!(
            "movie: {} (encoder: {}, retried_with_cpu: {})",
            job.out_path.display(), report.encoder, report.retried_with_cpu
        );
        match kasane_media::deliver::measure_loudness(&tools, &job.out_path) {
            Ok(l) => println!(
                "  loudness: {:.1} LUFS / {:.1} dBTP / LRA {:.1} LU",
                l.integrated_lufs, l.true_peak_dbtp, l.loudness_range_lu
            ),
            Err(e) => println!("  loudness measurement failed: {e}"),
        }
    }
    Ok(())
}

/// Headless v0.5 verification: build the demo, render stills,
/// export MP4 + GIF + alpha MOV + PNG sequence (frame range).
/// Usage: kasane --demo-v05 <output-dir>
fn run_demo_v05(dir: PathBuf) -> Result<(), String> {
    let (project, project_path) =
        kasane_media::demo_v05::build_demo_v05(&dir).map_err(|e| e.to_string())?;
    println!("demo project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let mut provider = kasane_media::MediaProvider::new(Some(tools.clone()));
    for (name, t) in [
        ("v05-gradient-flare.png", 45.0),
        ("v05-turbulent-posterize.png", 90.0),
        ("v05-material-shadow.png", 150.0),
    ] {
        let frame = kasane_render::render_frame(
            &project, comp_id, t, &mut provider,
            kasane_render::RenderOptions { scale: 1.0, motion_blur: None },
        ).ok_or("render failed")?;
        kasane_media::provider::save_png(&frame, &dir.join(name))
            .map_err(|e| e.to_string())?;
        println!("still {name}");
    }
    let settings = |format, frame_range| kasane_media::ExportSettings {
        format,
        frame_range,
        encoder: Some("libx264".into()),
        preset: "veryfast".into(),
        include_audio: false,
        ..Default::default()
    };
    let jobs = vec![
        kasane_media::queue::ExportJob {
            project: project.clone(), comp_id,
            out_path: dir.join("demo-v05.mp4"),
            settings: settings(kasane_media::ExportFormat::Mp4, None),
            workers: 0,
        },
        kasane_media::queue::ExportJob {
            project: project.clone(), comp_id,
            out_path: dir.join("demo-v05.gif"),
            settings: settings(kasane_media::ExportFormat::Gif, Some((0, 60))),
            workers: 0,
        },
        kasane_media::queue::ExportJob {
            project: project.clone(), comp_id,
            out_path: dir.join("demo-v05-alpha.mov"),
            settings: settings(kasane_media::ExportFormat::AlphaMov, Some((120, 150))),
            workers: 0,
        },
        kasane_media::queue::ExportJob {
            project: project.clone(), comp_id,
            out_path: dir.join("png-sequence"),
            settings: settings(kasane_media::ExportFormat::AlphaPngSequence, Some((40, 50))),
            workers: 0,
        },
    ];
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let outcomes = kasane_media::queue::run_export_queue(&tools, &jobs, &cancel, &mut |event| {
        if let kasane_media::QueueEvent::Finished { index, state } = event {
            println!("job {index}: {state:?}");
        }
    });
    for (job, outcome) in jobs.iter().zip(&outcomes) {
        if outcome.report.is_none() {
            return Err(format!("job failed: {}", job.out_path.display()));
        }
        println!("exported: {}", job.out_path.display());
    }
    Ok(())
}

/// Headless single-frame render (verification/benchmark):
/// kasane --render-frame <project.kasane> <frame> <out.png> [scale]
fn run_render_frame(path: PathBuf, frame: f64, out: PathBuf, scale: f64) -> Result<(), String> {
    let project = kasane_core::io::load_project(&path).map_err(|e| e.to_string())?;
    let comp_id = project
        .active_comp
        .or_else(|| project.compositions.first().map(|c| c.id))
        .ok_or("no composition")?;
    let tools = kasane_media::find_tools().ok();
    let mut provider = kasane_media::MediaProvider::new(tools);
    // Warm-up render (model/video caches), then timed render.
    let _ = kasane_render::render_frame(
        &project, comp_id, frame, &mut provider,
        kasane_render::RenderOptions { scale, motion_blur: None },
    );
    let started = std::time::Instant::now();
    let img = kasane_render::render_frame(
        &project, comp_id, frame, &mut provider,
        kasane_render::RenderOptions { scale, motion_blur: None },
    )
    .ok_or("render failed")?;
    println!(
        "rendered {}x{} frame {frame} scale {scale} in {:.0}ms",
        img.width,
        img.height,
        started.elapsed().as_secs_f64() * 1000.0
    );
    kasane_media::provider::save_png(&img, &out).map_err(|e| e.to_string())
}

/// Headless v0.6 verification: build the 3D-model demo
/// (generated GLB/OBJ + environment video), render stills with
/// per-frame timing, export the MP4.
/// Usage: kasane --demo-v06 <output-dir>
fn run_demo_v06(dir: PathBuf) -> Result<(), String> {
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let (project, project_path) =
        kasane_media::demo_v06::build_demo_v06(&dir, &tools).map_err(|e| e.to_string())?;
    println!("demo project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let mut provider = kasane_media::MediaProvider::new(Some(tools.clone()));
    for (name, t) in [
        ("v06-video-reflection.png", 30.0),
        ("v06-light-shadow.png", 90.0),
        ("v06-satin.png", 150.0),
    ] {
        let started = std::time::Instant::now();
        let frame = kasane_render::render_frame(
            &project, comp_id, t, &mut provider,
            kasane_render::RenderOptions { scale: 1.0, motion_blur: None },
        ).ok_or("render failed")?;
        kasane_media::provider::save_png(&frame, &dir.join(name))
            .map_err(|e| e.to_string())?;
        println!("still {name} in {:.0}ms", started.elapsed().as_secs_f64() * 1000.0);
    }
    let settings = kasane_media::ExportSettings {
        encoder: Some("libx264".into()),
        preset: "veryfast".into(),
        include_audio: false,
        ..Default::default()
    };
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = std::time::Instant::now();
    kasane_media::export::export_mp4_parallel(
        &tools, &project, comp_id, &dir.join("demo-v06.mp4"), &settings, 0, &cancel,
        &mut |done, total| {
            if done % 30 == 0 || done == total {
                println!("export {done}/{total}");
            }
        },
    ).map_err(|e| e.to_string())?;
    println!("exported demo-v06.mp4 in {:.1}s", started.elapsed().as_secs_f64());
    Ok(())
}

/// Headless v0.7 verification: build the 2.5D signboard demo
/// (generated artwork + van OBJ, Array3d poster row, camera
/// orbit), render stills, export the MP4.
/// Usage: kasane --demo-v07 <output-dir>
fn run_demo_v07(dir: PathBuf) -> Result<(), String> {
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let (project, project_path) =
        kasane_media::demo_v07::build_demo_v07(&dir, &tools).map_err(|e| e.to_string())?;
    println!("demo project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let mut provider = kasane_media::MediaProvider::new(Some(tools.clone()));
    for (name, t) in [
        ("v07-orbit-start.png", 0.0),
        ("v07-poster-array.png", 105.0),
        ("v07-orbit-end.png", 209.0),
    ] {
        let started = std::time::Instant::now();
        let frame = kasane_render::render_frame(
            &project, comp_id, t, &mut provider,
            kasane_render::RenderOptions { scale: 1.0, motion_blur: None },
        ).ok_or("render failed")?;
        kasane_media::provider::save_png(&frame, &dir.join(name))
            .map_err(|e| e.to_string())?;
        println!("still {name} in {:.0}ms", started.elapsed().as_secs_f64() * 1000.0);
    }
    let settings = kasane_media::ExportSettings {
        encoder: Some("libx264".into()),
        preset: "veryfast".into(),
        include_audio: false,
        ..Default::default()
    };
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = std::time::Instant::now();
    kasane_media::export::export_mp4_parallel(
        &tools, &project, comp_id, &dir.join("demo-v07.mp4"), &settings, 0, &cancel,
        &mut |done, total| {
            if done % 30 == 0 || done == total {
                println!("export {done}/{total}");
            }
        },
    ).map_err(|e| e.to_string())?;
    println!("exported demo-v07.mp4 in {:.1}s", started.elapsed().as_secs_f64());
    Ok(())
}


/// Headless v0.8 verification: plate-compositing demo (dune
/// freeze plate + man plate + green-screen woman plate with
/// chroma key, roto brush, interpolated mask, optical-flow
/// slow motion), stills + MP4.
/// Usage: kasane --demo-v08 <output-dir>
fn run_demo_v08(dir: PathBuf) -> Result<(), String> {
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let (project, project_path) =
        kasane_media::demo_v08::build_demo_v08(&dir, &tools).map_err(|e| e.to_string())?;
    println!("demo project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let mut provider = kasane_media::MediaProvider::new(Some(tools.clone()));
    for (name, t) in [
        ("v08-stand.png", 10.0),
        ("v08-leap.png", 95.0),
        ("v08-reveal.png", 170.0),
    ] {
        let started = std::time::Instant::now();
        let frame = kasane_render::render_frame(
            &project, comp_id, t, &mut provider,
            kasane_render::RenderOptions { scale: 1.0, motion_blur: None },
        ).ok_or("render failed")?;
        kasane_media::provider::save_png(&frame, &dir.join(name))
            .map_err(|e| e.to_string())?;
        println!("still {name} in {:.0}ms", started.elapsed().as_secs_f64() * 1000.0);
    }
    let settings = kasane_media::ExportSettings {
        encoder: Some("libx264".into()),
        preset: "veryfast".into(),
        include_audio: false,
        ..Default::default()
    };
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = std::time::Instant::now();
    kasane_media::export::export_mp4_parallel(
        &tools, &project, comp_id, &dir.join("demo-v08.mp4"), &settings, 0, &cancel,
        &mut |done, total| {
            if done % 30 == 0 || done == total {
                println!("export {done}/{total}");
            }
        },
    ).map_err(|e| e.to_string())?;
    println!("exported demo-v08.mp4 in {:.1}s", started.elapsed().as_secs_f64());
    Ok(())
}


/// Headless v0.9 verification: cloth-simulation demo (woman
/// plate with Verlet cloth, foot pins released at frame 60,
/// keyframed wind blows her away undulating, man revealed),
/// stills + MP4.
/// Usage: kasane --demo-v09 <output-dir>
fn run_demo_v09(dir: PathBuf) -> Result<(), String> {
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let (project, project_path) =
        kasane_media::demo_v09::build_demo_v09(&dir, &tools).map_err(|e| e.to_string())?;
    println!("demo project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let mut provider = kasane_media::MediaProvider::new(Some(tools.clone()));
    for (name, t) in [
        ("v09-stand.png", 10.0),
        ("v09-flutter.png", 42.0),
        ("v09-fly.png", 74.0),
        ("v09-float.png", 202.0),
        ("v09-scatter.png", 320.0),
    ] {
        let started = std::time::Instant::now();
        let frame = kasane_render::render_frame(
            &project, comp_id, t, &mut provider,
            kasane_render::RenderOptions { scale: 1.0, motion_blur: None },
        ).ok_or("render failed")?;
        kasane_media::provider::save_png(&frame, &dir.join(name))
            .map_err(|e| e.to_string())?;
        println!("still {name} in {:.0}ms", started.elapsed().as_secs_f64() * 1000.0);
    }
    let settings = kasane_media::ExportSettings {
        encoder: Some("libx264".into()),
        preset: "veryfast".into(),
        include_audio: false,
        ..Default::default()
    };
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = std::time::Instant::now();
    kasane_media::export::export_mp4_parallel(
        &tools, &project, comp_id, &dir.join("demo-v09.mp4"), &settings, 0, &cancel,
        &mut |done, total| {
            if done % 30 == 0 || done == total {
                println!("export {done}/{total}");
            }
        },
    ).map_err(|e| e.to_string())?;
    println!("exported demo-v09.mp4 in {:.1}s", started.elapsed().as_secs_f64());
    Ok(())
}

/// Headless v0.10 verification: cloth-fix demo (self-collision,
/// stretch limit, hair band fix, array phase + distance haze),
/// stills + MP4.
/// Usage: kasane --demo-v10 <output-dir>
fn run_demo_v10(dir: PathBuf) -> Result<(), String> {
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let (project, project_path) =
        kasane_media::demo_v10::build_demo_v10(&dir, &tools).map_err(|e| e.to_string())?;
    println!("demo project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let mut provider = kasane_media::MediaProvider::new(Some(tools.clone()));
    for (name, t) in [
        ("v10-stand.png", 10.0),
        ("v10-flutter.png", 42.0),
        ("v10-fly.png", 74.0),
        ("v10-float.png", 202.0),
        ("v10-scatter.png", 320.0),
    ] {
        let started = std::time::Instant::now();
        let frame = kasane_render::render_frame(
            &project, comp_id, t, &mut provider,
            kasane_render::RenderOptions { scale: 1.0, motion_blur: None },
        ).ok_or("render failed")?;
        kasane_media::provider::save_png(&frame, &dir.join(name))
            .map_err(|e| e.to_string())?;
        println!("still {name} in {:.0}ms", started.elapsed().as_secs_f64() * 1000.0);
    }
    let settings = kasane_media::ExportSettings {
        encoder: Some("libx264".into()),
        preset: "veryfast".into(),
        include_audio: false,
        ..Default::default()
    };
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = std::time::Instant::now();
    kasane_media::export::export_mp4_parallel(
        &tools, &project, comp_id, &dir.join("demo-v10.mp4"), &settings, 0, &cancel,
        &mut |done, total| {
            if done % 30 == 0 || done == total {
                println!("export {done}/{total}");
            }
        },
    ).map_err(|e| e.to_string())?;
    println!("exported demo-v10.mp4 in {:.1}s", started.elapsed().as_secs_f64());
    Ok(())
}

/// Headless v0.10 verification: cloth-fix demo (self-collision,
/// stretch limit, hair band fix, array phase + distance haze),
/// stills + MP4.
/// Usage: kasane --demo-v11 <output-dir>
fn run_demo_v11(dir: PathBuf) -> Result<(), String> {
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let (project, project_path) =
        kasane_media::demo_v11::build_demo_v11(&dir, &tools).map_err(|e| e.to_string())?;
    println!("demo project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let mut provider = kasane_media::MediaProvider::new(Some(tools.clone()));
    for (name, t) in [
        ("v11-photo-angle.png", 18.0),
        ("v11-photo-front.png", 60.0),
        ("v11-rocket-angle.png", 140.0),
        ("v11-rocket-front.png", 180.0),
        ("v11-video-angle.png", 262.0),
    ] {
        let started = std::time::Instant::now();
        let frame = kasane_render::render_frame(
            &project, comp_id, t, &mut provider,
            kasane_render::RenderOptions { scale: 1.0, motion_blur: None },
        ).ok_or("render failed")?;
        kasane_media::provider::save_png(&frame, &dir.join(name))
            .map_err(|e| e.to_string())?;
        println!("still {name} in {:.0}ms", started.elapsed().as_secs_f64() * 1000.0);
    }
    let settings = kasane_media::ExportSettings {
        encoder: Some("libx264".into()),
        preset: "veryfast".into(),
        include_audio: false,
        ..Default::default()
    };
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = std::time::Instant::now();
    kasane_media::export::export_mp4_parallel(
        &tools, &project, comp_id, &dir.join("demo-v11.mp4"), &settings, 0, &cancel,
        &mut |done, total| {
            if done % 30 == 0 || done == total {
                println!("export {done}/{total}");
            }
        },
    ).map_err(|e| e.to_string())?;
    println!("exported demo-v11.mp4 in {:.1}s", started.elapsed().as_secs_f64());
    Ok(())
}

/// Headless masterpiece: build 『かさねの街』 (75s showcase),
/// render stills and export the full MP4 via the deliver path.
/// Usage: kasane --masterpiece <output-dir> [--stills-only]
fn run_masterpiece(dir: PathBuf, stills_only: bool) -> Result<(), String> {
    let started = std::time::Instant::now();
    let (project, project_path) =
        kasane_media::masterpiece::build_masterpiece(&dir).map_err(|e| e.to_string())?;
    println!("masterpiece project: {}", project_path.display());
    let comp_id = project.active_comp.unwrap();
    let layers = project.comp(comp_id).map(|c| c.layers.len()).unwrap_or(0);
    println!("main comp layers: {layers}");
    let tools = kasane_media::find_tools().map_err(|e| e.to_string())?;
    let mut provider = kasane_media::MediaProvider::new(Some(tools.clone()));
    for (name, sec) in [
        ("still_s1_title.png", 3.6), ("still_s2_dawn.png", 10.5),
        ("still_s3_city.png", 19.0), ("still_s4_type.png", 27.0),
        ("still_s5_river.png", 34.5), ("still_s5_kaleido.png", 37.0),
        ("still_s6_bird.png", 44.0), ("still_s7_festival.png", 53.0),
        ("still_s8_climax.png", 60.4), ("still_s9_finale.png", 70.0),
        ("poster.png", 4.2),
    ] {
        let t0 = std::time::Instant::now();
        let frame = kasane_render::render_frame(
            &project, comp_id, sec * kasane_media::masterpiece::FPS, &mut provider,
            kasane_render::RenderOptions { scale: 1.0, motion_blur: None },
        ).ok_or("render failed")?;
        let path = dir.join(name);
        kasane_media::provider::save_png(&frame, &path).map_err(|e| e.to_string())?;
        println!("still {name} ({sec}s) in {:.2}s", t0.elapsed().as_secs_f64());
    }
    if stills_only {
        println!("stills only; total {:.1}s", started.elapsed().as_secs_f64());
        return Ok(());
    }
    let out = dir.join("kasane-no-machi.mp4");
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let export_started = std::time::Instant::now();
    let workers: usize = std::env::var("KASANE_WORKERS").ok()
        .and_then(|v| v.parse().ok()).unwrap_or(3);
    println!("export workers: {workers}");
    let report = kasane_media::export_mp4_parallel(
        &tools, &project, comp_id, &out,
        &kasane_media::ExportSettings {
            crf: 19, preset: "superfast".into(), include_audio: true,
            encoder: Some("libx264".into()), audio_bitrate_kbps: 192,
            ..Default::default()
        },
        workers, &cancel,
        &mut |done, total| {
            if done % 90 == 0 || done == total {
                println!("export {done}/{total} ({:.1}s elapsed)", export_started.elapsed().as_secs_f64());
            }
        },
    ).map_err(|e| e.to_string())?;
    println!("movie: {} (encoder {}, export {:.1}s, total {:.1}s)",
        out.display(), report.encoder, export_started.elapsed().as_secs_f64(), started.elapsed().as_secs_f64());
    Ok(())
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        println!("Kasane {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo") {
        let dir = args
            .get(pos + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("kasane-demo"));
        match run_demo(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo-v03") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-demo-v03"));
        match run_demo_kind(dir, true) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo-v03 failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo-v04") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-demo-v04"));
        match run_demo_v04(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo-v04 failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo-v05") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-demo-v05"));
        match run_demo_v05(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo-v05 failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--render-frame") {
        let path = args.get(pos + 1).map(PathBuf::from).unwrap_or_default();
        let frame: f64 = args.get(pos + 2).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let out = args.get(pos + 3).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("frame.png"));
        let scale: f64 = args.get(pos + 4).and_then(|v| v.parse().ok()).unwrap_or(1.0);
        match run_render_frame(path, frame, out, scale) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("render-frame failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo-v06") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-demo-v06"));
        match run_demo_v06(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo-v06 failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo-v07") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-demo-v07"));
        match run_demo_v07(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo-v07 failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo-v08") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-demo-v08"));
        match run_demo_v08(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo-v08 failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo-v09") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-demo-v09"));
        match run_demo_v09(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo-v09 failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo-v10") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-demo-v10"));
        match run_demo_v10(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo-v10 failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--demo-v11") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-demo-v11"));
        match run_demo_v11(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("demo-v11 failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--repro") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-repro"));
        let target = args.get(pos + 2).map(PathBuf::from).unwrap_or_default();
        let stills_only = args.iter().any(|a| a == "--stills-only");
        match run_repro(dir, target, stills_only) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("repro failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--masterpiece") {
        let dir = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("kasane-masterpiece"));
        let stills_only = args.iter().any(|a| a == "--stills-only");
        match run_masterpiece(dir, stills_only) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("masterpiece failed: {e}");
                std::process::exit(1);
            }
        }
    }
    let icon = image::load_from_memory(include_bytes!("../../../assets/logo.png"))
        .expect("bundled logo png")
        .resize(64, 64, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let (icon_w, icon_h) = icon.dimensions();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("Kasane（かさね） v{}", env!("CARGO_PKG_VERSION")))
            .with_inner_size([1600.0, 950.0])
            .with_icon(egui::IconData {
                rgba: icon.into_raw(),
                width: icon_w,
                height: icon_h,
            }),
        ..Default::default()
    };
    eframe::run_native(
        "Kasane",
        options,
        Box::new(|cc| {
            install_japanese_font(&cc.egui_ctx);
            apply_theme(&cc.egui_ctx);
            let mut app = App::new();
            let args: Vec<String> = std::env::args().collect();
            if args.iter().any(|a| a == "--open-demo") {
                app.open_demo();
            }
            if args.iter().any(|a| a == "--open-demo-v04") {
                app.open_demo_v04();
            }
            if args.iter().any(|a| a == "--open-demo-v05") {
                app.open_demo_v05();
            }
            if args.iter().any(|a| a == "--open-demo-v06") {
                app.open_demo_v06();
            }
            if args.iter().any(|a| a == "--open-demo-v07") {
                app.open_demo_v07();
            }
            if args.iter().any(|a| a == "--open-demo-v08") {
                app.open_demo_v08();
            }
            if args.iter().any(|a| a == "--open-demo-v09") {
                app.open_demo_v09();
            }
            if args.iter().any(|a| a == "--open-demo-v10") {
                app.open_demo_v10();
            }
            if args.iter().any(|a| a == "--open-demo-v11") {
                app.open_demo_v11();
            }
            if args.iter().any(|a| a == "--extrude-inspector") {
                app.extrude_inspector_open = true;
            }
            if let Some(pos) = args.iter().position(|a| a == "--open-project") {
                if let Some(path) = args.get(pos + 1) {
                    app.open_project_path(PathBuf::from(path));
                }
            }
            // Initial-state flags (used for verification screenshots).
            for arg in &args {
                match arg.as_str() {
                    "--view=front" => app.view_mode = app::ViewMode::Front,
                    "--view=top" => app.view_mode = app::ViewMode::Top,
                    "--view=left" => app.view_mode = app::ViewMode::Left,
                    "--view=right" => app.view_mode = app::ViewMode::Right,
                    "--view=custom" => app.view_mode = app::ViewMode::Custom1,
                    "--show-graph" => {
                        app.show_graph = true;
                        if let Some(comp) = app.comp() {
                            if let Some(layer) = comp.layers.iter().find(|l| {
                                l.transform.position[0].animated
                            }) {
                                app.selected_layer = Some(layer.id);
                                app.selected_prop =
                                    Some((layer.id, kasane_core::PropPath::Position(0)));
                                app.expanded_layers.insert(layer.id);
                            }
                        }
                    }
                    "--select-model" => {
                        if let Some(comp) = app.comp() {
                            if let Some(layer) = comp.layers.iter().find(|l| {
                                matches!(l.kind, kasane_core::LayerKind::Model { .. })
                            }) {
                                app.selected_layer = Some(layer.id);
                                app.expanded_layers.insert(layer.id);
                            }
                        }
                    }
                    "--select-array" => {
                        if let Some(comp) = app.comp() {
                            if let Some(layer) = comp.layers.iter().find(|l| {
                                l.repeater.enabled
                                    && l.repeater.mode == kasane_core::RepeaterMode::Array3d
                            }) {
                                app.selected_layer = Some(layer.id);
                                app.expanded_layers.insert(layer.id);
                            }
                        }
                    }
                    "--transparency" => app.show_transparency = true,
                    "--shortcuts" => app.show_shortcuts = true,
                    "--effects" => app.left_tab = app::LeftTab::Effects,
                    "--deliver" => app.show_deliver = true,
                    "--footage" => {
                        if let Some(asset) = app.editor.project.assets.first().cloned() {
                            app.load_source(asset.id, true);
                        }
                    }
                    "--select-asset" => {
                        if let Some(asset) = app.editor.project.assets.first().cloned() {
                            app.load_source(asset.id, false);
                        }
                    }
                    "--deliver-queue-demo" => {
                        app.show_deliver = true;
                        let dir = std::env::temp_dir().join("kasane-demo-v04");
                        app.enqueue_export_job(
                            kasane_media::DeliverPreset::Youtube1080,
                            dir.join("demo-v04-1080p.mp4"), true);
                        app.enqueue_export_job(
                            kasane_media::DeliverPreset::Vertical,
                            dir.join("demo-v04-1080p.mp4"), true);
                    }
                    "--deliver-run" => {
                        app.show_deliver = true;
                        app.start_export_queue();
                    }
                    "--select-first" => {
                        if let Some(comp) = app.comp() {
                            app.selected_layer = comp.layers.first().map(|l| l.id);
                        }
                    }
                    _ => {}
                }
                if let Some(v) = arg.strip_prefix("--playhead=") {
                    if let Ok(f) = v.parse::<f64>() {
                        app.playhead = f;
                    }
                }
            }
            Ok(Box::new(app))
        }),
    )
}
