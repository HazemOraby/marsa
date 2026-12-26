//! Wi-Fi networks: listing and connecting. For worker threads only.
use crate::wide;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::NetworkManagement::WiFi::*;
use windows::core::{GUID, PCWSTR};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub name: String,
    /// 0-100
    pub signal: u32,
    pub secured: bool,
    /// Windows already knows the password.
    pub known: bool,
    pub connected: bool,
    /// Company networks ask for more than a password.
    pub simple: bool,
    wpa3: bool,
}

impl Network {
    /// Made up, for design previews.
    pub fn example(name: &str) -> Self {
        Self { name: name.into(), signal: 80, secured: true, known: false, connected: false, simple: true, wpa3: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Windows only lists networks for programs that may use the location.
    NeedsLocation,
    NoAdapter,
}

struct Client {
    handle: HANDLE,
    adapter: GUID,
}

impl Client {
    fn open() -> Result<Self, Problem> {
        unsafe {
            let (mut version, mut handle) = (0, HANDLE::default());
            if WlanOpenHandle(2, None, &mut version, &mut handle) != 0 {
                return Err(Problem::NoAdapter);
            }
            let mut client = Self { handle, adapter: GUID::zeroed() };
            let mut list = std::ptr::null_mut();
            if WlanEnumInterfaces(handle, None, &mut list) != 0 || list.is_null() {
                return Err(Problem::NoAdapter);
            }
            let found = (*list).dwNumberOfItems > 0;
            if found {
                client.adapter = (*list).InterfaceInfo[0].InterfaceGuid;
            }
            WlanFreeMemory(list.cast());
            if found { Ok(client) } else { Err(Problem::NoAdapter) }
        }
    }

    fn list(&self) -> Result<Vec<Network>, Problem> {
        unsafe {
            let mut list = std::ptr::null_mut();
            let error = WlanGetAvailableNetworkList(self.handle, &self.adapter, 0, None, &mut list);
            if error == ERROR_ACCESS_DENIED.0 {
                return Err(Problem::NeedsLocation);
            }
            let mut found: Vec<Network> = vec![];
            if error != 0 || list.is_null() {
                return Ok(found);
            }
            let raw = std::slice::from_raw_parts((*list).Network.as_ptr(), (*list).dwNumberOfItems as usize);
            for n in raw {
                let ssid = &n.dot11Ssid.ucSSID[..(n.dot11Ssid.uSSIDLength as usize).min(32)];
                let name = String::from_utf8_lossy(ssid).into_owned();
                if name.trim_matches('\0').is_empty() {
                    continue;
                }
                let auth = n.dot11DefaultAuthAlgorithm;
                let network = Network {
                    name,
                    signal: n.wlanSignalQuality,
                    secured: n.bSecurityEnabled.as_bool(),
                    known: n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0,
                    connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    simple: [DOT11_AUTH_ALGO_80211_OPEN, DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA3_SAE]
                        .contains(&auth),
                    wpa3: auth == DOT11_AUTH_ALGO_WPA3_SAE,
                };
                // A known network is listed once more under its saved name.
                match found.iter_mut().find(|f| f.name == network.name) {
                    Some(f) => {
                        f.known |= network.known;
                        f.connected |= network.connected;
                        f.signal = f.signal.max(network.signal);
                    }
                    None => found.push(network),
                }
            }
            WlanFreeMemory(list.cast());
            found.sort_by_key(|n| (!n.connected, !n.known, std::cmp::Reverse(n.signal)));
            Ok(found)
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.handle, None);
        }
    }
}

/// `scan` looks for new networks first, which takes about four seconds.
pub fn networks(scan: bool) -> Result<Vec<Network>, Problem> {
    let client = Client::open()?;
    if scan {
        unsafe {
            WlanScan(client.handle, &client.adapter, None, None, None);
        }
        std::thread::sleep(Duration::from_secs(4));
    }
    client.list()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Connects and waits for the result. A password that did not work is forgotten again.
pub fn connect(network: &Network, password: Option<&str>) -> bool {
    let Ok(client) = Client::open() else { return false };
    let created = !network.known;
    if created && !save(&client, network, password) {
        return false;
    }
    let profile = wide(&network.name);
    let ask = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: PCWSTR(profile.as_ptr()),
        dot11BssType: dot11_BSS_type_any,
        ..Default::default()
    };
    if unsafe { WlanConnect(client.handle, &client.adapter, &ask, None) } == 0 {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(500));
            if client.list().is_ok_and(|l| l.iter().any(|n| n.name == network.name && n.connected)) {
                return true;
            }
        }
    }
    if created {
        unsafe {
            WlanDeleteProfile(client.handle, &client.adapter, PCWSTR(profile.as_ptr()), None);
        }
    }
    false
}

/// Hands the password straight to Windows. It is not stored or logged anywhere else.
fn save(client: &Client, network: &Network, password: Option<&str>) -> bool {
    let name = escape(&network.name);
    let security = match password {
        None => "<authEncryption><authentication>open</authentication><encryption>none</encryption>\
                 <useOneX>false</useOneX></authEncryption>"
            .to_string(),
        Some(p) => format!(
            "<authEncryption><authentication>{}</authentication><encryption>AES</encryption>\
             <useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType>\
             <protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
            if network.wpa3 { "WPA3SAE" } else { "WPA2PSK" },
            escape(p)
        ),
    };
    let xml = wide(&format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">\
         <name>{name}</name><SSIDConfig><SSID><name>{name}</name></SSID></SSIDConfig>\
         <connectionType>ESS</connectionType><connectionMode>auto</connectionMode>\
         <MSM><security>{security}</security></MSM></WLANProfile>"
    ));
    let mut reason = 0;
    // 2 = only for this user, which needs no administrator rights.
    let error = unsafe {
        WlanSetProfile(
            client.handle,
            &client.adapter,
            WLAN_PROFILE_USER,
            PCWSTR(xml.as_ptr()),
            None,
            true,
            None,
            &mut reason,
        )
    };
    error == 0
}
