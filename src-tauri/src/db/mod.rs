use anyhow::Result;
use rusqlite::{params, types::ValueRef, Connection, Row};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::crypto::{self, VaultKey};
use crate::models::{Collection, CollectionItem, MediaItem};

static INITIALIZED_CORE_DBS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

pub fn open_configured_connection(path: &Path) -> Result<Connection> {
	let conn = Connection::open(path)?;
	conn.busy_timeout(Duration::from_millis(5000))?;
	conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;
	Ok(conn)
}

enum StoredReal {
	Real(f64),
	Text(String),
}

fn read_opt_text(row: &Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
	match row.get_ref(idx)? {
		ValueRef::Null => Ok(None),
		ValueRef::Text(bytes) => Ok(Some(String::from_utf8_lossy(bytes).into_owned())),
		ValueRef::Blob(bytes) => Ok(Some(String::from_utf8_lossy(bytes).into_owned())),
		ValueRef::Integer(n) => Ok(Some(n.to_string())),
		ValueRef::Real(f) => Ok(Some(f.to_string())),
	}
}

fn read_opt_f64(row: &Row<'_>, idx: usize) -> rusqlite::Result<Option<StoredReal>> {
	match row.get_ref(idx)? {
		ValueRef::Null => Ok(None),
		ValueRef::Real(f) => Ok(Some(StoredReal::Real(f))),
		ValueRef::Integer(n) => Ok(Some(StoredReal::Real(n as f64))),
		ValueRef::Text(bytes) => Ok(Some(StoredReal::Text(String::from_utf8_lossy(bytes).into_owned()))),
		ValueRef::Blob(bytes) => Ok(Some(StoredReal::Text(String::from_utf8_lossy(bytes).into_owned()))),
	}
}

struct RawMedia {
	id: String,
	description: Option<String>,
	product_url: Option<String>,
	width: Option<i32>,
	height: Option<i32>,
	timestamp: i64,
	latitude: Option<StoredReal>,
	longitude: Option<StoredReal>,
	filename: Option<String>,
	mime_type: Option<String>,
	size: Option<i64>,
	favorite: bool,
	trashed: bool,
	media_key: Option<String>,
	dedup_key: Option<String>,
	synced_at: Option<i64>,
	quota_charged_bytes: Option<i64>,
	quota_exempt: Option<bool>,
}

fn map_media_row(row: &Row<'_>, base: usize) -> rusqlite::Result<RawMedia> {
	Ok(RawMedia {
		id: row.get(base)?,
		description: read_opt_text(row, base + 1)?,
		product_url: read_opt_text(row, base + 2)?,
		width: row.get(base + 3)?,
		height: row.get(base + 4)?,
		timestamp: row.get(base + 5)?,
		latitude: read_opt_f64(row, base + 6)?,
		longitude: read_opt_f64(row, base + 7)?,
		filename: read_opt_text(row, base + 8)?,
		mime_type: read_opt_text(row, base + 9)?,
		size: row.get(base + 10)?,
		favorite: row.get::<_, i32>(base + 11)? != 0,
		trashed: row.get::<_, i32>(base + 12)? != 0,
		media_key: read_opt_text(row, base + 13)?,
		dedup_key: read_opt_text(row, base + 14)?,
		synced_at: row.get(base + 15)?,
		quota_charged_bytes: row.get(base + 16)?,
		quota_exempt: row.get::<_, Option<i32>>(base + 17)?.map(|v| v != 0),
	})
}

struct RawCollection {
	id: String,
	name: String,
	cover_item_id: Option<String>,
	item_count: i32,
	created_at: Option<i64>,
	updated_at: Option<i64>,
	cover_url: Option<String>,
	cover_item_url: Option<String>,
	first_item_id: Option<String>,
	first_item_url: Option<String>,
}

pub struct Database {
	conn: Connection,
	key: Option<VaultKey>,
}

impl Database {
	pub fn new(path: &Path) -> Result<Self> {
		Self::open_with(path, crypto::active_vault_key())
	}

	pub fn with_key(path: &Path, key: Option<VaultKey>) -> Result<Self> {
		Self::open_with(path, key)
	}

	fn open_with(path: &Path, key: Option<VaultKey>) -> Result<Self> {
		let file_existed = path.exists() && std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false);
		let conn = open_configured_connection(path)?;

		let set_mutex = INITIALIZED_CORE_DBS.get_or_init(|| Mutex::new(HashSet::new()));
		let needs_init = if !file_existed {
			true
		} else {
			set_mutex
				.lock()
				.map(|s| !s.contains(path))
				.unwrap_or(true)
		};

		if needs_init {
			Self::ensure_tables(&conn)?;
			if let Ok(mut s) = set_mutex.lock() {
				s.insert(path.to_path_buf());
			}
		}

		Ok(Self { conn, key })
	}

	fn ensure_tables(conn: &Connection) -> Result<()> {
		conn.execute_batch(
			"CREATE TABLE IF NOT EXISTS media_items (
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
			CREATE TABLE IF NOT EXISTS collections (
				id TEXT PRIMARY KEY,
				name TEXT NOT NULL,
				cover_item_id TEXT,
				item_count INTEGER DEFAULT 0,
				created_at INTEGER,
				updated_at INTEGER
			);
			CREATE TABLE IF NOT EXISTS collection_items (
				collection_id TEXT NOT NULL,
				item_id TEXT NOT NULL,
				added_at INTEGER,
				PRIMARY KEY (collection_id, item_id),
				FOREIGN KEY (collection_id) REFERENCES collections(id),
				FOREIGN KEY (item_id) REFERENCES media_items(id)
			);
			CREATE TABLE IF NOT EXISTS backup_queue (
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
			CREATE TABLE IF NOT EXISTS settings (
				key TEXT PRIMARY KEY,
				value TEXT NOT NULL
			);
			CREATE INDEX IF NOT EXISTS idx_media_timestamp ON media_items(timestamp DESC);
			CREATE INDEX IF NOT EXISTS idx_media_favorite ON media_items(favorite) WHERE favorite = 1;
			CREATE INDEX IF NOT EXISTS idx_collection_items_collection ON collection_items(collection_id);",
		)?;

		let _ = conn.execute("ALTER TABLE media_items ADD COLUMN quota_charged_bytes INTEGER", []);
		let _ = conn.execute("ALTER TABLE media_items ADD COLUMN quota_exempt INTEGER", []);
		let _ = conn.execute("ALTER TABLE collections ADD COLUMN cover_url TEXT", []);
		let _ = conn.execute("ALTER TABLE backup_queue ADD COLUMN sort_order INTEGER DEFAULT 0", []);
		let _ = conn.execute("ALTER TABLE backup_queue ADD COLUMN resume_url TEXT", []);
		let _ = conn.execute("ALTER TABLE backup_queue ADD COLUMN sha1_b64 TEXT", []);
		let _ = conn.execute("UPDATE backup_queue SET sort_order = id WHERE sort_order IS NULL OR sort_order = 0", []);

		crypto::ensure_vault_table(conn)?;

		Ok(())
	}

	fn enc_field(key: Option<&VaultKey>, table: &str, column: &str, row_id: &str, value: Option<&str>) -> Result<Option<String>> {
		match (key, value) {
			(Some(k), Some(v)) => Ok(Some(crypto::encrypt_field(k, &crypto::field_aad(table, column, row_id), v)?)),
			(_, v) => Ok(v.map(|s| s.to_string())),
		}
	}

	fn dec_field(key: Option<&VaultKey>, table: &str, column: &str, row_id: &str, value: Option<String>) -> Result<Option<String>> {
		match (key, value) {
			(Some(k), Some(s)) if crypto::is_encrypted(&s) => {
				Ok(Some(crypto::decrypt_field(k, &crypto::field_aad(table, column, row_id), &s)?))
			}
			(_, v) => Ok(v),
		}
	}

	fn stored_real_to_f64(key: Option<&VaultKey>, table: &str, column: &str, row_id: &str, value: Option<StoredReal>) -> Result<Option<f64>> {
		match value {
			Some(StoredReal::Real(f)) => Ok(Some(f)),
			Some(StoredReal::Text(s)) => {
				let dec = Self::dec_field(key, table, column, row_id, Some(s))?;
				Ok(dec.and_then(|t| t.parse::<f64>().ok()))
			}
			None => Ok(None),
		}
	}

	fn materialize_media(&self, raw: RawMedia) -> Result<MediaItem> {
		let key = self.key.as_ref();
		let id = raw.id;
		Ok(MediaItem {
			description: Self::dec_field(key, "media_items", "description", &id, raw.description)?,
			product_url: Self::dec_field(key, "media_items", "product_url", &id, raw.product_url)?,
			width: raw.width,
			height: raw.height,
			timestamp: raw.timestamp,
			latitude: Self::stored_real_to_f64(key, "media_items", "latitude", &id, raw.latitude)?,
			longitude: Self::stored_real_to_f64(key, "media_items", "longitude", &id, raw.longitude)?,
			filename: Self::dec_field(key, "media_items", "filename", &id, raw.filename)?,
			mime_type: raw.mime_type,
			size: raw.size,
			favorite: raw.favorite,
			trashed: raw.trashed,
			media_key: raw.media_key,
			dedup_key: raw.dedup_key,
			synced_at: raw.synced_at,
			quota_charged_bytes: raw.quota_charged_bytes,
			quota_exempt: raw.quota_exempt,
			id,
		})
	}

	pub fn upsert_media_item(&self, item: &MediaItem) -> Result<()> {
		let description = Self::enc_field(self.key.as_ref(), "media_items", "description", &item.id, item.description.as_deref())?;
		let product_url = Self::enc_field(self.key.as_ref(), "media_items", "product_url", &item.id, item.product_url.as_deref())?;
		let lat_text = item.latitude.map(|f| f.to_string());
		let longitude_text = item.longitude.map(|f| f.to_string());
		let latitude = Self::enc_field(self.key.as_ref(), "media_items", "latitude", &item.id, lat_text.as_deref())?;
		let longitude = Self::enc_field(self.key.as_ref(), "media_items", "longitude", &item.id, longitude_text.as_deref())?;
		let filename = Self::enc_field(self.key.as_ref(), "media_items", "filename", &item.id, item.filename.as_deref())?;

		self.conn.execute(
			"INSERT OR REPLACE INTO media_items (
				id, description, product_url, width, height, timestamp,
				latitude, longitude, filename, mime_type, size,
				favorite, trashed, media_key, dedup_key, synced_at,
				quota_charged_bytes, quota_exempt
			) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
			params![
				item.id,
				description,
				product_url,
				item.width,
				item.height,
				item.timestamp,
				latitude,
				longitude,
				filename,
				item.mime_type,
				item.size,
				item.favorite as i32,
				item.trashed as i32,
				item.media_key,
				item.dedup_key,
				item.synced_at,
				item.quota_charged_bytes,
				item.quota_exempt.map(|b| if b { 1i32 } else { 0i32 })
			],
		)?;

		Ok(())
	}

	pub fn query_media_items(&self, limit: i32, offset: i32) -> Result<Vec<MediaItem>> {
		self.query_media_items_filtered(limit, offset, false)
	}

	pub fn query_media_items_filtered(
		&self,
		limit: i32,
		offset: i32,
		favorites_only: bool,
	) -> Result<Vec<MediaItem>> {
		let fav_clause = if favorites_only {
			"AND favorite = 1"
		} else {
			""
		};
		let sql = format!(
			"WITH ranked AS (
			   SELECT id, description, product_url, width, height, timestamp,
			          latitude, longitude, filename, mime_type, size,
			          favorite, trashed, media_key, dedup_key, synced_at,
			          quota_charged_bytes, quota_exempt,
			          ROW_NUMBER() OVER (
			              PARTITION BY COALESCE(dedup_key, id) || '|' || timestamp || '|' || COALESCE(width, 0) || '|' || COALESCE(height, 0)
			              ORDER BY favorite DESC, synced_at DESC, id ASC
			          ) AS rn
			   FROM media_items
			   WHERE trashed = 0 {fav_clause}
			 )
			 SELECT id, description, product_url, width, height, timestamp,
			        latitude, longitude, filename, mime_type, size,
			        favorite, trashed, media_key, dedup_key, synced_at,
			        quota_charged_bytes, quota_exempt
			 FROM ranked
			 WHERE rn = 1
			 ORDER BY timestamp DESC
			 LIMIT ?1 OFFSET ?2"
		);
		let mut stmt = self.conn.prepare(&sql)?;

		let raws: Vec<RawMedia> = stmt
			.query_map(params![limit, offset], |row| map_media_row(row, 0))?
			.collect::<Result<Vec<_>, _>>()?;

		let mut items = Vec::with_capacity(raws.len());
		for raw in raws {
			items.push(self.materialize_media(raw)?);
		}

		Ok(items)
	}

	pub fn count_media_items(&self) -> Result<(usize, usize)> {
		let (total, favs): (i64, i64) = self.conn.query_row(
			"WITH ranked AS (
			   SELECT favorite,
			          ROW_NUMBER() OVER (
			              PARTITION BY COALESCE(dedup_key, id) || '|' || timestamp || '|' || COALESCE(width, 0) || '|' || COALESCE(height, 0)
			              ORDER BY favorite DESC, synced_at DESC, id ASC
			          ) AS rn
			   FROM media_items
			   WHERE trashed = 0
			 )
			 SELECT COUNT(*), COALESCE(SUM(CASE WHEN favorite = 1 THEN 1 ELSE 0 END), 0)
			 FROM ranked
			 WHERE rn = 1",
			[],
			|row| Ok((row.get(0)?, row.get(1)?)),
		)?;
		Ok((total.max(0) as usize, favs.max(0) as usize))
	}

	pub fn upsert_collection(&self, collection: &Collection) -> Result<()> {
		let name = Self::enc_field(self.key.as_ref(), "collections", "name", &collection.id, Some(collection.name.as_str()))?;
		let cover_url = Self::enc_field(self.key.as_ref(), "collections", "cover_url", &collection.id, collection.cover_url.as_deref())?;
		self.conn.execute(
			"INSERT INTO collections (id, name, cover_item_id, cover_url, item_count, created_at, updated_at)
			 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
			 ON CONFLICT(id) DO UPDATE SET
			   name = excluded.name,
			   cover_item_id = COALESCE(excluded.cover_item_id, collections.cover_item_id),
			   cover_url = COALESCE(excluded.cover_url, collections.cover_url),
			   item_count = excluded.item_count,
			   updated_at = excluded.updated_at",
			params![
				collection.id,
				name,
				collection.cover_item_id,
				cover_url,
				collection.item_count,
				collection.created_at,
				collection.updated_at
			],
		)?;

		Ok(())
	}

	pub fn query_collections(&self) -> Result<Vec<Collection>> {
		let mut stmt = self.conn.prepare(
			"SELECT c.id, c.name, c.cover_item_id, c.item_count, c.created_at, c.updated_at, c.cover_url,
			        (SELECT m.product_url FROM media_items m WHERE m.id = c.cover_item_id LIMIT 1),
			        (SELECT m2.id FROM collection_items ci
			          JOIN media_items m2 ON m2.id = ci.item_id
			          WHERE ci.collection_id = c.id AND m2.trashed = 0 AND m2.product_url IS NOT NULL
			          ORDER BY ci.added_at DESC LIMIT 1),
			        (SELECT m2.product_url FROM collection_items ci
			          JOIN media_items m2 ON m2.id = ci.item_id
			          WHERE ci.collection_id = c.id AND m2.trashed = 0 AND m2.product_url IS NOT NULL
			          ORDER BY ci.added_at DESC LIMIT 1)
			 FROM collections c
			 ORDER BY c.updated_at DESC",
		)?;

		let raws: Vec<RawCollection> = stmt
			.query_map([], |row| {
				Ok(RawCollection {
					id: row.get(0)?,
					name: read_opt_text(row, 1)?.unwrap_or_default(),
					cover_item_id: read_opt_text(row, 2)?,
					item_count: row.get(3)?,
					created_at: row.get(4)?,
					updated_at: row.get(5)?,
					cover_url: read_opt_text(row, 6)?,
					cover_item_url: read_opt_text(row, 7)?,
					first_item_id: read_opt_text(row, 8)?,
					first_item_url: read_opt_text(row, 9)?,
				})
			})?
			.collect::<Result<Vec<_>, _>>()?;

		let key = self.key.as_ref();
		let mut collections = Vec::with_capacity(raws.len());
		for rc in raws {
			let name = Self::dec_field(key, "collections", "name", &rc.id, Some(rc.name))?;
			let cover = match (rc.cover_item_url, rc.cover_url, rc.first_item_url) {
				(Some(u), _, _) => {
					Self::dec_field(key, "media_items", "product_url", rc.cover_item_id.as_deref().unwrap_or(""), Some(u))?
				}
				(_, Some(u), _) => Self::dec_field(key, "collections", "cover_url", &rc.id, Some(u))?,
				(_, _, Some(u)) => {
					Self::dec_field(key, "media_items", "product_url", rc.first_item_id.as_deref().unwrap_or(""), Some(u))?
				}
				(_, _, _) => None,
			};
			collections.push(Collection {
				id: rc.id,
				name: name.unwrap_or_default(),
				cover_item_id: rc.cover_item_id,
				cover_url: cover,
				item_count: rc.item_count,
				created_at: rc.created_at,
				updated_at: rc.updated_at,
			});
		}

		Ok(collections)
	}

	pub fn add_to_collection(&self, collection_id: &str, item_id: &str) -> Result<()> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;

		self.conn.execute(
			"INSERT OR IGNORE INTO collection_items (collection_id, item_id, added_at)
			 VALUES (?1, ?2, ?3)",
			params![collection_id, item_id, now],
		)?;

		self.conn.execute(
			"UPDATE collections
			 SET item_count = (SELECT COUNT(*) FROM collection_items WHERE collection_id = ?2),
			     cover_item_id = COALESCE(cover_item_id, ?3),
			     updated_at = ?1
			 WHERE id = ?2",
			params![now, collection_id, item_id],
		)?;

		Ok(())
	}

	pub fn add_items_to_collection(
		&mut self,
		collection_id: &str,
		item_ids: &[String],
	) -> Result<usize> {
		if item_ids.is_empty() {
			return Ok(0);
		}
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let tx = self.conn.transaction()?;
		let mut added = 0usize;
		{
			let mut stmt = tx.prepare(
				"INSERT OR IGNORE INTO collection_items (collection_id, item_id, added_at)
				 VALUES (?1, ?2, ?3)",
			)?;
			for id in item_ids {
				added += stmt.execute(params![collection_id, id, now])?;
			}
		}
		let first_id = item_ids.first().map(|s| s.as_str());
		tx.execute(
			"UPDATE collections
			 SET item_count = (SELECT COUNT(*) FROM collection_items WHERE collection_id = ?2),
			     cover_item_id = COALESCE(cover_item_id, ?3),
			     updated_at = ?1
			 WHERE id = ?2",
			params![now, collection_id, first_id],
		)?;
		tx.commit()?;
		Ok(added)
	}

	pub fn set_collection_cover(&self, collection_id: &str, item_id: &str) -> Result<()> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let raw_url: Option<String> = self.conn.query_row(
			"SELECT product_url FROM media_items WHERE id = ?1 LIMIT 1",
			params![item_id],
			|row| read_opt_text(row, 0),
		)?;
		let encrypted_cover = match raw_url {
			Some(u) => {
				let dec = Self::dec_field(self.key.as_ref(), "media_items", "product_url", item_id, Some(u))?;
				Self::enc_field(self.key.as_ref(), "collections", "cover_url", collection_id, dec.as_deref())?
			}
			None => None,
		};
		self.conn.execute(
			"UPDATE collections
			 SET cover_item_id = ?1,
			     cover_url = COALESCE(?2, cover_url),
			     updated_at = ?3
			 WHERE id = ?4",
			params![item_id, encrypted_cover, now, collection_id],
		)?;
		Ok(())
	}

	pub fn rename_collection(&self, collection_id: &str, new_name: &str) -> Result<()> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let name = Self::enc_field(self.key.as_ref(), "collections", "name", collection_id, Some(new_name))?;
		self.conn.execute(
			"UPDATE collections SET name = ?1, updated_at = ?2 WHERE id = ?3",
			params![name, now, collection_id],
		)?;
		Ok(())
	}

	pub fn delete_collections(&mut self, collection_ids: &[String]) -> Result<usize> {
		if collection_ids.is_empty() {
			return Ok(0);
		}
		let tx = self.conn.transaction()?;
		let mut deleted = 0usize;
		{
			let mut del_links =
				tx.prepare("DELETE FROM collection_items WHERE collection_id = ?1")?;
			let mut del_col = tx.prepare("DELETE FROM collections WHERE id = ?1")?;
			for id in collection_ids {
				del_links.execute(params![id])?;
				deleted += del_col.execute(params![id])?;
			}
		}
		tx.commit()?;
		Ok(deleted)
	}

	pub fn query_collection_items(&self, collection_id: &str) -> Result<Vec<CollectionItem>> {
		let mut stmt = self.conn.prepare(
			"SELECT ci.collection_id, ci.item_id, ci.added_at,
			        m.id, m.description, m.product_url, m.width, m.height, m.timestamp,
			        m.latitude, m.longitude, m.filename, m.mime_type, m.size,
			        m.favorite, m.trashed, m.media_key, m.dedup_key, m.synced_at,
			        m.quota_charged_bytes, m.quota_exempt
			 FROM collection_items ci
			 JOIN media_items m ON m.id = ci.item_id
			 WHERE ci.collection_id = ?1
			 ORDER BY ci.added_at DESC",
		)?;

		let raws: Vec<(String, String, Option<i64>, RawMedia)> = stmt
			.query_map(params![collection_id], |row| {
				Ok((row.get(0)?, row.get(1)?, row.get(2)?, map_media_row(row, 3)?))
			})?
			.collect::<Result<Vec<_>, _>>()?;

		let mut items = Vec::with_capacity(raws.len());
		for (collection_id, item_id, added_at, raw) in raws {
			items.push(CollectionItem {
				collection_id,
				item_id,
				added_at,
				media: self.materialize_media(raw)?,
			});
		}

		Ok(items)
	}

	pub fn queue_backup(&self, local_path: &str) -> Result<()> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let next_order: i64 = self
			.conn
			.query_row(
				"SELECT COALESCE(MAX(sort_order), 0) + 1 FROM backup_queue",
				[],
				|row| row.get(0),
			)
			.unwrap_or(1);

		self.conn.execute(
			"INSERT INTO backup_queue (local_path, status, created_at, updated_at, sort_order)
			 VALUES ('', 'pending', ?1, ?1, ?2)",
			params![now, next_order],
		)?;
		let id = self.conn.last_insert_rowid();
		let path = Self::enc_field(self.key.as_ref(), "backup_queue", "local_path", &id.to_string(), Some(local_path))?;
		self.conn.execute(
			"UPDATE backup_queue SET local_path = ?1 WHERE id = ?2",
			params![path, id],
		)?;

		Ok(())
	}

	pub fn queue_backups_bulk(&mut self, paths: &[String]) -> Result<usize> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let tx = self.conn.transaction()?;
		let mut next_order: i64 = tx
			.query_row(
				"SELECT COALESCE(MAX(sort_order), 0) + 1 FROM backup_queue",
				[],
				|row| row.get(0),
			)
			.unwrap_or(1);
		let mut count = 0usize;
		{
			let mut stmt = tx.prepare(
				"INSERT INTO backup_queue (local_path, status, created_at, updated_at, sort_order)
				 VALUES ('', 'pending', ?1, ?1, ?2)",
			)?;
			for raw in paths {
				let trimmed = raw.trim();
				if !trimmed.is_empty() {
					stmt.execute(params![now, next_order])?;
					let id = tx.last_insert_rowid();
					let path = Self::enc_field(self.key.as_ref(), "backup_queue", "local_path", &id.to_string(), Some(trimmed))?;
					tx.execute(
						"UPDATE backup_queue SET local_path = ?1 WHERE id = ?2",
						params![path, id],
					)?;
					next_order += 1;
					count += 1;
				}
			}
		}
		tx.commit()?;
		Ok(count)
	}

	pub fn query_pending_backups(&self, limit: i32) -> Result<Vec<(i64, String)>> {
		let mut stmt = self.conn.prepare(
			"SELECT id, local_path FROM backup_queue
			 WHERE status = 'pending'
			 ORDER BY sort_order ASC, id ASC
			 LIMIT ?1",
		)?;

		let raws: Vec<(i64, Option<String>)> = stmt
			.query_map(params![limit], |row| Ok((row.get(0)?, read_opt_text(row, 1)?)))?
			.collect::<Result<Vec<_>, _>>()?;

		let key = self.key.as_ref();
		let mut items = Vec::with_capacity(raws.len());
		for (id, path) in raws {
			let path = Self::dec_field(key, "backup_queue", "local_path", &id.to_string(), path)?
				.unwrap_or_default();
			items.push((id, path));
		}

		Ok(items)
	}

	pub fn query_pending_backups_with_resume(
		&self,
		limit: i32,
	) -> Result<Vec<(i64, String, Option<String>, Option<String>)>> {
		let mut stmt = self.conn.prepare(
			"SELECT id, local_path, resume_url, sha1_b64 FROM backup_queue
			 WHERE status = 'pending'
			 ORDER BY sort_order ASC, id ASC
			 LIMIT ?1",
		)?;

		let raws: Vec<(i64, Option<String>, Option<String>, Option<String>)> = stmt
			.query_map(params![limit], |row| {
				Ok((row.get(0)?, read_opt_text(row, 1)?, read_opt_text(row, 2)?, read_opt_text(row, 3)?))
			})?
			.collect::<Result<Vec<_>, _>>()?;

		let key = self.key.as_ref();
		let mut items = Vec::with_capacity(raws.len());
		for (id, path, resume_url, sha1_b64) in raws {
			let path = Self::dec_field(key, "backup_queue", "local_path", &id.to_string(), path)?
				.unwrap_or_default();
			let resume_url = Self::dec_field(key, "backup_queue", "resume_url", &id.to_string(), resume_url)?;
			items.push((id, path, resume_url, sha1_b64));
		}

		Ok(items)
	}

	pub fn set_backup_resume_state(
		&self,
		id: i64,
		resume_url: Option<&str>,
		sha1_b64: Option<&str>,
	) -> Result<()> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let resume = Self::enc_field(self.key.as_ref(), "backup_queue", "resume_url", &id.to_string(), resume_url)?;
		self.conn.execute(
			"UPDATE backup_queue SET resume_url = ?1, sha1_b64 = ?2, updated_at = ?3 WHERE id = ?4",
			params![resume, sha1_b64, now, id],
		)?;
		Ok(())
	}

	pub fn update_backup_status(&self, id: i64, status: &str, upload_id: Option<&str>, error: Option<&str>) -> Result<()> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let error = Self::enc_field(self.key.as_ref(), "backup_queue", "error_message", &id.to_string(), error)?;

		if status == "uploaded" {
			self.conn.execute(
				"UPDATE backup_queue
				 SET status = ?1, upload_id = ?2, error_message = ?3, updated_at = ?4,
				     resume_url = NULL, sha1_b64 = NULL
				 WHERE id = ?5",
				params![status, upload_id, error, now, id],
			)?;
		} else {
			self.conn.execute(
				"UPDATE backup_queue SET status = ?1, upload_id = ?2, error_message = ?3, updated_at = ?4
				 WHERE id = ?5",
				params![status, upload_id, error, now, id],
			)?;
		}

		Ok(())
	}

	pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
		let mut stmt = self.conn.prepare("SELECT value FROM settings WHERE key = ?1")?;
		let result = stmt.query_row(params![key], |row| read_opt_text(row, 0));
		match result {
			Ok(value) => {
				if crypto::settings_key_is_sensitive(key) {
					Ok(Self::dec_field(self.key.as_ref(), "settings", key, key, value)?)
				} else {
					Ok(value)
				}
			}
			Err(_) => Ok(None),
		}
	}

	pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
		let stored = if crypto::settings_key_is_sensitive(key) {
			Self::enc_field(self.key.as_ref(), "settings", key, key, Some(value))?
		} else {
			Some(value.to_string())
		};
		self.conn.execute(
			"INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
			params![key, stored],
		)?;
		Ok(())
	}

	pub fn get_all_settings(&self) -> Result<BTreeMap<String, String>> {
		let mut stmt = self.conn.prepare("SELECT key, value FROM settings ORDER BY key ASC")?;
		let rows: Vec<(String, Option<String>)> = stmt
			.query_map([], |row| Ok((row.get::<_, String>(0)?, read_opt_text(row, 1)?)))?
			.collect::<Result<Vec<_>, _>>()?;
		let key = self.key.as_ref();
		let mut out = BTreeMap::new();
		for (setting_key, value) in rows {
			let value = if crypto::settings_key_is_sensitive(&setting_key) {
				Self::dec_field(key, "settings", &setting_key, &setting_key, value)?
			} else {
				value
			};
			if let Some(v) = value {
				out.insert(setting_key, v);
			}
		}
		Ok(out)
	}

	pub fn import_settings(&self, settings: &BTreeMap<String, String>, replace_existing: bool) -> Result<()> {
		if replace_existing {
			self.conn.execute("DELETE FROM settings", [])?;
		}
		for (k, v) in settings {
			self.set_setting(k, v)?;
		}
		Ok(())
	}

	pub fn toggle_favorite(&self, item_id: &str) -> Result<bool> {
		self.conn.execute(
			"UPDATE media_items SET favorite = CASE WHEN favorite = 0 THEN 1 ELSE 0 END WHERE id = ?1",
			params![item_id],
		)?;
		let fav: i32 = self.conn.query_row(
			"SELECT favorite FROM media_items WHERE id = ?1",
			params![item_id],
			|row| row.get(0),
		)?;
		Ok(fav != 0)
	}

	pub fn set_media_item_timestamp(&self, item_id: &str, timestamp: i64) -> Result<()> {
		self.conn.execute(
			"UPDATE media_items SET timestamp = ?1 WHERE id = ?2",
			params![timestamp, item_id],
		)?;
		Ok(())
	}

	pub fn trash_media_items(&self, item_ids: &[String]) -> Result<usize> {
		let mut count = 0;
		for id in item_ids {
			count += self.conn.execute(
				"UPDATE media_items SET trashed = 1 WHERE id = ?1",
				params![id],
			)?;
		}
		Ok(count)
	}

	pub fn prune_stale_media_items(&self, active_ids: &HashSet<String>) -> Result<usize> {
		let mut stmt = self.conn.prepare("SELECT id FROM media_items")?;
		let existing: Vec<String> = stmt
			.query_map([], |row| row.get::<_, String>(0))?
			.collect::<Result<Vec<_>, _>>()?;
		let mut removed = 0usize;
		for id in existing {
			if !active_ids.contains(&id) {
				let _ = self.conn.execute("DELETE FROM collection_items WHERE item_id = ?1", params![&id]);
				removed += self.conn.execute("DELETE FROM media_items WHERE id = ?1", params![&id])?;
			}
		}
		Ok(removed)
	}

	pub fn prune_stale_collections(&self, active_ids: &HashSet<String>) -> Result<usize> {
		let mut stmt = self.conn.prepare("SELECT id FROM collections")?;
		let existing: Vec<String> = stmt
			.query_map([], |row| row.get::<_, String>(0))?
			.collect::<Result<Vec<_>, _>>()?;
		let mut removed = 0usize;
		for id in existing {
			if !active_ids.contains(&id) {
				let _ = self.conn.execute(
					"DELETE FROM collection_items WHERE collection_id = ?1",
					params![&id],
				);
				removed += self.conn.execute("DELETE FROM collections WHERE id = ?1", params![&id])?;
			}
		}
		Ok(removed)
	}

	pub fn search_media_items(&self, query: &str, limit: i32) -> Result<Vec<MediaItem>> {
		let needle = query.trim().to_lowercase();
		let mut stmt = self.conn.prepare(
			"SELECT id, description, product_url, width, height, timestamp,
			        latitude, longitude, filename, mime_type, size,
			        favorite, trashed, media_key, dedup_key, synced_at,
			        quota_charged_bytes, quota_exempt
			 FROM media_items
			 WHERE trashed = 0
			 ORDER BY timestamp DESC",
		)?;

		let raws: Vec<RawMedia> = stmt
			.query_map([], |row| map_media_row(row, 0))?
			.collect::<Result<Vec<_>, _>>()?;

		let mut out = Vec::new();
		for raw in raws {
			let item = self.materialize_media(raw)?;
			let hit = item.description.as_deref().unwrap_or("").to_lowercase().contains(&needle)
				|| item.filename.as_deref().unwrap_or("").to_lowercase().contains(&needle)
				|| item.mime_type.as_deref().unwrap_or("").to_lowercase().contains(&needle)
				|| item.id.to_lowercase().contains(&needle);
			if hit {
				out.push(item);
				if out.len() >= limit.max(0) as usize {
					break;
				}
			}
		}

		Ok(out)
	}

	pub fn query_backup_queue(
		&self,
		limit: i32,
	) -> Result<Vec<(i64, String, String, Option<i64>, Option<i64>, Option<String>, i64, bool)>> {
		let mut stmt = self.conn.prepare(
			"SELECT id, local_path, status, created_at, updated_at, error_message,
			        COALESCE(sort_order, id),
			        CASE WHEN resume_url IS NOT NULL AND resume_url != '' THEN 1 ELSE 0 END
			 FROM backup_queue
			 ORDER BY
			   CASE status
			     WHEN 'uploading' THEN 0
			     WHEN 'pending' THEN 1
			     WHEN 'failed' THEN 2
			     ELSE 3
			   END ASC,
			   COALESCE(sort_order, id) ASC,
			   id ASC
			 LIMIT ?1",
		)?;

		let raws: Vec<(i64, Option<String>, String, Option<i64>, Option<i64>, Option<String>, i64, bool)> = stmt
			.query_map(params![limit], |row| {
				Ok((
					row.get(0)?,
					read_opt_text(row, 1)?,
					row.get(2)?,
					row.get(3)?,
					row.get(4)?,
					read_opt_text(row, 5)?,
					row.get(6)?,
					row.get::<_, i32>(7)? != 0,
				))
			})?
			.collect::<Result<Vec<_>, _>>()?;

		let key = self.key.as_ref();
		let mut items = Vec::with_capacity(raws.len());
		for (id, path, status, created_at, updated_at, error_message, sort_order, has_resume) in raws {
			let path = Self::dec_field(key, "backup_queue", "local_path", &id.to_string(), path)?
				.unwrap_or_default();
			let error_message = Self::dec_field(key, "backup_queue", "error_message", &id.to_string(), error_message)?;
			items.push((id, path, status, created_at, updated_at, error_message, sort_order, has_resume));
		}

		Ok(items)
	}

	pub fn clear_finished_backups(&self) -> Result<usize> {
		let deleted = self.conn.execute(
			"DELETE FROM backup_queue WHERE status != 'pending'",
			[],
		)?;
		Ok(deleted)
	}

	pub fn reset_failed_backups(&self) -> Result<usize> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let updated = self.conn.execute(
			"UPDATE backup_queue SET status = 'pending', error_message = NULL, updated_at = ?1 WHERE status = 'failed'",
			params![now],
		)?;
		Ok(updated)
	}

	pub fn reset_stale_uploads(&self) -> Result<usize> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let updated = self.conn.execute(
			"UPDATE backup_queue SET status = 'pending', updated_at = ?1 WHERE status = 'uploading'",
			params![now],
		)?;
		Ok(updated)
	}

	pub fn remove_backup_item(&self, id: i64) -> Result<()> {
		self.conn.execute("DELETE FROM backup_queue WHERE id = ?1", params![id])?;
		Ok(())
	}

	pub fn remove_backup_items(&mut self, ids: &[i64], allow_uploading: bool) -> Result<usize> {
		let tx = self.conn.transaction()?;
		let mut removed = 0usize;
		{
			let sql = if allow_uploading {
				"DELETE FROM backup_queue WHERE id = ?1"
			} else {
				"DELETE FROM backup_queue WHERE id = ?1 AND status != 'uploading'"
			};
			let mut stmt = tx.prepare(sql)?;
			for &id in ids {
				removed += stmt.execute(params![id])?;
			}
		}
		tx.commit()?;
		Ok(removed)
	}

	pub fn retry_backup_items(&mut self, ids: &[i64]) -> Result<usize> {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs() as i64;
		let tx = self.conn.transaction()?;
		let mut updated = 0usize;
		{
			let mut stmt = tx.prepare(
				"UPDATE backup_queue SET status = 'pending', error_message = NULL, updated_at = ?1 WHERE id = ?2 AND status = 'failed'",
			)?;
			for &id in ids {
				updated += stmt.execute(params![now, id])?;
			}
		}
		tx.commit()?;
		Ok(updated)
	}

	pub fn reorder_backup_items(&mut self, ordered_ids: &[i64]) -> Result<()> {
		let tx = self.conn.transaction()?;
		{
			let mut stmt = tx.prepare("UPDATE backup_queue SET sort_order = ?1 WHERE id = ?2")?;
			for (idx, &id) in ordered_ids.iter().enumerate() {
				stmt.execute(params![(idx as i64) + 1, id])?;
			}
		}
		tx.commit()?;
		Ok(())
	}

	pub fn clear_oauth_tokens(&self) -> Result<()> {
		let _ = self.conn.execute("DELETE FROM oauth_tokens", []);
		let _ = self.conn.execute("DELETE FROM accounts", []);
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use tempfile::TempDir;

	fn sample_item(id: &str, description: Option<&str>, filename: Option<&str>, dedup: Option<&str>, timestamp: i64) -> MediaItem {
		MediaItem {
			id: id.to_string(),
			description: description.map(|s| s.to_string()),
			product_url: Some(format!("https://lh3.googleusercontent.com/{}", id)),
			width: Some(100),
			height: Some(200),
			timestamp,
			latitude: Some(37.5),
			longitude: Some(-122.25),
			filename: filename.map(|s| s.to_string()),
			mime_type: Some("image/jpeg".to_string()),
			size: Some(1000),
			favorite: false,
			trashed: false,
			media_key: Some(format!("key-{}", id)),
			dedup_key: dedup.map(|s| s.to_string()),
			synced_at: Some(timestamp),
			quota_charged_bytes: Some(100),
			quota_exempt: Some(false),
		}
	}

	fn sample_collection(id: &str, name: &str) -> Collection {
		Collection {
			id: id.to_string(),
			name: name.to_string(),
			cover_item_id: None,
			cover_url: None,
			item_count: 0,
			created_at: Some(1),
			updated_at: Some(2),
		}
	}

	#[test]
	fn test_database_creation() {
		let temp_dir = TempDir::new().unwrap();
		let db_path = temp_dir.path().join("test.db");

		let db = Database::new(&db_path).unwrap();

		let mut stmt = db.conn.prepare("SELECT name FROM sqlite_master WHERE type='table'").unwrap();
		let tables: Vec<String> = stmt
			.query_map([], |row| row.get(0))
			.unwrap()
			.collect::<Result<Vec<_>, _>>()
			.unwrap();

		assert!(tables.contains(&"media_items".to_string()));
		assert!(tables.contains(&"collections".to_string()));
		assert!(tables.contains(&"backup_queue".to_string()));
		assert!(tables.contains(&"vault_meta".to_string()));
	}

	#[test]
	fn test_media_encryption_roundtrip() {
		let dir = TempDir::new().unwrap();
		let path = dir.path().join("crypto.db");
		let key = VaultKey::random();
		let db = Database::with_key(&path, Some(key.clone())).unwrap();

		db.upsert_media_item(&sample_item("m1", Some("Sunset beach"), Some("sunset.jpg"), Some("d1"), 500))
			.unwrap();

		let items = db.query_media_items(10, 0).unwrap();
		assert_eq!(items.len(), 1);
		assert_eq!(items[0].description.as_deref(), Some("Sunset beach"));
		assert_eq!(items[0].filename.as_deref(), Some("sunset.jpg"));
		assert_eq!(items[0].product_url.as_deref(), Some("https://lh3.googleusercontent.com/m1"));
		assert!((items[0].latitude.unwrap() - 37.5).abs() < 1e-9);
		assert!((items[0].longitude.unwrap() + 122.25).abs() < 1e-9);
		assert_eq!(items[0].timestamp, 500);

		let raw_conn = Connection::open(&path).unwrap();
		let raw_desc: String = raw_conn
			.query_row("SELECT description FROM media_items WHERE id = 'm1'", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&raw_desc));
		let raw_lat: String = raw_conn
			.query_row("SELECT CAST(latitude AS TEXT) FROM media_items WHERE id = 'm1'", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&raw_lat));

		let blinded = Database::with_key(&path, None).unwrap();
		let blind_items = blinded.query_media_items(10, 0).unwrap();
		assert_eq!(blind_items.len(), 1);
		assert!(crypto::is_encrypted(blind_items[0].description.as_deref().unwrap()));
		assert!(blind_items[0].latitude.is_none());
	}

	#[test]
	fn test_search_decrypts_and_filters() {
		let dir = TempDir::new().unwrap();
		let path = dir.path().join("search.db");
		let key = VaultKey::random();
		let db = Database::with_key(&path, Some(key)).unwrap();

		db.upsert_media_item(&sample_item("m1", Some("Sunset beach"), Some("sunset.jpg"), Some("d1"), 500))
			.unwrap();
		db.upsert_media_item(&sample_item("m2", Some("Mountain hike"), Some("mountain.jpg"), Some("d2"), 400))
			.unwrap();

		let hits = db.search_media_items("sunset", 10).unwrap();
		assert_eq!(hits.len(), 1);
		assert_eq!(hits[0].id, "m1");
		assert_eq!(hits[0].description.as_deref(), Some("Sunset beach"));

		let hits = db.search_media_items("MOUNTAIN", 10).unwrap();
		assert_eq!(hits.len(), 1);
		assert_eq!(hits[0].id, "m2");

		let hits = db.search_media_items("jpeg", 10).unwrap();
		assert_eq!(hits.len(), 2);

		let hits = db.search_media_items("nomatchxyz", 10).unwrap();
		assert!(hits.is_empty());
	}

	#[test]
	fn test_dedup_uses_dedup_key_partition() {
		let dir = TempDir::new().unwrap();
		let path = dir.path().join("dedup.db");
		let db = Database::with_key(&path, None).unwrap();

		db.upsert_media_item(&sample_item("m1", None, Some("a.jpg"), Some("dup"), 100))
			.unwrap();
		db.upsert_media_item(&sample_item("m2", None, Some("b.jpg"), Some("dup"), 100))
			.unwrap();
		db.upsert_media_item(&sample_item("m3", None, Some("c.jpg"), Some("other"), 100))
			.unwrap();

		let (total, _) = db.count_media_items().unwrap();
		assert_eq!(total, 2);
	}

	#[test]
	fn test_collection_encryption_and_cover() {
		let dir = TempDir::new().unwrap();
		let path = dir.path().join("collections.db");
		let key = VaultKey::random();
		let db = Database::with_key(&path, Some(key)).unwrap();

		db.upsert_media_item(&sample_item("m1", Some("Cover pic"), Some("cover.jpg"), Some("d1"), 500))
			.unwrap();
		db.upsert_collection(&sample_collection("c1", "Trips")).unwrap();
		db.add_to_collection("c1", "m1").unwrap();
		db.set_collection_cover("c1", "m1").unwrap();

		let collections = db.query_collections().unwrap();
		assert_eq!(collections.len(), 1);
		assert_eq!(collections[0].name, "Trips");
		assert_eq!(collections[0].cover_url.as_deref(), Some("https://lh3.googleusercontent.com/m1"));

		let items = db.query_collection_items("c1").unwrap();
		assert_eq!(items.len(), 1);
		assert_eq!(items[0].media.description.as_deref(), Some("Cover pic"));

		db.rename_collection("c1", "Trips 2026").unwrap();
		let collections = db.query_collections().unwrap();
		assert_eq!(collections[0].name, "Trips 2026");

		let raw_conn = Connection::open(&path).unwrap();
		let raw_name: String = raw_conn
			.query_row("SELECT name FROM collections WHERE id = 'c1'", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&raw_name));
		let raw_cover: String = raw_conn
			.query_row("SELECT cover_url FROM collections WHERE id = 'c1'", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&raw_cover));
	}

	#[test]
	fn test_backup_queue_encryption() {
		let dir = TempDir::new().unwrap();
		let path = dir.path().join("backup.db");
		let key = VaultKey::random();
		let db = Database::with_key(&path, Some(key)).unwrap();

		db.queue_backup("C:\\Users\\akshay\\Pictures\\a.jpg").unwrap();

		let pending = db.query_pending_backups(10).unwrap();
		assert_eq!(pending.len(), 1);
		assert_eq!(pending[0].1, "C:\\Users\\akshay\\Pictures\\a.jpg");
		let id = pending[0].0;

		db.set_backup_resume_state(id, Some("https://upload.example/resume/xyz"), Some("sha1val"))
			.unwrap();
		let with_resume = db.query_pending_backups_with_resume(10).unwrap();
		assert_eq!(with_resume.len(), 1);
		assert_eq!(with_resume[0].2.as_deref(), Some("https://upload.example/resume/xyz"));
		assert_eq!(with_resume[0].3.as_deref(), Some("sha1val"));

		db.update_backup_status(id, "failed", None, Some("disk full at C:\\Users\\akshay"))
			.unwrap();
		let queue = db.query_backup_queue(10).unwrap();
		assert_eq!(queue.len(), 1);
		assert_eq!(queue[0].1, "C:\\Users\\akshay\\Pictures\\a.jpg");
		assert_eq!(queue[0].2, "failed");
		assert_eq!(queue[0].5.as_deref(), Some("disk full at C:\\Users\\akshay"));

		let raw_conn = Connection::open(&path).unwrap();
		let raw_path: String = raw_conn
			.query_row("SELECT local_path FROM backup_queue WHERE id = 1", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&raw_path));
	}

	#[test]
	fn test_settings_encryption() {
		let dir = TempDir::new().unwrap();
		let path = dir.path().join("settings.db");
		let key = VaultKey::random();
		let db = Database::with_key(&path, Some(key)).unwrap();

		db.set_setting("email", "someone@example.com").unwrap();
		db.set_setting("theme", "dark").unwrap();
		db.set_setting("sync_token_a1", "tok-xyz").unwrap();
		db.set_setting("checkin_digest", "dig-abc").unwrap();

		let raw_conn = Connection::open(&path).unwrap();
		let email_raw: String = raw_conn
			.query_row("SELECT value FROM settings WHERE key = 'email'", [], |r| r.get(0))
			.unwrap();
		assert!(crypto::is_encrypted(&email_raw));
		let theme_raw: String = raw_conn
			.query_row("SELECT value FROM settings WHERE key = 'theme'", [], |r| r.get(0))
			.unwrap();
		assert_eq!(theme_raw, "dark");

		assert_eq!(db.get_setting("email").unwrap().as_deref(), Some("someone@example.com"));
		assert_eq!(db.get_setting("theme").unwrap().as_deref(), Some("dark"));
		assert_eq!(db.get_setting("sync_token_a1").unwrap().as_deref(), Some("tok-xyz"));
		assert_eq!(db.get_setting("checkin_digest").unwrap().as_deref(), Some("dig-abc"));

		let all = db.get_all_settings().unwrap();
		assert_eq!(all.get("email").map(|s| s.as_str()), Some("someone@example.com"));
		assert_eq!(all.get("theme").map(|s| s.as_str()), Some("dark"));
	}
}