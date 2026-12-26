//! How busy the whole computer is.
use std::time::Instant;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    /// Percent.
    pub cpu: u8,
    pub ram: u8,
    /// Bytes per second.
    pub down: u64,
    pub up: u64,
}

/// Compares each reading with the one before.
#[derive(Default)]
pub struct Meter {
    /// Idle and total CPU time.
    cpu: (u64, u64),
    net: Option<(Instant, u64, u64)>,
    adapters: Option<(Instant, Vec<u32>)>,
}

impl Meter {
    pub fn read(&mut self) -> Reading {
        let mut out = Reading::default();
        unsafe {
            let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
            if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_ok() {
                let n = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
                // Kernel time contains the idle time.
                let now = (n(idle), n(kernel) + n(user));
                let (idle, total) = (now.0 - self.cpu.0.min(now.0), now.1 - self.cpu.1.min(now.1));
                out.cpu = (100 * total.saturating_sub(idle)).checked_div(total).unwrap_or(0).min(100) as u8;
                self.cpu = now;
            }
            let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut memory).is_ok() {
                out.ram = memory.dwMemoryLoad.min(100) as u8;
            }
        }
        // New ones, such as a phone sharing its connection, appear after a while.
        if self.adapters.as_ref().is_none_or(|a| a.0.elapsed().as_secs() > 60) {
            self.adapters = Some((Instant::now(), adapters()));
        }
        if let Some((_, adapters)) = &self.adapters {
            let (down, up) = traffic(adapters);
            let now = Instant::now();
            if let Some((then, d, u)) = self.net {
                let seconds = (now - then).as_secs_f64().max(0.1);
                out.down = (down.saturating_sub(d) as f64 / seconds) as u64;
                out.up = (up.saturating_sub(u) as f64 / seconds) as u64;
            }
            self.net = Some((now, down, up));
        }
        out
    }
}

/// Real network adapters. Asking for these alone is much cheaper than for all.
fn adapters() -> Vec<u32> {
    unsafe {
        let mut table = std::ptr::null_mut();
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return vec![];
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        // Bit 0: hardware. Bit 1: a filter that counts the same bytes again.
        let real = rows.iter().filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 3 == 1);
        let list = real.map(|r| r.InterfaceIndex).collect();
        FreeMibTable(table.cast());
        list
    }
}

/// Bytes received and sent by these adapters since the start.
fn traffic(adapters: &[u32]) -> (u64, u64) {
    adapters.iter().fold((0, 0), |sum, index| {
        let mut row = MIB_IF_ROW2 { InterfaceIndex: *index, ..Default::default() };
        match unsafe { GetIfEntry2(&mut row) }.0 {
            0 => (sum.0 + row.InOctets, sum.1 + row.OutOctets),
            _ => sum,
        }
    })
}

/// Seconds since Windows started.
pub fn uptime() -> u64 {
    unsafe { GetTickCount64() / 1000 }
}

/// The name the user signs in with.
pub fn user_name() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}
