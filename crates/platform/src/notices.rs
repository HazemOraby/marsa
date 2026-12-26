//! Counts notifications. Only who sent them and when is read, never what they say.
use windows::UI::Notifications::Management::*;
use windows::UI::Notifications::NotificationKinds;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::core::Result;

/// App id in lower case and arrival time.
pub type Notice = (String, i64);

/// `None` if Windows or the user does not allow it.
pub fn waiting() -> Option<Vec<Notice>> {
    read().ok().flatten()
}

fn read() -> Result<Option<Vec<Notice>>> {
    let listener = UserNotificationListener::Current()?;
    let allowed = UserNotificationListenerAccessStatus::Allowed;
    if listener.GetAccessStatus()? != allowed && listener.RequestAccessAsync()?.join()? != allowed {
        return Ok(None);
    }
    let mut out = vec![];
    for n in listener.GetNotificationsAsync(NotificationKinds::Toast)?.join()? {
        // Some senders have been uninstalled meanwhile.
        if let (Ok(id), Ok(time)) = (n.AppInfo().and_then(|a| a.AppUserModelId()), n.CreationTime()) {
            out.push((id.to_string_lossy().to_lowercase(), time.universal_time));
        }
    }
    Ok(Some(out))
}

/// Changes whenever Windows stores something about notifications. Reading them all takes far
/// longer than looking at this.
pub fn stamp() -> Option<(std::time::SystemTime, u64)> {
    let dir = std::env::var_os("LOCALAPPDATA")?;
    let file = std::path::PathBuf::from(dir).join(r"Microsoft\Windows\Notifications\wpndatabase.db-wal");
    let info = std::fs::metadata(file).ok()?;
    Some((info.modified().ok()?, info.len()))
}

/// On the same scale as the arrival times.
pub fn now() -> i64 {
    let t: FILETIME = unsafe { GetSystemTimeAsFileTime() };
    (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64
}

/// Many apps put the number of unread messages into their title: "(3) Inbox".
pub fn count_in(title: &str) -> u32 {
    let inside = title.trim_start().strip_prefix('(').and_then(|t| t.split_once(')')).map(|t| t.0);
    inside.and_then(|n| n.trim_end_matches('+').parse().ok()).unwrap_or(0)
}
