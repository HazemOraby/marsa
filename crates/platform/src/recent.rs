//! Files an app opened lately, as Windows itself remembers them.
use crate::apps::AppId;
use crate::wide;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::*;
use windows::core::{Interface, PCWSTR, Result};

/// Name and path, newest first.
pub fn files(id: &AppId, most: u32) -> Vec<(String, String)> {
    names(id).iter().filter_map(|n| unsafe { read(n, most) }.ok()).find(|l| !l.is_empty()).unwrap_or_default()
}

/// Under which names Windows may have filed them. Programs without a name of their own
/// are known by their path, with some folders replaced by a number.
fn names(id: &AppId) -> Vec<String> {
    let mut names: Vec<String> = id.model.iter().cloned().collect();
    let Some(exe) = &id.exe else { return names };
    for (variable, folder) in [
        ("ProgramFiles(x86)", "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}"),
        ("ProgramW6432", "{6D809377-6AF0-444B-8957-A3773F02200E}"),
        ("SystemRoot", "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
    ] {
        if let Ok(dir) = std::env::var(variable)
            && let Some(rest) = exe.strip_prefix(&dir.to_lowercase())
        {
            if let Some(system) = rest.strip_prefix(r"\system32\") {
                names.push(format!(r"{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\{system}"));
            }
            names.push(format!("{folder}{rest}"));
        }
    }
    names.push(exe.clone());
    names
}

unsafe fn read(name: &str, most: u32) -> Result<Vec<(String, String)>> {
    unsafe {
        let lists: IApplicationDocumentLists = CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)?;
        let name = wide(name);
        lists.SetAppID(PCWSTR(name.as_ptr()))?;
        let list: IObjectArray = lists.GetList(ADLT_RECENT, most)?;
        let mut files = vec![];
        for i in 0..list.GetCount()? {
            let Ok(item) = list.GetAt::<windows::core::IUnknown>(i) else { continue };
            let Ok(item) = item.cast::<IShellItem>() else { continue };
            let text = |kind| -> Option<String> {
                let raw = item.GetDisplayName(kind).ok()?;
                let text = raw.to_string().ok();
                CoTaskMemFree(Some(raw.0.cast()));
                text.filter(|t| !t.is_empty())
            };
            if let (Some(name), Some(path)) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_DESKTOPABSOLUTEPARSING)) {
                files.push((name, path));
            }
        }
        Ok(files)
    }
}
