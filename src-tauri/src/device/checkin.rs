use anyhow::{Context, Result, bail};
use prost::Message;
use crate::device::DeviceIdentity;

const CHECKIN_URL: &str = "https://android.clients.google.com/checkin";

#[derive(Clone, PartialEq, Message)]
struct AndroidBuildProto {
	#[prost(string, optional, tag = "1")]
	id: Option<String>,
	#[prost(string, optional, tag = "2")]
	product: Option<String>,
	#[prost(string, optional, tag = "3")]
	carrier: Option<String>,
	#[prost(string, optional, tag = "4")]
	radio: Option<String>,
	#[prost(string, optional, tag = "5")]
	bootloader: Option<String>,
	#[prost(string, optional, tag = "6")]
	client: Option<String>,
	#[prost(int64, optional, tag = "7")]
	timestamp: Option<i64>,
	#[prost(int32, optional, tag = "8")]
	google_services: Option<i32>,
	#[prost(string, optional, tag = "9")]
	device: Option<String>,
	#[prost(int32, optional, tag = "10")]
	sdk_version: Option<i32>,
	#[prost(string, optional, tag = "11")]
	model: Option<String>,
	#[prost(string, optional, tag = "12")]
	manufacturer: Option<String>,
	#[prost(string, optional, tag = "13")]
	build_product: Option<String>,
	#[prost(bool, optional, tag = "14")]
	ota_installed: Option<bool>,
	#[prost(string, optional, tag = "19")]
	security_patch: Option<String>,
	#[prost(message, optional, tag = "1")]
	build: Option<AndroidBuildProto>,
	#[prost(int64, optional, tag = "2")]
	last_checkin_msec: Option<i64>,
	#[prost(message, optional, tag = "3")]
	cell_operator: Option<CellularOperatorProto>,
	#[prost(string, repeated, tag = "4")]
	sim_operator: Vec<String>,
	#[prost(int32, optional, tag = "5")]
	roaming: Option<i32>,
	#[prost(int32, optional, tag = "6")]
	user_number: Option<i32>,
	#[prost(message, optional, tag = "8")]
	device_configuration: Option<DeviceConfigurationProto>,
}

#[derive(Clone, PartialEq, Message)]
struct CellularOperatorProto {
	#[prost(string, optional, tag = "1")]
	operator_alpha: Option<String>,
	#[prost(string, optional, tag = "2")]
	operator_numeric: Option<String>,
	#[prost(int32, optional, tag = "3")]
	operator_type: Option<i32>,
}

#[derive(Clone, PartialEq, Message)]
struct AndroidCheckinProto {
	#[prost(message, optional, tag = "1")]
	build: Option<AndroidBuildProto>,
	#[prost(int64, optional, tag = "2")]
	last_checkin_msec: Option<i64>,
	#[prost(string, optional, tag = "6")]
	cell_operator: Option<String>,
	#[prost(string, optional, tag = "7")]
	sim_operator: Option<String>,
	#[prost(string, optional, tag = "8")]
	roaming: Option<String>,
	#[prost(int32, optional, tag = "9")]
	user_number: Option<i32>,
}

#[derive(Clone, PartialEq, Message)]
struct DeviceConfigurationProto {
	#[prost(int32, optional, tag = "1")]
	touch_screen: Option<i32>,
	#[prost(int32, optional, tag = "2")]
	keyboard: Option<i32>,
	#[prost(int32, optional, tag = "3")]
	navigation: Option<i32>,
	#[prost(int32, optional, tag = "4")]
	screen_layout: Option<i32>,
	#[prost(bool, optional, tag = "5")]
	has_hard_keyboard: Option<bool>,
	#[prost(bool, optional, tag = "6")]
	has_five_way_navigation: Option<bool>,
	#[prost(int32, optional, tag = "7")]
	screen_density: Option<i32>,
	#[prost(int32, optional, tag = "8")]
	gl_es_version: Option<i32>,
	#[prost(string, repeated, tag = "10")]
	system_available_feature: Vec<String>,
	#[prost(string, repeated, tag = "11")]
	native_platform: Vec<String>,
	#[prost(int32, optional, tag = "12")]
	screen_width: Option<i32>,
	#[prost(int32, optional, tag = "13")]
	screen_height: Option<i32>,
	#[prost(string, repeated, tag = "14")]
	system_supported_locale: Vec<String>,
}

#[derive(Clone, PartialEq, Message)]
struct AndroidCheckinRequest {
	#[prost(int64, optional, tag = "2")]
	id: Option<i64>,
	#[prost(string, optional, tag = "3")]
	digest: Option<String>,
	#[prost(message, optional, tag = "4")]
	checkin: Option<AndroidCheckinProto>,
	#[prost(string, optional, tag = "6")]
	locale: Option<String>,
	#[prost(string, repeated, tag = "11")]
	account_cookie: Vec<String>,
	#[prost(string, optional, tag = "12")]
	time_zone: Option<String>,
	#[prost(fixed64, optional, tag = "13")]
	security_token: Option<u64>,
	#[prost(int32, optional, tag = "14")]
	version: Option<i32>,
	#[prost(message, optional, tag = "18")]
	device_configuration: Option<DeviceConfigurationProto>,
	#[prost(int32, optional, tag = "20")]
	fragment: Option<i32>,
}

#[derive(Clone, PartialEq, Message)]
struct AndroidCheckinResponse {
	#[prost(bool, optional, tag = "1")]
	stats_ok: Option<bool>,
	#[prost(int64, optional, tag = "3")]
	time_msec: Option<i64>,
	#[prost(string, optional, tag = "4")]
	digest: Option<String>,
	#[prost(fixed64, optional, tag = "7")]
	android_id: Option<u64>,
	#[prost(fixed64, optional, tag = "8")]
	security_token: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct CheckinResult {
	pub android_id: String,
	pub security_token: u64,
	pub digest: Option<String>,
}

fn build_checkin_request(
	device: &DeviceIdentity,
	existing_id: i64,
	existing_token: u64,
	existing_digest: Option<&str>,
	account_cookie: Option<(&str, &str)>,
) -> AndroidCheckinRequest {
	let cookies = match account_cookie {
		Some((email, token)) => vec![format!("[{}]", email.trim()), token.to_string()],
		None => vec![String::new()],
	};
	let security_patch = device.security_patch.clone();
	let build_id = crate::droidguard::build_id_from_fingerprint(&device.build_fingerprint);
	let mut features = vec![
		"com.google.android.feature.GOOGLE_BUILD".to_string(),
		"com.google.android.feature.GOOGLE_EXPERIENCE".to_string(),
		"com.google.android.feature.PIXEL_EXPERIENCE".to_string(),
	];
	if device.spoof == "walleye" {
		features.push("com.google.android.apps.photos.PIXEL_2017_PRELOAD".to_string());
	} else {
		features.push("com.google.android.apps.photos.NEXUS_PRELOAD".to_string());
	}
	AndroidCheckinRequest {
		id: Some(existing_id),
		digest: Some(existing_digest.unwrap_or("").to_string()),
		checkin: Some(AndroidCheckinProto {
			build: Some(AndroidBuildProto {
				id: Some(build_id),
				product: Some(device.spoof.clone()),
				carrier: Some("T-Mobile".to_string()),
				radio: Some(device.radio.clone()),
				bootloader: Some(device.bootloader.clone()),
				client: Some("android-google".to_string()),
				timestamp: Some(crate::droidguard::now_msec()),
				google_services: Some(255070000),
				device: Some(device.spoof.clone()),
				sdk_version: Some(device.sdk_int),
				model: Some(device.model.clone()),
				manufacturer: Some(device.manufacturer.clone()),
				build_product: Some(device.spoof.clone()),
				ota_installed: Some(false),
				hardware: Some(device.hardware.clone()),
				brand: Some(device.brand.clone()),
				security_patch: Some(security_patch),
			}),
			cell_operator: Some(CellularOperatorProto {
				operator_alpha: Some("T-Mobile".to_string()),
				operator_numeric: Some("310260".to_string()),
				operator_type: Some(0),
			}),
			sim_operator: vec!["310260".to_string()],
			last_checkin_msec: Some(0),
			roaming: Some("mobile-notroaming".to_string()),
			user_number: Some(0),
		}),
		locale: Some("en_US".to_string()),
		account_cookie: cookies,
		time_zone: Some("America/New_York".to_string()),
		security_token: Some(existing_token),
		version: Some(3),
		device_configuration: Some(DeviceConfigurationProto {
			touch_screen: Some(3),
			keyboard: Some(1),
			navigation: Some(1),
			screen_layout: Some(2),
			has_hard_keyboard: Some(false),
			has_five_way_navigation: Some(false),
			screen_density: Some(if device.spoof == "marlin" { 560 } else { 420 }),
			gl_es_version: Some(196610),
			system_available_feature: features,
			native_platform: vec![
				"arm64-v8a".to_string(),
				"armeabi-v7a".to_string(),
				"armeabi".to_string(),
			],
			screen_width: Some(if device.spoof == "marlin" { 1440 } else { 1080 }),
			screen_height: Some(if device.spoof == "marlin" { 2560 } else { 1920 }),
			system_supported_locale: vec!["en_US".to_string()],
		}),
		fragment: Some(0),
	}
}

pub async fn perform_checkin(
	device: &DeviceIdentity,
	existing_android_id: Option<u64>,
	existing_security_token: Option<u64>,
	existing_digest: Option<&str>,
	account_cookie: Option<(&str, &str)>,
) -> Result<CheckinResult> {
	let req_msg = build_checkin_request(
		device,
		existing_android_id.unwrap_or(0) as i64,
		existing_security_token.unwrap_or(0),
		existing_digest,
		account_cookie,
	);
	let body = req_msg.encode_to_vec();
	let build_id = crate::auth::android_auth::build_id_from_fingerprint(&device.build_fingerprint);
	let ua = format!("Android-Checkin/2.0 ({} {}); gzip", device.spoof, build_id);

	let body_len = body.len();
	let resp = reqwest::Client::new()
		.post(CHECKIN_URL)
		.header("Content-Type", "application/x-protobuffer")
		.header("Content-Length", body_len.to_string())
		.header("User-Agent", ua)
		.body(body)
		.send()
		.await
		.context("GSF checkin HTTP request failed")?;

	let status = resp.status();
	let bytes = resp.bytes().await.context("GSF checkin body read failed")?;
	if !status.is_success() {
		bail!("GSF checkin returned HTTP {}", status);
	}

	let decoded = AndroidCheckinResponse::decode(bytes.as_ref())
		.context("Failed to decode AndroidCheckinResponse")?;
	let aid = decoded
		.android_id
		.filter(|v| *v != 0)
		.or(existing_android_id)
		.context("GSF checkin response did not include android_id")?;
	let token = decoded
		.security_token
		.or(existing_security_token)
		.unwrap_or(0);

	Ok(CheckinResult {
		android_id: format!("{:016x}", aid),
		security_token: token,
		digest: decoded.digest.filter(|s| !s.is_empty()),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn checkin_request_encodes_pixel_build() {
		let device = DeviceIdentity {
			device_id: "d".into(),
			android_id: "0000000000000000".into(),
			spoof: "marlin".into(),
			build_fingerprint: "google/marlin/marlin:10/QP1A.191005.007.A3/5900874:user/release-keys".into(),
			model: "Pixel".into(),
			manufacturer: "Google".into(),
			brand: "google".into(),
			os_version: "10".into(),
			sdk_int: 29,
			..DeviceIdentity::default()
		};
		let req = build_checkin_request(
			&device,
			0,
			0,
			None,
			Some(("user@gmail.com", "tok123")),
		);
		let bytes = req.encode_to_vec();
		assert!(!bytes.is_empty());
		let back = AndroidCheckinRequest::decode(bytes.as_slice()).unwrap();
		let build = back.checkin.unwrap().build.unwrap();
		assert_eq!(build.model.as_deref(), Some("Pixel"));
		assert_eq!(build.manufacturer.as_deref(), Some("Google"));
		assert_eq!(build.device.as_deref(), Some("marlin"));
		assert_eq!(
			back.account_cookie,
			vec!["[user@gmail.com]".to_string(), "tok123".to_string()]
		);
	}
}
