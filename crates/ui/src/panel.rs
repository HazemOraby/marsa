//! A window made of two pictures: glass at the back, contents in front.
use crate::Gpu;
use crate::canvas::Canvas;
use marsa_core::glass::Image;
use marsa_platform::HWND;
use std::time::Duration;
use windows::Foundation::TimeSpan;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::core::{Interface, Result, h};
use windows_numerics::{Vector2, Vector3};

pub struct PanelScene {
    compositor: Compositor,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    glass: SpriteVisual,
    contents: SpriteVisual,
    surface: Option<(CompositionDrawingSurface, (i32, i32))>,
}

impl PanelScene {
    pub fn new(compositor: &Compositor, hwnd: HWND) -> Result<Self> {
        let interop = compositor.cast::<ICompositorDesktopInterop>()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let glass = compositor.CreateSpriteVisual()?;
        let contents = compositor.CreateSpriteVisual()?;
        root.Children()?.InsertAtTop(&glass)?;
        root.Children()?.InsertAtTop(&contents)?;
        Ok(Self { compositor: compositor.clone(), _target: target, root, glass, contents, surface: None })
    }

    /// Shown one to one, or stretched to `(width, height, corner radius)` pixels.
    pub fn set_glass(&self, gpu: &Gpu, image: Option<&Image>, stretch: Option<(f32, f32, f32)>) -> Result<()> {
        match image {
            Some(image) => {
                let surface = gpu.image_surface(image)?;
                let brush = self.compositor.CreateSurfaceBrushWithSurface(&surface)?;
                brush.SetStretch(CompositionStretch::Fill)?;
                self.glass.SetBrush(&brush)?;
                if let Some((w, h, radius)) = stretch {
                    let r = Vector2 { x: radius, y: radius };
                    let clip = self.compositor.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, w, h, r, r, r, r)?;
                    self.glass.SetClip(&clip)?;
                    self.glass.SetSize(Vector2 { x: w, y: h })
                } else {
                    self.glass.SetClip(None)?;
                    self.glass.SetSize(Vector2 { x: image.w as f32, y: image.h as f32 })
                }
            }
            None => self.glass.SetBrush(None),
        }
    }

    /// Draws the contents again. `size` is in pixels.
    pub fn paint(&mut self, gpu: &Gpu, size: (i32, i32), scale: f32, paint: impl FnOnce(&Canvas)) -> Result<()> {
        if self.surface.as_ref().is_none_or(|s| s.1 != size) {
            let (w, h) = (size.0 as f32, size.1 as f32);
            let surface = gpu.new_surface(w, h)?;
            self.contents.SetBrush(&self.compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
            self.contents.SetSize(Vector2 { x: w, y: h })?;
            self.root.SetSize(Vector2 { x: w, y: h })?;
            self.surface = Some((surface, size));
        }
        let (surface, _) = self.surface.as_ref().expect("created above");
        gpu.draw(surface, scale, paint)
    }

    /// Lets the contents appear over glass that is already there.
    pub fn fade_contents(&self, duration: Duration) -> Result<()> {
        let fade = self.compositor.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(0.0, 0.0)?;
        fade.InsertKeyFrame(1.0, 1.0)?;
        fade.SetDuration(TimeSpan { duration: duration.as_micros().max(1000) as i64 * 10 })?;
        self.contents.StartAnimation(h!("Opacity"), &fade)
    }

    pub fn clear_contents(&mut self) -> Result<()> {
        self.surface = None;
        self.contents.SetBrush(None)
    }

    /// Gives the memory back while the window is hidden.
    pub fn clear(&mut self) -> Result<()> {
        self.surface = None;
        self.contents.SetBrush(None)?;
        self.glass.SetBrush(None)
    }

    /// Fades and grows from `origin` (pixels), or the reverse. Windows runs the animation;
    /// we do nothing until it is over.
    pub fn animate(&self, show: bool, origin: (f32, f32), duration: Duration) -> Result<()> {
        self.root.SetCenterPoint(Vector3 { x: origin.0, y: origin.1, z: 0.0 })?;
        let (from, to) = if show { (0.0, 1.0) } else { (1.0, 0.0) };
        if duration.is_zero() {
            self.root.StopAnimation(h!("Opacity"))?;
            self.root.StopAnimation(h!("Scale"))?;
            self.root.SetScale(Vector3 { x: 1.0, y: 1.0, z: 1.0 })?;
            return self.root.SetOpacity(to);
        }
        let time = TimeSpan { duration: duration.as_micros() as i64 * 10 };
        let ease =
            self.compositor.CreateCubicBezierEasingFunction(Vector2 { x: 0.16, y: 1.0 }, Vector2 { x: 0.3, y: 1.0 })?;
        let fade = self.compositor.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(0.0, from)?;
        fade.InsertKeyFrameWithEasingFunction(1.0, to, &ease)?;
        fade.SetDuration(time)?;
        let size = |v: f32| Vector3 { x: 0.92 + 0.08 * v, y: 0.92 + 0.08 * v, z: 1.0 };
        let grow = self.compositor.CreateVector3KeyFrameAnimation()?;
        grow.InsertKeyFrame(0.0, size(from))?;
        grow.InsertKeyFrameWithEasingFunction(1.0, size(to), &ease)?;
        grow.SetDuration(time)?;
        self.root.StartAnimation(h!("Opacity"), &fade)?;
        self.root.StartAnimation(h!("Scale"), &grow)
    }
}
