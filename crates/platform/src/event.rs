//! UI-thread events and the blocking message loop.
//!
//! Window procedures only queue events. The app handles them afterwards from the main
//! loop, so its state is never re-entered from inside a Windows callback.
use std::cell::RefCell;
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{HWND, LPARAM, WAIT_FAILED, WPARAM};
use windows::Win32::Graphics::DirectComposition::DCompositionWaitForCompositorClock;
use windows::Win32::System::Threading::Sleep;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// Positions are relative to the window's corner, in pixels.
    PointerMoved {
        x: i32,
        y: i32,
    },
    PointerLeft,
    Press {
        x: i32,
        y: i32,
    },
    /// The left button went up.
    Click {
        x: i32,
        y: i32,
    },
    /// Files are held over this place.
    DropOver {
        x: i32,
    },
    /// Files were let go; `drop::take_files` has them.
    Dropped {
        x: i32,
    },
    MiddleClick {
        x: i32,
        y: i32,
    },
    ContextMenu {
        x: i32,
        y: i32,
    },
    /// Notches of the mouse wheel, positive = away from the user.
    Wheel {
        y: i32,
        notches: f32,
    },
    /// A key that is not text, as a virtual key code.
    Key {
        code: u16,
        ctrl: bool,
    },
    Text(char),
    /// The user turned to another window.
    Deactivated,
    Hotkey(i32),
    /// A window opened, closed, was minimized or became active.
    WindowsChanged,
    /// The active window moved or changed size.
    ActiveMoved,
    /// Resolution, scaling, work area, theme or power settings changed.
    EnvironmentChanged,
    /// Explorer restarted and lost everything it knew about us.
    ExplorerRestarted,
    ClipboardChanged,
    /// Alt+Tab and the keys that go with it.
    Switch(SwitchKey),
    /// This window wants the user to look at it.
    Attention(isize),
    /// Win and an arrow key.
    Snap(marsa_core::zones::Side),
    /// Win+Tab.
    Overview,
    /// The graphics driver restarted, so everything we drew is gone.
    GraphicsLost,
    VolumeChanged,
    /// Another song, or play and pause.
    MediaChanged,
    /// A file in the config folder changed.
    ConfigChanged,
    /// The worker thread finished something.
    WorkDone,
    /// A one-shot timer.
    Timer(usize),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchKey {
    Next,
    Previous,
    /// Alt was released.
    Choose,
    Cancel,
}

/// Which window an event is for, as in `Popup::id`.
pub type WindowId = isize;

thread_local!(static QUEUE: RefCell<Vec<(WindowId, Event)>> = const { RefCell::new(Vec::new()) });

pub(crate) fn push(hwnd: HWND, event: Event) {
    let entry = (hwnd.0 as isize, event);
    QUEUE.with_borrow_mut(|q| {
        use Event::*;
        match (event, q.last_mut()) {
            // Only the newest pointer position matters.
            (PointerMoved { .. }, Some(last @ (_, PointerMoved { .. }))) if last.0 == entry.0 => *last = entry,
            (DropOver { .. }, Some(last @ (_, DropOver { .. }))) if last.0 == entry.0 => *last = entry,
            (
                EnvironmentChanged | ConfigChanged | WindowsChanged | ActiveMoved | WorkDone | VolumeChanged
                | MediaChanged,
                Some(last),
            ) if *last == entry => {}
            _ => q.push(entry),
        }
    });
    // Sent (not posted) messages do not wake WaitMessage, so wake it explicitly.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_APP, WPARAM(0), LPARAM(0));
    }
}

pub(crate) const WM_CONFIG_CHANGED: u32 = WM_APP + 1;
pub(crate) const WM_WORK_DONE: u32 = WM_APP + 2;
pub(crate) const WM_SWITCH: u32 = WM_APP + 3;
pub(crate) const WM_VOLUME: u32 = WM_APP + 4;
pub(crate) const WM_MEDIA: u32 = WM_APP + 5;
pub(crate) const WM_SNAP: u32 = WM_APP + 6;
pub(crate) const WM_OVERVIEW: u32 = WM_APP + 7;
pub(crate) const WM_GPU_LOST: u32 = WM_APP + 8;

/// Lets other threads reach the UI thread.
#[derive(Clone, Copy)]
pub struct Notifier(pub WindowId);

impl Notifier {
    pub fn config_changed(&self) {
        self.post(WM_CONFIG_CHANGED, 0);
    }

    pub(crate) fn work_done(&self) {
        self.post(WM_WORK_DONE, 0);
    }

    pub(crate) fn switch(&self, key: SwitchKey) {
        self.post(WM_SWITCH, key as usize);
    }

    pub(crate) fn snap(&self, side: marsa_core::zones::Side) {
        self.post(WM_SNAP, side as usize);
    }

    pub(crate) fn overview(&self) {
        self.post(WM_OVERVIEW, 0);
    }

    pub fn graphics_lost(&self) {
        self.post(WM_GPU_LOST, 0);
    }

    pub(crate) fn volume_changed(&self) {
        self.post(WM_VOLUME, 0);
    }

    pub(crate) fn media_changed(&self) {
        self.post(WM_MEDIA, 0);
    }

    pub fn quit(&self) {
        self.post(WM_CLOSE, 0);
    }

    fn post(&self, msg: u32, value: usize) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.0 as _)), msg, WPARAM(value), LPARAM(0));
        }
    }
}

/// Dispatches everything waiting and returns the resulting events.
pub fn pump() -> Vec<(WindowId, Event)> {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                QUEUE.with_borrow_mut(|q| q.push((0, Event::Quit)));
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    QUEUE.take()
}

/// Sleeps with no wakeups at all until Windows has something for us.
pub fn wait() {
    unsafe {
        let _ = WaitMessage();
    }
}

/// Blocks until the compositor starts its next frame, at the display's refresh rate.
pub fn wait_for_frame() {
    unsafe {
        if DCompositionWaitForCompositorClock(None, 50) == WAIT_FAILED.0 {
            Sleep(8);
        }
    }
}

/// False if another dock is already running for this user.
pub fn claim_single_instance() -> bool {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    // The handle is kept open on purpose until the process ends.
    unsafe {
        CreateMutexW(None, false, windows::core::w!(r"Local\Marsa")).is_err() || GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Must stay alive as long as the compositor.
pub struct UiThread {
    _queue: DispatcherQueueController,
}

impl UiThread {
    pub fn init() -> Result<Self> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            RoInitialize(RO_INIT_SINGLETHREADED)?;
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })?;
            Ok(Self { _queue: queue })
        }
    }
}
