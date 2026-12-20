//! Immutable device registry.
//!
//! Fill `vbmeta_key` / `vbmeta_hash` per profile from the matching factory image:
//!   avbtool extract_public_key --key vbmeta.img --output k.bin   -> base64 into vbmeta_key
//!   avbtool calculate_vbmeta_digest --image vbmeta.img            -> base64 into vbmeta_hash
//! Bootloader strings are per-SoC; never copy one across generations.

#[derive(Debug, Clone)]
pub struct DeviceProfile {
	pub spoof: &'static str,
	pub label: &'static str,
	pub build_fingerprint: &'static str,
	pub model: &'static str,
	pub os_version: &'static str,
	pub sdk_int: i32,
	pub security_patch: &'static str,
	pub brand: &'static str,
	pub manufacturer: &'static str,
	pub hardware: &'static str,
	pub radio: &'static str,
	pub bootloader: &'static str,
	pub screen_width: i32,
	pub screen_height: i32,
	pub screen_density: i32,
	pub keymaster: i32,
	pub rkp: bool,
	pub vbmeta_key: &'static str,
	pub vbmeta_hash: &'static str,
}

pub const DEFAULT_SPOOF: &str = "marlin";

pub fn device_profiles() -> Vec<DeviceProfile> {
	vec![
		// ---- msm8996 (Keymaster 3, no RKP) ----
		DeviceProfile {
			spoof: "sailfish", label: "Pixel (2016)",
			build_fingerprint: "google/sailfish/sailfish:10/QQ3A.200805.001/6578210:user/release-keys",
			model: "Pixel", os_version: "10", sdk_int: 29,
			security_patch: "2020-08-05", brand: "google", manufacturer: "Google",
			hardware: "qcom", radio: "8996-130361-1905270421",
			bootloader: "8996-012001-1908071822",
			screen_width: 1080, screen_height: 1920, screen_density: 420,
			keymaster: 3, rkp: false, vbmeta_key: "", vbmeta_hash: "",
		},
		DeviceProfile {
			spoof: "marlin", label: "Pixel XL (2016)",
			build_fingerprint: "google/marlin/marlin:10/QQ3A.200805.001/6578210:user/release-keys",
			model: "Pixel XL", os_version: "10", sdk_int: 29,
			security_patch: "2020-08-05", brand: "google", manufacturer: "Google",
			hardware: "qcom", radio: "8996-130361-1905270421",
			bootloader: "8996-012001-1908071822",
			screen_width: 1440, screen_height: 2560, screen_density: 560,
			keymaster: 3, rkp: false, vbmeta_key: "", vbmeta_hash: "",
		},
		// ---- msm8998 (Keymaster 4, no RKP) ----
		DeviceProfile {
			spoof: "walleye", label: "Pixel 2 (2017)",
			build_fingerprint: "google/walleye/walleye:11/RP1A.201005.004.A1/6225723:user/release-keys",
			model: "Pixel 2", os_version: "11", sdk_int: 30,
			security_patch: "2020-10-05", brand: "google", manufacturer: "Google",
			hardware: "qcom", radio: "msm8998-002772-2002102016",
			bootloader: "msm8998-002772-2002102016",
			screen_width: 1080, screen_height: 1920, screen_density: 420,
			keymaster: 4, rkp: false, vbmeta_key: "", vbmeta_hash: "",
		},
		// ---- sm8250 (Keymaster 4, no RKP) ----
		DeviceProfile {
			spoof: "redfin", label: "Pixel 5 (2020)",
			build_fingerprint: "google/redfin/redfin:12/SQ3A.220705.004.B1/8837033:user/release-keys",
			model: "Pixel 5", os_version: "12", sdk_int: 32,
			security_patch: "2022-07-05", brand: "google", manufacturer: "Google",
			hardware: "qcom", radio: "g7250-00000-220705",
			bootloader: "g7250-00000-220705",
			screen_width: 1080, screen_height: 2340, screen_density: 432,
			keymaster: 4, rkp: false, vbmeta_key: "", vbmeta_hash: "",
		},
		// ---- gs201 Tensor G2 (KeyMint 500, RKP) ----
		DeviceProfile {
			spoof: "panther", label: "Pixel 7 (2022)",
			build_fingerprint: "google/panther/panther:13/TQ3A.230901.001/10282706:user/release-keys",
			model: "Pixel 7", os_version: "13", sdk_int: 33,
			security_patch: "2023-09-01", brand: "google", manufacturer: "Google",
			hardware: "gs201", radio: "g5300g-00000000-230901",
			bootloader: "g5300g-00000000-230901",
			screen_width: 1080, screen_height: 2400, screen_density: 416,
			keymaster: 500, rkp: true, vbmeta_key: "", vbmeta_hash: "",
		},
		DeviceProfile {
			spoof: "cheetah", label: "Pixel 7 Pro (2022)",
			build_fingerprint: "google/cheetah/cheetah:13/TQ3A.230901.001/10282706:user/release-keys",
			model: "Pixel 7 Pro", os_version: "13", sdk_int: 33,
			security_patch: "2023-09-01", brand: "google", manufacturer: "Google",
			hardware: "gs201", radio: "g5300g-00000000-230901",
			bootloader: "g5300g-00000000-230901",
			screen_width: 1440, screen_height: 3120, screen_density: 512,
			keymaster: 500, rkp: true, vbmeta_key: "", vbmeta_hash: "",
		},
		// ---- zuma Tensor G3 (KeyMint 500, RKP). A14 — never shipped on A13 ----
		DeviceProfile {
			spoof: "shiba", label: "Pixel 8 (2023)",
			build_fingerprint: "google/shiba/shiba:14/AP1A.240305.019.A1/11445699:user/release-keys",
			model: "Pixel 8", os_version: "14", sdk_int: 34,
			security_patch: "2024-03-05", brand: "google", manufacturer: "Google",
			hardware: "zuma", radio: "ripcurrent-15.1-11211890",
			bootloader: "ripcurrent-15.1-11211890",
			screen_width: 1080, screen_height: 2400, screen_density: 428,
			keymaster: 500, rkp: true, vbmeta_key: "", vbmeta_hash: "",
		},
		DeviceProfile {
			spoof: "husky", label: "Pixel 8 Pro (2023)",
			build_fingerprint: "google/husky/husky:14/AP1A.240305.019.A1/11445699:user/release-keys",
			model: "Pixel 8 Pro", os_version: "14", sdk_int: 34,
			security_patch: "2024-03-05", brand: "google", manufacturer: "Google",
			hardware: "zuma", radio: "ripcurrent-15.1-11211890",
			bootloader: "ripcurrent-15.1-11211890",
			screen_width: 1344, screen_height: 2992, screen_density: 512,
			keymaster: 500, rkp: true, vbmeta_key: "", vbmeta_hash: "",
		},
	]
}

pub fn profile_for(spoof: &str) -> DeviceProfile {
	device_profiles()
		.into_iter()
		.find(|p| p.spoof == spoof)
		.unwrap_or_else(|| {
			device_profiles()
				.into_iter()
				.find(|p| p.spoof == DEFAULT_SPOOF)
				.expect("default profile present")
		})
}