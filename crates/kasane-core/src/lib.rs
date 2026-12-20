//! Kasane（かさね）core: composition/layer model, keyframe
//! animation, 3D math, editing + undo, project I/O.
//! GUI- and renderer-independent.

pub mod anim;
pub mod editor;
pub mod expr;
pub mod io;
pub mod math;
pub mod model;
pub mod model3d;

pub use anim::{Interpolation, Keyframe, Property, Tangent};
pub use editor::Editor;
pub use math::{zoom_for_focal, CameraBasis, Mat4, Vec3};
pub use model::*;
pub use model3d::*;
