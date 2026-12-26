//! Moves the windows of other programs, smoothly.
use marsa_core::layout::Rect;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const SECONDS: f32 = 0.2;

/// Counts the moves of each window, so that a new one ends the one before.
static MOVES: Mutex<Option<HashMap<isize, u64>>> = Mutex::new(None);

fn hwnd(window: isize) -> HWND {
    HWND(window as _)
}

fn from(r: RECT) -> Rect {
    Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
}

/// The window as the user sees it. Windows adds invisible borders for grabbing.
pub fn frame(window: isize) -> Rect {
    let mut r = RECT::default();
    unsafe {
        let size = size_of::<RECT>() as u32;
        if DwmGetWindowAttribute(hwnd(window), DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size).is_err() {
            let _ = GetWindowRect(hwnd(window), &mut r);
        }
    }
    from(r)
}

pub fn is_maximized(window: isize) -> bool {
    unsafe { IsZoomed(hwnd(window)).as_bool() }
}

/// Windows with a fixed size can only be moved.
pub fn can_resize(window: isize) -> bool {
    unsafe { GetWindowLongPtrW(hwnd(window), GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 }
}

pub fn maximize(window: isize) {
    stop(window);
    unsafe {
        let _ = ShowWindowAsync(hwnd(window), SW_MAXIMIZE);
    }
}

pub fn restore(window: isize) {
    stop(window);
    unsafe {
        let _ = ShowWindowAsync(hwnd(window), SW_RESTORE);
    }
}

fn stop(window: isize) -> u64 {
    let mut moves = MOVES.lock().unwrap_or_else(|e| e.into_inner());
    let count = moves.get_or_insert_default().entry(window).or_default();
    *count += 1;
    *count
}

fn is_current(window: isize, id: u64) -> bool {
    let moves = MOVES.lock().unwrap_or_else(|e| e.into_inner());
    moves.as_ref().and_then(|m| m.get(&window)) == Some(&id)
}

/// Brings the visible part of a window to `target`. Runs on a thread of its own, because
/// each step waits until the program has drawn itself in the new size.
pub fn glide(window: isize, target: Rect, animate: bool) {
    let id = stop(window);
    std::thread::spawn(move || unsafe {
        let hwnd = hwnd(window);
        if IsHungAppWindow(hwnd).as_bool() {
            return;
        }
        let mut animate = animate;
        if IsZoomed(hwnd).as_bool() {
            // Windows animates this change itself.
            let _ = ShowWindow(hwnd, SW_RESTORE);
            animate = false;
        }
        let mut outer = RECT::default();
        let _ = GetWindowRect(hwnd, &mut outer);
        let (outer, start) = (from(outer), frame(window));
        let border = |r: Rect| Rect {
            x: r.x + outer.x - start.x,
            y: r.y + outer.y - start.y,
            w: r.w + outer.w - start.w,
            h: r.h + outer.h - start.h,
        };
        let put = |r: Rect| {
            let r = border(r);
            let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            SetWindowPos(hwnd, None, r.x, r.y, r.w, r.h, flags).is_ok()
        };
        let begin = Instant::now();
        while animate && is_current(window, id) {
            let t = begin.elapsed().as_secs_f32() / SECONDS;
            if t >= 1.0 {
                break;
            }
            let t = 1.0 - (1.0 - t).powi(3);
            let mix = |a: i32, b: i32| a + ((b - a) as f32 * t).round() as i32;
            // Fails for programs that run as administrator.
            if !put(Rect {
                x: mix(start.x, target.x),
                y: mix(start.y, target.y),
                w: mix(start.w, target.w),
                h: mix(start.h, target.h),
            }) {
                return;
            }
            let _ = DwmFlush();
        }
        if is_current(window, id) {
            put(target);
        }
    });
}
