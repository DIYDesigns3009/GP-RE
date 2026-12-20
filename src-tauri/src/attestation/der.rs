//! Minimal DER writer. Only what KeyDescription needs.

pub fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut o = vec![tag];
    def_len(&mut o, body.len());
    o.extend_from_slice(body);
    o
}

fn def_len(o: &mut Vec<u8>, n: usize) {
    if n < 0x80 {
        o.push(n as u8);
        return;
    }
    let b = n.to_be_bytes();
    let i = b.iter().position(|&x| x != 0).unwrap();
    o.push(0x80 | (b.len() - i) as u8);
    o.extend_from_slice(&b[i..]);
}

pub fn seq(parts: &[Vec<u8>]) -> Vec<u8> { tlv(0x30, &parts.concat()) }
pub fn set(parts: &[Vec<u8>]) -> Vec<u8> { tlv(0x31, &parts.concat()) }
pub fn octet(b: &[u8]) -> Vec<u8> { tlv(0x04, b) }
pub fn enumv(v: u8) -> Vec<u8> { tlv(0x0A, &[v]) }
pub fn boolv(v: bool) -> Vec<u8> { tlv(0x01, &[if v { 0xFF } else { 0x00 }]) }
pub fn nul() -> Vec<u8> { tlv(0x05, &[]) }
pub fn utf8(s: &str) -> Vec<u8> { tlv(0x0C, s.as_bytes()) }
pub fn explicit(t: u8, inner: &[u8]) -> Vec<u8> { tlv(0xA0 | t, inner) }
pub fn oid(parts: &[u8]) -> Vec<u8> { tlv(0x06, parts) }

pub fn int(v: i64) -> Vec<u8> {
    let b = v.to_be_bytes();
    let mut i = 0;
    while i < 7
        && ((b[i] == 0 && b[i + 1] & 0x80 == 0) || (b[i] == 0xFF && b[i + 1] & 0x80 != 0))
    {
        i += 1;
    }
    tlv(0x02, &b[i..])
}

pub const OID_KEY_ATTESTATION: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0xd6, 0x79, 0x02, 0x01, 0x11];
pub const OID_SHA256_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
pub const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
pub const OID_CN: &[u8] = &[0x55, 0x04, 0x03];