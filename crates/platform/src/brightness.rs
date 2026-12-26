//! Screen brightness: WMI for built-in screens, DDC/CI for external ones. Both can take
//! a while, so call this from the worker thread only.
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::Com::*;
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::*;
use windows::core::{BSTR, Error, PCWSTR, Result, w};

#[allow(clippy::large_enum_variant)] // There is only ever one.
pub enum Screen {
    BuiltIn(IWbemServices),
    /// Minimum and maximum of the monitor's own scale.
    External(PHYSICAL_MONITOR, u32, u32),
}

impl Screen {
    pub fn open() -> Option<(Self, f32)> {
        if let Ok(wmi) = connect()
            && let Ok(percent) = read_builtin(&wmi)
        {
            return Some((Self::BuiltIn(wmi), percent as f32 / 100.0));
        }
        open_external()
    }

    pub fn set(&self, level: f32) {
        let level = level.clamp(0.0, 1.0);
        match self {
            Self::BuiltIn(wmi) => {
                let _ = write_builtin(wmi, (level * 100.0).round() as u8);
            }
            Self::External(monitor, min, max) => unsafe {
                // The structure is packed, so copy the handle out first.
                let handle = monitor.hPhysicalMonitor;
                SetMonitorBrightness(handle, min + ((max - min) as f32 * level).round() as u32);
            },
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        if let Self::External(monitor, ..) = self {
            unsafe {
                let _ = DestroyPhysicalMonitors(&[*monitor]);
            }
        }
    }
}

fn connect() -> Result<IWbemServices> {
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let empty = BSTR::new();
        let wmi = locator.ConnectServer(&BSTR::from(r"ROOT\WMI"), &empty, &empty, &empty, 0, &empty, None)?;
        CoSetProxyBlanket(
            &wmi,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )?;
        Ok(wmi)
    }
}

unsafe fn first(wmi: &IWbemServices, query: &str) -> Result<IWbemClassObject> {
    unsafe {
        let found = wmi.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(query),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;
        let mut row = [None];
        let mut n = 0;
        found.Next(3000, &mut row, &mut n).ok()?;
        row[0].take().ok_or_else(Error::empty)
    }
}

unsafe fn field(object: &IWbemClassObject, name: PCWSTR) -> Result<VARIANT> {
    let mut value = VARIANT::default();
    unsafe { object.Get(name, 0, &mut value, None, None)? };
    Ok(value)
}

fn read_builtin(wmi: &IWbemServices) -> Result<u32> {
    unsafe {
        let row = first(wmi, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active = TRUE")?;
        u32::try_from(&field(&row, w!("CurrentBrightness"))?)
    }
}

fn write_builtin(wmi: &IWbemServices, percent: u8) -> Result<()> {
    unsafe {
        let row = first(wmi, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active = TRUE")?;
        let path = BSTR::try_from(&field(&row, w!("__PATH"))?)?;
        let mut class = None;
        let name = BSTR::from("WmiMonitorBrightnessMethods");
        wmi.GetObject(&name, WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut class), None)?;
        let mut signature = None;
        class.ok_or_else(Error::empty)?.GetMethod(w!("WmiSetBrightness"), 0, &mut signature, std::ptr::null_mut())?;
        let input = signature.ok_or_else(Error::empty)?.SpawnInstance(0)?;
        // WMI passes 32-bit numbers as signed ones.
        input.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
        input.Put(w!("Brightness"), 0, &VARIANT::from(percent), 0)?;
        wmi.ExecMethod(&path, &BSTR::from("WmiSetBrightness"), WBEM_GENERIC_FLAG_TYPE(0), None, &input, None, None)
    }
}

fn open_external() -> Option<(Screen, f32)> {
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut count = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count).ok()?;
        let mut all = vec![PHYSICAL_MONITOR::default(); count as usize];
        GetPhysicalMonitorsFromHMONITOR(monitor, &mut all).ok()?;
        let mut rest = all.into_iter();
        let screen = rest.next()?;
        for other in rest {
            let _ = DestroyPhysicalMonitors(&[other]);
        }
        let (mut min, mut now, mut max) = (0, 0, 0);
        let handle = screen.hPhysicalMonitor;
        let ok = GetMonitorBrightness(handle, &mut min, &mut now, &mut max) != 0;
        let screen = Screen::External(screen, min, max);
        (ok && max > min).then(|| (screen, now.saturating_sub(min) as f32 / (max - min) as f32))
    }
}
