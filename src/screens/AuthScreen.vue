<script setup lang="ts">
import { ref, watch, nextTick, onMounted, onBeforeUnmount } from 'vue';
import { api, formatTimestamp } from '../api';
import type {
	AccountInfo,
	BackupQuality,
	DeviceIdentity,
	G1EligibilityResult,
	ResolvedTheme,
	SessionInfo,
} from '../types';
import AppIcon from '../components/AppIcon.vue';

const props = defineProps<{
	device: DeviceIdentity | null;
	tokens: SessionInfo | null;
	accounts: AccountInfo[];
	resolvedTheme: ResolvedTheme;
	openAddTrigger: number;
	completionTrigger: number;
	authError: string | null;
}>();

const emit = defineEmits<{
	clearError: [];
	authError: [error: string];
	switchAccount: [accountId: string];
	removeAccount: [accountId: string];
	refreshAccount: [accountId: string];
	accountUpdated: [];
	notify: [message: string];
}>();

type EmbeddedPanelMode = 'login' | 'portal';

const loginOpen = ref(false);
const panelMode = ref<EmbeddedPanelMode>('login');
const startingWebview = ref(false);
const reauthEmail = ref<string | null>(null);
const portalEmail = ref<string | null>(null);
const portalSection = ref<string | null>(null);
const refreshingId = ref<string | null>(null);
const embedSlot = ref<HTMLElement | null>(null);

const g1ByAccount = ref<Record<string, G1EligibilityResult>>({});
const g1ErrorByAccount = ref<Record<string, string>>({});
const g1CheckingId = ref<string | null>(null);
const brokenAvatars = ref<Record<string, boolean>>({});

const editingPrefsId = ref<string | null>(null);
const prefLabel = ref('');
const prefBackupEnabled = ref(true);
const prefBackupQuality = ref<BackupQuality>('original');
const savingPrefs = ref(false);
const pendingRemoveAccount = ref<AccountInfo | null>(null);

let resizeObserver: ResizeObserver | null = null;
let rafId: number | null = null;

const isExpired = (expiresAt: number | null) => {
	if (!expiresAt) return false;
	return expiresAt * 1000 < Date.now();
};

const syncBounds = () => {
	if (!loginOpen.value || !embedSlot.value) return;
	if (rafId !== null) cancelAnimationFrame(rafId);
	rafId = requestAnimationFrame(() => {
		rafId = null;
		const el = embedSlot.value;
		if (!loginOpen.value || !el) return;
		const rect = el.getBoundingClientRect();
		if (rect.width < 40 || rect.height < 40) return;
		void api
			.updateEmbeddedLoginBounds({
				x: Math.round(rect.left),
				y: Math.round(rect.top),
				width: Math.round(rect.width),
				height: Math.round(rect.height),
			})
			.catch(() => {});
	});
};

const attachSlotObservers = () => {
	detachSlotObservers();
	if (embedSlot.value && typeof ResizeObserver !== 'undefined') {
		resizeObserver = new ResizeObserver(syncBounds);
		resizeObserver.observe(embedSlot.value);
		resizeObserver.observe(document.documentElement);
	}
	window.addEventListener('resize', syncBounds);
	window.addEventListener('scroll', syncBounds, true);
};

const detachSlotObservers = () => {
	if (rafId !== null) {
		cancelAnimationFrame(rafId);
		rafId = null;
	}
	if (resizeObserver) {
		resizeObserver.disconnect();
		resizeObserver = null;
	}
	window.removeEventListener('resize', syncBounds);
	window.removeEventListener('scroll', syncBounds, true);
};

const launchWebviewInSlot = async () => {
	await nextTick();
	const el = embedSlot.value;
	if (!el) return;
	const rect = el.getBoundingClientRect();
	startingWebview.value = true;
	try {
		const bounds = {
			x: Math.round(rect.left),
			y: Math.round(rect.top),
			width: Math.max(280, Math.round(rect.width)),
			height: Math.max(360, Math.round(rect.height)),
			isDark: props.resolvedTheme === 'dark',
		};
		if (panelMode.value === 'portal' && portalEmail.value) {
			await api.openAccountPortal({
				...bounds,
				email: portalEmail.value,
				section: portalSection.value,
			});
		} else {
			await api.startEmbeddedLogin({ ...bounds, reauthEmail: reauthEmail.value });
		}
		attachSlotObservers();
	} catch (e) {
		loginOpen.value = false;
		detachSlotObservers();
		emit('authError', String(e));
	} finally {
		startingWebview.value = false;
	}
};

const openEmbeddedLogin = async (emailForReauth?: string) => {
	emit('clearError');
	panelMode.value = 'login';
	portalEmail.value = null;
	reauthEmail.value = emailForReauth ?? null;
	loginOpen.value = true;
	await launchWebviewInSlot();
};

const openGoogleAccountPortal = async (email: string, section?: string) => {
	emit('clearError');
	panelMode.value = 'portal';
	reauthEmail.value = null;
	portalEmail.value = email;
	portalSection.value = section ?? null;
	loginOpen.value = true;
	await launchWebviewInSlot();
};

const closeEmbeddedPanel = async () => {
	loginOpen.value = false;
	reauthEmail.value = null;
	portalEmail.value = null;
	detachSlotObservers();
	try {
		await api.cancelEmbeddedLogin();
	} catch {}
};

const handleRefreshClick = async (accountId: string) => {
	refreshingId.value = accountId;
	emit('refreshAccount', accountId);
	setTimeout(() => {
		if (refreshingId.value === accountId) {
			refreshingId.value = null;
		}
	}, 1200);
};

const handleCheckAccountG1 = async (accountId: string) => {
	g1CheckingId.value = accountId;
	delete g1ErrorByAccount.value[accountId];
	try {
		const res = await api.checkAccountG1Eligibility(accountId);
		g1ByAccount.value = { ...g1ByAccount.value, [accountId]: res };
	} catch (e) {
		g1ErrorByAccount.value = { ...g1ErrorByAccount.value, [accountId]: String(e) };
	} finally {
		g1CheckingId.value = null;
	}
};

const openPrefsEditor = (acc: AccountInfo) => {
	if (editingPrefsId.value === acc.id) {
		editingPrefsId.value = null;
		return;
	}
	editingPrefsId.value = acc.id;
	prefLabel.value = acc.label ?? '';
	prefBackupEnabled.value = acc.backup_enabled;
	prefBackupQuality.value = acc.backup_quality === 'storage_saver' ? 'storage_saver' : 'original';
};

const saveAccountPrefs = async (acc: AccountInfo) => {
	savingPrefs.value = true;
	try {
		await api.updateAccountPreferences({
			accountId: acc.id,
			label: prefLabel.value.trim() || null,
			backupEnabled: prefBackupEnabled.value,
			backupQuality: prefBackupQuality.value,
		});
		editingPrefsId.value = null;
		emit('accountUpdated');
		emit('notify', `Saved preferences for ${acc.email}`);
	} catch (e) {
		emit('notify', `Failed to save preferences: ${String(e)}`);
	} finally {
		savingPrefs.value = false;
	}
};

watch(
	() => props.completionTrigger,
	() => {
		loginOpen.value = false;
		reauthEmail.value = null;
		portalEmail.value = null;
		detachSlotObservers();
	}
);

watch(
	() => props.openAddTrigger,
	() => {
		void openEmbeddedLogin();
	}
);

watch(
	() => props.resolvedTheme,
	() => {
		if (loginOpen.value) {
			void launchWebviewInSlot();
		}
	}
);

const openRemoveConfirm = (acc: AccountInfo) => {
	pendingRemoveAccount.value = acc;
	if (loginOpen.value) {
		void api.setEmbeddedLoginVisible(false).catch(() => {});
	}
};

const closeRemoveConfirm = () => {
	pendingRemoveAccount.value = null;
	if (loginOpen.value) {
		void api.setEmbeddedLoginVisible(true).catch(() => {});
	}
};

const confirmRemoveAccount = () => {
	const target = pendingRemoveAccount.value;
	if (!target) return;
	pendingRemoveAccount.value = null;
	if (loginOpen.value) {
		void api.setEmbeddedLoginVisible(true).catch(() => {});
	}
	emit('removeAccount', target.id);
};

const openGoogleDevicesForPending = async () => {
	const target = pendingRemoveAccount.value;
	if (!target) return;
	pendingRemoveAccount.value = null;
	await openGoogleAccountPortal(target.email, 'device-activity');
};

const handleKeydown = (e: KeyboardEvent) => {
	if (e.key === 'Escape' && pendingRemoveAccount.value) {
		closeRemoveConfirm();
	}
};

onMounted(() => {
	window.addEventListener('keydown', handleKeydown);
	if (props.openAddTrigger > 0 && !loginOpen.value && props.accounts.length === 0) {
		void openEmbeddedLogin();
	}
});

onBeforeUnmount(() => {
	window.removeEventListener('keydown', handleKeydown);
	detachSlotObservers();
	void api.cancelEmbeddedLogin().catch(() => {});
});

const avatarLetter = (email: string, name?: string | null, label?: string | null) => {
	const src = (label || name || email || '?').trim();
	return (src[0] || '?').toUpperCase();
};
</script>

<template>
	<div class="auth-page">
		<div class="page-header">
			<div>
				<h2 class="page-title">Google Accounts</h2>
				<p class="page-subtitle">
					{{
						accounts.length > 0
							? `${accounts.length} Google ${accounts.length === 1 ? 'account' : 'accounts'} connected. Manage sessions, storage eligibility, and backup preferences.`
							: 'Sign in with Google using the built-in embedded setup flow.'
					}}
				</p>
			</div>

			<div class="header-actions">
				<button v-if="!loginOpen" class="btn btn-primary" @click="openEmbeddedLogin()">
					<AppIcon name="plus" :size="15" />
					{{ accounts.length > 0 ? 'Add Account' : 'Sign in with Google' }}
				</button>
				<button v-else class="btn btn-secondary" @click="closeEmbeddedPanel">
					<AppIcon name="close" :size="15" />
					{{ panelMode === 'portal' ? 'Close Account Portal' : 'Cancel Sign-in' }}
				</button>
			</div>
		</div>

		<div v-if="authError" class="alert alert-error" role="alert" style="margin-bottom: 16px">
			<AppIcon name="alert" :size="16" />
			<span>{{ authError }}</span>
		</div>

		<div v-if="loginOpen" class="card embedded-card">
			<div class="card-header embedded-header">
				<div>
					<div class="card-title">
						{{
							panelMode === 'portal'
								? `Manage Google Account (${portalEmail})`
								: reauthEmail
									? `Re-authenticate ${reauthEmail}`
									: 'Add Google Account (Embedded Setup)'
						}}
					</div>
					<div class="card-desc">
						{{
							panelMode === 'portal'
								? 'Viewing myaccount.google.com directly inside this window.'
								: 'Complete Google sign-in below. Your session is captured automatically once finished.'
						}}
					</div>
				</div>
				<div class="embedded-header-right">
					<span v-if="device && panelMode === 'login'" class="badge badge-accent">
						{{ device.model }} · {{ device.android_id }}
					</span>
					<span class="badge badge-neutral">
						{{ resolvedTheme === 'dark' ? 'Dark UI' : 'Light UI' }}
					</span>
					<button class="btn btn-ghost btn-sm" @click="closeEmbeddedPanel">
						<AppIcon name="close" :size="14" />
						Close
					</button>
				</div>
			</div>

			<div ref="embedSlot" class="embedded-webview-slot">
				<div v-if="startingWebview" class="embedded-loading">
					<span class="spinner" />
					<span>{{
						panelMode === 'portal' ? 'Loading Google Account...' : 'Loading Google sign-in...'
					}}</span>
				</div>
			</div>
		</div>

		<div v-if="accounts.length === 0 && !loginOpen" class="empty-state">
			<div class="empty-state-icon">
				<AppIcon name="users" :size="24" />
			</div>
			<h3>No Google accounts connected</h3>
			<p>
				Add one or more Google accounts using the embedded Android Play Services setup flow directly
				inside this window.
			</p>
			<button class="btn btn-primary" @click="openEmbeddedLogin()">
				<AppIcon name="plus" :size="15" />
				Sign in with Google
			</button>
		</div>

		<div v-if="accounts.length > 0" class="accounts-stack">
			<div
				v-for="acc in accounts"
				:key="acc.id"
				class="card account-card"
				:class="{ 'active-border': acc.is_active }"
			>
				<div class="card-header">
					<div class="account-head-left">
						<div class="account-avatar-lg">
							<img
								v-if="acc.avatar_url && !brokenAvatars[acc.id]"
								:src="acc.avatar_url"
								:alt="acc.email"
								referrerpolicy="no-referrer"
								class="account-avatar-img"
								@error="brokenAvatars[acc.id] = true"
							/>
							<template v-else>{{
								avatarLetter(acc.email, acc.display_name, acc.label)
							}}</template>
						</div>
						<div>
							<div class="account-title-row">
								<span class="card-title">{{ acc.email }}</span>
								<span v-if="acc.label" class="badge badge-neutral">{{ acc.label }}</span>
							</div>
							<div class="card-desc">
								{{ acc.display_name || 'Google Photos Account' }}
							</div>
						</div>
					</div>

					<div class="account-badges">
						<span v-if="acc.is_active" class="badge badge-accent">Active</span>
						<span
							class="badge"
							:class="isExpired(acc.expires_at) ? 'badge-warning' : 'badge-success'"
						>
							{{ isExpired(acc.expires_at) ? 'Token Expired' : 'Connected' }}
						</span>
					</div>
				</div>

				<div class="kv-list">
					<div class="kv-row">
						<span class="kv-label">Account ID</span>
						<span class="kv-value">{{ acc.account_id || 'Pending refresh' }}</span>
					</div>
					<div class="kv-row">
						<span class="kv-label">Token Expiry</span>
						<span class="kv-value">
							{{ acc.expires_at ? formatTimestamp(acc.expires_at) : 'Pending refresh' }}
						</span>
					</div>
					<div class="kv-row">
						<span class="kv-label">Master / Refresh Token</span>
						<span class="kv-value">{{
							acc.has_refresh_token ? 'Stored in local database' : 'None'
						}}</span>
					</div>
					<div class="kv-row">
						<span class="kv-label">Backup</span>
						<span class="kv-value">
							{{
								acc.backup_enabled
									? acc.backup_quality === 'storage_saver'
										? 'Enabled · Storage Saver'
										: 'Enabled · Original Quality'
									: 'Disabled'
							}}
						</span>
					</div>
					<div v-if="g1ByAccount[acc.id]" class="kv-row">
						<span class="kv-label">Storage Quota</span>
						<span
							class="badge"
							:class="g1ByAccount[acc.id].is_unlimited ? 'badge-success' : 'badge-warning'"
						>
							{{ g1ByAccount[acc.id].label }}
						</span>
					</div>
				</div>

				<div v-if="g1ErrorByAccount[acc.id]" class="alert alert-error">
					<AppIcon name="alert" :size="15" />
					<span>Storage check failed: {{ g1ErrorByAccount[acc.id] }}</span>
				</div>

				<div v-if="editingPrefsId === acc.id" class="prefs-box">
					<div class="prefs-grid">
						<div class="form-group" style="margin-bottom: 0">
							<label class="form-label" :for="`lbl-${acc.id}`">Local Label / Nickname</label>
							<input
								:id="`lbl-${acc.id}`"
								v-model="prefLabel"
								type="text"
								class="input"
								placeholder="e.g. Personal, Work, Pixel Backup"
							/>
						</div>
						<div class="form-group" style="margin-bottom: 0">
							<label class="form-label" :for="`qual-${acc.id}`">Backup Quality</label>
							<select :id="`qual-${acc.id}`" v-model="prefBackupQuality" class="select">
								<option value="original">Original Quality</option>
								<option value="storage_saver">Storage Saver</option>
							</select>
						</div>
					</div>
					<div class="prefs-footer">
						<label class="prefs-toggle">
							<input v-model="prefBackupEnabled" type="checkbox" />
							<span>Enable backup for this account</span>
						</label>
						<div class="prefs-actions">
							<button
								type="button"
								class="btn btn-ghost btn-sm"
								@click="editingPrefsId = null"
							>
								Cancel
							</button>
							<button
								type="button"
								class="btn btn-primary btn-sm"
								:disabled="savingPrefs"
								@click="saveAccountPrefs(acc)"
							>
								<span v-if="savingPrefs" class="spinner" />
								Save
							</button>
						</div>
					</div>
				</div>

				<div class="session-actions">
					<button
						v-if="!acc.is_active"
						class="btn btn-primary btn-sm"
						@click="emit('switchAccount', acc.id)"
					>
						<AppIcon name="check" :size="14" />
						Set Active
					</button>
					<button
						class="btn btn-secondary btn-sm"
						:disabled="g1CheckingId === acc.id"
						@click="handleCheckAccountG1(acc.id)"
					>
						<span v-if="g1CheckingId === acc.id" class="spinner" />
						<AppIcon v-else name="shield" :size="14" />
						Check Storage
					</button>
					<button class="btn btn-secondary btn-sm" @click="openPrefsEditor(acc)">
						<AppIcon name="settings" :size="14" />
						Preferences
					</button>
					<button class="btn btn-secondary btn-sm" @click="openGoogleAccountPortal(acc.email)">
						<AppIcon name="account" :size="14" />
						Google Account
					</button>
					<button
						v-if="acc.has_refresh_token"
						class="btn btn-secondary btn-sm"
						:disabled="refreshingId === acc.id"
						@click="handleRefreshClick(acc.id)"
					>
						<span v-if="refreshingId === acc.id" class="spinner" />
						<AppIcon v-else name="refresh" :size="14" />
						Refresh Token
					</button>
					<button class="btn btn-secondary btn-sm" @click="openEmbeddedLogin(acc.email)">
						<AppIcon name="globe" :size="14" />
						Re-authenticate
					</button>
					<button class="btn btn-danger btn-sm" @click="openRemoveConfirm(acc)">
						<AppIcon name="logout" :size="14" />
						Remove
					</button>
				</div>
			</div>
		</div>

		<div v-if="device && !loginOpen" class="card" style="margin-top: 16px">
			<div class="card-header">
				<div>
					<div class="card-title">Device Fingerprint</div>
					<div class="card-desc">Identity headers sent on every backend request</div>
				</div>
				<span class="badge badge-accent">{{ device.model }}</span>
			</div>

			<div class="kv-list">
				<div class="kv-row">
					<span class="kv-label">Device ID</span>
					<span class="kv-value">{{ device.device_id }}</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Android ID</span>
					<span class="kv-value">{{ device.android_id }}</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Build</span>
					<span class="kv-value">
						{{ device.brand }} {{ device.model }} (Android {{ device.os_version }}, SDK
						{{ device.sdk_int }})
					</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">User-Agent</span>
					<span class="kv-value">{{ device.user_agent }}</span>
				</div>
			</div>
		</div>
		<div
			v-if="pendingRemoveAccount"
			class="confirm-overlay"
			role="dialog"
			aria-modal="true"
			aria-labelledby="remove-account-title"
			@click.self="closeRemoveConfirm"
		>
			<div class="confirm-dialog card">
				<div class="confirm-header">
					<div class="confirm-icon">
						<AppIcon name="alert" :size="20" />
					</div>
					<div>
						<h3 id="remove-account-title" class="confirm-title">Remove Google Account?</h3>
						<p class="confirm-subtitle">{{ pendingRemoveAccount.email }}</p>
					</div>
				</div>
				<p class="confirm-body">
					This will remove the account, its stored session tokens, and local backup preferences from
					this app. To also sign out the session on Google's servers, open Google Devices below.
				</p>
				<div class="confirm-actions">
					<button
						type="button"
						class="btn btn-ghost btn-sm"
						@click="openGoogleDevicesForPending"
					>
						<AppIcon name="globe" :size="14" />
						Google Devices
					</button>
					<button type="button" class="btn btn-secondary btn-sm" @click="closeRemoveConfirm">
						Cancel
					</button>
					<button type="button" class="btn btn-danger btn-sm" @click="confirmRemoveAccount">
						<AppIcon name="logout" :size="14" />
						Remove Account
					</button>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.auth-page {
	max-width: 780px;
	margin: 0 auto;
}

.embedded-card {
	margin-bottom: 18px;
	padding: 16px;
}

.embedded-header {
	margin-bottom: 12px;
}

.embedded-header-right {
	display: flex;
	align-items: center;
	gap: 8px;
	flex-wrap: wrap;
}

.embedded-webview-slot {
	width: 100%;
	height: clamp(460px, calc(100vh - 260px), 620px);
	border-radius: var(--radius-md);
	border: 1px solid var(--border-strong);
	background: var(--bg-app);
	display: flex;
	align-items: center;
	justify-content: center;
	overflow: hidden;
}

.embedded-loading {
	display: flex;
	align-items: center;
	gap: 10px;
	color: var(--text-secondary);
	font-size: 13.5px;
}

.accounts-stack {
	display: flex;
	flex-direction: column;
	gap: 14px;
}

.account-card.active-border {
	border-color: var(--accent);
}

.account-head-left {
	display: flex;
	align-items: center;
	gap: 12px;
}

.account-title-row {
	display: flex;
	align-items: center;
	gap: 8px;
	flex-wrap: wrap;
}

.account-avatar-lg {
	width: 38px;
	height: 38px;
	border-radius: 50%;
	background: var(--accent);
	color: #ffffff;
	font-size: 15px;
	font-weight: 700;
	display: flex;
	align-items: center;
	justify-content: center;
	flex-shrink: 0;
	overflow: hidden;
}

.account-avatar-img {
	width: 100%;
	height: 100%;
	object-fit: cover;
	display: block;
}

.account-badges {
	display: flex;
	align-items: center;
	gap: 8px;
	flex-wrap: wrap;
}

.prefs-box {
	margin-top: 14px;
	padding: 14px;
	border-radius: var(--radius-md);
	background: var(--bg-app);
	border: 1px solid var(--border-subtle);
	display: flex;
	flex-direction: column;
	gap: 12px;
}

.prefs-grid {
	display: grid;
	grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
	gap: 12px;
}

.prefs-footer {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
	flex-wrap: wrap;
}

.prefs-toggle {
	display: inline-flex;
	align-items: center;
	gap: 8px;
	font-size: 13px;
	color: var(--text-primary);
	cursor: pointer;
}

.prefs-actions {
	display: flex;
	align-items: center;
	gap: 8px;
}

.session-actions {
	display: flex;
	gap: 8px;
	flex-wrap: wrap;
	margin-top: 16px;
	padding-top: 14px;
	border-top: 1px solid var(--border-subtle);
}

.confirm-overlay {
	position: fixed;
	inset: 0;
	z-index: 1000;
	background: rgba(0, 0, 0, 0.58);
	backdrop-filter: blur(3px);
	display: flex;
	align-items: center;
	justify-content: center;
	padding: 20px;
}

.confirm-dialog {
	width: 100%;
	max-width: 420px;
	padding: 20px;
	border: 1px solid var(--border-strong);
	box-shadow: 0 20px 50px rgba(0, 0, 0, 0.35);
}

.confirm-header {
	display: flex;
	align-items: center;
	gap: 12px;
	margin-bottom: 12px;
}

.confirm-icon {
	width: 38px;
	height: 38px;
	border-radius: 50%;
	background: rgba(239, 68, 68, 0.14);
	color: #ef4444;
	display: flex;
	align-items: center;
	justify-content: center;
	flex-shrink: 0;
}

.confirm-title {
	margin: 0;
	font-size: 16px;
	font-weight: 600;
	color: var(--text-primary);
}

.confirm-subtitle {
	margin: 2px 0 0;
	font-size: 12.5px;
	color: var(--text-secondary);
	word-break: break-all;
}

.confirm-body {
	margin: 0 0 18px;
	font-size: 13.5px;
	line-height: 1.5;
	color: var(--text-secondary);
}

.confirm-actions {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 8px;
}
</style>
