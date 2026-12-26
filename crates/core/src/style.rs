//! Everything a theme controls, fully resolved. Sizes are at 100% display scaling.
use crate::spring::SpringParams;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// Bends the wallpaper like a lens, instead of the blur Windows offers.
    pub lens: bool,
    pub tint: Rgb,
    pub tint_opacity: f32,
    /// Extra blur on top of the fixed amount Windows applies.
    pub blur: f32,
    pub saturation: f32,
    /// Light catching the top of the glass and its rim, 0-1.
    pub shine: f32,
    pub corner_radius: f32,
    pub border_color: Rgb,
    pub border_opacity: f32,
    pub border_thickness: f32,
    pub icon_size: f32,
    pub spacing: f32,
    pub padding: f32,
    pub margin_bottom: f32,
    pub magnification: f32,
    pub influence_radius: f32,
    /// Every icon gets the same rounded square, like on a Mac.
    pub tiles: bool,
    /// How icons grow when the mouse arrives and shrink when it leaves.
    pub spring: SpringParams,
}

impl Style {
    pub fn bar_height(&self) -> f32 {
        self.icon_size + 2.0 * self.padding
    }
}
