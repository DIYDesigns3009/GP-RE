use anyhow::{Context, Result};
use crate::auth::android_auth::{fetch_openid_profile, refresh, refresh_oauth2_endpoint, unix_now};
use crate::crypto::{self, VaultKey};
use crate::db::open_configured_connection;
use crate::device::DeviceIdentity;
use rusqlite::{params, types::ValueRef, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use uuid::Uuid;

pub mod android_auth;
pub mod embedded_login;

static INITIALIZED_AUTH_DBS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn default_backup_enabled() -> bool {
	true
}

fn default_backup_quality() -> String {
	"original".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredAccount {
	pub id: String,
	pub email: String,
	pub display_name: Option<String>,
	#[serde(default)]
	pub avatar_url: Option<String>,
	pub account_id: Option<String>,
	pub access_token: String,
	pub refresh_token: Option<String>,
	pub expires_at: Option<i64>,
	pub added_at: i64,
	pub is_active: bool,
	#[serde(default)]
	pub label: Option<String>,
	#[serde(default = "default_backup_enabled")]
	pub backup_enabled: bool,
	#[serde(default = "default_backup_quality")]
	pub backup_quality: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthTokens {
	pub email: Option<String>,
	pub display_name: Option<String>,
	pub avatar_url: Option<String>,
	pub access_token: String,
	pub refresh_token: Option<String>,
	pub expires_at: Option<i64>,
	pub account_id: Option<String>,
}

impl From<&StoredAccount> for AuthTokens {
	fn from(a: &StoredAccount) -> Self {
		Self {
			email: Some(a.email.clone()),
			display_name: a.display_name.clone(),
			avatar_url: a.avatar_url.clone(),
			access_token: a.access_token.clone(),
			refresh_token: a.refresh_token.clone(),
			expires_at: a.expires_at,
			account_id: a.account_id.clone(),
		}
	}
}

struct RawAccount {
	id: String,
	email: String,
	display_name: Option<String>,
	account_id: Option<String>,
	access_token: String,
	refresh_token: Option<String>,
	expires_at: Option<i64>,
	added_at: i64,
	is_active: bool,
	label: Option<String>,
	backup_enabled: bool,
	backup_quality: String,
	avatar_url: Option<String>,
}

fn read_text_or_int(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
	match row.get_ref(idx)? {
		ValueRef::Null => Ok(None),
		ValueRef::Text(bytes) => {
			let s = String::from_utf8_lossy(bytes).trim().to_string();
			Ok(if s.is_empty() { None } else { Some(s) })
		}
		ValueRef::Integer(n) => Ok(Some(n.to_string())),
		ValueRef::Real(f) => Ok(Some((f as i64).to_string())),
		ValueRef::Blob(_) => Ok(None),
	}
}

fn map_account_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawAccount> {
	Ok(RawAccount {
		id: row.get(0)?,
		email: read_text_or_int(row, 1)?.unwrap_or_default(),
		display_name: read_text_or_int(row, 2)?,
		account_id: read_text_or_int(row, 3)?,
		access_token: read_text_or_int(row, 4)?.unwrap_or_default(),
		refresh_token: read_text_or_int(row, 5)?,
		expires_at: row.get(6)?,
		added_at: row.get(7)?,
		is_active: row.get::<_, i32>(8)? != 0,
		label: read_text_or_int(row, 9)?,
		backup_enabled: row.get::<_, i32>(10)? != 0,
		backup_quality: read_text_or_int(row, 11)?
			.filter(|s| !s.trim().is_empty())
			.unwrap_or_else(default_backup_quality),
		avatar_url: read_text_or_int(row, 12)?,
	})
}

fn dec_opt(key: Option<&VaultKey>, table: &str, column: &str, row_id: &str, value: Option<String>) -> Result<Option<String>> {
	crypto::decrypt_field_opt(key, &crypto::field_aad(table, column, row_id), value)
}

fn enc_opt(key: Option<&VaultKey>, table: &str, column: &str, row_id: &str, value: Option<&str>) -> Result<Option<String>> {
	crypto::encrypt_field_opt(key, &crypto::field_aad(table, column, row_id), value)
}

fn materialize_account(key: Option<&VaultKey>, raw: RawAccount) -> Result<StoredAccount> {
	Ok(StoredAccount {
		email: dec_opt(key, "accounts", "email", &raw.id, Some(raw.email))?.unwrap_or_default(),
		display_name: dec_opt(key, "accounts", "display_name", &raw.id, raw.display_name)?,
		avatar_url: dec_opt(key, "accounts", "avatar_url", &raw.id, raw.avatar_url)?,
		account_id: dec_opt(key, "accounts", "account_id", &raw.id, raw.account_id)?,
		access_token: dec_opt(key, "accounts", "access_token", &raw.id, Some(raw.access_token))?.unwrap_or_default(),
		refresh_token: dec_opt(key, "accounts", "refresh_token", &raw.id, raw.refresh_token)?,
		expires_at: raw.expires_at,
		added_at: raw.added_at,
		is_active: raw.is_active,
		label: dec_opt(key, "accounts", "label", &raw.id, raw.label)?,
		backup_enabled: raw.backup_enabled,
		backup_quality: raw.backup_quality,
		id: raw.id,
	})
}

pub struct OAuthManager {
	db_path: PathBuf,
	key: Option<VaultKey>,
}

impl OAuthManager {
	pub fn new(db_path: PathBuf) -> Result<Self> {
		Self::with_key(db_path, crypto::active_vault_key())
	}

	pub fn with_key(db_path: PathBuf, key: Option<VaultKey>) -> Result<Self> {
		let mgr = Self { db_path, key };
		let conn = mgr.open_conn()?;
		drop(conn);
		Ok(mgr)
	}

	fn open_conn(&self) -> Result<Connection> {
		let file_existed = self.db_path.exists()
			&& std::fs::metadata(&self.db_path)
				.map(|m| m.len() > 0)
				.unwrap_or(false);
		let conn = open_configured_connection(&self.db_path)?;
		let set_mutex = INITIALIZED_AUTH_DBS.get_or_init(|| Mutex::new(HashSet::new()));
		let needs_init = if !file_existed {
			true
		} else {
			set_mutex
				.lock()
				.map(|s| !s.contains(&self.db_path))
				.unwrap_or(true)
		};
		if needs_init {
			Self::ensure_tables_and_migrate(&conn)?;
			if let Ok(mut s) = set_mutex.lock() {
				s.insert(self.db_path.clone());
			}
		}
		Ok(conn)
	}

	fn ensure_tables_and_migrate(conn: &Connection) -> Result<()> {
		conn.execute_batch(
			"CREATE TABLE IF NOT EXISTS accounts (
				id TEXT PRIMARY KEY,
				email TEXT NOT NULL UNIQUE,
				display_name TEXT,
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
			CREATE TABLE IF NOT EXISTS oauth_tokens (
				id INTEGER PRIMARY KEY,
				access_token TEXT NOT NULL,
				refresh_token TEXT,
				expires_at INTEGER,
				account_id TEXT
			);
			CREATE TABLE IF NOT EXISTS settings (
				key TEXT PRIMARY KEY,
				value TEXT NOT NULL
			);",
		)?;

		for (col, ddl) in [
			("avatar_url", "ALTER TABLE accounts ADD COLUMN avatar_url TEXT"),
			("label", "ALTER TABLE accounts ADD COLUMN label TEXT"),
			(
				"backup_enabled",
				"ALTER TABLE accounts ADD COLUMN backup_enabled INTEGER NOT NULL DEFAULT 1",
			),
			(
				"backup_quality",
				"ALTER TABLE accounts ADD COLUMN backup_quality TEXT NOT NULL DEFAULT 'original'",
			),
		] {
			let has_col: i64 = conn.query_row(
				"SELECT COUNT(*) FROM pragma_table_info('accounts') WHERE name = ?1",
				params![col],
				|r| r.get(0),
			)?;
			if has_col == 0 {
				conn.execute(ddl, [])?;
			}
		}

		let count: i64 = conn.query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))?;
		if count == 0 {
			let legacy = conn.query_row(
				"SELECT access_token, refresh_token, expires_at, account_id FROM oauth_tokens WHERE id = 1",
				[],
				|row| {
					Ok((
						row.get::<_, String>(0)?,
						row.get::<_, Option<String>>(1)?,
						row.get::<_, Option<i64>>(2)?,
						read_text_or_int(row, 3)?,
					))
				},
			);

			if let Ok((access_token, refresh_token, expires_at, account_id)) = legacy {
				let email: String = conn
					.query_row(
						"SELECT value FROM settings WHERE key = 'email'",
						[],
						|r| r.get::<_, String>(0),
					)
					.ok()
					.filter(|s| !s.trim().is_empty())
					.unwrap_or_else(|| "account@gmail.com".to_string());

				let id = Uuid::new_v4().simple().to_string();
				let now = unix_now();
				conn.execute(
					"INSERT OR IGNORE INTO accounts (
						id, email, display_name, account_id, access_token, refresh_token, expires_at, added_at, is_active
					) VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, 1)",
					params![id, email, account_id, access_token, refresh_token, expires_at, now],
				)?;
			}
		}

		let active_count: i64 =
			conn.query_row("SELECT COUNT(*) FROM accounts WHERE is_active = 1", [], |r| r.get(0))?;
		let total_after: i64 = conn.query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))?;
		if total_after > 0 && active_count == 0 {
			conn.execute(
				"UPDATE accounts SET is_active = 1 WHERE id = (SELECT id FROM accounts ORDER BY added_at DESC LIMIT 1)",
				[],
			)?;
		}

		Ok(())
	}

	fn resolve_account_id(conn: &Connection, key: Option<&VaultKey>, id_or_email: &str) -> Result<Option<String>> {
		let needle = id_or_email.trim();
		let mut stmt = conn.prepare("SELECT id, email FROM accounts")?;
		let rows: Vec<(String, String)> = stmt
			.query_map([], |row| {
				Ok((row.get::<_, String>(0)?, read_text_or_int(row, 1)?.unwrap_or_default()))
			})?
			.collect::<Result<Vec<_>, _>>()?;
		for (id, email) in rows {
			if id == needle {
				return Ok(Some(id));
			}
			if let Some(dec) = dec_opt(key, "accounts", "email", &id, Some(email))? {
				if dec.eq_ignore_ascii_case(needle) {
					return Ok(Some(id));
				}
			}
		}
		Ok(None)
	}

	fn sync_legacy_active_mirror(conn: &Connection, key: Option<&VaultKey>) -> Result<()> {
		let active = Self::query_active_on_conn(conn, key)?;
		if let Some(acc) = active {
			let access = enc_opt(key, "oauth_tokens", "access_token", "1", Some(acc.access_token.as_str()))?;
			let refresh_tok = enc_opt(key, "oauth_tokens", "refresh_token", "1", acc.refresh_token.as_deref())?;
			conn.execute(
				"INSERT OR REPLACE INTO oauth_tokens (id, access_token, refresh_token, expires_at, account_id)
				 VALUES (1, ?1, ?2, ?3, ?4)",
				params![access, refresh_tok, acc.expires_at, acc.account_id],
			)?;
			let email = enc_opt(key, "settings", "email", "email", Some(acc.email.as_str()))?;
			let _ = conn.execute(
				"INSERT OR REPLACE INTO settings (key, value) VALUES ('email', ?1)",
				params![email.unwrap_or_default()],
			);
		} else {
			let _ = conn.execute("DELETE FROM oauth_tokens", []);
		}
		Ok(())
	}

	fn query_active_on_conn(conn: &Connection, key: Option<&VaultKey>) -> Result<Option<StoredAccount>> {
		let mut stmt = conn.prepare(
			"SELECT id, email, display_name, account_id, access_token, refresh_token, expires_at, added_at, is_active, label, backup_enabled, backup_quality, avatar_url
			 FROM accounts
			 WHERE is_active = 1
			 ORDER BY added_at DESC
			 LIMIT 1",
		)?;
		match stmt.query_row([], map_account_row) {
			Ok(raw) => Ok(Some(materialize_account(key, raw)?)),
			Err(_) => Ok(None),
		}
	}

	pub fn list_accounts(&self) -> Result<Vec<StoredAccount>> {
		let conn = self.open_conn()?;
		let key = self.key.as_ref();
		let mut stmt = conn.prepare(
			"SELECT id, email, display_name, account_id, access_token, refresh_token, expires_at, added_at, is_active, label, backup_enabled, backup_quality, avatar_url
			 FROM accounts
			 ORDER BY is_active DESC, added_at DESC",
		)?;
		let raws: Vec<RawAccount> = stmt
			.query_map([], map_account_row)?
			.collect::<Result<Vec<_>, _>>()?;
		let mut list = Vec::with_capacity(raws.len());
		for raw in raws {
			list.push(materialize_account(key, raw)?);
		}
		Ok(list)
	}

	pub fn get_account(&self, account_id_or_email: &str) -> Result<Option<StoredAccount>> {
		let conn = self.open_conn()?;
		let key = self.key.as_ref();
		let target = Self::resolve_account_id(&conn, key, account_id_or_email)?;
		match target {
			Some(id) => {
				let mut stmt = conn.prepare(
					"SELECT id, email, display_name, account_id, access_token, refresh_token, expires_at, added_at, is_active, label, backup_enabled, backup_quality, avatar_url
					 FROM accounts
					 WHERE id = ?1
					 LIMIT 1",
				)?;
				match stmt.query_row(params![id], map_account_row) {
					Ok(raw) => Ok(Some(materialize_account(key, raw)?)),
					Err(_) => Ok(None),
				}
			}
			None => Ok(None),
		}
	}

	pub fn update_account_preferences(
		&self,
		account_id_or_email: &str,
		label: Option<String>,
		backup_enabled: bool,
		backup_quality: &str,
	) -> Result<StoredAccount> {
		let conn = self.open_conn()?;
		let key = self.key.as_ref();
		let clean_label = label
			.map(|s| s.trim().to_string())
			.filter(|s| !s.is_empty());
		let clean_quality = match backup_quality {
			"storage_saver" => "storage_saver",
			_ => "original",
		};
		let target = Self::resolve_account_id(&conn, key, account_id_or_email)?
			.context("Account not found")?;
		let enc_label = enc_opt(key, "accounts", "label", &target, clean_label.as_deref())?;
		conn.execute(
			"UPDATE accounts
			 SET label = ?1, backup_enabled = ?2, backup_quality = ?3
			 WHERE id = ?4",
			params![
				enc_label,
				if backup_enabled { 1 } else { 0 },
				clean_quality,
				target,
			],
		)?;
		conn.query_row(
			"SELECT id, email, display_name, account_id, access_token, refresh_token, expires_at, added_at, is_active, label, backup_enabled, backup_quality, avatar_url
			 FROM accounts
			 WHERE id = ?1
			 LIMIT 1",
			params![target],
			map_account_row,
		)
		.context("Account not found")
		.map(|raw| materialize_account(key, raw))?
	}

	pub fn get_active_account(&self) -> Result<Option<StoredAccount>> {
		let conn = self.open_conn()?;
		Self::query_active_on_conn(&conn, self.key.as_ref())
	}

	pub fn load_tokens(&self) -> Result<Option<AuthTokens>> {
		Ok(self.get_active_account()?.as_ref().map(AuthTokens::from))
	}

	pub fn store_embedded(&self, result: &embedded_login::EmbeddedAuthResult) -> Result<StoredAccount> {
		let conn = self.open_conn()?;
		let key = self.key.as_ref();
		let email_clean = result.email.trim().to_string();
		let now = unix_now();

		let existing_id = Self::resolve_account_id(&conn, key, &email_clean)?;

		conn.execute("UPDATE accounts SET is_active = 0", [])?;

		let id = existing_id.unwrap_or_else(|| Uuid::new_v4().simple().to_string());
		let email = enc_opt(key, "accounts", "email", &id, Some(email_clean.as_str()))?;
		let display_name = enc_opt(key, "accounts", "display_name", &id, result.display_name.as_deref())?;
		let avatar_url = enc_opt(key, "accounts", "avatar_url", &id, result.avatar_url.as_deref())?;
		let account_id = enc_opt(key, "accounts", "account_id", &id, result.account_id.as_deref())?;
		let access_token = enc_opt(key, "accounts", "access_token", &id, Some(result.access_token.as_str()))?;
		let refresh_token = enc_opt(key, "accounts", "refresh_token", &id, result.master_token.as_deref())?;

		conn.execute(
			"INSERT INTO accounts (
				id, email, display_name, avatar_url, account_id, access_token, refresh_token, expires_at, added_at, is_active
			) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1)
			ON CONFLICT(id) DO UPDATE SET
				email = excluded.email,
				display_name = COALESCE(excluded.display_name, accounts.display_name),
				avatar_url = COALESCE(excluded.avatar_url, accounts.avatar_url),
				account_id = COALESCE(excluded.account_id, accounts.account_id),
				access_token = excluded.access_token,
				refresh_token = COALESCE(excluded.refresh_token, accounts.refresh_token),
				expires_at = COALESCE(excluded.expires_at, accounts.expires_at),
				is_active = 1",
			params![
				id,
				email.unwrap_or_default(),
				display_name,
				avatar_url,
				account_id,
				access_token.unwrap_or_default(),
				refresh_token,
				result.expires_at,
				now,
			],
		)?;

		Self::sync_legacy_active_mirror(&conn, key)?;
		Self::query_active_on_conn(&conn, key)?.context("failed to load saved account")
	}

	pub fn switch_account(&self, account_id_or_email: &str) -> Result<StoredAccount> {
		let conn = self.open_conn()?;
		let key = self.key.as_ref();
		let target_id = Self::resolve_account_id(&conn, key, account_id_or_email)?
			.context("Account not found")?;

		conn.execute("UPDATE accounts SET is_active = 0", [])?;
		conn.execute("UPDATE accounts SET is_active = 1 WHERE id = ?1", params![target_id])?;
		Self::sync_legacy_active_mirror(&conn, key)?;

		Self::query_active_on_conn(&conn, key)?.context("Failed to switch account")
	}

	pub fn remove_account(&self, account_id_or_email: &str) -> Result<Option<StoredAccount>> {
		let conn = self.open_conn()?;
		let key = self.key.as_ref();
		let target_id = Self::resolve_account_id(&conn, key, account_id_or_email)?
			.context("Account not found")?;
		conn.execute("DELETE FROM accounts WHERE id = ?1", params![target_id])?;

		let active_count: i64 =
			conn.query_row("SELECT COUNT(*) FROM accounts WHERE is_active = 1", [], |r| r.get(0))?;
		if active_count == 0 {
			conn.execute(
				"UPDATE accounts SET is_active = 1 WHERE id = (SELECT id FROM accounts ORDER BY added_at DESC LIMIT 1)",
				[],
			)?;
		}

		Self::sync_legacy_active_mirror(&conn, key)?;
		Self::query_active_on_conn(&conn, key)
	}

	pub async fn refresh_account(&self, account_id_or_email: &str) -> Result<StoredAccount> {
		let account = {
			let conn = self.open_conn()?;
			let key = self.key.as_ref();
			let target_id = Self::resolve_account_id(&conn, key, account_id_or_email)?
				.context("Account not found")?;
			conn.query_row(
				"SELECT id, email, display_name, account_id, access_token, refresh_token, expires_at, added_at, is_active, label, backup_enabled, backup_quality, avatar_url
				 FROM accounts
				 WHERE id = ?1
				 LIMIT 1",
				params![target_id],
				map_account_row,
			)
			.context("Account not found")?
		};
		let account = materialize_account(self.key.as_ref(), account)?;

		let refresh_tok = account
			.refresh_token
			.as_deref()
			.context("No stored refresh/master token for this account")?;

		let device = DeviceIdentity::load_or_create(&self.db_path)?;
		let refreshed = if refresh_tok.starts_with("aas_et/") {
			refresh(&account.email, refresh_tok, &device).await?
		} else {
			match refresh(&account.email, refresh_tok, &device).await {
				Ok(t) => t,
				Err(_) => refresh_oauth2_endpoint(refresh_tok).await?,
			}
		};

		let mut next_account_id = refreshed.account_id.or(account.account_id.clone());
		let mut next_display_name = refreshed.display_name.or(account.display_name.clone());
		let mut next_avatar_url = account.avatar_url.clone();

		if next_account_id.is_none() || next_display_name.is_none() || next_avatar_url.is_none() {
			if let Some((sub, name, picture)) =
				fetch_openid_profile(&account.email, refresh_tok, &device).await
			{
				if next_account_id.is_none() {
					next_account_id = sub;
				}
				if next_display_name.is_none() {
					next_display_name = name;
				}
				if next_avatar_url.is_none() {
					next_avatar_url = picture;
				}
			}
		}

		let next_refresh = refreshed.refresh_token.or(account.refresh_token.clone());
		let next_expires = refreshed.expires_at.or_else(|| Some(unix_now() + 3600));

		let conn = self.open_conn()?;
		let key = self.key.as_ref();
		let enc_access = enc_opt(key, "accounts", "access_token", &account.id, Some(refreshed.access_token.as_str()))?;
		let enc_refresh = enc_opt(key, "accounts", "refresh_token", &account.id, next_refresh.as_deref())?;
		let enc_account_id = enc_opt(key, "accounts", "account_id", &account.id, next_account_id.as_deref())?;
		let enc_display = enc_opt(key, "accounts", "display_name", &account.id, next_display_name.as_deref())?;
		let enc_avatar = enc_opt(key, "accounts", "avatar_url", &account.id, next_avatar_url.as_deref())?;

		conn.execute(
			"UPDATE accounts
			 SET access_token = ?1,
			     refresh_token = ?2,
			     expires_at = ?3,
			     account_id = ?4,
			     display_name = ?5,
			     avatar_url = ?6
			 WHERE id = ?7",
			params![
				enc_access.unwrap_or_default(),
				enc_refresh,
				next_expires,
				enc_account_id,
				enc_display,
				enc_avatar,
				account.id,
			],
		)?;
		Self::sync_legacy_active_mirror(&conn, key)?;

		conn.query_row(
			"SELECT id, email, display_name, account_id, access_token, refresh_token, expires_at, added_at, is_active, label, backup_enabled, backup_quality, avatar_url
			 FROM accounts WHERE id = ?1",
			params![account.id],
			map_account_row,
		)
		.context("Account not found")
		.map(|raw| materialize_account(key, raw))?
	}

	pub async fn hydrate_missing_metadata(&self) -> Result<Vec<StoredAccount>> {
		let current = self.list_accounts()?;
		for acc in &current {
			let needs_hydration = acc.refresh_token.is_some()
				&& (acc.account_id.is_none()
					|| acc.expires_at.is_none()
					|| acc.avatar_url.is_none()
					|| !acc.access_token.starts_with("ya29."));
			if needs_hydration {
				let _ = self.refresh_account(&acc.id).await;
			}
		}
		self.list_accounts()
	}

	pub fn import_accounts(&self, accounts: &[StoredAccount], replace_existing: bool) -> Result<usize> {
		let conn = self.open_conn()?;
		let key = self.key.as_ref();
		if replace_existing {
			conn.execute("DELETE FROM accounts", [])?;
		}

		let incoming_has_active = accounts.iter().any(|a| a.is_active);
		if incoming_has_active {
			conn.execute("UPDATE accounts SET is_active = 0", [])?;
		}

		let mut imported = 0usize;
		let mut active_set = false;
		for acc in accounts {
			let email_clean = acc.email.trim();
			if email_clean.is_empty() || acc.access_token.trim().is_empty() {
				continue;
			}
			let existing_id = Self::resolve_account_id(&conn, key, email_clean)?;
			let id = existing_id.unwrap_or_else(|| {
				if acc.id.trim().is_empty() {
					Uuid::new_v4().simple().to_string()
				} else {
					acc.id.clone()
				}
			});
			let make_active = if acc.is_active && !active_set {
				active_set = true;
				1
			} else {
				0
			};
			let added = if acc.added_at > 0 { acc.added_at } else { unix_now() };

			let email = enc_opt(key, "accounts", "email", &id, Some(email_clean))?;
			let display_name = enc_opt(key, "accounts", "display_name", &id, acc.display_name.as_deref())?;
			let avatar_url = enc_opt(key, "accounts", "avatar_url", &id, acc.avatar_url.as_deref())?;
			let account_id = enc_opt(key, "accounts", "account_id", &id, acc.account_id.as_deref())?;
			let access_token = enc_opt(key, "accounts", "access_token", &id, Some(acc.access_token.as_str()))?;
			let refresh_token = enc_opt(key, "accounts", "refresh_token", &id, acc.refresh_token.as_deref())?;
			let label = enc_opt(key, "accounts", "label", &id, acc.label.as_deref())?;

			conn.execute(
				"INSERT OR REPLACE INTO accounts (
					id, email, display_name, avatar_url, account_id, access_token, refresh_token, expires_at, added_at, is_active, label, backup_enabled, backup_quality
				) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
				params![
					id,
					email.unwrap_or_default(),
					display_name,
					avatar_url,
					account_id,
					access_token.unwrap_or_default(),
					refresh_token,
					acc.expires_at,
					added,
					make_active,
					label,
					if acc.backup_enabled { 1 } else { 0 },
					if acc.backup_quality == "storage_saver" {
						"storage_saver"
					} else {
						"original"
					},
				],
			)?;
			imported += 1;
		}

		let active_count: i64 =
			conn.query_row("SELECT COUNT(*) FROM accounts WHERE is_active = 1", [], |r| r.get(0))?;
		let total_count: i64 = conn.query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))?;
		if total_count > 0 && active_count == 0 {
			conn.execute(
				"UPDATE accounts SET is_active = 1 WHERE id = (SELECT id FROM accounts ORDER BY added_at DESC LIMIT 1)",
				[],
			)?;
		}

		Self::sync_legacy_active_mirror(&conn, key)?;
		Ok(imported)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::crypto;
	use tempfile::TempDir;

	#[test]
	fn test_multi_account_add_switch_remove_and_import() {
		let temp_dir = TempDir::new().unwrap();
		let db_path = temp_dir.path().join("test.db");

		let mgr = OAuthManager::new(db_path).unwrap();

		let a1 = mgr
			.store_embedded(&embedded_login::EmbeddedAuthResult {
				email: "first@gmail.com".into(),
				display_name: Some("First User".into()),
				avatar_url: None,
				access_token: "ya29.first".into(),
				master_token: Some("aas_et/first".into()),
				account_id: Some("109876543210987654321".into()),
				expires_at: Some(1893456000),
				sid: None,
				lsid: None,
			})
			.unwrap();
		assert!(a1.is_active);
		assert_eq!(a1.account_id.as_deref(), Some("109876543210987654321"));

		let a2 = mgr
			.store_embedded(&embedded_login::EmbeddedAuthResult {
				email: "second@gmail.com".into(),
				display_name: Some("Second User".into()),
				avatar_url: None,
				access_token: "ya29.second".into(),
				master_token: Some("aas_et/second".into()),
				account_id: Some("101111111111111111111".into()),
				expires_at: Some(1893459600),
				sid: None,
				lsid: None,
			})
			.unwrap();
		assert!(a2.is_active);

		let list = mgr.list_accounts().unwrap();
		assert_eq!(list.len(), 2);
		assert_eq!(
			mgr.get_active_account().unwrap().unwrap().email,
			"second@gmail.com"
		);

		let switched = mgr.switch_account(&a1.id).unwrap();
		assert_eq!(switched.email, "first@gmail.com");
		assert_eq!(
			mgr.load_tokens().unwrap().unwrap().access_token,
			"ya29.first"
		);

		let remaining = mgr.remove_account(&a1.id).unwrap().unwrap();
		assert_eq!(remaining.email, "second@gmail.com");
		assert_eq!(mgr.list_accounts().unwrap().len(), 1);
	}

	#[test]
	fn test_account_encryption_roundtrip() {
		let temp_dir = TempDir::new().unwrap();
		let db_path = temp_dir.path().join("crypto.db");
		let key = VaultKey::random();
		let mgr = OAuthManager::with_key(db_path.clone(), Some(key.clone())).unwrap();

		mgr.store_embedded(&embedded_login::EmbeddedAuthResult {
			email: "first@gmail.com".into(),
			display_name: Some("First User".into()),
			avatar_url: Some("https://ava.example/1".into()),
			access_token: "ya29.first".into(),
			master_token: Some("aas_et/first".into()),
			account_id: Some("109876543210987654321".into()),
			expires_at: Some(1893456000),
			sid: None,
			lsid: None,
		})
		.unwrap();
		mgr.store_embedded(&embedded_login::EmbeddedAuthResult {
			email: "second@gmail.com".into(),
			display_name: Some("Second User".into()),
			avatar_url: None,
			access_token: "ya29.second".into(),
			master_token: Some("aas_et/second".into()),
			account_id: Some("101111111111111111111".into()),
			expires_at: Some(1893459600),
			sid: None,
			lsid: None,
		})
		.unwrap();

		let raw_conn = Connection::open(&db_path).unwrap();
		let raw_emails: Vec<String> = {
			let mut stmt = raw_conn.prepare("SELECT email FROM accounts").unwrap();
			stmt.query_map([], |r| r.get(0))
				.unwrap()
				.map(|r| r.unwrap())
				.collect()
		};
		assert_eq!(raw_emails.len(), 2);
		for e in &raw_emails {
			assert!(crypto::is_encrypted(e));
		}
		let mirror: String = raw_conn
			.query_row("SELECT access_token FROM oauth_tokens WHERE id = 1", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&mirror));
		let settings_email: String = raw_conn
			.query_row("SELECT value FROM settings WHERE key = 'email'", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&settings_email));

		let list = mgr.list_accounts().unwrap();
		assert_eq!(list.len(), 2);
		for acc in &list {
			assert!(acc.email.ends_with("@gmail.com"));
		}

		let by_email = mgr.get_account("FIRST@GMAIL.COM").unwrap().unwrap();
		assert_eq!(by_email.email, "first@gmail.com");
		assert_eq!(by_email.display_name.as_deref(), Some("First User"));
		assert_eq!(by_email.avatar_url.as_deref(), Some("https://ava.example/1"));

		let active = mgr.load_tokens().unwrap().unwrap();
		assert_eq!(active.access_token, "ya29.second");
		assert_eq!(active.email.as_deref(), Some("second@gmail.com"));

		let switched = mgr.switch_account("first@gmail.com").unwrap();
		assert_eq!(switched.email, "first@gmail.com");
		assert_eq!(mgr.load_tokens().unwrap().unwrap().access_token, "ya29.first");

		let prefs = mgr
			.update_account_preferences("first@gmail.com", Some("Work".into()), true, "original")
			.unwrap();
		assert_eq!(prefs.label.as_deref(), Some("Work"));
		let raw_label: String = raw_conn
			.query_row("SELECT label FROM accounts WHERE email LIKE 'pqc1:%' LIMIT 1", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&raw_label));

		let remaining = mgr.remove_account("first@gmail.com").unwrap().unwrap();
		assert_eq!(remaining.email, "second@gmail.com");
		assert_eq!(mgr.list_accounts().unwrap().len(), 1);

		let _ = temp_dir;
	}
}