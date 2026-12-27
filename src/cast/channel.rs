// SPDX-License-Identifier: GPL-3.0-only AND BSD-3-Clause

//! CASTV2 control channel: length-prefixed protobuf messages over TLS.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use prost::Message;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde_json::{Value, json};
use tracing::{debug, trace, warn};

pub const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// How long an outgoing message can wait for the reader to come around.
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const MAX_MESSAGE_SIZE: usize = 64 * 1024;

/// `CastMessage` from Open Screen's cast_channel.proto.
#[derive(Clone, PartialEq, Message)]
struct CastMessage {
    #[prost(int32, required, tag = "1")]
    protocol_version: i32,
    #[prost(string, required, tag = "2")]
    source_id: String,
    #[prost(string, required, tag = "3")]
    destination_id: String,
    #[prost(string, required, tag = "4")]
    namespace: String,
    #[prost(int32, required, tag = "5")]
    payload_type: i32,
    #[prost(string, optional, tag = "6")]
    payload_utf8: Option<String>,
    #[prost(bytes = "vec", optional, tag = "7")]
    payload_binary: Option<Vec<u8>>,
}

#[derive(Debug)]
pub struct Incoming {
    pub source: String,
    pub namespace: String,
    pub body: Value,
}

pub struct Channel {
    outgoing: Sender<CastMessage>,
    pub incoming: Receiver<Incoming>,
    pub source_id: String,
    worker: Option<std::thread::JoinHandle<()>>,
    pub local_addr: SocketAddr,
}

impl Channel {
    pub fn connect(addr: SocketAddr) -> Result<Self> {
        let tcp = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
            .with_context(|| format!("cannot connect to {addr}"))?;
        tcp.set_nodelay(true)?;
        tcp.set_read_timeout(Some(IO_TIMEOUT))?;
        tcp.set_write_timeout(Some(IO_TIMEOUT))?;
        let local_addr = tcp.local_addr()?;

        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyCertificate(provider)))
            .with_no_client_auth();
        let conn = ClientConnection::new(Arc::new(config), ServerName::from(addr.ip()))?;
        let mut stream = StreamOwned::new(conn, tcp);
        while stream.conn.is_handshaking() {
            stream
                .conn
                .complete_io(&mut stream.sock)
                .context("TLS handshake failed")?;
        }
        stream.sock.set_read_timeout(Some(POLL_INTERVAL))?;

        let (outgoing, to_send) = channel();
        let (deliver, incoming) = channel();
        let worker = std::thread::Builder::new()
            .name("cast-channel".into())
            .spawn(move || {
                if let Err(error) = run(stream, &to_send, &deliver) {
                    warn!("control channel closed: {error:#}");
                }
            })?;
        Ok(Self {
            outgoing,
            incoming,
            source_id: format!("sender-{}", rand::random::<u32>()),
            worker: Some(worker),
            local_addr,
        })
    }

    pub fn send(&self, destination: &str, namespace: &str, body: &Value) -> Result<()> {
        debug!(destination, namespace, body = %for_log(body), "send");
        self.outgoing
            .send(message(&self.source_id, destination, namespace, body))
            .context("control channel is closed")
    }

    pub fn open(&self, destination: &str) -> Result<()> {
        self.send(destination, NS_CONNECTION, &json!({"type": "CONNECT"}))
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        // Closing the queue lets the worker send what is left and then exit.
        self.outgoing = channel().0;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Without what would let a reader of the log in. People paste logs into bug reports.
fn for_log(body: &Value) -> Value {
    const SECRET: [&str; 5] = ["secret", "aesKey", "aesIvMask", "url", "sdp"];
    match body {
        Value::Object(all) => all
            .iter()
            .map(|(key, value)| {
                let hide = SECRET.contains(&key.as_str());
                let value = if hide {
                    "hidden".into()
                } else {
                    for_log(value)
                };
                (key.clone(), value)
            })
            .collect(),
        Value::Array(all) => all.iter().map(for_log).collect(),
        other => other.clone(),
    }
}

fn message(source: &str, destination: &str, namespace: &str, body: &Value) -> CastMessage {
    CastMessage {
        source_id: source.into(),
        destination_id: destination.into(),
        namespace: namespace.into(),
        payload_utf8: Some(body.to_string()),
        ..Default::default()
    }
}

type Tls = StreamOwned<ClientConnection, TcpStream>;

fn run(mut tls: Tls, outgoing: &Receiver<CastMessage>, deliver: &Sender<Incoming>) -> Result<()> {
    use std::sync::mpsc::TryRecvError;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        loop {
            match outgoing.try_recv() {
                Ok(message) => write_message(&mut tls, &message)?,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                    return Ok(());
                }
            }
        }
        match tls.read(&mut chunk) {
            Ok(0) => bail!("closed by the receiver"),
            Ok(n) => buffer.extend(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.into()),
        }
        while let Some(message) = split_message(&mut buffer)? {
            handle(&mut tls, message, deliver)?;
        }
    }
}

fn write_message(tls: &mut Tls, message: &CastMessage) -> Result<()> {
    let body = message.encode_to_vec();
    let mut frame = (body.len() as u32).to_be_bytes().to_vec();
    frame.extend(body);
    tls.write_all(&frame)?;
    tls.flush()?;
    Ok(())
}

fn split_message(buffer: &mut Vec<u8>) -> Result<Option<CastMessage>> {
    let Some(prefix) = buffer.first_chunk::<4>() else {
        return Ok(None);
    };
    let len = u32::from_be_bytes(*prefix) as usize;
    if len > MAX_MESSAGE_SIZE {
        bail!("oversized control message ({len} bytes)");
    }
    if buffer.len() < 4 + len {
        return Ok(None);
    }
    let message = CastMessage::decode(&buffer[4..4 + len])?;
    buffer.drain(..4 + len);
    Ok(Some(message))
}

fn handle(tls: &mut Tls, message: CastMessage, deliver: &Sender<Incoming>) -> Result<()> {
    let text = message.payload_utf8.as_deref().unwrap_or_default();
    let Ok(body) = serde_json::from_str::<Value>(text) else {
        trace!(namespace = message.namespace, "ignoring non-JSON message");
        return Ok(());
    };
    if message.namespace == NS_HEARTBEAT {
        if body["type"] == "PING" {
            let source = match message.destination_id.as_str() {
                "*" => "transport-0",
                id => id,
            };
            let pong = json!({"type": "PONG"});
            write_message(
                tls,
                &self::message(source, &message.source_id, NS_HEARTBEAT, &pong),
            )?;
        }
        return Ok(());
    }
    debug!(source = message.source_id, namespace = message.namespace, body = %for_log(&body), "received");
    // Nobody listening just means the session is shutting down.
    let _ = deliver.send(Incoming {
        source: message.source_id,
        namespace: message.namespace,
        body,
    });
    Ok(())
}

/// Cast devices use short-lived self-signed certificates, so there is nothing to
/// verify at the TLS level. The protocol proves device identity separately, with a
/// signed challenge, which this sender does not check yet.
#[derive(Debug)]
struct AcceptAnyCertificate(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for AcceptAnyCertificate {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_keep_no_secrets() {
        let body = json!({"type": "OFFER", "secret": "s1", "offer": {"streams": [
            {"index": 0, "aesKey": "s2", "aesIvMask": "s3"}]}, "url": "http://10.0.0.2/s4",
            "description": {"type": "offer", "sdp": "s5"}});
        let log = for_log(&body).to_string();
        assert!(log.contains("OFFER") && log.contains("index"));
        for secret in ["s1", "s2", "s3", "s4", "s5"] {
            assert!(!log.contains(secret), "{log}");
        }
    }

    #[test]
    fn messages_are_split_out_of_a_partial_stream() {
        let body = message("a", "b", "ns", &json!({"type": "X"})).encode_to_vec();
        let mut wire = (body.len() as u32).to_be_bytes().to_vec();
        wire.extend(&body);
        let mut buffer = wire[..wire.len() - 1].to_vec();
        assert!(split_message(&mut buffer).unwrap().is_none());
        buffer.push(*wire.last().unwrap());
        buffer.extend(&wire[..2]);
        let decoded = split_message(&mut buffer).unwrap().unwrap();
        assert_eq!(decoded.payload_utf8.unwrap(), r#"{"type":"X"}"#);
        assert_eq!(buffer, &wire[..2]);
    }

    #[test]
    fn oversized_message_is_an_error() {
        assert!(split_message(&mut vec![0xff; 8]).is_err());
    }
}
