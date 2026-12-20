use anyhow::{Context, Result, bail};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use kem::{Decapsulate, Encapsulate};
use ml_kem::array::Array;
use ml_kem::{EncodedSizeUser, KemCore, MlKem1024};
use rand_core::{CryptoRng, Error as RngError, RngCore};
use rusqlite::{params, types::ValueRef, Connection};
use serde::{Deserialize, Serialize};
use sha3::Sha3_256;
use std::fmt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use zeroize::Zeroizing;

type Dk1024 = <MlKem1024 as KemCore>::DecapsulationKey;

pub const VAULT_VERSION: i32 = 1;
pub const FIELD_PREFIX: &str = "pqc1:";
pub const HKDF_INFO: &[u8] = b"gp-re-vault-v1";
pub const SALT_LEN: usize = 32;
pub const NONCE_LEN: usize = 24;
pub const KEY_LEN: usize = 32;
pub const TAG_LEN: usize = 16;
pub const MLKEM_EK_LEN: usize = 1568;
pub const MLKEM_DK_LEN: usize = 3168;
pub const MLKEM_CT_LEN: usize = 1568;
pub const MLKEM_SS_LEN: usize = 32;

static ACTIVE_VAULT_KEY: OnceLock<Mutex<Option<VaultKey>>> = OnceLock::new();

fn active_key_slot() -> &'static Mutex<Option<VaultKey>> {
	ACTIVE_VAULT_KEY.get_or_init(|| Mutex::new(None))
}

pub fn set_active_vault_key(key: Option<VaultKey>) {
	let mut guard = active_key_slot().lock().unwrap_or_else(|e| e.into_inner());
	*guard = key;
}

pub fn active_vault_key() -> Option<VaultKey> {
	active_key_slot()
		.lock()
		.unwrap_or_else(|e| e.into_inner())
		.clone()
}

struct OsRng;

impl RngCore for OsRng {
	fn next_u32(&mut self) -> u32 {
		let mut buf = [0u8; 4];
		self.fill_bytes(&mut buf);
		u32::from_le_bytes(buf)
	}

	fn next_u64(&mut self) -> u64 {
		let mut buf = [0u8; 8];
		self.fill_bytes(&mut buf);
		u64::from_le_bytes(buf)
	}

	fn fill_bytes(&mut self, dest: &mut [u8]) {
		getrandom::getrandom(dest).expect("OS CSPRNG failure while filling random bytes");
	}

	fn try_fill_bytes(&mut self, dest: &mut [u8]) -> std::result::Result<(), RngError> {
		getrandom::getrandom(dest).map_err(RngError::from)
	}
}

impl CryptoRng for OsRng {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LockMode {
	Pin,
	Password,
}

impl LockMode {
	pub fn as_str(&self) -> &'static str {
		match self {
			LockMode::Pin => "pin",
			LockMode::Password => "password",
		}
	}

	pub fn parse(value: &str) -> Option<Self> {
		match value.trim().to_ascii_lowercase().as_str() {
			"pin" => Some(LockMode::Pin),
			"password" => Some(LockMode::Password),
			_ => None,
		}
	}
}

impl fmt::Display for LockMode {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

#[derive(Clone)]
pub struct VaultKey(Zeroizing<[u8; KEY_LEN]>);

impl VaultKey {
	pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
		if bytes.len() != KEY_LEN {
			bail!("Vault key must be exactly {} bytes", KEY_LEN);
		}
		let mut arr = [0u8; KEY_LEN];
		arr.copy_from_slice(bytes);
		Ok(Self(Zeroizing::new(arr)))
	}

	pub fn random() -> Self {
		let mut arr = [0u8; KEY_LEN];
		OsRng.fill_bytes(&mut arr);
		Self(Zeroizing::new(arr))
	}

	pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
		&self.0
	}
}

impl PartialEq for VaultKey {
	fn eq(&self, other: &Self) -> bool {
		self.0.as_slice() == other.0.as_slice()
	}
}

impl fmt::Debug for VaultKey {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("VaultKey(***)")
	}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultMeta {
	pub version: i32,
	pub enabled: bool,
	pub lock_mode: LockMode,
	pub timeout_sec: i64,
	pub argon2_m_kib: i32,
	pub argon2_t_cost: i32,
	pub argon2_p_cost: i32,
	pub salt: Vec<u8>,
	pub ml_kem_ek: Vec<u8>,
	pub ml_kem_ct: Vec<u8>,
	pub wrapped_dk_nonce: Vec<u8>,
	pub wrapped_dk: Vec<u8>,
	pub wrapped_dek_nonce: Vec<u8>,
	pub wrapped_dek: Vec<u8>,
	pub failed_attempts: i32,
	pub lockout_until: i64,
	pub updated_at: i64,
}

impl VaultMeta {
	pub fn lock_mode_from_row(&self) -> LockMode {
		LockMode::parse(&self.lock_mode.to_string()).unwrap_or(LockMode::Password)
	}
}

pub fn argon2_params(mode: LockMode) -> (u32, u32, u32) {
	match mode {
		LockMode::Pin => (131_072, 4, 4),
		LockMode::Password => (65_536, 3, 4),
	}
}

fn derive_kek(mode: LockMode, secret: &str, salt: &[u8]) -> Result<Zeroizing<[u8; KEY_LEN]>> {
	let (m_cost, t_cost, p_cost) = argon2_params(mode);
	let params = Params::new(m_cost, t_cost, p_cost, Some(KEY_LEN))
		.map_err(|e| anyhow::anyhow!("Invalid Argon2id parameters: {e:?}"))?;
	let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
	let mut out = [0u8; KEY_LEN];
	argon2
		.hash_password_into(secret.as_bytes(), salt, &mut out)
		.map_err(|e| anyhow::anyhow!("Argon2id derivation failed: {e:?}"))?;
	Ok(Zeroizing::new(out))
}

fn derive_mwk(shared_secret: &[u8], kek: &[u8; KEY_LEN], salt: &[u8]) -> Result<[u8; KEY_LEN]> {
	let mut ikm = Vec::with_capacity(shared_secret.len() + kek.len());
	ikm.extend_from_slice(shared_secret);
	ikm.extend_from_slice(kek);
	let hk = Hkdf::<Sha3_256>::new(Some(salt), &ikm);
	let mut okm = [0u8; KEY_LEN];
	hk.expand(HKDF_INFO, &mut okm)
		.map_err(|e| anyhow::anyhow!("HKDF-SHA3-256 expand failed: {e:?}"))?;
	Ok(okm)
}

fn xchacha_cipher(key: &[u8; KEY_LEN]) -> Result<XChaCha20Poly1305> {
	XChaCha20Poly1305::new_from_slice(key)
		.map_err(|e| anyhow::anyhow!("Invalid XChaCha20-Poly1305 key: {e:?}"))
}

fn vault_aad(column: &str) -> String {
	format!("gp-re:vault_meta:{}:1", column)
}

fn seal_blob(key: &[u8; KEY_LEN], aad: &str, plaintext: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
	let mut nonce = [0u8; NONCE_LEN];
	OsRng.fill_bytes(&mut nonce);
	let cipher = xchacha_cipher(key)?;
	let blob = cipher
		.encrypt(
			&XNonce::from_slice(&nonce),
			Payload { msg: plaintext, aad: aad.as_bytes() },
		)
		.map_err(|e| anyhow::anyhow!("XChaCha20-Poly1305 sealing failed: {e:?}"))?;
	Ok((nonce.to_vec(), blob))
}

fn open_blob(key: &[u8; KEY_LEN], nonce: &[u8], aad: &str, blob: &[u8]) -> Result<Vec<u8>> {
	if nonce.len() != NONCE_LEN {
		bail!("Nonce must be exactly {} bytes", NONCE_LEN);
	}
	let cipher = xchacha_cipher(key)?;
	cipher
		.decrypt(
			&XNonce::from_slice(nonce),
			Payload { msg: blob, aad: aad.as_bytes() },
		)
		.map_err(|e| anyhow::anyhow!("XChaCha20-Poly1305 opening failed: {e:?}"))
}

pub fn create_vault(secret: &str, mode: LockMode) -> Result<(VaultMeta, VaultKey)> {
	let mut salt = [0u8; SALT_LEN];
	OsRng.fill_bytes(&mut salt);

	let kek = derive_kek(mode, secret, &salt)?;
	let (dk, ek) = MlKem1024::generate(&mut OsRng);
	let (ct, ss) = ek
		.encapsulate(&mut OsRng)
		.map_err(|e| anyhow::anyhow!("ML-KEM-1024 encapsulation failed: {e:?}"))?;
	let dek = VaultKey::random();
	let mwk = derive_mwk(ss.as_slice(), &*kek, &salt)?;

	let dk_bytes = dk.as_bytes().as_slice().to_vec();
	let (wrapped_dk_nonce, wrapped_dk) =
		seal_blob(&*kek, &vault_aad("wrapped_dk"), &dk_bytes)?;
	let (wrapped_dek_nonce, wrapped_dek) =
		seal_blob(&mwk, &vault_aad("wrapped_dek"), dek.as_bytes())?;

	let (m_cost, t_cost, p_cost) = argon2_params(mode);
	let now = unix_now();

	let meta = VaultMeta {
		version: VAULT_VERSION,
		enabled: true,
		lock_mode: mode,
		timeout_sec: 120,
		argon2_m_kib: m_cost as i32,
		argon2_t_cost: t_cost as i32,
		argon2_p_cost: p_cost as i32,
		salt: salt.to_vec(),
		ml_kem_ek: ek.as_bytes().as_slice().to_vec(),
		ml_kem_ct: ct.as_slice().to_vec(),
		wrapped_dk_nonce,
		wrapped_dk,
		wrapped_dek_nonce,
		wrapped_dek,
		failed_attempts: 0,
		lockout_until: 0,
		updated_at: now,
	};

	Ok((meta, dek))
}

fn unwrap_dek(meta: &VaultMeta, secret: &str) -> Result<VaultKey> {
	let mode = LockMode::parse(&meta.lock_mode.to_string()).unwrap_or(LockMode::Password);
	if meta.salt.len() != SALT_LEN {
		bail!("Vault salt must be {} bytes", SALT_LEN);
	}
	let kek = derive_kek(mode, secret, &meta.salt)?;

	let dk_bytes = open_blob(&*kek, &meta.wrapped_dk_nonce, &vault_aad("wrapped_dk"), &meta.wrapped_dk)?;
	if dk_bytes.len() != MLKEM_DK_LEN {
		bail!("Unwrapped KEM decapsulation key has unexpected length {}", dk_bytes.len());
	}
	let dk_ref: &Array<u8, <Dk1024 as EncodedSizeUser>::EncodedSize> = dk_bytes
		.as_slice()
		.try_into()
		.map_err(|_| anyhow::anyhow!("Invalid ML-KEM-1024 decapsulation key encoding"))?;
	let dk = Dk1024::from_bytes(dk_ref);
	let ct_ref: &Array<u8, <MlKem1024 as KemCore>::CiphertextSize> = meta
		.ml_kem_ct
		.as_slice()
		.try_into()
		.map_err(|_| anyhow::anyhow!("Invalid ML-KEM-1024 ciphertext encoding"))?;
	let ss = dk
		.decapsulate(ct_ref)
		.map_err(|e| anyhow::anyhow!("ML-KEM-1024 decapsulation failed: {e:?}"))?;

	let mwk = derive_mwk(ss.as_slice(), &*kek, &meta.salt)?;
	let dek_bytes = open_blob(&mwk, &meta.wrapped_dek_nonce, &vault_aad("wrapped_dek"), &meta.wrapped_dek)?;
	VaultKey::from_bytes(&dek_bytes)
}

pub fn unlock_vault(meta: &VaultMeta, secret: &str) -> Result<VaultKey> {
	unwrap_dek(meta, secret)
}

pub fn rewrap_vault(
	meta: &mut VaultMeta,
	secret: &str,
	new_mode: LockMode,
	new_secret: &str,
) -> Result<VaultKey> {
	let dek = unwrap_dek(meta, secret)?;

	let mut salt = [0u8; SALT_LEN];
	OsRng.fill_bytes(&mut salt);
	let new_kek = derive_kek(new_mode, new_secret, &salt)?;
	let (dk, ek) = MlKem1024::generate(&mut OsRng);
	let (ct, ss) = ek
		.encapsulate(&mut OsRng)
		.map_err(|e| anyhow::anyhow!("ML-KEM-1024 encapsulation failed: {e:?}"))?;
	let mwk = derive_mwk(ss.as_slice(), &*new_kek, &salt)?;

	let dk_bytes = dk.as_bytes().as_slice().to_vec();
	let (wrapped_dk_nonce, wrapped_dk) =
		seal_blob(&*new_kek, &vault_aad("wrapped_dk"), &dk_bytes)?;
	let (wrapped_dek_nonce, wrapped_dek) =
		seal_blob(&mwk, &vault_aad("wrapped_dek"), dek.as_bytes())?;

	let (m_cost, t_cost, p_cost) = argon2_params(new_mode);
	meta.version = VAULT_VERSION;
	meta.enabled = true;
	meta.lock_mode = new_mode;
	meta.argon2_m_kib = m_cost as i32;
	meta.argon2_t_cost = t_cost as i32;
	meta.argon2_p_cost = p_cost as i32;
	meta.salt = salt.to_vec();
	meta.ml_kem_ek = ek.as_bytes().as_slice().to_vec();
	meta.ml_kem_ct = ct.as_slice().to_vec();
	meta.wrapped_dk_nonce = wrapped_dk_nonce;
	meta.wrapped_dk = wrapped_dk;
	meta.wrapped_dek_nonce = wrapped_dek_nonce;
	meta.wrapped_dek = wrapped_dek;
	meta.failed_attempts = 0;
	meta.lockout_until = 0;
	meta.updated_at = unix_now();

	Ok(dek)
}

pub fn is_encrypted(s: &str) -> bool {
	s.starts_with(FIELD_PREFIX)
}

pub fn field_aad(table: &str, column: &str, row_id: &str) -> String {
	format!("gp-re:v1:{}:{}:{}", table, column, row_id)
}

pub fn encrypt_field(key: &VaultKey, aad: &str, plaintext: &str) -> Result<String> {
	let mut nonce = [0u8; NONCE_LEN];
	OsRng.fill_bytes(&mut nonce);
	let cipher = xchacha_cipher(key.as_bytes())?;
	let blob = cipher
		.encrypt(
			&XNonce::from_slice(&nonce),
			Payload { msg: plaintext.as_bytes(), aad: aad.as_bytes() },
		)
		.map_err(|e| anyhow::anyhow!("Field encryption failed: {e:?}"))?;
	let mut joined = Vec::with_capacity(NONCE_LEN + blob.len());
	joined.extend_from_slice(&nonce);
	joined.extend_from_slice(&blob);
	let mut out = String::from(FIELD_PREFIX);
	out.push_str(&URL_SAFE_NO_PAD.encode(&joined));
	Ok(out)
}

pub fn decrypt_field(key: &VaultKey, aad: &str, stored: &str) -> Result<String> {
	let Some(rest) = stored.strip_prefix(FIELD_PREFIX) else {
		return Ok(stored.to_string());
	};
	let raw = URL_SAFE_NO_PAD.decode(rest).context("Invalid base64url field ciphertext")?;
	if raw.len() < NONCE_LEN + TAG_LEN {
		bail!("Encrypted field is too short");
	}
	let (nonce, blob) = raw.split_at(NONCE_LEN);
	let cipher = xchacha_cipher(key.as_bytes())?;
	let plaintext = cipher
		.decrypt(
			&XNonce::from_slice(nonce),
			Payload { msg: blob, aad: aad.as_bytes() },
		)
		.map_err(|e| anyhow::anyhow!("Field decryption failed (wrong key, AAD, or tampered ciphertext): {e:?}"))?;
	String::from_utf8(plaintext).context("Decrypted field is not valid UTF-8")
}

pub fn encrypt_field_opt(
	key: Option<&VaultKey>,
	aad: &str,
	plaintext: Option<&str>,
) -> Result<Option<String>> {
	match (key, plaintext) {
		(Some(k), Some(p)) => Ok(Some(encrypt_field(k, aad, p)?)),
		_ => Ok(plaintext.map(|s| s.to_string())),
	}
}

pub fn decrypt_field_opt(
	key: Option<&VaultKey>,
	aad: &str,
	stored: Option<String>,
) -> Result<Option<String>> {
	match (key, stored) {
		(Some(k), Some(s)) if is_encrypted(&s) => {
			Ok(Some(decrypt_field(&k, aad, &s)?))
		}
		(_, Some(s)) => Ok(Some(s)),
		(_, None) => Ok(None),
	}
}

pub fn ensure_vault_table(conn: &Connection) -> Result<()> {
	conn.execute_batch(
		"CREATE TABLE IF NOT EXISTS vault_meta (
			id INTEGER PRIMARY KEY CHECK (id = 1),
			version INTEGER NOT NULL,
			enabled INTEGER NOT NULL DEFAULT 0,
			lock_mode TEXT NOT NULL,
			timeout_sec INTEGER NOT NULL DEFAULT 120,
			argon2_m_kib INTEGER NOT NULL,
			argon2_t_cost INTEGER NOT NULL,
			argon2_p_cost INTEGER NOT NULL,
			salt BLOB NOT NULL,
			ml_kem_ek BLOB NOT NULL,
			ml_kem_ct BLOB NOT NULL,
			wrapped_dk_nonce BLOB NOT NULL,
			wrapped_dk BLOB NOT NULL,
			wrapped_dek_nonce BLOB NOT NULL,
			wrapped_dek BLOB NOT NULL,
			failed_attempts INTEGER NOT NULL DEFAULT 0,
			lockout_until INTEGER NOT NULL DEFAULT 0,
			updated_at INTEGER NOT NULL
		);",
	)?;
	Ok(())
}

pub fn load_vault_meta(conn: &Connection) -> Result<Option<VaultMeta>> {
	ensure_vault_table(conn)?;
	let mut stmt = conn.prepare(
		"SELECT version, enabled, lock_mode, timeout_sec, argon2_m_kib, argon2_t_cost, argon2_p_cost,
		        salt, ml_kem_ek, ml_kem_ct, wrapped_dk_nonce, wrapped_dk, wrapped_dek_nonce, wrapped_dek,
		        failed_attempts, lockout_until, updated_at
		 FROM vault_meta
		 WHERE id = 1",
	)?;
	let result = stmt.query_row([], |row| {
		let mode_str: String = row.get(2)?;
		Ok(VaultMeta {
			version: row.get(0)?,
			enabled: row.get::<_, i32>(1)? != 0,
			lock_mode: LockMode::parse(&mode_str).unwrap_or(LockMode::Password),
			timeout_sec: row.get(3)?,
			argon2_m_kib: row.get(4)?,
			argon2_t_cost: row.get(5)?,
			argon2_p_cost: row.get(6)?,
			salt: row.get(7)?,
			ml_kem_ek: row.get(8)?,
			ml_kem_ct: row.get(9)?,
			wrapped_dk_nonce: row.get(10)?,
			wrapped_dk: row.get(11)?,
			wrapped_dek_nonce: row.get(12)?,
			wrapped_dek: row.get(13)?,
			failed_attempts: row.get(14)?,
			lockout_until: row.get(15)?,
			updated_at: row.get(16)?,
		})
	});
	match result {
		Ok(meta) => Ok(Some(meta)),
		Err(_) => Ok(None),
	}
}

pub fn save_vault_meta(conn: &Connection, meta: &VaultMeta) -> Result<()> {
	ensure_vault_table(conn)?;
	conn.execute(
		"INSERT OR REPLACE INTO vault_meta (
			id, version, enabled, lock_mode, timeout_sec, argon2_m_kib, argon2_t_cost, argon2_p_cost,
			salt, ml_kem_ek, ml_kem_ct, wrapped_dk_nonce, wrapped_dk, wrapped_dek_nonce, wrapped_dek,
			failed_attempts, lockout_until, updated_at
		) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
		params![
			meta.version,
			if meta.enabled { 1i32 } else { 0i32 },
			meta.lock_mode.to_string(),
			meta.timeout_sec,
			meta.argon2_m_kib,
			meta.argon2_t_cost,
			meta.argon2_p_cost,
			meta.salt,
			meta.ml_kem_ek,
			meta.ml_kem_ct,
			meta.wrapped_dk_nonce,
			meta.wrapped_dk,
			meta.wrapped_dek_nonce,
			meta.wrapped_dek,
			meta.failed_attempts,
			meta.lockout_until,
			meta.updated_at,
		],
	)?;
	Ok(())
}

pub fn clear_vault_meta(conn: &Connection) -> Result<()> {
	ensure_vault_table(conn)?;
	conn.execute("DELETE FROM vault_meta WHERE id = 1", [])?;
	Ok(())
}

pub fn unix_now() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|d| d.as_secs() as i64)
		.unwrap_or(0)
}

fn value_ref_to_string(v: ValueRef) -> Option<String> {
	match v {
		ValueRef::Null => None,
		ValueRef::Text(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
		ValueRef::Integer(n) => Some(n.to_string()),
		ValueRef::Real(f) => Some(format!("{}", f)),
		ValueRef::Blob(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
	}
}

struct ColumnMigration {
	table: &'static str,
	pk: &'static str,
	columns: &'static [&'static str],
}

const COLUMN_MIGRATIONS: &[ColumnMigration] = &[
	ColumnMigration {
		table: "accounts",
		pk: "id",
		columns: &[
			"email",
			"display_name",
			"avatar_url",
			"account_id",
			"access_token",
			"refresh_token",
			"label",
		],
	},
	ColumnMigration {
		table: "oauth_tokens",
		pk: "id",
		columns: &["access_token", "refresh_token"],
	},
	ColumnMigration {
		table: "backup_queue",
		pk: "id",
		columns: &["local_path", "resume_url", "error_message"],
	},
	ColumnMigration {
		table: "media_items",
		pk: "id",
		columns: &["description", "product_url", "filename", "latitude", "longitude"],
	},
	ColumnMigration {
		table: "collections",
		pk: "id",
		columns: &["name", "cover_url"],
	},
	ColumnMigration {
		table: "device_identity",
		pk: "id",
		columns: &["android_id"],
	},
];

const SENSITIVE_SETTINGS_KEYS: &[&str] = &["checkin_security_token", "checkin_digest", "email"];

pub fn settings_key_is_sensitive(key: &str) -> bool {
	SENSITIVE_SETTINGS_KEYS.contains(&key) || key.starts_with("sync_token_")
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
	let count: i64 = conn.query_row(
		"SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
		params![table],
		|r| r.get(0),
	)?;
	Ok(count > 0)
}

fn migrate_column_table(
	tx: &Connection,
	key: Option<&VaultKey>,
	mig: &ColumnMigration,
	encrypt: bool,
) -> Result<usize> {
	if !table_exists(tx, mig.table)? {
		return Ok(0);
	}
	let Some(k) = key else {
		return Ok(0);
	};

	let col_list = mig.columns.join(", ");
	let select_sql = format!(
		"SELECT {}, {} FROM {}",
		mig.pk, col_list, mig.table
	);
	let mut rows: Vec<(String, Vec<(usize, String)>)> = Vec::new();
	{
		let mut stmt = tx.prepare(&select_sql)?;
		let mapped = stmt.query_map([], |row| {
			let pk_text = value_ref_to_string(row.get_ref(0)?).unwrap_or_default();
			let mut cells = Vec::new();
			for (idx, _) in mig.columns.iter().enumerate() {
				if let Some(s) = value_ref_to_string(row.get_ref(idx + 1)?) {
					cells.push((idx, s));
				}
			}
			Ok((pk_text, cells))
		})?;
		for r in mapped {
			rows.push(r?);
		}
	}

	let mut updated = 0usize;
	for (pk_text, cells) in &rows {
		for (idx, value) in cells {
			let column = mig.columns[*idx];
			let aad = field_aad(mig.table, column, pk_text);
			let next = if encrypt {
				if is_encrypted(value) {
					continue;
				}
				encrypt_field(k, &aad, value)?
			} else {
				if !is_encrypted(value) {
					continue;
				}
				decrypt_field(k, &aad, value)?
			};
			if next == *value {
				continue;
			}
			let update_sql = format!(
				"UPDATE {} SET {} = ?1 WHERE {} = ?2",
				mig.table, column, mig.pk
			);
			tx.execute(&update_sql, params![next, pk_text])?;
			updated += 1;
		}
	}
	Ok(updated)
}

fn migrate_settings_table(
	tx: &Connection,
	key: Option<&VaultKey>,
	encrypt: bool,
) -> Result<usize> {
	if !table_exists(tx, "settings")? {
		return Ok(0);
	}
	let Some(k) = key else {
		return Ok(0);
	};
	let mut rows: Vec<(String, String)> = Vec::new();
	{
		let mut stmt = tx.prepare("SELECT key, value FROM settings")?;
		let mapped = stmt.query_map([], |row| {
			Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
		})?;
		for r in mapped {
			rows.push(r?);
		}
	}
	let mut updated = 0usize;
	for (setting_key, value) in &rows {
		if !settings_key_is_sensitive(setting_key) {
			continue;
		}
		let aad = field_aad("settings", setting_key, setting_key);
		let next = if encrypt {
			if is_encrypted(value) {
				continue;
			}
			encrypt_field(k, &aad, value)?
		} else {
			if !is_encrypted(value) {
				continue;
			}
			decrypt_field(k, &aad, value)?
		};
		tx.execute(
			"UPDATE settings SET value = ?1 WHERE key = ?2",
			params![next, setting_key],
		)?;
		updated += 1;
	}
	Ok(updated)
}

pub fn migrate_encrypt_all(db_path: &Path, key: &VaultKey) -> Result<usize> {
	let mut conn = Connection::open(db_path)?;
	conn.busy_timeout(std::time::Duration::from_millis(5000))?;
	let tx = conn.transaction()?;
	let mut total = 0usize;
	for mig in COLUMN_MIGRATIONS {
		total += migrate_column_table(&tx, Some(key), mig, true)?;
	}
	total += migrate_settings_table(&tx, Some(key), true)?;
	tx.commit()?;
	Ok(total)
}

pub fn migrate_decrypt_all(db_path: &Path, key: &VaultKey) -> Result<usize> {
	let mut conn = Connection::open(db_path)?;
	conn.busy_timeout(std::time::Duration::from_millis(5000))?;
	let tx = conn.transaction()?;
	let mut total = 0usize;
	for mig in COLUMN_MIGRATIONS {
		total += migrate_column_table(&tx, Some(key), mig, false)?;
	}
	total += migrate_settings_table(&tx, Some(key), false)?;
	tx.commit()?;
	Ok(total)
}

#[cfg(test)]
mod tests {
	use super::*;
	use tempfile::TempDir;

	fn temp_db_with_schema() -> (TempDir, std::path::PathBuf) {
		let dir = TempDir::new().unwrap();
		let path = dir.path().join("vault-test.db");
		let conn = Connection::open(&path).unwrap();
		conn.execute_batch(
			"CREATE TABLE accounts (
				id TEXT PRIMARY KEY,
				email TEXT NOT NULL UNIQUE,
				display_name TEXT,
				avatar_url TEXT,
				account_id TEXT,
				access_token TEXT NOT NULL,
				refresh_token TEXT,
				expires_at INTEGER,
				added_at INTEGER NOT NULL,
				is_active INTEGER NOT NULL DEFAULT 0,
				label TEXT,
				backup_enabled INTEGER NOT NULL DEFAULT 1,
				backup_quality TEXT NOT NULL DEFAULT 'original'
			);
			CREATE TABLE oauth_tokens (
				id INTEGER PRIMARY KEY,
				access_token TEXT NOT NULL,
				refresh_token TEXT,
				expires_at INTEGER,
				account_id TEXT
			);
			CREATE TABLE backup_queue (
				id INTEGER PRIMARY KEY AUTOINCREMENT,
				local_path TEXT NOT NULL,
				upload_id TEXT,
				status TEXT DEFAULT 'pending',
				created_at INTEGER,
				updated_at INTEGER,
				error_message TEXT,
				sort_order INTEGER DEFAULT 0,
				resume_url TEXT,
				sha1_b64 TEXT
			);
			CREATE TABLE settings (
				key TEXT PRIMARY KEY,
				value TEXT NOT NULL
			);
			CREATE TABLE media_items (
				id TEXT PRIMARY KEY,
				description TEXT,
				product_url TEXT,
				width INTEGER,
				height INTEGER,
				timestamp INTEGER,
				latitude REAL,
				longitude REAL,
				filename TEXT,
				mime_type TEXT,
				size INTEGER,
				favorite INTEGER DEFAULT 0,
				trashed INTEGER DEFAULT 0,
				media_key TEXT,
				dedup_key TEXT,
				synced_at INTEGER,
				quota_charged_bytes INTEGER,
				quota_exempt INTEGER
			);
			CREATE TABLE collections (
				id TEXT PRIMARY KEY,
				name TEXT NOT NULL,
				cover_item_id TEXT,
				item_count INTEGER DEFAULT 0,
				created_at INTEGER,
				updated_at INTEGER,
				cover_url TEXT
			);
			CREATE TABLE device_identity (
				id INTEGER PRIMARY KEY,
				device_id TEXT NOT NULL,
				android_id TEXT NOT NULL,
				spoof TEXT NOT NULL
			);",
		)
		.unwrap();
		(dir, path)
	}

	#[test]
	fn field_encrypt_decrypt_roundtrip() {
		let key = VaultKey::random();
		let aad = field_aad("accounts", "email", "acct-1");
		let plaintext = "someone@example.com";
		let stored = encrypt_field(&key, &aad, plaintext).unwrap();
		assert!(is_encrypted(&stored));
		assert!(stored.starts_with("pqc1:"));
		let restored = decrypt_field(&key, &aad, &stored).unwrap();
		assert_eq!(restored, plaintext);
	}

	#[test]
	fn field_encryption_is_nondeterministic() {
		let key = VaultKey::random();
		let aad = field_aad("accounts", "email", "acct-1");
		let a = encrypt_field(&key, &aad, "same@example.com").unwrap();
		let b = encrypt_field(&key, &aad, "same@example.com").unwrap();
		assert_ne!(a, b);
		assert_eq!(decrypt_field(&key, &aad, &a).unwrap(), "same@example.com");
		assert_eq!(decrypt_field(&key, &aad, &b).unwrap(), "same@example.com");
	}

	#[test]
	fn field_wrong_aad_fails() {
		let key = VaultKey::random();
		let stored = encrypt_field(&key, &field_aad("accounts", "email", "r1"), "x@y.com").unwrap();
		let bad = decrypt_field(&key, &field_aad("accounts", "email", "r2"), &stored);
		assert!(bad.is_err());
	}

	#[test]
	fn field_wrong_key_fails() {
		let key_a = VaultKey::random();
		let key_b = VaultKey::random();
		let stored = encrypt_field(&key_a, &field_aad("t", "c", "r"), "secret").unwrap();
		assert!(decrypt_field(&key_b, &field_aad("t", "c", "r"), &stored).is_err());
	}

	#[test]
	fn decrypt_field_passes_through_plaintext() {
		let key = VaultKey::random();
		let out = decrypt_field(&key, &field_aad("t", "c", "r"), "plain value").unwrap();
		assert_eq!(out, "plain value");
	}

	#[test]
	fn lock_mode_parse_roundtrip() {
		assert_eq!(LockMode::parse("pin"), Some(LockMode::Pin));
		assert_eq!(LockMode::parse("password"), Some(LockMode::Password));
		assert_eq!(LockMode::parse("PIN"), Some(LockMode::Pin));
		assert_eq!(LockMode::parse("bogus"), None);
		assert_eq!(LockMode::Pin.as_str(), "pin");
		assert_eq!(LockMode::Password.as_str(), "password");
	}

	#[test]
	fn mlkem_key_sizes_match_spec() {
		let (dk, ek) = MlKem1024::generate(&mut OsRng);
		let ek_bytes = ek.as_bytes().as_slice().to_vec();
		let dk_bytes = dk.as_bytes().as_slice().to_vec();
		assert_eq!(ek_bytes.len(), MLKEM_EK_LEN);
		assert_eq!(dk_bytes.len(), MLKEM_DK_LEN);
		let (ct, ss) = ek.encapsulate(&mut OsRng).unwrap();
		assert_eq!(ct.as_slice().len(), MLKEM_CT_LEN);
		assert_eq!(ss.as_slice().len(), MLKEM_SS_LEN);
	}

	#[test]
	fn vault_create_unlock_roundtrip() {
		let (meta, dek) = create_vault("correct horse battery staple", LockMode::Password).unwrap();
		assert!(meta.enabled);
		assert_eq!(meta.ml_kem_ek.len(), MLKEM_EK_LEN);
		assert_eq!(meta.ml_kem_ct.len(), MLKEM_CT_LEN);
		assert_eq!(meta.salt.len(), SALT_LEN);
		assert_eq!(meta.argon2_m_kib, 65_536);
		assert_eq!(meta.argon2_t_cost, 3);
		assert_eq!(meta.argon2_p_cost, 4);

		let unlocked = unlock_vault(&meta, "correct horse battery staple").unwrap();
		assert_eq!(unlocked, dek);

		let wrong = unlock_vault(&meta, "wrong horse battery staple");
		assert!(wrong.is_err());
	}

	#[test]
	fn vault_pin_mode_uses_stronger_params() {
		let (meta, _dek) = create_vault("123456", LockMode::Pin).unwrap();
		assert_eq!(meta.argon2_m_kib, 131_072);
		assert_eq!(meta.argon2_t_cost, 4);
		let unlocked = unlock_vault(&meta, "123456").unwrap();
		assert!(unlocked.as_bytes().iter().any(|b| *b != 0));
	}

	#[test]
	fn vault_rewrap_changes_wrapping_without_dek_change() {
		let (mut meta, dek) = create_vault("old-secret-value", LockMode::Password).unwrap();
		let rewrapped = rewrap_vault(&mut meta, "old-secret-value", LockMode::Pin, "654321").unwrap();
		assert_eq!(rewrapped, dek);
		let unlocked = unlock_vault(&meta, "654321").unwrap();
		assert_eq!(unlocked, dek);
		assert!(unlock_vault(&meta, "old-secret-value").is_err());
		assert_eq!(meta.lock_mode, LockMode::Pin);
		assert_eq!(meta.argon2_m_kib, 131_072);
	}

	#[test]
	fn vault_meta_persistence_roundtrip() {
		let (dir, path) = temp_db_with_schema();
		let _ = dir;
		let conn = Connection::open(&path).unwrap();
		let (meta, _dek) = create_vault("persist-me", LockMode::Password).unwrap();
		save_vault_meta(&conn, &meta).unwrap();
		let loaded = load_vault_meta(&conn).unwrap().expect("meta row");
		assert_eq!(loaded.ml_kem_ek, meta.ml_kem_ek);
		assert_eq!(loaded.wrapped_dk, meta.wrapped_dk);
		assert_eq!(loaded.lock_mode, LockMode::Password);
		assert!(loaded.enabled);
		let unlocked = unlock_vault(&loaded, "persist-me").unwrap();
		let _ = unlocked;
		clear_vault_meta(&conn).unwrap();
		assert!(load_vault_meta(&conn).unwrap().is_none());
	}

	#[test]
	fn migrate_encrypt_decrypt_roundtrip() {
		let (_dir, path) = temp_db_with_schema();
		{
			let conn = Connection::open(&path).unwrap();
			conn.execute(
				"INSERT INTO accounts (id, email, display_name, avatar_url, account_id, access_token, refresh_token, expires_at, added_at, is_active, label, backup_enabled, backup_quality)
				 VALUES ('a1', 'first@example.com', 'First', 'https://ava', '123', 'ya29.first', 'aas_et/first', 1893456000, 100, 1, 'Work', 1, 'original')",
				[],
			).unwrap();
			conn.execute(
				"INSERT INTO oauth_tokens (id, access_token, refresh_token, expires_at, account_id)
				 VALUES (1, 'ya29.first', 'aas_et/first', 1893456000, '123')",
				[],
			).unwrap();
			conn.execute(
				"INSERT INTO settings (key, value) VALUES ('checkin_digest', 'digest-abc'), ('theme', 'dark'), ('sync_token_a1', 'tok-xyz')",
				[],
			).unwrap();
			conn.execute(
				"INSERT INTO backup_queue (local_path, status, created_at, updated_at, error_message, sort_order, resume_url, sha1_b64)
				 VALUES ('C:\\Users\\akshay\\Pictures\\a.jpg', 'failed', 1, 2, 'boom from path', 1, 'https://resume', 'sha')",
				[],
			).unwrap();
			conn.execute(
				"INSERT INTO media_items (id, description, product_url, width, height, timestamp, latitude, longitude, filename, mime_type, size, favorite, trashed, media_key, dedup_key, synced_at, quota_charged_bytes, quota_exempt)
				 VALUES ('m1', 'Sunset beach', 'https://lh3.googleusercontent.com/abc', 100, 200, 500, 37.5, -122.25, 'sunset.jpg', 'image/jpeg', 1000, 0, 0, 'key', 'dedup', 9, 100, 0)",
				[],
			).unwrap();
			conn.execute(
				"INSERT INTO collections (id, name, cover_item_id, item_count, created_at, updated_at, cover_url)
				 VALUES ('c1', 'Trips', 'm1', 1, 1, 2, 'https://lh3.googleusercontent.com/cover')",
				[],
			).unwrap();
			conn.execute(
				"INSERT INTO device_identity (id, device_id, android_id, spoof) VALUES (1, 'dev', 'abcdef0123456789', 'marlin')",
				[],
			).unwrap();
		}

		let key = VaultKey::random();
		let encrypted_count = migrate_encrypt_all(&path, &key).unwrap();
		assert!(encrypted_count >= 15);

		{
			let conn = Connection::open(&path).unwrap();
			let email: String = conn
				.query_row("SELECT email FROM accounts WHERE id = 'a1'", [], |r| r.get(0))
				.unwrap();
			assert!(is_encrypted(&email));
			let theme: String = conn
				.query_row("SELECT value FROM settings WHERE key = 'theme'", [], |r| r.get(0))
				.unwrap();
			assert_eq!(theme, "dark");
			let digest: String = conn
				.query_row("SELECT value FROM settings WHERE key = 'checkin_digest'", [], |r| r.get(0))
				.unwrap();
			assert!(is_encrypted(&digest));
			let sync: String = conn
				.query_row("SELECT value FROM settings WHERE key = 'sync_token_a1'", [], |r| r.get(0))
				.unwrap();
			assert!(is_encrypted(&sync));
			let lat: String = conn
				.query_row("SELECT CAST(latitude AS TEXT) FROM media_items WHERE id = 'm1'", [], |r| r.get(0))
				.unwrap();
			assert!(is_encrypted(&lat));
			let android: String = conn
				.query_row("SELECT android_id FROM device_identity WHERE id = 1", [], |r| r.get(0))
				.unwrap();
			assert!(is_encrypted(&android));
		}

		let decrypted_count = migrate_decrypt_all(&path, &key).unwrap();
		assert!(decrypted_count >= 15);

		{
			let conn = Connection::open(&path).unwrap();
			let (email, name, token): (String, String, String) = conn
				.query_row(
					"SELECT email, display_name, access_token FROM accounts WHERE id = 'a1'",
					[],
					|r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
				)
				.unwrap();
			assert_eq!(email, "first@example.com");
			assert_eq!(name, "First");
			assert_eq!(token, "ya29.first");
			let (path_val, err): (String, Option<String>) = conn
				.query_row(
					"SELECT local_path, error_message FROM backup_queue WHERE id = 1",
					[],
					|r| Ok((r.get(0)?, r.get(1)?)),
				)
				.unwrap();
			assert_eq!(path_val, "C:\\Users\\akshay\\Pictures\\a.jpg");
			assert_eq!(err.as_deref(), Some("boom from path"));
			let (desc, fname): (Option<String>, Option<String>) = conn
				.query_row(
					"SELECT description, filename FROM media_items WHERE id = 'm1'",
					[],
					|r| Ok((r.get(0)?, r.get(1)?)),
				)
				.unwrap();
			assert_eq!(desc.as_deref(), Some("Sunset beach"));
			assert_eq!(fname.as_deref(), Some("sunset.jpg"));
			let lat: f64 = conn
				.query_row("SELECT latitude FROM media_items WHERE id = 'm1'", [], |r| r.get(0))
				.unwrap();
			assert!((lat - 37.5).abs() < 1e-9);
			let digest: String = conn
				.query_row("SELECT value FROM settings WHERE key = 'checkin_digest'", [], |r| r.get(0))
				.unwrap();
			assert_eq!(digest, "digest-abc");
			let android: String = conn
				.query_row("SELECT android_id FROM device_identity WHERE id = 1", [], |r| r.get(0))
				.unwrap();
			assert_eq!(android, "abcdef0123456789");
			let cover: String = conn
				.query_row("SELECT cover_url FROM collections WHERE id = 'c1'", [], |r| r.get(0))
				.unwrap();
			assert_eq!(cover, "https://lh3.googleusercontent.com/cover");
			let mirror: String = conn
				.query_row("SELECT access_token FROM oauth_tokens WHERE id = 1", [], |r| r.get(0))
				.unwrap();
			assert_eq!(mirror, "ya29.first");
		}
	}

	#[test]
	fn migrate_double_encrypt_is_idempotent() {
		let (_dir, path) = temp_db_with_schema();
		{
			let conn = Connection::open(&path).unwrap();
			conn.execute(
				"INSERT INTO collections (id, name, cover_item_id, item_count, created_at, updated_at, cover_url)
				 VALUES ('c1', 'Trips', NULL, 0, 1, 2, NULL)",
				[],
			).unwrap();
		}
		let key = VaultKey::random();
		migrate_encrypt_all(&path, &key).unwrap();
		let again = migrate_encrypt_all(&path, &key).unwrap();
		assert_eq!(again, 0);
		let back = migrate_decrypt_all(&path, &key).unwrap();
		assert_eq!(back, 1);
	}

	#[test]
	fn registry_set_clear_roundtrip() {
		set_active_vault_key(None);
		assert!(active_vault_key().is_none());
		let key = VaultKey::random();
		set_active_vault_key(Some(key.clone()));
		let got = active_vault_key().expect("registry key");
		assert_eq!(got, key);
		set_active_vault_key(None);
		assert!(active_vault_key().is_none());
	}
}