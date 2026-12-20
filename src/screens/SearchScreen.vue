<script setup lang="ts">
import { ref, watch } from 'vue';
import { api, formatBytes, formatTimestamp, mediaTitle, placeholderGradient } from '../api';
import type { DeviceIdentity, MediaItem, SessionInfo } from '../types';
import AppIcon from '../components/AppIcon.vue';

defineProps<{
	device: DeviceIdentity | null;
	tokens: SessionInfo | null;
}>();

const emit = defineEmits<{
	notify: [message: string];
}>();

const query = ref('');
const results = ref<MediaItem[]>([]);
const loading = ref(false);
const hasSearched = ref(false);
const error = ref<string | null>(null);

let debounceTimer: ReturnType<typeof setTimeout> | null = null;

const runSearch = async () => {
	const trimmed = query.value.trim();
	if (!trimmed) {
		results.value = [];
		hasSearched.value = false;
		error.value = null;
		return;
	}

	loading.value = true;
	error.value = null;
	try {
		results.value = await api.searchMedia(trimmed);
		hasSearched.value = true;
	} catch (e) {
		error.value = String(e);
	} finally {
		loading.value = false;
	}
};

watch(query, () => {
	if (debounceTimer) clearTimeout(debounceTimer);
	debounceTimer = setTimeout(runSearch, 240);
});

const clearSearch = () => {
	query.value = '';
	results.value = [];
	hasSearched.value = false;
	error.value = null;
};

const handleToggleFavorite = async (item: MediaItem) => {
	try {
		item.favorite = await api.toggleFavorite(item.id);
	} catch (e) {
		emit('notify', `Failed to update favorite: ${String(e)}`);
	}
};
</script>

<template>
	<div class="search-page">
		<div class="page-header">
			<div>
				<h2 class="page-title">Search</h2>
				<p class="page-subtitle">
					Search descriptions, filenames, MIME types, or media IDs in your local cache.
				</p>
			</div>
		</div>

		<form class="search-bar" @submit.prevent="runSearch">
			<div class="search-input-wrap">
				<AppIcon name="search" :size="16" class="search-icon" />
				<input
					v-model="query"
					type="text"
					class="input search-input"
					placeholder="Search photos, filenames, or descriptions..."
					autofocus
				/>
				<button
					v-if="query"
					type="button"
					class="clear-btn"
					title="Clear search"
					@click="clearSearch"
				>
					<AppIcon name="close" :size="14" />
				</button>
			</div>
			<button type="submit" class="btn btn-primary" :disabled="loading || !query.trim()">
				<span v-if="loading" class="spinner" />
				Search
			</button>
		</form>

		<div v-if="error" class="alert alert-error">
			<AppIcon name="alert" :size="16" />
			<span>{{ error }}</span>
		</div>

		<div v-if="!hasSearched && !loading" class="empty-state">
			<div class="empty-state-icon">
				<AppIcon name="search" :size="24" />
			</div>
			<h3>Search your cached library</h3>
			<p>
				Type a keyword, filename (e.g. IMG_0001), or MIME type (e.g. image/jpeg) to filter locally
				stored media items.
			</p>
		</div>

		<div v-else-if="hasSearched && results.length === 0 && !loading" class="empty-state">
			<div class="empty-state-icon">
				<AppIcon name="search" :size="24" />
			</div>
			<h3>No results for "{{ query.trim() }}"</h3>
			<p>Try a different filename, description keyword, or media ID.</p>
			<button class="btn btn-secondary" @click="clearSearch">Clear search</button>
		</div>

		<div v-else-if="results.length > 0">
			<div class="results-meta">
				<span>{{ results.length }} {{ results.length === 1 ? 'result' : 'results' }}</span>
			</div>

			<div class="card results-card">
				<div v-for="item in results" :key="item.id" class="result-row">
					<div class="result-thumb" :style="{ background: placeholderGradient(item.id) }">
						<AppIcon name="photos" :size="16" />
					</div>
					<div class="result-info">
						<div class="result-title">{{ mediaTitle(item) }}</div>
						<div class="result-sub">
							{{ formatTimestamp(item.timestamp) }}
							<span v-if="item.width && item.height"> · {{ item.width }}×{{ item.height }}</span>
							<span v-if="item.mime_type"> · {{ item.mime_type }}</span>
							<span v-if="item.size != null"> · {{ formatBytes(item.size) }}</span>
						</div>
					</div>
					<span class="result-id mono">{{ item.id }}</span>
					<button
						class="btn btn-ghost btn-icon"
						:style="{ color: item.favorite ? 'var(--warning)' : undefined }"
						:title="item.favorite ? 'Remove favorite' : 'Favorite'"
						@click="handleToggleFavorite(item)"
					>
						<AppIcon :name="item.favorite ? 'star-filled' : 'star'" :size="15" />
					</button>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.search-page {
	max-width: 860px;
}

.search-bar {
	display: flex;
	gap: 10px;
	margin-bottom: 20px;
}

.search-input-wrap {
	position: relative;
	flex: 1;
	display: flex;
	align-items: center;
}

.search-icon {
	position: absolute;
	left: 12px;
	color: var(--text-muted);
	pointer-events: none;
}

.search-input {
	padding-left: 36px;
	padding-right: 34px;
}

.clear-btn {
	position: absolute;
	right: 8px;
	width: 24px;
	height: 24px;
	border: none;
	border-radius: 50%;
	background: transparent;
	color: var(--text-muted);
	display: flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
}

.clear-btn:hover {
	background: var(--bg-hover);
	color: var(--text-primary);
}

.results-meta {
	font-size: 12.5px;
	color: var(--text-secondary);
	margin-bottom: 10px;
}

.results-card {
	padding: 6px;
}

.result-row {
	display: flex;
	align-items: center;
	gap: 12px;
	padding: 10px 12px;
	border-radius: var(--radius-sm);
	transition: background 0.12s;
}

.result-row:hover {
	background: var(--bg-hover);
}

.result-thumb {
	width: 40px;
	height: 40px;
	border-radius: var(--radius-sm);
	display: flex;
	align-items: center;
	justify-content: center;
	color: rgba(255, 255, 255, 0.6);
	flex-shrink: 0;
}

.result-info {
	min-width: 0;
	flex: 1;
}

.result-title {
	font-size: 13.5px;
	font-weight: 600;
	color: var(--text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.result-sub {
	font-size: 12px;
	color: var(--text-muted);
	margin-top: 2px;
}

.result-id {
	font-size: 11.5px;
	color: var(--text-muted);
	max-width: 140px;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}
</style>
