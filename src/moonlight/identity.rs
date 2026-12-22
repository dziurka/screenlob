//! Who we are, whom we have paired with, and the pairing handshake.
//!
//! Both sides prove that they know the PIN shown on the client, and that they own the
//! certificate they sent. After that, the certificate alone identifies them.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use aes::Aes128;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{
    RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_SHA256, RsaKeyPair, UnparsedPublicKey,
};
use serde::{Deserialize, Serialize};
use x509_parser::prelude::{FromDer, X509Certificate, parse_x509_pem};

#[derive(Serialize, Deserialize)]
pub struct Identity {
    pub id: String,
    pub certificate: String,
    pub key: String,
    /// SHA-256 of the certificates of paired clients.
    paired: Vec<String>,
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

pub fn fingerprint(certificate_der: &[u8]) -> String {
    hex(digest(&SHA256, certificate_der).as_ref())
}

fn path() -> Result<PathBuf> {
    Ok(crate::capture::state_dir()
        .context("no home directory")?
        .join("moonlight.json"))
}

impl Identity {
    pub fn load_or_create() -> Result<Self> {
        match std::fs::read(path()?) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("{} is damaged", path().unwrap_or_default().display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let new = Self::create()?;
                new.save()?;
                Ok(new)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn create() -> Result<Self> {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256)?;
        let certificate =
            rcgen::CertificateParams::new(vec!["dziuracast".into()])?.self_signed(&key)?;
        Ok(Self {
            id: hex(&rand::random::<[u8; 8]>()).to_uppercase(),
            certificate: certificate.pem(),
            key: key.serialize_pem(),
            paired: Vec::new(),
        })
    }

    fn save(&self) -> Result<()> {
        let path = path()?;
        std::fs::create_dir_all(path.parent().context("no parent")?)?;
        // It holds the private key. Written aside first, so a crash cannot damage it.
        let new = path.with_extension("new");
        let _ = std::fs::remove_file(&new);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?
            .write_all(&serde_json::to_vec_pretty(self)?)?;
        Ok(std::fs::rename(new, path)?)
    }

    pub fn is_paired(&self, fingerprint: &str) -> bool {
        self.paired.iter().any(|p| p == fingerprint)
    }

    pub fn add_paired(&mut self, fingerprint: String) -> Result<()> {
        if !self.is_paired(&fingerprint) {
            self.paired.push(fingerprint);
            self.save()?;
        }
        Ok(())
    }

    fn sign(&self, data: &[u8]) -> Result<Vec<u8>> {
        let (_, pem) = parse_x509_pem(self.key.as_bytes())?;
        let key = RsaKeyPair::from_pkcs8(&pem.contents)?;
        let mut signature = vec![0; key.public_modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            data,
            &mut signature,
        )?;
        Ok(signature)
    }
}

/// One attempt of one client to pair.
pub struct Pairing {
    client: Vec<u8>,
    salt: Vec<u8>,
    key: Option<Aes128>,
    secret: [u8; 16],
    challenge: [u8; 16],
    client_hash: Option<Vec<u8>>,
}

impl Pairing {
    pub fn new(certificate_pem: &[u8], salt: Vec<u8>) -> Result<Self> {
        ensure!(salt.len() == 16, "bad salt");
        let (_, pem) = parse_x509_pem(certificate_pem)?;
        X509Certificate::from_der(&pem.contents)?;
        Ok(Self {
            client: pem.contents,
            salt,
            key: None,
            secret: rand::random(),
            challenge: rand::random(),
            client_hash: None,
        })
    }

    pub fn set_pin(&mut self, pin: &str) {
        let hash = digest(&SHA256, &[&self.salt, pin.as_bytes()].concat());
        self.key = Some(Aes128::new(GenericArray::from_slice(&hash.as_ref()[..16])));
    }

    pub fn has_pin(&self) -> bool {
        self.key.is_some()
    }

    fn key(&self) -> Result<&Aes128> {
        self.key.as_ref().context("no PIN yet")
    }

    pub fn client_challenge(&self, identity: &Identity, challenge: &[u8]) -> Result<Vec<u8>> {
        let mut seen = decrypt(self.key()?, challenge)?;
        let (_, pem) = parse_x509_pem(identity.certificate.as_bytes())?;
        seen.extend(signature_of(&pem.contents)?);
        seen.extend(self.secret);
        let mut answer = digest(&SHA256, &seen).as_ref().to_vec();
        answer.extend(self.challenge);
        encrypt(self.key()?, &answer)
    }

    pub fn challenge_response(&mut self, identity: &Identity, response: &[u8]) -> Result<Vec<u8>> {
        self.client_hash = Some(decrypt(self.key()?, response)?);
        let mut secret = self.secret.to_vec();
        secret.extend(identity.sign(&self.secret)?);
        Ok(secret)
    }

    /// The last step. Returns the fingerprint of the client, which now is to be trusted.
    pub fn client_secret(self, secret: &[u8]) -> Result<String> {
        let (secret, signature) = secret.split_at_checked(16).context("secret too short")?;
        let expected = [&self.challenge[..], &signature_of(&self.client)?, secret].concat();
        let hash = self.client_hash.context("a step was left out")?;
        if hash != digest(&SHA256, &expected).as_ref() {
            bail!("wrong PIN");
        }
        let (_, certificate) = X509Certificate::from_der(&self.client)?;
        UnparsedPublicKey::new(
            &RSA_PKCS1_2048_8192_SHA256,
            &certificate.public_key().subject_public_key.data,
        )
        .verify(secret, signature)
        .ok()
        .context("the client does not own its certificate")?;
        Ok(fingerprint(&self.client))
    }
}

fn signature_of(certificate_der: &[u8]) -> Result<Vec<u8>> {
    let (_, certificate) = X509Certificate::from_der(certificate_der)?;
    Ok(certificate.signature_value.data.to_vec())
}

fn encrypt(key: &Aes128, data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len().is_multiple_of(16), "not whole blocks");
    let mut out = data.to_vec();
    for block in out.as_chunks_mut::<16>().0 {
        key.encrypt_block(GenericArray::from_mut_slice(block));
    }
    Ok(out)
}

fn decrypt(key: &Aes128, data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len().is_multiple_of(16), "not whole blocks");
    let mut out = data.to_vec();
    for block in out.as_chunks_mut::<16>().0 {
        key.decrypt_block(GenericArray::from_mut_slice(block));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays the client's part. Returns what the host makes of it.
    fn pair(host_pin: &str, client_pin: &str, owns_certificate: bool) -> Result<String> {
        let host = Identity::create()?;
        let client = Identity::create()?;
        let salt = vec![7; 16];
        let mut pairing = Pairing::new(client.certificate.as_bytes(), salt.clone())?;
        pairing.set_pin(host_pin);
        let hash = digest(&SHA256, &[&salt, client_pin.as_bytes()].concat());
        let key = Aes128::new(GenericArray::from_slice(&hash.as_ref()[..16]));

        let answer = pairing.client_challenge(&host, &encrypt(&key, &[1; 16])?)?;
        let challenge = decrypt(&key, &answer)?[32..48].to_vec();
        let (_, pem) = parse_x509_pem(client.certificate.as_bytes())?;
        let secret = [9; 16];
        let mine = [&challenge[..], &signature_of(&pem.contents)?, &secret].concat();
        let response = encrypt(&key, digest(&SHA256, &mine).as_ref())?;
        pairing.challenge_response(&host, &response)?;
        let signer = if owns_certificate { &client } else { &host };
        let sent = [&secret[..], &signer.sign(&secret)?].concat();
        let paired = pairing.client_secret(&sent)?;
        assert_eq!(paired, fingerprint(&pem.contents));
        Ok(paired)
    }

    #[test]
    fn only_the_right_pin_and_key_pair() {
        pair("1234", "1234", true).unwrap();
        assert!(pair("1234", "4321", true).is_err());
        assert!(pair("1234", "1234", false).is_err());
    }

    #[test]
    fn steps_cannot_be_left_out() {
        let client = Identity::create().unwrap();
        let new = || Pairing::new(client.certificate.as_bytes(), vec![0; 16]).unwrap();
        assert!(new().client_challenge(&client, &[0; 16]).is_err());
        let mut no_hash = new();
        no_hash.set_pin("1234");
        assert!(no_hash.client_secret(&[0; 272]).is_err());
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(unhex(&hex(&[0, 171, 255])), Some(vec![0, 171, 255]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("zz"), None);
        assert_eq!(unhex("éa"), None);
    }
}
