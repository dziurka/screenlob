// SPDX-License-Identifier: GPL-3.0-only AND MIT

//! RTSP requests and answers, encrypted once both sides are paired. The TV uses the same
//! format to tell us about events, with the roles swapped.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce};

use super::appletv::AppleTv;
use super::pairing::{Post, cipher, derive};

/// Larger than anything a TV sends.
const MAX_MESSAGE: usize = 1024 * 1024;
const BLOCK: usize = 1024;
const TAG: usize = 16;

pub struct Control {
    stream: TcpStream,
    keys: Option<Keys>,
    /// Received and decrypted, but not yet used.
    pending: Vec<u8>,
    sequence: u32,
    timeout: Duration,
    /// Set for receivers by Apple.
    pub apple: Option<AppleTv>,
}

/// The TV answered with something other than OK.
#[derive(Debug)]
pub struct Answered {
    status: String,
    request: String,
}

impl std::fmt::Display for Answered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the TV answered {} to {}", self.status, self.request)
    }
}

impl std::error::Error for Answered {}

struct Keys {
    write: LessSafeKey,
    written: u64,
    read: LessSafeKey,
    received: u64,
}

pub struct Message {
    /// Method and path, or the status.
    pub first: String,
    pub sequence: u32,
    pub body: Vec<u8>,
}

/// The nonces of AirPlay are plain counters.
pub fn counter(n: u64) -> Nonce {
    let mut nonce = [0; 12];
    nonce[4..].copy_from_slice(&n.to_le_bytes());
    Nonce::assume_unique_for_key(nonce)
}

/// Takes one whole message off the front of `data`, if there is one.
fn parse(data: &mut Vec<u8>) -> Result<Option<Message>> {
    ensure!(data.len() <= MAX_MESSAGE, "the TV sent too much");
    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = String::from_utf8_lossy(&data[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default().to_owned();
    let (mut length, mut sequence) = (0, 0);
    for (name, value) in lines.filter_map(|l| l.split_once(':')) {
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            length = value.parse().context("bad length")?;
        } else if name.eq_ignore_ascii_case("cseq") {
            sequence = value.parse().context("bad sequence number")?;
        }
    }
    ensure!(length <= MAX_MESSAGE, "the TV sent too much");
    let body = end + 4;
    if data.len() < body + length {
        return Ok(None);
    }
    let rest = data.split_off(body + length);
    let body = data.split_off(body);
    *data = rest;
    Ok(Some(Message {
        first,
        sequence,
        body,
    }))
}

impl Control {
    pub fn new(stream: TcpStream) -> Result<Self> {
        stream.set_nodelay(true)?;
        let timeout = Duration::from_secs(8);
        stream.set_write_timeout(Some(timeout))?;
        Ok(Self {
            stream,
            keys: None,
            pending: Vec::new(),
            sequence: 0,
            timeout,
            apple: None,
        })
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    pub fn encrypt(&mut self, shared: &[u8; 32], salt: &str, write: &str, read: &str) {
        self.keys = Some(Keys {
            write: cipher(&derive(shared, salt, write)),
            written: 0,
            read: cipher(&derive(shared, salt, read)),
            received: 0,
        });
    }

    fn send(&mut self, plain: &[u8]) -> Result<()> {
        let Some(keys) = &mut self.keys else {
            return Ok(self.stream.write_all(plain)?);
        };
        let mut out = Vec::with_capacity(plain.len() + 64);
        for block in plain.chunks(BLOCK) {
            let len = (block.len() as u16).to_le_bytes();
            let mut block = block.to_vec();
            keys.write.seal_in_place_append_tag(
                counter(keys.written),
                Aad::from(len),
                &mut block,
            )?;
            keys.written += 1;
            out.extend(len);
            out.extend(block);
        }
        Ok(self.stream.write_all(&out)?)
    }

    fn read_exact(&mut self, buffer: &mut [u8], until: Option<Instant>) -> Result<()> {
        let mut have = 0;
        while have < buffer.len() {
            let wait = until.map(|u| u.saturating_duration_since(Instant::now()));
            ensure!(wait != Some(Duration::ZERO), "the TV does not answer");
            self.stream.set_read_timeout(wait)?;
            match self.stream.read(&mut buffer[have..]) {
                Ok(0) => bail!("the TV closed the connection"),
                Ok(n) => have += n,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e).context("lost the connection to the TV"),
            }
        }
        Ok(())
    }

    /// Waits for as long as it takes if there is no `until`.
    fn receive(&mut self, until: Option<Instant>) -> Result<Message> {
        loop {
            if let Some(message) = parse(&mut self.pending)? {
                return Ok(message);
            }
            if self.keys.is_none() {
                let mut byte = [0];
                self.read_exact(&mut byte, until)?;
                self.pending.push(byte[0]);
                continue;
            }
            let mut len = [0; 2];
            self.read_exact(&mut len, until)?;
            let mut block = vec![0; usize::from(u16::from_le_bytes(len)) + TAG];
            self.read_exact(&mut block, until)?;
            let keys = self.keys.as_mut().context("no keys")?;
            let plain = keys
                .read
                .open_in_place(counter(keys.received), Aad::from(len), &mut block)
                .ok()
                .context("cannot decrypt what the TV sent")?;
            keys.received += 1;
            self.pending.extend_from_slice(plain);
        }
    }

    /// Sends a request and returns the body of the answer.
    pub fn request(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<Vec<u8>> {
        self.sequence += 1;
        let mut head = format!(
            "{method} {path} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: AirPlay/935.7.1\r\n",
            self.sequence
        );
        for (name, value) in headers {
            head += &format!("{name}: {value}\r\n");
        }
        head += &format!("Content-Length: {}\r\n\r\n", body.len());
        self.send(&[head.as_bytes(), body].concat())?;
        let until = Instant::now() + self.timeout;
        loop {
            let answer = self.receive(Some(until))?;
            // Late answers to requests we gave up on.
            if answer.sequence != 0 && answer.sequence < self.sequence {
                continue;
            }
            let status = answer.first.split_whitespace().nth(1).unwrap_or("nothing");
            if status != "200" {
                let path = path.rsplit('/').next().unwrap_or(path);
                bail!(Answered {
                    status: status.to_owned(),
                    request: format!("{method} {path}"),
                });
            }
            return Ok(answer.body);
        }
    }

    pub fn setup(&mut self, path: &str, body: plist::Dictionary) -> Result<plist::Dictionary> {
        let mut bytes = Vec::new();
        plist::Value::Dictionary(body).to_writer_binary(&mut bytes)?;
        let kind = ("Content-Type", "application/x-apple-binary-plist");
        let answer = self.request("SETUP", path, &[kind], &bytes)?;
        dictionary(&answer)
    }

    /// Answers whatever the TV asks, until it closes the connection.
    pub fn answer_events(&mut self) -> Result<()> {
        loop {
            let event = self.receive(None)?;
            tracing::debug!("the TV says {}", event.first);
            let reply = format!(
                "RTSP/1.0 200 OK\r\nCSeq: {}\r\nContent-Length: 0\r\n\r\n",
                event.sequence
            );
            self.send(reply.as_bytes())?;
        }
    }
}

pub fn dictionary(bytes: &[u8]) -> Result<plist::Dictionary> {
    if bytes.is_empty() {
        return Ok(plist::Dictionary::new());
    }
    plist::Value::from_reader(std::io::Cursor::new(bytes))?
        .into_dictionary()
        .context("the TV sent something unexpected")
}

impl Post for Control {
    fn post(&mut self, path: &str, id: &str, body: &[u8]) -> Result<Vec<u8>> {
        // Pairing with a PIN.
        let mut headers = vec![("X-Apple-HKP", "3")];
        if !body.is_empty() {
            headers.push(("Content-Type", "application/octet-stream"));
        }
        let names = self.apple.map(|a| a.headers(path, id)).unwrap_or_default();
        headers.extend(names.iter().map(|(name, value)| (*name, value.as_str())));
        let answer = self.request("POST", path, &headers, body);
        match &answer {
            // Apple's may say that they are busy, and show the PIN all the same.
            Err(e)
                if self.apple.is_some()
                    && path == "/pair-pin-start"
                    && e.downcast_ref::<Answered>()
                        .is_some_and(|a| a.status == "453") =>
            {
                Ok(Vec::new())
            }
            _ => answer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_one_message_at_a_time() {
        let mut data = b"RTSP/1.0 200 OK\r\nCSeq: 4\r\ncontent-length: 3\r\n\r\nabcPOST".to_vec();
        let message = parse(&mut data).unwrap().unwrap();
        assert_eq!((message.sequence, &message.body[..]), (4, &b"abc"[..]));
        assert_eq!(data, b"POST");
        assert!(parse(&mut data).unwrap().is_none());
        let mut huge = b"X\r\nContent-Length: 99999999\r\n\r\n".to_vec();
        assert!(parse(&mut huge).is_err());
    }
}
