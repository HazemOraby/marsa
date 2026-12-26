//! Which apps exist and which windows they have open.
use crate::wide;
use marsa_core::layout::Rect;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PCWSTR, PWSTR, w};

const APPS_FOLDER: &str = r"shell:AppsFolder\";

/// How Windows tells apps apart. Everything is lower case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppId {
    pub model: Option<String>,
    pub exe: Option<String>,
}

impl AppId {
    /// The exact app, which also separates web apps from the browser that runs them.
    pub fn same_model(&self, other: &Self) -> bool {
        self.model.is_some() && self.model == other.model
    }

    pub fn same_exe(&self, other: &Self) -> bool {
        self.exe.is_some() && self.exe == other.exe
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// Shortcut, program or `shell:AppsFolder\...`; used for the icon and for launching.
    pub path: String,
    pub name: String,
    pub id: AppId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub handle: isize,
    pub id: AppId,
}

unsafe fn take(text: PWSTR) -> Option<String> {
    unsafe {
        let s = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        s.filter(|s| !s.is_empty())
    }
}

unsafe fn model_of(store: &IPropertyStore) -> Option<String> {
    unsafe {
        let mut value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = PropVariantToStringAlloc(&value).ok();
        let _ = PropVariantClear(&mut value);
        take(text?).map(|s| s.to_lowercase())
    }
}

fn windows_dir() -> String {
    std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())
}

impl App {
    /// `None` if the app no longer exists.
    pub fn from_path(path: &str) -> Option<Self> {
        unsafe {
            let text = wide(path);
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(text.as_ptr()), None).ok()?;
            let mut name = take(item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?)?;
            for ending in [".lnk", ".exe"] {
                if name.to_lowercase().ends_with(ending) {
                    name.truncate(name.len() - ending.len());
                }
            }
            let lower = path.to_lowercase();
            let mut id = AppId::default();
            if let Some(model) = lower.strip_prefix(&APPS_FOLDER.to_lowercase()) {
                id.model = Some(model.into());
            } else if lower.ends_with(".lnk") {
                id.exe = link_target(&text);
                id.model = SHGetPropertyStoreFromParsingName(PCWSTR(text.as_ptr()), None, GPS_DEFAULT)
                    .ok()
                    .and_then(|s: IPropertyStore| model_of(&s));
            } else {
                id.exe = Some(lower);
                name = program_title(path).unwrap_or(name);
            }
            // The File Explorer shortcut names no program.
            if id.model.as_deref() == Some("microsoft.windows.explorer") {
                id.exe = Some(format!(r"{}\explorer.exe", windows_dir()).to_lowercase());
            }
            Some(Self { path: path.into(), name, id })
        }
    }

    /// The app behind a window that is not pinned.
    pub fn from_window(id: &AppId) -> Option<Self> {
        let model = id.model.as_ref().and_then(|m| Self::from_path(&format!("{APPS_FOLDER}{m}")));
        let mut app = model.or_else(|| Self::from_path(id.exe.as_ref()?))?;
        app.id = id.clone();
        if id.exe.as_ref().is_some_and(|e| e.ends_with(r"\explorer.exe")) {
            app.name = "File Explorer".into();
        }
        Some(app)
    }

    pub fn launch(&self) {
        let path = wide(&self.path);
        unsafe {
            ShellExecuteW(None, None, PCWSTR(path.as_ptr()), None, None, SW_SHOWNORMAL);
        }
    }
}

unsafe fn link_target(path: &[u16]) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(PCWSTR(path.as_ptr()), STGM_READ).ok()?;
        let mut target = [0u16; 1024];
        link.GetPath(&mut target, core::ptr::null_mut(), 0).ok()?;
        let end = target.iter().position(|&c| c == 0)?;
        Some(String::from_utf16_lossy(&target[..end]).to_lowercase()).filter(|s| !s.is_empty())
    }
}

/// "Visual Studio Code" rather than "Code".
unsafe fn program_title(path: &str) -> Option<String> {
    unsafe {
        let path = wide(path);
        let store: IPropertyStore = SHGetPropertyStoreFromParsingName(PCWSTR(path.as_ptr()), None, GPS_DEFAULT).ok()?;
        let mut value = store.GetValue(&windows::Win32::Storage::EnhancedStorage::PKEY_FileDescription).ok()?;
        let text = PropVariantToStringAlloc(&value).ok();
        let _ = PropVariantClear(&mut value);
        take(text?).map(|s| s.trim().trim_end_matches(".exe").to_string()).filter(|s| !s.is_empty())
    }
}

/// The user's own taskbar pins, or a few basics if there are none.
pub fn suggested_pins() -> Vec<String> {
    let mut pins = vec![];
    if let Some(data) = std::env::var_os("APPDATA") {
        let dir = PathBuf::from(data).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
        let links = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
        pins.extend(
            links
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
                .map(|p| p.to_string_lossy().into_owned()),
        );
    }
    pins.sort_by_key(|p| p.to_lowercase());
    let explorer = |p: &String| p.to_lowercase().ends_with("file explorer.lnk");
    match pins.iter().position(explorer) {
        Some(i) => pins[..=i].rotate_right(1),
        None => pins.insert(0, format!(r"{}\explorer.exe", windows_dir())),
    }
    pins.truncate(12);
    if pins.len() < 3 {
        pins.push(format!(r"{APPS_FOLDER}MSEdge"));
        pins.push(format!(
            r"{APPS_FOLDER}windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"
        ));
    }
    pins
}

/// Windows that belong in a dock, front to back.
pub fn open_windows() -> Vec<Window> {
    unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe {
            if let Some(w) = app_window(hwnd) {
                (*(list.0 as *mut Vec<Window>)).push(w);
            }
        }
        true.into()
    }
    let mut list = vec![];
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM(&raw mut list as isize));
    }
    list
}

/// All top-level windows from front to back, without finding out what they are.
pub fn stacking_order() -> Vec<isize> {
    unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                (*(list.0 as *mut Vec<isize>)).push(hwnd.0 as isize);
            }
        }
        true.into()
    }
    let mut list = vec![];
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM(&raw mut list as isize));
    }
    list
}

/// Finding out an app's identity is slow, and it settles soon after a window opens.
fn identity(hwnd: HWND, pid: u32) -> AppId {
    type Known = HashMap<(isize, u32), (AppId, Instant)>;
    thread_local!(static KNOWN: RefCell<Known> = RefCell::default());
    const SETTLED: Duration = Duration::from_secs(5);
    let key = (hwnd.0 as isize, pid);
    KNOWN.with_borrow_mut(|known| {
        if let Some((id, first_seen)) = known.get(&key)
            && first_seen.elapsed() > SETTLED
        {
            return id.clone();
        }
        unsafe {
            let model = SHGetPropertyStoreForWindow(hwnd).ok().and_then(|s: IPropertyStore| model_of(&s));
            let (exe, package) = process(pid);
            // Store apps share one host program, which says nothing about the app.
            let exe = exe.filter(|e| !e.ends_with(r"\applicationframehost.exe"));
            let id = AppId { model: model.or(package), exe };
            if known.len() > 300 {
                known.clear();
            }
            let first_seen = known.get(&key).map_or_else(Instant::now, |k| k.1);
            known.insert(key, (id.clone(), first_seen));
            id
        }
    })
}

unsafe fn app_window(hwnd: HWND) -> Option<Window> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 || is_cloaked(hwnd) {
            return None;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid());
        let forced = style & WS_EX_APPWINDOW.0 != 0;
        if !forced && (owned || style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0) {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == std::process::id() || is_desktop(hwnd) {
            return None;
        }
        let id = identity(hwnd, pid);
        if id.model.is_none() && id.exe.is_none() {
            return None;
        }
        Some(Window { handle: hwnd.0 as isize, id })
    }
}

/// Program path, and the app id of store apps such as Notepad.
unsafe fn process(pid: u32) -> (Option<String>, Option<String>) {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return (None, None) };
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
        let exe = ok.is_ok().then(|| String::from_utf16_lossy(&path[..len as usize]).to_lowercase());
        let mut id = [0u16; 256];
        let mut n = id.len() as u32;
        let packaged = GetApplicationUserModelId(process, &mut n, Some(PWSTR(id.as_mut_ptr()))).is_ok();
        let _ = CloseHandle(process);
        let model = packaged.then(|| String::from_utf16_lossy(&id[..n.saturating_sub(1) as usize]).to_lowercase());
        (exe, model)
    }
}

/// Hidden by Windows itself, such as suspended store apps and other virtual desktops.
unsafe fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
    }
    cloaked != 0
}

unsafe fn is_desktop(hwnd: HWND) -> bool {
    let mut name = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut name) } as usize;
    let name = String::from_utf16_lossy(&name[..len]);
    name == "Progman" || name == "WorkerW" || name.starts_with("Shell_") || name.starts_with("XamlExplorerHost")
}

fn hwnd(handle: isize) -> HWND {
    HWND(handle as _)
}

/// The app the user is working in. `None` on the desktop and for our own windows.
pub fn active_id() -> Option<AppId> {
    unsafe { app_window(GetForegroundWindow()).map(|w| w.id) }
}

pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

pub fn is_minimized(handle: isize) -> bool {
    unsafe { IsIconic(hwnd(handle)).as_bool() }
}

pub fn activate(handle: isize) {
    unsafe {
        if is_minimized(handle) {
            let _ = ShowWindowAsync(hwnd(handle), SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd(handle));
    }
}

/// Brings a window forward although the last key press went to another program.
pub fn switch_to(handle: isize) {
    crate::keyhook::press_nothing();
    activate(handle);
}

pub fn minimize(handle: isize) {
    unsafe {
        let _ = ShowWindowAsync(hwnd(handle), SW_MINIMIZE);
    }
}

/// Asks politely, so the app can still offer to save.
pub fn close(handle: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(handle)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    Free,
    /// A normal or maximized window reaches into the dock's area.
    Window,
    /// A game or video fills the whole monitor.
    Fullscreen,
}

/// The user looks at the desktop itself.
pub fn desktop_in_front() -> bool {
    unsafe {
        let w = GetForegroundWindow();
        !w.is_invalid() && is_desktop(w)
    }
}

/// The monitor that a game or video fills right now.
pub fn fullscreen_monitor() -> Option<isize> {
    let monitor = crate::window::monitor_of(foreground());
    (cover(monitor.full) == Cover::Fullscreen).then_some(monitor.id)
}

/// What the active window does to this area of the screen.
pub fn cover(area: Rect) -> Cover {
    unsafe {
        let window = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        if window.is_invalid()
            || pid == std::process::id()
            || is_desktop(window)
            || is_cloaked(window)
            || !IsWindowVisible(window).as_bool()
            || IsIconic(window).as_bool()
        {
            return Cover::Free;
        }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32)
            .is_err()
        {
            return Cover::Free;
        }
        let middle = POINT { x: area.x + area.w / 2, y: area.y + area.h / 2 };
        let monitor = MonitorFromPoint(middle, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let m = info.rcMonitor;
        let fills = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
        if fills && !IsZoomed(window).as_bool() {
            Cover::Fullscreen
        } else if r.left < area.x + area.w && r.right > area.x && r.top < area.y + area.h && r.bottom > area.y {
            Cover::Window
        } else {
            Cover::Free
        }
    }
}

/// Class name of the taskbar window.
pub(crate) const TASKBAR: PCWSTR = w!("Shell_TrayWnd");
