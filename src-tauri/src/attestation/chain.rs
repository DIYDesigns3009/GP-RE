use anyhow::{ensure, Context, Result};

use super::der::{self, *};
use super::keybox::Keybox;

/// Tags 1..8 of KeyDescription (schema v500).
const T_VERSION: u8 = 1;
const T_SECURITY_LEVEL: u8 = 2;
const T_KM_VERSION: u8 = 3;
const T_KM_SECURITY_LEVEL: u8 = 4;
const T_CHALLENGE: u8 = 5;
const T_UNIQUE_ID: u8 = 6;
const T_SW_ENFORCED: u8 = 7;
const T_HW_ENFORCED: u8 = 8;

pub struct ChainParams<'a> {
    pub challenge: &'a [u8],
    pub package: &'a str,
    pub cert_sha256: &'a [u8],
    pub version_code: i64,
    pub sdk: u8,
    pub os_patch: String,
    pub boot_key: &'a [u8],
    pub boot_hash: &'a [u8],
}

pub fn build_chain(p: &ChainParams<'_>, kb: &Keybox) -> Result<Vec<Vec<u8>>> {
    let kd = key_description(p)?;
    let ext = seq(&[
        oid(der::OID_KEY_ATTESTATION),
        octet(&kd),
    ]);
    let subject = seq(&[set(&[seq(&[oid(der::OID_CN), utf8("Android Keystore Key")])])]);

    let tbs = seq(&[
        explicit(0, &int(2)),                    // v3
        int(1),                                  // serial is always 1
        seq(&[oid(der::OID_SHA256_RSA)]),        // placeholder, replaced below
        kb.leaf_issuer_der()?,
        kb.leaf_validity_der()?,
        subject,
        explicit(3, &seq(&[ext])),
    ]);

    let (sig, alg) = kb.sign(&tbs)?;
    // Re-encode with the real algorithm OID.
    let tbs = seq(&[
        explicit(0, &int(2)),
        int(1),
        seq(&[oid(alg)]),
        kb.leaf_issuer_der()?,
        kb.leaf_validity_der()?,
        seq(&[set(&[seq(&[oid(der::OID_CN), utf8("Android Keystore Key")])])]),
        explicit(3, &seq(&[seq(&[
            oid(der::OID_KEY_ATTESTATION),
            octet(&key_description(p)?),
        ])])),
    ]);
    let (sig, alg) = if alg == der::OID_SHA256_RSA { (sig, alg) } else { kb.sign(&tbs)? };
    let _ = alg;

    let leaf = seq(&[
        tbs,
        seq(&[oid(alg)]),
        tlv(0x03, &[&[0x00u8][..], &sig].concat()),
    ]);

    let mut chain = vec![leaf];
    chain.extend_from_slice(&kb.chain[1..]);
    Ok(chain)
}

fn key_description(p: &ChainParams<'_>) -> Result<Vec<u8>> {
    let (y, m, d) = parse_patch(&p.os_patch);
    let patch_int = (y * 10000 + m * 100 + d) as i64;

    let rot = seq(&[
        octet(p.boot_key),
        boolv(true),      // deviceLocked
        enumv(0),         // Verified
        octet(p.boot_hash),
    ]);
    let app_id = attestation_app_id(p);

    let hw = seq(&[
        explicit(1, &set(&[enumv(2)])),           // purpose SIGN
        explicit(2, &int(3)),                     // algorithm EC
        explicit(3, &int(256)),                   // keySize
        explicit(4, &set(&[enumv(4)])),           // digest SHA-256
        explicit(6, &int(1)),                     // ecCurve P-256
        explicit(12, &nul()),                     // noAuthRequired
        explicit(702, &int(0)),                   // origin GENERATED
        explicit(704, &rot),                      // rootOfTrust
        explicit(705, &int(p.sdk as i64)),        // osVersion
        explicit(706, &int(patch_int)),           // osPatchLevel
        explicit(709, &app_id.clone()),           // attestationApplicationId
        explicit(718, &int(patch_int)),           // vendorPatchLevel
        explicit(719, &int(patch_int)),           // bootPatchLevel
    ]);
    let sw = seq(&[
        explicit(701, &int(super::now_unix())),
        explicit(709, &app_id),
    ]);

    Ok(seq(&[
        explicit(T_VERSION, &int(500)),
        explicit(T_SECURITY_LEVEL, &enumv(1)),
        explicit(T_KM_VERSION, &int(500)),
        explicit(T_KM_SECURITY_LEVEL, &enumv(1)),
        explicit(T_CHALLENGE, &octet(p.challenge)),
        explicit(T_UNIQUE_ID, &octet(&[])),
        explicit(T_SW_ENFORCED, &sw),
        explicit(T_HW_ENFORCED, &hw),
    ]))
}

fn attestation_app_id(p: &ChainParams<'_>) -> Vec<u8> {
    seq(&[
        seq(&[seq(&[octet(p.package.as_bytes()), int(p.version_code)])]),
        seq(&[octet(p.cert_sha256)]),
    ])
}

fn parse_patch(s: &str) -> (i64, i64, i64) {
    let mut it = s.split('-');
    let y = it.next().and_then(|v| v.parse().ok()).unwrap_or(2020);
    let m = it.next().and_then(|v| v.parse().ok()).unwrap_or(1);
    let d = it.next().and_then(|v| v.parse().ok()).unwrap_or(1);
    (y, m, d)
}

/// Parse a KeyDescription well enough to read keyMintVersion, patch level, RKP class.
pub fn parse_key_description(kd: &[u8]) -> Result<(u32, String, bool)> {
    let mut km = 0u32;
    let mut patch = String::new();
    let mut rkp = false;
    walk(kd, &mut |tag, val| match tag {
        T_KM_VERSION => km = read_int(val) as u32,
        T_HW_ENFORCED => {
            if let Some(p) = find_tagged(val, 706) {
                patch = format_patch(read_int(p) as i64);
            }
            rkp = find_tagged(val, 723).is_some();
        }
        _ => {}
    })?;
    ensure!(km > 0, "keybox KeyDescription has no keyMintVersion");
    ensure!(!patch.is_empty(), "keybox KeyDescription has no osPatchLevel");
    Ok((km, patch, rkp))
}

fn format_patch(v: i64) -> String {
    format!("{:04}-{:02}-{:02}", v / 10000, (v / 100) % 100, v % 100)
}

fn read_int(der: &[u8]) -> i64 {
    // der[0] = 0x02, der[1] = len
    let len = der[1] as usize;
    let mut v: i64 = 0;
    for b in &der[2..2 + len] {
        v = (v << 8) | *b as i64;
    }
    v
}

fn walk(der: &[u8], f: &mut impl FnMut(u8, &[u8])) -> Result<()> {
    let mut i = 0;
    while i + 2 <= der.len() {
        if der[i] != 0xA0 {
            i += 1;
            continue;
        }
        let tag = der[i] & 0x1F;
        let len = der[i + 1] as usize;
        if i + 2 + len > der.len() {
            break;
        }
        f(tag, &der[i + 2..i + 2 + len]);
        i += 2 + len;
    }
    Ok(())
}

fn find_tagged<'a>(der: &'a [u8], want: u8) -> Option<&'a [u8]> {
    let mut i = 0;
    while i + 2 <= der.len() {
        if der[i] != 0xA0 {
            i += 1;
            continue;
        }
        let tag = der[i] & 0x1F;
        let len = der[i + 1] as usize;
        if i + 2 + len > der.len() {
            return None;
        }
        if tag == want {
            return Some(&der[i + 2..i + 2 + len]);
        }
        i += 2 + len;
    }
    None
}