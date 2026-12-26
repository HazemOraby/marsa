//! Tells the dock when windows open, close, move or become active, without polling.
use crate::event::{Event, push};
use std::cell::Cell;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local!(static TARGET: Cell<isize> = const { Cell::new(0) });

pub struct WindowHooks {
    global: Vec<HWINEVENTHOOK>,
    moves: Cell<Option<(u32, HWINEVENTHOOK)>>,
}

impl WindowHooks {
    pub(crate) fn new(target: HWND) -> Self {
        TARGET.set(target.0 as isize);
        let global = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];
        let hooks = Self { global: global.map(|(a, b)| hook(a, b, 0)).into(), moves: Cell::new(None) };
        hooks.follow_active();
        hooks
    }

    /// Movement is only watched for the active window's thread. Watching everything would
    /// wake the dock on every mouse movement.
    pub fn follow_active(&self) {
        let thread = unsafe { GetWindowThreadProcessId(GetForegroundWindow(), None) };
        if self.moves.get().is_some_and(|(t, _)| t == thread) {
            return;
        }
        self.unfollow();
        if thread != 0 {
            let h = hook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, thread);
            self.moves.set(Some((thread, h)));
        }
    }

    fn unfollow(&self) {
        if let Some((_, h)) = self.moves.take() {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

impl Drop for WindowHooks {
    fn drop(&mut self) {
        self.unfollow();
        for h in &self.global {
            unsafe {
                let _ = UnhookWinEvent(*h);
            }
        }
    }
}

fn hook(first: u32, last: u32, thread: u32) -> HWINEVENTHOOK {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    unsafe { SetWinEventHook(first, last, None, Some(on_event), 0, thread, flags) }
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // Most events are about buttons, menus and carets inside windows.
    if object != OBJID_WINDOW.0 || child != 0 || window.is_invalid() {
        return;
    }
    unsafe {
        if event != EVENT_OBJECT_DESTROY && GetAncestor(window, GA_ROOT) != window {
            return;
        }
    }
    let target = HWND(TARGET.get() as _);
    push(target, if event == EVENT_OBJECT_LOCATIONCHANGE { Event::ActiveMoved } else { Event::WindowsChanged });
}
