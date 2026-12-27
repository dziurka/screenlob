// SPDX-License-Identifier: GPL-3.0-only AND BSD-2-Clause

//! Agrees on the details of a stream. Clients open one connection per request.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use tracing::{debug, warn};

use super::{AUDIO, CONTROL, Request, Shared, VIDEO, lock};

/// No reference picture invalidation, so clients ask for a key frame instead; only the
/// control connection can be encrypted; no HEVC or AV1; stereo.
const DESCRIPTION: &str = "a=x-ss-general.featureFlags:0\n\
     a=x-ss-general.encryptionSupported:1\n\
     a=x-ss-general.encryptionRequested:1\n\
     a=fmtp:96 packetization-mode=1\n\
     a=fmtp:97 surround-params=21101\n\
     a=fmtp:97 surround-params=21101\n";

pub fn serve(listener: TcpListener, shared: &Arc<Shared>) {
    let shared = shared.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if let Err(e) = connection(stream, &shared) {
                warn!("stream set-up failed: {e:#}");
            }
        }
    });
}

fn connection(mut stream: TcpStream, shared: &Shared) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let client = stream.peer_addr()?.ip();
    let expected = lock(&shared.session).as_ref().map(|s| s.client);
    ensure!(
        expected == Some(client),
        "{client} has not asked for a stream"
    );

    let mut data = Vec::new();
    let mut chunk = [0; 4096];
    let request = loop {
        if let Some(request) = parse(&data)? {
            break request;
        }
        let n = stream.read(&mut chunk)?;
        ensure!(n > 0 && data.len() < 65536, "bad request");
        data.extend_from_slice(&chunk[..n]);
    };
    debug!("{} {}", request.method, request.target);
    let (headers, body) = answer(&request, shared)?;
    write!(
        stream,
        "RTSP/1.0 200 OK\r\nCSeq: {}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        request.sequence,
        body.len()
    )?;
    Ok(())
}

struct Message {
    method: String,
    target: String,
    sequence: String,
    body: String,
}

/// Returns nothing while the message is not complete.
fn parse(data: &[u8]) -> Result<Option<Message>> {
    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = std::str::from_utf8(&data[..end])?;
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split(' ');
    let header = |name: &str| {
        head.lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
    };
    let length: usize = header("Content-length").map_or(Ok(0), str::parse)?;
    let body = &data[end + 4..];
    if body.len() < length {
        return Ok(None);
    }
    Ok(Some(Message {
        method: first.next().unwrap_or_default().into(),
        target: first.next().unwrap_or_default().into(),
        sequence: header("CSeq").context("no CSeq")?.into(),
        body: String::from_utf8_lossy(&body[..length]).into_owned(),
    }))
}

fn answer(request: &Message, shared: &Shared) -> Result<(String, &'static str)> {
    Ok(match request.method.as_str() {
        "DESCRIBE" => (String::new(), DESCRIPTION),
        "SETUP" => {
            // For example `streamid=video/0/0`.
            let port = match &request.target {
                t if t.contains("video") => VIDEO,
                t if t.contains("audio") => AUDIO,
                _ => CONTROL,
            };
            let headers = format!(
                "Session: {};timeout = 90\r\nTransport: server_port={port}\r\n",
                crate::NAME
            );
            (headers, "")
        }
        "ANNOUNCE" => {
            let wanted = parse_announce(&request.body)?;
            debug!(?wanted);
            lock(&shared.session)
                .as_mut()
                .context("the stream was cancelled")?
                .request = Some(wanted);
            (String::new(), "")
        }
        // The stream itself starts when the control connection asks for it.
        _ => (String::new(), ""),
    })
}

fn parse_announce(body: &str) -> Result<Request> {
    let number = |name: &str| -> Result<u32> {
        body.lines()
            .filter_map(|l| l.strip_prefix("a=")?.split_once(':'))
            .find(|(k, _)| *k == name)
            .with_context(|| format!("no {name}"))?
            .1
            .trim()
            .parse()
            .with_context(|| format!("bad {name}"))
    };
    let request = Request {
        width: number("x-nv-video[0].clientViewportWd")?,
        height: number("x-nv-video[0].clientViewportHt")?,
        fps: number("x-nv-video[0].maxFPS")?,
        kbps: number("x-ml-video.configuredBitrateKbps")?,
        packet_size: number("x-nv-video[0].packetSize")? as usize,
        min_parity: number("x-nv-vqos[0].fec.minRequiredFecPackets")? as usize,
    };
    let size = 64..=8192;
    ensure!(
        size.contains(&request.width) && size.contains(&request.height),
        "unusable picture size"
    );
    ensure!((1..=240).contains(&request.fps), "unusable frame rate");
    ensure!((500..=500_000).contains(&request.kbps), "unusable bitrate");
    ensure!(
        (256..=1456).contains(&request.packet_size),
        "unusable packet size"
    );
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANNOUNCE: &str = "v=0\r\na=x-nv-video[0].clientViewportWd:1920 \r\n\
        a=x-nv-video[0].clientViewportHt:1080 \r\na=x-nv-video[0].maxFPS:60 \r\n\
        a=x-ml-video.configuredBitrateKbps:20000 \r\na=x-nv-video[0].packetSize:1392 \r\n\
        a=x-nv-vqos[0].fec.minRequiredFecPackets:2 \r\n";

    #[test]
    fn announce() {
        let r = parse_announce(ANNOUNCE).unwrap();
        assert_eq!((r.width, r.height, r.fps, r.kbps), (1920, 1080, 60, 20000));
        assert_eq!((r.packet_size, r.min_parity), (1392, 2));
        for (from, to) in [
            (":1392", ":9"),
            (":60", ":0"),
            (":1920", ":x"),
            ("maxFPS", "a"),
        ] {
            assert!(parse_announce(&ANNOUNCE.replace(from, to)).is_err(), "{to}");
        }
    }

    #[test]
    fn messages_arrive_in_pieces() {
        let whole =
            b"ANNOUNCE streamid=control/13/0 RTSP/1.0\r\nCSeq: 6\r\nContent-length: 3\r\n\r\nabc";
        for n in 0..whole.len() {
            assert!(parse(&whole[..n]).unwrap().is_none());
        }
        let m = parse(whole).unwrap().unwrap();
        assert_eq!(
            (&*m.method, &*m.sequence, &*m.body),
            ("ANNOUNCE", "6", "abc")
        );
        assert!(parse(b"PLAY / RTSP/1.0\r\n\r\n").is_err());
    }
}
