// SPDX-License-Identifier: GPL-3.0-only AND BSD-2-Clause

//! The web server clients pair with and ask for streams on.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::signature::{self, UnparsedPublicKey, VerificationAlgorithm};
use rustls::client::danger::HandshakeSignatureValid;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, ServerConfig, ServerConnection,
    SignatureScheme, StreamOwned,
};
use tracing::{debug, info, warn};
use x509_parser::prelude::{FromDer, X509Certificate};

use super::identity::{Identity, Pairing, fingerprint};
use super::{AUDIO, Event, HTTP, HTTPS, RTSP, Session, Shared, lock};
use crate::hex;

const APP: u32 = 1;
const PIN_TIMEOUT: Duration = Duration::from_secs(120);

/// Takes any client certificate, but makes sure the client owns it. Whether it is a paired
/// one is up to each request.
#[derive(Debug)]
struct AnyCertificate;

fn verify(
    message: &[u8],
    certificate: &CertificateDer<'_>,
    signed: &DigitallySignedStruct,
) -> Result<HandshakeSignatureValid, rustls::Error> {
    let algorithm: &dyn VerificationAlgorithm = match signed.scheme {
        SignatureScheme::RSA_PKCS1_SHA256 => &signature::RSA_PKCS1_2048_8192_SHA256,
        SignatureScheme::RSA_PKCS1_SHA384 => &signature::RSA_PKCS1_2048_8192_SHA384,
        SignatureScheme::RSA_PKCS1_SHA512 => &signature::RSA_PKCS1_2048_8192_SHA512,
        SignatureScheme::RSA_PSS_SHA256 => &signature::RSA_PSS_2048_8192_SHA256,
        SignatureScheme::RSA_PSS_SHA384 => &signature::RSA_PSS_2048_8192_SHA384,
        SignatureScheme::RSA_PSS_SHA512 => &signature::RSA_PSS_2048_8192_SHA512,
        _ => return Err(CertificateError::BadSignature.into()),
    };
    let (_, parsed) = X509Certificate::from_der(certificate)
        .map_err(|_| rustls::Error::from(CertificateError::BadEncoding))?;
    UnparsedPublicKey::new(algorithm, &parsed.public_key().subject_public_key.data)
        .verify(message, signed.signature())
        .map_err(|_| rustls::Error::from(CertificateError::BadSignature))?;
    Ok(HandshakeSignatureValid::assertion())
}

impl ClientCertVerifier for AnyCertificate {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn client_auth_mandatory(&self) -> bool {
        false
    }

    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify(message, certificate, signed)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify(message, certificate, signed)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
            SignatureScheme::RSA_PSS_SHA512,
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::RSA_PKCS1_SHA384,
            SignatureScheme::RSA_PKCS1_SHA512,
        ]
    }
}

pub fn tls_config(identity: &Identity) -> Result<Arc<ServerConfig>> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_client_cert_verifier(Arc::new(AnyCertificate))
        .with_single_cert(
            vec![CertificateDer::from_pem_slice(
                identity.certificate.as_bytes(),
            )?],
            PrivateKeyDer::from_pem_slice(identity.key.as_bytes())?,
        )?;
    Ok(Arc::new(config))
}

pub fn serve(
    listener: TcpListener,
    tls: Option<Arc<ServerConfig>>,
    name: &str,
    shared: &Arc<Shared>,
) {
    let (name, shared) = (name.to_owned(), shared.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (name, tls, shared) = (name.clone(), tls.clone(), shared.clone());
            std::thread::spawn(move || {
                if let Err(e) = connection(stream, tls, &name, &shared) {
                    debug!("web request failed: {e:#}");
                }
            });
        }
    });
}

struct Call<'a> {
    shared: &'a Shared,
    name: &'a str,
    client: IpAddr,
    local: IpAddr,
    https: bool,
    paired: bool,
    parameters: HashMap<String, String>,
}

fn connection(
    stream: TcpStream,
    tls: Option<Arc<ServerConfig>>,
    name: &str,
    shared: &Shared,
) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let (client, local) = (stream.peer_addr()?.ip(), stream.local_addr()?.ip());
    let mut call = Call {
        shared,
        name,
        client,
        local,
        https: tls.is_some(),
        paired: false,
        parameters: HashMap::new(),
    };
    let Some(tls) = tls else {
        return respond(stream, &mut call);
    };
    let mut stream = StreamOwned::new(ServerConnection::new(tls)?, stream);
    while stream.conn.is_handshaking() {
        stream.conn.complete_io(&mut stream.sock)?;
    }
    if let Some([certificate, ..]) = stream.conn.peer_certificates() {
        call.paired = lock(&shared.identity).is_paired(&fingerprint(certificate));
    }
    respond(&mut stream, &mut call)?;
    stream.conn.send_close_notify();
    Ok(stream.flush()?)
}

fn respond(mut stream: impl Read + Write, call: &mut Call) -> Result<()> {
    let mut request = Vec::new();
    let mut chunk = [0; 4096];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk)?;
        ensure!(n > 0 && request.len() < 65536, "bad request");
        request.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&request);
    let target = text.split(' ').nth(1).context("no path")?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    call.parameters = parse_query(query);
    debug!(https = call.https, paired = call.paired, "GET {path}");
    let (status, body) = match route(path, call) {
        Ok(body) => ("200 OK", format!("<root status_code=\"200\">{body}</root>")),
        Err(e) => {
            warn!("{path}: {e:#}");
            let message = escape(&format!("{e:#}"));
            let body = format!("<root status_code=\"400\" status_message=\"{message}\"/>");
            let status = match path {
                "/appasset" => "404 Not Found",
                _ => "200 OK",
            };
            (status, body)
        }
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/xml\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )?;
    Ok(stream.flush()?)
}

/// The parameters we use are all numbers and hex, so there is nothing to unescape.
fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

fn route(path: &str, call: &Call) -> Result<String> {
    match path {
        "/serverinfo" => return Ok(server_info(call)),
        "/pair" => return pair(call),
        _ => {}
    }
    // Only HTTPS knows who is asking.
    ensure!(call.https && call.paired, "not paired");
    match path {
        "/applist" => Ok(format!(
            "<App><IsHdrSupported>0</IsHdrSupported><AppTitle>Desktop</AppTitle><ID>{APP}</ID></App>"
        )),
        "/launch" => {
            let url = launch(call)?;
            Ok(format!("{url}<gamesession>1</gamesession>"))
        }
        "/resume" => {
            let url = launch(call)?;
            Ok(format!("{url}<resume>1</resume>"))
        }
        "/cancel" => {
            *lock(&call.shared.session) = None;
            Ok("<cancel>1</cancel>".into())
        }
        _ => bail!("not supported"),
    }
}

fn server_info(call: &Call) -> String {
    let busy = lock(&call.shared.session).is_some();
    format!(
        "<hostname>{}</hostname><appversion>7.1.431.-1</appversion>\
         <GfeVersion>3.23.0.74</GfeVersion><uniqueid>{}</uniqueid>\
         <HttpsPort>{HTTPS}</HttpsPort><ExternalPort>{HTTP}</ExternalPort>\
         <mac>00:00:00:00:00:00</mac><LocalIP>{}</LocalIP>\
         <MaxLumaPixelsHEVC>0</MaxLumaPixelsHEVC>\
         <ServerCodecModeSupport>1</ServerCodecModeSupport>\
         <PairStatus>{}</PairStatus><currentgame>{}</currentgame>\
         <state>SUNSHINE_SERVER_{}</state>",
        escape(call.name),
        lock(&call.shared.identity).id,
        call.local,
        u8::from(call.paired),
        if busy { APP } else { 0 },
        if busy { "BUSY" } else { "FREE" },
    )
}

impl Call<'_> {
    fn parameter(&self, name: &str) -> Result<&str> {
        self.parameters
            .get(name)
            .map(String::as_str)
            .with_context(|| format!("no {name}"))
    }

    fn bytes(&self, name: &str) -> Result<Vec<u8>> {
        hex::decode(self.parameter(name)?).with_context(|| format!("bad {name}"))
    }
}

fn pair(call: &Call) -> Result<String> {
    let shared = call.shared;
    let step = |field: &str, value: &[u8]| {
        format!(
            "<paired>1</paired><{field}>{}</{field}>",
            hex::encode(value)
        )
    };
    let running = "no pairing under way";
    if call.parameters.get("phrase").map(String::as_str) == Some("getservercert") {
        let pairing = Pairing::new(&call.bytes("clientcert")?, call.bytes("salt")?)?;
        *lock(&shared.pairing) = Some(pairing);
        shared.events.send(Event::PinWanted)?;
        let started = Instant::now();
        while !lock(&shared.pairing).as_ref().context(running)?.has_pin() {
            ensure!(started.elapsed() < PIN_TIMEOUT, "nobody entered the PIN");
            std::thread::sleep(Duration::from_millis(100));
        }
        let certificate = lock(&shared.identity).certificate.clone();
        Ok(step("plaincert", certificate.as_bytes()))
    } else if call.parameters.contains_key("clientchallenge") {
        let challenge = call.bytes("clientchallenge")?;
        let pairing = lock(&shared.pairing);
        let answer = pairing
            .as_ref()
            .context(running)?
            .client_challenge(&lock(&shared.identity), &challenge)?;
        Ok(step("challengeresponse", &answer))
    } else if call.parameters.contains_key("serverchallengeresp") {
        let response = call.bytes("serverchallengeresp")?;
        let secret = lock(&shared.pairing)
            .as_mut()
            .context(running)?
            .challenge_response(&lock(&shared.identity), &response)?;
        Ok(step("pairingsecret", &secret))
    } else if call.parameters.contains_key("clientpairingsecret") {
        // Whatever comes of it, the PIN is used up.
        let pairing = lock(&shared.pairing).take().context(running)?;
        match pairing.client_secret(&call.bytes("clientpairingsecret")?) {
            Ok(client) => {
                lock(&shared.identity).add_paired(client)?;
                shared.events.send(Event::Paired)?;
                Ok("<paired>1</paired>".into())
            }
            Err(e) => {
                warn!("pairing failed: {e:#}");
                Ok("<paired>0</paired>".into())
            }
        }
    } else {
        // The client checks that it can now get in with its certificate.
        Ok(format!("<paired>{}</paired>", u8::from(call.paired)))
    }
}

fn launch(call: &Call) -> Result<String> {
    let key = call.bytes("rikey")?.try_into().ok().context("bad rikey")?;
    info!("{} asks for the screen", call.client);
    *lock(&call.shared.session) = Some(Session {
        client: call.client,
        key,
        request: None,
    });
    debug!("sound would be on port {AUDIO}");
    Ok(format!(
        "<sessionUrl0>rtsp://{}:{RTSP}</sessionUrl0>",
        call.local
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_and_escaping() {
        let q = parse_query("uniqueid=01&mode=1920x1080x60&empty=&odd");
        assert_eq!(q["mode"], "1920x1080x60");
        assert_eq!(q["empty"], "");
        assert!(!q.contains_key("odd"));
        assert_eq!(escape("a<\"&"), "a&lt;&quot;&amp;");
    }
}
