//! Slow system calls on a second thread, so the interface never waits for them.
use crate::apps::AppId;
use crate::bluetooth::{self, Device};
use crate::brightness::Screen;
use crate::event::Notifier;
use crate::icon::{self, IconPixels};
use crate::notices::Notice;
use crate::wifi::{self, Network, Problem};
use marsa_core::search::AppEntry;
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Instant, SystemTime};
use windows::Devices::Radios::*;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Shell::*;
use windows::core::w;

type Result<T> = std::result::Result<T, windows::core::Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKey {
    PlayPause,
    Next,
    Previous,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Radios,
    SetWifi(bool),
    SetBluetooth(bool),
    Brightness,
    SetBrightness(f32),
    /// Frees the screen again once the slider is gone.
    CloseBrightness,
    Media,
    MediaKey(MediaKey),
    Network,
    Apps,
    Icon(String, i32),
    /// Notifications that nobody looked at yet.
    Notices,
    /// How full the Recycle Bin is.
    Bin,
    /// Files that the app with this path opened lately.
    Recent(String, AppId),
    /// Paired devices.
    Devices,
    /// Devices around us that are not paired yet.
    Nearby,
    /// Connect or disconnect.
    Device(Device, bool),
    Pair(Device),
    /// Networks we can see; `true` looks for new ones first.
    Networks(bool),
    JoinNetwork(Network, Option<Password>),
}

/// Never appears in logs.
#[derive(Clone, PartialEq)]
pub struct Password(pub String);

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("***")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

pub enum Done {
    /// `None` where the computer has no such radio.
    Radios {
        wifi: Option<bool>,
        bluetooth: Option<bool>,
    },
    Brightness(Option<f32>),
    Media(Option<Track>),
    Network(Option<String>),
    Apps(Vec<AppEntry>),
    Icon(String, Option<IconPixels>),
    /// `None` without permission.
    Notices(Option<Vec<Notice>>),
    Bin(i64),
    /// Name and path of each file.
    Recent(String, Vec<(String, String)>),
    Devices(Vec<Device>),
    Nearby(Vec<Device>),
    Networks(std::result::Result<Vec<Network>, Problem>),
    /// Whether connecting to this device or network worked.
    Connected(String, bool),
    NeedsPairingPage,
}

pub struct Worker {
    jobs: Sender<Job>,
    results: Receiver<Done>,
}

impl Worker {
    pub fn start(ui: Notifier) -> Self {
        let (jobs, inbox) = channel();
        let (outbox, results) = channel();
        std::thread::spawn(move || {
            unsafe {
                let _ = RoInitialize(RO_INIT_MULTITHREADED);
            }
            let mut state = State { ui: Some(ui), ..Default::default() };
            let mut queue = VecDeque::new();
            while let Some(job) = queue.pop_front().or_else(|| inbox.recv().ok()) {
                queue.extend(inbox.try_iter());
                // While the slider moves, only its newest position matters.
                if matches!(job, Job::SetBrightness(_)) && queue.iter().any(|j| matches!(j, Job::SetBrightness(_))) {
                    continue;
                }
                // These take seconds; the quick ones should not wait for them.
                if job.is_slow() {
                    let outbox = outbox.clone();
                    std::thread::spawn(move || {
                        unsafe {
                            let _ = RoInitialize(RO_INIT_MULTITHREADED);
                        }
                        run_slow(job, |done| {
                            let _ = outbox.send(done);
                            ui.work_done();
                        });
                    });
                    continue;
                }
                if let Some(done) = state.run(job) {
                    if outbox.send(done).is_err() {
                        return;
                    }
                    ui.work_done();
                }
            }
        });
        Self { jobs, results }
    }

    pub fn ask(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    pub fn finished(&self) -> Vec<Done> {
        self.results.try_iter().collect()
    }
}

impl Job {
    fn is_slow(&self) -> bool {
        use Job::*;
        matches!(self, Recent(..) | Devices | Nearby | Device(..) | Pair(_) | Networks(_) | JoinNetwork(..))
    }
}

fn run_slow(job: Job, send: impl Fn(Done)) {
    match job {
        Job::Recent(path, id) => {
            let files = crate::recent::files(&id, 6);
            send(Done::Recent(path, files));
        }
        Job::Devices => send(Done::Devices(bluetooth::devices(true))),
        Job::Nearby => send(Done::Nearby(bluetooth::devices(false))),
        Job::Device(device, on) => {
            let ok = bluetooth::connect(&device, on);
            send(Done::Connected(device.name, ok));
            send(Done::Devices(bluetooth::devices(true)));
        }
        Job::Pair(device) => {
            let ok = bluetooth::pair(&device.id);
            send(Done::Connected(device.name, ok));
            if !ok {
                send(Done::NeedsPairingPage);
            }
            send(Done::Devices(bluetooth::devices(true)));
        }
        Job::Networks(scan) => {
            // What Windows already knows shows at once, new networks a little later.
            send(Done::Networks(wifi::networks(false)));
            if scan {
                send(Done::Networks(wifi::networks(true)));
            }
        }
        Job::JoinNetwork(network, password) => {
            let ok = wifi::connect(&network, password.as_ref().map(|p| p.0.as_str()));
            send(Done::Connected(network.name, ok));
            send(Done::Networks(wifi::networks(false)));
            send(Done::Network(self::network()));
        }
        _ => {}
    }
}

#[derive(Default)]
struct State {
    screen: Option<Screen>,
    media: Option<GlobalSystemMediaTransportControlsSessionManager>,
    /// The player whose changes we hear about. Dropping it ends that.
    heard: Option<(String, GlobalSystemMediaTransportControlsSession)>,
    ui: Option<Notifier>,
    /// State of the notifications when they were last read, and when that was.
    notices: Option<(Option<(SystemTime, u64)>, Instant)>,
    bin: Option<Vec<SystemTime>>,
}

impl State {
    fn run(&mut self, job: Job) -> Option<Done> {
        Some(match job {
            Job::Radios => radios(),
            Job::SetWifi(on) => {
                set_radio(RadioKind::WiFi, on);
                radios()
            }
            Job::SetBluetooth(on) => {
                set_radio(RadioKind::Bluetooth, on);
                radios()
            }
            Job::Brightness => {
                let (screen, level) = Screen::open().unzip();
                self.screen = screen;
                Done::Brightness(level)
            }
            Job::SetBrightness(level) => {
                self.screen.as_ref()?.set(level);
                return None;
            }
            Job::CloseBrightness => {
                self.screen = None;
                return None;
            }
            Job::Media => Done::Media(self.track().ok().flatten()),
            Job::MediaKey(key) => {
                let _ = self.press(key);
                // Players need a moment before they report the new state.
                std::thread::sleep(std::time::Duration::from_millis(250));
                Done::Media(self.track().ok().flatten())
            }
            Job::Network => Done::Network(network()),
            Job::Notices => {
                let stamp = crate::notices::stamp();
                let recent = self.notices.as_ref().is_some_and(|n| {
                    let age = n.1.elapsed().as_secs();
                    age < if stamp.is_some() { 120 } else { 20 }
                });
                if recent && self.notices.as_ref().is_some_and(|n| n.0 == stamp) {
                    return None;
                }
                self.notices = Some((stamp, Instant::now()));
                Done::Notices(crate::notices::waiting())
            }
            Job::Bin => {
                let stamp = crate::files::bin_stamp();
                if self.bin.as_ref() == Some(&stamp) {
                    return None;
                }
                self.bin = Some(stamp);
                Done::Bin(crate::files::in_bin())
            }
            Job::Apps => Done::Apps(all_apps().unwrap_or_default()),
            Job::Icon(path, size) => {
                let icon = icon::load(&path, size).ok();
                Done::Icon(path, icon)
            }
            _ => return None,
        })
    }

    fn session(&mut self) -> Result<GlobalSystemMediaTransportControlsSession> {
        if self.media.is_none() {
            let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;
            if let Some(ui) = self.ui {
                manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                    ui.media_changed();
                    Ok(())
                }))?;
            }
            self.media = Some(manager);
        }
        let session = self.media.as_ref().expect("set above").GetCurrentSession()?;
        let player = session.SourceAppUserModelId()?.to_string_lossy();
        if let Some(ui) = self.ui
            && self.heard.as_ref().is_none_or(|h| h.0 != player)
        {
            session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                ui.media_changed();
                Ok(())
            }))?;
            session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                ui.media_changed();
                Ok(())
            }))?;
            self.heard = Some((player, session.clone()));
        }
        Ok(session)
    }

    fn track(&mut self) -> Result<Option<Track>> {
        // No player at all is reported as an error.
        let Ok(session) = self.session() else {
            self.heard = None;
            return Ok(None);
        };
        let info = session.TryGetMediaPropertiesAsync()?.join()?;
        let status = session.GetPlaybackInfo()?.PlaybackStatus()?;
        let track = Track {
            title: info.Title()?.to_string_lossy(),
            artist: info.Artist()?.to_string_lossy(),
            playing: status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
        };
        Ok((!track.title.is_empty()).then_some(track))
    }

    fn press(&mut self, key: MediaKey) -> Result<()> {
        let session = self.session()?;
        match key {
            MediaKey::PlayPause => session.TryTogglePlayPauseAsync()?.join()?,
            MediaKey::Next => session.TrySkipNextAsync()?.join()?,
            MediaKey::Previous => session.TrySkipPreviousAsync()?.join()?,
        };
        Ok(())
    }
}

fn each_radio(mut f: impl FnMut(&Radio, RadioKind)) -> Result<()> {
    for radio in Radio::GetRadiosAsync()?.join()? {
        let kind = radio.Kind()?;
        f(&radio, kind);
    }
    Ok(())
}

fn radios() -> Done {
    let (mut wifi, mut bluetooth) = (None, None);
    let _ = each_radio(|radio, kind| {
        let on = radio.State().is_ok_and(|s| s == RadioState::On);
        match kind {
            RadioKind::WiFi => wifi = Some(on || wifi == Some(true)),
            RadioKind::Bluetooth => bluetooth = Some(on || bluetooth == Some(true)),
            _ => {}
        }
    });
    Done::Radios { wifi, bluetooth }
}

fn set_radio(wanted: RadioKind, on: bool) {
    // Windows may need the user's permission once.
    let _ = Radio::RequestAccessAsync().and_then(|a| a.join());
    let state = if on { RadioState::On } else { RadioState::Off };
    let _ = each_radio(|radio, kind| {
        if kind == wanted {
            let _ = radio.SetStateAsync(state).and_then(|s| s.join());
        }
    });
}

fn network() -> Option<String> {
    NetworkInformation::GetInternetConnectionProfile().ok()?.ProfileName().ok().map(|n| n.to_string_lossy())
}

/// Everything in the Start menu, store apps included.
fn all_apps() -> Result<Vec<AppEntry>> {
    let mut apps = vec![];
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let text = |item: &IShellItem, kind| -> Option<String> {
            let raw = item.GetDisplayName(kind).ok()?;
            let text = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0.cast()));
            text
        };
        let mut next = [None];
        while items.Next(&mut next, None).is_ok() {
            let Some(item) = next[0].take() else { break };
            let (name, id) = (text(&item, SIGDN_NORMALDISPLAY), text(&item, SIGDN_PARENTRELATIVEPARSING));
            if let (Some(name), Some(id)) = (name, id) {
                let lower = name.to_lowercase();
                // Start menu folders are full of these.
                if !["uninstall", "readme", "release notes"].iter().any(|w| lower.contains(w)) {
                    apps.push(AppEntry { name, path: format!(r"shell:AppsFolder\{id}") });
                }
            }
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    Ok(apps)
}
