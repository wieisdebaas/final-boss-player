//! Browses the local network for Cast devices while a list is open or a
//! session is active.

use std::collections::HashMap;

use mdns_sd::{ServiceDaemon, ServiceEvent};

use super::session::CastDevice;

const SERVICE: &str = "_googlecast._tcp.local.";

pub struct Browser {
    daemon: ServiceDaemon,
    receiver: Option<mdns_sd::Receiver<ServiceEvent>>,
    by_name: HashMap<String, CastDevice>,
}

impl Browser {
    pub fn new() -> Result<Self, mdns_sd::Error> {
        Ok(Self {
            daemon: ServiceDaemon::new()?,
            receiver: None,
            by_name: HashMap::new(),
        })
    }

    pub fn start(&mut self) -> Result<(), mdns_sd::Error> {
        if self.receiver.is_none() {
            self.receiver = Some(self.daemon.browse(SERVICE)?);
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        if self.receiver.take().is_some() {
            let _ = self.daemon.stop_browse(SERVICE);
        }
        self.by_name.clear();
    }

    pub fn active(&self) -> bool {
        self.receiver.is_some()
    }

    /// Applies every event already waiting.
    /// The `bool` is whether the device list changed. The vec holds ids that disappeared.
    pub fn drain(&mut self) -> (bool, Vec<String>) {
        let Some(receiver) = &self.receiver else {
            return (false, Vec::new());
        };
        let mut changed = false;
        let mut removed = Vec::new();
        while let Ok(event) = receiver.try_recv() {
            match event {
                ServiceEvent::ServiceResolved(info) => {
                    if let Some(device) = device_from(&info) {
                        self.by_name.insert(info.get_fullname().to_string(), device);
                        changed = true;
                    }
                }
                ServiceEvent::ServiceRemoved(_, fullname) => {
                    if let Some(device) = self.by_name.remove(&fullname) {
                        removed.push(device.id);
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        (changed, removed)
    }

    pub fn devices(&self) -> Vec<CastDevice> {
        let mut devices: Vec<_> = self.by_name.values().cloned().collect();
        devices.sort_by(|left, right| left.name.cmp(&right.name).then(left.id.cmp(&right.id)));
        devices
    }
}

fn device_from(info: &mdns_sd::ResolvedService) -> Option<CastDevice> {
    let ip = info.get_addresses_v4().into_iter().next()?;
    let name = info
        .get_property_val_str("fn")
        .filter(|name| !name.is_empty())
        .unwrap_or("Cast device")
        .to_string();
    let id = info
        .get_property_val_str("id")
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{ip}:{}", info.get_port()));
    Some(CastDevice {
        id,
        name,
        host: ip.to_string(),
        port: info.get_port(),
    })
}
