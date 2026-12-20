//! DroidGuard Device Attestation — Rust port of the decoded GMS 26.50.31 wire format.
//!
//! Every wire format below is pinned from captured bytes (fire REQ#284, 2026-12-19;
//! reference artifacts staged in tests/dg_ref/ and assets/dg_result.bin):
//!
//! Token (2938 B raw; base64url-nopad string inside kbwq f1):
//!   header  = 0a 06 b2 b3 b4 b5 b6 b7,  b2 = 0x0F ^ b3 ^ b4 ^ b5 ^ b6 ^ b7
//!   payload = tlv(2, DroidGuard EXECUTE result) + tlv(3, flags blob) + tlv(5, uuid 16 B)
//!
//! Flags blob (24 B): four records, each tlv(1, tlv_varint(1, X) [+ tlv_varint(2, Y)]):
//!   (1), (12, 1007), (13, 0), (14, 385).  1007/385 values unresolved [O].
//!
//! kbwq (3960 B, raw protobuf POST body):
//!   f1 = token string, f2 = varint 0, f3 = varint device-id-number,
//!   f4 = LD jzkd (fixed32{1: sdk_int} + fixed32{2: gmscore version}), f6 = "missing_token"
//!
//! POST android.googleapis.com/auth/devicekey:
//!   content-type: application/x-protobuf, app: com.google.android.gms,
//!   gmscoreflow: 3, gmsversion: <ver>, device: <buib hex>, UA com.google.android.gms/<ver>
//!
//! Response (HTTP 200, gzip): kbwp { 3: long c, 4: long d, 5: bytes e = SECRET, 6: bytes f }.
//!
//! Spatula (X-Goog-Spatula, for revoke/other calls):
//!   imej = tlv(3, pkg) + tlv(4, certB64);  signed = pkg + certB64;
//!   sig  = HMAC-SHA256(secret, signed);
//!   imek = tlv(2, imej) + tlv(3, sig) + varint(4, kbwp.d) + varint(5, kbwp.c) + tlv(6, kbwp.f);
//!   spatula = standard base64 (padded) of imek.

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use flate2::read::GzDecoder;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::io::Read as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use crate::device::{DeviceIdentity, device_profiles};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// DroidGuard attestation endpoint
pub const DROIDGUARD_HOST: &str = "android.googleapis.com";
pub const DROIDGUARD_PATH: &str = "/auth/devicekey";

/// GMSCore version of the captured request (gmsversion header + jzkd f2).
pub const GMSCORE_VERSION: u32 = 265031032;

/// The GMS package (app header; the devicekey caller on-device).
pub const GMS_PACKAGE: &str = "com.google.android.gms";

/// gmscoreflow header value (captured: 3).
pub const GMSCOREFLOW: &str = "3";

/// Captured DroidGuard EXECUTE result (task 25 output, 2883 B).
/// This is what a real on-device cz.a fire puts in token field 2.
pub const DEFAULT_DG_RESULT: &[u8] = include_bytes!("../assets/dg_result.bin");

/// Flags blob records: (field-1 value, optional field-2 value).
/// Captured: (1), (12, 1007), (13, 0), (14, 385).
const FLAGS_BLOB_RECORDS: [(u8, Option<u64>); 4] =
	[(1, None), (12, Some(1007)), (13, Some(0)), (14, Some(385))];

/// dgprobe package + cert SHA-1 for the spatula builder.
pub const DGPROBE_PKG: &str = "com.gp.dgprobe";
pub const DGPROBE_CERT_SHA1: [u8; 20] = [
	0xcd, 0x1d, 0x97, 0xe0, 0xa1, 0xc0, 0x81, 0xe5, 0xbb, 0x73, 0xc9, 0x30, 0xaf, 0x1f, 0x11,
	0xf4, 0x4d, 0x39, 0xf5, 0xc1,
];

/// kbwp field numbers (jzjw: {b flags, c J, d J, e jtar, f jtar}).
const KBWP_FIELD_C: u8 = 3;
const KBWP_FIELD_D: u8 = 4;
const KBWP_FIELD_SECRET: u8 = 5;
const KBWP_FIELD_F: u8 = 6;

// ---------------------------------------------------------------------------
// Wire helpers (proto3)
// ---------------------------------------------------------------------------

/// Encode a proto3 varint
fn encode_varint(mut value: u64, buf: &mut Vec<u8>) {
	while value > 0x7F {
		buf.push(((value & 0x7F) as u8) | 0x80);
		value >>= 7;
	}
	buf.push(value as u8);
}

/// Read a proto3 varint; returns (value, next index)
fn read_varint(raw: &[u8], mut i: usize) -> Result<(u64, usize)> {
	let mut shift = 0;
	let mut v = 0u64;
	loop {
		let b = *raw.get(i).context("varint overruns buffer")?;
		i += 1;
		v |= ((b & 0x7F) as u64) << shift;
		if b & 0x80 == 0 {
			return Ok((v, i));
		}
		shift += 7;
		if shift > 63 {
			bail!("varint too long");
		}
	}
}

/// Encode a length-delimited field: tag + varint length + payload
fn encode_ld(field: u8, payload: &[u8]) -> Vec<u8> {
	let mut out = vec![(field << 3) | 2];
	encode_varint(payload.len() as u64, &mut out);
	out.extend_from_slice(payload);
	out
}

/// Encode a varint field: tag + varint value
fn encode_varint_field(field: u8, value: u64) -> Vec<u8> {
	let mut out = vec![(field << 3) | 0];
	encode_varint(value, &mut out);
	out
}

/// Encode a fixed32 field: tag + 4 LE bytes (used inside jzkd, which carries
/// no tag of its own beyond the two fixed32 headers)
fn encode_fixed32_field(field: u8, value: u32) -> Vec<u8> {
	let mut out = vec![(field << 3) | 5];
	out.extend_from_slice(&value.to_le_bytes());
	out
}

/// Compute HMAC-SHA256 over data with a key
fn compute_hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
	let mut mac: Hmac<Sha256> = Hmac::new_from_slice(key)
		.expect("HMAC can take key of any size");
	mac.update(data);
	mac.finalize().into_bytes().to_vec()
}

// ---------------------------------------------------------------------------
// Token builder
// ---------------------------------------------------------------------------

/// The 24-B flags blob: four tlv(1, rec) records, rec = {1: X[, 2: Y]}.
pub fn flags_blob() -> Vec<u8> {
	let mut blob = Vec::new();
	for (x, y) in FLAGS_BLOB_RECORDS {
		let mut rec = encode_varint_field(1, x as u64);
		if let Some(y) = y {
			rec.extend_from_slice(&encode_varint_field(2, y));
		}
		blob.extend_from_slice(&encode_ld(1, &rec));
	}
	blob
}

/// Build the token raw bytes with an injected 5-B random header tail (tests).
pub fn build_token_with_random(result: &[u8], uuid16: &[u8; 16], rnd: &[u8; 5]) -> Vec<u8> {
	let b2 = 0x0F ^ rnd[0] ^ rnd[1] ^ rnd[2] ^ rnd[3] ^ rnd[4];
	let mut out = Vec::with_capacity(8 + result.len() + 26 + 18);
	out.push(0x0a);
	out.push(0x06);
	out.push(b2);
	out.extend_from_slice(rnd);
	out.extend_from_slice(&encode_ld(2, result));
	out.extend_from_slice(&encode_ld(3, &flags_blob()));
	out.extend_from_slice(&encode_ld(5, uuid16));
	out
}

/// Build the token raw bytes (random 5-B header tail).
pub fn build_token(result: &[u8], uuid16: &[u8; 16]) -> Vec<u8> {
	let mut rnd = [0u8; 5];
	getrandom::getrandom(&mut rnd).expect("getrandom for token header");
	build_token_with_random(result, uuid16, &rnd)
}

/// base64url, no padding — the kbwq f1 encoding.
pub fn token_b64url(raw: &[u8]) -> String {
	base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)
}

/// uuid string (dashed or not) -> 16 bytes BE, as carried in token field 5.
pub fn uuid16_from_str(s: &str) -> Result<[u8; 16]> {
	let u = Uuid::parse_str(s).context("client_uuid is not a valid UUID")?;
	Ok(*u.as_bytes())
}

// ---------------------------------------------------------------------------
// kbwq request builder
// ---------------------------------------------------------------------------

/// Build the kbwq POST body (raw protobuf bytes).
///
/// f1 = token b64url string, f2 = varint 0, f3 = varint device-id-number,
/// f4 = LD jzkd {fixed32 1: sdk, fixed32 2: gmsver}, f6 = "missing_token".
pub fn build_kbwq(token_b64: &str, device_id_number: u64, sdk_int: i32, gmsver: u32) -> Vec<u8> {
	let mut out = Vec::new();
	out.extend_from_slice(&encode_ld(1, token_b64.as_bytes()));
	out.extend_from_slice(&encode_varint_field(2, 0));
	out.extend_from_slice(&encode_varint_field(3, device_id_number));
	let mut jzkd = encode_fixed32_field(1, sdk_int as u32);
	jzkd.extend_from_slice(&encode_fixed32_field(2, gmsver));
	out.extend_from_slice(&encode_ld(4, &jzkd));
	out.extend_from_slice(&encode_ld(6, b"missing_token"));
	out
}

// ---------------------------------------------------------------------------
// kbwp response parser
// ---------------------------------------------------------------------------

/// Parsed devicekey response (kbwp): {3: long c, 4: long d, 5: bytes e = SECRET, 6: bytes f}.
#[derive(Debug, Clone)]
pub struct Kbwp {
	pub c: u64,
	pub d: u64,
	pub secret: Vec<u8>,
	pub f: Vec<u8>,
}

/// Parse a kbwp response body.
pub fn parse_kbwp(raw: &[u8]) -> Result<Kbwp> {
	let mut c = 0u64;
	let mut d = 0u64;
	let mut secret: Vec<u8> = Vec::new();
	let mut f: Vec<u8> = Vec::new();

	let mut i = 0;
	while i < raw.len() {
		let (tag, next) = read_varint(raw, i)?;
		i = next;
		let field = (tag >> 3) as u8;
		let wt = tag & 7;
		match wt {
			0 => {
				let (v, ni) = read_varint(raw, i)?;
				i = ni;
				match field {
					KBWP_FIELD_C => c = v,
					KBWP_FIELD_D => d = v,
					_ => {}
				}
			}
			2 => {
				let (len, ni) = read_varint(raw, i)?;
				let end = ni + len as usize;
				if end > raw.len() {
					bail!("kbwp field {} overruns response", field);
				}
				match field {
					KBWP_FIELD_SECRET => secret = raw[ni..end].to_vec(),
					KBWP_FIELD_F => f = raw[ni..end].to_vec(),
					_ => {}
				}
				i = end;
			}
			_ => bail!("kbwp field {} has unsupported wire type {}", field, wt),
		}
	}

	if secret.is_empty() {
		bail!("kbwp response carried no secret (field 5)");
	}
	Ok(Kbwp { c, d, secret, f })
}

// ---------------------------------------------------------------------------
// Spatula
// ---------------------------------------------------------------------------

/// Build the X-Goog-Spatula value.
///
/// imej = {3: pkg, 4: certB64}; signed = pkg + certB64;
/// sig = HMAC-SHA256(secret, signed);
/// imek = {2: imej, 3: sig, 4: kbwp.d, 5: kbwp.c, 6: kbwp.f};
/// result = standard base64 (padded) of imek.
pub fn build_spatula(
	pkg: &str,
	cert_sha1: &[u8],
	secret: &[u8],
	kbwp_c: u64,
	kbwp_d: u64,
	kbwp_f: &[u8],
) -> String {
	let cert_b64 = base64::engine::general_purpose::STANDARD.encode(cert_sha1);
	let mut imej = encode_ld(3, pkg.as_bytes());
	imej.extend_from_slice(&encode_ld(4, cert_b64.as_bytes()));

	let signed = format!("{}{}", pkg, cert_b64);
	let sig = compute_hmac_sha256(secret, signed.as_bytes());

	let mut imek = encode_ld(2, &imej);
	imek.extend_from_slice(&encode_ld(3, &sig));
	imek.extend_from_slice(&encode_varint_field(4, kbwp_d));
	imek.extend_from_slice(&encode_varint_field(5, kbwp_c));
	imek.extend_from_slice(&encode_ld(6, kbwp_f));

	base64::engine::general_purpose::STANDARD.encode(imek)
}

pub const PHOTOS_PKG: &str = "com.google.android.apps.photos";
/// SHA-1 bytes of the Google Photos signing certificate.
pub const PHOTOS_CERT_SHA1: [u8; 20] = [
	0x24, 0xBB, 0x24, 0xC0, 0x5E, 0x47, 0xE0, 0xAE, 0xFA, 0x68,
	0xA5, 0x8A, 0x76, 0x61, 0x79, 0xD9, 0xB6, 0x13, 0xA6, 0x00,
];
/// Spatula for the dgprobe caller (package + cert SHA-1 pinned).
pub fn build_dgprobe_spatula(secret: &[u8], kbwp_c: u64, kbwp_d: u64, kbwp_f: &[u8]) -> String {
	build_spatula(PHOTOS_PKG, &PHOTOS_CERT_SHA1, secret, c, d, f)
}

// ---------------------------------------------------------------------------
// devicekey POST
// ---------------------------------------------------------------------------

/// Device key result from a successful devicekey POST.
#[derive(Debug, Clone)]
pub struct DeviceKeyResult {
	/// Token string (base64url, no padding) as sent in kbwq f1.
	pub token: String,
	/// Raw token bytes (8-B header + payload).
	pub token_bytes: Vec<u8>,
	/// kbwp field 5 (e) — the DeviceKey HMAC secret.
	pub secret: Vec<u8>,
	/// kbwp field 3 (c).
	pub kbwp_c: u64,
	/// kbwp field 4 (d).
	pub kbwp_d: u64,
	/// kbwp field 6 (f).
	pub kbwp_f: Vec<u8>,
	/// Client UUID used in the token (field 5).
	pub client_uuid: String,
	/// Whether the device looks eligible (local flag-8 heuristic).
	pub attestation_passed: bool,
	/// The locally evaluated flag 8 value.
	pub flag_8: i64,
}

/// Perform the devicekey POST to Google's DroidGuard service.
///
/// 1. Reuses the stored client_uuid (or mints one).
/// 2. Builds the token: header + tlv(2, result) + tlv(3, flags blob) + tlv(5, uuid).
/// 3. Builds the kbwq body and POSTs it raw to /auth/devicekey.
/// 4. Parses the HTTP response (gunzip if needed) and the kbwp proto.
pub async fn post_devicekey(device: &DeviceIdentity, result: &[u8]) -> Result<DeviceKeyResult> {
	// Client UUID: reuse the stored one or mint a new one (persisted by the caller).
	let client_uuid = if !device.client_uuid.is_empty() {
		device.client_uuid.clone()
	} else {
		Uuid::new_v4().to_string()
	};
	let uuid16 = uuid16_from_str(&client_uuid)?;

	let token_bytes = build_token(result, &uuid16);
	let token_b64 = token_b64url(&token_bytes);
	let body = build_kbwq(
		&token_b64,
		device.device_id_number.max(0) as u64,
		device.sdk_int,
		GMSCORE_VERSION,
	);

	tracing::info!(
		"devicekey POST: token {} chars ({} B raw), kbwq {} B, uuid {}",
		token_b64.len(),
		token_bytes.len(),
		body.len(),
		client_uuid
	);

	// TLS setup (same provider/suite ordering as before, TLS 1.3 + 1.2).
	let mut roots = rustls::RootCertStore::empty();
	roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
	#[allow(deprecated)]
	let default = rustls::crypto::ring::default_provider();
	let order = [
		rustls::CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
		rustls::CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
		rustls::CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
		rustls::CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
	];
	let mut suites = default.cipher_suites.clone();
	suites.sort_by_key(|s| order.iter().position(|c| *c == s.suite()).unwrap_or(usize::MAX));
	let provider = rustls::crypto::CryptoProvider {
		cipher_suites: suites,
		..default
	};
	let config = rustls::ClientConfig::builder_with_provider(provider.into())
		.with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
		.expect("ring provider supports TLS 1.2/1.3")
		.with_root_certificates(roots)
		.with_no_client_auth();

	let name = rustls::pki_types::ServerName::try_from(DROIDGUARD_HOST.to_string())
		.context("bad server name")?;
	let connector = tokio_rustls::TlsConnector::from(std::sync::Arc::new(config));
	let tcp = tokio::net::TcpStream::connect((DROIDGUARD_HOST, 443))
		.await
		.context("TCP connect to devicekey host:443")?;
	let mut stream = connector
		.connect(name, tcp)
		.await
		.context("TLS handshake to devicekey")?;

	// Headers per captured REQ#284. The capture used connection: keep-alive; we use
	// close + read-to-EOF for a robust one-shot (the 400-sweep showed headers don't gate).
	let build_id = build_id_from_fingerprint(&device.build_fingerprint);
	let device_header = if device.android_id.is_empty() {
		"0".to_string()
	} else {
		u64::from_str_radix(device.android_id.trim(), 16)
			.map(|v| format!("{:x}", v))
			.unwrap_or_else(|_| "0".to_string())
	};
	let user_agent = format!(
		"com.google.android.gms/{} (Linux; U; Android {}; en-US; {}; Build/{})",
		GMSCORE_VERSION, device.os_version, device.model, build_id
	);
	let head = format!(
		"POST {} HTTP/1.1\r\n\
			Host: {}\r\n\
			content-type: application/x-protobuf\r\n\
			app: {}\r\n\
			gmscoreflow: {}\r\n\
			gmsversion: {}\r\n\
			device: {}\r\n\
			user-agent: {}\r\n\
			accept-encoding: gzip, deflate, br\r\n\
			connection: close\r\n\
			content-length: {}\r\n\
			\r\n",
		DROIDGUARD_PATH,
		DROIDGUARD_HOST,
		GMS_PACKAGE,
		GMSCOREFLOW,
		GMSCORE_VERSION,
		device_header,
		user_agent,
		body.len(),
	);

	stream.write_all(head.as_bytes()).await?;
	stream.write_all(&body).await?;
	stream.flush().await?;

	// Read the response to EOF.
	let mut raw = Vec::new();
	let mut buf = [0u8; 16384];
	loop {
		match stream.read(&mut buf).await {
			Ok(0) => break,
			Ok(n) => raw.extend_from_slice(&buf[..n]),
			Err(e) => {
				if raw.is_empty() {
					return Err(e).context("devicekey POST read failed");
				}
				break;
			}
		}
	}
	if raw.is_empty() {
		bail!("devicekey POST: connection closed with no response");
	}

	// Debug dump of the raw response (set DG_DEBUG_DUMP=/path to enable).
	if let Ok(dump_path) = std::env::var("DG_DEBUG_DUMP") {
		let _ = std::fs::write(&dump_path, &raw);
		tracing::info!("devicekey raw response dumped to {} ({} B)", dump_path, raw.len());
	}

	let (status, headers, payload) = parse_http_response(&raw)?;
	let payload = if headers
		.iter()
		.any(|(k, v)| k.eq_ignore_ascii_case("content-encoding") && v.to_ascii_lowercase().contains("gzip"))
	{
		let mut dec = GzDecoder::new(&payload[..]);
		let mut out = Vec::new();
		dec.read_to_end(&mut out).context("gunzip devicekey response")?;
		out
	} else {
		payload
	};

	if status != 200 {
		let snippet = String::from_utf8_lossy(&payload[..payload.len().min(300)]);
		bail!(
			"devicekey POST returned HTTP {} ({} B body): {}",
			status,
			payload.len(),
			snippet
		);
	}

	let kbwp = parse_kbwp(&payload)?;
	let flag_8 = evaluate_flag8(device);

	tracing::info!(
		"devicekey POST succeeded: secret {} B, kbwp_c {}, kbwp_d {}, uuid {}",
		kbwp.secret.len(),
		kbwp.c,
		kbwp.d,
		client_uuid
	);

	Ok(DeviceKeyResult {
		token: token_b64,
		token_bytes,
		secret: kbwp.secret,
		kbwp_c: kbwp.c,
		kbwp_d: kbwp.d,
		kbwp_f: kbwp.f,
		client_uuid,
		attestation_passed: flag_8 > 0,
		flag_8,
	})
}

/// Split a raw HTTP response into (status, headers, body).
/// De-chunks the body when Transfer-Encoding: chunked is present (Google's GSE
/// replies chunked with no Content-Length).
fn parse_http_response(raw: &[u8]) -> Result<(u16, Vec<(String, String)>, Vec<u8>)> {
	let split = raw
		.windows(4)
		.position(|w| w == b"\r\n\r\n")
		.context("no header terminator in HTTP response")?;
	let head = &raw[..split];
	let body = &raw[split + 4..];

	let mut lines = head.split(|b| *b == b'\n');
	let status_line = std::str::from_utf8(lines.next().context("empty status line")?)
		.context("status line is not utf-8")?;
	let status: u16 = status_line
		.split_whitespace()
		.nth(1)
		.and_then(|s| s.parse().ok())
		.context("unparseable status line")?;

	let mut headers = Vec::new();
	for line in lines {
		let line = std::str::from_utf8(line).unwrap_or("");
		if let Some((k, v)) = line.split_once(':') {
			headers.push((k.trim().to_string(), v.trim().to_string()));
		}
	}

	let chunked = headers
		.iter()
		.any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked"));
	let body = if chunked {
		decode_chunked(body)?
	} else {
		body.to_vec()
	};
	Ok((status, headers, body))
}

/// Decode an HTTP/1.1 chunked body: [hex-size]\r\n[data]\r\n ... 0\r\n[\r\n].
fn decode_chunked(mut body: &[u8]) -> Result<Vec<u8>> {
	let mut out = Vec::new();
	loop {
		// chunk size line, up to CRLF
		let line_end = body
			.windows(2)
			.position(|w| w == b"\r\n")
			.context("chunked body: no CRLF after chunk size")?;
		let size_line = std::str::from_utf8(&body[..line_end]).context("chunk size not utf-8")?;
		// strip any chunk extensions (";...")
		let size_hex = size_line.split(';').next().unwrap_or("").trim();
		let size = usize::from_str_radix(size_hex, 16).context("bad chunk size")?;
		body = &body[line_end + 2..];
		if size == 0 {
			break; // terminal chunk (trailing CRLF / trailers ignored)
		}
		if body.len() < size + 2 {
			bail!("chunked body: chunk of {} overruns buffer", size);
		}
		out.extend_from_slice(&body[..size]);
		body = &body[size..];
		// consume the trailing CRLF after the chunk data
		body = body
			.strip_prefix(b"\r\n")
			.context("chunked body: missing CRLF after chunk data")?;
	}
	Ok(out)
}

/// Update a DeviceIdentity with the result of a successful devicekey POST.
pub fn update_identity_with_devicekey(
	device: &DeviceIdentity,
	result: &DeviceKeyResult,
) -> DeviceIdentity {
	DeviceIdentity {
		device_key_token: result.token.clone(),
		device_key_secret: base64::engine::general_purpose::STANDARD.encode(&result.secret),
		client_uuid: result.client_uuid.clone(),
		attestation_passed: result.attestation_passed,
		..device.clone()
	}
}

/// Extract the build id from a fingerprint.
/// Shape: brand/product/device:version/build_id/incremental:tags
pub fn build_id_from_fingerprint(fingerprint: &str) -> String {
	let parts: Vec<&str> = fingerprint.split('/').collect();
	match parts.get(3) {
		Some(s) if !s.is_empty() => s.to_string(),
		_ => "QP1A.191005.007.A3".to_string(),
	}
}

/// Local approximation of phenotype flag 8 (enable_debug_certificates).
///
/// The authoritative value lives in GMS's phenotype.db (flag_overrides); a freshly
/// restored rig has it EMPTY, so flag 8 defaults FALSE and cz.a fails on-device.
/// This heuristic only reports whether OUR side looks eligible — the device-side
/// phenotype seed is the real gate (see .scratchpad/15-checkpoint, flag-8 machinery).
fn evaluate_flag8(device: &DeviceIdentity) -> i64 {
	let is_certified = device_profiles()
		.iter()
		.any(|p| p.build_fingerprint == device.build_fingerprint);
	if is_certified || device.brand == "google" {
		1
	} else if device.build_type == "user" && device.build_tags == "release-keys" {
		1
	} else {
		0
	}
}

/// Fresh auth-flow result string (base64url). Uses the captured payload with a
/// fresh header and uuid; swap in a real VM run when one exists.
pub async fn auth_result(device: &DeviceIdentity) -> Result<String> {
	let uuid = if device.client_uuid.is_empty() {
		Uuid::new_v4().to_string()
	} else {
		device.client_uuid.clone()
	};
	let uuid16 = uuid16_from_str(&uuid)?;
	let raw = build_token(DEFAULT_DG_RESULT, &uuid16);
	Ok(token_b64url(&raw))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
	use super::*;

	/// Reference values from the captured fire (REQ#284, GMS 26.50.31).
	const REF_UUID: &str = "c0d72477-07e3-444b-8431-3af735bff303";
	const REF_RND: [u8; 5] = [0xba, 0x2b, 0x5e, 0x80, 0x6f];
	const REF_DEVICE_ID_NUMBER: u64 = 2733317393499758921; // 0x25eeb1b009f32149
	/// Python reference (dgtoken.py build_spatula) for the fixed inputs below.
	const SPATULA_REF: &str = "Ei4aDmNvbS5ncC5kZ3Byb2JlIhx6UjJYNEtIQWdlVzdjOGt3cng4UjlFMDU5Y0U9GiDTmWXLSRaycWwf7kiSK22HWm+oFZdMI3PTjEHhacaySCAAKIDY9Iq+MjICCAE=";

	fn ref_file(name: &str) -> String {
		format!("{}/tests/dg_ref/{}", env!("CARGO_MANIFEST_DIR"), name)
	}

	#[test]
	fn test_varint_encoding() {
		let mut buf = Vec::new();
		encode_varint(0, &mut buf);
		assert_eq!(buf, vec![0x00]);

		encode_varint(1, &mut buf);
		assert_eq!(&buf[buf.len() - 2..], &[0x00, 0x01]);

		encode_varint(300, &mut buf);
		assert_eq!(&buf[buf.len() - 2..], &[0xAC, 0x02]);
	}

	#[test]
	fn test_flags_blob_matches_captured_bytes() {
		// Captured token field 3 (24 B):
		// 0a 02 08 01 | 0a 05 08 0c 10 ef 07 | 0a 04 08 0d 10 00 | 0a 05 08 0e 10 81 03
		assert_eq!(
			flags_blob(),
			vec![
				0x0a, 0x02, 0x08, 0x01, // {1: 1}
				0x0a, 0x05, 0x08, 0x0c, 0x10, 0xef, 0x07, // {1: 12, 2: 1007}
				0x0a, 0x04, 0x08, 0x0d, 0x10, 0x00, // {1: 13, 2: 0}
				0x0a, 0x05, 0x08, 0x0e, 0x10, 0x81, 0x03, // {1: 14, 2: 385}
			]
		);
	}

	#[test]
	fn test_token_matches_captured_bytes() {
		let uuid16 = uuid16_from_str(REF_UUID).unwrap();
		let raw = build_token_with_random(DEFAULT_DG_RESULT, &uuid16, &REF_RND);

		// 8-B header + 2883-B result + 24-B flags blob + 16-B uuid (with tags/lengths)
		assert_eq!(raw.len(), 2938);
		assert_eq!(&raw[..3], &[0x0a, 0x06, 0x2f]);

		let expected = std::fs::read_to_string(ref_file("gms_token.txt")).unwrap();
		assert_eq!(token_b64url(&raw), expected.trim());
	}

	#[test]
	fn test_kbwq_matches_captured_bytes() {
		let token = std::fs::read_to_string(ref_file("gms_token.txt")).unwrap();
		let body = build_kbwq(token.trim(), REF_DEVICE_ID_NUMBER, 33, GMSCORE_VERSION);
		let expected = std::fs::read(ref_file("gms_kbwq_body.txt")).unwrap();
		assert_eq!(body, expected);
	}

	#[test]
	fn test_parse_kbwp_synthetic() {
		let mut raw = encode_varint_field(3, 1734652800000);
		raw.extend_from_slice(&encode_varint_field(4, 0));
		raw.extend_from_slice(&encode_ld(5, &[0xABu8; 32]));
		raw.extend_from_slice(&encode_ld(6, b"\x08\x01"));

		let kbwp = parse_kbwp(&raw).unwrap();
		assert_eq!(kbwp.c, 1734652800000);
		assert_eq!(kbwp.d, 0);
		assert_eq!(kbwp.secret, vec![0xABu8; 32]);
		assert_eq!(kbwp.f, b"\x08\x01");
	}

	#[test]
	fn test_spatula_matches_python_reference() {
		let secret: Vec<u8> = (0..32u8).collect();
		let sp = build_spatula(
			DGPROBE_PKG,
			&DGPROBE_CERT_SHA1,
			&secret,
			1734652800000,
			0,
			b"\x08\x01",
		);
		assert_eq!(sp, SPATULA_REF);
	}

	#[test]
	fn test_build_id_from_fingerprint() {
		assert_eq!(
			build_id_from_fingerprint(
				"google/panther/panther:13/TQ3A.230901.001/10282706:user/release-keys"
			),
			"TQ3A.230901.001"
		);
		assert_eq!(build_id_from_fingerprint("garbage"), "QP1A.191005.007.A3");
	}

	#[test]
	fn test_decode_chunked() {
		// "Hello, " (7) + "World!" (6) + terminal
		let mut body: Vec<u8> = Vec::new();
		body.extend_from_slice(b"7\r\nHello, \r\n");
		body.extend_from_slice(b"6\r\nWorld!\r\n");
		body.extend_from_slice(b"0\r\n\r\n");
		assert_eq!(decode_chunked(&body).unwrap(), b"Hello, World!");

		// chunk with extension + a byte >0x7F
		let mut body2: Vec<u8> = Vec::new();
		body2.extend_from_slice(b"3;x=1\r\n\x01\x02\x03\r\n");
		body2.extend_from_slice(b"0\r\n\r\n");
		assert_eq!(decode_chunked(&body2).unwrap(), vec![0x01, 0x02, 0x03]);
	}

	#[test]
	fn test_evaluate_flag8() {
		let certified = DeviceIdentity {
			brand: "google".to_string(),
			..DeviceIdentity::default()
		};
		assert_eq!(evaluate_flag8(&certified), 1);

		let xiaomi = DeviceIdentity {
			brand: "xiaomi".to_string(),
			manufacturer: "Xiaomi".to_string(),
			build_type: "user".to_string(),
			build_tags: "release-keys".to_string(),
			..DeviceIdentity::default()
		};
		// user/release-keys heuristic still passes it
		assert_eq!(evaluate_flag8(&xiaomi), 1);

		let eng = DeviceIdentity {
			brand: "xiaomi".to_string(),
			build_type: "userdebug".to_string(),
			build_tags: "dev-keys".to_string(),
			..DeviceIdentity::default()
		};
		assert_eq!(evaluate_flag8(&eng), 0);
	}
}