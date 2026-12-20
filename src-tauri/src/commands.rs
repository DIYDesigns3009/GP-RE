use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tauri::{Emitter, LogicalPosition, LogicalSize, Manager, Rect, State};

use gp_re_lib::auth::StoredAccount;
use gp_re_lib::crypto::VaultKey;
use gp_re_lib::droidguard;
use gp_re_lib::models::{Collection, CollectionItem, MediaItem};

use crate::lock::{self, LockStatusInfo, SanitizedTaskStatus};

pub struct EmbeddedSession {
	pub session_id: u64,
	pub webview: tauri::Webview,
}

pub struct AppState {
	pub db_path: Mutex<PathBuf>,
	pub embedded: Mutex<Option<EmbeddedSession>>,
	pub next_session_id: AtomicU64,
	pub backup_running: AtomicBool,
	pub backup_paused: Arc<AtomicBool>,
	pub backup_last_pct: AtomicU64,
	pub backup_pause_notify: Arc<tokio::sync::Notify>,
	pub vault_key: Arc<RwLock<Option<VaultKey>>>,
	pub lock_state_locked: Arc<AtomicBool>,
	pub last_activity_unix: Arc<AtomicI64>,
	pub lockscreen_tasks: Arc<Mutex<Vec<SanitizedTaskStatus>>>,
}

impl AppState {
	pub fn db_path(&self) -> Result<PathBuf, String> {
		self.db_path
			.lock()
			.map(|g| g.clone())
			.map_err(|_| "Failed to lock app state".to_string())
	}

	pub fn log_path(&self) -> Result<PathBuf, String> {
		let db = self.db_path()?;
		let dir = db
			.parent()
			.map(|p| p.to_path_buf())
			.unwrap_or_else(|| PathBuf::from("."));
		Ok(dir.join("GP-Re.log"))
	}
}

pub fn close_active_embedded(state: &AppState) {
	let prev = state.embedded.lock().ok().and_then(|mut g| g.take());
	if let Some(sess) = prev {
		let _ = sess.webview.close();
	}
}

fn close_embedded_if_session(app: &tauri::AppHandle, session_id: u64) {
	let state = app.state::<AppState>();
	let matched = state.embedded.lock().ok().and_then(|mut g| {
		if g.as_ref().map(|s| s.session_id) == Some(session_id) {
			g.take()
		} else {
			None
		}
	});
	if let Some(sess) = matched {
		let _ = sess.webview.close();
	}
}

fn is_session_active(app: &tauri::AppHandle, session_id: u64) -> bool {
	let state = app.state::<AppState>();
	state
		.embedded
		.lock()
		.ok()
		.and_then(|g| g.as_ref().map(|s| s.session_id == session_id))
		.unwrap_or(false)
}

fn make_task(
	id: &str,
	kind: &str,
	title: &str,
	status: &str,
	progress_pct: f32,
	completed_items: u32,
	total_items: u32,
	speed_bps: Option<f64>,
	eta_sec: Option<u64>,
	message: Option<String>,
	error_code: Option<String>,
) -> SanitizedTaskStatus {
	SanitizedTaskStatus {
		id: id.to_string(),
		kind: kind.to_string(),
		title: title.to_string(),
		status: status.to_string(),
		progress_pct,
		completed_items,
		total_items,
		speed_bps,
		eta_sec,
		message,
		error_code,
		updated_at: gp_re_lib::crypto::unix_now(),
	}
}

fn is_allowed_google_auth_url(url: &tauri::Url) -> bool {
	if url.as_str() == "about:blank" {
		return true;
	}
	if url.scheme() != "https" {
		return false;
	}
	let Some(host) = url.host_str() else {
		return false;
	};
	let h = host.to_ascii_lowercase();
	const ALLOWED_ROOTS: [&str; 5] = [
		"google.com",
		"googleapis.com",
		"gstatic.com",
		"googleusercontent.com",
		"youtube.com",
	];
	ALLOWED_ROOTS
		.iter()
		.any(|root| h == *root || h.ends_with(&format!(".{root}")))
}

#[derive(Serialize, Clone)]
pub struct DeviceIdentity {
	pub device_id: String,
	pub android_id: String,
	pub spoof: String,
	pub brand: String,
	pub model: String,
	pub os_version: String,
	pub sdk_int: i32,
	pub build_fingerprint: String,
	pub user_agent: String,
}

impl From<gp_re_lib::DeviceIdentity> for DeviceIdentity {
	fn from(d: gp_re_lib::DeviceIdentity) -> Self {
		let user_agent = d.user_agent();
		Self {
			device_id: d.device_id,
			android_id: d.android_id,
			spoof: d.spoof,
			brand: d.brand,
			model: d.model,
			os_version: d.os_version,
			sdk_int: d.sdk_int,
			build_fingerprint: d.build_fingerprint,
			user_agent,
		}
	}
}

#[derive(Serialize, Clone)]
pub struct DeviceProfileInfo {
	pub spoof: String,
	pub label: String,
	pub model: String,
	pub os_version: String,
	pub sdk_int: i32,
	pub build_fingerprint: String,
}

#[derive(Serialize, Clone)]
pub struct SessionInfo {
	pub email: Option<String>,
	pub display_name: Option<String>,
	pub avatar_url: Option<String>,
	pub expires_at: Option<i64>,
	pub account_id: Option<String>,
	pub has_refresh_token: bool,
}

impl From<gp_re_lib::auth::AuthTokens> for SessionInfo {
	fn from(t: gp_re_lib::auth::AuthTokens) -> Self {
		Self {
			email: t.email,
			display_name: t.display_name,
			avatar_url: t.avatar_url,
			expires_at: t.expires_at,
			account_id: t.account_id,
			has_refresh_token: t.refresh_token.is_some(),
		}
	}
}

#[derive(Serialize, Clone)]
pub struct AccountInfo {
	pub id: String,
	pub email: String,
	pub display_name: Option<String>,
	pub avatar_url: Option<String>,
	pub account_id: Option<String>,
	pub expires_at: Option<i64>,
	pub has_refresh_token: bool,
	pub added_at: i64,
	pub is_active: bool,
	pub label: Option<String>,
	pub backup_enabled: bool,
	pub backup_quality: String,
}

impl From<StoredAccount> for AccountInfo {
	fn from(a: StoredAccount) -> Self {
		Self {
			id: a.id,
			email: a.email,
			display_name: a.display_name,
			avatar_url: a.avatar_url,
			account_id: a.account_id,
			expires_at: a.expires_at,
			has_refresh_token: a.refresh_token.is_some(),
			added_at: a.added_at,
			is_active: a.is_active,
			label: a.label,
			backup_enabled: a.backup_enabled,
			backup_quality: a.backup_quality,
		}
	}
}

#[derive(Serialize, Clone)]
pub struct BootstrapState {
	pub device: DeviceIdentity,
	pub session: Option<SessionInfo>,
	pub accounts: Vec<AccountInfo>,
	pub settings: AppSettingsInfo,
	pub media_items: Vec<MediaItem>,
	pub locked: bool,
	pub lock_status: LockStatusInfo,
}

#[derive(Serialize, Clone)]
pub struct G1EligibilityResult {
	pub status: String,
	pub label: String,
	pub is_unlimited: bool,
}

#[derive(Serialize, Clone)]
pub struct DeviceKeyResultInfo {
	pub token: String,
	pub client_uuid: String,
	pub attestation_passed: bool,
	pub flag_8: i64,
	pub flag_8_explanation: String,
}

#[derive(Serialize, Clone)]
pub struct BackupQueueItem {
	pub id: i64,
	pub local_path: String,
	pub file_size: Option<i64>,
	pub status: String,
	pub created_at: Option<i64>,
	pub updated_at: Option<i64>,
	pub error_message: Option<String>,
	pub sort_order: i64,
	pub resumable: bool,
}

#[derive(Serialize, Clone)]
pub struct AppSettingsInfo {
	pub data_dir: String,
	pub db_path: String,
	pub upload_concurrency: usize,
	pub upload_protocol: String,
	pub theme: String,
	pub app_version: String,
}

#[derive(Serialize, Clone)]
pub struct LogEntry {
	pub timestamp: String,
	pub level: String,
	pub message: String,
}

#[derive(Serialize, Deserialize)]
struct BackupBundle {
	version: u32,
	exported_at: i64,
	device_identity: gp_re_lib::DeviceIdentity,
	settings: BTreeMap<String, String>,
	accounts: Vec<StoredAccount>,
}

#[derive(Serialize, Clone)]
pub struct ExportImportSummary {
	pub path: String,
	pub accounts_count: usize,
	pub settings_count: usize,
}

#[derive(Serialize, Clone)]
pub struct UploadBatchSummary {
	pub uploaded: usize,
	pub failed: usize,
	pub paused: bool,
	pub last_error: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct SyncLibrarySummary {
	pub items_synced: usize,
	pub collections_synced: usize,
}

#[derive(Serialize, Clone)]
pub struct MediaPageResult {
	pub items: Vec<MediaItem>,
	pub total_count: usize,
	pub favorite_count: usize,
	pub has_more: bool,
}

async fn resolve_active_client(
	db_path: &Path,
) -> Result<(gp_re_lib::DeviceIdentity, StoredAccount, gp_re_lib::GrpcWebClient), String> {
	let device = gp_re_lib::DeviceIdentity::load_or_create(db_path).map_err(|e| e.to_string())?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path.to_path_buf())
		.map_err(|e| e.to_string())?;
	let mut account = oauth
		.get_active_account()
		.map_err(|e| e.to_string())?
		.ok_or_else(|| "Sign in first to perform cloud operations".to_string())?;

	let now = gp_re_lib::auth::android_auth::unix_now();
	let needs_refresh = !account.access_token.starts_with("ya29.")
		|| account.expires_at.map(|exp| exp <= now + 300).unwrap_or(false);
	if needs_refresh && account.refresh_token.is_some() {
		match oauth.refresh_account(&account.id).await {
			Ok(refreshed) => {
				account = refreshed;
			}
			Err(e) => {
				tracing::warn!("Auto-refresh before RPC failed for {}: {}", account.email, e);
			}
		}
	}

	let client = gp_re_lib::GrpcWebClient::new(device.clone(), account.access_token.clone());
	Ok((device, account, client))
}

pub fn read_settings_from_db(db_path: &Path) -> Result<AppSettingsInfo, String> {
	let db = gp_re_lib::Database::new(db_path).map_err(|e| e.to_string())?;
	let upload_concurrency = db
		.get_setting("upload_concurrency")
		.map_err(|e| e.to_string())?
		.and_then(|v| v.parse::<usize>().ok())
		.unwrap_or(1)
		.clamp(1, 8);
	let upload_protocol = db
		.get_setting("upload_protocol")
		.map_err(|e| e.to_string())?
		.filter(|p| matches!(p.as_str(), "http1" | "http2" | "http3"))
		.unwrap_or_else(|| "http3".to_string());
	let theme = db
		.get_setting("theme")
		.map_err(|e| e.to_string())?
		.filter(|t| matches!(t.as_str(), "dark" | "light" | "system"))
		.unwrap_or_else(|| "system".to_string());
	let data_dir = db_path
		.parent()
		.map(|p| p.display().to_string())
		.unwrap_or_else(|| ".".to_string());

	Ok(AppSettingsInfo {
		data_dir,
		db_path: db_path.display().to_string(),
		upload_concurrency,
		upload_protocol,
		theme,
		app_version: env!("CARGO_PKG_VERSION").to_string(),
	})
}

#[tauri::command]
pub fn get_bootstrap_state(state: State<'_, AppState>) -> Result<BootstrapState, String> {
	let db_path = state.db_path()?;
	let locked = state.lock_state_locked.load(Ordering::SeqCst);
	let lock_status = lock::lock_status(&state);
	let settings = read_settings_from_db(&db_path)?;
	let device = gp_re_lib::DeviceIdentity::load_or_create(&db_path)
		.map_err(|e| e.to_string())?
		.into();

	if locked {
		return Ok(BootstrapState {
			device: DeviceIdentity {
				android_id: String::new(),
				..device
			},
			session: None,
			accounts: Vec::new(),
			settings,
			media_items: Vec::new(),
			locked: true,
			lock_status,
		});
	}

	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	let media_items = db.query_media_items(100, 0).map_err(|e| e.to_string())?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path)
		.map_err(|e| e.to_string())?;
	let accounts_raw = oauth.list_accounts().map_err(|e| e.to_string())?;
	let session = accounts_raw
		.iter()
		.find(|a| a.is_active)
		.or_else(|| accounts_raw.first())
		.map(|a| SessionInfo::from(gp_re_lib::auth::AuthTokens::from(a)));
	let accounts = accounts_raw.into_iter().map(AccountInfo::from).collect();

	Ok(BootstrapState {
		device,
		session,
		accounts,
		settings,
		media_items,
		locked: false,
		lock_status,
	})
}

#[tauri::command]
pub fn get_device_identity(state: State<'_, AppState>) -> Result<DeviceIdentity, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let device = gp_re_lib::DeviceIdentity::load_or_create(&db_path)
		.map_err(|e| e.to_string())?;
	Ok(device.into())
}

#[tauri::command]
pub fn get_device_profiles(state: State<'_, AppState>) -> Result<Vec<DeviceProfileInfo>, String> {
	lock::guard(&state)?;
	Ok(gp_re_lib::device::device_profiles()
		.into_iter()
		.map(|p| DeviceProfileInfo {
			spoof: p.spoof.to_string(),
			label: p.label.to_string(),
			model: p.model.to_string(),
			os_version: p.os_version.to_string(),
			sdk_int: p.sdk_int,
			build_fingerprint: p.build_fingerprint.to_string(),
		})
		.collect())
}

#[tauri::command]
pub fn set_device_spoof(state: State<'_, AppState>, spoof: String) -> Result<DeviceIdentity, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let device = gp_re_lib::DeviceIdentity::set_spoof(&db_path, &spoof)
		.map_err(|e| e.to_string())?;
	tracing::info!("Device spoof changed to {} ({})", device.spoof, device.model);
	Ok(device.into())
}

#[tauri::command]
pub fn load_tokens(state: State<'_, AppState>) -> Result<Option<SessionInfo>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path.clone())
		.map_err(|e| e.to_string())?;
	let tokens = oauth.load_tokens().map_err(|e| e.to_string())?;
	Ok(tokens.map(SessionInfo::from))
}

#[tauri::command]
pub async fn list_accounts(
	state: State<'_, AppState>,
	hydrate: Option<bool>,
) -> Result<Vec<AccountInfo>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path.clone())
		.map_err(|e| e.to_string())?;
	let accounts = if hydrate.unwrap_or(false) {
		oauth.hydrate_missing_metadata().await.map_err(|e| e.to_string())?
	} else {
		oauth.list_accounts().map_err(|e| e.to_string())?
	};
	Ok(accounts.into_iter().map(AccountInfo::from).collect())
}

#[tauri::command]
pub fn switch_account(
	state: State<'_, AppState>,
	account_id: String,
) -> Result<AccountInfo, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path.clone())
		.map_err(|e| e.to_string())?;
	let active = oauth.switch_account(&account_id).map_err(|e| {
		tracing::error!("Failed to switch account {}: {}", account_id, e);
		e.to_string()
	})?;
	tracing::info!("Switched active account to {}", active.email);
	Ok(active.into())
}

#[tauri::command]
pub async fn remove_account(
	state: State<'_, AppState>,
	account_id: String,
) -> Result<Option<AccountInfo>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path.clone())
		.map_err(|e| e.to_string())?;
	if let Ok(Some(acc)) = oauth.get_account(&account_id) {
		gp_re_lib::auth::android_auth::revoke_account_tokens(
			&acc.email,
			&acc.access_token,
			acc.refresh_token.as_deref(),
		)
		.await;
	}
	let next_active = oauth.remove_account(&account_id).map_err(|e| {
		tracing::error!("Failed to remove account {}: {}", account_id, e);
		e.to_string()
	})?;
	tracing::info!("Removed account {}", account_id);
	Ok(next_active.map(AccountInfo::from))
}

#[tauri::command]
pub async fn refresh_account_session(
	state: State<'_, AppState>,
	account_id: String,
) -> Result<AccountInfo, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path.clone())
		.map_err(|e| e.to_string())?;
	let refreshed = oauth
		.refresh_account(&account_id)
		.await
		.map_err(|e| {
			tracing::error!("Session refresh failed for {}: {}", account_id, e);
			e.to_string()
		})?;
	if let Some(ref master) = refreshed.refresh_token {
		if let Ok(device) = ensure_device_checked_in(&db_path).await {
			checkin_account_device(&db_path, &refreshed.email, master, &device).await;
		}
	}
	tracing::info!("Refreshed session for {}", refreshed.email);
	Ok(refreshed.into())
}

#[tauri::command]
pub fn update_account_preferences(
	state: State<'_, AppState>,
	account_id: String,
	label: Option<String>,
	backup_enabled: bool,
	backup_quality: String,
) -> Result<AccountInfo, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path).map_err(|e| e.to_string())?;
	let updated = oauth
		.update_account_preferences(&account_id, label, backup_enabled, &backup_quality)
		.map_err(|e| {
			tracing::error!("Failed to update preferences for {}: {}", account_id, e);
			e.to_string()
		})?;
	tracing::info!("Updated preferences for {}", updated.email);
	Ok(updated.into())
}

#[tauri::command]
pub async fn open_account_portal(
	app: tauri::AppHandle,
	state: State<'_, AppState>,
	x: f64,
	y: f64,
	width: f64,
	height: f64,
	is_dark: bool,
	email: String,
	section: Option<String>,
) -> Result<(), String> {
	lock::guard(&state)?;
	close_active_embedded(&state);

	let path = match section.as_deref() {
		Some("device-activity") => "device-activity",
		_ => "",
	};
	let url = format!(
		"https://myaccount.google.com/{}?Email={}",
		path,
		urlencoding::encode(email.trim())
	);
	let parsed_url: tauri::Url = url
		.parse()
		.map_err(|e| format!("bad Google Account URL: {}", e))?;
	let blank_url: tauri::Url = "about:blank".parse().unwrap();

	let window = app
		.get_window("main")
		.ok_or_else(|| "Main window not found".to_string())?;

	let _ = window.set_theme(Some(if is_dark {
		tauri::Theme::Dark
	} else {
		tauri::Theme::Light
	}));

	let session_id = state.next_session_id.fetch_add(1, Ordering::Relaxed) + 1;
	let label = format!("google-account-portal-{}", session_id);
	let bg = if is_dark {
		tauri::webview::Color(22, 25, 34, 255)
	} else {
		tauri::webview::Color(255, 255, 255, 255)
	};

	let builder = tauri::webview::WebviewBuilder::new(&label, tauri::WebviewUrl::External(blank_url))
		.devtools(cfg!(debug_assertions))
		.background_color(bg)
		.focused(true)
		.on_navigation(is_allowed_google_auth_url)
		.on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);

	let webview = window
		.add_child(
			builder,
			LogicalPosition::new(x.max(0.0), y.max(0.0)),
			LogicalSize::new(width.max(240.0), height.max(240.0)),
		)
		.map_err(|e| e.to_string())?;

	apply_webview_color_scheme(&webview, is_dark);
	webview.navigate(parsed_url).map_err(|e| e.to_string())?;

	{
		let mut guard = state
			.embedded
			.lock()
			.map_err(|_| "Failed to lock embedded session state".to_string())?;
		*guard = Some(EmbeddedSession {
			session_id,
			webview,
		});
	}

	tracing::info!("Opened Google Account portal for {}", email.trim());
	Ok(())
}

fn format_storage_bytes(bytes: i64) -> String {
	if bytes <= 0 {
		return "0 MB".to_string();
	}
	let gb = (bytes as f64) / 1_073_741_824.0;
	if gb >= 0.1 {
		format!("{:.2} GB", gb)
	} else {
		let mb = (bytes as f64) / 1_048_576.0;
		format!("{:.1} MB", mb)
	}
}

fn summarize_storage_quota(
	resp: &gp_re_lib::grpc::PhotosReadStorageQuotaResponse,
) -> G1EligibilityResult {
	let g1 = gp_re_lib::grpc::G1Eligibility::from_wrapper(resp.g1_eligibility.as_ref());
	if let Some(ref q) = resp.quota {
		let unlimited = q.unlimited.unwrap_or(false);
		let limit = q.limit_bytes.unwrap_or(0);
		let used = q.used_bytes.unwrap_or(0);
		let photos_used = q.photos_used_bytes.unwrap_or(0);
		tracing::info!(
			"Storage quota: unlimited={}, used={}, limit={}, photos_used={}, g1={}",
			unlimited,
			used,
			limit,
			photos_used,
			g1.label()
		);
		if unlimited {
			return G1EligibilityResult {
				status: "allowed".to_string(),
				label: format!("Unlimited Storage ({} used)", format_storage_bytes(used)),
				is_unlimited: true,
			};
		}
		if limit > 0 {
			let base = format!(
				"{} / {} used",
				format_storage_bytes(used),
				format_storage_bytes(limit)
			);
			let label = if g1 == gp_re_lib::grpc::G1Eligibility::Unknown {
				base
			} else {
				format!("{} · {}", base, g1.label())
			};
			return G1EligibilityResult {
				status: if g1 == gp_re_lib::grpc::G1Eligibility::Unknown {
					"allowed".to_string()
				} else {
					g1.status_key().to_string()
				},
				label,
				is_unlimited: false,
			};
		}
	}
	G1EligibilityResult {
		status: g1.status_key().to_string(),
		label: g1.label().to_string(),
		is_unlimited: g1.is_unlimited(),
	}
}

#[tauri::command]
pub async fn check_account_g1_eligibility(
	state: State<'_, AppState>,
	account_id: String,
) -> Result<G1EligibilityResult, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let device = gp_re_lib::DeviceIdentity::load_or_create(&db_path)
		.map_err(|e| e.to_string())?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path)
		.map_err(|e| e.to_string())?;
	let account = oauth
		.get_account(&account_id)
		.map_err(|e| e.to_string())?
		.ok_or_else(|| "Account not found".to_string())?;

	let client = gp_re_lib::GrpcWebClient::new(device, account.access_token);
	let quota_resp = client
		.photos_read_storage_quota()
		.await
		.map_err(|e| {
			tracing::warn!("Storage quota check failed for {}: {}", account.email, e);
			e.to_string()
		})?;

	let summary = summarize_storage_quota(&quota_resp);
	tracing::info!("Storage check for {}: {}", account.email, summary.label);
	Ok(summary)
}

#[tauri::command]
pub async fn sign_out(state: State<'_, AppState>) -> Result<Option<AccountInfo>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path.clone())
		.map_err(|e| e.to_string())?;
	if let Some(active) = oauth.get_active_account().map_err(|e| e.to_string())? {
		gp_re_lib::auth::android_auth::revoke_account_tokens(
			&active.email,
			&active.access_token,
			active.refresh_token.as_deref(),
		)
		.await;
		let next = oauth.remove_account(&active.id).map_err(|e| e.to_string())?;
		tracing::info!("Signed out of {}", active.email);
		return Ok(next.map(AccountInfo::from));
	}
	Ok(None)
}

#[cfg(windows)]
async fn prepare_embedded_webview_profile(webview: &tauri::Webview, is_dark: bool) {
	use webview2_com::Microsoft::Web::WebView2::Win32::*;
	use windows_core::Interface;

	let (tx, rx) = tokio::sync::oneshot::channel::<()>();
	let _ = webview.with_webview(move |w| {
		let _ = (|| -> Option<()> {
			let controller = w.controller();
			let core = unsafe { controller.CoreWebView2() }.ok()?;
			if let Ok(core13) = core.cast::<ICoreWebView2_13>() {
				if let Ok(profile) = unsafe { core13.Profile() } {
					let scheme = if is_dark {
						COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK
					} else {
						COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT
					};
					let _ = unsafe { profile.SetPreferredColorScheme(scheme) };
				}
			}
			if let Ok(core2) = core.cast::<ICoreWebView2_2>() {
				if let Ok(cookie_manager) = unsafe { core2.CookieManager() } {
					let _ = unsafe { cookie_manager.DeleteAllCookies() };
				}
			}
			Some(())
		})();
		let _ = tx.send(());
	});
	let _ = tokio::time::timeout(std::time::Duration::from_secs(2), rx).await;
}

#[cfg(not(windows))]
async fn prepare_embedded_webview_profile(_webview: &tauri::Webview, _is_dark: bool) {}

#[cfg(windows)]
pub fn apply_webview_color_scheme_mode(webview: &tauri::Webview, is_dark: Option<bool>) {
	use webview2_com::Microsoft::Web::WebView2::Win32::*;
	use windows_core::Interface;

	let _ = webview.with_webview(move |w| {
		let controller = w.controller();
		if let Ok(core) = unsafe { controller.CoreWebView2() } {
			if let Ok(core13) = core.cast::<ICoreWebView2_13>() {
				if let Ok(profile) = unsafe { core13.Profile() } {
					let scheme = match is_dark {
						Some(true) => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
						Some(false) => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
						None => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
					};
					let _ = unsafe { profile.SetPreferredColorScheme(scheme) };
				}
			}
		}
	});
}

#[cfg(not(windows))]
pub fn apply_webview_color_scheme_mode(_webview: &tauri::Webview, _is_dark: Option<bool>) {}

pub fn apply_webview_color_scheme(webview: &tauri::Webview, is_dark: bool) {
	apply_webview_color_scheme_mode(webview, Some(is_dark));
}

#[cfg(windows)]
async fn read_oauth_token_async(webview: &tauri::Webview) -> Option<String> {
	use webview2_com::{GetCookiesCompletedHandler, take_pwstr};
	use webview2_com::Microsoft::Web::WebView2::Win32::*;
	use windows_core::{HSTRING, Interface, PCWSTR, PWSTR};

	let (tx, rx) = tokio::sync::oneshot::channel::<Option<String>>();
	let tx_cell = Arc::new(Mutex::new(Some(tx)));
	let tx_fail = tx_cell.clone();

	let dispatched = webview.with_webview(move |w| {
		let started: Option<()> = (|| {
			let controller = w.controller();
			let core = unsafe { controller.CoreWebView2() }.ok()?;
			let core2 = core.cast::<ICoreWebView2_2>().ok()?;
			let cookie_manager = unsafe { core2.CookieManager() }.ok()?;
			let uri = HSTRING::from("https://accounts.google.com");
			let tx_done = tx_cell.clone();

			unsafe {
				cookie_manager
					.GetCookies(
						PCWSTR::from_raw(uri.as_ptr()),
						&GetCookiesCompletedHandler::create(Box::new(
							move |error_code, cookies| {
								let found: Option<String> = (|| {
									error_code.ok()?;
									let list = cookies?;
									let mut count = 0u32;
									list.Count(&mut count).ok()?;
									for idx in 0..count {
										let cookie = list.GetValueAtIndex(idx).ok()?;
										let mut name_ptr = PWSTR::null();
										cookie.Name(&mut name_ptr).ok()?;
										let name = take_pwstr(name_ptr);
										let mut value_ptr = PWSTR::null();
										cookie.Value(&mut value_ptr).ok()?;
										let value = take_pwstr(value_ptr);
										if name == "oauth_token" && !value.is_empty() {
											return Some(value);
										}
									}
									None
								})();
								if let Ok(mut guard) = tx_done.lock() {
									if let Some(sender) = guard.take() {
										let _ = sender.send(found);
									}
								}
								Ok(())
							},
						)),
					)
					.ok()?;
			}
			Some(())
		})();

		if started.is_none() {
			if let Ok(mut guard) = tx_fail.lock() {
				if let Some(sender) = guard.take() {
					let _ = sender.send(None);
				}
			}
		}
	});

	if dispatched.is_err() {
		return None;
	}

	match tokio::time::timeout(std::time::Duration::from_secs(3), rx).await {
		Ok(Ok(tok)) => tok,
		_ => None,
	}
}

#[cfg(not(windows))]
async fn read_oauth_token_async(_webview: &tauri::Webview) -> Option<String> {
	None
}

async fn ensure_device_checked_in(db_path: &Path) -> Result<gp_re_lib::DeviceIdentity, String> {
	let device = gp_re_lib::DeviceIdentity::load_or_create(db_path).map_err(|e| e.to_string())?;
	let (checked_spoof, existing_token, existing_digest) = {
		let db = gp_re_lib::Database::new(db_path).map_err(|e| e.to_string())?;
		(
			db.get_setting("checkin_spoof").ok().flatten(),
			db.get_setting("checkin_security_token")
				.ok()
				.flatten()
				.and_then(|s| s.parse::<u64>().ok()),
			db.get_setting("checkin_digest").ok().flatten(),
		)
	};

	if checked_spoof.as_deref() == Some(device.spoof.as_str()) && existing_token.is_some() {
		return Ok(device);
	}

	let existing_aid = if existing_token.is_some() {
		u64::from_str_radix(&device.android_id, 16).ok()
	} else {
		None
	};

	match gp_re_lib::device::checkin::perform_checkin(
		&device,
		existing_aid,
		existing_token,
		existing_digest.as_deref(),
		None,
	)
	.await
	{
		Ok(res) => {
			let updated = gp_re_lib::DeviceIdentity::update_android_id(db_path, &res.android_id)
				.map_err(|e| e.to_string())?;
			if let Ok(db) = gp_re_lib::Database::new(db_path) {
				let _ = db.set_setting("checkin_security_token", &res.security_token.to_string());
				let _ = db.set_setting("checkin_spoof", &updated.spoof);
				if let Some(ref d) = res.digest {
					let _ = db.set_setting("checkin_digest", d);
				}
			}
			tracing::info!(
				"GSF device checkin succeeded for {} ({}): android_id={}",
				updated.model,
				updated.spoof,
				updated.android_id
			);
			Ok(updated)
		}
		Err(e) => {
			tracing::warn!("GSF device checkin failed (continuing with local android_id): {}", e);
			Ok(device)
		}
	}
}

async fn checkin_account_device(
	db_path: &Path,
	email: &str,
	master_token: &str,
	device: &gp_re_lib::DeviceIdentity,
) {
	let Some(android_tok) =
		gp_re_lib::auth::android_auth::fetch_android_checkin_token(email, master_token, device)
			.await
	else {
		tracing::warn!("Could not obtain service=android token for authenticated GSF checkin");
		return;
	};

	let (existing_token, existing_digest) = {
		let Ok(db) = gp_re_lib::Database::new(db_path) else {
			return;
		};
		(
			db.get_setting("checkin_security_token")
				.ok()
				.flatten()
				.and_then(|s| s.parse::<u64>().ok()),
			db.get_setting("checkin_digest").ok().flatten(),
		)
	};
	let existing_aid = u64::from_str_radix(&device.android_id, 16).ok();

	match gp_re_lib::device::checkin::perform_checkin(
		device,
		existing_aid,
		existing_token,
		existing_digest.as_deref(),
		Some((email, &android_tok)),
	)
	.await
	{
		Ok(res) => {
			let _ = gp_re_lib::DeviceIdentity::update_android_id(db_path, &res.android_id);
			if let Ok(db) = gp_re_lib::Database::new(db_path) {
				let _ = db.set_setting("checkin_security_token", &res.security_token.to_string());
				let _ = db.set_setting("checkin_spoof", &device.spoof);
				if let Some(ref d) = res.digest {
					let _ = db.set_setting("checkin_digest", d);
				}
			}
			tracing::info!(
				"Authenticated GSF checkin succeeded for {} as {} ({}, android_id={})",
				email,
				device.model,
				device.spoof,
				res.android_id
			);
		}
		Err(e) => {
			tracing::warn!("Authenticated GSF checkin failed for {}: {}", email, e);
		}
	}
}

#[tauri::command]
pub async fn start_embedded_login(
	app: tauri::AppHandle,
	state: State<'_, AppState>,
	x: f64,
	y: f64,
	width: f64,
	height: f64,
	is_dark: bool,
	reauth_email: Option<String>,
) -> Result<(), String> {
	lock::guard(&state)?;
	close_active_embedded(&state);

	let db_path = state.db_path()?;
	let device = ensure_device_checked_in(&db_path).await?;
	let clean_reauth = reauth_email
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty());
	let url = gp_re_lib::auth::embedded_login::embedded_setup_url(&device, clean_reauth);
	let ua = gp_re_lib::auth::embedded_login::webview_user_agent(&device, is_dark);
	tracing::info!("Starting in-window EmbeddedSetup login (dark={}): {}", is_dark, url);

	let parsed_url: tauri::Url = url
		.parse()
		.map_err(|e| format!("bad EmbeddedSetup URL: {}", e))?;
	let blank_url: tauri::Url = "about:blank".parse().unwrap();

	let window = app
		.get_window("main")
		.ok_or_else(|| "Main window not found".to_string())?;

	let _ = window.set_theme(Some(if is_dark {
		tauri::Theme::Dark
	} else {
		tauri::Theme::Light
	}));

	let session_id = state.next_session_id.fetch_add(1, Ordering::Relaxed) + 1;
	let label = format!("google-embedded-login-{}", session_id);
	let bg = if is_dark {
		tauri::webview::Color(22, 25, 34, 255)
	} else {
		tauri::webview::Color(255, 255, 255, 255)
	};

	let builder = tauri::webview::WebviewBuilder::new(&label, tauri::WebviewUrl::External(blank_url))
		.user_agent(&ua)
		.incognito(true)
		.devtools(cfg!(debug_assertions))
		.background_color(bg)
		.focused(true)
		.on_navigation(is_allowed_google_auth_url)
		.on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);

	let webview = window
		.add_child(
			builder,
			LogicalPosition::new(x.max(0.0), y.max(0.0)),
			LogicalSize::new(width.max(240.0), height.max(240.0)),
		)
		.map_err(|e| e.to_string())?;

	prepare_embedded_webview_profile(&webview, is_dark).await;
	webview.navigate(parsed_url).map_err(|e| e.to_string())?;

	{
		let mut guard = state
			.embedded
			.lock()
			.map_err(|_| "Failed to lock embedded session state".to_string())?;
		*guard = Some(EmbeddedSession {
			session_id,
			webview: webview.clone(),
		});
	}

	let app_clone = app.clone();
	tauri::async_runtime::spawn(async move {
		match poll_embedded_login(&app_clone, session_id, webview, device, db_path).await {
			Ok(Some(account)) => {
				close_embedded_if_session(&app_clone, session_id);
				let _ = app_clone.emit("embedded-login-done", account);
			}
			Ok(None) => {}
			Err(e) => {
				tracing::error!("Embedded login failed: {}", e);
				close_embedded_if_session(&app_clone, session_id);
				let _ = app_clone.emit("embedded-login-error", e);
			}
		}
	});

	Ok(())
}

async fn poll_embedded_login(
	app: &tauri::AppHandle,
	session_id: u64,
	webview: tauri::Webview,
	device: gp_re_lib::DeviceIdentity,
	db_path: PathBuf,
) -> Result<Option<AccountInfo>, String> {
	let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(300);

	loop {
		if !is_session_active(app, session_id) {
			return Ok(None);
		}
		if tokio::time::Instant::now() > deadline {
			return Err("Google sign-in timed out (5 minutes).".to_string());
		}

		if let Some(oauth_token) = read_oauth_token_async(&webview).await {
			if !is_session_active(app, session_id) {
				return Ok(None);
			}
			tracing::info!("Captured oauth_token cookie, exchanging for account session");
			let result = gp_re_lib::auth::embedded_login::exchange_oauth_token(
				&oauth_token,
				&device,
			)
			.await
			.map_err(|e| e.to_string())?;

			let oauth = gp_re_lib::auth::OAuthManager::new(db_path.clone())
				.map_err(|e| e.to_string())?;
			let stored = oauth.store_embedded(&result).map_err(|e| e.to_string())?;
			if let Some(ref master) = stored.refresh_token {
				checkin_account_device(&db_path, &stored.email, master, &device).await;
			}
			tracing::info!("Embedded login succeeded for {}", stored.email);
			return Ok(Some(stored.into()));
		}

		tokio::time::sleep(std::time::Duration::from_millis(900)).await;
	}
}

#[tauri::command]
pub fn update_embedded_login_bounds(
	state: State<'_, AppState>,
	x: f64,
	y: f64,
	width: f64,
	height: f64,
) -> Result<(), String> {
	lock::guard(&state)?;
	let webview = state
		.embedded
		.lock()
		.ok()
		.and_then(|g| g.as_ref().map(|s| s.webview.clone()));
	if let Some(wv) = webview {
		let _ = wv.set_bounds(Rect {
			position: LogicalPosition::new(x.max(0.0), y.max(0.0)).into(),
			size: LogicalSize::new(width.max(100.0), height.max(100.0)).into(),
		});
	}
	Ok(())
}

#[tauri::command]
pub fn set_embedded_login_visible(
	state: State<'_, AppState>,
	visible: bool,
) -> Result<(), String> {
	lock::guard(&state)?;
	let webview = state
		.embedded
		.lock()
		.ok()
		.and_then(|g| g.as_ref().map(|s| s.webview.clone()));
	if let Some(wv) = webview {
		if visible {
			let _ = wv.show();
		} else {
			let _ = wv.hide();
		}
	}
	Ok(())
}

#[tauri::command]
pub fn cancel_embedded_login(state: State<'_, AppState>) -> Result<(), String> {
	lock::guard(&state)?;
	close_active_embedded(&state);
	Ok(())
}

#[tauri::command]
pub async fn check_g1_eligibility(state: State<'_, AppState>) -> Result<G1EligibilityResult, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let (_, account, client) = resolve_active_client(&db_path).await?;
	let quota_resp = client
		.photos_read_storage_quota()
		.await
		.map_err(|e| {
			tracing::warn!("Storage quota check failed for {}: {}", account.email, e);
			e.to_string()
		})?;

	let summary = summarize_storage_quota(&quota_resp);
	tracing::info!("Storage check for {}: {}", account.email, summary.label);
	Ok(summary)
}

#[tauri::command]
pub fn get_media_items(
	state: State<'_, AppState>,
	limit: Option<i32>,
	offset: Option<i32>,
) -> Result<Vec<MediaItem>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.query_media_items(limit.unwrap_or(100), offset.unwrap_or(0))
		.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_media_page(
	state: State<'_, AppState>,
	limit: Option<i32>,
	offset: Option<i32>,
	favorites_only: Option<bool>,
) -> Result<MediaPageResult, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	let lim = limit.unwrap_or(120).clamp(1, 500);
	let off = offset.unwrap_or(0).max(0);
	let fav_only = favorites_only.unwrap_or(false);
	let (total_count, favorite_count) = db.count_media_items().map_err(|e| e.to_string())?;
	let items = db
		.query_media_items_filtered(lim, off, fav_only)
		.map_err(|e| e.to_string())?;
	let scope_total = if fav_only { favorite_count } else { total_count };
	let has_more = (off as usize) + items.len() < scope_total;
	Ok(MediaPageResult {
		items,
		total_count,
		favorite_count,
		has_more,
	})
}

#[tauri::command]
pub async fn sync_library(
	app: tauri::AppHandle,
	state: State<'_, AppState>,
) -> Result<SyncLibrarySummary, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let vault_key = lock::vault_key_of(&state);
	let (device, account, client) = resolve_active_client(&db_path).await?;
	let sync_key = format!("sync_token_{}", account.id);
	let mut resume_token: Option<String> = None;
	let mut items_synced = 0usize;
	let mut collections_synced = 0usize;
	let mut seen_item_ids = std::collections::HashSet::new();
	let mut seen_collection_ids = std::collections::HashSet::new();
	let mut completed_all_pages = false;

	lock::push_task(
		&app,
		&state,
		make_task(
			"sync",
			"sync",
			"Library Sync",
			"running",
			0.0,
			0,
			0,
			None,
			None,
			Some("Fetching library pages…".to_string()),
			None,
		),
	);

	for _ in 0..500 {
		let page = client
			.photos_sync_user_media(resume_token.as_deref(), None)
			.await
			.map_err(|e| {
				tracing::error!(
					"Library sync failed for {} ({}): {}",
					account.email,
					device.model,
					e
				);
				lock::push_task(
					&app,
					&state,
					make_task(
						"sync",
						"sync",
						"Library Sync",
						"error",
						0.0,
						items_synced as u32,
						0,
						None,
						None,
						None,
						Some(lock::sanitize_error_text(&e.to_string())),
					),
				);
				e.to_string()
			})?;

		let db = gp_re_lib::Database::with_key(&db_path, vault_key.clone())
			.map_err(|e| e.to_string())?;
		for item in &page.items {
			if !item.trashed {
				seen_item_ids.insert(item.id.clone());
				db.upsert_media_item(item).map_err(|e| e.to_string())?;
				items_synced += 1;
			}
		}
		for col in &page.collections {
			seen_collection_ids.insert(col.id.clone());
			db.upsert_collection(col).map_err(|e| e.to_string())?;
			collections_synced += 1;
		}
		if let Some(ref st) = page.next_sync_token {
			let _ = db.set_setting(&sync_key, st);
		}

		lock::push_task(
			&app,
			&state,
			make_task(
				"sync",
				"sync",
				"Library Sync",
				"running",
				0.0,
				items_synced as u32,
				0,
				None,
				None,
				Some(format!("Synced {} item(s) so far", items_synced)),
				None,
			),
		);

		resume_token = page.next_resume_token;
		if resume_token.is_none() {
			completed_all_pages = true;
			break;
		}
	}

	let mut pruned_items = 0usize;
	let mut pruned_collections = 0usize;
	if completed_all_pages {
		let db = gp_re_lib::Database::with_key(&db_path, vault_key.clone())
			.map_err(|e| e.to_string())?;
		pruned_items = db
			.prune_stale_media_items(&seen_item_ids)
			.map_err(|e| e.to_string())?;
		pruned_collections = db
			.prune_stale_collections(&seen_collection_ids)
			.map_err(|e| e.to_string())?;
	}

	lock::push_task(
		&app,
		&state,
		make_task(
			"sync",
			"sync",
			"Library Sync",
			"completed",
			100.0,
			items_synced as u32,
			items_synced as u32,
			None,
			None,
			Some(format!(
				"{} item(s) and {} album(s) synced",
				items_synced, collections_synced
			)),
			None,
		),
	);

	tracing::info!(
		"Synced {} item(s) and {} album(s) for {} as {} (pruned {} stale item(s), {} stale album(s))",
		items_synced,
		collections_synced,
		account.email,
		device.model,
		pruned_items,
		pruned_collections
	);
	Ok(SyncLibrarySummary {
		items_synced,
		collections_synced,
	})
}

#[tauri::command]
pub async fn toggle_favorite(state: State<'_, AppState>, item_id: String) -> Result<bool, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let next = {
		let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
		db.toggle_favorite(&item_id).map_err(|e| e.to_string())?
	};
	if let Ok((device, account, client)) = resolve_active_client(&db_path).await {
		if let Err(e) = client.photos_set_favorite(&item_id, next).await {
			tracing::warn!(
				"Cloud favorite sync failed for {} on {} ({}): {}",
				item_id,
				account.email,
				device.model,
				e
			);
		}
	}
	Ok(next)
}

#[tauri::command]
pub async fn trash_media_items(
	state: State<'_, AppState>,
	item_ids: Vec<String>,
) -> Result<usize, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	if !item_ids.is_empty() {
		if let Ok((device, account, client)) = resolve_active_client(&db_path).await {
			if let Err(e) = client.photos_delete_items(&item_ids).await {
				tracing::warn!(
					"Cloud trash sync failed for {} item(s) on {} ({}): {}",
					item_ids.len(),
					account.email,
					device.model,
					e
				);
			}
		}
	}
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	let count = db.trash_media_items(&item_ids).map_err(|e| e.to_string())?;
	tracing::info!("Moved {} media item(s) to trash", count);
	Ok(count)
}

#[tauri::command]
pub async fn set_item_date_time(
	state: State<'_, AppState>,
	item_id: String,
	timestamp_ms: i64,
	timezone_offset_min: i32,
) -> Result<i64, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	if let Ok((device, account, client)) = resolve_active_client(&db_path).await {
		if let Err(e) = client
			.photos_set_item_date_time(&item_id, timestamp_ms, timezone_offset_min)
			.await
		{
			tracing::warn!(
				"Cloud PhotosSetItemsDateTime failed for {} on {} ({}): {}",
				item_id,
				account.email,
				device.model,
				e
			);
			return Err(format!("Failed to update date/time in Google Photos: {}", e));
		}
	}
	let timestamp_sec = timestamp_ms / 1000;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.set_media_item_timestamp(&item_id, timestamp_sec)
		.map_err(|e| e.to_string())?;
	tracing::info!(
		"Updated timestamp of item {} to {} ms",
		item_id,
		timestamp_ms
	);
	Ok(timestamp_sec)
}

#[tauri::command]
pub fn get_collections(state: State<'_, AppState>) -> Result<Vec<Collection>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.query_collections().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_collection_items(
	state: State<'_, AppState>,
	collection_id: String,
) -> Result<Vec<CollectionItem>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	if !collection_id.starts_with("alb_") {
		if let Ok((device, account, client)) = resolve_active_client(&db_path).await {
			let mut resume_token: Option<String> = None;
			let mut fetched_ids: Vec<String> = Vec::new();
			let mut updated_col: Option<Collection> = None;
			for _ in 0..20 {
				match client
					.photos_read_collection_items(&collection_id, resume_token.as_deref())
					.await
				{
					Ok((col_opt, items, next_token)) => {
						if updated_col.is_none() && col_opt.is_some() {
							updated_col = col_opt;
						}
						if !items.is_empty() {
							let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
							for item in &items {
								if !item.trashed {
									let _ = db.upsert_media_item(item);
									fetched_ids.push(item.id.clone());
								}
							}
						}
						resume_token = next_token;
						if resume_token.is_none() {
							break;
						}
					}
					Err(e) => {
						tracing::warn!(
							"Cloud PhotosReadCollectionsById failed for album {} on {} ({}): {}",
							collection_id,
							account.email,
							device.model,
							e
						);
						break;
					}
				}
			}
			let mut db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
			if let Some(col) = updated_col {
				let _ = db.upsert_collection(&col);
			}
			if !fetched_ids.is_empty() {
				let _ = db.add_items_to_collection(&collection_id, &fetched_ids);
			}
		}
	}
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.query_collection_items(&collection_id)
		.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn create_collection(
	state: State<'_, AppState>,
	name: String,
) -> Result<Collection, String> {
	lock::guard(&state)?;
	let trimmed = name.trim();
	if trimmed.is_empty() {
		return Err("Album name cannot be empty".to_string());
	}
	let db_path = state.db_path()?;
	let now = gp_re_lib::auth::android_auth::unix_now();
	let album_id = match resolve_active_client(&db_path).await {
		Ok((device, account, client)) => match client.photos_create_album(trimmed).await {
			Ok(key) => {
				tracing::info!(
					"Created cloud album '{}' ({}) for {} as {}",
					trimmed,
					key,
					account.email,
					device.model
				);
				key
			}
			Err(e) => {
				tracing::warn!(
					"Cloud album creation failed for '{}' on {} ({}): {}",
					trimmed,
					account.email,
					device.model,
					e
				);
				return Err(format!("Failed to create cloud album: {}", e));
			}
		},
		Err(_) => format!("alb_{}", uuid::Uuid::new_v4().simple()),
	};

	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	let collection = Collection {
		id: album_id,
		name: trimmed.to_string(),
		cover_item_id: None,
		cover_url: None,
		item_count: 0,
		created_at: Some(now),
		updated_at: Some(now),
	};
	db.upsert_collection(&collection).map_err(|e| e.to_string())?;
	tracing::info!("Created album '{}'", collection.name);
	Ok(collection)
}

#[tauri::command]
pub async fn add_items_to_collection(
	state: State<'_, AppState>,
	collection_id: String,
	item_ids: Vec<String>,
) -> Result<usize, String> {
	lock::guard(&state)?;
	if item_ids.is_empty() {
		return Ok(0);
	}
	let db_path = state.db_path()?;
	if !collection_id.starts_with("alb_") {
		if let Ok((device, account, client)) = resolve_active_client(&db_path).await {
			if let Err(e) = client.photos_add_to_album(&collection_id, &item_ids).await {
				tracing::warn!(
					"Cloud PhotosAddToAlbum failed for {} item(s) on {} ({}): {}",
					item_ids.len(),
					account.email,
					device.model,
					e
				);
			}
		}
	}
	let mut db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	let added = db
		.add_items_to_collection(&collection_id, &item_ids)
		.map_err(|e| e.to_string())?;
	tracing::info!(
		"Added {} item(s) to album {}",
		item_ids.len(),
		collection_id
	);
	Ok(added)
}

#[tauri::command]
pub async fn set_collection_cover(
	state: State<'_, AppState>,
	collection_id: String,
	item_id: String,
) -> Result<(), String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	if !collection_id.starts_with("alb_") {
		if let Ok((device, account, client)) = resolve_active_client(&db_path).await {
			if let Err(e) = client
				.photos_set_collection_cover(&collection_id, &item_id)
				.await
			{
				tracing::warn!(
					"Cloud PhotosSetCollectionCover failed for album {} on {} ({}): {}",
					collection_id,
					account.email,
					device.model,
					e
				);
			}
		}
	}
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.set_collection_cover(&collection_id, &item_id)
		.map_err(|e| e.to_string())?;
	tracing::info!("Set cover of album {} to item {}", collection_id, item_id);
	Ok(())
}

#[tauri::command]
pub async fn rename_collection(
	state: State<'_, AppState>,
	collection_id: String,
	name: String,
) -> Result<String, String> {
	lock::guard(&state)?;
	let trimmed = name.trim();
	if trimmed.is_empty() {
		return Err("Album name cannot be empty".to_string());
	}
	let db_path = state.db_path()?;
	if !collection_id.starts_with("alb_") {
		if let Ok((device, account, client)) = resolve_active_client(&db_path).await {
			if let Err(e) = client
				.photos_set_collection_title(&collection_id, trimmed)
				.await
			{
				tracing::warn!(
					"Cloud PhotosSetCollectionTitle failed for album {} on {} ({}): {}",
					collection_id,
					account.email,
					device.model,
					e
				);
			}
		}
	}
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.rename_collection(&collection_id, trimmed)
		.map_err(|e| e.to_string())?;
	tracing::info!("Renamed album {} to '{}'", collection_id, trimmed);
	Ok(trimmed.to_string())
}

#[tauri::command]
pub async fn delete_collections(
	state: State<'_, AppState>,
	collection_ids: Vec<String>,
) -> Result<usize, String> {
	lock::guard(&state)?;
	if collection_ids.is_empty() {
		return Ok(0);
	}
	let db_path = state.db_path()?;
	let cloud_ids: Vec<String> = collection_ids
		.iter()
		.filter(|id| !id.starts_with("alb_"))
		.cloned()
		.collect();
	if !cloud_ids.is_empty() {
		if let Ok((device, account, client)) = resolve_active_client(&db_path).await {
			if let Err(e) = client.photos_remove_collections(&cloud_ids).await {
				tracing::warn!(
					"Cloud PhotosRemoveCollections failed for {} album(s) on {} ({}): {}",
					cloud_ids.len(),
					account.email,
					device.model,
					e
				);
			}
		}
	}
	let mut db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	let deleted = db
		.delete_collections(&collection_ids)
		.map_err(|e| e.to_string())?;
	tracing::info!("Deleted {} album(s) (items preserved)", deleted);
	Ok(deleted)
}

#[tauri::command]
pub async fn search_media(
	state: State<'_, AppState>,
	query: String,
) -> Result<Vec<MediaItem>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let trimmed = query.trim();
	if trimmed.is_empty() {
		return Ok(Vec::new());
	}
	if let Ok((device, account, client)) = resolve_active_client(&db_path).await {
		match client.photos_search_user_items(trimmed, 100).await {
			Ok(cloud_items) if !cloud_items.is_empty() => {
				if let Ok(db) = gp_re_lib::Database::new(&db_path) {
					for item in &cloud_items {
						let _ = db.upsert_media_item(item);
					}
				}
				return Ok(cloud_items);
			}
			Ok(_) => {}
			Err(e) => {
				tracing::warn!(
					"Cloud search failed for '{}' on {} ({}): {}",
					trimmed,
					account.email,
					device.model,
					e
				);
			}
		}
	}
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.search_media_items(trimmed, 100).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_backup_queue(state: State<'_, AppState>) -> Result<Vec<BackupQueueItem>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	let rows = db.query_backup_queue(50_000).map_err(|e| e.to_string())?;
	Ok(rows
		.into_iter()
		.map(|(id, local_path, status, created_at, updated_at, error_message, sort_order, resumable)| {
			let file_size = std::fs::metadata(&local_path).ok().map(|m| m.len() as i64);
			BackupQueueItem {
				id,
				local_path,
				file_size,
				status,
				created_at,
				updated_at,
				error_message,
				sort_order,
				resumable,
			}
		})
		.collect())
}

fn is_supported_media_file(path: &Path) -> bool {
	let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
		return false;
	};
	matches!(
		ext.to_ascii_lowercase().as_str(),
		"jpg"
			| "jpeg"
			| "png"
			| "webp"
			| "gif"
			| "heic"
			| "heif"
			| "bmp"
			| "tif"
			| "tiff"
			| "avif"
			| "dng"
			| "raw"
			| "cr2"
			| "nef"
			| "arw"
			| "mp4"
			| "mov"
			| "mkv"
			| "webm"
			| "avi"
			| "m4v"
			| "3gp"
			| "3g2"
			| "mts"
			| "m2ts"
			| "mpg"
			| "mpeg"
			| "wmv"
			| "flv"
			| "asf"
			| "mmv"
			| "mod"
			| "tod"
	)
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
	let mut ia = a.chars().peekable();
	let mut ib = b.chars().peekable();

	while let (Some(&ca), Some(&cb)) = (ia.peek(), ib.peek()) {
		if ca.is_ascii_digit() && cb.is_ascii_digit() {
			let mut na = String::new();
			while let Some(&c) = ia.peek() {
				if c.is_ascii_digit() {
					na.push(c);
					ia.next();
				} else {
					break;
				}
			}
			let mut nb = String::new();
			while let Some(&c) = ib.peek() {
				if c.is_ascii_digit() {
					nb.push(c);
					ib.next();
				} else {
					break;
				}
			}
			let ta = na.trim_start_matches('0');
			let tb = nb.trim_start_matches('0');
			let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
			if ord != std::cmp::Ordering::Equal {
				return ord;
			}
			let len_ord = na.len().cmp(&nb.len());
			if len_ord != std::cmp::Ordering::Equal {
				return len_ord;
			}
		} else {
			ia.next();
			ib.next();
			let ord = ca.to_lowercase().cmp(cb.to_lowercase());
			if ord != std::cmp::Ordering::Equal {
				return ord;
			}
		}
	}

	ia.next()
		.is_some()
		.cmp(&ib.next().is_some())
		.then_with(|| a.cmp(b))
}

fn natural_cmp_path(a: &Path, b: &Path) -> std::cmp::Ordering {
	let na = a.file_name().and_then(|s| s.to_str()).unwrap_or("");
	let nb = b.file_name().and_then(|s| s.to_str()).unwrap_or("");
	natural_cmp(na, nb).then_with(|| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()))
}

fn collect_media_paths(inputs: Vec<String>) -> Vec<String> {
	let mut out = Vec::new();
	let mut seen = std::collections::HashSet::new();
	let mut roots: Vec<PathBuf> = inputs
		.into_iter()
		.filter_map(|p| {
			let t = p.trim();
			if t.is_empty() {
				None
			} else {
				Some(PathBuf::from(t))
			}
		})
		.collect();
	roots.sort_by(|a, b| natural_cmp_path(a, b));

	let mut stack: Vec<PathBuf> = roots.into_iter().rev().collect();

	while let Some(current) = stack.pop() {
		let Ok(meta) = std::fs::symlink_metadata(&current) else {
			continue;
		};
		if meta.file_type().is_symlink() {
			continue;
		}
		if meta.is_dir() {
			if let Ok(entries) = std::fs::read_dir(&current) {
				let mut children: Vec<PathBuf> = entries
					.filter_map(|e| e.ok().map(|de| de.path()))
					.collect();
				children.sort_by(|a, b| natural_cmp_path(a, b));
				for child in children.into_iter().rev() {
					stack.push(child);
				}
			}
		} else if meta.is_file() && is_supported_media_file(&current) {
			let s = current.display().to_string();
			if seen.insert(s.clone()) {
				out.push(s);
			}
		}
	}
	out
}

#[tauri::command]
pub async fn queue_backup(state: State<'_, AppState>, paths: Vec<String>) -> Result<usize, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let media_paths = tokio::task::spawn_blocking(move || collect_media_paths(paths))
		.await
		.map_err(|e| format!("Folder scan failed: {}", e))?;
	if media_paths.is_empty() {
		return Ok(0);
	}
	let mut db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	let queued = db.queue_backups_bulk(&media_paths).map_err(|e| e.to_string())?;
	if queued > 0 {
		tracing::info!("Queued {} media file(s) for backup", queued);
	}
	Ok(queued)
}

#[tauri::command]
pub fn pick_backup_files(state: State<'_, AppState>) -> Result<Vec<String>, String> {
	lock::guard(&state)?;
	let picked = rfd::FileDialog::new()
		.add_filter(
			"Photos & Videos",
			&[
				"jpg", "jpeg", "png", "webp", "heic", "heif", "gif", "bmp", "tif", "tiff", "avif",
				"dng", "mp4", "mov", "mkv", "webm", "avi", "m4v", "3gp", "mts", "m2ts", "mpg",
				"mpeg", "wmv",
			],
		)
		.pick_files();
	Ok(picked
		.unwrap_or_default()
		.into_iter()
		.map(|p| p.display().to_string())
		.collect())
}

#[tauri::command]
pub fn pick_backup_folder(state: State<'_, AppState>) -> Result<Vec<String>, String> {
	lock::guard(&state)?;
	let picked = rfd::FileDialog::new().pick_folders();
	Ok(picked
		.unwrap_or_default()
		.into_iter()
		.map(|p| p.display().to_string())
		.collect())
}

#[tauri::command]
pub fn remove_backup_item(state: State<'_, AppState>, id: i64) -> Result<(), String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.remove_backup_item(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_backup_items(state: State<'_, AppState>, ids: Vec<i64>) -> Result<usize, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let allow_uploading = !state.backup_running.load(Ordering::SeqCst);
	let mut db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.remove_backup_items(&ids, allow_uploading)
		.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn retry_backup_items(state: State<'_, AppState>, ids: Vec<i64>) -> Result<usize, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let mut db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.retry_backup_items(&ids).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reorder_backup_items(
	state: State<'_, AppState>,
	ordered_ids: Vec<i64>,
) -> Result<(), String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let mut db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.reorder_backup_items(&ordered_ids)
		.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clear_finished_backups(state: State<'_, AppState>) -> Result<usize, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.clear_finished_backups().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn retry_failed_backups(state: State<'_, AppState>) -> Result<usize, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.reset_failed_backups().map_err(|e| e.to_string())
}

#[cfg(windows)]
fn write_utf16_fixed<const N: usize>(dst: &mut [u16; N], text: &str) {
	dst.fill(0);
	let mut i = 0;
	for unit in text.encode_utf16() {
		if i + 1 >= N {
			break;
		}
		dst[i] = unit;
		i += 1;
	}
}

#[cfg(windows)]
fn show_system_notification(app: &tauri::AppHandle, title: &str, body: &str, level: &str) {
	use std::mem::size_of;
	use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
	use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
	use windows::Win32::UI::Shell::{
		NIF_ICON, NIF_INFO, NIF_TIP, NIIF_ERROR, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE,
		NOTIFYICONDATAW, Shell_NotifyIconW,
	};
	use windows::Win32::UI::WindowsAndMessaging::{
		HICON, ICON_SMALL, IDI_APPLICATION, LoadIconW, SendMessageW, WM_GETICON,
	};

	static NEXT_NOTIFY_ID: AtomicU32 = AtomicU32::new(100);

	let Some(window) = app.get_window("main") else {
		return;
	};
	let Ok(raw_hwnd) = window.hwnd() else {
		return;
	};
	let hwnd = HWND(raw_hwnd.0);
	let uid = NEXT_NOTIFY_ID.fetch_add(1, AtomicOrdering::Relaxed);

	let mut nid = NOTIFYICONDATAW::default();
	nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
	nid.hWnd = hwnd;
	nid.uID = uid;
	nid.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
	nid.dwInfoFlags = match level {
		"error" => NIIF_ERROR,
		"warning" => NIIF_WARNING,
		_ => NIIF_INFO,
	};

	let win_icon = unsafe { SendMessageW(hwnd, WM_GETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(0))) };
	let icon = if win_icon.0 != 0 {
		HICON(win_icon.0 as *mut std::ffi::c_void)
	} else {
		unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default()
	};
	nid.hIcon = icon;

	write_utf16_fixed(&mut nid.szTip, "Google Photos - Rebuild");
	write_utf16_fixed(&mut nid.szInfoTitle, title);
	write_utf16_fixed(&mut nid.szInfo, body);

	let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
	if added {
		let hwnd_raw = raw_hwnd.0 as usize;
		std::thread::spawn(move || {
			std::thread::sleep(std::time::Duration::from_secs(8));
			let mut del = NOTIFYICONDATAW::default();
			del.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
			del.hWnd = HWND(hwnd_raw as *mut std::ffi::c_void);
			del.uID = uid;
			let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &del) };
		});
	}
}

#[cfg(not(windows))]
fn show_system_notification(_app: &tauri::AppHandle, _title: &str, _body: &str, _level: &str) {}

fn set_taskbar_progress(
	app: &tauri::AppHandle,
	status: tauri::window::ProgressBarStatus,
	progress: Option<u64>,
) {
	if let Some(window) = app.get_window("main") {
		let _ = window.set_progress_bar(tauri::window::ProgressBarState {
			status: Some(status),
			progress,
		});
	}
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupProgressEvent {
	pub item_id: i64,
	pub status: String,
	pub stage: String,
	pub resumable: bool,
	pub item_bytes_sent: i64,
	pub item_total_bytes: i64,
	pub item_bytes_per_sec: f64,
	pub total_bytes_sent: i64,
	pub total_bytes: i64,
	pub total_bytes_per_sec: f64,
	pub completed_files: usize,
	pub total_files: usize,
	pub error_message: Option<String>,
}

#[tauri::command]
pub fn get_backup_running(state: State<'_, AppState>) -> bool {
	!state.lock_state_locked.load(Ordering::SeqCst) && state.backup_running.load(Ordering::SeqCst)
}

#[tauri::command]
pub fn pause_backup(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
	lock::guard(&state)?;
	state.backup_paused.store(true, Ordering::SeqCst);
	state.backup_pause_notify.notify_waiters();
	set_taskbar_progress(&app, tauri::window::ProgressBarStatus::None, None);
	let _ = app.emit("backup-paused", true);
	tracing::info!("Backup stopped by user");
	Ok(true)
}

#[tauri::command]
pub fn resume_backup(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
	lock::guard(&state)?;
	state.backup_paused.store(false, Ordering::SeqCst);
	let pct = state.backup_last_pct.load(Ordering::Relaxed).min(100);
	set_taskbar_progress(&app, tauri::window::ProgressBarStatus::Normal, Some(pct));
	let _ = app.emit("backup-paused", false);
	tracing::info!("Backup resumed by user");
	Ok(false)
}

struct RollingSpeedTracker {
	window_secs: f64,
	min_window_secs: f64,
	samples: std::collections::VecDeque<(std::time::Instant, i64)>,
	total_transferred: i64,
	last_sample_at: Option<std::time::Instant>,
	smoothed_bps: f64,
}

impl RollingSpeedTracker {
	fn new(window_secs: f64, min_window_secs: f64) -> Self {
		Self {
			window_secs,
			min_window_secs,
			samples: std::collections::VecDeque::new(),
			total_transferred: 0,
			last_sample_at: None,
			smoothed_bps: 0.0,
		}
	}

	fn add_bytes(&mut self, delta: i64, now: std::time::Instant) -> f64 {
		if delta > 0 {
			self.total_transferred = self.total_transferred.saturating_add(delta);
		}
		if self.samples.is_empty() {
			self.samples.push_back((now, self.total_transferred));
			self.last_sample_at = Some(now);
			return self.smoothed_bps;
		}
		let should_sample = self
			.last_sample_at
			.map(|t| now.duration_since(t).as_secs_f64() >= 0.5)
			.unwrap_or(true);
		if should_sample {
			self.samples.push_back((now, self.total_transferred));
			self.last_sample_at = Some(now);
			while self.samples.len() > 2 {
				if let Some(&(front_t, _)) = self.samples.front() {
					if now.duration_since(front_t).as_secs_f64() > self.window_secs {
						self.samples.pop_front();
					} else {
						break;
					}
				} else {
					break;
				}
			}
			if let (Some(&(old_t, old_b)), Some(&(new_t, new_b))) =
				(self.samples.front(), self.samples.back())
			{
				let span = new_t.duration_since(old_t).as_secs_f64();
				if span >= self.min_window_secs && new_b >= old_b {
					let raw = (new_b - old_b) as f64 / span;
					self.smoothed_bps = if self.smoothed_bps > 0.0 {
						self.smoothed_bps * 0.7 + raw * 0.3
					} else {
						raw
					};
				}
			}
		}
		self.smoothed_bps
	}

	fn current(&self) -> f64 {
		self.smoothed_bps
	}
}

#[tauri::command]
pub async fn process_backup_queue(
	app: tauri::AppHandle,
	state: State<'_, AppState>,
) -> Result<UploadBatchSummary, String> {
	lock::guard(&state)?;
	struct RunningGuard<'a>(&'a AtomicBool);
	impl Drop for RunningGuard<'_> {
		fn drop(&mut self) {
			self.0.store(false, Ordering::SeqCst);
		}
	}
	if state.backup_running.swap(true, Ordering::SeqCst) {
		return Err("A backup is already in progress".to_string());
	}
	let _running_guard = RunningGuard(&state.backup_running);
	state.backup_paused.store(false, Ordering::SeqCst);
	state.backup_last_pct.store(0, Ordering::Relaxed);
	let db_path = state.db_path()?;
	let vault_key = lock::vault_key_of(&state);
	let last_task_emit = Arc::new(std::sync::atomic::AtomicU64::new(0));
	let (device, account, client) = resolve_active_client(&db_path).await?;
	let (pending, concurrency, upload_protocol) = {
		let db = gp_re_lib::Database::with_key(&db_path, vault_key.clone())
			.map_err(|e| e.to_string())?;
		let items = db
			.query_pending_backups_with_resume(50_000)
			.map_err(|e| e.to_string())?;
		let conc = db
			.get_setting("upload_concurrency")
			.ok()
			.flatten()
			.and_then(|v| v.parse::<usize>().ok())
			.unwrap_or(1)
			.clamp(1, 8);
		let proto = db
			.get_setting("upload_protocol")
			.ok()
			.flatten()
			.filter(|p| matches!(p.as_str(), "http1" | "http2" | "http3"))
			.unwrap_or_else(|| "http3".to_string());
		(items, conc, proto)
	};

	let total_files = Arc::new(std::sync::atomic::AtomicUsize::new(pending.len()));
	let file_sizes: Vec<i64> = pending
		.iter()
		.map(|(_, p, _, _)| {
			std::fs::metadata(p)
				.map(|m| m.len() as i64)
				.unwrap_or(0)
		})
		.collect();
	let initial_total_bytes: i64 = file_sizes.iter().sum();
	let total_bytes = Arc::new(std::sync::atomic::AtomicI64::new(initial_total_bytes));
	let mut seen_ids: std::collections::HashSet<i64> =
		pending.iter().map(|(id, _, _, _)| *id).collect();
	let mut active_ids: std::collections::HashSet<i64> = std::collections::HashSet::new();
	let failed_ids = Arc::new(std::sync::Mutex::new(
		std::collections::HashMap::<i64, i64>::new(),
	));

	let uploaded = Arc::new(std::sync::atomic::AtomicUsize::new(0));
	let failed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
	let completed_bytes = Arc::new(std::sync::atomic::AtomicI64::new(0));
	let in_flight_bytes = Arc::new(std::sync::Mutex::new(std::collections::HashMap::<i64, i64>::new()));
	let last_error = Arc::new(std::sync::Mutex::new(None::<String>));
	let db_lock = Arc::new(std::sync::Mutex::new(()));
	let last_taskbar_pct = Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX));
	let batch_speed = Arc::new(std::sync::Mutex::new(RollingSpeedTracker::new(15.0, 1.5)));
	let pause_notify = Arc::clone(&state.backup_pause_notify);
	let backup_paused_flag = Arc::clone(&state.backup_paused);

	if total_files.load(Ordering::Relaxed) > 0 {
		set_taskbar_progress(&app, tauri::window::ProgressBarStatus::Normal, Some(0));
		last_taskbar_pct.store(0, Ordering::Relaxed);
		lock::push_task(
			&app,
			&state,
			make_task(
				"backup",
				"backup",
				"Background Backup",
				"running",
				0.0,
				0,
				total_files.load(Ordering::Relaxed) as u32,
				None,
				None,
				Some(format!(
					"0 of {} items uploaded",
					total_files.load(Ordering::Relaxed)
				)),
				None,
			),
		);
		tracing::info!(
			"Starting backup batch: {} file(s), concurrency={}, protocol={}",
			total_files.load(Ordering::Relaxed),
			concurrency,
			upload_protocol
		);
	}

	let mut join_set: tokio::task::JoinSet<(i64, bool)> = tokio::task::JoinSet::new();
	let mut was_paused = false;

	let spawn_worker = |join_set: &mut tokio::task::JoinSet<(i64, bool)>,
	                    item: (i64, String, Option<String>, Option<String>),
	                    expected_size: i64| {
		let (id, local_path, existing_resume_url, cached_sha1_b64) = item;
		let app = app.clone();
		let db_path = db_path.clone();
		let vault_key = vault_key.clone();
		let last_task_emit = Arc::clone(&last_task_emit);
		let client = client.clone();
		let device = device.clone();
		let account = account.clone();
		let uploaded = Arc::clone(&uploaded);
		let failed = Arc::clone(&failed);
		let failed_ids = Arc::clone(&failed_ids);
		let total_files = Arc::clone(&total_files);
		let total_bytes = Arc::clone(&total_bytes);
		let completed_bytes = Arc::clone(&completed_bytes);
		let in_flight_bytes = Arc::clone(&in_flight_bytes);
		let last_error = Arc::clone(&last_error);
		let db_lock = Arc::clone(&db_lock);
		let last_taskbar_pct = Arc::clone(&last_taskbar_pct);
		let batch_speed = Arc::clone(&batch_speed);
		let pause_notify = Arc::clone(&pause_notify);
		let backup_paused_flag = Arc::clone(&backup_paused_flag);
		let upload_protocol = upload_protocol.clone();

		join_set.spawn(async move {
			if backup_paused_flag.load(Ordering::SeqCst) {
				return (id, true);
			}

			let calc_batch_sent = |in_flight: &std::sync::Mutex<std::collections::HashMap<i64, i64>>,
			                       done: &std::sync::atomic::AtomicI64,
			                       tot: &std::sync::atomic::AtomicI64| -> i64 {
				let active: i64 = in_flight
					.lock()
					.unwrap_or_else(|e| e.into_inner())
					.values()
					.sum();
				(done.load(Ordering::Relaxed) + active).min(tot.load(Ordering::Relaxed))
			};

			let has_session = Arc::new(AtomicBool::new(existing_resume_url.is_some()));
			let current_done_files =
				uploaded.load(Ordering::Relaxed) + failed.load(Ordering::Relaxed);
			let initial_batch_sent = calc_batch_sent(&in_flight_bytes, &completed_bytes, &total_bytes);
			let _ = app.emit(
				"backup-progress",
				BackupProgressEvent {
					item_id: id,
					status: "uploading".to_string(),
					stage: "starting".to_string(),
					resumable: has_session.load(Ordering::Relaxed),
					item_bytes_sent: 0,
					item_total_bytes: expected_size,
					item_bytes_per_sec: 0.0,
					total_bytes_sent: initial_batch_sent,
					total_bytes: total_bytes.load(Ordering::Relaxed),
					total_bytes_per_sec: batch_speed
						.lock()
						.unwrap_or_else(|e| e.into_inner())
						.current(),
					completed_files: current_done_files,
					total_files: total_files.load(Ordering::Relaxed),
					error_message: None,
				},
			);
			tracing::info!(
				"Uploading '{}' for {} as {} ({}, quality={})",
				local_path,
				account.email,
				device.model,
				device.spoof,
				account.backup_quality
			);

			let started_at = std::time::Instant::now();
			let db_path_session = db_path.clone();
			let vault_key_session = vault_key.clone();
			let db_lock_session = Arc::clone(&db_lock);
			let has_session_cb = Arc::clone(&has_session);
			let on_session = move |url: &str, sha1: &str| {
				has_session_cb.store(true, Ordering::Relaxed);
				let _g = db_lock_session.lock().unwrap_or_else(|e| e.into_inner());
				if let Ok(db) = gp_re_lib::Database::with_key(&db_path_session, vault_key_session.clone()) {
					let _ = db.set_backup_resume_state(id, Some(url), Some(sha1));
				}
			};

			let app_progress = app.clone();
			let taskbar_pct_ref = Arc::clone(&last_taskbar_pct);
			let in_flight_ref = Arc::clone(&in_flight_bytes);
			let completed_bytes_ref = Arc::clone(&completed_bytes);
			let total_files_ref = Arc::clone(&total_files);
			let total_bytes_ref = Arc::clone(&total_bytes);
			let uploaded_ref = Arc::clone(&uploaded);
			let failed_ref = Arc::clone(&failed);
			let batch_speed_ref = Arc::clone(&batch_speed);
			let item_speed = Arc::new(std::sync::Mutex::new(RollingSpeedTracker::new(5.0, 0.8)));
			let item_last_upload_sent = Arc::new(std::sync::Mutex::new(None::<i64>));

			let progress_paused_flag = Arc::clone(&backup_paused_flag);
			let progress_has_session = Arc::clone(&has_session);
			let upload_fut = client.upload_local_file_resumable(
				Path::new(&local_path),
				&account.backup_quality,
				&upload_protocol,
				existing_resume_url,
				cached_sha1_b64,
				Arc::clone(&backup_paused_flag),
				on_session,
				move |stage, sent, item_total| {
					if progress_paused_flag.load(Ordering::Relaxed) {
						return;
					}
					let now = std::time::Instant::now();
					let net_delta = if stage == "uploading" {
						let mut prev = item_last_upload_sent
							.lock()
							.unwrap_or_else(|e| e.into_inner());
						let delta = match *prev {
							Some(p) if sent >= p => sent - p,
							_ => 0,
						};
						*prev = Some(sent);
						delta
					} else {
						if stage.starts_with("retrying:") || stage.starts_with("fallback:") {
							*item_last_upload_sent
								.lock()
								.unwrap_or_else(|e| e.into_inner()) = None;
						}
						0
					};

					let item_bps = if stage == "uploading" {
						item_speed
							.lock()
							.unwrap_or_else(|e| e.into_inner())
							.add_bytes(net_delta, now)
					} else {
						0.0
					};

					{
						let mut map = in_flight_ref.lock().unwrap_or_else(|e| e.into_inner());
						if stage == "uploading"
							|| stage == "committing"
							|| stage.starts_with("retrying:")
							|| stage.starts_with("fallback:")
						{
							map.insert(id, sent.min(expected_size));
						} else {
							map.insert(id, 0);
						}
					}

					let cur_total_bytes = total_bytes_ref.load(Ordering::Relaxed);
					let active: i64 = in_flight_ref
						.lock()
						.unwrap_or_else(|e| e.into_inner())
						.values()
						.sum();
					let batch_sent =
						(completed_bytes_ref.load(Ordering::Relaxed) + active).min(cur_total_bytes);

					let total_bps = if stage == "uploading" {
						batch_speed_ref
							.lock()
							.unwrap_or_else(|e| e.into_inner())
							.add_bytes(net_delta, now)
					} else {
						batch_speed_ref
							.lock()
							.unwrap_or_else(|e| e.into_inner())
							.current()
					};

					if cur_total_bytes > 0 {
						let pct = ((batch_sent as u128 * 100) / (cur_total_bytes as u128))
							.min(100) as u64;
						if taskbar_pct_ref.swap(pct, Ordering::Relaxed) != pct {
							let st = app_progress.state::<AppState>();
							st.backup_last_pct.store(pct, Ordering::Relaxed);
							let tb_status = if st.backup_paused.load(Ordering::Relaxed) {
								tauri::window::ProgressBarStatus::Paused
							} else {
								tauri::window::ProgressBarStatus::Normal
							};
							set_taskbar_progress(&app_progress, tb_status, Some(pct));
						}
					}

					let done_files = uploaded_ref.load(Ordering::Relaxed)
						+ failed_ref.load(Ordering::Relaxed);
					let _ = app_progress.emit(
						"backup-progress",
						BackupProgressEvent {
							item_id: id,
							status: "uploading".to_string(),
							stage: stage.to_string(),
							resumable: progress_has_session.load(Ordering::Relaxed),
							item_bytes_sent: sent,
							item_total_bytes: item_total,
							item_bytes_per_sec: item_bps,
							total_bytes_sent: batch_sent,
							total_bytes: cur_total_bytes,
							total_bytes_per_sec: total_bps,
							completed_files: done_files,
							total_files: total_files_ref.load(Ordering::Relaxed),
							error_message: None,
						},
					);
					let done_now = uploaded_ref.load(Ordering::Relaxed)
						+ failed_ref.load(Ordering::Relaxed);
					let total_now = total_files_ref.load(Ordering::Relaxed);
					let now_ms = std::time::SystemTime::now()
						.duration_since(std::time::UNIX_EPOCH)
						.map(|d| d.as_millis() as u64)
						.unwrap_or(0);
					if now_ms.saturating_sub(last_task_emit.load(Ordering::Relaxed)) >= 750 {
						last_task_emit.store(now_ms, Ordering::Relaxed);
						let speed_now = batch_speed_ref
							.lock()
							.unwrap_or_else(|e| e.into_inner())
							.current();
						let remaining_bytes = cur_total_bytes.saturating_sub(batch_sent);
						let eta_now = if speed_now > 0.0 {
							Some((remaining_bytes as f64 / speed_now) as u64)
						} else {
							None
						};
						let pct_now = if cur_total_bytes > 0 {
							((batch_sent as f64 * 100.0) / (cur_total_bytes as f64)).min(100.0) as f32
						} else if total_now > 0 {
							(done_now as f32 * 100.0) / (total_now as f32)
						} else {
							0.0
						};
						let lock_state = app_progress.state::<AppState>();
						lock::push_task(
							&app_progress,
							&lock_state,
							make_task(
								"backup",
								"backup",
								"Background Backup",
								"running",
								pct_now,
								done_now as u32,
								total_now as u32,
								if speed_now > 0.0 { Some(speed_now) } else { None },
								eta_now,
								Some(format!("{} of {} items uploaded", done_now, total_now)),
								None,
							),
						);
					}
				},
			);

			let upload_outcome = tokio::select! {
				biased;
				_ = pause_notify.notified() => None,
				res = upload_fut => Some(res),
			};

			{
				let mut map = in_flight_bytes.lock().unwrap_or_else(|e| e.into_inner());
				map.remove(&id);
			}

			let Some(upload_res) = upload_outcome else {
				{
					let _g = db_lock.lock().unwrap_or_else(|e| e.into_inner());
					if let Ok(db) = gp_re_lib::Database::with_key(&db_path, vault_key.clone()) {
						let _ = db.update_backup_status(id, "pending", None, None);
					}
				}
				let batch_sent = calc_batch_sent(&in_flight_bytes, &completed_bytes, &total_bytes);
				let done_files =
					uploaded.load(Ordering::Relaxed) + failed.load(Ordering::Relaxed);
				let _ = app.emit(
					"backup-progress",
					BackupProgressEvent {
						item_id: id,
						status: "pending".to_string(),
						stage: "stopped".to_string(),
						resumable: has_session.load(Ordering::Relaxed),
						item_bytes_sent: 0,
						item_total_bytes: expected_size,
						item_bytes_per_sec: 0.0,
						total_bytes_sent: batch_sent,
						total_bytes: total_bytes.load(Ordering::Relaxed),
						total_bytes_per_sec: 0.0,
						completed_files: done_files,
						total_files: total_files.load(Ordering::Relaxed),
						error_message: None,
					},
				);
				tracing::info!("Paused and aborted active upload for '{}'", local_path);
				return (id, true);
			};

			match upload_res {
				Ok(res) => {
					{
						let _g = db_lock.lock().unwrap_or_else(|e| e.into_inner());
						if let Ok(db) = gp_re_lib::Database::with_key(&db_path, vault_key.clone()) {
							let _ = db.update_backup_status(
								id,
								"uploaded",
								Some(&res.media_key),
								None,
							);
							let _ = db.upsert_media_item(&res.item);
						}
					}
					let elapsed_secs = started_at.elapsed().as_secs_f64().max(0.001);
					let avg_mbps = (expected_size as f64 * 8.0) / elapsed_secs / 1_000_000.0;
					tracing::info!(
						"Uploaded '{}' -> media_key={} ({:.1}s, {:.1} Mbps, sha1={}, quota_charged_bytes={:?}, quota_exempt={:?})",
						local_path,
						res.media_key,
						elapsed_secs,
						avg_mbps,
						res.sha1_base64,
						res.item.quota_charged_bytes,
						res.item.quota_exempt
					);
					uploaded.fetch_add(1, Ordering::Relaxed);
					completed_bytes.fetch_add(expected_size, Ordering::Relaxed);
					let batch_sent = calc_batch_sent(&in_flight_bytes, &completed_bytes, &total_bytes);
					let done_files =
						uploaded.load(Ordering::Relaxed) + failed.load(Ordering::Relaxed);
					let _ = app.emit(
						"backup-progress",
						BackupProgressEvent {
							item_id: id,
							status: "uploaded".to_string(),
							stage: "done".to_string(),
							resumable: false,
							item_bytes_sent: expected_size,
							item_total_bytes: expected_size,
							item_bytes_per_sec: 0.0,
							total_bytes_sent: batch_sent,
							total_bytes: total_bytes.load(Ordering::Relaxed),
							total_bytes_per_sec: batch_speed
								.lock()
								.unwrap_or_else(|e| e.into_inner())
								.current(),
							completed_files: done_files,
							total_files: total_files.load(Ordering::Relaxed),
							error_message: None,
						},
					);
				}
				Err(e) => {
					let msg = e.to_string();
					{
						let _g = db_lock.lock().unwrap_or_else(|e| e.into_inner());
						if let Ok(db) = gp_re_lib::Database::with_key(&db_path, vault_key.clone()) {
							let _ = db.update_backup_status(id, "failed", None, Some(&msg));
						}
					}
					tracing::error!("Upload failed for '{}': {}", local_path, msg);
					*last_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg.clone());
					failed_ids
						.lock()
						.unwrap_or_else(|e| e.into_inner())
						.insert(id, expected_size);
					failed.fetch_add(1, Ordering::Relaxed);
					completed_bytes.fetch_add(expected_size, Ordering::Relaxed);
					let batch_sent = calc_batch_sent(&in_flight_bytes, &completed_bytes, &total_bytes);
					let done_files =
						uploaded.load(Ordering::Relaxed) + failed.load(Ordering::Relaxed);
					let _ = app.emit(
						"backup-progress",
						BackupProgressEvent {
							item_id: id,
							status: "failed".to_string(),
							stage: "failed".to_string(),
							resumable: has_session.load(Ordering::Relaxed),
							item_bytes_sent: 0,
							item_total_bytes: expected_size,
							item_bytes_per_sec: 0.0,
							total_bytes_sent: batch_sent,
							total_bytes: total_bytes.load(Ordering::Relaxed),
							total_bytes_per_sec: batch_speed
								.lock()
								.unwrap_or_else(|e| e.into_inner())
								.current(),
							completed_files: done_files,
							total_files: total_files.load(Ordering::Relaxed),
							error_message: Some(msg),
						},
					);
				}
			}
			(id, false)
		});
	};

	loop {
		while join_set.len() < concurrency && !state.backup_paused.load(Ordering::SeqCst) {
			let next_item = {
				let _g = db_lock.lock().unwrap_or_else(|e| e.into_inner());
				gp_re_lib::Database::with_key(&db_path, vault_key.clone())
					.ok()
					.and_then(|db| {
						let candidates = db.query_pending_backups_with_resume(100).ok()?;
						let chosen = candidates
							.into_iter()
							.find(|(id, _, _, _)| !active_ids.contains(id))?;
						let _ = db.update_backup_status(chosen.0, "uploading", None, None);
						Some(chosen)
					})
			};
			let Some(item) = next_item else {
				break;
			};
			let id = item.0;
			let expected_size = std::fs::metadata(&item.1)
				.map(|m| m.len() as i64)
				.unwrap_or(0);
			if let Some(prev_size) = failed_ids
				.lock()
				.unwrap_or_else(|e| e.into_inner())
				.remove(&id)
			{
				let _ = failed.try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
					Some(v.saturating_sub(1))
				});
				let _ = completed_bytes.try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
					Some((v - prev_size).max(0))
				});
			} else if seen_ids.insert(id) {
				total_files.fetch_add(1, Ordering::Relaxed);
				total_bytes.fetch_add(expected_size, Ordering::Relaxed);
			}
			active_ids.insert(id);
			spawn_worker(&mut join_set, item, expected_size);
		}
		if join_set.is_empty() {
			if state.backup_paused.load(Ordering::SeqCst) {
				was_paused = true;
			}
			break;
		}
		if let Some(res) = join_set.join_next().await {
			if let Ok((done_id, paused_worker)) = res {
				active_ids.remove(&done_id);
				if paused_worker {
					was_paused = true;
				}
			}
		}
		if state.backup_paused.load(Ordering::SeqCst) {
			was_paused = true;
			while let Some(_) = join_set.join_next().await {}
			break;
		}
	}

	let uploaded = uploaded.load(Ordering::Relaxed);
	let failed = failed.load(Ordering::Relaxed);
	let completed_bytes = completed_bytes.load(Ordering::Relaxed);
	let total_bytes = total_bytes.load(Ordering::Relaxed);
	let last_error = last_error.lock().unwrap_or_else(|e| e.into_inner()).clone();

	let done_files = uploaded + failed;
	let total_files_now = total_files.load(Ordering::Relaxed);
	if done_files > 0 || total_files_now > 0 {
		let pct_end = if total_bytes > 0 {
			((completed_bytes.min(total_bytes) as f64 * 100.0) / (total_bytes as f64)).min(100.0) as f32
		} else {
			100.0
		};
		let (status_end, message_end, error_end) = if was_paused {
			(
				"running",
				"Batch paused - unlock to manage tasks".to_string(),
				None,
			)
		} else if failed > 0 {
			(
				"error",
				format!("{} uploaded, {} failed", uploaded, failed),
				last_error.as_deref().map(lock::sanitize_error_text),
			)
		} else if uploaded > 0 {
			(
				"completed",
				format!(
					"Uploaded {} {} to Google Photos.",
					uploaded,
					if uploaded == 1 { "file" } else { "files" }
				),
				None,
			)
		} else {
			("completed", "No items to upload".to_string(), None)
		};
		lock::push_task(
			&app,
			&state,
			make_task(
				"backup",
				"backup",
				"Background Backup",
				status_end,
				pct_end,
				done_files as u32,
				total_files_now as u32,
				None,
				None,
				Some(message_end),
				error_end,
			),
		);
	}

	if was_paused {
		set_taskbar_progress(&app, tauri::window::ProgressBarStatus::None, None);
		return Ok(UploadBatchSummary {
			uploaded,
			failed,
			paused: true,
			last_error,
		});
	}

	if uploaded > 0 && failed == 0 {
		set_taskbar_progress(&app, tauri::window::ProgressBarStatus::None, None);
		let body = format!(
			"Uploaded {} {} to Google Photos.",
			uploaded,
			if uploaded == 1 { "file" } else { "files" }
		);
		show_system_notification(&app, "Google Photos - Rebuild · Backup Complete", &body, "info");
	} else if uploaded > 0 && failed > 0 {
		let pct = if total_bytes > 0 {
			((completed_bytes.min(total_bytes) as u128 * 100) / (total_bytes as u128)).min(100) as u64
		} else {
			100
		};
		set_taskbar_progress(&app, tauri::window::ProgressBarStatus::Paused, Some(pct));
		let app_clear = app.clone();
		tauri::async_runtime::spawn(async move {
			tokio::time::sleep(std::time::Duration::from_secs(6)).await;
			set_taskbar_progress(&app_clear, tauri::window::ProgressBarStatus::None, None);
		});
		let body = format!(
			"Uploaded {}, failed {}.{}",
			uploaded,
			failed,
			last_error
				.as_deref()
				.map(|e| format!(" {}", e))
				.unwrap_or_default()
		);
		show_system_notification(
			&app,
			"Google Photos - Rebuild · Backup Partially Completed",
			&body,
			"warning",
		);
	} else if failed > 0 {
		set_taskbar_progress(&app, tauri::window::ProgressBarStatus::Error, Some(100));
		let app_clear = app.clone();
		tauri::async_runtime::spawn(async move {
			tokio::time::sleep(std::time::Duration::from_secs(6)).await;
			set_taskbar_progress(&app_clear, tauri::window::ProgressBarStatus::None, None);
		});
		let body = format!(
			"Failed to upload {} {}.{}",
			failed,
			if failed == 1 { "file" } else { "files" },
			last_error
				.as_deref()
				.map(|e| format!(" {}", e))
				.unwrap_or_default()
		);
		show_system_notification(&app, "Google Photos - Rebuild · Backup Failed", &body, "error");
	} else {
		set_taskbar_progress(&app, tauri::window::ProgressBarStatus::None, None);
	}

	state.backup_paused.store(false, Ordering::SeqCst);
	let _ = app.emit("backup-paused", false);

	Ok(UploadBatchSummary {
		uploaded,
		failed,
		paused: false,
		last_error,
	})
}

#[tauri::command]
pub fn get_app_settings(state: State<'_, AppState>) -> Result<AppSettingsInfo, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	read_settings_from_db(&db_path)
}

#[tauri::command]
pub fn set_upload_concurrency(
	state: State<'_, AppState>,
	concurrency: usize,
) -> Result<usize, String> {
	lock::guard(&state)?;
	let clamped = concurrency.clamp(1, 8);
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.set_setting("upload_concurrency", &clamped.to_string())
		.map_err(|e| e.to_string())?;
	tracing::info!("Upload concurrency set to {}", clamped);
	Ok(clamped)
}

#[tauri::command]
pub fn set_upload_protocol(state: State<'_, AppState>, protocol: String) -> Result<String, String> {
	lock::guard(&state)?;
	let normalized = match protocol.as_str() {
		"http1" | "http2" | "http3" => protocol,
		_ => "http3".to_string(),
	};
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.set_setting("upload_protocol", &normalized)
		.map_err(|e| e.to_string())?;
	tracing::info!("Upload protocol set to {}", normalized);
	Ok(normalized)
}

#[tauri::command]
pub fn set_theme_preference(
	app: tauri::AppHandle,
	state: State<'_, AppState>,
	theme: String,
	is_dark: bool,
) -> Result<bool, String> {
	let normalized = match theme.as_str() {
		"dark" | "light" | "system" => theme,
		_ => "system".to_string(),
	};
	let db_path = state.db_path()?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.set_setting("theme", &normalized).map_err(|e| e.to_string())?;

	let mut effective_dark = match normalized.as_str() {
		"dark" => true,
		"light" => false,
		_ => is_dark,
	};

	if let Some(window) = app.get_window("main") {
		let win_theme = match normalized.as_str() {
			"dark" => Some(tauri::Theme::Dark),
			"light" => Some(tauri::Theme::Light),
			_ => None,
		};
		let _ = window.set_theme(win_theme);
		if normalized == "system" {
			if let Ok(actual) = window.theme() {
				effective_dark = matches!(actual, tauri::Theme::Dark);
			}
		}
	}

	let webview_mode = match normalized.as_str() {
		"dark" => Some(true),
		"light" => Some(false),
		_ => None,
	};

	if let Some(main_wv) = app.get_webview("main") {
		apply_webview_color_scheme_mode(&main_wv, webview_mode);
	}

	let embedded_wv = state
		.embedded
		.lock()
		.ok()
		.and_then(|g| g.as_ref().map(|s| s.webview.clone()));
	if let Some(wv) = embedded_wv {
		apply_webview_color_scheme_mode(&wv, Some(effective_dark));
	}

	Ok(effective_dark)
}

#[tauri::command]
pub fn pick_data_dir(state: State<'_, AppState>) -> Result<Option<AppSettingsInfo>, String> {
	lock::guard(&state)?;
	let current_db = state.db_path()?;
	let current_dir = current_db
		.parent()
		.map(|p| p.to_path_buf())
		.unwrap_or_else(|| PathBuf::from("."));

	let Some(chosen) = rfd::FileDialog::new()
		.set_directory(&current_dir)
		.pick_folder()
	else {
		return Ok(None);
	};

	std::fs::create_dir_all(&chosen).map_err(|e| e.to_string())?;
	let new_db = chosen.join("GP-Re.db");

	if current_db.exists() && !new_db.exists() && current_db != new_db {
		std::fs::copy(&current_db, &new_db).map_err(|e| e.to_string())?;
	}

	let cfg = gp_re_lib::config::AppConfig {
		data_dir: Some(chosen.display().to_string()),
	};
	gp_re_lib::config::save(&cfg).map_err(|e| e.to_string())?;

	{
		let mut guard = state
			.db_path
			.lock()
			.map_err(|_| "Failed to lock app state".to_string())?;
		*guard = new_db;
	}

	tracing::info!("Data directory changed to {}", chosen.display());
	get_app_settings(state).map(Some)
}

#[tauri::command]
pub fn export_settings_and_accounts(
	state: State<'_, AppState>,
) -> Result<Option<ExportImportSummary>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let Some(dest) = rfd::FileDialog::new()
		.set_file_name("gp-re-settings-accounts.json")
		.add_filter("JSON Backup", &["json"])
		.save_file()
	else {
		return Ok(None);
	};

	let device_identity = gp_re_lib::DeviceIdentity::load_or_create(&db_path)
		.map_err(|e| e.to_string())?;
	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	let settings = db.get_all_settings().map_err(|e| e.to_string())?;
	let oauth = gp_re_lib::auth::OAuthManager::new(db_path)
		.map_err(|e| e.to_string())?;
	let accounts = oauth.list_accounts().map_err(|e| e.to_string())?;

	let accounts_count = accounts.len();
	let settings_count = settings.len();

	let bundle = BackupBundle {
		version: 1,
		exported_at: gp_re_lib::auth::android_auth::unix_now(),
		device_identity,
		settings,
		accounts,
	};

	let json = serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string())?;
	std::fs::write(&dest, json).map_err(|e| e.to_string())?;

	tracing::info!(
		"Exported {} account(s) and {} setting(s) to {}",
		accounts_count,
		settings_count,
		dest.display()
	);

	Ok(Some(ExportImportSummary {
		path: dest.display().to_string(),
		accounts_count,
		settings_count,
	}))
}

#[tauri::command]
pub fn import_settings_and_accounts(
	state: State<'_, AppState>,
	replace_existing: Option<bool>,
) -> Result<Option<ExportImportSummary>, String> {
	lock::guard(&state)?;
	let db_path = state.db_path()?;
	let Some(src) = rfd::FileDialog::new()
		.add_filter("JSON Backup", &["json"])
		.pick_file()
	else {
		return Ok(None);
	};

	let raw = std::fs::read_to_string(&src).map_err(|e| e.to_string())?;
	let bundle: BackupBundle = serde_json::from_str(&raw)
		.map_err(|e| format!("Invalid backup file format: {}", e))?;

	let replace = replace_existing.unwrap_or(false);

	gp_re_lib::DeviceIdentity::overwrite(&db_path, &bundle.device_identity)
		.map_err(|e| e.to_string())?;

	let db = gp_re_lib::Database::new(&db_path).map_err(|e| e.to_string())?;
	db.import_settings(&bundle.settings, replace)
		.map_err(|e| e.to_string())?;

	let oauth = gp_re_lib::auth::OAuthManager::new(db_path)
		.map_err(|e| e.to_string())?;
	let accounts_count = oauth
		.import_accounts(&bundle.accounts, replace)
		.map_err(|e| e.to_string())?;
	let settings_count = bundle.settings.len();

	tracing::info!(
		"Imported {} account(s) and {} setting(s) from {}",
		accounts_count,
		settings_count,
		src.display()
	);

	Ok(Some(ExportImportSummary {
		path: src.display().to_string(),
		accounts_count,
		settings_count,
	}))
}

#[tauri::command]
pub fn read_logs(state: State<'_, AppState>) -> Result<Vec<LogEntry>, String> {
	lock::guard(&state)?;
	let log_path = state.log_path()?;
	if !log_path.exists() {
		return Ok(Vec::new());
	}

	let content = std::fs::read_to_string(&log_path).map_err(|e| e.to_string())?;
	let mut entries = Vec::new();

	for raw_line in content.lines() {
		let line = raw_line.trim();
		if line.is_empty() {
			continue;
		}
		let parts: Vec<&str> = line.split_whitespace().collect();
		if parts.len() >= 3
			&& matches!(
				parts[1].to_uppercase().as_str(),
				"INFO" | "WARN" | "ERROR" | "DEBUG" | "TRACE"
			)
		{
			let timestamp = parts[0]
				.split('T')
				.nth(1)
				.map(|t| t.split('.').next().unwrap_or(t).trim_end_matches('Z'))
				.unwrap_or(parts[0])
				.to_string();
			let level = parts[1].to_uppercase();
			let message = parts[2..].join(" ");
			entries.push(LogEntry {
				timestamp,
				level,
				message,
			});
		} else {
			entries.push(LogEntry {
				timestamp: String::new(),
				level: "INFO".to_string(),
				message: line.to_string(),
			});
		}
	}

	if entries.len() > 500 {
		entries = entries.split_off(entries.len() - 500);
	}

	Ok(entries)
}

#[tauri::command]
pub fn clear_logs(state: State<'_, AppState>) -> Result<(), String> {
	lock::guard(&state)?;
	let log_path = state.log_path()?;
	if log_path.exists() {
		std::fs::write(&log_path, "").map_err(|e| e.to_string())?;
	}
	Ok(())
}

/// Perform DroidGuard devicekey attestation.
///
/// This is the core attestation call that proves device identity to Google.
/// It builds the devicekey token (header + EXECUTE result + flags blob + uuid),
/// wraps it in a kbwq body, POSTs it to Google's DroidGuard service, and parses
/// the kbwp response (secret c/d/e/f). The captured 26.50.31 EXECUTE result is
/// replayed as the task output.
#[tauri::command]
pub async fn perform_devicekey_attestation(
	state: State<'_, AppState>,
) -> Result<DeviceKeyResultInfo, String> {
	let db_path = state.db_path()?;
	let device = gp_re_lib::DeviceIdentity::load_or_create(&db_path)
		.map_err(|e| e.to_string())?;

	tracing::info!("Performing devicekey attestation for {} ({} as {})",
		device.model, device.spoof, device.brand);

	// Build the device key token and POST to Google
	let result = droidguard::post_devicekey(&device, droidguard::DEFAULT_DG_RESULT)
		.await
		.map_err(|e| format!("Devicekey attestation failed: {}", e))?;

	// Update the device identity with the result
	let updated = droidguard::update_identity_with_devicekey(&device, &result);
	let _ = gp_re_lib::DeviceIdentity::overwrite(&db_path, &updated);

	// Explain the flag 8 result
	let flag_explanation = if result.attestation_passed {
		format!("Flag 8 = {} (device certified via {} fingerprint)", result.flag_8, device.build_fingerprint)
	} else {
		format!("Flag 8 = {} (device may need flag seeding)", result.flag_8)
	};

	tracing::info!(
		"Devicekey attestation result: token_len={}, uuid={}, passed={}",
		result.token.len(),
		result.client_uuid,
		result.attestation_passed
	);

	Ok(DeviceKeyResultInfo {
		token: result.token,
		client_uuid: result.client_uuid,
		attestation_passed: result.attestation_passed,
		flag_8: result.flag_8,
		flag_8_explanation: flag_explanation,
	})
}
