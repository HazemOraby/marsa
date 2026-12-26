//! Plain rectangular windows: the top bar, Control Center and search.
use crate::event::Notifier;
use crate::window::{instance, register_class};
use marsa_core::layout::Rect;
use std::cell::Cell;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::AddClipboardFormatListener;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

pub struct Popup {
    pub hwnd: HWND,
    visible: Cell<bool>,
}

impl Popup {
    /// `focus`: takes the keyboard when shown, and learns when the user clicks elsewhere.
    pub fn create(focus: bool) -> Result<Self> {
        unsafe {
            let class = register_class()?;
            let mut style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
            if !focus {
                style |= WS_EX_NOACTIVATE;
            }
            let hwnd =
                CreateWindowExW(style, class, w!("Marsa"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance()), None)?;
            Ok(Self { hwnd, visible: Cell::new(false) })
        }
    }

    /// A window that lies on the desktop, behind all others.
    pub fn on_desktop() -> Result<Self> {
        let popup = Self::create(false)?;
        unsafe {
            let style = GetWindowLongPtrW(popup.hwnd, GWL_EXSTYLE) & !(WS_EX_TOPMOST.0 as isize);
            SetWindowLongPtrW(popup.hwnd, GWL_EXSTYLE, style);
        }
        Ok(popup)
    }

    /// Shows such a window; `raised` while the desktop itself was brought to the front.
    pub fn lay(&self, r: Rect, raised: bool) {
        self.visible.set(true);
        unsafe {
            let level = if raised { HWND_TOP } else { HWND_BOTTOM };
            // Takes it out of the group that is always on top.
            let _ = SetWindowPos(self.hwnd, Some(HWND_NOTOPMOST), r.x, r.y, r.w, r.h, SWP_NOACTIVATE);
            let _ = SetWindowPos(self.hwnd, Some(level), r.x, r.y, r.w, r.h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    /// An invisible strip that only notices the mouse.
    pub fn sensor() -> Result<Self> {
        unsafe {
            let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
            let class = register_class()?;
            let hwnd =
                CreateWindowExW(style, class, w!("Edge"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance()), None)?;
            // Nobody can see 1 of 255, but the mouse still hits it.
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA)?;
            Ok(Self { hwnd, visible: Cell::new(false) })
        }
    }

    /// An empty, see-through window that always stays above `panel`.
    pub fn overlay(panel: &Self) -> Result<Self> {
        use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
        use windows::Win32::UI::Controls::MARGINS;
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                register_class()?,
                w!("Previews"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                Some(panel.hwnd),
                None,
                Some(instance()),
                None,
            )?;
            // The black background of the class counts as transparent from now on.
            let all = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            DwmExtendFrameIntoClientArea(hwnd, &all)?;
            Ok(Self { hwnd, visible: Cell::new(false) })
        }
    }

    pub fn id(&self) -> isize {
        self.hwnd.0 as isize
    }

    pub fn notifier(&self) -> Notifier {
        Notifier(self.id())
    }

    pub fn is_visible(&self) -> bool {
        self.visible.get()
    }

    pub fn show(&self, r: Rect, focus: bool) {
        self.visible.set(true);
        unsafe {
            let flags = SWP_SHOWWINDOW | if focus { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOACTIVATE };
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), r.x, r.y, r.w, r.h, flags);
            if focus {
                let _ = SetForegroundWindow(self.hwnd);
                let _ = SetFocus(Some(self.hwnd));
            }
        }
    }

    /// Back in front of other windows that want to be on top.
    pub fn raise(&self) {
        raise(self.hwnd);
    }

    pub fn hide(&self) {
        self.visible.set(false);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn set_timer(&self, id: usize, ms: u32) {
        unsafe {
            SetTimer(Some(self.hwnd), id, ms, None);
        }
    }

    /// Keeps receiving the mouse outside the window while a slider is dragged.
    pub fn capture_mouse(&self, on: bool) {
        unsafe {
            if on {
                SetCapture(self.hwnd);
            } else {
                let _ = ReleaseCapture();
            }
        }
    }

    pub fn watch_clipboard(&self) {
        unsafe {
            let _ = AddClipboardFormatListener(self.hwnd);
        }
    }
}

pub(crate) fn raise(hwnd: HWND) {
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Registers "alt+space" and the like. False if it is invalid or taken by another program.
pub fn register_hotkey(owner: &Popup, id: i32, keys: &str) -> bool {
    let Some((modifiers, key)) = parse_hotkey(keys) else { return false };
    unsafe {
        let _ = UnregisterHotKey(Some(owner.hwnd), id);
        RegisterHotKey(Some(owner.hwnd), id, HOT_KEY_MODIFIERS(modifiers) | MOD_NOREPEAT, key).is_ok()
    }
}

fn parse_hotkey(keys: &str) -> Option<(u32, u32)> {
    let mut modifiers = 0;
    let mut key = None;
    for part in keys.to_lowercase().split('+').map(str::trim) {
        match part {
            "alt" => modifiers |= MOD_ALT.0,
            "ctrl" => modifiers |= MOD_CONTROL.0,
            "shift" => modifiers |= MOD_SHIFT.0,
            "win" => modifiers |= MOD_WIN.0,
            "space" => key = Some(VK_SPACE.0 as u32),
            _ => {
                let c = part.chars().next().filter(|c| part.len() == 1 && c.is_ascii_alphanumeric())?;
                key = Some(c.to_ascii_uppercase() as u32);
            }
        }
    }
    // A bare letter would make it impossible to type.
    (modifiers != 0).then_some((modifiers, key?))
}

/// Space at a screen edge that maximized windows leave free.
#[derive(Default)]
pub struct Reserved {
    owner: Cell<Option<isize>>,
    asked: Cell<Option<(Rect, bool)>>,
    granted: Cell<Rect>,
}

impl Reserved {
    /// Reserves `area`, which must touch the top or bottom of the screen. Returns where it
    /// ended up: with `make_way`, next to a bar that already sits there. Without it, a
    /// taskbar that is just hiding itself cannot push us away from the edge.
    pub fn set(&self, owner: HWND, area: Rect, top: bool, make_way: bool) -> Rect {
        if self.asked.get() == Some((area, make_way)) {
            return self.granted.get();
        }
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: owner,
            uCallbackMessage: WM_APP + 9,
            uEdge: if top { ABE_TOP } else { ABE_BOTTOM },
            rc: RECT { left: area.x, top: area.y, right: area.x + area.w, bottom: area.y + area.h },
            ..Default::default()
        };
        unsafe {
            if self.owner.get().is_none() {
                SHAppBarMessage(ABM_NEW, &mut data);
                self.owner.set(Some(owner.0 as isize));
            }
            if make_way {
                SHAppBarMessage(ABM_QUERYPOS, &mut data);
            }
            if top {
                data.rc.bottom = data.rc.top + area.h;
            } else {
                data.rc.top = data.rc.bottom - area.h;
            }
            SHAppBarMessage(ABM_SETPOS, &mut data);
        }
        let r = data.rc;
        let granted = Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top };
        self.asked.set(Some((area, make_way)));
        self.granted.set(granted);
        granted
    }

    pub fn clear(&self) {
        if let Some(owner) = self.owner.take() {
            let mut data =
                APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: HWND(owner as _), ..Default::default() };
            unsafe {
                SHAppBarMessage(ABM_REMOVE, &mut data);
            }
        }
        self.asked.set(None);
    }

    /// Forget everything, because Explorer restarted and did so too.
    pub fn forget(&self) {
        self.owner.set(None);
        self.asked.set(None);
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        self.clear();
    }
}
