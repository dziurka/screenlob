// SPDX-License-Identifier: GPL-3.0-only

//! Tells one network from another. Two homes often use the same addresses, so what we know
//! about a TV holds only for the network where we saw it.

use std::net::{IpAddr, UdpSocket};
use std::sync::OnceLock;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedObjectPath;

/// Equal for as long as the computer stays connected to the same network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network(String);

impl Network {
    pub fn current() -> Self {
        Self(network_manager().unwrap_or_else(|| {
            let routes = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
            default_routes(&routes)
        }))
    }
}

/// NetworkManager gives every connection a new number each time it is made.
fn network_manager() -> Option<String> {
    static PROXY: OnceLock<Option<Proxy<'static>>> = OnceLock::new();
    let proxy = PROXY.get_or_init(|| {
        const NAME: &str = "org.freedesktop.NetworkManager";
        let proxy = zbus::blocking::proxy::Builder::new(&Connection::system().ok()?)
            .destination(NAME)
            .ok()?
            .path("/org/freedesktop/NetworkManager")
            .ok()?
            .interface(NAME)
            .ok()?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build();
        proxy.ok()
    });
    let path: OwnedObjectPath = proxy.as_ref()?.get_property("PrimaryConnection").ok()?;
    Some(path.to_string())
}

/// The interface and gateway of each route to everywhere.
fn default_routes(table: &str) -> String {
    let mut routes: Vec<_> = table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (interface, to, gateway) = (fields.next()?, fields.next()?, fields.next()?);
            (to == "00000000").then(|| format!("{interface} {gateway}"))
        })
        .collect();
    routes.sort();
    routes.join(",")
}

/// The address other computers reach us at. Connecting a UDP socket sends nothing.
pub fn local_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ways_to_everywhere_count() {
        // 192.0.2.1 and 198.51.100.0, the last byte first.
        let table = "Iface\tDestination\tGateway\tFlags\n\
                     eth0\t00000000\t010200C0\t0003\n\
                     eth1\t006433C6\t00000000\t0001\n";
        assert_eq!(default_routes(table), "eth0 010200C0");
        assert_eq!(default_routes(""), "");
    }
}
