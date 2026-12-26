//! System preferences the shell must respect (reduced motion, battery saver, ...).
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effects {
    pub transparency_enabled: bool,
    pub animations_enabled: bool,
    pub high_contrast: bool,
    pub battery_saver: bool,
}

impl Effects {
    pub fn read() -> Self {
        let mut anim = BOOL(1);
        let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
        let mut power = SYSTEM_POWER_STATUS::default();
        // On failure each value keeps its harmless default.
        unsafe {
            let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
            let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut anim).cast()), none);
            let _ = SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some((&raw mut hc).cast()), none);
            let _ = GetSystemPowerStatus(&mut power);
        }
        let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        Self {
            transparency_enabled: read_dword(HKEY_CURRENT_USER, key, w!("EnableTransparency")) != Some(0),
            animations_enabled: anim.as_bool(),
            high_contrast: hc.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0,
            battery_saver: power.SystemStatusFlag == 1,
        }
    }

    pub fn frosted(&self) -> bool {
        self.transparency_enabled && !self.high_contrast && !self.battery_saver
    }
}

pub(crate) fn read_dword(root: HKEY, key: PCWSTR, value: PCWSTR) -> Option<u32> {
    let (mut data, mut len) = (0u32, 4u32);
    let r =
        unsafe { RegGetValueW(root, key, value, RRF_RT_REG_DWORD, None, Some((&raw mut data).cast()), Some(&mut len)) };
    r.is_ok().then_some(data)
}

pub fn windows_build() -> u32 {
    let mut buf = [0u16; 16];
    let mut len = size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if r.is_err() {
        return 0;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).parse().unwrap_or(0)
}
