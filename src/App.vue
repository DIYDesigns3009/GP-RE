<script setup lang="ts">
import { ref, computed, watch, onMounted, onBeforeUnmount } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { api } from './api';
import type {
	AccountInfo,
	DeviceIdentity,
	LockStatusInfo,
	MediaItem,
	ResolvedTheme,
	Screen,
	SessionInfo,
	ThemeMode,
} from './types';
import AppIcon from './components/AppIcon.vue';
import LogPanel from './components/LogPanel.vue';
import LockScreen from './components/LockScreen.vue';
import AuthScreen from './screens/AuthScreen.vue';
import LibraryScreen from './screens/LibraryScreen.vue';
import AlbumScreen from './screens/AlbumScreen.vue';
import SearchScreen from './screens/SearchScreen.vue';
import UploadScreen from './screens/UploadScreen.vue';
import SettingsScreen from './screens/SettingsScreen.vue';
import { useInactivityLock } from './composables/useInactivityLock';

const THEME_STORAGE_KEY = 'gp_re.theme';

const loadCachedTheme = (): ThemeMode => {
	try {
		const saved = localStorage.getItem(THEME_STORAGE_KEY);
		if (saved === 'light' || saved === 'dark' || saved === 'system') {
			return saved;
		}
	} catch {}
	return 'system';
};

const mediaQuery =
	typeof window !== 'undefined' ? window.matchMedia('(prefers-color-scheme: dark)') : null;

const screen = ref<Screen>('upload');
const device = ref<DeviceIdentity | null>(null);
const tokens = ref<SessionInfo | null>(null);
const accounts = ref<AccountInfo[]>([]);
const initialMediaItems = ref<MediaItem[] | null>(null);
const authError = ref<string | null>(null);
const logPanelOpen = ref(false);
const toastMessage = ref<string | null>(null);
const accountMenuOpen = ref(false);
const accountMenuRef = ref<HTMLElement | null>(null);
const brokenAvatars = ref<Record<string, boolean>>({});

const themeMode = ref<ThemeMode>(loadCachedTheme());
const systemPrefersDark = ref<boolean>(mediaQuery ? mediaQuery.matches : true);

const openAddTrigger = ref(0);
const completionTrigger = ref(0);

const lockStatus = ref<LockStatusInfo | null>(null);
const showLockScreen = ref(false);

const {
	locked: inactivityLocked,
	start: startInactivityTracking,
	applyStatus: applyLockStatus,
} = useInactivityLock();

watch(inactivityLocked, (locked) => {
	showLockScreen.value = locked;
});

let toastTimer: ReturnType<typeof setTimeout> | null = null;
let unlistenLoginDone: UnlistenFn | null = null;
let unlistenLoginError: UnlistenFn | null = null;

const resolvedTheme = computed<ResolvedTheme>(() => {
	if (themeMode.value === 'system') {
		return systemPrefersDark.value ? 'dark' : 'light';
	}
	return themeMode.value;
});

const activeAccount = computed<AccountInfo | null>(() => {
	return accounts.value.find((a) => a.is_active) ?? accounts.value[0] ?? null;
});

const applyDomTheme = (resolved: ResolvedTheme) => {
	document.documentElement.setAttribute('data-theme', resolved);
};

applyDomTheme(resolvedTheme.value);

const syncBackendTheme = async (mode: ThemeMode, resolved: ResolvedTheme) => {
	try {
		localStorage.setItem(THEME_STORAGE_KEY, mode);
	} catch {}
	applyDomTheme(resolved);
	try {
		const effectiveDark = await api.setThemePreference(mode, resolved === 'dark');
		if (mode === 'system' && typeof effectiveDark === 'boolean') {
			systemPrefersDark.value = effectiveDark;
			applyDomTheme(effectiveDark ? 'dark' : 'light');
		}
	} catch {}
};

watch([themeMode, resolvedTheme], ([mode, resolved]) => {
	void syncBackendTheme(mode, resolved);
});

const setTheme = (mode: ThemeMode) => {
	themeMode.value = mode;
};

const showToast = (msg: string) => {
	toastMessage.value = msg;
	if (toastTimer) clearTimeout(toastTimer);
	toastTimer = setTimeout(() => {
		toastMessage.value = null;
	}, 3200);
};

const refreshAuthState = async (hydrate = false) => {
	const [accs, tok] = await Promise.all([api.listAccounts(hydrate), api.loadTokens()]);
	accounts.value = accs;
	tokens.value = tok;
};

const loadInitialState = async () => {
	try {
		const state = await api.getBootstrapState();
		device.value = state.device;
		tokens.value = state.session;
		accounts.value = state.accounts;
		initialMediaItems.value = state.media_items;
		if (
			state.settings.theme === 'light' ||
			state.settings.theme === 'dark' ||
			state.settings.theme === 'system'
		) {
			themeMode.value = state.settings.theme;
		}
		await syncBackendTheme(themeMode.value, resolvedTheme.value);
		screen.value = state.accounts.length > 0 || state.session ? 'upload' : 'auth';

		lockStatus.value = state.lock_status;
		applyLockStatus(state.lock_status);
		showLockScreen.value = state.locked;

		if (!state.locked && state.accounts.some((a) => !a.account_id || !a.expires_at || !a.avatar_url)) {
			void refreshAuthState(true).catch(() => {});
		}
	} catch (e) {
		console.error('Failed to load initial state:', e);
		screen.value = 'auth';
	}
};

const handleUnlocked = async (status: LockStatusInfo) => {
	applyLockStatus(status);
	lockStatus.value = status;
	showLockScreen.value = false;
	try {
		const state = await api.getBootstrapState();
		device.value = state.device;
		tokens.value = state.session;
		accounts.value = state.accounts;
		initialMediaItems.value = state.media_items;
	} catch (e) {
		console.error('Failed to refresh state after unlock:', e);
	}
};

const handleLockStatusChanged = (status: LockStatusInfo) => {
	lockStatus.value = status;
	applyLockStatus(status);
};

const lockNow = async () => {
	try {
		await api.lockApp();
	} catch {
		showLockScreen.value = true;
	}
};

const onSystemThemeChange = (e: MediaQueryListEvent) => {
	if (themeMode.value === 'system') {
		systemPrefersDark.value = e.matches;
	}
};

const onDocumentPointerDown = (e: MouseEvent) => {
	if (!accountMenuOpen.value) return;
	const el = accountMenuRef.value;
	if (el && !el.contains(e.target as Node)) {
		accountMenuOpen.value = false;
	}
};

watch([accountMenuOpen, logPanelOpen, showLockScreen], ([menuOpen, logsOpen, locked]) => {
	void api.setEmbeddedLoginVisible(!menuOpen && !logsOpen && !locked).catch(() => {});
});

onMounted(async () => {
	mediaQuery?.addEventListener('change', onSystemThemeChange);
	document.addEventListener('mousedown', onDocumentPointerDown);

	try {
		unlistenLoginDone = await listen<AccountInfo>('embedded-login-done', async (event) => {
			authError.value = null;
			await refreshAuthState(false);
			completionTrigger.value += 1;
			const email = event.payload?.email || activeAccount.value?.email || 'Google account';
			showToast(`Signed in as ${email}`);
		});
		unlistenLoginError = await listen<string>('embedded-login-error', (event) => {
			authError.value = String(event.payload);
			completionTrigger.value += 1;
		});
	} catch (e) {
		console.error('Event listener setup failed:', e);
	}

	await loadInitialState();
	startInactivityTracking();
});

onBeforeUnmount(() => {
	mediaQuery?.removeEventListener('change', onSystemThemeChange);
	document.removeEventListener('mousedown', onDocumentPointerDown);
	unlistenLoginDone?.();
	unlistenLoginError?.();
});

const toggleAccountMenu = () => {
	accountMenuOpen.value = !accountMenuOpen.value;
};

const handleQuickSwitchAccount = async (accountId: string) => {
	accountMenuOpen.value = false;
	try {
		const switched = await api.switchAccount(accountId);
		await refreshAuthState(false);
		showToast(`Switched to ${switched.email}`);
	} catch (e) {
		showToast(`Failed to switch account: ${String(e)}`);
	}
};

const handleQuickAddAccount = () => {
	accountMenuOpen.value = false;
	authError.value = null;
	screen.value = 'auth';
	openAddTrigger.value += 1;
};

const handleRemoveAccount = async (accountId: string) => {
	try {
		const next = await api.removeAccount(accountId);
		await refreshAuthState(false);
		if (next) {
			showToast(`Active account switched to ${next.email}`);
		} else {
			showToast('Account removed');
		}
	} catch (e) {
		showToast(`Failed to remove account: ${String(e)}`);
	}
};

const handleRefreshAccount = async (accountId: string) => {
	try {
		const refreshed = await api.refreshAccountSession(accountId);
		await refreshAuthState(false);
		showToast(`Refreshed session for ${refreshed.email}`);
	} catch (e) {
		showToast(`Session refresh failed: ${String(e)}`);
	}
};

const handleAccountUpdated = async () => {
	await refreshAuthState(false);
};

const handleDeviceUpdated = (updated: DeviceIdentity) => {
	device.value = updated;
	showToast(`Device spoof set to ${updated.model}`);
};

const handleSettingsImported = async () => {
	await loadInitialState();
	screen.value = 'settings';
};

const avatarLetter = (email?: string | null, name?: string | null) => {
	const src = (name || email || '?').trim();
	return (src[0] || '?').toUpperCase();
};
</script>

<template>
	<div class="app-shell">
		<header class="top-bar">
			<div class="brand">
				<img src="/GP-Re.svg" alt="Google Photos - Rebuild" class="brand-logo" />
				<span class="brand-title">Google Photos</span>
				<span class="brand-badge">Rebuild</span>
			</div>

			<div class="spacer" />

			<div class="topbar-actions">
				<div class="theme-pill" role="group" aria-label="Theme switcher">
					<button
						type="button"
						class="theme-pill-btn"
						:class="{ active: themeMode === 'light' }"
						title="Light theme"
						@click="setTheme('light')"
					>
						<AppIcon name="sun" :size="14" />
					</button>
					<button
						type="button"
						class="theme-pill-btn"
						:class="{ active: themeMode === 'dark' }"
						title="Dark theme"
						@click="setTheme('dark')"
					>
						<AppIcon name="moon" :size="14" />
					</button>
					<button
						type="button"
						class="theme-pill-btn"
						:class="{ active: themeMode === 'system' }"
						title="System theme"
						@click="setTheme('system')"
					>
						<AppIcon name="monitor" :size="14" />
					</button>
				</div>

				<div v-if="activeAccount" ref="accountMenuRef" class="account-switcher">
					<button
						type="button"
						class="account-trigger"
						:aria-expanded="accountMenuOpen"
						title="Switch or add Google account"
						@click="toggleAccountMenu"
					>
						<span class="account-avatar">
							<img
								v-if="activeAccount.avatar_url && !brokenAvatars[activeAccount.id]"
								:src="activeAccount.avatar_url"
								:alt="activeAccount.email"
								referrerpolicy="no-referrer"
								class="account-avatar-img"
								@error="brokenAvatars[activeAccount.id] = true"
							/>
							<template v-else>{{
								avatarLetter(activeAccount.email, activeAccount.display_name)
							}}</template>
						</span>
						<span class="account-email">{{
							activeAccount.label || activeAccount.email
						}}</span>
						<span v-if="accounts.length > 1" class="account-count">{{
							accounts.length
						}}</span>
						<AppIcon name="chevron-down" :size="14" />
					</button>

					<div v-if="accountMenuOpen" class="account-dropdown">
						<div class="dropdown-label">Google Accounts</div>
						<div class="dropdown-accounts">
							<button
								v-for="acc in accounts"
								:key="acc.id"
								type="button"
								class="dropdown-account-item"
								:class="{ active: acc.is_active }"
								@click="handleQuickSwitchAccount(acc.id)"
							>
								<span class="account-avatar sm">
									<img
										v-if="acc.avatar_url && !brokenAvatars[acc.id]"
										:src="acc.avatar_url"
										:alt="acc.email"
										referrerpolicy="no-referrer"
										class="account-avatar-img"
										@error="brokenAvatars[acc.id] = true"
									/>
									<template v-else>{{
										avatarLetter(acc.email, acc.display_name)
									}}</template>
								</span>
								<span class="dropdown-account-meta">
									<span class="dropdown-account-email">{{
										acc.label ? `${acc.label} · ${acc.email}` : acc.email
									}}</span>
									<span v-if="acc.display_name" class="dropdown-account-name">{{
										acc.display_name
									}}</span>
								</span>
								<AppIcon
									v-if="acc.is_active"
									name="check"
									:size="15"
									class="active-check"
								/>
							</button>
						</div>
						<div class="dropdown-divider" />
						<button
							type="button"
							class="dropdown-action"
							@click="handleQuickAddAccount"
						>
							<AppIcon name="plus" :size="14" />
							Add another account
						</button>
						<button
							type="button"
							class="dropdown-action"
							@click="
								accountMenuOpen = false;
								screen = 'auth';
							"
						>
							<AppIcon name="users" :size="14" />
							Manage accounts
						</button>
					</div>
				</div>

				<button v-else class="btn btn-primary btn-sm" @click="handleQuickAddAccount">
					<AppIcon name="plus" :size="14" />
					Sign in
				</button>

				<button
					class="btn btn-ghost btn-sm"
					:class="{ active: logPanelOpen }"
					title="Toggle activity logs"
					@click="logPanelOpen = !logPanelOpen"
				>
					<AppIcon name="logs" :size="15" />
					Logs
				</button>

				<button
					v-if="lockStatus?.enabled"
					class="btn btn-ghost btn-sm"
					title="Lock app now"
					@click="lockNow"
				>
					<AppIcon name="lock" :size="15" />
					Lock
				</button>
			</div>
		</header>

		<nav class="sidebar" aria-label="Primary navigation">
			<div class="nav-section-label">Photos</div>
			<button class="nav-item" :class="{ active: screen === 'upload' }" @click="screen = 'upload'">
				<AppIcon name="upload" />
				Backup
			</button>
			<button
				class="nav-item"
				:class="{ active: screen === 'library' }"
				@click="screen = 'library'"
			>
				<AppIcon name="photos" />
				Library
			</button>
			<button class="nav-item" :class="{ active: screen === 'album' }" @click="screen = 'album'">
				<AppIcon name="albums" />
				Albums
			</button>
			<button class="nav-item" :class="{ active: screen === 'search' }" @click="screen = 'search'">
				<AppIcon name="search" />
				Search
			</button>

			<div class="nav-separator" />

			<div class="nav-section-label">System</div>
			<button
				class="nav-item"
				:class="{ active: screen === 'settings' }"
				@click="screen = 'settings'"
			>
				<AppIcon name="settings" />
				Settings
			</button>
			<button class="nav-item" :class="{ active: screen === 'auth' }" @click="screen = 'auth'">
				<AppIcon name="users" />
				<span>Accounts</span>
				<span v-if="accounts.length > 0" class="nav-count">{{ accounts.length }}</span>
			</button>

			<div v-if="device" class="sidebar-footer">
				<div class="device-mini">
					<div class="device-mini-label">Emulated Device</div>
					<div class="device-mini-value">{{ device.model }} ({{ device.spoof }})</div>
				</div>
			</div>
		</nav>

		<div class="workspace-body">
			<main class="content">
				<AuthScreen
					v-if="screen === 'auth'"
					:device="device"
					:tokens="tokens"
					:accounts="accounts"
					:resolved-theme="resolvedTheme"
					:open-add-trigger="openAddTrigger"
					:completion-trigger="completionTrigger"
					:auth-error="authError"
					@clear-error="authError = null"
					@auth-error="(err) => (authError = err)"
					@switch-account="handleQuickSwitchAccount"
					@remove-account="handleRemoveAccount"
					@refresh-account="handleRefreshAccount"
					@account-updated="handleAccountUpdated"
					@notify="showToast"
				/>
				<LibraryScreen
					v-else-if="screen === 'library'"
					:device="device"
					:tokens="tokens"
					:initial-items="initialMediaItems"
					@navigate="(s) => (screen = s)"
					@notify="showToast"
				/>
				<AlbumScreen
					v-else-if="screen === 'album'"
					:device="device"
					:tokens="tokens"
					@notify="showToast"
				/>
				<SearchScreen
					v-else-if="screen === 'search'"
					:device="device"
					:tokens="tokens"
					@notify="showToast"
				/>
				<UploadScreen
					v-else-if="screen === 'upload'"
					:device="device"
					:tokens="tokens"
					@notify="showToast"
				/>
				<SettingsScreen
					v-else-if="screen === 'settings'"
					:device="device"
					:tokens="tokens"
					:theme-mode="themeMode"
					@change-theme="setTheme"
					@device-updated="handleDeviceUpdated"
					@imported="handleSettingsImported"
					@lock-status-changed="handleLockStatusChanged"
					@navigate="(s) => (screen = s)"
					@notify="showToast"
				/>
			</main>

			<LogPanel v-if="logPanelOpen" @close="logPanelOpen = false" />
		</div>

		<Transition name="toast">
			<div v-if="toastMessage" class="toast-banner" role="status">
				<AppIcon name="check" :size="15" />
				<span>{{ toastMessage }}</span>
			</div>
		</Transition>

		<LockScreen
			v-if="showLockScreen"
			:is-dark="resolvedTheme === 'dark'"
			@unlocked="handleUnlocked"
		/>
	</div>
</template>

<style scoped>
.theme-pill {
	display: inline-flex;
	align-items: center;
	padding: 3px;
	gap: 2px;
	border-radius: var(--radius-pill);
	background: var(--bg-app);
	border: 1px solid var(--border-subtle);
}

.theme-pill-btn {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	width: 28px;
	height: 26px;
	border: none;
	border-radius: var(--radius-pill);
	background: transparent;
	color: var(--text-secondary);
	cursor: pointer;
	transition:
		background 0.15s,
		color 0.15s;
}

.theme-pill-btn:hover {
	color: var(--text-primary);
}

.theme-pill-btn.active {
	background: var(--bg-surface);
	color: var(--accent-text);
	box-shadow: var(--shadow-sm);
}

[data-theme='dark'] .theme-pill-btn.active {
	background: var(--bg-elevated);
}

.account-switcher {
	position: relative;
}

.account-trigger {
	display: inline-flex;
	align-items: center;
	gap: 8px;
	padding: 4px 10px 4px 5px;
	border-radius: var(--radius-pill);
	border: 1px solid var(--border-strong);
	background: var(--bg-elevated);
	color: var(--text-primary);
	font-size: 12.5px;
	font-weight: 500;
	font-family: inherit;
	cursor: pointer;
	transition:
		background 0.15s,
		border-color 0.15s;
}

.account-trigger:hover {
	background: var(--bg-hover);
}

.account-avatar {
	width: 24px;
	height: 24px;
	border-radius: 50%;
	background: var(--accent);
	color: #ffffff;
	font-size: 12px;
	font-weight: 700;
	display: inline-flex;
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

.account-avatar.sm {
	width: 26px;
	height: 26px;
	font-size: 12px;
}

.account-email {
	max-width: 190px;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.account-count {
	font-size: 11px;
	font-weight: 600;
	padding: 1px 6px;
	border-radius: var(--radius-pill);
	background: var(--accent-soft);
	color: var(--accent-text);
}

.account-dropdown {
	position: absolute;
	top: calc(100% + 8px);
	right: 0;
	width: 290px;
	background: var(--bg-surface);
	border: 1px solid var(--border-strong);
	border-radius: var(--radius-lg);
	box-shadow: var(--shadow-md);
	padding: 8px;
	z-index: 300;
}

.dropdown-label {
	font-size: 11px;
	font-weight: 600;
	text-transform: uppercase;
	letter-spacing: 0.05em;
	color: var(--text-muted);
	padding: 6px 10px 4px;
}

.dropdown-accounts {
	display: flex;
	flex-direction: column;
	gap: 2px;
	max-height: 240px;
	overflow-y: auto;
}

.dropdown-account-item {
	display: flex;
	align-items: center;
	gap: 10px;
	width: 100%;
	padding: 8px 10px;
	border: none;
	border-radius: var(--radius-md);
	background: transparent;
	color: var(--text-primary);
	font-family: inherit;
	text-align: left;
	cursor: pointer;
	transition: background 0.14s;
}

.dropdown-account-item:hover {
	background: var(--bg-hover);
}

.dropdown-account-item.active {
	background: var(--accent-soft);
}

.dropdown-account-meta {
	display: flex;
	flex-direction: column;
	min-width: 0;
	flex: 1;
}

.dropdown-account-email {
	font-size: 13px;
	font-weight: 600;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.dropdown-account-name {
	font-size: 11.5px;
	color: var(--text-secondary);
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.active-check {
	color: var(--accent-text);
	flex-shrink: 0;
}

.dropdown-divider {
	height: 1px;
	background: var(--border-subtle);
	margin: 6px 4px;
}

.dropdown-action {
	display: flex;
	align-items: center;
	gap: 9px;
	width: 100%;
	padding: 8px 10px;
	border: none;
	border-radius: var(--radius-md);
	background: transparent;
	color: var(--text-secondary);
	font-size: 13px;
	font-weight: 500;
	font-family: inherit;
	text-align: left;
	cursor: pointer;
	transition:
		background 0.14s,
		color 0.14s;
}

.dropdown-action:hover {
	background: var(--bg-hover);
	color: var(--text-primary);
}

.nav-count {
	margin-left: auto;
	font-size: 11px;
	font-weight: 600;
	padding: 1px 7px;
	border-radius: var(--radius-pill);
	background: var(--bg-elevated);
	color: var(--text-secondary);
}

.workspace-body {
	position: relative;
}

.toast-banner {
	position: fixed;
	bottom: 20px;
	left: 50%;
	transform: translateX(-50%);
	display: inline-flex;
	align-items: center;
	gap: 8px;
	padding: 10px 16px;
	border-radius: var(--radius-pill);
	background: var(--bg-elevated);
	border: 1px solid var(--border-strong);
	color: var(--text-primary);
	font-size: 13px;
	font-weight: 500;
	box-shadow: var(--shadow-md);
	z-index: 200;
}

.toast-enter-active,
.toast-leave-active {
	transition:
		opacity 0.2s ease,
		transform 0.2s ease;
}

.toast-enter-from,
.toast-leave-to {
	opacity: 0;
	transform: translate(-50%, 10px);
}
</style>
