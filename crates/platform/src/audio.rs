//! Volume of the default speakers.
use crate::event::Notifier;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::{Result, implement};

pub struct Speakers(IAudioEndpointVolume);

impl Speakers {
    pub fn open() -> Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            Ok(Self(devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)?))
        }
    }

    /// 0-1, as shown by Windows; 0 while muted.
    pub fn volume(&self) -> f32 {
        unsafe {
            if self.0.GetMute().is_ok_and(|m| m.as_bool()) {
                return 0.0;
            }
            self.0.GetMasterVolumeLevelScalar().unwrap_or(0.0)
        }
    }

    pub fn set_volume(&self, volume: f32) {
        unsafe {
            let _ = self.0.SetMasterVolumeLevelScalar(volume.clamp(0.0, 1.0), std::ptr::null());
            let _ = self.0.SetMute(volume <= 0.0, std::ptr::null());
        }
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct Listener(Notifier);

impl IAudioEndpointVolumeCallback_Impl for Listener_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.0.volume_changed();
        Ok(())
    }
}

/// Reports volume changes from the keyboard and from other programs.
pub struct VolumeWatch {
    pub speakers: Speakers,
    listener: IAudioEndpointVolumeCallback,
}

impl VolumeWatch {
    pub fn start(ui: Notifier) -> Result<Self> {
        let speakers = Speakers::open()?;
        let listener: IAudioEndpointVolumeCallback = Listener(ui).into();
        unsafe { speakers.0.RegisterControlChangeNotify(&listener)? };
        Ok(Self { speakers, listener })
    }
}

impl Drop for VolumeWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = self.speakers.0.UnregisterControlChangeNotify(&self.listener);
        }
    }
}
