<script setup lang="ts">
import { ref, computed, nextTick, onMounted, onUnmounted } from 'vue';
import { api } from '../api';
import type { LogEntry } from '../types';
import AppIcon from './AppIcon.vue';

const emit = defineEmits<{
	close: [];
}>();

type LevelFilter = 'ALL' | 'INFO' | 'WARN' | 'ERROR';

const STORAGE_KEY = 'gp_re.logPanelWidth';
const DEFAULT_WIDTH = 380;
const MIN_WIDTH = 260;

const clampWidth = (w: number) => {
	const max = Math.max(MIN_WIDTH, Math.min(820, window.innerWidth - 340));
	return Math.min(max, Math.max(MIN_WIDTH, Math.round(w)));
};

const loadSavedWidth = () => {
	try {
		const saved = Number(localStorage.getItem(STORAGE_KEY));
		if (Number.isFinite(saved) && saved >= MIN_WIDTH) return clampWidth(saved);
	} catch {}
	return DEFAULT_WIDTH;
};

const logs = ref<LogEntry[]>([]);
const levelFilter = ref<LevelFilter>('ALL');
const autoScroll = ref(true);
const logContainer = ref<HTMLElement | null>(null);
const loading = ref(false);
const drawerWidth = ref(loadSavedWidth());
const isResizing = ref(false);
const isMaximized = ref(false);

let pollTimer: ReturnType<typeof setInterval> | null = null;
let dragStartX = 0;
let dragStartWidth = DEFAULT_WIDTH;

const onPointerMove = (event: MouseEvent) => {
	if (!isResizing.value) return;
	const delta = dragStartX - event.clientX;
	drawerWidth.value = clampWidth(dragStartWidth + delta);
};

const stopResize = () => {
	if (!isResizing.value) return;
	isResizing.value = false;
	document.body.style.cursor = '';
	window.removeEventListener('mousemove', onPointerMove);
	window.removeEventListener('mouseup', stopResize);
	try {
		localStorage.setItem(STORAGE_KEY, String(drawerWidth.value));
	} catch {}
};

const startResize = (event: MouseEvent) => {
	event.preventDefault();
	isResizing.value = true;
	dragStartX = event.clientX;
	dragStartWidth = drawerWidth.value;
	document.body.style.cursor = 'col-resize';
	window.addEventListener('mousemove', onPointerMove);
	window.addEventListener('mouseup', stopResize);
};

const resetWidth = () => {
	drawerWidth.value = DEFAULT_WIDTH;
	try {
		localStorage.setItem(STORAGE_KEY, String(DEFAULT_WIDTH));
	} catch {}
};

const filteredLogs = computed(() => {
	if (levelFilter.value === 'ALL') return logs.value;
	return logs.value.filter((entry) => entry.level.toUpperCase() === levelFilter.value);
});

const scrollToBottom = async () => {
	await nextTick();
	if (autoScroll.value && logContainer.value) {
		logContainer.value.scrollTop = logContainer.value.scrollHeight;
	}
};

const fetchLogs = async () => {
	try {
		const entries = await api.readLogs();
		const changed = entries.length !== logs.value.length;
		logs.value = entries;
		if (changed) {
			await scrollToBottom();
		}
	} catch (e) {
		console.error('Failed to read logs:', e);
	}
};

const onKeyDown = (event: KeyboardEvent) => {
	if (event.key === 'Escape') {
		emit('close');
	}
};

onMounted(async () => {
	window.addEventListener('keydown', onKeyDown);
	loading.value = true;
	await fetchLogs();
	loading.value = false;
	await scrollToBottom();

	pollTimer = setInterval(fetchLogs, 2000);
});

onUnmounted(() => {
	window.removeEventListener('keydown', onKeyDown);
	stopResize();
	if (pollTimer !== null) {
		clearInterval(pollTimer);
		pollTimer = null;
	}
});

const clearLogs = async () => {
	try {
		await api.clearLogs();
		logs.value = [];
	} catch (e) {
		console.error('Failed to clear logs:', e);
	}
};
</script>

<template>
	<div
		v-if="isMaximized"
		class="log-backdrop"
		@click="emit('close')"
	/>
	<aside
		class="log-drawer"
		:class="{ resizing: isResizing, maximized: isMaximized }"
		:style="isMaximized ? undefined : { width: `${drawerWidth}px` }"
	>
		<div
			v-if="!isMaximized"
			class="resize-handle"
			role="separator"
			aria-orientation="vertical"
			aria-label="Resize log panel"
			title="Drag to resize (double-click to reset)"
			@mousedown="startResize"
			@dblclick="resetWidth"
		/>
		<div class="log-header">
			<div class="log-title-row">
				<AppIcon name="logs" :size="16" />
				<h3>Activity Logs</h3>
				<span class="badge badge-neutral">{{ filteredLogs.length }}</span>
			</div>
			<div class="log-controls">
				<button
					class="btn btn-ghost btn-sm"
					:class="{ active: autoScroll }"
					title="Toggle auto-scroll"
					@click="autoScroll = !autoScroll"
				>
					<AppIcon :name="autoScroll ? 'pause' : 'play'" :size="13" />
					Auto
				</button>
				<button class="btn btn-ghost btn-sm" title="Clear log file" @click="clearLogs">
					<AppIcon name="trash" :size="13" />
				</button>
				<button
					v-if="!isMaximized"
					class="btn btn-ghost btn-sm"
					title="Maximize logs overlay"
					@click="isMaximized = true"
				>
					<AppIcon name="maximize" :size="13" />
				</button>
				<button
					v-else
					class="btn btn-ghost btn-sm"
					title="Restore to sidebar"
					@click="isMaximized = false"
				>
					<AppIcon name="minimize" :size="13" />
				</button>
				<button
					class="btn btn-ghost btn-sm"
					title="Close logs (Esc)"
					@click="emit('close')"
				>
					<AppIcon name="close" :size="14" />
					<template v-if="isMaximized">Close</template>
				</button>
			</div>
		</div>

		<div class="log-filters">
			<button
				v-for="lvl in ['ALL', 'INFO', 'WARN', 'ERROR'] as LevelFilter[]"
				:key="lvl"
				class="filter-chip"
				:class="{ active: levelFilter === lvl }"
				@click="levelFilter = lvl"
			>
				{{ lvl }}
			</button>
		</div>

		<div ref="logContainer" class="log-container">
			<div v-if="loading" class="log-empty">
				<span class="spinner" />
				<span>Loading logs...</span>
			</div>
			<div v-else-if="filteredLogs.length === 0" class="log-empty">
				No log entries{{ levelFilter !== 'ALL' ? ` matching ${levelFilter}` : '' }}.
			</div>
			<div
				v-else
				v-for="(log, i) in filteredLogs"
				:key="i"
				class="log-entry"
				:class="log.level.toLowerCase()"
			>
				<span v-if="log.timestamp" class="log-timestamp">{{ log.timestamp }}</span>
				<span class="log-level">{{ log.level }}</span>
				<span class="log-message">{{ log.message }}</span>
			</div>
		</div>
	</aside>
</template>

<style scoped>
.log-backdrop {
	position: fixed;
	inset: 0;
	z-index: 1190;
	background: rgba(0, 0, 0, 0.55);
	backdrop-filter: blur(2px);
}

.log-drawer {
	position: absolute;
	top: 0;
	right: 0;
	bottom: 0;
	z-index: 40;
	background: var(--bg-surface);
	border-left: 1px solid var(--border-subtle);
	box-shadow: -12px 0 32px rgba(0, 0, 0, 0.34);
	display: flex;
	flex-direction: column;
	min-height: 0;
	max-width: calc(100% - 24px);
}

.log-drawer.maximized {
	position: fixed;
	inset: 16px;
	z-index: 1200;
	width: auto;
	max-width: none;
	border: 1px solid var(--border-strong);
	border-radius: var(--radius-lg);
	box-shadow: 0 24px 64px rgba(0, 0, 0, 0.5);
	overflow: hidden;
}

.resize-handle {
	position: absolute;
	top: 0;
	bottom: 0;
	left: -4px;
	width: 8px;
	cursor: col-resize;
	z-index: 10;
}

.resize-handle::after {
	content: '';
	position: absolute;
	top: 0;
	bottom: 0;
	left: 3px;
	width: 2px;
	background: transparent;
	transition: background 0.15s;
}

.resize-handle:hover::after,
.log-drawer.resizing .resize-handle::after {
	background: var(--accent);
}

.log-header {
	display: flex;
	justify-content: space-between;
	align-items: center;
	padding: 12px 14px;
	border-bottom: 1px solid var(--border-subtle);
	gap: 8px;
}

.log-title-row {
	display: flex;
	align-items: center;
	gap: 8px;
	color: var(--text-primary);
}

.log-title-row h3 {
	font-size: 14px;
	font-weight: 600;
}

.log-controls {
	display: flex;
	align-items: center;
	gap: 4px;
}

.log-filters {
	display: flex;
	gap: 6px;
	padding: 8px 14px;
	border-bottom: 1px solid var(--border-subtle);
	background: var(--bg-app);
}

.filter-chip {
	padding: 3px 9px;
	border-radius: var(--radius-pill);
	border: 1px solid var(--border-subtle);
	background: transparent;
	color: var(--text-secondary);
	font-size: 11px;
	font-weight: 600;
	cursor: pointer;
	transition:
		background 0.15s,
		color 0.15s,
		border-color 0.15s;
}

.filter-chip:hover {
	color: var(--text-primary);
	background: var(--bg-hover);
}

.filter-chip.active {
	background: var(--accent-soft);
	color: var(--accent-text);
	border-color: rgba(76, 141, 246, 0.35);
}

.log-container {
	flex: 1;
	overflow-y: auto;
	padding: 10px 12px;
	font-family: 'Cascadia Code', 'Consolas', 'Courier New', monospace;
	font-size: 11.5px;
	line-height: 1.55;
	user-select: text;
}

.log-empty {
	display: flex;
	align-items: center;
	justify-content: center;
	gap: 8px;
	color: var(--text-muted);
	padding: 32px 16px;
	font-family: inherit;
	font-size: 12.5px;
}

.log-entry {
	display: flex;
	gap: 8px;
	padding: 5px 4px;
	border-bottom: 1px solid var(--border-subtle);
}

.log-timestamp {
	color: var(--text-muted);
	flex-shrink: 0;
}

.log-level {
	min-width: 44px;
	font-weight: 700;
	flex-shrink: 0;
}

.log-entry.info .log-level {
	color: var(--accent-text);
}

.log-entry.warn .log-level {
	color: var(--warning);
}

.log-entry.error .log-level {
	color: var(--danger);
}

.log-message {
	flex: 1;
	color: var(--text-primary);
	word-break: break-word;
}
</style>
