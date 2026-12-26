//! Bluetooth devices: listing, connecting headphones and speakers, simple pairing.
//! Everything here can take seconds, so it runs on worker threads only.
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice, BluetoothMajorClass};
use windows::Devices::Enumeration::*;
use windows::Foundation::Collections::IIterable;
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_ContainerId, PKEY_Device_FriendlyName};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::*;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToGUID, PropVariantToStringAlloc};
use windows::Win32::System::Com::*;
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, h};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    /// Headphones and speakers, which we can connect. Mice, keyboards and phones connect
    /// by themselves when they are switched on.
    pub audio: bool,
    /// The same for every function of one physical device.
    container: Option<GUID>,
}

impl Device {
    /// Made up, for design previews.
    pub fn example(name: &str, connected: bool, audio: bool, paired: bool) -> Self {
        Self { id: String::new(), name: name.into(), paired, connected, audio, container: None }
    }
}

const CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
const CONTAINER: &HSTRING = h!("System.Devices.Aep.ContainerId");

/// Paired devices, or with `false` the ones nearby that want to be paired. Searching
/// nearby takes several seconds.
pub fn devices(paired: bool) -> Vec<Device> {
    let ends = audio_ends();
    let filters = [
        BluetoothDevice::GetDeviceSelectorFromPairingState(paired),
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(paired),
    ];
    let mut found: Vec<Device> = vec![];
    for filter in filters.into_iter().flatten() {
        for d in query(&filter).unwrap_or_default() {
            let container = property(&d, CONTAINER).and_then(|v| v.GetGuid().ok());
            let id = d.Id().map(|s| s.to_string_lossy()).unwrap_or_default();
            let name = d.Name().map(|s| s.to_string_lossy()).unwrap_or_default();
            let audio = !name.is_empty() && (ends.iter().any(|e| e.is_of(&name, container)) || calls_itself_audio(&id));
            let device = Device {
                id,
                name,
                paired,
                connected: property(&d, CONNECTED).and_then(|v| v.GetBoolean().ok()) == Some(true),
                audio,
                container,
            };
            if device.name.trim().is_empty() {
                continue;
            }
            // Many devices speak both kinds of Bluetooth and would show up twice.
            let same = |o: &&mut Device| o.name == device.name || (o.container.is_some() && o.container == container);
            match found.iter_mut().find(same) {
                Some(o) => {
                    o.connected |= device.connected;
                    o.audio |= device.audio;
                }
                None => found.push(device),
            }
        }
    }
    found.sort_by_key(|d| (!d.connected, !d.audio, d.name.to_lowercase()));
    found
}

fn query(filter: &HSTRING) -> Result<Vec<DeviceInformation>> {
    let wanted = IIterable::from(vec![CONNECTED.clone(), CONTAINER.clone()]);
    let all = DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(filter, &wanted)?.join()?;
    Ok(all.into_iter().collect())
}

fn property(d: &DeviceInformation, name: &HSTRING) -> Option<IPropertyValue> {
    d.Properties().ok()?.Lookup(name).ok()?.cast().ok()
}

/// One audio function of a Bluetooth device. Windows keeps them for paired headphones even
/// while these are away.
struct AudioEnd {
    container: Option<GUID>,
    /// Such as "Headphones (Name of the device)".
    name: String,
    /// Connects and disconnects. Missing if the driver does not offer it right now.
    control: Option<IKsControl>,
}

impl AudioEnd {
    fn is_of(&self, name: &str, container: Option<GUID>) -> bool {
        (container.is_some() && container == self.container) || self.name.contains(name)
    }
}

fn audio_ends() -> Vec<AudioEnd> {
    let mut found = vec![];
    let mut look = || -> Result<()> {
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let ends = all.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL))?;
            for i in 0..ends.GetCount()? {
                // Endpoints of removed hardware fail here; the others still count.
                if let Ok(end) = ends.Item(i)
                    && let Ok(Some(end)) = audio_end(&all, &end)
                {
                    found.push(end);
                }
            }
        }
        Ok(())
    };
    let _ = look();
    found
}

unsafe fn audio_end(all: &IMMDeviceEnumerator, end: &IMMDevice) -> Result<Option<AudioEnd>> {
    unsafe {
        let topology: IDeviceTopology = end.Activate(CLSCTX_ALL, None)?;
        let other = topology.GetConnector(0)?.GetDeviceIdConnectedTo()?;
        let path = other.to_string().unwrap_or_default().to_lowercase();
        let control = all.GetDevice(PCWSTR(other.0)).and_then(|d| d.Activate(CLSCTX_ALL, None)).ok();
        CoTaskMemFree(Some(other.0.cast()));
        if !path.contains("bth") {
            return Ok(None);
        }
        let store = end.OpenPropertyStore(STGM_READ)?;
        let read = |key: &PROPERTYKEY| store.GetValue(key).ok();
        let container = read(&PKEY_Device_ContainerId).and_then(|mut v| {
            let id = PropVariantToGUID(&v).ok();
            let _ = PropVariantClear(&mut v);
            id
        });
        let name = read(&PKEY_Device_FriendlyName).and_then(|mut v| {
            let text = PropVariantToStringAlloc(&v).ok();
            let _ = PropVariantClear(&mut v);
            let text = text?;
            let name = text.to_string().ok();
            CoTaskMemFree(Some(text.0.cast()));
            name
        });
        Ok(Some(AudioEnd { container, name: name.unwrap_or_default(), control }))
    }
}

/// Headphones, speakers and headsets say so themselves.
fn calls_itself_audio(id: &str) -> bool {
    let class = || -> Result<BluetoothMajorClass> {
        BluetoothDevice::FromIdAsync(&HSTRING::from(id))?.join()?.ClassOfDevice()?.MajorClass()
    };
    class().is_ok_and(|c| c == BluetoothMajorClass::AudioVideo)
}

/// How many audio functions of a device can be asked to connect, for the tests.
pub fn reachable_functions(device: &Device) -> (usize, usize) {
    let ends = audio_ends();
    let mine = || ends.iter().filter(|e| e.is_of(&device.name, device.container));
    (mine().filter(|e| e.control.is_some()).count(), mine().count())
}

/// Connects or disconnects headphones and waits for the result. Returns whether the
/// device ended up in the wanted state.
pub fn connect(device: &Device, on: bool) -> bool {
    let request = if on { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT };
    let ends = audio_ends();
    let mine = ends.iter().filter(|e| e.is_of(&device.name, device.container));
    let mut asked = false;
    for control in mine.filter_map(|e| e.control.as_ref()) {
        let property = KSIDENTIFIER {
            Anonymous: KSIDENTIFIER_0 {
                Anonymous: KSIDENTIFIER_0_0 {
                    Set: KSPROPSETID_BtAudio,
                    Id: request.0 as u32,
                    Flags: KSPROPERTY_TYPE_GET,
                },
            },
        };
        let size = size_of::<KSIDENTIFIER>() as u32;
        let mut returned = 0;
        unsafe {
            asked |= control.KsProperty(&property, size, std::ptr::null_mut(), 0, &mut returned).is_ok();
        }
    }
    let start = Instant::now();
    while asked && start.elapsed() < Duration::from_secs(12) {
        std::thread::sleep(Duration::from_millis(500));
        if devices(true).iter().any(|d| d.id == device.id && d.connected == on) {
            return true;
        }
    }
    false
}

/// Pairs devices that need no code. Codes have to be compared by a person, so for those
/// this returns false and Windows' own page takes over.
pub fn pair(id: &str) -> bool {
    let attempt = || -> Result<bool> {
        let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.join()?;
        let custom = info.Pairing()?.Custom()?;
        let token = custom.PairingRequested(&TypedEventHandler::new(
            |_, args: windows::core::Ref<DevicePairingRequestedEventArgs>| {
                if let Some(args) = args.as_ref()
                    && args.PairingKind()? == DevicePairingKinds::ConfirmOnly
                {
                    args.Accept()?;
                }
                Ok(())
            },
        ))?;
        let result = custom.PairAsync(DevicePairingKinds::ConfirmOnly)?.join()?;
        custom.RemovePairingRequested(token)?;
        let status = result.Status()?;
        Ok(status == DevicePairingResultStatus::Paired || status == DevicePairingResultStatus::AlreadyPaired)
    };
    attempt().unwrap_or(false)
}
