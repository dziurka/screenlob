// SPDX-License-Identifier: GPL-3.0-only AND BSD-2-Clause

//! The control connection. It starts the stream, asks for key frames, and its end is the
//! end of the stream. The client's keys and mouse also come this way; they are ignored,
//! since this only shows the screen.

use std::net::UdpSocket;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use rusty_enet::{Event as Enet, Host, HostSettings, Packet, PeerID};
use tracing::{debug, info};

use super::{Event, Shared, VideoSender, lock};

const ENCRYPTED: u16 = 0x0001;
const TERMINATE: u16 = 0x0109;
const REQUEST_KEY_FRAME: u16 = 0x0302;
const INVALIDATE: u16 = 0x0301;
const START: u16 = 0x0307;
/// The code clients take as a normal end.
const CLOSED: u32 = 0x8003_0023;

pub fn run(socket: UdpSocket, shared: &Arc<Shared>) -> Result<()> {
    socket.set_nonblocking(true)?;
    let shared = shared.clone();
    // The ENet host cannot move between threads, so it is made in its own.
    std::thread::spawn(move || {
        let settings = HostSettings {
            peer_limit: 4,
            channel_limit: 0x30,
            ..Default::default()
        };
        match Host::new(socket, settings) {
            Ok(host) => Control::new(shared).run(host),
            Err(e) => tracing::error!("no control connection: {e:?}"),
        }
    });
    Ok(())
}

struct Stream {
    peer: PeerID,
    key: [u8; 16],
    video: Arc<VideoSender>,
}

struct Control {
    shared: Arc<Shared>,
    stream: Option<Stream>,
}

impl Control {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            stream: None,
        }
    }

    fn run(mut self, mut host: Host<UdpSocket>) {
        loop {
            match host.service() {
                Ok(Some(Enet::Connect { peer, .. })) => {
                    // Notice a TV that was switched off within seconds.
                    peer.set_timeout(8, 3000, 8000);
                    let client = peer.address().map(|a| a.ip());
                    if lock(&self.shared.session).as_ref().map(|s| s.client) != client {
                        peer.reset();
                    }
                }
                Ok(Some(Enet::Disconnect { peer, .. })) => {
                    if self.stream.as_ref().is_some_and(|s| s.peer == peer.id()) {
                        info!("the client left");
                        *lock(&self.shared.session) = None;
                    }
                }
                Ok(Some(Enet::Receive { peer, packet, .. })) => {
                    if let Err(e) = self.receive(peer.id(), packet.data()) {
                        debug!("bad control message: {e:#}");
                    }
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => {
                    debug!("control connection: {e}");
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            let ended = match (&self.stream, &*lock(&self.shared.session)) {
                (Some(stream), Some(session)) => stream.key != session.key,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if ended && let Some(stream) = self.stream.take() {
                let mut message = TERMINATE.to_le_bytes().to_vec();
                message.extend(4u16.to_le_bytes());
                message.extend(CLOSED.to_be_bytes());
                if let Some(peer) = host.get_peer_mut(stream.peer)
                    && let Ok(sealed) = seal(&stream.key, 0, &message)
                {
                    let _ = peer.send(0, &Packet::reliable(&sealed));
                    peer.disconnect_later(0);
                }
                host.flush();
                let _ = self.shared.events.send(Event::Stop);
            }
        }
    }

    fn receive(&mut self, peer: PeerID, data: &[u8]) -> Result<()> {
        let (key, client, request) = {
            let session = lock(&self.shared.session);
            let s = session.as_ref().context("no stream")?;
            (s.key, s.client, s.request.clone())
        };
        let message = open(&key, data)?;
        let kind = u16::from_le_bytes([message[0], message[1]]);
        match (kind, &self.stream) {
            (START, None) => {
                let request = request.context("no details agreed yet")?;
                let socket = self.shared.video.try_clone()?;
                let video = Arc::new(VideoSender::new(socket, client, &request)?);
                self.stream = Some(Stream {
                    peer,
                    key,
                    video: video.clone(),
                });
                self.shared.events.send(Event::Start(request, video))?;
            }
            (REQUEST_KEY_FRAME | INVALIDATE, Some(stream)) => stream.video.request_key_frame(),
            _ => {}
        }
        Ok(())
    }
}

/// `origin` tells the two directions apart, so that no nonce is used twice.
fn cipher(key: &[u8; 16], sequence: u32, origin: u8) -> Result<(LessSafeKey, Nonce)> {
    let mut nonce = [0; 12];
    nonce[..4].copy_from_slice(&sequence.to_le_bytes());
    nonce[10..].copy_from_slice(&[origin, b'C']);
    let key = UnboundKey::new(&AES_128_GCM, key).ok().context("bad key")?;
    Ok((LessSafeKey::new(key), Nonce::assume_unique_for_key(nonce)))
}

/// Header, length, sequence number, tag, encrypted message.
fn open(key: &[u8; 16], data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() >= 28, "too short");
    ensure!(data[..2] == ENCRYPTED.to_le_bytes(), "not encrypted");
    let sequence = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let (key, nonce) = cipher(key, sequence, b'C')?;
    let mut message = [&data[24..], &data[8..24]].concat();
    let length = key
        .open_in_place(nonce, Aad::empty(), &mut message)
        .ok()
        .context("not from the client")?
        .len();
    message.truncate(length);
    Ok(message)
}

fn seal(key: &[u8; 16], sequence: u32, message: &[u8]) -> Result<Vec<u8>> {
    let (key, nonce) = cipher(key, sequence, b'H')?;
    let mut sealed = message.to_vec();
    let tag = key
        .seal_in_place_separate_tag(nonce, Aad::empty(), &mut sealed)
        .ok()
        .context("cannot encrypt")?;
    let mut out = ENCRYPTED.to_le_bytes().to_vec();
    out.extend((20 + sealed.len() as u16).to_le_bytes());
    out.extend(sequence.to_le_bytes());
    out.extend(tag.as_ref());
    out.extend(sealed);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_checked() {
        let key = [5; 16];
        let (aes, nonce) = cipher(&key, 9, b'C').unwrap();
        let mut body = START.to_le_bytes().to_vec();
        body.extend([0, 0]);
        let tag = aes
            .seal_in_place_separate_tag(nonce, Aad::empty(), &mut body)
            .unwrap();
        let mut data = vec![1, 0, 24, 0, 9, 0, 0, 0];
        data.extend(tag.as_ref());
        data.extend(body);
        assert_eq!(open(&key, &data).unwrap(), [7, 3, 0, 0]);
        assert!(open(&[6; 16], &data).is_err());
        assert!(open(&key, &data[..27]).is_err());
        // Our own messages do not pass for the client's.
        assert!(open(&key, &seal(&key, 9, &[7, 3, 0, 0]).unwrap()).is_err());
    }
}
