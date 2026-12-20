use anyhow::{Context, Result, bail};
use crate::auth::android_auth::{
	AUTH_HOST_GOOGLEAPIS, build_id_from_fingerprint, fetch_openid_profile,
	parse_account_id_from_map, parse_display_name_from_map, parse_expires_at_from_map,
	post_android_auth, refresh, unix_now,
};
use crate::device::DeviceIdentity;
use std::collections::HashMap;

pub const GMS_CLIENT_SIG: &str = "38918a453d07199354f8b19af05ec6562ced5788";
pub const GMS_PKG: &str = "com.google.android.gms";
pub const GMS_VERSION_CODE: &str = "255070000";

#[derive(Debug, Clone)]
pub struct EmbeddedAuthResult {
	pub email: String,
	pub display_name: Option<String>,
	pub avatar_url: Option<String>,
	pub access_token: String,
	pub master_token: Option<String>,
	pub account_id: Option<String>,
	pub expires_at: Option<i64>,
	pub sid: Option<String>,
	pub lsid: Option<String>,
}

pub fn embedded_setup_url(device: &DeviceIdentity, reauth_email: Option<&str>) -> String {
	let base = match reauth_email {
		Some(_) => "https://accounts.google.com/embedded/reauth/v2/android",
		None => "https://accounts.google.com/EmbeddedSetup",
	};
	let display_name = format!("{} ({})", device.model, device.android_id);
	let mut params: Vec<(&str, String)> = vec![
		("source", "android".to_string()),
		("xoauth_display_name", display_name),
		("lang", "en".to_string()),
		("cc", "us".to_string()),
		("langCountry", "en-us".to_string()),
		("hl", "en-US".to_string()),
		("tmpl", "new_account".to_string()),
	];
	if let Some(email) = reauth_email {
		params.push(("Email", email.to_string()));
	}
	let query: String = params
		.iter()
		.map(|(k, v)| format!("{}={}", k, urlencoding::encode(v)))
		.collect::<Vec<_>>()
		.join("&");
	format!("{}?{}", base, query)
}

pub fn webview_user_agent(device: &DeviceIdentity, is_dark: bool) -> String {
	let build_id = build_id_from_fingerprint(&device.build_fingerprint);
	let chrome_tail = " AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
	let ocid = format!(
		"OcIdWebView ({{\"os\":\"Android\",\"osVersion\":{},\"app\":\"{}\",\"callingAppId\":\"\",\"isDarkTheme\":{}}})",
		device.sdk_int,
		GMS_PKG,
		if is_dark { "true" } else { "false" }
	);
	format!(
		"Mozilla/5.0 (Linux; Android {}; {} Build/{}; wv){} MinuteMaid {}",
		device.os_version, device.model, build_id, chrome_tail, ocid
	)
}

pub async fn exchange_oauth_token(oauth_token: &str, device: &DeviceIdentity) -> Result<EmbeddedAuthResult> {
	let fields: Vec<(String, String)> = vec![
		("app".to_string(), GMS_PKG.to_string()),
		("client_sig".to_string(), GMS_CLIENT_SIG.to_string()),
		("callerPkg".to_string(), GMS_PKG.to_string()),
		("callerSig".to_string(), GMS_CLIENT_SIG.to_string()),
		("androidId".to_string(), device.android_id.clone()),
		("sdk_version".to_string(), device.sdk_int.to_string()),
		("device_country".to_string(), "us".to_string()),
		("operatorCountry".to_string(), "us".to_string()),
		("lang".to_string(), "en_US".to_string()),
		("google_play_services_version".to_string(), GMS_VERSION_CODE.to_string()),
		("accountType".to_string(), "HOSTED_OR_GOOGLE".to_string()),
		("service".to_string(), "ac2dm".to_string()),
		("source".to_string(), "android".to_string()),
		("Token".to_string(), oauth_token.to_string()),
		("ACCESS_TOKEN".to_string(), "1".to_string()),
		("add_account".to_string(), "1".to_string()),
		("get_accountid".to_string(), "1".to_string()),
		("droidguard_results".to_string(), "null".to_string()),
		("build_fingerprint".to_string(), device.build_fingerprint.clone()),
		("build_brand".to_string(), device.brand.clone()),
		("build_product".to_string(), device.spoof.clone()),
		("build_device".to_string(), device.spoof.clone()),
		("build_model".to_string(), device.model.clone()),
		("build_manufacturer".to_string(), device.manufacturer.clone()),
	];
	let ua = format!(
		"GoogleAuth/1.4 ({} {}); gzip",
		device.spoof,
		build_id_from_fingerprint(&device.build_fingerprint)
	);
	let resp = post_android_auth(AUTH_HOST_GOOGLEAPIS, &fields, &ua).await?;
	let mut parsed = parse_embedded_response(&resp)?;

	if let Some(master) = parsed.master_token.clone() {
		if let Ok(photos_tokens) = refresh(&parsed.email, &master, device).await {
			parsed.access_token = photos_tokens.access_token;
			parsed.expires_at = photos_tokens.expires_at.or(parsed.expires_at);
			if parsed.account_id.is_none() {
				parsed.account_id = photos_tokens.account_id;
			}
			if parsed.display_name.is_none() {
				parsed.display_name = photos_tokens.display_name;
			}
		}

		if parsed.account_id.is_none() || parsed.display_name.is_none() || parsed.avatar_url.is_none() {
			if let Some((sub, name, picture)) =
				fetch_openid_profile(&parsed.email, &master, device).await
			{
				if parsed.account_id.is_none() {
					parsed.account_id = sub;
				}
				if parsed.display_name.is_none() {
					parsed.display_name = name;
				}
				if parsed.avatar_url.is_none() {
					parsed.avatar_url = picture;
				}
			}
		}
	}

	if parsed.expires_at.is_none() {
		parsed.expires_at = Some(unix_now() + 3600);
	}

	Ok(parsed)
}

fn parse_embedded_response(map: &HashMap<String, String>) -> Result<EmbeddedAuthResult> {
	if let Some(err) = map.get("Error") {
		let detail = map.get("ErrorDetail").cloned().unwrap_or_default();
		bail!("Google embedded auth error: {} (detail: {})", err, detail);
	}
	let access = map
		.get("Auth")
		.context("no Auth= in embedded auth response")?
		.clone();
	Ok(EmbeddedAuthResult {
		email: map.get("Email").context("no Email= in response")?.clone(),
		display_name: parse_display_name_from_map(map),
		avatar_url: None,
		access_token: access,
		master_token: map.get("Token").cloned(),
		account_id: parse_account_id_from_map(map),
		expires_at: parse_expires_at_from_map(map),
		sid: map.get("SID").cloned(),
		lsid: map.get("LSID").cloned(),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn sample_device() -> DeviceIdentity {
		DeviceIdentity {
			device_id: "d".into(),
			android_id: "abc1234567890def".into(),
			spoof: "marlin".into(),
			build_fingerprint: "google/marlin/marlin:10/QP1A.191005.007.A3/5900874".into(),
			model: "Pixel".into(),
			manufacturer: "Google".into(),
			brand: "Google".into(),
			os_version: "10".into(),
			sdk_int: 29,
			..DeviceIdentity::default()
		}
	}

	#[test]
	fn embedded_setup_url_has_required_params() {
		let device = sample_device();
		let url = embedded_setup_url(&device, None);
		assert!(url.starts_with("https://accounts.google.com/EmbeddedSetup?"));
		for p in [
			"source=android",
			"xoauth_display_name=Pixel%20%28abc1234567890def%29",
			"tmpl=new_account",
			"hl=en-US",
		] {
			assert!(url.contains(p), "missing {}", p);
		}
	}

	#[test]
	fn reauth_url_includes_email() {
		let device = sample_device();
		let url = embedded_setup_url(&device, Some("user@gmail.com"));
		assert!(url.starts_with("https://accounts.google.com/embedded/reauth/v2/android?"));
		assert!(url.contains("Email=user%40gmail.com"));
	}

	#[test]
	fn webview_ua_respects_dark_and_light_theme() {
		let device = DeviceIdentity {
			device_id: "d".into(),
			android_id: "abc".into(),
			spoof: "marlin".into(),
			build_fingerprint: "google/marlin/marlin:10/QP1A.191005.007.A3/5900874".into(),
			model: "Pixel".into(),
			manufacturer: "Google".into(),
			brand: "Google".into(),
			os_version: "10".into(),
			sdk_int: 29,
			..DeviceIdentity::default()
		};
		let ua_light = webview_user_agent(&device, false);
		let ua_dark = webview_user_agent(&device, true);
		assert!(ua_light.contains("\"isDarkTheme\":false"));
		assert!(ua_dark.contains("\"isDarkTheme\":true"));
	}
}
