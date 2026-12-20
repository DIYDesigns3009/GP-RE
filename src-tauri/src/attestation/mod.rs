//! Keybox-backed attestation for MEETS_DEVICE_INTEGRITY.

pub mod chain;
pub mod der;
pub mod keybox;

use anyhow::{Context, Result};
use std::path::Path;
use std::sync::OnceLock;

use keybox::Keybox;

static POOL: OnceLock<Vec<Keybox>> = OnceLock::new();

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Load and validate the keybox pool. Call once at startup.
pub fn init(dir: &Path) -> Result<usize> {
    let mut loaded = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("xml") {
                continue;
            }
            let xml = std::fs::read_to_string(&p)?;
            match Keybox::from_xml(&xml) {
                Ok(kb) => match kb.verify_chain() {
                    Ok(()) => {
                        tracing::info!("keybox {} loaded (km {}, patch {})", kb.serial_hex, kb.km, kb.patch);
                        loaded.push(kb);
                    }
                    Err(e) => tracing::warn!("keybox {} chain invalid: {e}", p.display()),
                },
                Err(e) => tracing::warn!("keybox {} unparseable: {e}", p.display()),
            }
        }
    }
    let n = loaded.len();
    let _ = POOL.set(loaded);
    Ok(n)
}

pub fn assign(sdk: u8, patch: &str) -> Option<&'static Keybox> {
    POOL.get()?.iter().find(|k| {
        k.patch.as_str() <= patch && (k.km >= 400 || sdk < 33)
    })
}

/// Build the four-cert chain for a VM challenge.
pub fn chain_for(
    challenge: &[u8],
    package: &str,
    cert_sha256: &[u8],
    version_code: i64,
    sdk: u8,
    patch: &str,
    boot_key: &[u8],
    boot_hash: &[u8],
) -> Result<Vec<Vec<u8>>> {
    let kb = assign(sdk, patch).context("no usable keybox for this profile")?;
    let p = chain::ChainParams {
        challenge,
        package,
        cert_sha256,
        version_code,
        sdk,
        os_patch: patch.to_string(),
        boot_key,
        boot_hash,
    };
    let chain = chain::build_chain(&p, kb)?;
    // Assert the binding before handing it over.
    debug_assert!(contains(&chain[0], challenge));
    Ok(chain)
}

/// `[len:u32 BE][DER]` × N — the framing the VM consumes.
pub fn encode_chain(chain: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for c in chain {
        out.extend_from_slice(&(c.len() as u32).to_be_bytes());
        out.extend_from_slice(c);
    }
    out
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len().min(hay.len())).any(|w| w == needle)
}

/// Scan a DroidGuard blob for anything that parses as an X.509 certificate.
/// Encrypted blobs usually yield nothing — this is diagnostic, not extraction.
pub fn inspect_blob(blob: &[u8]) -> Vec<(usize, usize, String)> {
    use x509_parser::prelude::*;
    let mut hits = Vec::new();
    for i in 0..blob.len().saturating_sub(4) {
        if blob[i] != 0x30 || blob[i + 1] != 0x82 {
            continue;
        }
        let len = u16::from_be_bytes([blob[i + 2], blob[i + 3]]) as usize;
        let end = i + 4 + len;
        if end > blob.len() {
            continue;
        }
        if let Ok((_, c)) = X509Certificate::from_der(&blob[i..end]) {
            hits.push((i, end - i, c.subject().to_string()));
        }
    }
    hits
}