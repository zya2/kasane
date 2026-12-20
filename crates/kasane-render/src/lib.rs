//! Kasane compositor.
//!
//! One renderer serves preview and export (only resolution /
//! sampling differ), per the design review. v0.1 ships a CPU
//! reference renderer implementing the exact transform/composite
//! math; the `SourceProvider` + render-graph node list are the seam
//! where a wgpu backend will plug in without touching the model.

pub mod cloth;
pub mod effects;
pub mod extrude;
pub mod frame;
pub mod model_render;
pub mod renderer;

pub use frame::Frame;
pub use renderer::{
    projected_corners, render_comp, render_frame, source_size, CpuRenderer, RenderOptions,
    SourceProvider,
};
