use anyhow::{Context, Result, bail};
use crate::device::DeviceIdentity;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ANDROID_CLIENT_ID: &str =
	"58866298263-uj9snhc9of3hanncntedqa7icojuqoga.apps.googleusercontent.com";
const GOOGLE_PHOTOS_CLIENT_SIG: &str = "24bb24c05e47e0aefa68a58a766179d9b613a600";
const SCOPE: &str = "https://www.googleapis.com/auth/photos.native";
const PHOTOS_NATIVE_SCOPES: &str =
	"openid https://www.googleapis.com/auth/mobileapps.native https://www.googleapis.com/auth/photos.native";
pub const AUTH_HOST_GOOGLEAPIS: &str = "android.googleapis.com";
const GOOGLE_PHOTOS_PACKAGE: &str = "com.google.android.apps.photos";
pub const PHOTOS_PKG: &str = "com.google.android.apps.photos";
const GOOGLE_PHOTOS_VERSION_CODE: &str = "52841733";

pub fn unix_now() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_secs() as i64)
		.unwrap_or(0)
}

pub fn build_id_from_fingerprint(fingerprint: &str) -> String {
	// Shape: brand/product/device:version/build_id/incremental:tags
	let parts: Vec<&str> = fingerprint.split('/').collect();
	match parts.get(3) {
		Some(s) if !s.is_empty() => s.to_string(),
		_ => "QP1A.191005.007.A3".to_string(),
	}
}

pub fn decode_jwt_claims(jwt: &str) -> Option<serde_json::Value> {
	use base64::Engine as _;
	let mut parts = jwt.split('.');
	let _header = parts.next()?;
	let payload = parts.next()?;
	let _sig = parts.next()?;
	let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
		.decode(payload)
		.or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
		.ok()?;
	serde_json::from_slice(&bytes).ok()
}

pub fn extract_jwt_sub(jwt: &str) -> Option<String> {
	let claims = decode_jwt_claims(jwt)?;
	claims
		.get("sub")
		.and_then(|v| v.as_str())
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty())
}

pub fn extract_jwt_name(jwt: &str) -> Option<String> {
	let claims = decode_jwt_claims(jwt)?;
	claims
		.get("name")
		.and_then(|v| v.as_str())
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty())
}

pub fn extract_jwt_picture(jwt: &str) -> Option<String> {
	let claims = decode_jwt_claims(jwt)?;
	claims
		.get("picture")
		.and_then(|v| v.as_str())
		.map(|s| s.trim().to_string())
		.filter(|s| s.starts_with("https://"))
}

pub fn parse_expires_at_from_map(map: &HashMap<String, String>) -> Option<i64> {
	let now = unix_now();
	if let Some(secs) = map
		.get("ExpiresInDurationSec")
		.or_else(|| map.get("ExpiresIn"))
		.and_then(|v| v.trim().parse::<i64>().ok())
	{
		if secs > 0 {
			return Some(now + secs);
		}
	}
	if let Some(val) = map
		.get("Expiry")
		.and_then(|v| v.trim().parse::<i64>().ok())
	{
		if val > 1_000_000_000 {
			return Some(val);
		} else if val > 0 {
			return Some(now + val);
		}
	}
	None
}

pub fn parse_account_id_from_map(map: &HashMap<String, String>) -> Option<String> {
	for key in ["accountId", "userId", "GoogleUserId"] {
		if let Some(val) = map.get(key) {
			let trimmed = val.trim();
			if !trimmed.is_empty() {
				return Some(trimmed.to_string());
			}
		}
	}
	if let Some(id_tok) = map.get("GoogleIdToken") {
		if let Some(sub) = extract_jwt_sub(id_tok) {
			return Some(sub);
		}
	}
	if let Some(auth) = map.get("Auth") {
		if let Some(sub) = extract_jwt_sub(auth) {
			return Some(sub);
		}
	}
	None
}

pub fn parse_display_name_from_map(map: &HashMap<String, String>) -> Option<String> {
	let first = map.get("firstName").map(|s| s.trim()).unwrap_or("");
	let last = map.get("lastName").map(|s| s.trim()).unwrap_or("");
	let joined = format!("{} {}", first, last).trim().to_string();
	if !joined.is_empty() {
		return Some(joined);
	}
	if let Some(auth) = map.get("Auth") {
		if let Some(name) = extract_jwt_name(auth) {
			return Some(name);
		}
	}
	None
}

#[derive(Debug, Clone)]
pub struct AndroidAuthTokens {
	pub access_token: String,
	pub refresh_token: Option<String>,
	pub expires_at: Option<i64>,
	pub account_id: Option<String>,
	pub display_name: Option<String>,
	pub lsid: Option<String>,
	pub sid: Option<String>,
}

fn build_auth_fields(
	device: &DeviceIdentity,
	app_pkg: &str,
	client_sig: &str,
	service: &str,
	pkg_version_code: Option<&str>,
	droidguard_result: Option<&str>,
) -> Vec<(String, String)> {
	let mut fields = vec![
		("accountType".to_string(), "HOSTED_OR_GOOGLE".to_string()),
		("has_permission".to_string(), "1".to_string()),
		("get_accountid".to_string(), "1".to_string()),
		("service".to_string(), service.to_string()),
		("source".to_string(), "android".to_string()),
		("androidId".to_string(), device.android_id.clone()),
		("device_country".to_string(), "us".to_string()),
		("operatorCountry".to_string(), "us".to_string()),
		("lang".to_string(), "en_US".to_string()),
		("sdk_version".to_string(), device.sdk_int.to_string()),
		("google_play_services_version".to_string(), crate::auth::embedded_login::GMS_VERSION_CODE.to_string()),
		("app".to_string(), app_pkg.to_string()),
		("client_sig".to_string(), client_sig.to_string()),
		("app_signature".to_string(), app_signature_b64(device)),
		("callerPkg".to_string(), crate::auth::embedded_login::GMS_PKG.to_string()),
		("callerSig".to_string(), crate::auth::embedded_login::GMS_CLIENT_SIG.to_string()),
		// The account-level device label. Without this Google renders "unknown device".
		("device_name".to_string(), device.model.clone()),
		("build_id".to_string(), build_id_from_fingerprint(&device.build_fingerprint)),
		("build_fingerprint".to_string(), device.build_fingerprint.clone()),
		("build_brand".to_string(), device.brand.clone()),
		("build_product".to_string(), device.spoof.clone()),
		("build_device".to_string(), device.spoof.clone()),
		("build_model".to_string(), device.model.clone()),
		("build_manufacturer".to_string(), device.manufacturer.clone()),
	];
	if let Some(ver) = pkg_version_code {
		fields.push(("pkgVersionCode".to_string(), ver.to_string()));
	}
	// Literal "null" is accepted and keeps login alive when no VM result exists.
	fields.push((
		"droidguard_result".to_string(),
		droidguard_result.unwrap_or("null").to_string(),
	));
	fields
}

/// base64 of the raw 20-byte cert SHA-1 — NOT the hex string.
fn app_signature_b64(device: &DeviceIdentity) -> String {
	use base64::Engine as _;
	let hex = device.android_cert();
	let raw: Vec<u8> = (0..hex.len())
		.step_by(2)
		.map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0))
		.collect();
	base64::engine::general_purpose::STANDARD.encode(raw)
}

pub(crate) async fn post_android_auth(
	host: &str,
	form: &[(String, String)],
	ua: &str,
) -> Result<HashMap<String, String>> {
	let body: String = form
		.iter()
		.map(|(k, v)| format!("{}={}", k, urlencoding::encode(v)))
		.collect::<Vec<_>>()
		.join("&");

	let mut roots = rustls::RootCertStore::empty();
	roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
	#[allow(deprecated)]
	let default = rustls::crypto::ring::default_provider();
	let order = [
		rustls::CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
		rustls::CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
		rustls::CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
		rustls::CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
		rustls::CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
		rustls::CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
	];
	let mut suites = default.cipher_suites.clone();
	suites.sort_by_key(|s| order.iter().position(|c| *c == s.suite()).unwrap_or(usize::MAX));
	let provider = rustls::crypto::CryptoProvider {
		cipher_suites: suites,
		..default
	};
	let mut config = rustls::ClientConfig::builder_with_provider(provider.into())
		.with_protocol_versions(&[&rustls::version::TLS12])
		.expect("ring provider supports TLS 1.2")
		.with_root_certificates(roots)
		.with_no_client_auth();
	config.alpn_protocols = Vec::new();

	let name = rustls::pki_types::ServerName::try_from(host.to_string())
		.context("bad server name")?;
	let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
	let tcp = tokio::net::TcpStream::connect((host, 443))
		.await
		.context("TCP connect to auth host:443")?;
	let mut stream = connector
		.connect(name, tcp)
		.await
		.context("TLS handshake")?;

	let request = format!(
		"POST /auth HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {ua}\r\nContent-Type: application/x-www-form-urlencoded\r\nAccept-Encoding: identity\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}",
		host = host,
		ua = ua,
		len = body.len(),
		body = body
	);
	stream.write_all(request.as_bytes()).await?;
	stream.flush().await?;

	let mut raw = Vec::new();
	let mut buf = [0u8; 16384];
	loop {
		match stream.read(&mut buf).await {
			Ok(0) => break,
			Ok(n) => raw.extend_from_slice(&buf[..n]),
			Err(_) => break,
		}
	}
	if raw.is_empty() {
		bail!("android auth: connection closed with no response");
	}
	let text = String::from_utf8_lossy(&raw);
	let payload = text.split_once("\r\n\r\n").map(|(_, p)| p).unwrap_or(&text);

	let mut map = HashMap::new();
	for line in payload.lines() {
		if let Some((k, v)) = line.split_once('=') {
			map.insert(k.to_string(), v.to_string());
		}
	}
	Ok(map)
}

fn parse_auth_response(map: &HashMap<String, String>) -> Result<AndroidAuthTokens> {
	if let Some(err) = map.get("Error") {
		let detail = map.get("ErrorDetail").cloned().unwrap_or_default();
		bail!("android auth error: {} (detail: {})", err, detail);
	}
	let access = map
		.get("Auth")
		.context("no Auth= in response")?
		.clone();
	Ok(AndroidAuthTokens {
		access_token: access,
		refresh_token: map.get("Token").cloned(),
		expires_at: parse_expires_at_from_map(map).or_else(|| Some(unix_now() + 3600)),
		account_id: parse_account_id_from_map(map),
		display_name: parse_display_name_from_map(map),
		lsid: map.get("LSID").cloned(),
		sid: map.get("SID").cloned(),
	})
}

pub async fn refresh(email: &str, token: &str, device: &DeviceIdentity) -> Result<AndroidAuthTokens> {
	let ua = format!(
		"GoogleAuth/1.4 ({} {}); gzip",
		device.spoof,
		build_id_from_fingerprint(&device.build_fingerprint)
	);
	let dg = crate::droidguard::auth_result(device).await.unwrap_or_else(|e| {
		tracing::warn!("droidguard unavailable, sending literal null: {e}");
		"null".to_string()
	});
	let photos_multi = format!("oauth2:{}", PHOTOS_NATIVE_SCOPES);
	let photos_single = format!("oauth2:{}", SCOPE);
	let candidates: [(&str, &str, &str, Option<&str>); 3] = [
		(
			GOOGLE_PHOTOS_PACKAGE,
			GOOGLE_PHOTOS_CLIENT_SIG,
			&photos_multi,
			Some(GOOGLE_PHOTOS_VERSION_CODE),
		),
		(
			GOOGLE_PHOTOS_PACKAGE,
			GOOGLE_PHOTOS_CLIENT_SIG,
			&photos_single,
			Some(GOOGLE_PHOTOS_VERSION_CODE),
		),
		(
			crate::auth::embedded_login::GMS_PKG,
			crate::auth::embedded_login::GMS_CLIENT_SIG,
			"oauth2:openid email profile",
			None,
		),
	];

	let mut last_err: Option<anyhow::Error> = None;
	for (app_pkg, client_sig, service, ver) in candidates {
		let mut fields = build_auth_fields(device, app_pkg, client_sig, service, ver, Some(&dg));
		if !email.trim().is_empty() {
			fields.push(("Email".to_string(), email.to_string()));
		}
		fields.push(("Token".to_string(), token.to_string()));
		match post_android_auth(AUTH_HOST_GOOGLEAPIS, &fields, &ua).await {
			Ok(resp) => match parse_auth_response(&resp) {
				Ok(tokens) => {
					tracing::info!(
						"Android auth token refreshed for {} via {} ({})",
						email,
						app_pkg,
						service
					);
					return Ok(tokens);
				}
				Err(err) => {
					tracing::warn!(
						"Android auth refresh rejected for {} via {} ({}): {}",
						email,
						app_pkg,
						service,
						err
					);
					last_err = Some(err);
				}
			},
			Err(err) => {
				tracing::warn!(
					"Android auth network error for {} via {} ({}): {}",
					email,
					app_pkg,
					service,
					err
				);
				last_err = Some(err);
			}
		}
	}

	Err(last_err.unwrap_or_else(|| anyhow::anyhow!("android auth refresh failed")))
}

pub async fn fetch_openid_profile(
	email: &str,
	master_token: &str,
	device: &DeviceIdentity,
) -> Option<(Option<String>, Option<String>, Option<String>)> {
	let mut fields = vec![
		("app".to_string(), crate::auth::embedded_login::GMS_PKG.to_string()),
		("client_sig".to_string(), crate::auth::embedded_login::GMS_CLIENT_SIG.to_string()),
		("callerPkg".to_string(), crate::auth::embedded_login::GMS_PKG.to_string()),
		("callerSig".to_string(), crate::auth::embedded_login::GMS_CLIENT_SIG.to_string()),
		("androidId".to_string(), device.android_id.clone()),
		("sdk_version".to_string(), device.sdk_int.to_string()),
		("device_country".to_string(), "us".to_string()),
		("operatorCountry".to_string(), "us".to_string()),
		("lang".to_string(), "en_US".to_string()),
		("google_play_services_version".to_string(), crate::auth::embedded_login::GMS_VERSION_CODE.to_string()),
		("accountType".to_string(), "HOSTED_OR_GOOGLE".to_string()),
		("service".to_string(), "oauth2:openid email profile".to_string()),
		("source".to_string(), "android".to_string()),
		("Token".to_string(), master_token.to_string()),
		("has_permission".to_string(), "1".to_string()),
		("get_accountid".to_string(), "1".to_string()),
	];
	if !email.trim().is_empty() {
		fields.push(("Email".to_string(), email.to_string()));
	}
	let ua = format!(
		"GoogleAuth/1.4 ({} {}); gzip",
		device.spoof,
		build_id_from_fingerprint(&device.build_fingerprint)
	);
	let map = match post_android_auth(AUTH_HOST_GOOGLEAPIS, &fields, &ua).await {
		Ok(m) => m,
		Err(e) => {
			tracing::warn!("OpenID profile auth request failed for {}: {}", email, e);
			return None;
		}
	};
	if let Some(err) = map.get("Error") {
		let detail = map.get("ErrorDetail").map(String::as_str).unwrap_or("");
		tracing::warn!(
			"OpenID profile auth error for {}: {} (detail: {})",
			email,
			err,
			detail
		);
		return None;
	}
	let mut sub = parse_account_id_from_map(&map);
	let mut name = parse_display_name_from_map(&map);
	let mut picture = map.get("Auth").and_then(|a| extract_jwt_picture(a));

	if sub.is_none() || name.is_none() || picture.is_none() {
		if let Some(auth) = map.get("Auth") {
			if auth.starts_with("ya29.") {
				match reqwest::Client::new()
					.get("https://www.googleapis.com/oauth2/v3/userinfo")
					.bearer_auth(auth)
					.send()
					.await
				{
					Ok(resp) if resp.status().is_success() => {
						if let Ok(json) = resp.json::<serde_json::Value>().await {
							if sub.is_none() {
								sub = json
									.get("sub")
									.and_then(|v| v.as_str())
									.map(|s| s.trim().to_string())
									.filter(|s| !s.is_empty());
							}
							if name.is_none() {
								name = json
									.get("name")
									.and_then(|v| v.as_str())
									.map(|s| s.trim().to_string())
									.filter(|s| !s.is_empty());
							}
							if picture.is_none() {
								picture = json
									.get("picture")
									.and_then(|v| v.as_str())
									.map(|s| s.trim().to_string())
									.filter(|s| s.starts_with("https://"));
							}
							tracing::info!(
								"Fetched Google profile metadata for {} (has_avatar={})",
								email,
								picture.is_some()
							);
						}
					}
					Ok(resp) => {
						tracing::warn!(
							"Google userinfo returned HTTP {} for {}",
							resp.status(),
							email
						);
					}
					Err(e) => {
						tracing::warn!("Google userinfo request failed for {}: {}", email, e);
					}
				}
			}
		}
	}

	Some((sub, name, picture))
}

pub async fn fetch_android_checkin_token(
	email: &str,
	master_token: &str,
	device: &DeviceIdentity,
) -> Option<String> {
	let mut fields = vec![
		("app".to_string(), crate::auth::embedded_login::GMS_PKG.to_string()),
		("client_sig".to_string(), crate::auth::embedded_login::GMS_CLIENT_SIG.to_string()),
		("callerPkg".to_string(), crate::auth::embedded_login::GMS_PKG.to_string()),
		("callerSig".to_string(), crate::auth::embedded_login::GMS_CLIENT_SIG.to_string()),
		("androidId".to_string(), device.android_id.clone()),
		("sdk_version".to_string(), device.sdk_int.to_string()),
		("device_country".to_string(), "us".to_string()),
		("operatorCountry".to_string(), "us".to_string()),
		("lang".to_string(), "en_US".to_string()),
		("google_play_services_version".to_string(), crate::auth::embedded_login::GMS_VERSION_CODE.to_string()),
		("accountType".to_string(), "HOSTED_OR_GOOGLE".to_string()),
		("service".to_string(), "android".to_string()),
		("source".to_string(), "android".to_string()),
		("Token".to_string(), master_token.to_string()),
		("has_permission".to_string(), "1".to_string()),
	];
	if !email.trim().is_empty() {
		fields.push(("Email".to_string(), email.to_string()));
	}
	let ua = format!(
		"GoogleAuth/1.4 ({} {}); gzip",
		device.spoof,
		build_id_from_fingerprint(&device.build_fingerprint)
	);
	let map = match post_android_auth(AUTH_HOST_GOOGLEAPIS, &fields, &ua).await {
		Ok(m) => m,
		Err(e) => {
			tracing::warn!("Checkin auth request failed for {}: {}", email, e);
			return None;
		}
	};
	if let Some(err) = map.get("Error") {
		let detail = map.get("ErrorDetail").map(String::as_str).unwrap_or("");
		tracing::warn!(
			"Checkin service=android auth error for {}: {} (detail: {})",
			email,
			err,
			detail
		);
		return None;
	}
	map.get("Auth").cloned().filter(|s| !s.is_empty())
}

pub async fn refresh_oauth2_endpoint(refresh_token: &str) -> Result<AndroidAuthTokens> {
	let resp = reqwest::Client::new()
		.post("https://oauth2.googleapis.com/token")
		.form(&[
			("client_id", ANDROID_CLIENT_ID),
			("grant_type", "refresh_token"),
			("refresh_token", refresh_token),
			("scope", SCOPE),
		])
		.send()
		.await?
		.json::<serde_json::Value>()
		.await?;
	let expires_at = resp["expires_in"]
		.as_i64()
		.map(|secs| unix_now() + secs)
		.or_else(|| Some(unix_now() + 3600));
	let id_token = resp["id_token"].as_str();
	Ok(AndroidAuthTokens {
		access_token: resp["access_token"].as_str().context("no access_token")?.to_string(),
		refresh_token: Some(refresh_token.to_string()),
		expires_at,
		account_id: id_token.and_then(extract_jwt_sub),
		display_name: id_token.and_then(extract_jwt_name),
		lsid: None,
		sid: None,
	})
}

pub async fn revoke_account_tokens(email: &str, access_token: &str, refresh_token: Option<&str>) {
	let client = reqwest::Client::new();
	let mut targets: Vec<(&str, &str)> = Vec::new();
	if let Some(rt) = refresh_token {
		let trimmed = rt.trim();
		if !trimmed.is_empty() {
			targets.push(("refresh/master", trimmed));
		}
	}
	let trimmed_access = access_token.trim();
	if !trimmed_access.is_empty() && refresh_token.map(str::trim) != Some(trimmed_access) {
		targets.push(("access", trimmed_access));
	}

	for (kind, tok) in targets {
		match client
			.post("https://oauth2.googleapis.com/revoke")
			.form(&[("token", tok)])
			.send()
			.await
		{
			Ok(resp) if resp.status().is_success() => {
				tracing::info!(
					"Revoked Google {} token for {} (HTTP {})",
					kind,
					email,
					resp.status()
				);
			}
			Ok(resp) => {
				let status = resp.status();
				let body = resp.text().await.unwrap_or_default();
				tracing::warn!(
					"Google {} token revoke for {} returned HTTP {}: {}",
					kind,
					email,
					status,
					body.trim()
				);
			}
			Err(e) => {
				tracing::warn!("Google {} token revoke request failed for {}: {}", kind, email, e);
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_parse_21_digit_account_id_and_expiry() {
		let mut map = HashMap::new();
		map.insert("accountId".to_string(), "109876543210987654321".to_string());
		map.insert("Expiry".to_string(), "1893456000".to_string());
		assert_eq!(
			parse_account_id_from_map(&map).as_deref(),
			Some("109876543210987654321")
		);
		assert_eq!(parse_expires_at_from_map(&map), Some(1893456000));
	}
}
