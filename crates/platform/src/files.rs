//! Downloads, the Recycle Bin, and what happens to files dropped on the dock.
use crate::wide;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::{PCWSTR, Result};

const DRIVE_FIXED: u32 = 3;
/// The Recycle Bin, as the shell calls it.
pub const BIN: &str = "shell:RecycleBinFolder";

pub fn downloads() -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0.cast()));
        path.map(PathBuf::from).filter(|p| p.is_dir())
    }
}

/// Name and path, newest first. Leaves out files that are still being downloaded.
pub fn newest(dir: &Path, most: usize) -> Vec<(String, String)> {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    let unfinished = |name: &str| [".crdownload", ".part", ".tmp", ".partial"].iter().any(|e| name.ends_with(e));
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let info = e.metadata().ok()?;
            let name = e.file_name().to_string_lossy().into_owned();
            let fine = info.file_attributes() & HIDDEN_OR_SYSTEM == 0 && !unfinished(&name.to_lowercase());
            fine.then_some((info.modified().ok()?, name, e.path().to_string_lossy().into_owned()))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.into_iter().take(most).map(|(_, name, path)| (name, path)).collect()
}

/// Things in the Recycle Bin.
pub fn in_bin() -> i64 {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(None, &mut info).map_or(0, |_| info.i64NumItems) }
}

/// Changes whenever something enters or leaves a Recycle Bin. Much cheaper than counting.
pub fn bin_stamp() -> Vec<SystemTime> {
    let drives = unsafe { GetLogicalDrives() };
    let mut stamps = vec![];
    for letter in (0..26u8).filter(|i| drives >> i & 1 != 0).map(|i| (b'A' + i) as char) {
        let root = format!(r"{letter}:\");
        let text = wide(&root);
        // Others may be slow or asleep.
        if unsafe { GetDriveTypeW(PCWSTR(text.as_ptr())) } != DRIVE_FIXED {
            continue;
        }
        let users = std::fs::read_dir(format!("{root}$Recycle.Bin")).into_iter().flatten().flatten();
        stamps.extend(users.filter_map(|u| std::fs::metadata(u.path()).ok()?.modified().ok()));
    }
    stamps
}

/// Windows asks before anything is lost.
pub fn empty_bin() {
    run(|| unsafe {
        let _ = SHEmptyRecycleBinW(None, None, 0);
    });
}

/// Moves files to the Recycle Bin. Where there is none, Windows asks before deleting.
pub fn recycle(files: Vec<String>) {
    run(move || {
        let flags = FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FILEOPERATION_FLAGS(FOFX_RECYCLEONDELETE.0);
        let _ = operate(&files, flags, |all, file| unsafe { all.DeleteItem(file, None) });
    });
}

/// Moves files into a folder. Windows asks if a name is taken.
pub fn move_to(files: Vec<String>, folder: PathBuf) {
    run(move || unsafe {
        let files: Vec<String> = files.into_iter().filter(|f| Path::new(f).parent() != Some(&folder)).collect();
        let path = wide(&folder.to_string_lossy());
        let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None) else { return };
        let _ = operate(&files, FOF_ALLOWUNDO, |all, file| all.MoveItem(file, &folder, None, None));
    });
}

/// Opens files in a program that need not be their usual one.
pub fn open_with(program: &str, files: &[String]) {
    let arguments: Vec<String> = files.iter().map(|f| format!("\"{f}\"")).collect();
    crate::system::open(program, &arguments.join(" "));
}

fn operate(
    files: &[String],
    flags: FILEOPERATION_FLAGS,
    add: impl Fn(&IFileOperation, &IShellItem) -> Result<()>,
) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    unsafe {
        let all: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        all.SetOperationFlags(flags)?;
        for file in files {
            let path = wide(file);
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
            add(&all, &item)?;
        }
        all.PerformOperations()
    }
}

/// On a thread of its own, because Windows may show questions and progress.
fn run(work: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        work();
        if started {
            CoUninitialize();
        }
    });
}

pub fn open_task_manager() {
    crate::system::open("taskmgr.exe", "");
}
