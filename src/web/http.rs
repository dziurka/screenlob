// SPDX-License-Identifier: GPL-3.0-only

//! As much of HTTP as the page needs.

use std::io::{Read, Write};

use anyhow::{Context, Result, ensure};

const MAX_REQUEST: usize = 256 * 1024;

pub struct Request {
    pub method: String,
    pub path: String,
    pub body: String,
}

/// Returns nothing if the other side has no more to ask.
pub fn read_request(stream: &mut impl Read) -> Result<Option<Request>> {
    let mut data = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        if let Some(request) = parse_request(&data)? {
            return Ok(Some(request));
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 && data.is_empty() {
            return Ok(None);
        }
        ensure!(n > 0 && data.len() < MAX_REQUEST, "bad request");
        data.extend_from_slice(&chunk[..n]);
    }
}

/// Returns nothing while the request is not complete.
fn parse_request(data: &[u8]) -> Result<Option<Request>> {
    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = std::str::from_utf8(&data[..end])?;
    let length: usize = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .map_or(Ok(0), |(_, v)| v.trim().parse())?;
    ensure!(length < MAX_REQUEST, "too long");
    let Some(body) = data.get(end + 4..end + 4 + length) else {
        return Ok(None);
    };
    let mut first = head.lines().next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let target = first.next().context("no path")?;
    Ok(Some(Request {
        method,
        path: target.split('?').next().unwrap_or_default().to_owned(),
        body: String::from_utf8_lossy(body).into_owned(),
    }))
}

pub fn write_response(stream: &mut impl Write, status: &str, kind: &str, body: &str) -> Result<()> {
    // Written at once, since TCP can hold back the later ones of several small writes.
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         Connection: keep-alive\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_arrive_in_pieces() {
        let whole = b"POST /abc/offer?x=1 HTTP/1.1\r\ncontent-length: 4\r\n\r\nbody";
        for n in 0..whole.len() {
            assert!(parse_request(&whole[..n]).unwrap().is_none());
        }
        let r = parse_request(whole).unwrap().unwrap();
        assert_eq!(
            (&*r.method, &*r.path, &*r.body),
            ("POST", "/abc/offer", "body")
        );
        assert!(parse_request(b"POST / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n").is_err());
    }
}
