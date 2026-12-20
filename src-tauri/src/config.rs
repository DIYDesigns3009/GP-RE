use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct AppConfig {
	pub data_dir: Option<String>,
}

fn exe_dir() -> PathBuf {
	std::env::current_exe()
		.ok()
		.and_then(|p| p.parent().map(|d| d.to_path_buf()))
		.unwrap_or_else(|| PathBuf::from("."))
}

fn default_base_dir() -> PathBuf {
	if let Ok(cwd) = std::env::current_dir() {
		if cwd.file_name().and_then(|n| n.to_str()) == Some("src-tauri") {
			if let Some(parent) = cwd.parent() {
				return parent.join("data");
			}
		}
		if cwd.join("src-tauri").is_dir() {
			return cwd.join("data");
		}
	}
	exe_dir().join("data")
}

fn config_path() -> PathBuf {
	default_base_dir()
		.parent()
		.map(|p| p.join("GP-Re.config.json"))
		.unwrap_or_else(|| exe_dir().join("GP-Re.config.json"))
}

pub fn load() -> AppConfig {
	std::fs::read_to_string(config_path())
		.or_else(|_| std::fs::read_to_string(exe_dir().join("GP-Re.config.json")))
		.ok()
		.and_then(|s| serde_json::from_str(&s).ok())
		.unwrap_or_default()
}

pub fn save(cfg: &AppConfig) -> anyhow::Result<()> {
	let json = serde_json::to_string_pretty(cfg)?;
	std::fs::write(config_path(), json)?;
	Ok(())
}

pub fn resolve_data_dir() -> PathBuf {
	let cfg = load();

	if let Some(dir) = cfg.data_dir {
		let p = PathBuf::from(&dir);
		if p.is_absolute() {
			return p;
		}
		return exe_dir().join(p);
	}

	let target_dir = default_base_dir();
	let target_db = target_dir.join("GP-Re.db");
	if !target_db.exists() {
		let legacy_candidates = [
			exe_dir().join("GP-Re.db"),
			std::env::current_dir()
				.unwrap_or_else(|_| PathBuf::from("."))
				.join("GP-Re.db"),
		];
		for candidate in legacy_candidates {
			if candidate.exists() && candidate != target_db {
				let _ = std::fs::create_dir_all(&target_dir);
				let _ = std::fs::copy(&candidate, &target_db);
				break;
			}
		}
	}

	target_dir
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_default_config_is_empty() {
		let cfg = AppConfig::default();
		assert!(cfg.data_dir.is_none());
	}

	#[test]
	fn test_config_roundtrip() {
		let cfg = AppConfig {
			data_dir: Some("C:\\Photos".to_string()),
		};
		let json = serde_json::to_string(&cfg).unwrap();
		let back: AppConfig = serde_json::from_str(&json).unwrap();
		assert_eq!(back.data_dir.as_deref(), Some("C:\\Photos"));
	}
}
