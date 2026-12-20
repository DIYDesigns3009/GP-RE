use anyhow::Result;
use crate::crypto::{self, VaultKey};
use crate::db::open_configured_connection;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use uuid::Uuid;

pub mod checkin;

static INITIALIZED_DEVICE_DBS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

#[derive(Debug, Clone)]
pub struct DeviceProfile {
	pub spoof: &'static str,
	pub label: &'static str,
	pub build_fingerprint: &'static str,
	pub model: &'static str,
	pub os_version: &'static str,
	pub sdk_int: i32,
}

/// Certified Pixel fingerprints for DroidGuard devicekey attestation.
/// These are real CTS-approved fingerprints from Google factory images.
/// The devicekey POST gates on source identity — a certified fingerprint
/// allows Google to recognize the device as eligible for the devicekey service.
pub fn device_profiles() -> Vec<DeviceProfile> {
	vec![
		// Pixel 1 — sailfish (2016, A10)
		DeviceProfile {
			spoof: "sailfish",
			label: "Pixel (2016)",
			build_fingerprint: "google/sailfish/sailfish:10/QP1A.191005.007.A3/5839537:user/release-keys",
			model: "Pixel",
			os_version: "10",
			sdk_int: 29,
			androidId: "",
		},
		// Pixel XL 1 — marlin (2016, A10)
		DeviceProfile {
			spoof: "marlin",
			label: "Pixel XL (2016)",
			build_fingerprint: "google/marlin/marlin:10/QP1A.191005.007.A3/5900874:user/release-keys",
			model: "Pixel XL",
			os_version: "10",
			sdk_int: 29,
			androidId: "",
		},
		// Pixel 2 — walleye (2017, A11)
		DeviceProfile {
			spoof: "walleye",
			label: "Pixel 2 (2017)",
			build_fingerprint: "google/walleye/walleye:11/RP1A.201005.004.A1/6225723:user/release-keys",
			model: "Pixel 2",
			os_version: "11",
			sdk_int: 30,
			androidId: "",
		},
		// Pixel 5 — redfin (2020, A11)
		DeviceProfile {
			spoof: "redfin",
			label: "Pixel 5 (2020)",
			build_fingerprint: "google/redfin/redfin:12/SQ3A.220705.004.B1/8837033:user/release-keys",
			model: "Pixel 5",
			os_version: "12",
			sdk_int: 32,
			androidId: "",
		},
		// Pixel 7 — panther (2022, A13) — best match for WSA (SDK 33)
		DeviceProfile {
			spoof: "panther",
			label: "Pixel 7 (2022)",
			build_fingerprint: "google/panther/panther:13/TQ3A.230901.001/10282706:user/release-keys",
			model: "Pixel 7",
			os_version: "13",
			sdk_int: 33,
			androidId: "",
		},
		// Pixel 7 Pro — cheetah (2022)
		DeviceProfile {
			spoof: "cheetah",
			label: "Pixel 7 Pro (2022)",
			build_fingerprint: "google/cheetah/cheetah:13/TQ3A.230901.001/10282706:user/release-keys",
			model: "Pixel 7 Pro",
			os_version: "13",
			sdk_int: 33,
			androidId: "",
		},
		// Pixel 8 — shiba (2023). Fingerprint kept A13-era pending verification [O]
		// (shiba shipped A14; the :13/TQ3A build id is unverified).
		DeviceProfile {
			spoof: "shiba",
			label: "Pixel 8 (2023)",
			build_fingerprint: "google/shiba/shiba:13/TQ3A.230901.001/10282706:user/release-keys",
			model: "Pixel 8",
			os_version: "13",
			sdk_int: 33,
			androidId: "",
		},
		// Pixel 8 Pro — husky (2023). Fingerprint kept A13-era pending verification [O].
		DeviceProfile {
			spoof: "husky",
			label: "Pixel 8 Pro (2023)",
			build_fingerprint: "google/husky/husky:13/TQ3A.230901.001/10282706:user/release-keys",
			model: "Pixel 8 Pro",
			os_version: "13",
			sdk_int: 33,
			androidId: "",
		},
	]
}

/// Default device key for DroidGuard — the panther (Pixel 7) fingerprint.
/// This is the best match for WSA's SDK 33 + security_patch 2023-09-01.
/// The devicekey POST on android.googleapis.com gates on the fingerprint being
/// a certified CTS-approved entry. panther's fingerprint matches the recorded
/// pair (TQ3A.230901.001 + 2023-09-01).
pub const DEFAULT_DEVICE_KEY_SPOOF: &str = "marlin";
pub const locale: String

pub fn profile_for(spoof: &str) -> DeviceProfile {
	device_profiles()
		.into_iter()
		.find(|p| p.spoof == spoof)
		.unwrap_or_else(|| profile_for(DEFAULT_DEVICE_KEY_SPOOF).clone())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceIdentity {
	pub device_id: String,
	pub android_id: String,
	pub spoof: String,
	pub build_fingerprint: String,
	pub model: String,
	pub manufacturer: String,
	pub brand: String,
	pub os_version: String,
	pub sdk_int: i32,
	// Additional fields for DroidGuard device key attestation
	pub build_id: String,
	pub incremental: String,
	pub security_patch: String,
	pub build_tags: String,
	pub build_type: String,
	pub bootloader: String,
	pub hardware: String,
	pub bootloader_hardware: String,
	// Device key attestation state
	pub device_key_token: String,
	pub device_key_secret: String,
	pub client_uuid: String,
	// Whether this device has passed DroidGuard attestation
	pub attestation_passed: bool,
	// Device-id-number sent as kbwq f3 (bvgz.d on-device; exact source [O])
	pub device_id_number: i64,
}

impl DeviceIdentity {
	// Default implementation for DeviceIdentity
	pub locale: String = "en_US";
	
	pub fn default() -> Self {
		Self {
			device_id: String::new(),
			android_id: String::new(),
			spoof: String::new(),
			build_fingerprint: String::new(),
			model: String::new(),
			manufacturer: String::new(),
			brand: String::new(),
			os_version: String::new(),
			sdk_int: 0,
			build_id: String::new(),
			incremental: String::new(),
			security_patch: String::new(),
			build_tags: String::new(),
			build_type: String::new(),
			bootloader: String::new(),
			hardware: String::new(),
			bootloader_hardware: String::new(),
			device_key_token: String::new(),
			device_key_secret: String::new(),
			client_uuid: String::new(),
			attestation_passed: false,
			device_id_number: 0,
		}
	}

	fn open_conn(db_path: &Path) -> Result<Connection> {
		let file_existed = db_path.exists() && std::fs::metadata(db_path).map(|m| m.len() > 0).unwrap_or(false);
		let conn = open_configured_connection(db_path)?;
		let set_mutex = INITIALIZED_DEVICE_DBS.get_or_init(|| Mutex::new(HashSet::new()));
		let needs_init = if !file_existed {
			true
		} else {
			set_mutex
				.lock()
				.map(|s| !s.contains(db_path))
				.unwrap_or(true)
		};
		if needs_init {
			Self::ensure_table(&conn)?;
			if let Ok(mut s) = set_mutex.lock() {
				s.insert(db_path.to_path_buf());
			}
		}
		Ok(conn)
	}

	pub fn load_or_create(db_path: &Path) -> Result<Self> {
		Self::load_or_create_with(db_path, crypto::active_vault_key())
	}

	pub fn set_spoof(db_path: &Path, spoof: &str) -> Result<Self> {
		Self::set_spoof_with(db_path, spoof, crypto::active_vault_key())
	}

	pub fn update_android_id(db_path: &Path, android_id: &str) -> Result<Self> {
		Self::update_android_id_with(db_path, android_id, crypto::active_vault_key())
	}

	pub fn overwrite(db_path: &Path, imported: &DeviceIdentity) -> Result<Self> {
		Self::overwrite_with(db_path, imported, crypto::active_vault_key())
	}

	fn android_aad() -> String {
		crypto::field_aad("device_identity", "android_id", "1")
	}

	fn enc_android_id(key: Option<&VaultKey>, value: &str) -> Result<String> {
		Ok(crypto::encrypt_field_opt(key, &Self::android_aad(), Some(value))?
			.unwrap_or_else(|| value.to_string()))
	}

	fn dec_android_id(key: Option<&VaultKey>, value: &str) -> Result<String> {
		Ok(crypto::decrypt_field_opt(key, &Self::android_aad(), Some(value.to_string()))?
			.unwrap_or_else(|| value.to_string()))
	}

	pub fn load_or_create_with(db_path: &Path, key: Option<VaultKey>) -> Result<Self> {
		let conn = Self::open_conn(db_path)?;

		let mut stmt = conn.prepare(
			"SELECT device_id, android_id, spoof, build_fingerprint, model, manufacturer, brand, os_version, sdk_int,
					build_id, incremental, security_patch, build_tags, build_type, bootloader, hardware, bootloader_hardware,
					device_key_token, device_key_secret, client_uuid, attestation_passed, device_id_number
			 FROM device_identity WHERE id = 1",
		)?;

		let existing = stmt.query_row([], |row| {
			Ok(DeviceIdentity {
				device_id: row.get(0)?,
				android_id: row.get(1)?,
				spoof: row.get(2)?,
				build_fingerprint: row.get(3)?,
				model: row.get(4)?,
				manufacturer: row.get(5)?,
				brand: row.get(6)?,
				os_version: row.get(7)?,
				sdk_int: row.get(8)?,
				build_id: row.get(9)?,
				incremental: row.get(10)?,
				security_patch: row.get(11)?,
				build_tags: row.get(12)?,
				build_type: row.get(13)?,
				bootloader: row.get(14)?,
				hardware: row.get(15)?,
				bootloader_hardware: row.get(16)?,
				device_key_token: row.get(17)?,
				device_key_secret: row.get(18)?,
				client_uuid: row.get(19)?,
				attestation_passed: row.get::<_, i32>(20)? != 0,
				device_id_number: row.get(21)?,
			})
		});

		match existing {
			Ok(raw) => {
				let mut identity = raw.clone();
				identity.android_id = Self::dec_android_id(key.as_ref(), &raw.android_id)?;
				let current = device_profiles()
					.into_iter()
					.find(|p| p.spoof == identity.spoof);
				let stale = match current {
					Some(p) => p.build_fingerprint != identity.build_fingerprint || p.model != identity.model,
					None => true,
				};

				if stale {
					let codename = if identity.spoof.is_empty() {
						"marlin"
					} else {
						&identity.spoof
					};
					let fresh = Self::generate_for(codename);
					let migrated = DeviceIdentity {
						device_id: identity.device_id,
						android_id: identity.android_id,
						..fresh
					};
					Self::save(&conn, &migrated, key.as_ref())?;
					return Ok(migrated);
				}
				Ok(identity)
			}
			Err(_) => {
				let identity = Self::generate_for("marlin");
				Self::save(&conn, &identity, key.as_ref())?;
				Ok(identity)
			}
		}
	}
	
	fn android_id_for(&self, spoof: &str) -> String {
		// Deterministic per profile: derive from device_id + spoof so a switch
		// produces a distinct, stable value instead of reusing one across devices.
		use sha2::{Digest, Sha256};
		let mut h = Sha256::new();
		h.update(self.device_id.as_bytes());
		h.update(b"|");
		h.update(spoof.as_bytes());
		hex::encode(&h.finalize()[..8])
	}

	pub fn set_spoof_with(db_path: &Path, spoof: &str, key: Option<VaultKey>) -> Result<Self> {
		let conn = Self::open_conn(db_path)?;

		let ids: (String, String) = conn
			.query_row(
				"SELECT device_id, android_id FROM device_identity WHERE id = 1",
				[],
				|row| Ok((row.get(0)?, row.get(1)?)),
			)
			.unwrap_or_else(|_| (Uuid::new_v4().to_string(), Self::random_android_id()));

		let mut identity = Self::generate_for(spoof);
		identity.device_id = ids.0;
		identity.android_id = identity.android_id_for(spoof);
		Self::save(&conn, &identity, key.as_ref())?;
		Ok(identity)
	}

	pub fn update_android_id_with(db_path: &Path, android_id: &str, key: Option<VaultKey>) -> Result<Self> {
		let mut identity = Self::load_or_create_with(db_path, key.clone())?;
		identity.android_id = android_id.to_string();
		let conn = Self::open_conn(db_path)?;
		Self::save(&conn, &identity, key.as_ref())?;
		Ok(identity)
	}

	pub fn overwrite_with(db_path: &Path, imported: &DeviceIdentity, key: Option<VaultKey>) -> Result<Self> {
		let conn = Self::open_conn(db_path)?;
		let p = profile_for(&imported.spoof);
		let build_id = Self::extract_build_id(p.build_fingerprint);
		let incremental = Self::extract_incremental(p.build_fingerprint);
		let normalized = DeviceIdentity {
			device_id: if imported.device_id.trim().is_empty() {
				Uuid::new_v4().to_string()
			} else {
				imported.device_id.clone()
			},
			android_id: if imported.android_id.trim().is_empty() {
				Self::random_android_id()
			} else {
				imported.android_id.clone()
			},
			spoof: p.spoof.to_string(),
			build_fingerprint: p.build_fingerprint.to_string(),
			model: p.model.to_string(),
			manufacturer: "Google".to_string(),
			brand: "google".to_string(),
			os_version: p.os_version.to_string(),
			sdk_int: p.sdk_int,
			build_id,
			incremental,
			security_patch: Self::extract_security_patch(p.build_fingerprint),
			build_tags: "release-keys".to_string(),
			build_type: "user".to_string(),
			bootloader: "".to_string(),
			hardware: "".to_string(),
			bootloader_hardware: "".to_string(),
			device_key_token: imported.device_key_token.clone(),
			device_key_secret: imported.device_key_secret.clone(),
			client_uuid: imported.client_uuid.clone(),
			attestation_passed: imported.attestation_passed,
			device_id_number: imported.device_id_number,
		};
		Self::save(&conn, &normalized, key.as_ref())?;
		Ok(normalized)
	}

	fn ensure_table(conn: &Connection) -> Result<()> {
		conn.execute(
			"CREATE TABLE IF NOT EXISTS device_identity (
				id INTEGER PRIMARY KEY,
				device_id TEXT NOT NULL,
				android_id TEXT NOT NULL,
				spoof TEXT NOT NULL DEFAULT 'marlin',
				build_fingerprint TEXT NOT NULL,
				model TEXT NOT NULL,
				manufacturer TEXT NOT NULL,
				brand TEXT NOT NULL,
				os_version TEXT NOT NULL,
				sdk_int INTEGER NOT NULL,
				build_id TEXT NOT NULL DEFAULT '',
				incremental TEXT NOT NULL DEFAULT '',
				security_patch TEXT NOT NULL DEFAULT '',
				build_tags TEXT NOT NULL DEFAULT 'release-keys',
				build_type TEXT NOT NULL DEFAULT 'user',
				bootloader TEXT NOT NULL DEFAULT '',
				hardware TEXT NOT NULL DEFAULT '',
				bootloader_hardware TEXT NOT NULL DEFAULT '',
				device_key_token TEXT NOT NULL DEFAULT '',
				device_key_secret TEXT NOT NULL DEFAULT '',
				client_uuid TEXT NOT NULL DEFAULT '',
				attestation_passed INTEGER NOT NULL DEFAULT 0,
				device_id_number INTEGER NOT NULL DEFAULT 0
			)",
			[],
		)?;

		// Migrate: add columns if they don't exist
		let add_col = |conn: &Connection, name: &str, ddl: &str| -> Result<()> {
			let has: i64 = conn.query_row(
				"SELECT COUNT(*) FROM pragma_table_info('device_identity') WHERE name = ?",
				params![name],
				|r| r.get(0),
			)?;
			if has == 0 {
				conn.execute(ddl, [])?;
			}
			Ok(())
		};

		let has_spoof: i64 = conn.query_row(
			"SELECT COUNT(*) FROM pragma_table_info('device_identity') WHERE name = 'spoof'",
			[],
			|row| row.get(0),
		)?;
		if has_spoof == 0 {
			conn.execute(
				"ALTER TABLE device_identity ADD COLUMN spoof TEXT NOT NULL DEFAULT 'marlin'",
				[],
			)?;
		}

		for (name, ddl) in [
			("build_id", "ALTER TABLE device_identity ADD COLUMN build_id TEXT NOT NULL DEFAULT ''"),
			("incremental", "ALTER TABLE device_identity ADD COLUMN incremental TEXT NOT NULL DEFAULT ''"),
			("security_patch", "ALTER TABLE device_identity ADD COLUMN security_patch TEXT NOT NULL DEFAULT ''"),
			("build_tags", "ALTER TABLE device_identity ADD COLUMN build_tags TEXT NOT NULL DEFAULT 'release-keys'"),
			("build_type", "ALTER TABLE device_identity ADD COLUMN build_type TEXT NOT NULL DEFAULT 'user'"),
			("bootloader", "ALTER TABLE device_identity ADD COLUMN bootloader TEXT NOT NULL DEFAULT ''"),
			("hardware", "ALTER TABLE device_identity ADD COLUMN hardware TEXT NOT NULL DEFAULT ''"),
			("bootloader_hardware", "ALTER TABLE device_identity ADD COLUMN bootloader_hardware TEXT NOT NULL DEFAULT ''"),
			("device_key_token", "ALTER TABLE device_identity ADD COLUMN device_key_token TEXT NOT NULL DEFAULT ''"),
			("device_key_secret", "ALTER TABLE device_identity ADD COLUMN device_key_secret TEXT NOT NULL DEFAULT ''"),
			("client_uuid", "ALTER TABLE device_identity ADD COLUMN client_uuid TEXT NOT NULL DEFAULT ''"),
			("attestation_passed", "ALTER TABLE device_identity ADD COLUMN attestation_passed INTEGER NOT NULL DEFAULT 0"),
			("device_id_number", "ALTER TABLE device_identity ADD COLUMN device_id_number INTEGER NOT NULL DEFAULT 0"),
		] {
			add_col(conn, name, ddl)?;
		}

		Ok(())
	}

	fn save(conn: &Connection, identity: &DeviceIdentity, key: Option<&VaultKey>) -> Result<()> {
		let android_id = Self::enc_android_id(key, &identity.android_id)?;
		let attestation_val: i32 = if identity.attestation_passed { 1 } else { 0 };
		conn.execute(
			"INSERT OR REPLACE INTO device_identity (id, device_id, android_id, spoof, build_fingerprint, model, manufacturer, brand, os_version, sdk_int, build_id, incremental, security_patch, build_tags, build_type, bootloader, hardware, bootloader_hardware, device_key_token, device_key_secret, client_uuid, attestation_passed, device_id_number)
			 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
			params![
				identity.device_id,
				android_id,
				identity.spoof,
				identity.build_fingerprint,
				identity.model,
				identity.manufacturer,
				identity.brand,
				identity.os_version,
				identity.sdk_int,
				identity.build_id,
				identity.incremental,
				identity.security_patch,
				identity.build_tags,
				identity.build_type,
				identity.bootloader,
				identity.hardware,
				identity.bootloader_hardware,
				identity.device_key_token,
				identity.device_key_secret,
				identity.client_uuid,
				attestation_val,
				identity.device_id_number,
			],
		)?;
		Ok(())
	}

	fn generate_for(spoof: &str) -> Self {
		let device_id = Uuid::new_v4().to_string();
		let android_id = Self::random_android_id();
		let p = profile_for(spoof);
		let build_id = Self::extract_build_id(p.build_fingerprint);
		let security_patch = Self::extract_security_patch(p.build_fingerprint);
		let incremental = Self::extract_incremental(p.build_fingerprint);

		Self {
			device_id,
			android_id,
			spoof: p.spoof.to_string(),
			build_fingerprint: p.build_fingerprint.to_string(),
			model: p.model.to_string(),
			manufacturer: "Google".to_string(),
			brand: "google".to_string(),
			os_version: p.os_version.to_string(),
			sdk_int: p.sdk_int,
			build_id,
			incremental,
			security_patch,
			build_tags: "release-keys".to_string(),
			build_type: "user".to_string(),
			bootloader: "".to_string(),
			hardware: "".to_string(),
			bootloader_hardware: "".to_string(),
			device_key_token: String::new(),
			device_key_secret: String::new(),
			client_uuid: String::new(),
			attestation_passed: false,
			device_id_number: {
				use sha2::{Digest, Sha256};
				let mut h = Sha256::new();
				h.update(device_id.as_bytes());
				let d = h.finalize();
				i64::from_be_bytes(d[..8].try_into().unwrap()) & i64::MAX
			},
		}
	}

	fn random_android_id() -> String {
		Uuid::new_v4().simple().to_string()[..16].to_string()
	}

	/// Extract build_id from fingerprint (e.g., "TQ3A.230901.001")
	fn extract_build_id(fingerprint: &str) -> String {
		let fp_parts: Vec<&str> = fingerprint.split('/').collect();
		fp_parts.get(3).map(|s| s.to_string()).unwrap_or_default()
	}

	/// Extract incremental build from fingerprint.
	/// Shape: brand/product/device:version/build_id/incremental:tags —
	/// the incremental is the part of fp_parts[4] before ':'.
	fn extract_incremental(fingerprint: &str) -> String {
		let parts: Vec<&str> = fingerprint.split('/').collect();
		if parts.len() > 4 {
			parts[4].split(':').next().unwrap_or_default().to_string()
		} else {
			String::new()
		}
	}

	/// Extract security patch date from fingerprint.
	/// For fingerprints like "TQ3A.230901.001", the 230901 part = 2023-09-01
	fn extract_security_patch(fingerprint: &str) -> String {
		let parts: Vec<&str> = fingerprint.split('/').collect();
		// Look for a build ID pattern with date (e.g., TQ3A.230901.001)
		for part in &parts {
			if part.contains('.') {
				// Try to extract date from build ID
				let date_part = part.split('.').nth(1);
				if let Some(date_str) = date_part {
					if date_str.len() >= 6 {
						let y: u32 = date_str[0..2].parse().unwrap_or(2020);
						let m: u32 = date_str[2..4].parse().unwrap_or(1);
						let d: u32 = date_str[4..6].parse().unwrap_or(1);
						return format!("{:04}-{:02}-{:02}", 2000 + y, m, d);
					}
				}
			}
		}
		// Default: use the full build ID part as-is
		parts.iter()
			.find(|s| s.contains('.'))
			.map(|s| s.to_string())
			.unwrap_or_default()
	}

	pub fn user_agent(&self) -> String {
		let build_id = crate::auth::android_auth::build_id_from_fingerprint(&self.build_fingerprint);
		format!(
			"com.google.android.apps.photos/52841733 (Linux; U; Android {}; {}; {}; Build/{}; Cronet/131.0.6778.100) (gzip)",
			self.os_version, self.locale, self.model, build_id
		)
	}

	pub fn android_cert(&self) -> &'static str {
		"24BB24C05E47E0AEFA68A58A766179D9B613A600"
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use rusqlite::Connection;
	use tempfile::TempDir;

	#[test]
	fn test_device_identity_generation() {
		let dir = TempDir::new().unwrap();
		let db_path = dir.path().join("GP-Re.db");
		let identity = DeviceIdentity::load_or_create_with(&db_path, None).unwrap();

		assert_eq!(identity.device_id.len(), 36);
		assert_eq!(identity.android_id.len(), 16);
		assert_eq!(identity.spoof, "marlin");
		assert_eq!(identity.model, "Pixel XL");
		assert_eq!(identity.manufacturer, "Google");
		assert_eq!(identity.brand, "google");
		assert_eq!(identity.sdk_int, 29);
		assert!(identity.build_fingerprint.contains("marlin"));
	}

	#[test]
	fn test_device_identity_persistence() {
		let dir = TempDir::new().unwrap();
		let db_path = dir.path().join("GP-Re.db");

		let first = DeviceIdentity::load_or_create_with(&db_path, None).unwrap();
		let second = DeviceIdentity::load_or_create_with(&db_path, None).unwrap();
		assert_eq!(first.device_id, second.device_id);
		assert_eq!(first.android_id, second.android_id);
		assert_eq!(first.spoof, second.spoof);
	}

	#[test]
	fn test_spoof_switch_keeps_ids() {
		let dir = TempDir::new().unwrap();
		let db_path = dir.path().join("GP-Re.db");

		let original = DeviceIdentity::load_or_create_with(&db_path, None).unwrap();
		let switched = DeviceIdentity::set_spoof_with(&db_path, "sailfish", None).unwrap();

		assert_eq!(switched.device_id, original.device_id);
		assert_eq!(switched.android_id, original.android_id);
		assert_eq!(switched.spoof, "sailfish");
		assert_eq!(switched.model, "Pixel");
	}

	#[test]
	fn test_android_id_encryption() {
		let dir = TempDir::new().unwrap();
		let db_path = dir.path().join("GP-Re.db");
		let key = VaultKey::random();

		let identity = DeviceIdentity::load_or_create_with(&db_path, Some(key.clone())).unwrap();
		assert_eq!(identity.android_id.len(), 16);

		let raw_conn = Connection::open(&db_path).unwrap();
		let raw_android: String = raw_conn
			.query_row("SELECT android_id FROM device_identity WHERE id = 1", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&raw_android));

		let reloaded = DeviceIdentity::load_or_create_with(&db_path, Some(key.clone())).unwrap();
		assert_eq!(reloaded.android_id, identity.android_id);
		assert_eq!(reloaded.device_id, identity.device_id);

		let updated = DeviceIdentity::update_android_id_with(&db_path, "abcdef0123456789", Some(key.clone())).unwrap();
		assert_eq!(updated.android_id, "abcdef0123456789");
		let raw_android: String = raw_conn
			.query_row("SELECT android_id FROM device_identity WHERE id = 1", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&raw_android));

		let switched = DeviceIdentity::set_spoof_with(&db_path, "sailfish", Some(key)).unwrap();
		assert_eq!(switched.android_id, "abcdef0123456789");

		let blinded = DeviceIdentity::load_or_create_with(&db_path, None).unwrap();
		assert!(crypto::is_encrypted(&blinded.android_id));
	}
}
