//! The dock's window pair.
//!
//! The dock window must be taller than the bar so icons can grow, but that empty headroom
//! must not swallow clicks. Two strategies are implemented so step 1.0 can compare them:
//!
//! * `Split` (default): a click-through window shows the visuals, and an invisible window
//!   on top, cut to the shape of the bar plus the icon, receives the mouse.
//! * `Region`: a single window is cut to that shape.
use crate::event::*;
use crate::popup::Reserved;
use marsa_core::layout::{Layout, Rect};
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputMode {
    Split,
    Region,
}

/// The parts of the window that react to the mouse.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    pub bar: Rect,
    pub corner_radius: i32,
    /// Icons, and the strip between the bar and the edge of the screen.
    pub others: Vec<Rect>,
}

pub struct DockWindow {
    pub visual: HWND,
    input: HWND,
    takes_files: Cell<bool>,
    shape: RefCell<Shape>,
    origin: Cell<(i32, i32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorArea {
    /// Tells monitors apart for as long as they stay connected.
    pub id: isize,
    pub full: Rect,
    /// Without taskbars and other reserved edges.
    pub work: Rect,
    pub dpi: u32,
}

pub fn primary_monitor() -> MonitorArea {
    area_of(unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) })
}

/// Where the user is looking, as far as anyone can tell.
pub fn monitor_at_mouse() -> MonitorArea {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        area_of(MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY))
    }
}

pub fn monitor_of(window: isize) -> MonitorArea {
    area_of(unsafe { MonitorFromWindow(HWND(window as _), MONITOR_DEFAULTTOPRIMARY) })
}

/// All monitors, the primary one first.
pub fn monitors() -> Vec<MonitorArea> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> windows::core::BOOL {
        unsafe { (*(list.0 as *mut Vec<MonitorArea>)).push(area_of(monitor)) };
        true.into()
    }
    let mut list: Vec<MonitorArea> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut list as isize));
    }
    let primary = primary_monitor();
    list.retain(|m| m.id != primary.id && m.full.w > 0);
    list.insert(0, primary);
    list
}

pub fn mouse_position() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

fn area_of(monitor: HMONITOR) -> MonitorArea {
    unsafe {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let rect = |r: RECT| Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top };
        MonitorArea { id: monitor.0 as isize, full: rect(info.rcMonitor), work: rect(info.rcWork), dpi }
    }
}

pub(crate) fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(Into::into).unwrap_or_default() }
}

/// All our windows share one class and one window procedure.
pub(crate) fn register_class() -> Result<PCWSTR> {
    const NAME: PCWSTR = w!("Marsa");
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: NAME,
            ..Default::default()
        };
        // Fails harmlessly from the second window on.
        RegisterClassW(&class);
    }
    Ok(NAME)
}

/// Before version 0.9 the program had another name and would not notice this one.
pub fn close_old_version() {
    let next = || unsafe { FindWindowExW(None, None, w!("ShellDock"), None).ok().filter(|w| !w.is_invalid()) };
    for tries in 0..60 {
        let Some(window) = next() else { return };
        unsafe {
            if tries == 0 {
                // It puts the taskbar back and ends.
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            } else if tries == 50 {
                let mut pid = 0;
                GetWindowThreadProcessId(window, Some(&mut pid));
                if let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                    let _ = TerminateProcess(process, 1);
                    let _ = CloseHandle(process);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn explorer_restarted() -> u32 {
    thread_local!(static MESSAGE: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    MESSAGE.with(|m| *m)
}

fn shell_hook() -> u32 {
    thread_local!(static MESSAGE: u32 = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) });
    MESSAGE.with(|m| *m)
}

impl DockWindow {
    pub fn create(mode: InputMode) -> Result<Self> {
        unsafe {
            let class = register_class()?;

            // NOACTIVATE: clicking the dock never steals focus from the current app.
            let common = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let create = |ex, owner| {
                CreateWindowExW(ex, class, w!("Dock"), WS_POPUP, 0, 0, 1, 1, owner, None, Some(instance()), None)
            };
            // Composition supplies all pixels, so skip the window's own backing bitmap.
            let visual_style = common | WS_EX_NOREDIRECTIONBITMAP;
            let (visual, input) = match mode {
                InputMode::Region => {
                    let v = create(visual_style, None)?;
                    (v, v)
                }
                InputMode::Split => {
                    let v = create(visual_style | WS_EX_LAYERED | WS_EX_TRANSPARENT, None)?;
                    SetLayeredWindowAttributes(v, COLORREF(0), 255, LWA_ALPHA)?;
                    // Owned by the visual window, so it always stays above it.
                    let i = create(common | WS_EX_LAYERED, Some(v))?;
                    SetLayeredWindowAttributes(i, COLORREF(0), 1, LWA_ALPHA)?;
                    (v, i)
                }
            };
            Ok(Self {
                visual,
                input,
                takes_files: Cell::new(false),
                shape: RefCell::default(),
                origin: Cell::new((0, 0)),
            })
        }
    }

    /// Screen position of the window's top-left corner.
    pub fn origin(&self) -> (i32, i32) {
        self.origin.get()
    }

    /// Mouse events arrive under this id.
    pub fn id(&self) -> isize {
        self.input.0 as isize
    }

    /// `beside_taskbar`: sit above a taskbar that stays visible.
    pub fn reserve(&self, space: &Reserved, area: Rect, beside_taskbar: bool) -> Rect {
        space.set(self.input, area, false, beside_taskbar)
    }

    pub fn set_visible(&self, visible: bool) {
        for hwnd in [self.visual, self.input] {
            unsafe {
                let _ = ShowWindow(hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }

    /// Back in front of other windows that want to be on top.
    pub fn raise(&self) {
        for hwnd in [self.visual, self.input] {
            crate::popup::raise(hwnd);
        }
    }

    /// Centres the dock above the `bottom` of the screen and shows it.
    pub fn place(&self, layout: &Layout, screen: Rect, bottom: i32) -> Result<()> {
        let x = screen.x + (screen.w - layout.width) / 2;
        let y = bottom - layout.height;
        self.origin.set((x, y));
        // Forces the next `set_shape` to apply.
        *self.shape.borrow_mut() = Shape { corner_radius: -1, ..Default::default() };
        for hwnd in [self.visual, self.input] {
            unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    layout.width,
                    layout.height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )?;
            }
        }
        Ok(())
    }

    /// Limits mouse input to this shape. Everything else is click-through.
    pub fn set_shape(&self, shape: Shape) {
        if *self.shape.borrow() == shape {
            return;
        }
        unsafe {
            let (b, d) = (shape.bar, shape.corner_radius * 2);
            let region = CreateRoundRectRgn(b.x, b.y, b.x + b.w + 1, b.y + b.h + 1, d, d);
            for r in &shape.others {
                let part = CreateRectRgn(r.x, r.y, r.x + r.w, r.y + r.h);
                CombineRgn(Some(region), Some(region), Some(part), RGN_OR);
                let _ = DeleteObject(part.into());
            }
            // Windows takes ownership of the region unless the call fails.
            if SetWindowRgn(self.input, Some(region), false) == 0 {
                let _ = DeleteObject(region.into());
            }
        }
        *self.shape.borrow_mut() = shape;
    }

    /// Files can be dropped, and apps that blink in a taskbar are reported.
    pub fn accept_files(&self) -> Result<()> {
        unsafe {
            let _ = RegisterShellHookWindow(self.input);
        }
        crate::drop::accept(self.input)?;
        self.takes_files.set(true);
        Ok(())
    }

    pub fn watch_windows(&self) -> crate::hooks::WindowHooks {
        crate::hooks::WindowHooks::new(self.input)
    }

    pub fn notifier(&self) -> Notifier {
        Notifier(self.input.0 as isize)
    }

    /// Sends `Event::Timer(id)` once. Setting the same id again restarts the wait.
    pub fn set_timer(&self, id: usize, ms: u32) {
        unsafe {
            SetTimer(Some(self.input), id, ms, None);
        }
    }
}

impl Drop for DockWindow {
    fn drop(&mut self) {
        if self.takes_files.get() {
            crate::drop::refuse(self.input);
        }
        unsafe {
            if self.input != self.visual {
                let _ = DestroyWindow(self.input);
            }
            let _ = DestroyWindow(self.visual);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Position, for mouse messages.
    let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, (lp.0 >> 16 & 0xFFFF) as i16 as i32);
    unsafe {
        match msg {
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
                push(hwnd, Event::PointerMoved { x, y });
            }
            WM_MOUSELEAVE => push(hwnd, Event::PointerLeft),
            WM_LBUTTONDOWN => push(hwnd, Event::Press { x, y }),
            WM_LBUTTONUP => push(hwnd, Event::Click { x, y }),
            WM_MBUTTONUP => push(hwnd, Event::MiddleClick { x, y }),
            WM_RBUTTONUP => push(hwnd, Event::ContextMenu { x, y }),
            WM_MOUSEWHEEL => {
                // Unlike the others, the wheel reports screen coordinates.
                let mut at = POINT { x, y };
                let _ = ScreenToClient(hwnd, &mut at);
                let notches = (wp.0 >> 16 & 0xFFFF) as i16 as f32 / WHEEL_DELTA as f32;
                push(hwnd, Event::Wheel { y: at.y, notches });
            }
            WM_KEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                push(hwnd, Event::Key { code: wp.0 as u16, ctrl });
            }
            WM_CHAR => {
                // Rare characters arrive as two halves.
                thread_local!(static HALF: Cell<u16> = const { Cell::new(0) });
                let unit = wp.0 as u16;
                let first = HALF.replace(if (0xD800..0xDC00).contains(&unit) { unit } else { 0 });
                let units = if first != 0 { vec![first, unit] } else { vec![unit] };
                for c in char::decode_utf16(units).flatten().filter(|c| !c.is_control()) {
                    push(hwnd, Event::Text(c));
                }
            }
            WM_ACTIVATE if wp.0 & 0xFFFF == WA_INACTIVE as usize => push(hwnd, Event::Deactivated),
            // Letting go of Alt after Alt+Space would open a menu that does not exist, and
            // the space itself would beep.
            WM_SYSCOMMAND if wp.0 as u32 & 0xFFF0 == SC_KEYMENU => {}
            WM_SYSCHAR => {}
            WM_HOTKEY => push(hwnd, Event::Hotkey(wp.0 as i32)),
            WM_CLIPBOARDUPDATE => push(hwnd, Event::ClipboardChanged),
            // Windows is shutting down and may not wait for a normal exit.
            WM_ENDSESSION if wp.0 != 0 => crate::restore(),
            WM_MOUSEACTIVATE if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 != 0 => {
                return LRESULT(MA_NOACTIVATE as isize);
            }
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), wp.0);
                push(hwnd, Event::Timer(wp.0));
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED | WM_POWERBROADCAST => {
                push(hwnd, Event::EnvironmentChanged);
                // The default for a scaling change is to resize; we place windows ourselves.
                return if msg == WM_DPICHANGED { LRESULT(0) } else { DefWindowProcW(hwnd, msg, wp, lp) };
            }
            WM_CONFIG_CHANGED => push(hwnd, Event::ConfigChanged),
            WM_WORK_DONE => push(hwnd, Event::WorkDone),
            WM_SWITCH => {
                let keys = [SwitchKey::Next, SwitchKey::Previous, SwitchKey::Choose, SwitchKey::Cancel];
                push(hwnd, Event::Switch(keys[wp.0.min(3)]));
            }
            WM_SNAP => {
                use marsa_core::zones::Side;
                let sides = [Side::Left, Side::Right, Side::Up, Side::Down];
                push(hwnd, Event::Snap(sides[wp.0.min(3)]));
            }
            WM_OVERVIEW => push(hwnd, Event::Overview),
            WM_GPU_LOST => push(hwnd, Event::GraphicsLost),
            WM_VOLUME => push(hwnd, Event::VolumeChanged),
            WM_MEDIA => push(hwnd, Event::MediaChanged),
            WM_CLOSE => push(hwnd, Event::Quit),
            _ if msg == shell_hook() => {
                // A window blinks to get attention.
                const FLASH: usize = 0x8006;
                if wp.0 & 0xFFFF == FLASH {
                    push(hwnd, Event::Attention(lp.0));
                }
            }
            _ if msg == explorer_restarted() => push(hwnd, Event::ExplorerRestarted),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}
