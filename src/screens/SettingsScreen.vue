<script setup lang="ts">
import { ref, onMounted } from 'vue';
import { api } from '../api';
import type {
	AppSettingsInfo,
	DeviceIdentity,
	DeviceProfileInfo,
	G1EligibilityResult,
	LockStatusInfo,
	Screen,
	SessionInfo,
	ThemeMode,
	UploadProtocol,
} from '../types';
import AppIcon from '../components/AppIcon.vue';
import LockSetupModal from '../components/LockSetupModal.vue';

const props = defineProps<{
	device: DeviceIdentity | null;
	tokens: SessionInfo | null;
	themeMode: ThemeMode;
}>();

const emit = defineEmits<{
	changeTheme: [mode: ThemeMode];
	deviceUpdated: [device: DeviceIdentity];
	imported: [];
	lockStatusChanged: [status: LockStatusInfo];
	navigate: [screen: Screen];
	notify: [message: string];
}>();

const profiles = ref<DeviceProfileInfo[]>([]);
const settings = ref<AppSettingsInfo | null>(null);
const selectedSpoof = ref(props.device?.spoof || 'marlin');
const savingSpoof = ref(false);

const g1Result = ref<G1EligibilityResult | null>(null);
const g1Checking = ref(false);
const g1Error = ref<string | null>(null);

const exporting = ref(false);
const importing = ref(false);
const replaceOnImport = ref(false);

const lockStatus = ref<LockStatusInfo | null>(null);
const lockModalMode = ref<'enable' | 'disable' | 'change' | null>(null);
const lockCustomTimeout = ref(false);

const LOCK_TIMEOUT_PRESETS = [
	{ sec: 30, label: '30s' },
	{ sec: 60, label: '1 min' },
	{ sec: 120, label: '2 min' },
	{ sec: 300, label: '5 min' },
	{ sec: 600, label: '10 min' },
	{ sec: 900, label: '15 min' },
	{ sec: 1800, label: '30 min' },
];

const fmtTimeout = (sec: number): string => {
	if (sec < 60) return `${sec} seconds`;
	if (sec % 60 === 0) return `${sec / 60} minute${sec === 60 ? '' : 's'}`;
	return `${Math.floor(sec / 60)}m ${sec % 60}s`;
};

const loadSettings = async () => {
	try {
		const [profs, info, lock] = await Promise.all([
			api.getDeviceProfiles(),
			api.getAppSettings(),
			api.getLockStatus(),
		]);
		profiles.value = profs;
		settings.value = info;
		lockStatus.value = lock;
		if (props.device?.spoof) {
			selectedSpoof.value = props.device.spoof;
		}
	} catch (e) {
		emit('notify', `Failed to load settings: ${String(e)}`);
	}
};

onMounted(loadSettings);

const handleSpoofChange = async () => {
	savingSpoof.value = true;
	try {
		const updated = await api.setDeviceSpoof(selectedSpoof.value);
		emit('deviceUpdated', updated);
	} catch (e) {
		emit('notify', `Failed to change spoof: ${String(e)}`);
	} finally {
		savingSpoof.value = false;
	}
};

const handleCheckG1 = async () => {
	g1Checking.value = true;
	g1Error.value = null;
	try {
		g1Result.value = await api.checkG1Eligibility();
	} catch (e) {
		g1Error.value = String(e);
	} finally {
		g1Checking.value = false;
	}
};

const handleConcurrencyChange = async (event: Event) => {
	if (!settings.value) return;
	const raw = Number((event.target as HTMLSelectElement).value);
	if (!Number.isFinite(raw)) return;
	try {
		const saved = await api.setUploadConcurrency(raw);
		settings.value.upload_concurrency = saved;
		emit('notify', `Concurrent uploads set to ${saved}`);
	} catch (e) {
		emit('notify', `Failed to update concurrency: ${String(e)}`);
	}
};

const handleProtocolChange = async (event: Event) => {
	if (!settings.value) return;
	const raw = (event.target as HTMLSelectElement).value as UploadProtocol;
	try {
		const saved = await api.setUploadProtocol(raw);
		settings.value.upload_protocol = saved;
		const label =
			saved === 'http3' ? 'HTTP/3 (QUIC)' : saved === 'http1' ? 'HTTP/1.1' : 'HTTP/2';
		emit('notify', `Upload protocol set to ${label}`);
	} catch (e) {
		emit('notify', `Failed to update upload protocol: ${String(e)}`);
	}
};

const handlePickDataDir = async () => {
	try {
		const updated = await api.pickDataDir();
		if (updated) {
			settings.value = updated;
			emit('notify', 'Data directory updated');
		}
	} catch (e) {
		emit('notify', `Failed to change data directory: ${String(e)}`);
	}
};

const handleExport = async () => {
	exporting.value = true;
	try {
		const summary = await api.exportSettingsAndAccounts();
		if (summary) {
			emit(
				'notify',
				`Exported ${summary.accounts_count} account(s) and ${summary.settings_count} setting(s)`
			);
		}
	} catch (e) {
		emit('notify', `Export failed: ${String(e)}`);
	} finally {
		exporting.value = false;
	}
};

const handleImport = async () => {
	importing.value = true;
	try {
		const summary = await api.importSettingsAndAccounts(replaceOnImport.value);
		if (summary) {
			await loadSettings();
			emit('imported');
			emit(
				'notify',
				`Imported ${summary.accounts_count} account(s) and ${summary.settings_count} setting(s)`
			);
		}
	} catch (e) {
		emit('notify', `Import failed: ${String(e)}`);
	} finally {
		importing.value = false;
	}
};

const openLockModal = (mode: 'enable' | 'disable' | 'change') => {
	lockModalMode.value = mode;
};

const onLockSetupDone = (status: LockStatusInfo) => {
	lockStatus.value = status;
	lockModalMode.value = null;
	lockCustomTimeout.value = false;
	emit('lockStatusChanged', status);
	emit('notify', status.enabled ? 'Lockscreen enabled' : 'Lockscreen disabled');
};

const selectTimeoutPreset = async (sec: number) => {
	lockCustomTimeout.value = false;
	try {
		const saved = await api.setLockTimeout(sec);
		if (lockStatus.value) {
			lockStatus.value.timeout_sec = saved;
			emit('lockStatusChanged', { ...lockStatus.value, timeout_sec: saved });
		}
	} catch (e) {
		emit('notify', `Failed to set timeout: ${String(e)}`);
	}
};

const onCustomTimeoutChange = (event: Event) => {
	const raw = Math.round(Number((event.target as HTMLInputElement).value));
	if (!Number.isFinite(raw)) return;
	void selectTimeoutPreset(Math.min(3600, Math.max(30, raw)));
};

const lockNow = async () => {
	try {
		await api.lockApp();
	} catch (e) {
		emit('notify', `Failed to lock: ${String(e)}`);
	}
};
</script>

<template>
	<div class="settings-page">
		<div class="page-header">
			<div>
				<h2 class="page-title">Settings</h2>
				<p class="page-subtitle">
					Configure theme, backups, device spoofing, and export or import your accounts.
				</p>
			</div>
		</div>

		<div class="card">
			<div class="card-header">
				<div>
					<div class="card-title">Appearance</div>
					<div class="card-desc">
						Choose Light, Dark, or follow your Windows system theme. Also applies to the embedded
						Google sign-in screen.
					</div>
				</div>
				<div class="segmented" role="radiogroup" aria-label="Theme">
					<button
						type="button"
						class="segmented-btn"
						:class="{ active: themeMode === 'light' }"
						@click="emit('changeTheme', 'light')"
					>
						<AppIcon name="sun" :size="14" />
						Light
					</button>
					<button
						type="button"
						class="segmented-btn"
						:class="{ active: themeMode === 'dark' }"
						@click="emit('changeTheme', 'dark')"
					>
						<AppIcon name="moon" :size="14" />
						Dark
					</button>
					<button
						type="button"
						class="segmented-btn"
						:class="{ active: themeMode === 'system' }"
						@click="emit('changeTheme', 'system')"
					>
						<AppIcon name="monitor" :size="14" />
						System
					</button>
				</div>
			</div>
		</div>

		<div class="card">
			<div class="card-header">
				<div>
					<div class="card-title">Security &amp; Lockscreen</div>
					<div class="card-desc">
						Post-quantum encryption at rest: accounts, session tokens, media metadata, and device
						identity are sealed behind a PIN- or password-derived vault key.
					</div>
				</div>
				<div class="lock-head-actions">
					<span class="crypto-pill">ML-KEM-1024 + Argon2id + XChaCha20-Poly1305</span>
					<button
						v-if="lockStatus?.enabled"
						class="btn btn-secondary btn-sm"
						title="Lock the app immediately"
						@click="lockNow"
					>
						<AppIcon name="lock" :size="14" />
						Lock Now
					</button>
				</div>
			</div>

			<label class="toggle-row">
				<div>
					<div class="toggle-title">Lockscreen</div>
					<div class="muted-text">
						{{
							lockStatus?.enabled
								? `Active - ${lockStatus.mode === 'pin' ? 'PIN' : 'password'} protection with inactivity auto-lock.`
								: 'Encrypt the vault and lock the app after inactivity.'
						}}
					</div>
				</div>
				<button
					type="button"
					role="switch"
					:aria-checked="!!lockStatus?.enabled"
					class="switch"
					:class="{ on: lockStatus?.enabled }"
					@click="openLockModal(lockStatus?.enabled ? 'disable' : 'enable')"
				>
					<span class="switch-thumb" />
				</button>
			</label>

			<template v-if="lockStatus?.enabled">
				<div class="lock-sub-row">
					<div>
						<div class="toggle-title">Auto-lock timeout</div>
						<div class="muted-text">
							Locks after {{ fmtTimeout(lockStatus.timeout_sec) }} of inactivity.
						</div>
					</div>
				</div>
				<div class="lock-presets">
					<button
						v-for="preset in LOCK_TIMEOUT_PRESETS"
						:key="preset.sec"
						class="preset-chip"
						:class="{ active: !lockCustomTimeout && lockStatus.timeout_sec === preset.sec }"
						@click="selectTimeoutPreset(preset.sec)"
					>
						{{ preset.label }}
					</button>
					<button
						class="preset-chip"
						:class="{ active: lockCustomTimeout }"
						@click="lockCustomTimeout = true"
					>
						Custom
					</button>
				</div>
				<div v-if="lockCustomTimeout" class="lock-custom-row">
					<input
						class="select"
						type="number"
						min="30"
						max="3600"
						step="1"
						style="width: 110px"
						:value="lockStatus.timeout_sec"
						@change="onCustomTimeoutChange"
					/>
					<span class="muted-text">seconds (30–3600)</span>
				</div>

				<div class="toggle-row lock-secret-row">
					<div>
						<div class="toggle-title">Vault secret</div>
						<div class="muted-text">
							{{ lockStatus.mode === 'pin' ? '6-digit PIN' : 'Password' }} protects the wrapped data
							key.
						</div>
					</div>
					<button class="btn btn-secondary btn-sm" @click="openLockModal('change')">
						<AppIcon name="key" :size="14" />
						Change {{ lockStatus.mode === 'pin' ? 'PIN' : 'Password' }}
					</button>
				</div>
			</template>
		</div>

		<div class="card">
			<div class="card-header">
				<div>
					<div class="card-title">Export &amp; Import Settings and Accounts</div>
					<div class="card-desc">
						Back up or restore all connected Google accounts, session tokens, device identity, and
						preferences as a single JSON file.
					</div>
				</div>
				<div class="backup-btn-group">
					<button class="btn btn-secondary btn-sm" :disabled="exporting" @click="handleExport">
						<span v-if="exporting" class="spinner" />
						<AppIcon v-else name="download" :size="14" />
						Export...
					</button>
					<button class="btn btn-primary btn-sm" :disabled="importing" @click="handleImport">
						<span v-if="importing" class="spinner" />
						<AppIcon v-else name="upload" :size="14" />
						Import...
					</button>
				</div>
			</div>

			<label class="toggle-row">
				<div>
					<div class="toggle-title">Replace existing accounts &amp; settings on import</div>
					<div class="muted-text">
						When off, imported accounts are merged with existing accounts by email.
					</div>
				</div>
				<button
					type="button"
					role="switch"
					:aria-checked="replaceOnImport"
					class="switch"
					:class="{ on: replaceOnImport }"
					@click="replaceOnImport = !replaceOnImport"
				>
					<span class="switch-thumb" />
				</button>
			</label>
		</div>

		<div class="card">
			<div class="card-header">
				<div>
					<div class="card-title">Device Spoof Profile</div>
					<div class="card-desc">
						Emulated handset reported on backend requests. Device ID and Android ID stay stable
						across switches.
					</div>
				</div>
				<span v-if="device" class="badge badge-accent">{{ device.spoof }}</span>
			</div>

			<div class="spoof-row">
				<select
					v-model="selectedSpoof"
					class="select spoof-select"
					:disabled="savingSpoof"
					@change="handleSpoofChange"
				>
					<option v-for="p in profiles" :key="p.spoof" :value="p.spoof">
						{{ p.label }} - {{ p.spoof }} (Android {{ p.os_version }}, SDK {{ p.sdk_int }})
					</option>
				</select>
			</div>
		</div>

		<div class="card">
			<div class="card-header">
				<div>
					<div class="card-title">Account Storage Quota</div>
					<div class="card-desc">
						Live Google account storage usage fetched from <span class="mono">PhotosReadStorageQuota</span>.
					</div>
				</div>
				<button
					class="btn btn-secondary btn-sm"
					:disabled="g1Checking || !tokens"
					@click="handleCheckG1"
				>
					<span v-if="g1Checking" class="spinner" />
					<AppIcon v-else name="shield" :size="14" />
					{{ g1Checking ? 'Checking...' : 'Check Storage' }}
				</button>
			</div>

			<div v-if="g1Result" class="eligibility-status">
				<span class="badge" :class="g1Result.is_unlimited ? 'badge-success' : 'badge-warning'">
					{{ g1Result.label }}
				</span>
				<span class="muted-text">
					{{
						g1Result.is_unlimited
							? 'Account reports unlimited Google Photos storage.'
							: 'Per-item quota exemption is shown in Library item details after upload.'
					}}
				</span>
			</div>
			<div v-else-if="!tokens" class="muted-text">
				Sign in first to query account storage quota.
				<button
					class="btn btn-ghost btn-sm"
					style="margin-left: 6px"
					@click="emit('navigate', 'auth')"
				>
					Go to Accounts
				</button>
			</div>
			<div v-else class="muted-text">Not checked yet in this session.</div>

			<div v-if="g1Error" class="alert alert-error">
				<AppIcon name="alert" :size="16" />
				<span>Storage check failed: {{ g1Error }}</span>
			</div>
		</div>

		<div class="card">
			<div class="card-header">
				<div>
					<div class="card-title">Backup Preferences</div>
					<div class="card-desc">Persisted in the local SQLite settings table.</div>
				</div>
			</div>

			<div v-if="settings" class="toggle-row">
				<div>
					<div class="toggle-title">Upload protocol</div>
					<div class="muted-text">
						Choose HTTP/3 (QUIC, matches Google Photos Cronet with automatic HTTP/2 fallback),
						HTTP/2, or HTTP/1.1.
					</div>
				</div>
				<select
					class="select"
					style="width: auto; min-width: 190px"
					:value="settings.upload_protocol"
					@change="handleProtocolChange"
				>
					<option value="http3">HTTP/3 (QUIC + fallback)</option>
					<option value="http2">HTTP/2</option>
					<option value="http1">HTTP/1.1</option>
				</select>
			</div>

			<div v-if="settings" class="toggle-row">
				<div>
					<div class="toggle-title">Concurrent uploads</div>
					<div class="muted-text">
						Parallel upload workers (overlaps hashing, transfer, and commit to saturate high-speed
						links).
					</div>
				</div>
				<select
					class="select"
					style="width: auto; min-width: 96px"
					:value="settings.upload_concurrency"
					@change="handleConcurrencyChange"
				>
					<option v-for="n in [1, 2, 3, 4, 5, 6, 8]" :key="n" :value="n">
						{{ n }} {{ n === 1 ? 'worker' : 'workers' }}
					</option>
				</select>
			</div>
		</div>

		<div class="card">
			<div class="card-header">
				<div>
					<div class="card-title">Data Storage Location</div>
					<div class="card-desc">
						Folder holding <span class="mono">GP-Re.db</span> and logs. Persisted to
						<span class="mono">GP-Re.config.json</span>.
					</div>
				</div>
				<button class="btn btn-secondary btn-sm" @click="handlePickDataDir">
					<AppIcon name="folder" :size="14" />
					Change Folder...
				</button>
			</div>

			<div v-if="settings" class="kv-list">
				<div class="kv-row">
					<span class="kv-label">Data Directory</span>
					<span class="kv-value">{{ settings.data_dir }}</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Database Path</span>
					<span class="kv-value">{{ settings.db_path }}</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">gRPC-Web Client</span>
					<span class="kv-value">
						{{
							tokens ? 'Ready (photosdata-pa.googleapis.com)' : 'Not initialized (sign in first)'
						}}
					</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">App Version</span>
					<span class="kv-value">v{{ settings.app_version }}</span>
				</div>
			</div>
		</div>

		<div v-if="device" class="card">
			<div class="card-header">
				<div>
					<div class="card-title">Device Fingerprint</div>
					<div class="card-desc">Exact headers sent with every gRPC-Web request</div>
				</div>
			</div>

			<div class="kv-list">
				<div class="kv-row">
					<span class="kv-label">Device ID (X-Device-Id)</span>
					<span class="kv-value">{{ device.device_id }}</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Android ID</span>
					<span class="kv-value">{{ device.android_id }}</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Build Fingerprint</span>
					<span class="kv-value">{{ device.build_fingerprint }}</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Model</span>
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

		<LockSetupModal
			v-if="lockModalMode"
			:mode="lockModalMode"
			:current-mode="lockStatus?.mode ?? null"
			:current-timeout-sec="lockStatus?.timeout_sec ?? 120"
			@close="lockModalMode = null"
			@done="onLockSetupDone"
		/>
	</div>
</template>

<style scoped>
.settings-page {
	max-width: 780px;
}

.backup-btn-group {
	display: flex;
	align-items: center;
	gap: 8px;
	flex-shrink: 0;
}

.spoof-row {
	display: flex;
	align-items: center;
	gap: 12px;
}

.spoof-select {
	max-width: 480px;
}

.eligibility-status {
	display: flex;
	align-items: center;
	gap: 12px;
	flex-wrap: wrap;
}

.toggle-row {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 16px;
	cursor: pointer;
}

.toggle-title {
	font-size: 13.5px;
	font-weight: 500;
	color: var(--text-primary);
}

.switch {
	width: 42px;
	height: 24px;
	border-radius: 999px;
	border: 1px solid var(--border-strong);
	background: var(--bg-app);
	padding: 2px;
	cursor: pointer;
	position: relative;
	transition:
		background 0.18s,
		border-color 0.18s;
	flex-shrink: 0;
}

.switch.on {
	background: var(--accent);
	border-color: var(--accent);
}

.switch-thumb {
	display: block;
	width: 18px;
	height: 18px;
	border-radius: 50%;
	background: #ffffff;
	transition: transform 0.18s;
}

.switch.on .switch-thumb {
	transform: translateX(18px);
}

.lock-head-actions {
	display: flex;
	align-items: center;
	gap: 10px;
	flex-wrap: wrap;
	justify-content: flex-end;
	flex-shrink: 0;
}

.crypto-pill {
	font-size: 10px;
	font-weight: 650;
	letter-spacing: 0.06em;
	text-transform: uppercase;
	padding: 4px 10px;
	border-radius: var(--radius-pill);
	border: 1px solid var(--border-strong);
	background: var(--bg-elevated);
	color: var(--text-secondary);
	white-space: nowrap;
}

.lock-sub-row {
	margin-top: 16px;
	padding-top: 14px;
	border-top: 1px solid var(--border-subtle);
}

.lock-presets {
	display: flex;
	flex-wrap: wrap;
	gap: 7px;
	margin-top: 10px;
}

.preset-chip {
	padding: 6px 12px;
	border-radius: var(--radius-pill);
	border: 1px solid var(--border-strong);
	background: var(--bg-app);
	color: var(--text-secondary);
	font-size: 12px;
	font-weight: 550;
	font-family: inherit;
	cursor: pointer;
	transition:
		background 0.15s,
		border-color 0.15s,
		color 0.15s;
}

.preset-chip:hover {
	background: var(--bg-hover);
	color: var(--text-primary);
}

.preset-chip.active {
	background: var(--accent-soft);
	border-color: var(--accent);
	color: var(--accent-text);
}

.lock-custom-row {
	display: flex;
	align-items: center;
	gap: 10px;
	margin-top: 10px;
}

.lock-secret-row {
	margin-top: 16px;
	padding-top: 14px;
	border-top: 1px solid var(--border-subtle);
}
</style>
