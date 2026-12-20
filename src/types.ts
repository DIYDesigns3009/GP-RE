export type Screen = 'library' | 'album' | 'search' | 'upload' | 'settings' | 'auth';

export type ThemeMode = 'light' | 'dark' | 'system';
export type ResolvedTheme = 'light' | 'dark';

export interface DeviceIdentity {
	device_id: string;
	android_id: string;
	spoof: string;
	brand: string;
	model: string;
	os_version: string;
	sdk_int: number;
	build_fingerprint: string;
	user_agent: string;
}

export interface DeviceProfileInfo {
	spoof: string;
	label: string;
	model: string;
	os_version: string;
	sdk_int: number;
	build_fingerprint: string;
}

export interface SessionInfo {
	email: string | null;
	display_name: string | null;
	avatar_url: string | null;
	expires_at: number | null;
	account_id: string | null;
	has_refresh_token: boolean;
}

export type BackupQuality = 'original' | 'storage_saver';

export interface AccountInfo {
	id: string;
	email: string;
	display_name: string | null;
	avatar_url: string | null;
	account_id: string | null;
	expires_at: number | null;
	has_refresh_token: boolean;
	added_at: number;
	is_active: boolean;
	label: string | null;
	backup_enabled: boolean;
	backup_quality: BackupQuality;
}

export interface BootstrapState {
	device: DeviceIdentity;
	session: SessionInfo | null;
	accounts: AccountInfo[];
	settings: AppSettingsInfo;
	media_items: MediaItem[];
	locked: boolean;
	lock_status: LockStatusInfo;
}

export type LockMode = 'pin' | 'password';

export interface LockStatusInfo {
	enabled: boolean;
	locked: boolean;
	mode: LockMode | null;
	timeout_sec: number;
	lockout_remaining_sec: number;
	failed_attempts: number;
}

export interface SanitizedTaskStatus {
	id: string;
	kind: string;
	title: string;
	status: string;
	progress_pct: number;
	completed_items: number;
	total_items: number;
	speed_bps: number | null;
	eta_sec: number | null;
	message: string | null;
	error_code: string | null;
	updated_at: number;
}

export interface G1EligibilityResult {
	status: 'allowed' | 'restricted' | 'unknown' | string;
	label: string;
	is_unlimited: boolean;
}

export interface MediaItem {
	id: string;
	description: string | null;
	product_url: string | null;
	width: number | null;
	height: number | null;
	timestamp: number;
	latitude: number | null;
	longitude: number | null;
	filename: string | null;
	mime_type: string | null;
	size: number | null;
	favorite: boolean;
	trashed: boolean;
	media_key: string | null;
	dedup_key: string | null;
	synced_at: number | null;
	quota_charged_bytes: number | null;
	quota_exempt: boolean | null;
}

export interface Collection {
	id: string;
	name: string;
	cover_item_id: string | null;
	cover_url?: string | null;
	item_count: number;
	created_at: number | null;
	updated_at: number | null;
}

export interface CollectionItem {
	collection_id: string;
	item_id: string;
	added_at: number | null;
	media: MediaItem;
}

export interface BackupQueueItem {
	id: number;
	local_path: string;
	file_size: number | null;
	status: string;
	created_at: number | null;
	updated_at: number | null;
	error_message: string | null;
	sort_order: number;
	resumable?: boolean;
}

export interface BackupProgressEvent {
	item_id: number;
	status: string;
	stage: string;
	resumable?: boolean;
	item_bytes_sent: number;
	item_total_bytes: number;
	item_bytes_per_sec?: number;
	total_bytes_sent: number;
	total_bytes: number;
	total_bytes_per_sec?: number;
	completed_files: number;
	total_files: number;
	error_message: string | null;
}

export type UploadProtocol = 'http1' | 'http2' | 'http3';

export interface AppSettingsInfo {
	data_dir: string;
	db_path: string;
	upload_concurrency: number;
	upload_protocol: UploadProtocol;
	theme: ThemeMode;
	app_version: string;
}

export interface ExportImportSummary {
	path: string;
	accounts_count: number;
	settings_count: number;
}

export interface UploadBatchSummary {
	uploaded: number;
	failed: number;
	paused: boolean;
	last_error: string | null;
}

export interface SyncLibrarySummary {
	items_synced: number;
	collections_synced: number;
}

export interface MediaPageResult {
	items: MediaItem[];
	total_count: number;
	favorite_count: number;
	has_more: boolean;
}

export interface LogEntry {
	timestamp: string;
	level: string;
	message: string;
}
