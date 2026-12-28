// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Parts: Copyright (C) 2026 The RustPlay contributors

//! Looks for AirPlay TVs on the network.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use anyhow::Result;

#[derive(Debug, Clone)]
pub struct Device {
    /// Stays the same when the address changes.
    pub id: String,
    pub name: String,
    pub model: String,
    /// The version of what runs on it.
    pub software: String,
    pub addr: SocketAddr,
}

pub fn discover(wait: Duration) -> Result<Vec<Device>> {
    let daemon = mdns_sd::ServiceDaemon::new()?;
    let events = daemon.browse("_airplay._tcp.local.")?;
    let deadline = Instant::now() + wait;
    let mut devices: Vec<Device> = Vec::new();
    while let Ok(event) = events.recv_deadline(deadline) {
        let mdns_sd::ServiceEvent::ServiceResolved(service) = event else {
            continue;
        };
        let Some(ip) = service.get_addresses_v4().into_iter().next() else {
            continue;
        };
        let name = service.get_fullname();
        // Speakers take sound only.
        const SCREEN: u64 = 1 << 7;
        let features = service
            .get_property_val_str("features")
            .and_then(|f| f.split(',').next()?.strip_prefix("0x"))
            .and_then(|f| u64::from_str_radix(f, 16).ok());
        if features.is_some_and(|f| f & SCREEN == 0) {
            continue;
        }
        let device = Device {
            id: service
                .get_property_val_str("deviceid")
                .unwrap_or(name)
                .to_owned(),
            name: name.split("._airplay.").next().unwrap_or(name).to_owned(),
            model: service
                .get_property_val_str("model")
                .unwrap_or_default()
                .to_owned(),
            // TVs by others give the firmware, those by Apple the system.
            software: service
                .get_property_val_str("fv")
                .or(service.get_property_val_str("osvers"))
                .unwrap_or_default()
                .to_owned(),
            addr: SocketAddr::new(IpAddr::V4(*ip), service.get_port()),
        };
        if !devices.iter().any(|d| d.name == device.name) {
            devices.push(device);
        }
    }
    let _ = daemon.shutdown();
    Ok(devices)
}
