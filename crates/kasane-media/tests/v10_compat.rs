//! v0.10 old-project compatibility: projects produced by
//! earlier versions (repro / masterpiece / demos / GLB check)
//! must still load and render a frame. The fixture projects
//! live outside the repo (gitignored demo output), so missing
//! files skip instead of failing in CI.

use kasane_media::MediaProvider;
use std::path::PathBuf;

#[test]
fn old_projects_load_and_render() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let candidates = [
        "repro-out/repro.kasane",
        "masterpiece-out/kasane-no-machi.kasane",
        "demo-v07-out/demo-v07.kasane",
        "demo-v08-out/demo-v08.kasane",
        "demo-v09-out/demo-v09.kasane",
    ];
    let tools = kasane_media::find_tools().ok();
    let mut checked = 0;
    for rel in candidates {
        let path = root.join(rel);
        if !path.exists() {
            eprintln!("skip missing {rel}");
            continue;
        }
        let project = kasane_core::io::load_project(&path)
            .unwrap_or_else(|e| panic!("{rel} failed to load: {e}"));
        let comp_id = project.active_comp.expect("active comp");
        let mut provider = MediaProvider::new(tools.clone());
        let frame = kasane_render::render_frame(
            &project,
            comp_id,
            30.0,
            &mut provider,
            kasane_render::RenderOptions {
                scale: 0.25,
                motion_blur: Some(false),
            },
        )
        .unwrap_or_else(|| panic!("{rel} failed to render"));
        let lit = frame
            .px
            .chunks_exact(4)
            .filter(|p| p[3] > 0.5 && (p[0] + p[1] + p[2]) > 0.05)
            .count();
        assert!(lit > 100, "{rel} rendered nearly empty ({lit} lit px)");
        eprintln!("{rel}: ok ({lit} lit px)");
        checked += 1;
    }
    eprintln!("compat projects checked: {checked}");
}
