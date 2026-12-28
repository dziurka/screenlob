// SPDX-License-Identifier: GPL-3.0-only AND MIT
// Parts: Copyright (C) 2026 The RustPlay contributors

//! Pairing as HomeKit does it: once with a PIN that the TV shows (SRP-6a), and from then on
//! with the keys both sides have saved.

use std::collections::HashMap;

use anyhow::{Context, Result, bail, ensure};
use aws_lc_rs::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{EphemeralPrivateKey, UnparsedPublicKey, X25519, agree_ephemeral};
use aws_lc_rs::digest::{SHA512, digest};
use aws_lc_rs::hkdf::{HKDF_SHA512, Salt};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{self, Ed25519KeyPair, KeyPair};
use num_bigint::BigUint;
use serde::{Deserialize, Serialize};

use crate::NAME;
use crate::hex;

mod tag {
    pub const METHOD: u8 = 0;
    pub const IDENTIFIER: u8 = 1;
    pub const SALT: u8 = 2;
    pub const PUBLIC_KEY: u8 = 3;
    pub const PROOF: u8 = 4;
    pub const ENCRYPTED: u8 = 5;
    pub const STATE: u8 = 6;
    pub const ERROR: u8 = 7;
    pub const SIGNATURE: u8 = 10;
    pub const NAME: u8 = 17;
}

/// What is left after pairing. The TV knows our public key, and we know its.
#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    /// What we call ourselves.
    id: String,
    /// Seed of our signing key.
    secret: String,
    tv_public: String,
}

/// Sends a request and returns the body of the answer.
pub trait Post {
    /// `id` is what we call ourselves.
    fn post(&mut self, path: &str, id: &str, body: &[u8]) -> Result<Vec<u8>>;
}

/// The TV did not accept our proof, so pairing has to start over.
#[derive(Debug)]
pub struct Refused(u8);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.0 {
            2 => "the TV did not accept the PIN or our saved keys",
            3 => "the TV wants us to wait before pairing again",
            4 => "the TV is paired with too many devices",
            5 => "too many wrong PINs; restart the TV to pair",
            6 => "the TV does not allow pairing now",
            7 => "the TV is busy pairing with another device",
            _ => "the TV refused to pair",
        })
    }
}

impl std::error::Error for Refused {}

/// The TV has other keys than when we paired. It was reset, or it is another one.
#[derive(Debug)]
pub struct Stranger;

impl std::fmt::Display for Stranger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("this is not the TV we paired with")
    }
}

fn encode(items: &[(u8, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (tag, value) in items {
        if value.is_empty() {
            out.extend([*tag, 0]);
        }
        for part in value.chunks(255) {
            out.extend([*tag, part.len() as u8]);
            out.extend(part);
        }
    }
    out
}

fn decode(mut data: &[u8]) -> Result<HashMap<u8, Vec<u8>>> {
    let mut found: HashMap<u8, Vec<u8>> = HashMap::new();
    while let [tag, len, rest @ ..] = data {
        let len = usize::from(*len);
        ensure!(rest.len() >= len, "broken pairing message");
        // Long values come in several parts.
        found.entry(*tag).or_default().extend(&rest[..len]);
        data = &rest[len..];
    }
    if let Some(&code) = found.get(&tag::ERROR).and_then(|e| e.first()) {
        return Err(Refused(code).into());
    }
    Ok(found)
}

fn take(fields: &mut HashMap<u8, Vec<u8>>, tag: u8) -> Result<Vec<u8>> {
    fields
        .remove(&tag)
        .with_context(|| format!("the TV left out field {tag} while pairing"))
}

pub fn derive(secret: &[u8], salt: &str, info: &str) -> [u8; 32] {
    let mut key = [0; 32];
    Salt::new(HKDF_SHA512, salt.as_bytes())
        .extract(secret)
        .expand(&[info.as_bytes()], HKDF_SHA512)
        .and_then(|okm| {
            // The length of the output is that of the hash, so take the front of it.
            let mut whole = [0; 64];
            okm.fill(&mut whole)?;
            key.copy_from_slice(&whole[..32]);
            Ok(())
        })
        .expect("the length is right");
    key
}

pub fn cipher(key: &[u8; 32]) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).expect("the length is right"))
}

fn label(text: &[u8; 8]) -> Nonce {
    let mut nonce = [0; 12];
    nonce[4..].copy_from_slice(text);
    Nonce::assume_unique_for_key(nonce)
}

fn seal(key: &[u8; 32], name: &[u8; 8], data: &[u8]) -> Result<Vec<u8>> {
    let mut data = data.to_vec();
    cipher(key).seal_in_place_append_tag(label(name), Aad::empty(), &mut data)?;
    Ok(data)
}

fn open(key: &[u8; 32], name: &[u8; 8], mut data: Vec<u8>) -> Result<Vec<u8>> {
    let len = cipher(key)
        .open_in_place(label(name), Aad::empty(), &mut data)
        .ok()
        .context("cannot decrypt what the TV sent while pairing")?
        .len();
    data.truncate(len);
    Ok(data)
}

fn verify(public: &[u8], message: &[u8], signature: &[u8]) -> Result<()> {
    signature::UnparsedPublicKey::new(&signature::ED25519, public)
        .verify(message, signature)
        .ok()
        .context(Stranger)
}

fn sha512(parts: &[&[u8]]) -> Vec<u8> {
    digest(&SHA512, &parts.concat()).as_ref().to_vec()
}

/// The 3072-bit group of RFC 5054.
const PRIME: &[u8] = b"FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3BE39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF";
const PRIME_LEN: usize = 384;

fn padded(n: &BigUint) -> Vec<u8> {
    let bytes = n.to_bytes_be();
    [vec![0; PRIME_LEN.saturating_sub(bytes.len())], bytes].concat()
}

/// Our half of proving that both sides know the PIN without sending it.
struct Srp {
    public: Vec<u8>,
    proof: Vec<u8>,
    /// What the TV has to answer.
    expected: Vec<u8>,
    key: Vec<u8>,
}

impl Srp {
    fn new(pin: &str, salt: &[u8], theirs: &[u8], secret: &[u8; 32]) -> Result<Self> {
        let n = BigUint::parse_bytes(PRIME, 16).context("prime")?;
        let g = BigUint::from(5u8);
        let theirs = BigUint::from_bytes_be(theirs) % &n;
        ensure!(theirs != BigUint::ZERO, "the TV sent a bad key");
        let a = BigUint::from_bytes_be(secret);
        let ours = g.modpow(&a, &n);
        let hash = |parts: &[&[u8]]| BigUint::from_bytes_be(&sha512(parts));

        let k = hash(&[&padded(&n), &padded(&g)]);
        let x = hash(&[salt, &sha512(&[b"Pair-Setup:", pin.as_bytes()])]);
        let u = hash(&[&padded(&ours), &padded(&theirs)]);
        let base = (&theirs + &n - k * g.modpow(&x, &n) % &n) % &n;
        let shared = base.modpow(&(a + u * x), &n);

        let key = sha512(&[&shared.to_bytes_be()]);
        let group: Vec<u8> = sha512(&[&n.to_bytes_be()])
            .iter()
            .zip(sha512(&[&g.to_bytes_be()]))
            .map(|(a, b)| a ^ b)
            .collect();
        let public = ours.to_bytes_be();
        let proof = sha512(&[
            &group,
            &sha512(&[b"Pair-Setup"]),
            salt,
            &public,
            &theirs.to_bytes_be(),
            &key,
        ]);
        Ok(Self {
            expected: sha512(&[&public, &proof, &key]),
            public,
            proof,
            key,
        })
    }
}

pub fn uuid() -> String {
    let mut id = hex::encode(&rand::random::<[u8; 16]>()).to_uppercase();
    for at in [20, 16, 12, 8] {
        id.insert(at, '-');
    }
    id
}

/// Pairs with a PIN. `pin` is called once the TV shows it.
pub fn pair(tv: &mut impl Post, pin: impl FnOnce() -> Result<String>) -> Result<Credentials> {
    let id = uuid();
    tv.post("/pair-pin-start", &id, &[])?;
    let first = encode(&[(tag::METHOD, &[0]), (tag::STATE, &[1])]);
    let mut answer = decode(&tv.post("/pair-setup", &id, &first)?)?;
    let salt = take(&mut answer, tag::SALT)?;
    let theirs = take(&mut answer, tag::PUBLIC_KEY)?;
    let srp = Srp::new(&pin()?, &salt, &theirs, &rand::random())?;

    let third = encode(&[
        (tag::STATE, &[3]),
        (tag::PUBLIC_KEY, &srp.public),
        (tag::PROOF, &srp.proof),
    ]);
    let mut answer = decode(&tv.post("/pair-setup", &id, &third)?)?;
    if take(&mut answer, tag::PROOF)? != srp.expected {
        bail!("the TV does not know the PIN it shows");
    }

    let seed: [u8; 32] = rand::random();
    let ours = Ed25519KeyPair::from_seed_unchecked(&seed)?;
    let public = ours.public_key().as_ref();
    let sign = |name: &str| {
        derive(
            &srp.key,
            &format!("Pair-Setup-{name}-Sign-Salt"),
            &format!("Pair-Setup-{name}-Sign-Info"),
        )
    };
    let signature = ours.sign(&[&sign("Controller")[..], id.as_bytes(), public].concat());
    // A dictionary with one entry in Apple's OPACK format.
    let name = [
        b"\xe1\x44name",
        &[0x40 + NAME.len() as u8][..],
        NAME.as_bytes(),
    ]
    .concat();
    let key = derive(
        &srp.key,
        "Pair-Setup-Encrypt-Salt",
        "Pair-Setup-Encrypt-Info",
    );
    let about_us = encode(&[
        (tag::IDENTIFIER, id.as_bytes()),
        (tag::PUBLIC_KEY, public),
        (tag::SIGNATURE, signature.as_ref()),
        (tag::NAME, &name),
    ]);
    let fifth = encode(&[
        (tag::STATE, &[5]),
        (tag::ENCRYPTED, &seal(&key, b"PS-Msg05", &about_us)?),
    ]);
    let mut answer = decode(&tv.post("/pair-setup", &id, &fifth)?)?;
    let sealed = take(&mut answer, tag::ENCRYPTED)?;
    let mut about_tv = decode(&open(&key, b"PS-Msg06", sealed)?)?;
    let tv_id = take(&mut about_tv, tag::IDENTIFIER)?;
    let tv_public = take(&mut about_tv, tag::PUBLIC_KEY)?;
    verify(
        &tv_public,
        &[&sign("Accessory")[..], &tv_id, &tv_public].concat(),
        &take(&mut about_tv, tag::SIGNATURE)?,
    )?;
    Ok(Credentials {
        id,
        secret: hex::encode(&seed),
        tv_public: hex::encode(&tv_public),
    })
}

/// Proves to the TV that we are the one it paired with, and the other way round. Returns
/// the secret that all keys of the session come from.
pub fn connect(tv: &mut impl Post, saved: &Credentials) -> Result<[u8; 32]> {
    let ours = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new())?;
    let public = ours.compute_public_key()?;
    let first = encode(&[(tag::STATE, &[1]), (tag::PUBLIC_KEY, public.as_ref())]);
    let mut answer = decode(&tv.post("/pair-verify", &saved.id, &first)?)?;
    let theirs = take(&mut answer, tag::PUBLIC_KEY)?;
    let shared: [u8; 32] = agree_ephemeral(
        ours,
        UnparsedPublicKey::new(&X25519, &theirs),
        aws_lc_rs::error::Unspecified,
        |secret| secret.try_into().map_err(|_| aws_lc_rs::error::Unspecified),
    )?;
    let key = derive(
        &shared,
        "Pair-Verify-Encrypt-Salt",
        "Pair-Verify-Encrypt-Info",
    );
    let sealed = take(&mut answer, tag::ENCRYPTED)?;
    let mut about_tv = decode(&open(&key, b"PV-Msg02", sealed)?)?;
    let tv_id = take(&mut about_tv, tag::IDENTIFIER)?;
    verify(
        &hex::decode(&saved.tv_public).context("saved keys are damaged")?,
        &[&theirs[..], &tv_id, public.as_ref()].concat(),
        &take(&mut about_tv, tag::SIGNATURE)?,
    )?;

    let secret = hex::decode(&saved.secret).context("saved keys are damaged")?;
    let signature = Ed25519KeyPair::from_seed_unchecked(&secret)?
        .sign(&[public.as_ref(), saved.id.as_bytes(), &theirs].concat());
    let about_us = encode(&[
        (tag::IDENTIFIER, saved.id.as_bytes()),
        (tag::SIGNATURE, signature.as_ref()),
    ]);
    let third = encode(&[
        (tag::STATE, &[3]),
        (tag::ENCRYPTED, &seal(&key, b"PV-Msg03", &about_us)?),
    ]);
    decode(&tv.post("/pair-verify", &saved.id, &third)?)?;
    Ok(shared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_values_are_split_and_joined() {
        let long = vec![7; 600];
        let bytes = encode(&[(tag::STATE, &[1]), (tag::PUBLIC_KEY, &long)]);
        assert_eq!(bytes.len(), 3 + 600 + 3 * 2);
        let fields = decode(&bytes).unwrap();
        assert_eq!(fields[&tag::PUBLIC_KEY], long);
        assert!(decode(&[3, 9, 1]).is_err());
        let refused = decode(&[tag::STATE, 1, 4, tag::ERROR, 1, 2]).unwrap_err();
        assert!(refused.is::<Refused>());
    }

    #[test]
    fn both_sides_of_srp_agree() {
        // The TV's side, written out from RFC 5054.
        let n = BigUint::parse_bytes(PRIME, 16).unwrap();
        let g = BigUint::from(5u8);
        let hash = |parts: &[&[u8]]| BigUint::from_bytes_be(&sha512(parts));
        let salt = [9; 16];
        let x = hash(&[&salt, &sha512(&[b"Pair-Setup:1234"])]);
        let verifier = g.modpow(&x, &n);
        let b = BigUint::from_bytes_be(&[3; 32]);
        let k = hash(&[&padded(&n), &padded(&g)]);
        let theirs = (k * &verifier + g.modpow(&b, &n)) % &n;
        let ours = Srp::new("1234", &salt, &theirs.to_bytes_be(), &[5; 32]).unwrap();
        let a = BigUint::from_bytes_be(&ours.public);
        let u = hash(&[&padded(&a), &padded(&theirs)]);
        let shared = (a * verifier.modpow(&u, &n)).modpow(&b, &n);
        assert_eq!(ours.key, sha512(&[&shared.to_bytes_be()]));
        assert!(Srp::new("1234", &salt, &n.to_bytes_be(), &[5; 32]).is_err());
    }
}
