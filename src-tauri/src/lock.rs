use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

#[cfg(windows)]
use std::ffi::c_void;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use gp_re_lib::crypto::{self, LockMode, VaultKey};

use crate::commands::{close_active_embedded, AppState};

#[derive(Serialize, Clone)]
pub struct LockStatusInfo {
	pub enabled: bool,
	pub locked: bool,
	pub mode: Option<String>,
	pub timeout_sec: u64,
	pub lockout_remaining_sec: u64,
	pub failed_attempts: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SanitizedTaskStatus {
	pub id: String,
	pub kind: String,
	pub title: String,
	pub status: String,
	pub progress_pct: f32,
	pub completed_items: u32,
	pub total_items: u32,
	pub speed_bps: Option<f64>,
	pub eta_sec: Option<u64>,
	pub message: Option<String>,
	pub error_code: Option<String>,
	pub updated_at: i64,
}

pub fn guard(state: &AppState) -> Result<(), String> {
	if state.lock_state_locked.load(Ordering::SeqCst) {
		Err("APP_LOCKED".to_string())
	} else {
		Ok(())
	}
}

pub fn vault_key_of(state: &AppState) -> Option<VaultKey> {
	state
		.vault_key
		.read()
		.ok()
		.map(|g| g.clone())
		.unwrap_or(None)
}

fn open_conn(db_path: &Path) -> Result<Connection, String> {
	let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
	let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
	Ok(conn)
}

pub fn vault_enabled(db_path: &Path) -> bool {
	open_conn(db_path)
		.ok()
		.and_then(|conn| crypto::load_vault_meta(&conn).ok().flatten())
		.map(|meta| meta.enabled)
		.unwrap_or(false)
}

pub fn lock_status_from_path(db_path: &Path) -> LockStatusInfo {
	let mut info = LockStatusInfo {
		enabled: false,
		locked: false,
		mode: None,
		timeout_sec: 120,
		lockout_remaining_sec: 0,
		failed_attempts: 0,
	};
	let Ok(conn) = open_conn(db_path) else {
		return info;
	};
	let Ok(Some(meta)) = crypto::load_vault_meta(&conn) else {
		return info;
	};
	info.enabled = meta.enabled;
	info.mode = Some(meta.lock_mode.as_str().to_string());
	info.timeout_sec = meta.timeout_sec.max(0) as u64;
	info.lockout_remaining_sec = (meta.lockout_until - crypto::unix_now()).max(0) as u64;
	info.failed_attempts = meta.failed_attempts.max(0) as u32;
	info
}

pub fn lock_status(state: &AppState) -> LockStatusInfo {
	let mut info = match state.db_path() {
		Ok(db_path) => lock_status_from_path(&db_path),
		Err(_) => LockStatusInfo {
			enabled: false,
			locked: false,
			mode: None,
			timeout_sec: 120,
			lockout_remaining_sec: 0,
			failed_attempts: 0,
		},
	};
	info.locked = state.lock_state_locked.load(Ordering::SeqCst);
	info
}

fn lockout_delay_sec(attempts: i32) -> i64 {
	match attempts {
		1..=3 => 0,
		4 => 5,
		5 => 15,
		6 => 30,
		_ => 60,
	}
}

fn attempt_unlock(state: &AppState, secret: &str) -> Result<VaultKey, String> {
	let db_path = state.db_path()?;
	let conn = open_conn(&db_path)?;
	let meta = crypto::load_vault_meta(&conn)
		.map_err(|e| e.to_string())?
		.ok_or_else(|| "Vault is not configured".to_string())?;
	let now = crypto::unix_now();
	if meta.lockout_until > now {
		let remaining = (meta.lockout_until - now).max(0);
		return Err(format!(
			"Incorrect PIN or password. Try again in {} second(s)",
			remaining
		));
	}
	match crypto::unlock_vault(&meta, secret) {
		Ok(key) => {
			let mut meta = meta;
			meta.failed_attempts = 0;
			meta.lockout_until = 0;
			meta.updated_at = now;
			crypto::save_vault_meta(&conn, &meta).map_err(|e| e.to_string())?;
			Ok(key)
		}
		Err(_) => {
			let mut meta = meta;
			meta.failed_attempts = meta.failed_attempts.saturating_add(1);
			meta.lockout_until = now + lockout_delay_sec(meta.failed_attempts);
			meta.updated_at = now;
			crypto::save_vault_meta(&conn, &meta).map_err(|e| e.to_string())?;
			Err("Incorrect PIN or password".to_string())
		}
	}
}

fn validate_secret(mode: LockMode, secret: &str) -> Result<(), String> {
	match mode {
		LockMode::Pin => {
			if secret.len() != 6 || !secret.bytes().all(|b| b.is_ascii_digit()) {
				return Err("PIN must be exactly 6 digits".to_string());
			}
			let digits: Vec<u8> = secret.bytes().map(|b| b - b'0').collect();
			if digits.windows(2).all(|w| w[1] == w[0]) {
				return Err("PIN must not repeat the same digit".to_string());
			}
			let ascending = digits.windows(2).all(|w| w[1] == w[0] + 1);
			let descending = digits.windows(2).all(|w| w[1] + 1 == w[0]);
			if ascending || descending {
				return Err("PIN must not be a simple sequence".to_string());
			}
			const BLOCKED: [&str; 9] = [
				"123456", "654321", "012345", "000000", "112233", "121212", "123123", "696969", "987654",
			];
			if BLOCKED.contains(&secret) {
				return Err("PIN is a known weak PIN".to_string());
			}
			Ok(())
		}
		LockMode::Password => {
			if secret.chars().count() < 10 {
				return Err("Password must be at least 10 characters".to_string());
			}
			if !secret.chars().any(|c| c.is_ascii_uppercase()) {
				return Err("Password needs at least one uppercase letter".to_string());
			}
			if !secret.chars().any(|c| c.is_ascii_lowercase()) {
				return Err("Password needs at least one lowercase letter".to_string());
			}
			if !secret.chars().any(|c| c.is_ascii_digit()) {
				return Err("Password needs at least one digit".to_string());
			}
			if !secret
				.chars()
				.any(|c| !c.is_ascii_alphanumeric() && !c.is_whitespace())
			{
				return Err("Password needs at least one symbol".to_string());
			}
			let lower = secret.to_ascii_lowercase();
			for win in lower.as_bytes().windows(3) {
				if win[0] == win[1] && win[1] == win[2] {
					return Err("Password must not repeat the same character 3+ times".to_string());
				}
			}
			const KEYBOARD: [&str; 6] = ["qwerty", "asdfgh", "zxcvbn", "12345", "abcde", "password"];
			for seq in KEYBOARD {
				if lower.contains(seq) {
					return Err("Password contains a trivial keyboard sequence".to_string());
				}
			}
			Ok(())
		}
	}
}

fn mirror_setting(conn: &Connection, key: &str, value: &str) {
	let _ = conn.execute(
		"INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
		params![key, value],
	);
}

fn set_state_key(state: &AppState, key: Option<VaultKey>) {
	if let Ok(mut g) = state.vault_key.write() {
		*g = key.clone();
	}
	crypto::set_active_vault_key(key);
}

pub fn perform_lock(app: &AppHandle) -> LockStatusInfo {
	let state = app.state::<AppState>();
	if !state.lock_state_locked.load(Ordering::SeqCst) {
		let db_path = state.db_path().unwrap_or_default();
		if !vault_enabled(&db_path) {
			return lock_status(&state);
		}
	}
	let already = state.lock_state_locked.swap(true, Ordering::SeqCst);
	set_state_key(&state, None);
	state.last_activity_unix.store(crypto::unix_now(), Ordering::SeqCst);
	close_active_embedded(&state);
	let status = lock_status(&state);
	if !already {
		let _ = app.emit("app-locked", &status);
	}
	status
}

fn perform_unlock(app: &AppHandle, secret: &str) -> Result<LockStatusInfo, String> {
	let state = app.state::<AppState>();
	let key = attempt_unlock(&state, secret)?;
	set_state_key(&state, Some(key.clone()));
	state.lock_state_locked.store(false, Ordering::SeqCst);
	state.last_activity_unix.store(crypto::unix_now(), Ordering::SeqCst);
	let status = lock_status(&state);
	let _ = app.emit("app-unlocked", &status);
	Ok(status)
}

pub fn push_task(app: &AppHandle, state: &AppState, task: SanitizedTaskStatus) {
	let snapshot = {
		let mut tasks = state
			.lockscreen_tasks
			.lock()
			.unwrap_or_else(|e| e.into_inner());
		match tasks.iter().position(|t| t.id == task.id) {
			Some(pos) => tasks[pos] = task,
			None => tasks.insert(0, task),
		}
		tasks.clone()
	};
	let _ = app.emit("lockscreen-task-update", snapshot);
}

#[tauri::command]
pub fn get_lock_status(state: State<'_, AppState>) -> Result<LockStatusInfo, String> {
	Ok(lock_status(&state))
}

#[tauri::command]
pub fn enable_lockscreen(
	state: State<'_, AppState>,
	mode: String,
	secret: String,
	timeout_sec: u64,
) -> Result<LockStatusInfo, String> {
	let db_path = state.db_path()?;
	let lock_mode = LockMode::parse(&mode).ok_or_else(|| "Invalid lock mode".to_string())?;
	validate_secret(lock_mode, &secret)?;
	let timeout = timeout_sec.clamp(30, 3600);

	let (mut meta, dek) = crypto::create_vault(&secret, lock_mode).map_err(|e| e.to_string())?;
	meta.timeout_sec = timeout as i64;

	let conn = open_conn(&db_path)?;
	crypto::save_vault_meta(&conn, &meta).map_err(|e| e.to_string())?;
	mirror_setting(&conn, "lockscreen_enabled", "1");
	mirror_setting(&conn, "lockscreen_timeout_sec", &timeout.to_string());
	drop(conn);

	crypto::migrate_encrypt_all(&db_path, &dek).map_err(|e| e.to_string())?;

	set_state_key(&state, Some(dek.clone()));
	state.lock_state_locked.store(false, Ordering::SeqCst);
	state.last_activity_unix.store(crypto::unix_now(), Ordering::SeqCst);

	tracing::info!("Lockscreen enabled in {} mode", lock_mode.as_str());
	Ok(lock_status(&state))
}

#[tauri::command]
pub fn disable_lockscreen(
	state: State<'_, AppState>,
	secret: String,
) -> Result<LockStatusInfo, String> {
	let db_path = state.db_path()?;
	let dek = attempt_unlock(&state, &secret)?;
	crypto::migrate_decrypt_all(&db_path, &dek).map_err(|e| e.to_string())?;

	let conn = open_conn(&db_path)?;
	if let Some(mut meta) = crypto::load_vault_meta(&conn).map_err(|e| e.to_string())? {
		meta.enabled = false;
		meta.salt.clear();
		meta.ml_kem_ek.clear();
		meta.ml_kem_ct.clear();
		meta.wrapped_dk_nonce.clear();
		meta.wrapped_dk.clear();
		meta.wrapped_dek_nonce.clear();
		meta.wrapped_dek.clear();
		meta.failed_attempts = 0;
		meta.lockout_until = 0;
		meta.updated_at = crypto::unix_now();
		crypto::save_vault_meta(&conn, &meta).map_err(|e| e.to_string())?;
	}
	mirror_setting(&conn, "lockscreen_enabled", "0");
	drop(conn);

	set_state_key(&state, None);
	state.last_activity_unix.store(crypto::unix_now(), Ordering::SeqCst);

	tracing::info!("Lockscreen disabled");
	Ok(lock_status(&state))
}

#[tauri::command]
pub fn change_lock_secret(
	state: State<'_, AppState>,
	current_secret: String,
	new_mode: String,
	new_secret: String,
) -> Result<LockStatusInfo, String> {
	let db_path = state.db_path()?;
	let conn = open_conn(&db_path)?;
	let mut meta = crypto::load_vault_meta(&conn)
		.map_err(|e| e.to_string())?
		.ok_or_else(|| "Vault is not configured".to_string())?;
	let new_lock_mode = LockMode::parse(&new_mode).ok_or_else(|| "Invalid lock mode".to_string())?;
	validate_secret(new_lock_mode, &new_secret)?;

	let now = crypto::unix_now();
	if meta.lockout_until > now {
		let remaining = (meta.lockout_until - now).max(0);
		return Err(format!(
			"Incorrect PIN or password. Try again in {} second(s)",
			remaining
		));
	}

	match crypto::rewrap_vault(&mut meta, &current_secret, new_lock_mode, &new_secret) {
		Ok(dek) => {
			crypto::save_vault_meta(&conn, &meta).map_err(|e| e.to_string())?;
			set_state_key(&state, Some(dek.clone()));
			state.last_activity_unix.store(now, Ordering::SeqCst);
			tracing::info!("Lock secret changed to {} mode", new_lock_mode.as_str());
			Ok(lock_status(&state))
		}
		Err(_) => {
			meta.failed_attempts = meta.failed_attempts.saturating_add(1);
			meta.lockout_until = now + lockout_delay_sec(meta.failed_attempts);
			meta.updated_at = now;
			crypto::save_vault_meta(&conn, &meta).map_err(|e| e.to_string())?;
			Err("Incorrect PIN or password".to_string())
		}
	}
}

#[tauri::command]
pub fn set_lock_timeout(state: State<'_, AppState>, timeout_sec: u64) -> Result<u64, String> {
	guard(&state)?;
	let timeout = timeout_sec.clamp(30, 3600);
	let db_path = state.db_path()?;
	let conn = open_conn(&db_path)?;
	let mut meta = crypto::load_vault_meta(&conn)
		.map_err(|e| e.to_string())?
		.ok_or_else(|| "Vault is not configured".to_string())?;
	meta.timeout_sec = timeout as i64;
	meta.updated_at = crypto::unix_now();
	crypto::save_vault_meta(&conn, &meta).map_err(|e| e.to_string())?;
	mirror_setting(&conn, "lockscreen_timeout_sec", &timeout.to_string());
	tracing::info!("Lockscreen timeout set to {}s", timeout);
	Ok(timeout)
}

#[tauri::command]
pub fn lock_app(app: AppHandle) -> Result<LockStatusInfo, String> {
	Ok(perform_lock(&app))
}

#[tauri::command]
pub fn unlock_app(app: AppHandle, secret: String) -> Result<LockStatusInfo, String> {
	perform_unlock(&app, &secret)
}

#[tauri::command]
pub fn get_lockscreen_tasks(state: State<'_, AppState>) -> Vec<SanitizedTaskStatus> {
	state
		.lockscreen_tasks
		.lock()
		.map(|g| g.clone())
		.unwrap_or_default()
}

#[tauri::command]
pub fn report_user_activity(state: State<'_, AppState>) {
	state
		.last_activity_unix
		.store(crypto::unix_now(), Ordering::SeqCst);
}

#[tauri::command]
pub fn reset_vault(app: AppHandle, state: State<'_, AppState>) -> Result<LockStatusInfo, String> {
	let db_path = state.db_path()?;
	let mut conn = open_conn(&db_path)?;
	{
		let tx = conn.transaction().map_err(|e| e.to_string())?;
		for table in [
			"vault_meta",
			"accounts",
			"oauth_tokens",
			"media_items",
			"collections",
			"collection_items",
			"backup_queue",
		] {
			let _ = tx.execute(&format!("DELETE FROM {}", table), []);
		}
		tx.commit().map_err(|e| e.to_string())?;
	}
	mirror_setting(&conn, "lockscreen_enabled", "0");
	drop(conn);

	set_state_key(&state, None);
	state.lock_state_locked.store(false, Ordering::SeqCst);
	state.last_activity_unix.store(crypto::unix_now(), Ordering::SeqCst);

	tracing::warn!("Vault reset - local accounts, sessions, and cached library wiped");
	let status = lock_status(&state);
	let _ = app.emit("app-unlocked", &status);
	Ok(status)
}

pub fn sanitize_error_text(msg: &str) -> String {
	let redacted = redact_line(msg);
	redacted.chars().take(160).collect()
}

fn is_token_byte(b: u8) -> bool {
	b.is_ascii_alphanumeric()
		|| matches!(b, b'.' | b'_' | b'%' | b'+' | b'-' | b'~' | b'@' | b'/' | b'\\' | b':')
}

fn is_delimiter(b: u8) -> bool {
	matches!(
		b,
		b' ' | b'\t' | b'\n' | b'\r' | b'\'' | b'"' | b',' | b')' | b']' | b'>' | b';' | b'(' | b'['
	)
}

fn email_span(b: &[u8], i: usize) -> Option<usize> {
	let mut j = i;
	while j < b.len() && (b[j].is_ascii_alphanumeric() || matches!(b[j], b'.' | b'_' | b'%' | b'+' | b'-' | b'~')) {
		j += 1;
	}
	if j == i || j + 1 >= b.len() || b[j] != b'@' {
		return None;
	}
	let mut k = j + 1;
	while k < b.len() && (b[k].is_ascii_alphanumeric() || b[k] == b'.' || b[k] == b'-') {
		k += 1;
	}
	if k == j + 1 {
		return None;
	}
	let dom = &b[j + 1..k];
	let dot = dom.iter().rposition(|c| *c == b'.')?;
	if dot == 0 {
		return None;
	}
	let tld = &dom[dot + 1..];
	if tld.len() < 2 || !tld.iter().all(|c| c.is_ascii_alphabetic()) {
		return None;
	}
	if k < b.len() && !is_delimiter(b[k]) {
		return None;
	}
	Some(k)
}

fn path_span(b: &[u8], i: usize) -> Option<usize> {
	let rest = &b[i..];
	let windows_drive = rest.len() >= 3
		&& rest[0].is_ascii_alphabetic()
		&& rest[1] == b':'
		&& (rest[2] == b'\\' || rest[2] == b'/');
	let posix_prefix = ["home", "Users", "root", "mnt", "tmp", "opt", "srv"]
		.iter()
		.any(|p| {
			let mut prefix = Vec::with_capacity(p.len() + 2);
			prefix.push(b'/');
			prefix.extend_from_slice(p.as_bytes());
			prefix.push(b'/');
			rest.starts_with(&prefix)
		});
	if !windows_drive && !posix_prefix {
		return None;
	}
	let mut k = i;
	while k < b.len()
		&& (b[k].is_ascii_alphanumeric()
			|| matches!(
				b[k],
				b'.' | b'_' | b'-' | b'/' | b'\\' | b':' | b'@' | b'+' | b'%' | b'~'
			))
	{
		k += 1;
	}
	if k == i {
		None
	} else {
		Some(k)
	}
}

fn redact_line(line: &str) -> String {
	let b = line.as_bytes();
	let mut out = String::with_capacity(line.len());
	let mut i = 0usize;
	while i < b.len() {
		let boundary = i == 0 || !is_token_byte(b[i - 1]);
		if boundary {
			if let Some(end) = email_span(b, i) {
				out.push_str("[redacted-email]");
				i = end;
				continue;
			}
			if let Some(end) = path_span(b, i) {
				out.push_str("[redacted-path]");
				i = end;
				continue;
			}
		}
		let ch = line[i..].chars().next().unwrap_or('\u{fffd}');
		out.push(ch);
		i += ch.len_utf8();
	}
	out
}

fn redact_bytes(data: &[u8]) -> Vec<u8> {
	let text = String::from_utf8_lossy(data);
	let mut out = Vec::with_capacity(data.len());
	for line in text.split_inclusive('\n') {
		out.extend_from_slice(redact_line(line).as_bytes());
	}
	out
}

pub struct RedactingWriter {
	inner: File,
	buf: Vec<u8>,
	redact: bool,
}

impl RedactingWriter {
	pub fn new(inner: File, redact: bool) -> Self {
		Self {
			inner,
			buf: Vec::with_capacity(8 * 1024),
			redact,
		}
	}

	fn flush_buffer(&mut self) -> io::Result<()> {
		if self.buf.is_empty() {
			return self.inner.flush();
		}
		let chunk = if self.redact {
			redact_bytes(&self.buf)
		} else {
			std::mem::take(&mut self.buf)
		};
		self.inner.write_all(&chunk)?;
		self.inner.flush()
	}
}

impl Write for RedactingWriter {
	fn write(&mut self, data: &[u8]) -> io::Result<usize> {
		if !self.redact {
			self.inner.write_all(data)?;
			return Ok(data.len());
		}
		self.buf.extend_from_slice(data);
		while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
			let line: Vec<u8> = self.buf.drain(..=pos).collect();
			let redacted = redact_bytes(&line);
			self.inner.write_all(&redacted)?;
		}
		Ok(data.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		self.flush_buffer()
	}
}

impl Drop for RedactingWriter {
	fn drop(&mut self) {
		let _ = self.flush_buffer();
	}
}

#[cfg(windows)]
type WndProcPtr = isize;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
	fn SetWindowLongPtrW(hwnd: *mut c_void, idx: i32, value: isize) -> isize;
	fn CallWindowProcW(
		original: WndProcPtr,
		hwnd: *mut c_void,
		msg: u32,
		wparam: usize,
		lparam: isize,
	) -> isize;
	fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
}

#[cfg(windows)]
#[link(name = "wtsapi32")]
unsafe extern "system" {
	fn WTSRegisterSessionNotification(hwnd: *mut c_void, flags: u32) -> i32;
}

#[cfg(windows)]
struct SubclassState {
	original: WndProcPtr,
	app: AppHandle,
}

#[cfg(windows)]
static SUBCLASS: Mutex<Option<SubclassState>> = Mutex::new(None);

#[cfg(windows)]
const GWLP_WNDPROC: i32 = -4;
#[cfg(windows)]
const WM_WTSSESSION_CHANGE: u32 = 0x02B4;
#[cfg(windows)]
const WM_POWERBROADCAST: u32 = 0x0218;
#[cfg(windows)]
const WTS_SESSION_LOCK: usize = 0x8;
#[cfg(windows)]
const PBT_APMSUSPEND: isize = 0x4;
#[cfg(windows)]
const NOTIFY_FOR_THIS_SESSION: u32 = 0;

#[cfg(windows)]
unsafe extern "system" fn session_wndproc(
	hwnd: *mut c_void,
	msg: u32,
	wparam: usize,
	lparam: isize,
) -> isize {
	let captured = SUBCLASS
		.lock()
		.ok()
		.and_then(|st| st.as_ref().map(|s| (s.original, s.app.clone())));
	if let Some((original, app)) = captured {
		let should_lock = (msg == WM_WTSSESSION_CHANGE && wparam == WTS_SESSION_LOCK)
			|| (msg == WM_POWERBROADCAST && lparam == PBT_APMSUSPEND);
		if should_lock {
			perform_lock(&app);
		}
		return CallWindowProcW(original, hwnd, msg, wparam, lparam);
	}
	DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(windows)]
pub fn register_session_lock(app: &AppHandle) {
	let Some(win) = app.get_webview_window("main") else {
		return;
	};
	let Ok(hwnd) = win.hwnd() else {
		return;
	};
	let hwnd_ptr = hwnd.0 as *mut c_void;
	unsafe {
		WTSRegisterSessionNotification(hwnd_ptr, NOTIFY_FOR_THIS_SESSION);
		let new_proc = session_wndproc as *const () as WndProcPtr;
		let original = SetWindowLongPtrW(hwnd_ptr, GWLP_WNDPROC, new_proc);
		if let Ok(mut guard) = SUBCLASS.lock() {
			*guard = Some(SubclassState { original, app: app.clone() });
		}
	}
}

#[cfg(not(windows))]
pub fn register_session_lock(_app: &AppHandle) {}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn pin_validation_rules() {
		assert!(validate_secret(LockMode::Pin, "824135").is_ok());
		assert!(validate_secret(LockMode::Pin, "135791").is_ok());
		assert!(validate_secret(LockMode::Pin, "12345").is_err());
		assert!(validate_secret(LockMode::Pin, "12345a").is_err());
		assert!(validate_secret(LockMode::Pin, "123456").is_err());
		assert!(validate_secret(LockMode::Pin, "654321").is_err());
		assert!(validate_secret(LockMode::Pin, "012345").is_err());
		assert!(validate_secret(LockMode::Pin, "111111").is_err());
		assert!(validate_secret(LockMode::Pin, "000000").is_err());
		assert!(validate_secret(LockMode::Pin, "696969").is_err());
	}

	#[test]
	fn password_validation_rules() {
		assert!(validate_secret(LockMode::Password, "Correct-Horse9X").is_ok());
		assert!(validate_secret(LockMode::Password, "short1A!").is_err());
		assert!(validate_secret(LockMode::Password, "alllowercase1!").is_err());
		assert!(validate_secret(LockMode::Password, "ALLUPPERCASE1!").is_err());
		assert!(validate_secret(LockMode::Password, "NoDigitsHere!Xx").is_err());
		assert!(validate_secret(LockMode::Password, "NoSymbols4XxYy").is_err());
		assert!(validate_secret(LockMode::Password, "Aaaallll111!").is_err());
		assert!(validate_secret(LockMode::Password, "Qwerty123!X").is_err());
		assert!(validate_secret(LockMode::Password, "12345Ab!Xy").is_err());
	}

	#[test]
	fn lockout_ladder_matches_spec() {
		assert_eq!(lockout_delay_sec(1), 0);
		assert_eq!(lockout_delay_sec(3), 0);
		assert_eq!(lockout_delay_sec(4), 5);
		assert_eq!(lockout_delay_sec(5), 15);
		assert_eq!(lockout_delay_sec(6), 30);
		assert_eq!(lockout_delay_sec(7), 60);
		assert_eq!(lockout_delay_sec(99), 60);
	}

	#[test]
	fn redacts_emails_and_paths() {
		assert_eq!(
			redact_line("Signed in as john.doe@gmail.com ok"),
			"Signed in as [redacted-email] ok"
		);
		assert_eq!(
			redact_line("Uploaded 'C:\\Users\\Bob\\Videos\\clip.mp4' done"),
			"Uploaded '[redacted-path]' done"
		);
		assert_eq!(
			redact_line("path=/home/bob/Pictures/x.jpg end"),
			"path=[redacted-path] end"
		);
		assert_eq!(redact_line("no secrets here"), "no secrets here");
		assert_eq!(
			redact_line("see https://example.com/x.png now"),
			"see https://example.com/x.png now"
		);
		assert_eq!(
			redact_line("token for user@host.com expired"),
			"token for [redacted-email] expired"
		);
	}

	#[test]
	fn redact_line_handles_multibyte_and_newlines() {
		assert_eq!(
			redact_line("файл - user@host.com\n"),
			"файл - [redacted-email]\n"
		);
		let redacted = redact_bytes(b"line one a@b.co\nline two\n");
		assert_eq!(
			String::from_utf8(redacted).unwrap(),
			"line one [redacted-email]\nline two\n"
		);
	}

	#[test]
	fn sanitize_error_truncates_and_redacts() {
		assert_eq!(sanitize_error_text("fail 'C:\\x\\y.jpg': boom"), "fail '[redacted-path]': boom");
		let long = "x".repeat(500);
		assert_eq!(sanitize_error_text(&long).chars().count(), 160);
	}
}