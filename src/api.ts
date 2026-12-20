import { invoke } from '@tauri-apps/api/core';
import type {
	AccountInfo,
	AppSettingsInfo,
	BackupQuality,
	BackupQueueItem,
	BootstrapState,
	Collection,
	CollectionItem,
	DeviceIdentity,
	DeviceProfileInfo,
	ExportImportSummary,
	G1EligibilityResult,
	LockMode,
	LockStatusInfo,
	LogEntry,
	MediaItem,
	MediaPageResult,
	SanitizedTaskStatus,
	SessionInfo,
	SyncLibrarySummary,
	ThemeMode,
	UploadBatchSummary,
	UploadProtocol,
} from './types';

export const api = {
	getBootstrapState: () => invoke<BootstrapState>('get_bootstrap_state'),

	getDeviceIdentity: () => invoke<DeviceIdentity>('get_device_identity'),
	getDeviceProfiles: () => invoke<DeviceProfileInfo[]>('get_device_profiles'),
	setDeviceSpoof: (spoof: string) => invoke<DeviceIdentity>('set_device_spoof', { spoof }),

	loadTokens: () => invoke<SessionInfo | null>('load_tokens'),
	listAccounts: (hydrate = false) => invoke<AccountInfo[]>('list_accounts', { hydrate }),
	switchAccount: (accountId: string) => invoke<AccountInfo>('switch_account', { accountId }),
	removeAccount: (accountId: string) =>
		invoke<AccountInfo | null>('remove_account', { accountId }),
	refreshAccountSession: (accountId: string) =>
		invoke<AccountInfo>('refresh_account_session', { accountId }),
	updateAccountPreferences: (params: {
		accountId: string;
		label: string | null;
		backupEnabled: boolean;
		backupQuality: BackupQuality;
	}) =>
		invoke<AccountInfo>('update_account_preferences', {
			accountId: params.accountId,
			label: params.label,
			backupEnabled: params.backupEnabled,
			backupQuality: params.backupQuality,
		}),
	openAccountPortal: (params: {
		x: number;
		y: number;
		width: number;
		height: number;
		isDark: boolean;
		email: string;
		section?: string | null;
	}) =>
		invoke<void>('open_account_portal', {
			x: params.x,
			y: params.y,
			width: params.width,
			height: params.height,
			isDark: params.isDark,
			email: params.email,
			section: params.section ?? null,
		}),
	checkAccountG1Eligibility: (accountId: string) =>
		invoke<G1EligibilityResult>('check_account_g1_eligibility', { accountId }),
	signOut: () => invoke<AccountInfo | null>('sign_out'),

	startEmbeddedLogin: (params: {
		x: number;
		y: number;
		width: number;
		height: number;
		isDark: boolean;
		reauthEmail?: string | null;
	}) =>
		invoke<void>('start_embedded_login', {
			x: params.x,
			y: params.y,
			width: params.width,
			height: params.height,
			isDark: params.isDark,
			reauthEmail: params.reauthEmail ?? null,
		}),
	updateEmbeddedLoginBounds: (params: { x: number; y: number; width: number; height: number }) =>
		invoke<void>('update_embedded_login_bounds', params),
	setEmbeddedLoginVisible: (visible: boolean) =>
		invoke<void>('set_embedded_login_visible', { visible }),
	cancelEmbeddedLogin: () => invoke<void>('cancel_embedded_login'),

	checkG1Eligibility: () => invoke<G1EligibilityResult>('check_g1_eligibility'),

	getMediaItems: (limit = 100, offset = 0) =>
		invoke<MediaItem[]>('get_media_items', { limit, offset }),
	getMediaPage: (limit = 120, offset = 0, favoritesOnly = false) =>
		invoke<MediaPageResult>('get_media_page', { limit, offset, favoritesOnly }),
	syncLibrary: () => invoke<SyncLibrarySummary>('sync_library'),
	toggleFavorite: (itemId: string) => invoke<boolean>('toggle_favorite', { itemId }),
	trashMediaItems: (itemIds: string[]) => invoke<number>('trash_media_items', { itemIds }),
	setItemDateTime: (itemId: string, timestampMs: number, timezoneOffsetMin: number) =>
		invoke<number>('set_item_date_time', { itemId, timestampMs, timezoneOffsetMin }),

	getCollections: () => invoke<Collection[]>('get_collections'),
	getCollectionItems: (collectionId: string) =>
		invoke<CollectionItem[]>('get_collection_items', { collectionId }),
	createCollection: (name: string) => invoke<Collection>('create_collection', { name }),
	addItemsToCollection: (collectionId: string, itemIds: string[]) =>
		invoke<number>('add_items_to_collection', { collectionId, itemIds }),
	setCollectionCover: (collectionId: string, itemId: string) =>
		invoke<void>('set_collection_cover', { collectionId, itemId }),
	renameCollection: (collectionId: string, name: string) =>
		invoke<string>('rename_collection', { collectionId, name }),
	deleteCollections: (collectionIds: string[]) =>
		invoke<number>('delete_collections', { collectionIds }),

	searchMedia: (query: string) => invoke<MediaItem[]>('search_media', { query }),

	getBackupQueue: () => invoke<BackupQueueItem[]>('get_backup_queue'),
	queueBackup: (paths: string[]) => invoke<number>('queue_backup', { paths }),
	pickBackupFiles: () => invoke<string[]>('pick_backup_files'),
	pickBackupFolder: () => invoke<string[]>('pick_backup_folder'),
	removeBackupItem: (id: number) => invoke<void>('remove_backup_item', { id }),
	removeBackupItems: (ids: number[]) => invoke<number>('remove_backup_items', { ids }),
	retryBackupItems: (ids: number[]) => invoke<number>('retry_backup_items', { ids }),
	reorderBackupItems: (orderedIds: number[]) =>
		invoke<void>('reorder_backup_items', { orderedIds }),
	clearFinishedBackups: () => invoke<number>('clear_finished_backups'),
	retryFailedBackups: () => invoke<number>('retry_failed_backups'),
	getBackupRunning: () => invoke<boolean>('get_backup_running'),
	pauseBackup: () => invoke<boolean>('pause_backup'),
	resumeBackup: () => invoke<boolean>('resume_backup'),
	processBackupQueue: () => invoke<UploadBatchSummary>('process_backup_queue'),

	getAppSettings: () => invoke<AppSettingsInfo>('get_app_settings'),
	setUploadConcurrency: (concurrency: number) =>
		invoke<number>('set_upload_concurrency', { concurrency }),
	setUploadProtocol: (protocol: UploadProtocol) =>
		invoke<UploadProtocol>('set_upload_protocol', { protocol }),
	setThemePreference: (theme: ThemeMode, isDark: boolean) =>
		invoke<boolean>('set_theme_preference', { theme, isDark }),
	pickDataDir: () => invoke<AppSettingsInfo | null>('pick_data_dir'),
	exportSettingsAndAccounts: () =>
		invoke<ExportImportSummary | null>('export_settings_and_accounts'),
	importSettingsAndAccounts: (replaceExisting = false) =>
		invoke<ExportImportSummary | null>('import_settings_and_accounts', { replaceExisting }),

	readLogs: () => invoke<LogEntry[]>('read_logs'),
	clearLogs: () => invoke<void>('clear_logs'),

	getLockStatus: () => invoke<LockStatusInfo>('get_lock_status'),
	enableLockscreen: (mode: LockMode, secret: string, timeoutSec: number) =>
		invoke<LockStatusInfo>('enable_lockscreen', { mode, secret, timeoutSec }),
	disableLockscreen: (secret: string) => invoke<LockStatusInfo>('disable_lockscreen', { secret }),
	changeLockSecret: (currentSecret: string, newMode: LockMode, newSecret: string) =>
		invoke<LockStatusInfo>('change_lock_secret', { currentSecret, newMode, newSecret }),
	setLockTimeout: (timeoutSec: number) => invoke<number>('set_lock_timeout', { timeoutSec }),
	lockApp: () => invoke<LockStatusInfo>('lock_app'),
	unlockApp: (secret: string) => invoke<LockStatusInfo>('unlock_app', { secret }),
	getLockscreenTasks: () => invoke<SanitizedTaskStatus[]>('get_lockscreen_tasks'),
	reportUserActivity: () => invoke<void>('report_user_activity'),
	resetVault: () => invoke<LockStatusInfo>('reset_vault'),
};

export function formatTimestamp(ts: number | null | undefined): string {
	if (!ts) return '-';
	const d = new Date(ts * 1000);
	if (Number.isNaN(d.getTime())) return String(ts);
	return d.toLocaleString(undefined, {
		year: 'numeric',
		month: 'short',
		day: 'numeric',
		hour: '2-digit',
		minute: '2-digit',
	});
}

export function formatBytes(bytes: number | null | undefined): string {
	if (bytes == null || bytes < 0) return '-';
	if (bytes >= 1_073_741_824) return `${(bytes / 1_073_741_824).toFixed(2)} GB`;
	if (bytes >= 1_048_576) return `${(bytes / 1_048_576).toFixed(1)} MB`;
	if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
	return `${bytes} B`;
}

export function mediaTitle(item: MediaItem): string {
	return item.description || item.filename || item.id;
}

export function mediaImageSrc(
	url: string | null | undefined,
	sizeSuffix: string
): string | null {
	if (!url) return null;
	let sized = url;
	if (url.includes('.googleusercontent.com/') && !url.includes('=')) {
		sized = `${url}=${sizeSuffix}`;
	}
	if (sized.startsWith('https://') && sized.includes('.googleusercontent.com/')) {
		return `http://gpimg.localhost/?url=${encodeURIComponent(sized)}`;
	}
	return sized;
}

export function mediaVideoSrc(url: string | null | undefined): string | null {
	if (!url) return null;
	const base = url.includes('.googleusercontent.com/') ? url.split('=')[0] : url;
	const videoUrl = base.includes('.googleusercontent.com/') ? `${base}=m18` : base;
	if (videoUrl.startsWith('https://') && videoUrl.includes('.googleusercontent.com/')) {
		return `http://gpimg.localhost/?url=${encodeURIComponent(videoUrl)}`;
	}
	return videoUrl;
}

export function placeholderGradient(seed: string): string {
	let hash = 2166136261;
	for (let i = 0; i < seed.length; i++) {
		hash ^= seed.charCodeAt(i);
		hash = Math.imul(hash, 16777619);
	}
	const hue1 = Math.abs(hash) % 360;
	const hue2 = (hue1 + 38) % 360;
	return `linear-gradient(135deg, hsl(${hue1}, 38%, 28%), hsl(${hue2}, 42%, 20%))`;
}
