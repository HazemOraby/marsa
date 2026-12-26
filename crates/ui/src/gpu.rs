use crate::canvas::{Align, Area, Canvas, Text, WHITE};
use marsa_core::glass::Image;
use marsa_platform::event::Notifier;
use marsa_platform::icon::IconPixels;
use std::cell::Cell;
use std::ffi::c_void;
use windows::Foundation::Size;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::UI::Composition::{CompositionDrawingSurface, CompositionGraphicsDevice, Compositor};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, INVALID_HANDLE_VALUE, POINT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIDevice3, IDXGISurface};
use windows::Win32::System::Threading::*;
use windows::Win32::System::WinRT::Composition::*;
use windows::core::{Interface, Result};
use windows_numerics::Vector2;

/// The one graphics device shared by every window.
pub struct Gpu {
    device: ID3D11Device,
    composition: CompositionGraphicsDevice,
    pub text: Text,
    pub adapter: String,
    watch: Cell<Option<Watch>>,
}

/// Waits for the graphics driver to restart, without a thread of our own.
#[derive(Clone, Copy)]
struct Watch {
    cookie: u32,
    event: HANDLE,
    wait: HANDLE,
}

unsafe extern "system" fn on_lost(window: *mut c_void, _: u8) {
    Notifier(window as isize).graphics_lost();
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if let Some(w) = self.watch.take() {
            unsafe {
                if let Ok(device) = self.device.cast::<ID3D11Device4>() {
                    device.UnregisterDeviceRemoved(w.cookie);
                }
                // Waits for a callback that is running right now.
                let _ = UnregisterWaitEx(w.wait, Some(INVALID_HANDLE_VALUE));
                let _ = CloseHandle(w.event);
            }
        }
    }
}

fn create_device(software: bool) -> Result<ID3D11Device> {
    let driver = if software { D3D_DRIVER_TYPE_WARP } else { D3D_DRIVER_TYPE_HARDWARE };
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            // We draw little and rarely, so the driver's helper threads are wasted memory.
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    Ok(device.expect("D3D11CreateDevice succeeded without a device"))
}

impl Gpu {
    /// `software` avoids loading the graphics vendor's driver, at the cost of CPU drawing.
    pub fn new(compositor: &Compositor, software: bool) -> Result<Self> {
        let device = create_device(software)?;
        unsafe {
            let dxgi: IDXGIDevice = device.cast()?;
            let desc = dxgi.GetAdapter()?.GetDesc()?;
            let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            let adapter = String::from_utf16_lossy(&desc.Description[..end]);
            let d2d = D2D1CreateDevice(&dxgi, None)?;
            let composition = compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)?;
            Ok(Self { device, composition, text: Text::new()?, adapter, watch: Cell::new(None) })
        }
    }

    /// Sends `Event::GraphicsLost` when the driver restarts or the graphics card changes.
    pub fn watch(&self, ui: Notifier) -> Result<()> {
        unsafe {
            let device: ID3D11Device4 = self.device.cast()?;
            let event = CreateEventW(None, true, false, None)?;
            let cookie = device.RegisterDeviceRemovedEvent(event)?;
            let mut wait = HANDLE::default();
            let window = Some(ui.0 as *const c_void);
            RegisterWaitForSingleObject(&mut wait, event, Some(on_lost), window, INFINITE, WT_EXECUTEONLYONCE)?;
            self.watch.set(Some(Watch { cookie, event, wait }));
        }
        Ok(())
    }

    pub fn is_lost(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason().is_err() }
    }

    /// An empty picture in GPU memory, `w` by `h` pixels.
    pub fn new_surface(&self, w: f32, h: f32) -> Result<CompositionDrawingSurface> {
        self.composition.CreateDrawingSurface(
            Size { Width: w.ceil().max(1.0), Height: h.ceil().max(1.0) },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )
    }

    /// Replaces the contents of a surface.
    pub fn draw(&self, surface: &CompositionDrawingSurface, scale: f32, paint: impl FnOnce(&Canvas)) -> Result<()> {
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        unsafe {
            // The surface may live inside a shared atlas, hence the offset.
            let mut at = POINT::default();
            let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut at)?;
            paint(&Canvas::begin(&dc, &self.text, (at.x as f32, at.y as f32), scale));
            interop.EndDraw()
        }
    }

    fn drawn(&self, w: f32, h: f32, paint: impl FnOnce(&Canvas)) -> Result<CompositionDrawingSurface> {
        let surface = self.new_surface(w, h)?;
        self.draw(&surface, 1.0, paint)?;
        Ok(surface)
    }

    pub fn icon_surface(&self, icon: &IconPixels, size: i32) -> Result<CompositionDrawingSurface> {
        let s = size as f32;
        // One clear pixel on each side lets the edges stay smooth when the icon is scaled.
        self.drawn(s, s, |c| c.picture(Area::new(1.0, 1.0, s - 2.0, s - 2.0), icon.width, icon.height, &icon.bgra))
    }

    /// Pixels shown one to one.
    pub fn image_surface(&self, image: &Image) -> Result<CompositionDrawingSurface> {
        let (w, h) = (image.w as f32, image.h as f32);
        self.drawn(w, h, |c| {
            c.picture(Area::new(0.0, 0.0, w, h), image.w as u32, image.h as u32, image.px.as_flattened());
        })
    }

    /// A white dot, used under running apps.
    pub fn dot_surface(&self, size: f32) -> Result<CompositionDrawingSurface> {
        self.drawn(size, size, |c| c.circle((size / 2.0, size / 2.0), size / 2.0, [1.0, 1.0, 1.0, 0.95]))
    }

    /// A number on a red pill, `h` pixels high.
    pub fn badge_surface(&self, text: &str, h: f32) -> Result<(CompositionDrawingSurface, Vector2)> {
        const HEIGHT: f32 = 20.0;
        let w = (self.text.width(text, 13.0, true).ceil() + 11.0).max(HEIGHT);
        let scale = h / HEIGHT;
        let surface = self.new_surface(w * scale, h)?;
        self.draw(&surface, scale, |c| {
            let all = Area::new(0.5, 0.5, w - 1.0, HEIGHT - 1.0);
            c.fill(all, HEIGHT / 2.0, [1.0, 0.23, 0.19, 1.0]);
            c.text(all, text, 13.0, true, Align::Center, WHITE);
        })?;
        Ok((surface, Vector2 { x: (w * scale).ceil(), y: h.ceil() }))
    }

    /// A name on a dark pill. Returns the surface and its size in pixels.
    pub fn label_surface(&self, text: &str, scale: f32) -> Result<(CompositionDrawingSurface, Vector2)> {
        let width = self.text.width(text, 13.0, true).ceil().min(320.0) + 24.0;
        let (w, h) = (width, 28.0);
        let surface = self.new_surface(w * scale, h * scale)?;
        self.draw(&surface, scale, |c| {
            c.fill(Area::new(0.0, 0.0, w, h), h / 2.0, [0.08, 0.09, 0.12, 0.86]);
            c.text(Area::new(8.0, 0.0, w - 16.0, h), text, 13.0, true, Align::Center, WHITE);
        })?;
        Ok((surface, Vector2 { x: (w * scale).ceil(), y: (h * scale).ceil() }))
    }

    /// Lets the driver release its temporary buffers once drawing is done.
    pub fn trim(&self) {
        unsafe {
            if let Ok(ctx) = self.device.GetImmediateContext() {
                ctx.ClearState();
                ctx.Flush();
            }
            if let Ok(dxgi) = self.device.cast::<IDXGIDevice3>() {
                dxgi.Trim();
            }
        }
    }
}

pub(crate) unsafe fn bitmap(dc: &ID2D1DeviceContext, w: u32, h: u32, bgra: &[u8]) -> Result<ID2D1Bitmap1> {
    assert!(bgra.len() >= (w * h * 4) as usize);
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    };
    unsafe { dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(bgra.as_ptr().cast()), w * 4, &props) }
}

/// Draws without a window or compositor and returns the pixels, to look at a design.
pub fn draw_offscreen(w: i32, h: i32, scale: f32, paint: impl FnOnce(&Canvas)) -> Result<Image> {
    unsafe {
        let device = create_device(false).or_else(|_| create_device(true))?;
        let d2d = D2D1CreateDevice(&device.cast::<IDXGIDevice>()?, None)?;
        let dc = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: w as u32,
            Height: h as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture: ID3D11Texture2D = texture.expect("created");
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let target = dc.CreateBitmapFromDxgiSurface(&texture.cast::<IDXGISurface>()?, Some(&props))?;
        dc.SetTarget(&target);
        dc.BeginDraw();
        paint(&Canvas::begin(&dc, &Text::new()?, (0.0, 0.0), scale));
        dc.EndDraw(None, None)?;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut copy = None;
        device.CreateTexture2D(&desc, None, Some(&mut copy))?;
        let copy: ID3D11Texture2D = copy.expect("created");
        let ctx = device.GetImmediateContext()?;
        ctx.CopyResource(&copy, &texture);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let mut image = Image::new(w, h);
        for (y, row) in image.px.chunks_mut(w as usize).enumerate() {
            let from = (map.pData as *const u8).add(y * map.RowPitch as usize) as *const [u8; 4];
            from.copy_to_nonoverlapping(row.as_mut_ptr(), w as usize);
        }
        ctx.Unmap(&copy, 0);
        Ok(image)
    }
}
