// SPDX-License-Identifier: GPL-3.0-only AND MIT

//! The TV asks for the time here, to show each picture when it is due.

use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use tracing::debug;

use crate::media::now_ns;
use crate::ntp;

/// Tells the TV what time it is here.
fn time_reply(request: &[u8], now: u64) -> Option<[u8; 32]> {
    let mut reply: [u8; 32] = request.get(..32)?.try_into().ok()?;
    if reply[..2] != [0x80, 0xd2] {
        return None;
    }
    reply[1] = 0xd3;
    reply.copy_within(24..32, 8);
    reply[16..24].copy_from_slice(&ntp::timestamp(now).to_be_bytes());
    reply[24..32].copy_from_slice(&ntp::timestamp(now).to_be_bytes());
    Some(reply)
}

/// Our clock, which the TV can ask for the time for as long as this is there.
pub struct Clock {
    socket: Arc<UdpSocket>,
    over: Arc<AtomicBool>,
}

impl Clock {
    /// Ends as well when `over` is set.
    pub fn start(over: Arc<AtomicBool>) -> Result<Self> {
        // Known to get through on this port; any other will do as well.
        let socket =
            UdpSocket::bind(("0.0.0.0", 60000)).or_else(|_| UdpSocket::bind("0.0.0.0:0"))?;
        let socket = Arc::new(socket);
        let clock = Self {
            socket: socket.clone(),
            over: over.clone(),
        };
        std::thread::spawn(move || {
            let _ = socket.set_read_timeout(Some(Duration::from_millis(200)));
            let mut buffer = [0; 256];
            while !over.load(Ordering::Relaxed) {
                if let Ok((n, from)) = socket.recv_from(&mut buffer)
                    && let Some(reply) = time_reply(&buffer[..n], now_ns())
                {
                    debug!("told {from} the time");
                    let _ = socket.send_to(&reply, from);
                }
            }
        });
        Ok(clock)
    }

    pub fn port(&self) -> Result<u16> {
        Ok(self.socket.local_addr()?.port())
    }

    /// Asks the TV for the time too. Its answers are not used.
    pub fn ask(&self, tv: SocketAddr) -> Result<()> {
        let mut ask = [0; 32];
        ask[..2].copy_from_slice(&[0x80, 0xd2]);
        for n in 1..=3u8 {
            ask[3] = n;
            ask[24..].copy_from_slice(&ntp::timestamp(now_ns()).to_be_bytes());
            self.socket.send_to(&ask, tv)?;
        }
        Ok(())
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        // Wait for the thread to let go of its port, so the next session gets it.
        let until = Instant::now() + Duration::from_secs(1);
        while Arc::strong_count(&self.socket) > 1 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_is_told_only_to_who_asks() {
        let mut ask = [0; 32];
        ask[..4].copy_from_slice(&[0x80, 0xd2, 0, 7]);
        ask[24..].copy_from_slice(&[5; 8]);
        let reply = time_reply(&ask, 1_000_000_000).unwrap();
        assert_eq!(reply[..4], [0x80, 0xd3, 0, 7]);
        assert_eq!(reply[8..16], [5; 8]);
        assert_eq!(reply[24..], ntp::timestamp(1_000_000_000).to_be_bytes());
        ask[1] = 0xd3;
        assert!(time_reply(&ask, 0).is_none());
        assert!(time_reply(&ask[..20], 0).is_none());
    }
}
