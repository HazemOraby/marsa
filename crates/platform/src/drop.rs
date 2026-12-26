//! Files dragged onto the dock.
use crate::event::{Event, push};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, Result, implement};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropKind {
    /// The files go somewhere else.
    Move,
    /// A program opens them.
    Open,
}

thread_local! {
    /// From, to and what dropping does there. Windows wants an answer at once, so the dock
    /// tells us in advance.
    static ZONES: RefCell<Vec<(i32, i32, DropKind)>> = const { RefCell::new(vec![]) };
    static FILES: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
}

pub fn set_zones(zones: Vec<(i32, i32, DropKind)>) {
    ZONES.set(zones);
}

/// The files of the last `Event::Dropped`.
pub fn take_files() -> Vec<String> {
    FILES.take()
}

#[implement(IDropTarget)]
struct Target {
    window: isize,
    /// Real files are being dragged, not text or a picture from a web page.
    files: AtomicBool,
}

fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

impl Target {
    fn window(&self) -> HWND {
        HWND(self.window as _)
    }

    /// Position in our window, and what may happen there.
    fn at(&self, p: &POINTL, allowed: DROPEFFECT) -> (i32, DROPEFFECT) {
        let mut p = POINT { x: p.x, y: p.y };
        unsafe {
            let _ = ScreenToClient(self.window(), &mut p);
        }
        let zone = ZONES.with_borrow(|z| z.iter().find(|z| (z.0..z.1).contains(&p.x)).map(|z| z.2));
        let first =
            |wanted: &[DROPEFFECT]| wanted.iter().copied().find(|e| allowed.0 & e.0 != 0).unwrap_or(DROPEFFECT_NONE);
        let effect = match zone.filter(|_| self.files.load(Relaxed)) {
            Some(DropKind::Move) => first(&[DROPEFFECT_MOVE]),
            Some(DropKind::Open) => first(&[DROPEFFECT_LINK, DROPEFFECT_COPY]),
            None => DROPEFFECT_NONE,
        };
        (p.x, effect)
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        p: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.files.store(data.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&format()) }.is_ok()), Relaxed);
        self.DragOver(keys, p, effect)
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            let (x, answer) = self.at(p, *effect);
            *effect = answer;
            push(self.window(), Event::DropOver { x });
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        push(self.window(), Event::PointerLeft);
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            let (x, answer) = self.at(p, *effect);
            // We move the files ourselves. Any other answer would make the program they come
            // from delete them.
            *effect = DROPEFFECT_NONE;
            if answer != DROPEFFECT_NONE
                && let Some(data) = data.as_ref()
            {
                let files = read(data)?;
                if !files.is_empty() {
                    FILES.set(files);
                    push(self.window(), Event::Dropped { x });
                }
            }
            push(self.window(), Event::PointerLeft);
        }
        Ok(())
    }
}

unsafe fn read(data: &IDataObject) -> Result<Vec<String>> {
    unsafe {
        let mut medium = data.GetData(&format())?;
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let files = (0..count)
            .map(|i| {
                let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                String::from_utf16_lossy(&name[..n])
            })
            .filter(|f| !f.is_empty())
            .collect();
        ReleaseStgMedium(&mut medium);
        Ok(files)
    }
}

/// Lets the window receive files.
pub(crate) fn accept(window: HWND) -> Result<()> {
    unsafe {
        let _ = OleInitialize(None);
        let target: IDropTarget = Target { window: window.0 as isize, files: Default::default() }.into();
        RegisterDragDrop(window, &target)
    }
}

pub(crate) fn refuse(window: HWND) {
    unsafe {
        let _ = RevokeDragDrop(window);
    }
}
