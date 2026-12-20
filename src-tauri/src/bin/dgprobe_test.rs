//! dgprobe_test — Test 4 harness: fire the devicekey POST live, once.
//!
//! Loads the app's DeviceIdentity from the same DB the Tauri app uses
//! (config::resolve_data_dir()/GP-Re.db), calls droidguard::post_devicekey with the
//! captured EXECUTE result, and reports the outcome. Persists the result back when a
//! --persist flag is given.
//!
//! usage: cargo run --bin dgprobe_test [--persist] [--spoof <codename>]
//!   --persist  write token/secret/uuid/attestation_passed back to the identity
//!   --spoof    set the spoof profile before firing (e.g. panther); default = current

use std::path::PathBuf;

use base64::Engine as _;
use gp_re_lib::config;
use gp_re_lib::crypto;
use gp_re_lib::device::DeviceIdentity;
use gp_re_lib::droidguard;

fn main() {
	let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
	match rt.block_on(run()) {
		Ok(()) => std::process::exit(0),
		Err(e) => {
			eprintln!("\n[FAIL] {}", e);
			let mut cur: &dyn std::error::Error = e.root_cause();
			let mut depth = 0;
			while depth < 8 {
				match cur.source() {
					Some(c) => {
						eprintln!("  caused by: {}", c);
						cur = c;
						depth += 1;
					}
					None => break,
				}
			}
			std::process::exit(1);
		}
	}
}

async fn run() -> anyhow::Result<()> {
	// --- args ---
	let args: Vec<String> = std::env::args().collect();
	let persist = args.iter().any(|a| a == "--persist");
	let spoof = args
		.iter()
		.position(|a| a == "--spoof")
		.and_then(|i| args.get(i + 1))
		.cloned();

	// --- DB path (same resolution as the app) ---
	let data_dir = config::resolve_data_dir();
	let db_path: PathBuf = data_dir.join("GP-Re.db");
	println!("[*] data dir : {}", data_dir.display());
	println!("[*] db path  : {}", db_path.display());
	if !db_path.exists() {
		anyhow::bail!("no GP-Re.db at {} — launch the app once to create it", db_path.display());
	}

	// --- load identity (+ vault key if the app uses one) ---
	let key = crypto::active_vault_key();
	let mut device = DeviceIdentity::load_or_create_with(&db_path, key.clone())?;
	println!(
		"[*] identity : spoof={} model={} sdk={} android_id={} fingerprint={}",
		device.spoof, device.model, device.sdk_int, device.android_id, device.build_fingerprint
	);
	println!("[*] client_uuid={} device_id_number={}", device.client_uuid, device.device_id_number);

	// --- optional spoof override ---
	if let Some(sp) = spoof.as_deref() {
		device = DeviceIdentity::set_spoof_with(&db_path, sp, key.clone())?;
		println!("[*] spoof set to {} ({} sdk={})", device.spoof, device.model, device.sdk_int);
	}

	// --- fire ---
	println!("\n[*] firing devicekey POST to {}{} ...", droidguard::DROIDGUARD_HOST, droidguard::DROIDGUARD_PATH);
	let result = droidguard::post_devicekey(&device, droidguard::DEFAULT_DG_RESULT).await?;

	// --- report ---
	println!("\n================ RESULT ================");
	println!("  HTTP            : 200 (parsed kbwp)");
	println!("  token           : {} chars ({} B raw)", result.token.len(), result.token_bytes.len());
	println!("  client_uuid     : {}", result.client_uuid);
	println!("  secret          : {} B", result.secret.len());
	println!("  secret (b64)    : {}", base64::engine::general_purpose::STANDARD.encode(&result.secret));
	println!("  kbwp c          : {}", result.kbwp_c);
	println!("  kbwp d          : {}", result.kbwp_d);
	println!("  kbwp f          : {} B {:?}", result.kbwp_f.len(), result.kbwp_f);
	println!("  flag_8          : {} (attestation_passed={})", result.flag_8, result.attestation_passed);
	println!("========================================");

	// --- spatula preview (needs a secret; proves the builder live) ---
	let spatula = droidguard::build_dgprobe_spatula(&result.secret, result.kbwp_c, result.kbwp_d, &result.kbwp_f);
	println!("\n[*] X-Goog-Spatula (dgprobe, {} chars):", spatula.len());
	println!("    {}", spatula);

	// --- persist ---
	if persist {
		let updated = droidguard::update_identity_with_devicekey(&device, &result);
		DeviceIdentity::overwrite_with(&db_path, &updated, key.clone())?;
		println!("\n[*] persisted: token + secret + client_uuid + attestation_passed -> {}", db_path.display());
	} else {
		println!("\n[*] not persisted (pass --persist to save token/secret/uuid)");
	}

	Ok(())
}