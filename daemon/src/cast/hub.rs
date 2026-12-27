//! Cast worker. Discovery, the file server, and the device connection live here
//! so the playback thread never waits on the network.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::net::TcpListener;
use tokio::sync::mpsc::{self, UnboundedSender};

use super::client::{self, ClientCmd, Offer};
use super::discover::Browser;
use super::serve::{Grant, MediaServer};
use super::session::{self, CastDevice, CastDevices, Media};
use super::{CastNotice, CastOutlet, CastPoll};

struct Shared {
    generation: Arc<AtomicU64>,
    looking: AtomicBool,
    notices: Arc<Mutex<Vec<CastNotice>>>,
    devices: Mutex<Vec<CastDevice>>,
    dirty: AtomicBool,
}

enum HubCmd {
    Watch(bool),
    Connect { device: CastDevice, media: Media },
    Load(Media),
    Pause,
    Resume,
    Seek(u64),
    Volume(f32),
    Stop,
}

/// Handle the player and the socket server share.
#[derive(Clone)]
pub struct Hub {
    tx: UnboundedSender<HubCmd>,
    shared: Arc<Shared>,
    port: u16,
}

pub struct Outlet {
    hub: Hub,
}

impl Hub {
    /// Starts the worker on the current runtime. `None` when that runtime is
    /// missing or Cast cannot start; local playback is unchanged.
    pub fn spawn(port: u16) -> Option<Self> {
        let handle = tokio::runtime::Handle::try_current().ok()?;
        let std_listener =
            std::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).ok()?;
        std_listener.set_nonblocking(true).ok()?;
        let listener = TcpListener::from_std(std_listener).ok()?;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            generation: Arc::new(AtomicU64::new(1)),
            looking: AtomicBool::new(false),
            notices: Arc::new(Mutex::new(Vec::new())),
            devices: Mutex::new(Vec::new()),
            dirty: AtomicBool::new(false),
        });
        let hub = Self {
            tx,
            shared: shared.clone(),
            port,
        };
        handle.spawn(async move {
            if let Err(error) = run(&mut rx, shared, listener).await {
                tracing::warn!(%error, "cast worker stopped");
            }
        });
        Some(hub)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn outlet(&self) -> Outlet {
        Outlet { hub: self.clone() }
    }

    pub fn watch(&self, active: bool) {
        let _ = self.tx.send(HubCmd::Watch(active));
    }

    pub fn device(&self, id: &str) -> Option<CastDevice> {
        self.shared
            .devices
            .lock()
            .ok()?
            .iter()
            .find(|device| device.id == id)
            .cloned()
    }
}

impl CastOutlet for Outlet {
    fn connect(&mut self, device: &CastDevice, media: &Media) {
        let _ = self.hub.tx.send(HubCmd::Connect {
            device: device.clone(),
            media: media.clone(),
        });
    }

    fn load(&mut self, media: &Media) {
        let _ = self.hub.tx.send(HubCmd::Load(media.clone()));
    }

    fn pause(&mut self) {
        let _ = self.hub.tx.send(HubCmd::Pause);
    }

    fn resume(&mut self) {
        let _ = self.hub.tx.send(HubCmd::Resume);
    }

    fn seek(&mut self, position_ms: u64) {
        let _ = self.hub.tx.send(HubCmd::Seek(position_ms));
    }

    fn set_volume(&mut self, level: f32) {
        let _ = self.hub.tx.send(HubCmd::Volume(level));
    }

    fn stop(&mut self) {
        let _ = self.hub.tx.send(HubCmd::Stop);
    }

    fn poll(&mut self) -> CastPoll {
        let notices = self
            .hub
            .shared
            .notices
            .lock()
            .map(|mut notices| std::mem::take(&mut *notices))
            .unwrap_or_default();
        let devices = self
            .hub
            .shared
            .dirty
            .swap(false, Ordering::SeqCst)
            .then(|| {
                let devices = self
                    .hub
                    .shared
                    .devices
                    .lock()
                    .map(|devices| devices.clone())
                    .unwrap_or_default();
                CastDevices {
                    looking: self.hub.shared.looking.load(Ordering::SeqCst),
                    devices,
                }
            });
        CastPoll { notices, devices }
    }
}

async fn run(
    rx: &mut mpsc::UnboundedReceiver<HubCmd>,
    shared: Arc<Shared>,
    listener: TcpListener,
) -> std::io::Result<()> {
    let server = MediaServer::serve(listener)?;
    let mut browser = Browser::new().ok();
    let mut watchers = 0u32;
    let mut session_open = false;
    let mut active: Option<CastDevice> = None;
    let mut link: Option<UnboundedSender<ClientCmd>> = None;
    let mut pending_volume: Option<f32> = None;

    loop {
        tokio::select! {
            command = rx.recv() => {
                let Some(command) = command else { break; };
                match command {
                    HubCmd::Watch(active_watch) => {
                        if active_watch {
                            watchers = watchers.saturating_add(1);
                        } else {
                            watchers = watchers.saturating_sub(1);
                        }
                    }
                    HubCmd::Connect { device, media } => {
                        session_open = true;
                        retire(&shared, &mut link);
                        match prepare(&server, &device, &media).await {
                            Ok(offer) => {
                                let (tx, commands) = mpsc::unbounded_channel();
                                let generation = shared.generation.load(Ordering::SeqCst);
                                tokio::spawn(client::run(
                                    device.clone(),
                                    offer,
                                    commands,
                                    generation,
                                    Arc::clone(&shared.generation),
                                    Arc::clone(&shared.notices),
                                ));
                                if let Some(level) = pending_volume.take() {
                                    let _ = tx.send(ClientCmd::Volume(level));
                                }
                                link = Some(tx);
                            }
                            Err(()) => push(&shared, CastNotice::Unreachable),
                        }
                        active = Some(device);
                    }
                    HubCmd::Load(media) => {
                        if let (Some(device), Some(link)) = (active.clone(), link.clone()) {
                            if let Ok(offer) = prepare(&server, &device, &media).await {
                                let _ = link.send(ClientCmd::Load(offer));
                            }
                        }
                    }
                    HubCmd::Pause => send_cmd(&link, ClientCmd::Pause),
                    HubCmd::Resume => send_cmd(&link, ClientCmd::Resume),
                    HubCmd::Seek(position_ms) => send_cmd(&link, ClientCmd::Seek(position_ms)),
                    HubCmd::Volume(level) => {
                        if link.is_some() {
                            send_cmd(&link, ClientCmd::Volume(level));
                        } else {
                            pending_volume = Some(level);
                        }
                    }
                    HubCmd::Stop => {
                        session_open = false;
                        active = None;
                        pending_volume = None;
                        retire(&shared, &mut link);
                        server.revoke().await;
                    }
                }
                sync_browse(&mut browser, &shared, watchers > 0 || session_open);
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {
                if let Some(browser) = browser.as_mut() {
                    let (changed, removed) = browser.drain();
                    if changed {
                        publish(&shared, browser.devices());
                    }
                    if active.as_ref().is_some_and(|device| removed.iter().any(|id| id == &device.id)) {
                        push(&shared, CastNotice::Lost);
                    }
                }
            }
        }
    }
    Ok(())
}

fn retire(shared: &Shared, link: &mut Option<UnboundedSender<ClientCmd>>) {
    shared.generation.fetch_add(1, Ordering::SeqCst);
    *link = None;
}

fn send_cmd(link: &Option<UnboundedSender<ClientCmd>>, command: ClientCmd) {
    if let Some(link) = link {
        let _ = link.send(command);
    }
}

fn sync_browse(browser: &mut Option<Browser>, shared: &Shared, wanted: bool) {
    let Some(browser) = browser else {
        return;
    };
    if wanted && !browser.active() {
        if browser.start().is_ok() {
            shared.looking.store(true, Ordering::SeqCst);
            shared.dirty.store(true, Ordering::SeqCst);
        }
    } else if !wanted && browser.active() {
        browser.stop();
        shared.looking.store(false, Ordering::SeqCst);
        publish(shared, Vec::new());
    }
}

fn publish(shared: &Shared, devices: Vec<CastDevice>) {
    if let Ok(mut slot) = shared.devices.lock() {
        *slot = devices;
    }
    shared.dirty.store(true, Ordering::SeqCst);
}

fn push(shared: &Shared, notice: CastNotice) {
    if let Ok(mut notices) = shared.notices.lock() {
        notices.push(notice);
    }
}

async fn prepare(server: &MediaServer, device: &CastDevice, media: &Media) -> Result<Offer, ()> {
    let peer: IpAddr = device.host.parse().map_err(|_| ())?;
    let ip = session::source_ip(peer).map_err(|_| ())?;
    let base = session::http_base(ip, server.port());
    server
        .grant(Grant {
            token: media.token.clone(),
            media_path: media.path.clone(),
            media_type: media.content_type.clone(),
            cover_path: media.cover.clone(),
        })
        .await;
    Ok(Offer {
        content_url: format!("{base}/m/{}", media.token),
        cover_url: media
            .cover
            .as_ref()
            .map(|_| format!("{base}/c/{}", media.token)),
        content_type: media.content_type.clone(),
        position_ms: media.position_ms,
        playing: media.playing,
        title: media.title.clone(),
        artist: media.artist.clone(),
        album: media.album.clone(),
        duration_ms: media.duration_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cast_does_not_start_when_the_saved_port_is_taken() {
        let held = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        assert!(Hub::spawn(port).is_none());
    }
}
