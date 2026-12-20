#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod lock;

use std::fs::OpenOptions;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tauri::Manager;
use tracing_subscriber::{fmt, prelude::*};

fn main() {
	let db_dir = gp_re_lib::config::resolve_data_dir();
	if let Err(e) = std::fs::create_dir_all(&db_dir) {
		eprintln!("Failed to create data directory: {e}");
	}
	let db_path = db_dir.join("GP-Re.db");
	let vault_active = lock::vault_enabled(&db_path);

	let log_path = db_dir.join("GP-Re.log");
	if let Ok(log_file) = OpenOptions::new().create(true).append(true).open(&log_path) {
		let log_file_template = log_file;
		let log_writer = move || {
			let file = log_file_template
				.try_clone()
				.expect("failed to clone log file handle");
			lock::RedactingWriter::new(file, vault_active)
		};
		let _ = tracing_subscriber::registry()
			.with(
				fmt::layer()
					.with_ansi(false)
					.with_writer(log_writer)
					.with_filter(tracing_subscriber::filter::LevelFilter::INFO),
			)
			.try_init();
	}

	let initial_theme = gp_re_lib::Database::new(&db_path)
		.ok()
		.map(|db| {
			let _ = db.reset_stale_uploads();
			db.get_setting("theme").ok().flatten()
		})
		.flatten()
		.unwrap_or_else(|| "system".to_string());
	let _ = gp_re_lib::DeviceIdentity::load_or_create(&db_path);
	let _ = gp_re_lib::auth::OAuthManager::new(db_path.clone());

	tracing::info!("Starting GP-Re (data dir: {})", db_dir.display());

	let http_thumb = reqwest::Client::builder()
		.tcp_nodelay(true)
		.build()
		.unwrap_or_else(|_| reqwest::Client::new());

	tauri::Builder::default()
		.register_asynchronous_uri_scheme_protocol("gpimg", move |ctx, request, responder| {
			let app = ctx.app_handle().clone();
			let http = http_thumb.clone();
			let uri = request.uri().to_string();
			let range_header = request
				.headers()
				.get("range")
				.and_then(|v| v.to_str().ok())
				.map(|s| s.to_string());
			tauri::async_runtime::spawn(async move {
				let app_state = app.try_state::<commands::AppState>();
				if app_state
					.map(|st| st.lock_state_locked.load(Ordering::SeqCst))
					.unwrap_or(false)
				{
					responder.respond(
						tauri::http::Response::builder()
							.status(423)
							.body(Vec::new())
							.unwrap(),
					);
					return;
				}

				let raw_url = uri
					.split_once("url=")
					.map(|(_, q)| q.split('&').next().unwrap_or(q))
					.and_then(|enc| urlencoding::decode(enc).ok())
					.map(|s| s.into_owned());

				let Some(target_url) = raw_url.filter(|u| {
					u.starts_with("https://")
						&& u.split('/')
							.nth(2)
							.is_some_and(|h| h.ends_with(".googleusercontent.com"))
				}) else {
					responder.respond(
						tauri::http::Response::builder()
							.status(400)
							.body(Vec::new())
							.unwrap(),
					);
					return;
				};

				let access_token = app
					.try_state::<commands::AppState>()
					.and_then(|st| st.db_path.lock().ok().map(|p| p.clone()))
					.and_then(|db_path| gp_re_lib::auth::OAuthManager::new(db_path).ok())
					.and_then(|oauth| oauth.get_active_account().ok().flatten())
					.map(|acc| acc.access_token);

				let mut req = http.get(&target_url);
				if let Some(tok) = access_token {
					req = req.header("Authorization", format!("Bearer {}", tok));
				}
				if let Some(ref rng) = range_header {
					req = req.header("Range", rng.as_str());
				}

				match req.send().await {
					Ok(resp) => {
						let status = resp.status().as_u16();
						let ct = resp
							.headers()
							.get("content-type")
							.and_then(|v| v.to_str().ok())
							.unwrap_or("application/octet-stream")
							.to_string();
						let content_range = resp
							.headers()
							.get("content-range")
							.and_then(|v| v.to_str().ok())
							.map(|s| s.to_string());
						let accept_ranges = resp
							.headers()
							.get("accept-ranges")
							.and_then(|v| v.to_str().ok())
							.map(|s| s.to_string());
						let bytes = resp.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
						let mut builder = tauri::http::Response::builder()
							.status(status)
							.header("Content-Type", ct)
							.header("Content-Length", bytes.len().to_string())
							.header("Cache-Control", "private, max-age=86400");
						if let Some(cr) = content_range {
							builder = builder.header("Content-Range", cr);
						}
						if let Some(ar) = accept_ranges {
							builder = builder.header("Accept-Ranges", ar);
						}
						responder.respond(builder.body(bytes).unwrap());
					}
					Err(_) => {
						responder.respond(
							tauri::http::Response::builder()
								.status(502)
								.body(Vec::new())
								.unwrap(),
						);
					}
				}
			});
		})
		.manage(commands::AppState {
			db_path: Mutex::new(db_path),
			embedded: Mutex::new(None),
			next_session_id: AtomicU64::new(0),
			backup_running: AtomicBool::new(false),
			backup_paused: Arc::new(AtomicBool::new(false)),
			backup_last_pct: AtomicU64::new(0),
			backup_pause_notify: Arc::new(tokio::sync::Notify::new()),
			vault_key: Arc::new(RwLock::new(None)),
			lock_state_locked: Arc::new(AtomicBool::new(vault_active)),
			last_activity_unix: Arc::new(AtomicI64::new(gp_re_lib::crypto::unix_now())),
			lockscreen_tasks: Arc::new(Mutex::new(Vec::new())),
		})
		.setup(move |app| {
			if let Some(window) = app.get_window("main") {
				let win_theme = match initial_theme.as_str() {
					"dark" => Some(tauri::Theme::Dark),
					"light" => Some(tauri::Theme::Light),
					_ => None,
				};
				let _ = window.set_theme(win_theme);
			}
			lock::register_session_lock(app.handle());
			Ok(())
		})
		.invoke_handler(tauri::generate_handler![
			commands::get_bootstrap_state,
			commands::get_device_identity,
			commands::get_device_profiles,
			commands::set_device_spoof,
			commands::perform_devicekey_attestation,
			commands::load_tokens,
			commands::list_accounts,
			commands::switch_account,
			commands::remove_account,
			commands::refresh_account_session,
			commands::update_account_preferences,
			commands::open_account_portal,
			commands::check_account_g1_eligibility,
			commands::sign_out,
			commands::start_embedded_login,
			commands::update_embedded_login_bounds,
			commands::set_embedded_login_visible,
			commands::cancel_embedded_login,
			commands::check_g1_eligibility,
			commands::get_media_items,
			commands::get_media_page,
			commands::sync_library,
			commands::toggle_favorite,
			commands::trash_media_items,
			commands::set_item_date_time,
			commands::get_collections,
			commands::get_collection_items,
			commands::create_collection,
			commands::add_items_to_collection,
			commands::set_collection_cover,
			commands::rename_collection,
			commands::delete_collections,
			commands::search_media,
			commands::get_backup_queue,
			commands::queue_backup,
			commands::pick_backup_files,
			commands::pick_backup_folder,
			commands::remove_backup_item,
			commands::remove_backup_items,
			commands::retry_backup_items,
			commands::reorder_backup_items,
			commands::clear_finished_backups,
			commands::retry_failed_backups,
			commands::get_backup_running,
			commands::pause_backup,
			commands::resume_backup,
			commands::process_backup_queue,
			commands::get_app_settings,
			commands::set_upload_concurrency,
			commands::set_upload_protocol,
			commands::set_theme_preference,
			commands::pick_data_dir,
			commands::export_settings_and_accounts,
			commands::import_settings_and_accounts,
			commands::read_logs,
			commands::clear_logs,
			lock::get_lock_status,
			lock::enable_lockscreen,
			lock::disable_lockscreen,
			lock::change_lock_secret,
			lock::set_lock_timeout,
			lock::lock_app,
			lock::unlock_app,
			lock::get_lockscreen_tasks,
			lock::report_user_activity,
			lock::reset_vault,
		])
		.run(tauri::generate_context!())
		.expect("error while running tauri application");
}
