use crate::Gpu;
use crate::effect::FrostBrush;
use marsa_core::glass::Image;
use marsa_core::layout::{Layout, Pose};
use marsa_core::style::{Rgb, Style};
use marsa_platform::HWND;
use std::cell::{Cell, RefCell};
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::core::{BOOL, Interface, Result};
use windows_numerics::{Vector2, Vector3};

/// The dock's visual tree: glass, its rim, icons with their dots, and a name label.
pub struct DockScene {
    compositor: Compositor,
    _target: DesktopWindowTarget,
    /// Everything; moves down to hide the dock.
    stage: ContainerVisual,
    bar: ContainerVisual,
    clip: RectangleClip,
    backdrop: SpriteVisual,
    /// What Windows sees behind the dock, already slightly blurred.
    behind: CompositionBackdropBrush,
    /// Only exists while a theme asks for extra blur or saturation.
    frost: RefCell<Option<FrostBrush>>,
    /// The bent wallpaper, for themes with `glass = "lens"`. Stays in place on the screen
    /// while the bar grows over it.
    lens: SpriteVisual,
    tint: SpriteVisual,
    sheen: SpriteVisual,
    border: ShapeVisual,
    outline: CompositionRoundedRectangleGeometry,
    outline_shape: CompositionSpriteShape,
    separators: [SpriteVisual; 2],
    icons: ContainerVisual,
    items: Vec<Item>,
    label: SpriteVisual,
}

struct Item {
    icon: SpriteVisual,
    dot: SpriteVisual,
    /// Number of messages, and how much wider than high it is.
    badge: SpriteVisual,
    badge_shape: Cell<f32>,
}

/// What an icon does besides growing under the mouse.
#[derive(Clone, Copy, Debug)]
pub struct IconState {
    /// Pixels above its place.
    pub lift: f32,
    pub opacity: f32,
    /// Part of its size, while it appears.
    pub size: f32,
}

const FULL: Vector2 = Vector2 { x: 1.0, y: 1.0 };

impl DockScene {
    pub fn new(compositor: &Compositor, hwnd: HWND) -> Result<Self> {
        let compositor = compositor.clone();
        let target = unsafe {
            // Lets a normal desktop window sample and blur what is behind it.
            let on = BOOL(1);
            DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of::<BOOL>() as u32)?;
            compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)?
        };

        let root = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(FULL)?;
        target.SetRoot(&root)?;
        let stage = compositor.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&stage)?;

        let bar = compositor.CreateContainerVisual()?;
        let clip = compositor.CreateRectangleClip()?;
        bar.SetClip(&clip)?;
        let behind = compositor.CreateHostBackdropBrush()?;
        let layer = || -> Result<SpriteVisual> {
            let v = compositor.CreateSpriteVisual()?;
            v.SetRelativeSizeAdjustment(FULL)?;
            bar.Children()?.InsertAtTop(&v)?;
            Ok(v)
        };
        let (backdrop, lens, tint, sheen) = (layer()?, layer()?, layer()?, layer()?);
        lens.SetRelativeSizeAdjustment(Vector2 { x: 0.0, y: 0.0 })?;
        lens.SetIsVisible(false)?;
        backdrop.SetBrush(&behind)?;

        let outline = compositor.CreateRoundedRectangleGeometry()?;
        let outline_shape = compositor.CreateSpriteShapeWithGeometry(&outline)?;
        let border = compositor.CreateShapeVisual()?;
        border.Shapes()?.Append(&outline_shape)?;

        let separators = [compositor.CreateSpriteVisual()?, compositor.CreateSpriteVisual()?];
        let line = Color { A: 90, R: 255, G: 255, B: 255 };
        for s in &separators {
            s.SetBrush(&compositor.CreateColorBrushWithColor(line)?)?;
        }
        let icons = compositor.CreateContainerVisual()?;
        let label = compositor.CreateSpriteVisual()?;
        label.SetAnchorPoint(Vector2 { x: 0.5, y: 1.0 })?;
        label.SetIsVisible(false)?;

        let children = stage.Children()?;
        children.InsertAtTop(&bar)?;
        children.InsertAtTop(&border)?;
        for s in &separators {
            children.InsertAtTop(s)?;
        }
        children.InsertAtTop(&icons)?;
        children.InsertAtTop(&label)?;

        Ok(Self {
            compositor,
            _target: target,
            stage,
            bar,
            clip,
            backdrop,
            behind,
            frost: RefCell::new(None),
            lens,
            tint,
            sheen,
            border,
            outline,
            outline_shape,
            separators,
            icons,
            items: vec![],
            label,
        })
    }

    /// Replaces the icons. All dots share one picture.
    pub fn set_icons(&mut self, icons: &[CompositionDrawingSurface], dot: &CompositionDrawingSurface) -> Result<()> {
        let children = self.icons.Children()?;
        children.RemoveAll()?;
        self.items.clear();
        let dot = self.compositor.CreateSurfaceBrushWithSurface(dot)?;
        for surface in icons {
            let icon = self.compositor.CreateSpriteVisual()?;
            // Grows upwards from the middle of its bottom edge.
            icon.SetAnchorPoint(Vector2 { x: 0.5, y: 1.0 })?;
            icon.SetBrush(&self.compositor.CreateSurfaceBrushWithSurface(surface)?)?;
            let mark = self.compositor.CreateSpriteVisual()?;
            mark.SetAnchorPoint(Vector2 { x: 0.5, y: 0.5 })?;
            mark.SetBrush(&dot)?;
            mark.SetIsVisible(false)?;
            children.InsertAtTop(&mark)?;
            let badge = self.compositor.CreateSpriteVisual()?;
            badge.SetAnchorPoint(Vector2 { x: 0.5, y: 0.5 })?;
            badge.SetIsVisible(false)?;
            children.InsertAtTop(&icon)?;
            children.InsertAtTop(&badge)?;
            self.items.push(Item { icon, dot: mark, badge, badge_shape: Cell::new(1.0) });
        }
        Ok(())
    }

    pub fn set_running(&self, index: usize, running: bool) -> Result<()> {
        self.items.get(index).map_or(Ok(()), |i| i.dot.SetIsVisible(running))
    }

    /// Puts a number on an icon, or takes it away.
    pub fn set_badge(&self, index: usize, badge: Option<(&CompositionDrawingSurface, Vector2)>) -> Result<()> {
        let Some(item) = self.items.get(index) else { return Ok(()) };
        if let Some((surface, size)) = badge {
            let brush = self.compositor.CreateSurfaceBrushWithSurface(surface)?;
            brush.SetStretch(CompositionStretch::Fill)?;
            item.badge.SetBrush(&brush)?;
            item.badge_shape.set(size.x / size.y);
        }
        item.badge.SetIsVisible(badge.is_some())
    }

    /// Draws one icon over all others.
    pub fn raise(&self, index: usize) -> Result<()> {
        let Some(item) = self.items.get(index) else { return Ok(()) };
        let children = self.icons.Children()?;
        children.Remove(&item.icon)?;
        children.InsertAtTop(&item.icon)?;
        children.Remove(&item.badge)?;
        children.InsertAtTop(&item.badge)
    }

    /// Shows a name, or hides it.
    pub fn set_label(&self, label: Option<(&CompositionDrawingSurface, Vector2)>) -> Result<()> {
        if let Some((surface, size)) = label {
            self.label.SetBrush(&self.compositor.CreateSurfaceBrushWithSurface(surface)?)?;
            self.label.SetSize(size)?;
        }
        self.label.SetIsVisible(label.is_some())
    }

    /// A picture as wide as the dock's window and as high as the bar, or `None` for the
    /// blur of Windows.
    pub fn set_lens(&self, gpu: &Gpu, image: Option<&Image>) -> Result<()> {
        if let Some(image) = image {
            let surface = gpu.image_surface(image)?;
            self.lens.SetBrush(&self.compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
            self.lens.SetSize(Vector2 { x: image.w as f32, y: image.h as f32 })?;
        } else {
            self.lens.SetBrush(None)?;
        }
        self.lens.SetIsVisible(image.is_some())
    }

    /// Colours and materials. Sizes follow in `apply_pose`.
    /// `frosted = false` gives a solid bar for high contrast, battery saver, etc.
    /// `error` marks the dock with a red rim.
    pub fn apply_style(&self, l: &Layout, style: &Style, frosted: bool, error: bool) -> Result<()> {
        // The lens picture already contains colour and light.
        let r = Vector2 { x: l.corner_radius, y: l.corner_radius };
        self.clip.SetTopLeftRadius(r)?;
        self.clip.SetTopRightRadius(r)?;
        self.clip.SetBottomLeftRadius(r)?;
        self.clip.SetBottomRightRadius(r)?;

        let shine = style.shine;
        self.sheen.SetIsVisible(shine > 0.0)?;
        if shine > 0.0 {
            // Light from above, and a little reflected from below.
            let white = Rgb(255, 255, 255);
            let stops = [(0.0, 0.34 * shine), (0.38, 0.07 * shine), (0.8, 0.0), (1.0, 0.16 * shine)];
            self.sheen.SetBrush(&self.vertical(white, &stops)?)?;
        }

        let (color, opacity, thickness) = if error {
            (Rgb(0xFF, 0x45, 0x3A), 1.0, style.border_thickness.max(2.0))
        } else {
            (style.border_color, style.border_opacity, style.border_thickness)
        };
        self.border.SetIsVisible(thickness > 0.0)?;
        // Glass catches the light on its top and bottom rim, hardly on its sides.
        let sides = if error { 1.0 } else { 1.0 - 0.8 * shine };
        let stops =
            [(0.0, opacity), (0.45, opacity * sides), (0.65, opacity * sides), (1.0, opacity * (1.0 + sides) / 2.0)];
        self.outline_shape.SetStrokeBrush(&self.vertical(color, &stops)?)?;
        self.outline_shape.SetStrokeThickness((thickness * l.scale).max(1.0))?;

        self.apply_material(l, style, frosted)
    }

    fn apply_material(&self, l: &Layout, style: &Style, frosted: bool) -> Result<()> {
        let lens = frosted && style.lens;
        self.lens.SetIsVisible(lens)?;
        self.tint.SetIsVisible(!lens)?;
        let opacity = if frosted { style.tint_opacity } else { 1.0 };
        self.tint.SetBrush(&self.compositor.CreateColorBrushWithColor(color(style.tint, opacity))?)?;
        self.backdrop.SetIsVisible(frosted && !lens)?;

        let mut frost = self.frost.borrow_mut();
        if !frosted || lens || (style.blur == 0.0 && style.saturation == 1.0) {
            // Dropping the effect gives its memory back.
            if frost.take().is_some() {
                self.backdrop.SetBrush(&self.behind)?;
            }
            return Ok(());
        }
        if frost.is_none() {
            let new = FrostBrush::new(&self.compositor, &self.behind)?;
            self.backdrop.SetBrush(&new.brush)?;
            *frost = Some(new);
        }
        frost.as_ref().map_or(Ok(()), |f| f.set(style.blur * l.scale, style.saturation))
    }

    fn vertical(&self, rgb: Rgb, stops: &[(f32, f32)]) -> Result<CompositionLinearGradientBrush> {
        let brush = self.compositor.CreateLinearGradientBrush()?;
        brush.SetStartPoint(Vector2 { x: 0.0, y: 0.0 })?;
        brush.SetEndPoint(Vector2 { x: 0.0, y: 1.0 })?;
        for &(at, opacity) in stops {
            let stop = self.compositor.CreateColorGradientStopWithOffsetAndColor(at, color(rgb, opacity))?;
            brush.ColorStops()?.Append(&stop)?;
        }
        Ok(brush)
    }

    /// The only per-frame work: move and resize what already exists. Nothing is redrawn.
    /// `down` moves the whole dock, `label` is the named icon.
    pub fn apply_pose(
        &self,
        l: &Layout,
        pose: &Pose,
        states: &[IconState],
        down: f32,
        label: Option<usize>,
    ) -> Result<()> {
        self.stage.SetOffset(Vector3 { x: 0.0, y: down, z: 0.0 })?;

        // Whole pixels keep the rim sharp.
        let (left, right) = (pose.bar_left.round(), pose.bar_right.round());
        let offset = Vector3 { x: left, y: l.bar.y as f32, z: 0.0 };
        let size = Vector2 { x: (right - left).max(1.0), y: l.bar.h as f32 };
        self.bar.SetOffset(offset)?;
        self.bar.SetSize(size)?;
        self.lens.SetOffset(Vector3 { x: -left, y: 0.0, z: 0.0 })?;
        self.clip.SetRight(size.x)?;
        self.clip.SetBottom(size.y)?;

        let stroke = self.outline_shape.StrokeThickness()?;
        let radius = (l.corner_radius - stroke / 2.0).max(0.0);
        self.border.SetOffset(offset)?;
        self.border.SetSize(size)?;
        self.outline.SetOffset(Vector2 { x: stroke / 2.0, y: stroke / 2.0 })?;
        self.outline.SetSize(Vector2 { x: size.x - stroke, y: size.y - stroke })?;
        self.outline.SetCornerRadius(Vector2 { x: radius, y: radius })?;

        for (line, x) in self.separators.iter().zip(pose.separator_x) {
            line.SetIsVisible(x.is_some())?;
            let inset = size.y * 0.22;
            line.SetOffset(Vector3 { x: x.unwrap_or(0.0).round(), y: offset.y + inset, z: 0.0 })?;
            line.SetSize(Vector2 { x: l.scale.round().max(1.0), y: size.y - 2.0 * inset })?;
        }

        let dot = dot_size(l.scale);
        // Between the icon and the lower edge of the bar.
        let dot_y = (l.icon_bottom + l.bar_bottom() as f32) / 2.0;
        for ((item, &(x, size)), s) in self.items.iter().zip(&pose.icons).zip(states) {
            let drawn = size * s.size;
            item.icon.SetSize(Vector2 { x: drawn, y: drawn })?;
            item.icon.SetOffset(Vector3 { x, y: l.icon_bottom - s.lift - (size - drawn) / 2.0, z: 0.0 })?;
            item.icon.SetOpacity(s.opacity)?;
            let h = drawn * 0.42;
            item.badge.SetSize(Vector2 { x: h * item.badge_shape.get(), y: h })?;
            let top = l.icon_bottom - s.lift - size;
            item.badge.SetOffset(Vector3 { x: x + size * 0.38, y: top + size * 0.10, z: 0.0 })?;
            item.dot.SetSize(Vector2 { x: dot, y: dot })?;
            item.dot.SetOffset(Vector3 { x, y: dot_y, z: 0.0 })?;
        }
        if let Some(&(x, size)) = label.and_then(|i| pose.icons.get(i)) {
            // A jumping icon would cover its name.
            let jumping = label.and_then(|i| states.get(i)).is_some_and(|s| s.lift > 0.0);
            self.label.SetOpacity(if jumping { 0.0 } else { 1.0 })?;
            let half = self.label.Size()?.x / 2.0;
            // Long names of the outer icons must stay inside the window.
            let x = x.min(l.width as f32 - half).max(half).round();
            self.label.SetOffset(Vector3 { x, y: (l.icon_bottom - size - 8.0 * l.scale).round(), z: 0.0 })?;
        }
        Ok(())
    }
}

pub fn dot_size(scale: f32) -> f32 {
    (4.0 * scale).round().max(3.0)
}

fn color(Rgb(r, g, b): Rgb, opacity: f32) -> Color {
    Color { A: (opacity.clamp(0.0, 1.0) * 255.0).round() as u8, R: r, G: g, B: b }
}
