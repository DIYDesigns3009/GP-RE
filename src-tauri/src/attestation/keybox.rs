use anyhow::{bail, ensure, Context, Result};
use rsa::pkcs1v15::SigningKey;
use rsa::sha2::Sha256;
use rsa::signature::{SignatureEncoding, Signer};
use rsa::RsaPrivateKey;
use x509_parser::prelude::*;

use super::der;

const OID_ATTESTATION: &str = "1.3.6.1.4.1.11129.2.1.17";

pub enum Key {
    Rsa(Box<RsaPrivateKey>),
    Ec(Box<p256::ecdsa::SigningKey>),
}

pub struct Keybox {
    pub serial_hex: String,
    pub km: u32,
    pub patch: String,
    pub rkp: bool,
    key: Key,
    pub chain: Vec<Vec<u8>>, // leaf first, Google root last
}

impl Keybox {
    pub fn from_xml(xml: &str) -> Result<Self> {
        let mut pem_key = String::new();
        let mut pem_certs: Vec<String> = Vec::new();
        let mut rd = quick_xml::Reader::from_str(xml);
        rd.config_mut().trim_text(true);
        let mut buf = Vec::new();
        let mut in_key = false;
        loop {
            match rd.read_event_into(&mut buf) {
                Ok(quick_xml::events::Event::Start(e)) => {
                    if e.name().as_ref() == b"PrivateKey" {
                        in_key = true;
                    }
                }
                Ok(quick_xml::events::Event::Text(t)) => {
                    if in_key {
                        pem_key = t.unescape()?.into_owned();
                    }
                }
                Ok(quick_xml::events::Event::End(e)) => match e.name().as_ref() {
                    b"PrivateKey" => in_key = false,
                    b"Certificate" => {}
                    _ => {}
                },
                Ok(quick_xml::events::Event::CData(t)) => {
                    if in_key {
                        pem_key = String::from_utf8_lossy(&t).into_owned();
                    }
                }
                Ok(quick_xml::events::Event::Eof) => break,
                Err(e) => bail!("keybox xml: {e}"),
                _ => {}
            }
            buf.clear();
        }
        // Certificates: re-scan for PEM bodies (order preserved by index attribute).
        let mut rd = quick_xml::Reader::from_str(xml);
        rd.config_mut().trim_text(true);
        let mut cur_idx: Option<usize> = None;
        let mut cur = String::new();
        let mut pairs: Vec<(usize, String)> = Vec::new();
        loop {
            match rd.read_event_into(&mut buf) {
                Ok(quick_xml::events::Event::Start(e)) if e.name().as_ref() == b"Certificate" => {
                    cur_idx = e
                        .attributes()
                        .flatten()
                        .find(|a| a.key.as_ref() == b"index")
                        .and_then(|a| String::from_utf8_lossy(&a.value).parse().ok());
                    cur.clear();
                }
                Ok(quick_xml::events::Event::Text(t)) => cur.push_str(&t.unescape()?),
                Ok(quick_xml::events::Event::End(e)) if e.name().as_ref() == b"Certificate" => {
                    if let Some(i) = cur_idx.take() {
                        pairs.push((i, cur.clone()));
                    }
                    cur.clear();
                }
                Ok(quick_xml::events::Event::Eof) => break,
                Err(e) => bail!("keybox xml: {e}"),
                _ => {}
            }
            buf.clear();
        }
        pairs.sort_by_key(|(i, _)| *i);
        pem_certs = pairs.into_iter().map(|(_, p)| p).collect();
        ensure!(pem_certs.len() >= 2, "keybox needs a leaf and at least one CA");

        let chain: Vec<Vec<u8>> = pem_certs
            .iter()
            .map(|p| pem_to_der(p).context("bad certificate PEM"))
            .collect::<Result<_>>()?;

        let key = if pem_key.contains("EC PRIVATE KEY") {
            Key::Ec(Box::new(pem_to_ec(&pem_key)?))
        } else {
            Key::Rsa(Box::new(pem_to_rsa(&pem_key)?))
        };

        let (_, leaf) = X509Certificate::from_der(&chain[0]).context("leaf is not a cert")?;
        let serial_hex = format!("{:x}", leaf.raw_serial_as_u64().unwrap_or(0));
        let (km, patch, rkp) = read_attestation_ext(&chain[0])?;

        Ok(Self { serial_hex, km, patch, rkp, key, chain })
    }

    pub fn sign(&self, tbs: &[u8]) -> Result<(Vec<u8>, &'static [u8])> {
        use rsa::signature::SignatureEncoding as _;
        match &self.key {
            Key::Rsa(k) => {
                let sk = SigningKey::<Sha256>::new(**k.clone());
                let sig = sk.sign(tbs);
                Ok((sig.to_vec(), der::OID_SHA256_RSA))
            }
            Key::Ec(k) => {
                use p256::ecdsa::signature::Signer as _;
                let sig: p256::ecdsa::Signature = k.sign(tbs);
                Ok((sig.to_der().as_bytes().to_vec(), der::OID_ECDSA_SHA256))
            }
        }
    }

    pub fn verify_chain(&self) -> Result<()> {
        for w in self.chain.windows(2) {
            let (_, parent) = X509Certificate::from_der(&w[1])?;
            let (_, child) = X509Certificate::from_der(&w[0])?;
            child.verify_signature(&parent.public_key()).context("chain link")?;
        }
        let (_, root) = X509Certificate::from_der(self.chain.last().unwrap())?;
        ensure!(
            root.subject().to_string().contains("Google Hardware Attestation Root"),
            "root is not the Google Hardware Attestation Root: {}",
            root.subject()
        );
        Ok(())
    }

    pub fn leaf_issuer_der(&self) -> Result<Vec<u8>> {
        let (_, leaf) = X509Certificate::from_der(&self.chain[0])?;
        Ok(leaf.issuer().as_raw().to_vec())
    }

    pub fn leaf_validity_der(&self) -> Result<Vec<u8>> {
        let (_, leaf) = X509Certificate::from_der(&self.chain[0])?;
        Ok(leaf.validity().as_ref().to_vec())
    }
}

fn read_attestation_ext(der_cert: &[u8]) -> Result<(u32, String, bool)> {
    let (_, c) = X509Certificate::from_der(der_cert)?;
    let ext = c
        .extensions()
        .iter()
        .find(|e| e.oid.to_id_string() == OID_ATTESTATION)
        .context("leaf carries no key attestation extension")?;
    let inner = ext.value;
    let (km, patch, rkp) = super::chain::parse_key_description(inner)?;
    Ok((km, patch, rkp))
}

fn pem_to_der(pem: &str) -> Result<Vec<u8>> {
    use base64::Engine as _;
    let body: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("");
    Ok(base64::engine::general_purpose::STANDARD.decode(body.trim())?)
}

fn pem_to_rsa(pem: &str) -> Result<RsaPrivateKey> {
    use rsa::pkcs8::DecodePrivateKey as _;
    use rsa::pkcs1::DecodeRsaPrivateKey as _;
    if let Ok(k) = RsaPrivateKey::from_pkcs8_pem(pem) {
        return Ok(k);
    }
    Ok(RsaPrivateKey::from_pkcs1_pem(pem)?)
}

fn pem_to_ec(pem: &str) -> Result<p256::ecdsa::SigningKey> {
    use p256::pkcs8::DecodePrivateKey as _;
    use p256::elliptic_curve::SecretKey;
    if let Ok(k) = p256::ecdsa::SigningKey::from_pkcs8_pem(pem) {
        return Ok(k);
    }
    let sk = SecretKey::<p256::NistP256>::from_sec1_pem(pem)?;
    Ok(p256::ecdsa::SigningKey::from(sk))
}