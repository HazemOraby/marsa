//! Built-in resource monitor: this process's memory and CPU time.
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;

#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    /// The "Memory" figure Task Manager shows.
    pub private_working_set: usize,
    pub private_commit: usize,
    pub cpu_seconds: f64,
}

impl Usage {
    pub fn read() -> Self {
        unsafe {
            let me = GetCurrentProcess();
            let mut mem = PROCESS_MEMORY_COUNTERS_EX2 {
                cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
                ..Default::default()
            };
            let _ = GetProcessMemoryInfo(me, (&raw mut mem).cast(), mem.cb);
            let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
            let _ = GetProcessTimes(me, &mut created, &mut exited, &mut kernel, &mut user);
            let secs = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7;
            Self {
                private_working_set: mem.PrivateWorkingSetSize,
                private_commit: mem.PrivateUsage,
                cpu_seconds: secs(kernel) + secs(user),
            }
        }
    }
}

pub fn mb(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}
