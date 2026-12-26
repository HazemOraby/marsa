//! Rendering. Direct2D draws each icon once; Windows composites and moves it from there.
#![cfg(windows)]
pub mod canvas;
mod effect;
mod gpu;
mod panel;
mod scene;
pub use gpu::{Gpu, draw_offscreen};
pub use panel::PanelScene;
pub use scene::{DockScene, IconState, dot_size};
pub use windows::UI::Composition::{CompositionDrawingSurface, Compositor};
pub use windows_numerics::Vector2;
