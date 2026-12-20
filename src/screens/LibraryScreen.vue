<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted } from 'vue';
import {
	api,
	formatBytes,
	formatTimestamp,
	mediaImageSrc,
	mediaTitle,
	mediaVideoSrc,
	placeholderGradient,
} from '../api';
import type { Collection, DeviceIdentity, MediaItem, Screen, SessionInfo } from '../types';
import AppIcon from '../components/AppIcon.vue';
import MediaViewerModal from '../components/MediaViewerModal.vue';

const PAGE_SIZE = 120;

const props = defineProps<{
	device: DeviceIdentity | null;
	tokens: SessionInfo | null;
	initialItems?: MediaItem[] | null;
}>();

const emit = defineEmits<{
	navigate: [screen: Screen];
	notify: [message: string];
}>();

const items = ref<MediaItem[]>(props.initialItems ? [...props.initialItems] : []);
const totalCount = ref(items.value.length);
const favoriteCount = ref(items.value.filter((i) => i.favorite).length);
const hasMore = ref(false);
const loading = ref(false);
const loadingMore = ref(false);
const error = ref<string | null>(null);
const filterMode = ref<'all' | 'favorites'>('all');
const viewMode = ref<'grid' | 'list'>(
	localStorage.getItem('gp-re-library-view') === 'list' ? 'list' : 'grid'
);
const setViewMode = (mode: 'grid' | 'list') => {
	viewMode.value = mode;
	localStorage.setItem('gp-re-library-view', mode);
};
const selectedItem = ref<MediaItem | null>(null);
const selectedIds = ref<Set<string>>(new Set());
const anchorId = ref<string | null>(null);
const albumModalMode = ref<'create' | 'add' | null>(null);
const albumTargetIds = ref<string[]>([]);
const availableAlbums = ref<Collection[]>([]);
const albumsLoading = ref(false);
const albumSubmitting = ref(false);
const newAlbumName = ref('');
const albumBrokenCovers = ref<Record<string, boolean>>({});
const brokenImages = ref<Record<string, boolean>>({});
const brokenVideos = ref<Record<string, boolean>>({});
const hoveredVideoId = ref<string | null>(null);
const readyVideoId = ref<string | null>(null);
const sentinelRef = ref<HTMLElement | null>(null);

let observer: IntersectionObserver | null = null;
let hoverTimer: ReturnType<typeof setTimeout> | null = null;
let loadGeneration = 0;

const filteredItems = computed(() => items.value);

const selectedItemIndex = computed(() => {
	if (!selectedItem.value) return -1;
	return filteredItems.value.findIndex((i) => i.id === selectedItem.value?.id);
});

const navigateSelectedItem = (delta: number) => {
	const idx = selectedItemIndex.value;
	if (idx === -1) return;
	const nextIdx = idx + delta;
	if (nextIdx < 0 || nextIdx >= filteredItems.value.length) return;
	selectedItem.value = filteredItems.value[nextIdx];
	if (delta > 0 && nextIdx >= filteredItems.value.length - 5 && hasMore.value) {
		void loadMore();
	}
};

const handleDateUpdated = (itemId: string, timestamp: number) => {
	if (selectedItem.value?.id === itemId) {
		selectedItem.value.timestamp = timestamp;
	}
	const inList = items.value.find((i) => i.id === itemId);
	if (inList) {
		inList.timestamp = timestamp;
	}
};

const syncSelection = () => {
	if (selectedItem.value) {
		const updated = items.value.find((i) => i.id === selectedItem.value?.id) ?? null;
		selectedItem.value = updated;
	}
	if (selectedIds.value.size > 0) {
		const valid = new Set(items.value.map((i) => i.id));
		const next = new Set<string>();
		for (const id of selectedIds.value) {
			if (valid.has(id)) next.add(id);
		}
		if (next.size !== selectedIds.value.size) {
			selectedIds.value = next;
		}
		if (anchorId.value && !valid.has(anchorId.value)) {
			anchorId.value = null;
		}
	}
};

const clearSelection = () => {
	selectedIds.value = new Set();
	anchorId.value = null;
};

const selectAllLoaded = () => {
	if (filteredItems.value.length === 0) return;
	selectedIds.value = new Set(filteredItems.value.map((i) => i.id));
	anchorId.value = filteredItems.value[0].id;
};

const applyRangeSelection = (targetId: string, additive: boolean) => {
	const list = filteredItems.value;
	const targetIdx = list.findIndex((i) => i.id === targetId);
	if (targetIdx === -1) return;
	const anchorIdx = anchorId.value ? list.findIndex((i) => i.id === anchorId.value) : -1;
	const next = additive ? new Set(selectedIds.value) : new Set<string>();
	if (anchorIdx === -1) {
		next.add(targetId);
		anchorId.value = targetId;
	} else {
		const start = Math.min(anchorIdx, targetIdx);
		const end = Math.max(anchorIdx, targetIdx);
		for (let i = start; i <= end; i++) {
			next.add(list[i].id);
		}
	}
	selectedIds.value = next;
};

const toggleSingleSelection = (id: string) => {
	const next = new Set(selectedIds.value);
	if (next.has(id)) {
		next.delete(id);
	} else {
		next.add(id);
	}
	selectedIds.value = next;
	anchorId.value = id;
};

const handleCardClick = (item: MediaItem, event: MouseEvent) => {
	const ctrl = event.ctrlKey || event.metaKey;
	const shift = event.shiftKey;
	if (shift) {
		window.getSelection()?.removeAllRanges();
		applyRangeSelection(item.id, ctrl);
		return;
	}
	if (ctrl) {
		toggleSingleSelection(item.id);
		return;
	}
	selectedItem.value = item;
};

const handleCardSelectToggle = (item: MediaItem, event: MouseEvent) => {
	event.stopPropagation();
	const ctrl = event.ctrlKey || event.metaKey;
	const shift = event.shiftKey;
	if (shift) {
		window.getSelection()?.removeAllRanges();
		applyRangeSelection(item.id, ctrl || selectedIds.value.size > 0);
		return;
	}
	toggleSingleSelection(item.id);
};

const handleKeyDown = (event: KeyboardEvent) => {
	const target = event.target as HTMLElement | null;
	const isInput =
		target?.tagName === 'INPUT' ||
		target?.tagName === 'TEXTAREA' ||
		target?.isContentEditable === true;

	if (event.key === 'Escape') {
		if (albumModalMode.value) {
			closeAlbumModal();
			return;
		}
		if (selectedIds.value.size > 0) {
			clearSelection();
		}
		return;
	}

	if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a' && !isInput) {
		if (!albumModalMode.value && !selectedItem.value && filteredItems.value.length > 0) {
			event.preventDefault();
			selectAllLoaded();
		}
	}
};

const openCreateAlbumModal = (ids: string[]) => {
	if (ids.length === 0) return;
	albumTargetIds.value = [...ids];
	newAlbumName.value = '';
	albumModalMode.value = 'create';
};

const openAddToAlbumModal = async (ids: string[]) => {
	if (ids.length === 0) return;
	albumTargetIds.value = [...ids];
	albumModalMode.value = 'add';
	albumsLoading.value = true;
	albumBrokenCovers.value = {};
	try {
		availableAlbums.value = await api.getCollections();
	} catch (e) {
		emit('notify', `Failed to load albums: ${String(e)}`);
	} finally {
		albumsLoading.value = false;
	}
};

const closeAlbumModal = () => {
	if (albumSubmitting.value) return;
	albumModalMode.value = null;
	albumTargetIds.value = [];
	newAlbumName.value = '';
};

const handleCreateAlbumWithItems = async () => {
	const name = newAlbumName.value.trim();
	const ids = albumTargetIds.value;
	if (!name || ids.length === 0 || albumSubmitting.value) return;
	albumSubmitting.value = true;
	try {
		const created = await api.createCollection(name);
		const added = await api.addItemsToCollection(created.id, ids);
		emit(
			'notify',
			`Created album "${created.name}" with ${added} ${added === 1 ? 'item' : 'items'}`
		);
		clearSelection();
		albumModalMode.value = null;
		albumTargetIds.value = [];
		newAlbumName.value = '';
	} catch (e) {
		emit('notify', `Failed to create album: ${String(e)}`);
	} finally {
		albumSubmitting.value = false;
	}
};

const handleAddItemsToExistingAlbum = async (album: Collection) => {
	const ids = albumTargetIds.value;
	if (ids.length === 0 || albumSubmitting.value) return;
	albumSubmitting.value = true;
	try {
		const added = await api.addItemsToCollection(album.id, ids);
		emit('notify', `Added ${added} ${added === 1 ? 'item' : 'items'} to "${album.name}"`);
		clearSelection();
		albumModalMode.value = null;
		albumTargetIds.value = [];
	} catch (e) {
		emit('notify', `Failed to add to album: ${String(e)}`);
	} finally {
		albumSubmitting.value = false;
	}
};

const handleTrashSelected = async () => {
	const ids = Array.from(selectedIds.value);
	if (ids.length === 0) return;
	try {
		await api.trashMediaItems(ids);
		const removedSet = new Set(ids);
		const removedFavs = items.value.filter((i) => removedSet.has(i.id) && i.favorite).length;
		items.value = items.value.filter((i) => !removedSet.has(i.id));
		totalCount.value = Math.max(0, totalCount.value - ids.length);
		favoriteCount.value = Math.max(0, favoriteCount.value - removedFavs);
		if (selectedItem.value && removedSet.has(selectedItem.value.id)) {
			selectedItem.value = null;
		}
		clearSelection();
		emit('notify', `Moved ${ids.length} ${ids.length === 1 ? 'item' : 'items'} to trash`);
	} catch (e) {
		emit('notify', `Failed to trash items: ${String(e)}`);
	}
};

const loadFirstPage = async (syncFromCloud = false) => {
	const gen = ++loadGeneration;
	loading.value = true;
	loadingMore.value = false;
	error.value = null;
	try {
		if (syncFromCloud && props.tokens) {
			const res = await api.syncLibrary();
			if (gen !== loadGeneration) return;
			const page = await api.getMediaPage(PAGE_SIZE, 0, filterMode.value === 'favorites');
			if (gen !== loadGeneration) return;
			items.value = page.items;
			totalCount.value = page.total_count;
			favoriteCount.value = page.favorite_count;
			hasMore.value = page.has_more;
			syncSelection();
			emit(
				'notify',
				`Synced ${res.items_synced} item${res.items_synced === 1 ? '' : 's'} and ${res.collections_synced} album${res.collections_synced === 1 ? '' : 's'}`
			);
			return;
		}
		const page = await api.getMediaPage(PAGE_SIZE, 0, filterMode.value === 'favorites');
		if (gen !== loadGeneration) return;
		items.value = page.items;
		totalCount.value = page.total_count;
		favoriteCount.value = page.favorite_count;
		hasMore.value = page.has_more;
		syncSelection();
	} catch (e) {
		if (gen !== loadGeneration) return;
		error.value = String(e);
		if (syncFromCloud && props.tokens) {
			emit('notify', `Cloud sync failed: ${String(e)}`);
		}
	} finally {
		if (gen === loadGeneration) {
			loading.value = false;
		}
	}
};

const loadMore = async () => {
	if (loading.value || loadingMore.value || !hasMore.value) return;
	const gen = loadGeneration;
	loadingMore.value = true;
	try {
		const page = await api.getMediaPage(
			PAGE_SIZE,
			items.value.length,
			filterMode.value === 'favorites'
		);
		if (gen !== loadGeneration) return;
		if (page.items.length > 0) {
			const existing = new Set(items.value.map((i) => i.id));
			const appended = page.items.filter((i) => !existing.has(i.id));
			if (appended.length > 0) {
				items.value = [...items.value, ...appended];
			}
		}
		totalCount.value = page.total_count;
		favoriteCount.value = page.favorite_count;
		hasMore.value = page.has_more && page.items.length > 0;
	} catch (e) {
		if (gen === loadGeneration) {
			emit('notify', `Failed to load more items: ${String(e)}`);
		}
	} finally {
		if (gen === loadGeneration) {
			loadingMore.value = false;
		}
	}
};

const setupObserver = () => {
	observer?.disconnect();
	observer = null;
	if (!sentinelRef.value) return;
	observer = new IntersectionObserver(
		(entries) => {
			if (entries.some((e) => e.isIntersecting)) {
				void loadMore();
			}
		},
		{ rootMargin: '600px 0px' }
	);
	observer.observe(sentinelRef.value);
};

watch(sentinelRef, () => {
	setupObserver();
});

watch(filterMode, () => {
	clearSelection();
	void loadFirstPage(false);
});

watch(
	() => props.initialItems,
	(next) => {
		if (next && items.value.length === 0) {
			items.value = [...next];
		}
	}
);

onMounted(() => {
	window.addEventListener('keydown', handleKeyDown);
	setupObserver();
	void loadFirstPage(false);
});

onUnmounted(() => {
	window.removeEventListener('keydown', handleKeyDown);
	if (hoverTimer) {
		clearTimeout(hoverTimer);
		hoverTimer = null;
	}
	observer?.disconnect();
	observer = null;
});

const isVideoItem = (item: MediaItem): boolean => {
	if (item.mime_type?.toLowerCase().startsWith('video/')) return true;
	const name = (item.filename || '').toLowerCase();
	return /\.(mp4|mov|mkv|webm|avi|m4v|3gp|mts|m2ts|mpg|mpeg|wmv)$/.test(name);
};

const isExtremeAspect = (item: MediaItem): boolean => {
	if (!item.width || !item.height || item.width <= 0 || item.height <= 0) return false;
	const ratio = item.width / item.height;
	return ratio > 2.4 || ratio < 1 / 2.4;
};

const handleCardMouseEnter = (item: MediaItem) => {
	if (hoverTimer) {
		clearTimeout(hoverTimer);
		hoverTimer = null;
	}
	if (!isVideoItem(item) || !item.product_url || brokenVideos.value[item.id]) return;
	hoverTimer = setTimeout(() => {
		hoveredVideoId.value = item.id;
		readyVideoId.value = null;
		hoverTimer = null;
	}, 220);
};

const handleCardMouseLeave = (item: MediaItem) => {
	if (hoverTimer) {
		clearTimeout(hoverTimer);
		hoverTimer = null;
	}
	if (hoveredVideoId.value === item.id) {
		hoveredVideoId.value = null;
		readyVideoId.value = null;
	}
};

const handleToggleFavorite = async (item: MediaItem, event?: Event) => {
	event?.stopPropagation();
	try {
		const next = await api.toggleFavorite(item.id);
		if (item.favorite !== next) {
			favoriteCount.value = Math.max(0, favoriteCount.value + (next ? 1 : -1));
		}
		item.favorite = next;
		if (selectedItem.value?.id === item.id) {
			selectedItem.value.favorite = next;
		}
		if (filterMode.value === 'favorites' && !next) {
			items.value = items.value.filter((i) => i.id !== item.id);
		}
	} catch (e) {
		emit('notify', `Failed to update favorite: ${String(e)}`);
	}
};

const handleTrash = async (item: MediaItem) => {
	try {
		await api.trashMediaItems([item.id]);
		items.value = items.value.filter((i) => i.id !== item.id);
		totalCount.value = Math.max(0, totalCount.value - 1);
		if (item.favorite) {
			favoriteCount.value = Math.max(0, favoriteCount.value - 1);
		}
		if (selectedItem.value?.id === item.id) {
			selectedItem.value = null;
		}
		emit('notify', 'Moved item to trash');
	} catch (e) {
		emit('notify', `Failed to trash item: ${String(e)}`);
	}
};
</script>

<template>
	<div class="library-page">
		<div class="library-sticky-header" :class="{ 'selection-active': selectedIds.size > 0 }">
			<div v-if="selectedIds.size > 0" class="page-header library-header-row selection-header-row">
				<div class="selection-bar-left">
					<button
						class="btn btn-ghost btn-icon btn-sm"
						title="Clear selection (Esc)"
						@click="clearSelection"
					>
						<AppIcon name="close" :size="16" />
					</button>
					<div>
						<div class="selection-count">
							{{ selectedIds.size }} {{ selectedIds.size === 1 ? 'item' : 'items' }} selected
						</div>
						<div class="selection-hint">
							<button
								v-if="selectedIds.size < filteredItems.length"
								class="selection-link"
								@click="selectAllLoaded"
							>
								Select all loaded ({{ filteredItems.length }})
							</button>
							<span v-else>All {{ filteredItems.length }} loaded items selected</span>
						</div>
					</div>
				</div>

				<div class="selection-bar-actions">
					<button
						class="btn btn-primary btn-sm"
						@click="openCreateAlbumModal(Array.from(selectedIds))"
					>
						<AppIcon name="plus" :size="14" />
						Create Album
					</button>
					<button
						class="btn btn-secondary btn-sm"
						@click="openAddToAlbumModal(Array.from(selectedIds))"
					>
						<AppIcon name="albums" :size="14" />
						Add to Album
					</button>
					<button class="btn btn-danger btn-sm" @click="handleTrashSelected">
						<AppIcon name="trash" :size="14" />
						Trash
					</button>
				</div>
			</div>

			<div v-else class="page-header library-header-row">
				<div>
					<h2 class="page-title">Library</h2>
					<p class="page-subtitle">
						{{ totalCount.toLocaleString() }} {{ totalCount === 1 ? 'item' : 'items' }} cached locally
						<span v-if="tokens"> · {{ tokens.email || 'Signed in' }}</span>
						<span v-else> · Not signed in</span>
					</p>
				</div>

				<div class="header-actions">
					<div class="segmented">
						<button
							class="segmented-btn"
							:class="{ active: filterMode === 'all' }"
							@click="filterMode = 'all'"
						>
							All ({{ totalCount.toLocaleString() }})
						</button>
						<button
							class="segmented-btn"
							:class="{ active: filterMode === 'favorites' }"
							@click="filterMode = 'favorites'"
						>
							Favorites ({{ favoriteCount.toLocaleString() }})
						</button>
					</div>

					<div class="segmented">
						<button
							class="segmented-btn view-toggle-btn"
							:class="{ active: viewMode === 'grid' }"
							title="Grid view"
							@click="setViewMode('grid')"
						>
							<AppIcon name="grid" :size="15" />
						</button>
						<button
							class="segmented-btn view-toggle-btn"
							:class="{ active: viewMode === 'list' }"
							title="List view"
							@click="setViewMode('list')"
						>
							<AppIcon name="list" :size="15" />
						</button>
					</div>

					<button class="btn btn-primary" :disabled="loading" @click="loadFirstPage(true)">
						<span v-if="loading" class="spinner" />
						<AppIcon v-else name="refresh" :size="15" />
						{{ loading ? (tokens ? 'Syncing...' : 'Refreshing...') : 'Refresh' }}
					</button>
				</div>
			</div>
		</div>

		<div v-if="error" class="alert alert-error">
			<AppIcon name="alert" :size="16" />
			<span>{{ error }}</span>
		</div>

		<div v-if="loading && items.length === 0" class="empty-state">
			<span class="spinner" />
			<p style="margin-top: 12px; margin-bottom: 0">Loading your media library...</p>
		</div>

		<div v-else-if="filteredItems.length === 0" class="empty-state">
			<div class="empty-state-icon">
				<AppIcon :name="filterMode === 'favorites' ? 'star' : 'photos'" :size="24" />
			</div>
			<h3>{{ filterMode === 'favorites' ? 'No favorites yet' : 'Your library is empty' }}</h3>
			<p>
				{{
					filterMode === 'favorites'
						? 'Star any photo or video to pin it to your Favorites.'
						: 'Sign in to sync your Google Photos library, or queue local files from the Upload screen.'
				}}
			</p>
			<div class="empty-actions">
				<button
					v-if="filterMode === 'favorites'"
					class="btn btn-secondary"
					@click="filterMode = 'all'"
				>
					Show all items
				</button>
				<template v-else>
					<button v-if="!tokens" class="btn btn-primary" @click="emit('navigate', 'auth')">
						Sign in with Google
					</button>
					<button class="btn btn-secondary" @click="emit('navigate', 'upload')">
						<AppIcon name="upload" :size="15" />
						Go to Upload
					</button>
				</template>
			</div>
		</div>

		<template v-else>
			<div v-if="viewMode === 'grid'" class="media-grid" :class="{ 'has-selection': selectedIds.size > 0 }">
				<article
					v-for="item in filteredItems"
					:key="item.id"
					class="media-card"
					:class="{ selected: selectedIds.has(item.id) }"
					@click="handleCardClick(item, $event)"
					@mouseenter="handleCardMouseEnter(item)"
					@mouseleave="handleCardMouseLeave(item)"
				>
					<div class="media-thumb" :style="{ background: placeholderGradient(item.id) }">
						<img
							v-if="item.product_url && !brokenImages[item.id]"
							:src="
								mediaImageSrc(
									item.product_url,
									isExtremeAspect(item) ? 'w420-h320' : 'w420-h320-c'
								) || undefined
							"
							:class="{ 'fit-contain': isExtremeAspect(item) }"
							:alt="mediaTitle(item)"
							referrerpolicy="no-referrer"
							loading="lazy"
							@error="brokenImages[item.id] = true"
						/>
						<div v-else class="thumb-placeholder">
							<AppIcon :name="isVideoItem(item) ? 'video' : 'photos'" :size="28" />
						</div>

						<video
							v-if="
								hoveredVideoId === item.id &&
								isVideoItem(item) &&
								item.product_url &&
								!brokenVideos[item.id]
							"
							class="media-preview-video"
							:class="{ ready: readyVideoId === item.id }"
							:src="mediaVideoSrc(item.product_url) || undefined"
							autoplay
							muted
							loop
							playsinline
							preload="metadata"
							@canplay="readyVideoId = item.id"
							@error="brokenVideos[item.id] = true"
						/>

						<button
							class="select-btn"
							:class="{ active: selectedIds.has(item.id) }"
							:title="
								selectedIds.has(item.id)
									? 'Deselect (Ctrl+Click / Shift+Click)'
									: 'Select (Ctrl+Click / Shift+Click)'
							"
							@click="handleCardSelectToggle(item, $event)"
						>
							<AppIcon v-if="selectedIds.has(item.id)" name="check" :size="14" />
						</button>

						<button
							class="fav-btn"
							:class="{ active: item.favorite }"
							:title="item.favorite ? 'Remove from favorites' : 'Add to favorites'"
							@click="handleToggleFavorite(item, $event)"
						>
							<AppIcon :name="item.favorite ? 'star-filled' : 'star'" :size="15" />
						</button>
					</div>

					<div class="media-meta">
						<div class="media-title" :title="mediaTitle(item)">{{ mediaTitle(item) }}</div>
						<div class="media-sub">
							<span>{{ formatTimestamp(item.timestamp) }}</span>
							<span v-if="item.width && item.height">{{ item.width }}×{{ item.height }}</span>
						</div>
					</div>
				</article>
			</div>

			<div v-else class="card media-list-card">
				<div
					v-for="item in filteredItems"
					:key="item.id"
					class="media-list-row"
					:class="{ selected: selectedIds.has(item.id) }"
					@click="handleCardClick(item, $event)"
				>
					<input
						type="checkbox"
						:checked="selectedIds.has(item.id)"
						@click="handleCardSelectToggle(item, $event)"
					/>
					<div class="list-thumb" :style="{ background: placeholderGradient(item.id) }">
						<img
							v-if="item.product_url && !brokenImages[item.id]"
							:src="mediaImageSrc(item.product_url, 'w120-h120') || undefined"
							:alt="mediaTitle(item)"
							referrerpolicy="no-referrer"
							loading="lazy"
							@error="brokenImages[item.id] = true"
						/>
						<AppIcon v-else :name="isVideoItem(item) ? 'video' : 'photos'" :size="16" />
					</div>
					<div class="list-info">
						<div class="list-title">{{ mediaTitle(item) }}</div>
						<div class="list-sub">
							{{ formatTimestamp(item.timestamp) }}
							<span v-if="item.width && item.height"> · {{ item.width }}×{{ item.height }}</span>
							<span v-if="item.mime_type"> · {{ item.mime_type }}</span>
							<span v-if="item.size != null"> · {{ formatBytes(item.size) }}</span>
						</div>
					</div>
					<button
						class="btn btn-ghost btn-icon btn-sm list-fav-btn"
						:class="{ active: item.favorite }"
						:title="item.favorite ? 'Remove from favorites' : 'Add to favorites'"
						@click="handleToggleFavorite(item, $event)"
					>
						<AppIcon :name="item.favorite ? 'star-filled' : 'star'" :size="15" />
					</button>
				</div>
			</div>

			<div ref="sentinelRef" class="load-more-sentinel">
				<template v-if="loadingMore">
					<span class="spinner" />
					<span>Loading more items...</span>
				</template>
				<span v-else-if="!hasMore && items.length > PAGE_SIZE" class="load-more-end">
					Showing all {{ items.length.toLocaleString() }} items
				</span>
			</div>
		</template>

		<MediaViewerModal
			v-if="selectedItem"
			:item="selectedItem"
			:can-prev="selectedItemIndex > 0"
			:can-next="selectedItemIndex >= 0 && selectedItemIndex < filteredItems.length - 1"
			:is-selected="selectedIds.has(selectedItem.id)"
			:selected-count="selectedIds.size"
			:show-add-to-album="true"
			@close="selectedItem = null"
			@navigate="navigateSelectedItem"
			@toggle-select="toggleSingleSelection"
			@toggle-favorite="handleToggleFavorite"
			@trash="handleTrash"
			@add-to-album="
				(item) => openAddToAlbumModal(selectedIds.size > 0 ? Array.from(selectedIds) : [item.id])
			"
			@date-updated="handleDateUpdated"
			@notify="(msg) => emit('notify', msg)"
		/>

		<div v-if="albumModalMode" class="modal-backdrop" @click.self="closeAlbumModal">
			<div class="modal-card album-modal-card">
				<div class="modal-header">
					<h3 class="modal-title">
						{{
							albumModalMode === 'create'
								? `Create Album (${albumTargetIds.length} ${albumTargetIds.length === 1 ? 'item' : 'items'})`
								: `Add ${albumTargetIds.length} ${albumTargetIds.length === 1 ? 'item' : 'items'} to Album`
						}}
					</h3>
					<button class="btn btn-ghost btn-icon" :disabled="albumSubmitting" @click="closeAlbumModal">
						<AppIcon name="close" :size="16" />
					</button>
				</div>

				<form
					v-if="albumModalMode === 'create'"
					class="album-create-form"
					@submit.prevent="handleCreateAlbumWithItems"
				>
					<input
						v-model="newAlbumName"
						type="text"
						class="input"
						placeholder="Album name (e.g. Summer Trip 2026)"
						:disabled="albumSubmitting"
						autofocus
					/>
					<div class="modal-actions">
						<button
							type="button"
							class="btn btn-ghost"
							:disabled="albumSubmitting"
							@click="closeAlbumModal"
						>
							Cancel
						</button>
						<button
							type="submit"
							class="btn btn-primary"
							:disabled="albumSubmitting || !newAlbumName.trim()"
						>
							<span v-if="albumSubmitting" class="spinner" />
							{{ albumSubmitting ? 'Creating...' : 'Create & Add' }}
						</button>
					</div>
				</form>

				<div v-else class="album-picker-body">
					<button
						class="album-picker-row album-picker-create"
						:disabled="albumSubmitting"
						@click="albumModalMode = 'create'"
					>
						<div class="album-picker-thumb album-picker-plus">
							<AppIcon name="plus" :size="18" />
						</div>
						<div class="album-picker-info">
							<div class="album-picker-name">Create new album</div>
							<div class="album-picker-sub">
								Start a new album with {{ albumTargetIds.length }}
								{{ albumTargetIds.length === 1 ? 'selected item' : 'selected items' }}
							</div>
						</div>
					</button>

					<div v-if="albumsLoading" class="album-picker-loading">
						<span class="spinner" />
						<span>Loading albums...</span>
					</div>

					<div v-else-if="availableAlbums.length === 0" class="album-picker-empty">
						No existing albums yet. Create one above.
					</div>

					<div v-else class="album-picker-list">
						<button
							v-for="album in availableAlbums"
							:key="album.id"
							class="album-picker-row"
							:disabled="albumSubmitting"
							@click="handleAddItemsToExistingAlbum(album)"
						>
							<div
								class="album-picker-thumb"
								:style="{ background: placeholderGradient(album.id) }"
							>
								<img
									v-if="album.cover_url && !albumBrokenCovers[album.id]"
									:src="mediaImageSrc(album.cover_url, 'w120-h120-c') || undefined"
									:alt="album.name"
									referrerpolicy="no-referrer"
									@error="albumBrokenCovers[album.id] = true"
								/>
								<AppIcon v-else name="albums" :size="16" />
							</div>
							<div class="album-picker-info">
								<div class="album-picker-name">{{ album.name }}</div>
								<div class="album-picker-sub">
									{{ album.item_count }} {{ album.item_count === 1 ? 'item' : 'items' }}
								</div>
							</div>
						</button>
					</div>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.library-sticky-header {
	position: sticky;
	top: -26px;
	z-index: 20;
	background: var(--bg-app);
	margin: -26px -32px 20px;
	padding: 22px 32px 16px;
	border-bottom: 1px solid var(--border-subtle);
	transition:
		background 0.15s ease,
		border-color 0.15s ease;
}

.library-sticky-header.selection-active {
	background: color-mix(in srgb, var(--accent-soft) 55%, var(--bg-app));
	border-bottom-color: var(--accent);
}

.library-header-row {
	margin-bottom: 0;
	min-height: 50px;
}

.selection-bar-left,
.selection-bar-actions {
	display: flex;
	align-items: center;
	gap: 10px;
	flex-wrap: wrap;
}

.selection-count {
	font-size: 16px;
	font-weight: 600;
	line-height: 1.25;
	color: var(--text-primary);
}

.selection-hint {
	font-size: 12.5px;
	color: var(--text-muted);
	margin-top: 2px;
}

.selection-link {
	border: none;
	background: none;
	padding: 0;
	color: var(--accent);
	font-size: 12.5px;
	font-weight: 500;
	cursor: pointer;
}

.selection-link:hover {
	text-decoration: underline;
}

.empty-actions {
	display: flex;
	gap: 10px;
}

.media-grid {
	display: grid;
	grid-template-columns: repeat(auto-fill, minmax(195px, 1fr));
	gap: 16px;
}

.view-toggle-btn {
	padding: 6px 8px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
}

.media-list-card {
	padding: 6px;
}

.media-list-row {
	display: flex;
	align-items: center;
	gap: 12px;
	padding: 8px 12px;
	border-radius: var(--radius-sm);
	cursor: pointer;
	user-select: none;
	transition: background 0.12s ease;
}

.media-list-row:hover {
	background: var(--bg-hover);
}

.media-list-row.selected {
	background: var(--accent-soft);
}

.list-thumb {
	width: 42px;
	height: 42px;
	border-radius: var(--radius-sm);
	overflow: hidden;
	display: flex;
	align-items: center;
	justify-content: center;
	color: rgba(255, 255, 255, 0.6);
	flex-shrink: 0;
}

.list-thumb img {
	width: 100%;
	height: 100%;
	object-fit: cover;
}

.list-info {
	min-width: 0;
	flex: 1;
}

.list-title {
	font-size: 13.5px;
	font-weight: 600;
	color: var(--text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.list-sub {
	font-size: 12px;
	color: var(--text-muted);
	margin-top: 2px;
}

.list-fav-btn.active {
	color: #fbbf24;
}

.load-more-sentinel {
	display: flex;
	align-items: center;
	justify-content: center;
	gap: 8px;
	min-height: 48px;
	margin-top: 16px;
	color: var(--text-muted);
	font-size: 12.5px;
}

.load-more-end {
	color: var(--text-muted);
	font-size: 12px;
}

.media-card {
	background: var(--bg-surface);
	border: 1px solid var(--border-subtle);
	border-radius: var(--radius-md);
	overflow: hidden;
	cursor: pointer;
	user-select: none;
	transition:
		transform 0.15s ease,
		border-color 0.15s ease,
		box-shadow 0.15s ease;
}

.media-card:hover {
	transform: translateY(-2px);
	border-color: var(--border-strong);
	box-shadow: var(--shadow-sm);
}

.media-card.selected {
	border-color: var(--accent);
	box-shadow: 0 0 0 2px var(--accent-soft);
}

.media-thumb {
	position: relative;
	aspect-ratio: 4 / 3;
	display: flex;
	align-items: center;
	justify-content: center;
	overflow: hidden;
}

.media-thumb img {
	width: 100%;
	height: 100%;
	object-fit: contain;
}

.media-thumb img.fit-contain {
	object-fit: contain;
	background: var(--modal-img-bg);
}

.media-preview-video {
	position: absolute;
	inset: 0;
	width: 100%;
	height: 100%;
	object-fit: cover;
	opacity: 0;
	transition: opacity 0.2s ease;
	pointer-events: none;
}

.media-preview-video.ready {
	opacity: 1;
}

.modal-video {
	width: 100%;
	height: 100%;
	object-fit: contain;
	background: var(--modal-img-bg);
}

.thumb-placeholder {
	color: rgba(255, 255, 255, 0.55);
}

.select-btn {
	position: absolute;
	top: 8px;
	left: 8px;
	width: 24px;
	height: 24px;
	border-radius: 50%;
	border: 2px solid rgba(255, 255, 255, 0.85);
	background: rgba(15, 17, 23, 0.55);
	color: #ffffff;
	display: flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
	opacity: 0;
	transition:
		opacity 0.15s ease,
		background 0.15s ease,
		border-color 0.15s ease;
}

.media-card:hover .select-btn,
.media-grid.has-selection .select-btn,
.select-btn.active {
	opacity: 1;
}

.select-btn:hover {
	background: rgba(15, 17, 23, 0.85);
}

.select-btn.active {
	background: var(--accent);
	border-color: var(--accent);
}

.fav-btn {
	position: absolute;
	top: 8px;
	right: 8px;
	width: 30px;
	height: 30px;
	border-radius: 50%;
	border: none;
	background: rgba(15, 17, 23, 0.65);
	color: #e2e8f0;
	display: flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
	transition:
		background 0.15s,
		color 0.15s;
}

.fav-btn:hover {
	background: rgba(15, 17, 23, 0.9);
	color: #ffffff;
}

.fav-btn.active {
	color: #fbbf24;
}

.media-meta {
	padding: 10px 12px;
}

.media-title {
	font-size: 13px;
	font-weight: 600;
	color: var(--text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.media-sub {
	display: flex;
	justify-content: space-between;
	gap: 8px;
	font-size: 11.5px;
	color: var(--text-muted);
	margin-top: 3px;
}

.modal-backdrop {
	position: fixed;
	inset: 0;
	background: rgba(0, 0, 0, 0.58);
	backdrop-filter: blur(4px);
	display: flex;
	align-items: center;
	justify-content: center;
	padding: 24px;
	z-index: 150;
}

.modal-card {
	width: 100%;
	max-width: 520px;
	background: var(--bg-surface);
	border: 1px solid var(--border-strong);
	border-radius: var(--radius-lg);
	padding: 20px;
	box-shadow: var(--shadow-md);
}

.modal-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
	margin-bottom: 14px;
}

.modal-header-left {
	display: flex;
	align-items: center;
	gap: 10px;
	min-width: 0;
	flex: 1;
}

.modal-select-btn {
	width: 22px;
	height: 22px;
	border-radius: 50%;
	border: 2px solid var(--border-strong);
	background: transparent;
	color: #ffffff;
	display: flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
	flex-shrink: 0;
	transition:
		background 0.15s ease,
		border-color 0.15s ease,
		transform 0.12s ease;
}

.modal-select-btn:hover {
	border-color: var(--accent);
	transform: scale(1.06);
}

.modal-select-btn.active {
	background: var(--accent);
	border-color: var(--accent);
}

.modal-selected-badge {
	flex-shrink: 0;
}

.kv-editable {
	display: inline-flex;
	align-items: center;
	gap: 6px;
	cursor: pointer;
	padding: 2px 6px;
	margin: -2px -6px;
	border-radius: var(--radius-sm);
	transition: background 0.12s ease;
}

.kv-editable:hover {
	background: var(--bg-hover);
}

.kv-edit-icon {
	color: var(--text-muted);
	opacity: 0;
	transition: opacity 0.12s ease;
}

.kv-editable:hover .kv-edit-icon {
	opacity: 1;
}

.inline-date-wrap {
	display: flex;
	flex-direction: column;
	align-items: flex-end;
	gap: 4px;
}

.inline-date-editor {
	display: flex;
	align-items: center;
	gap: 6px;
}

.inline-date-input {
	height: 30px;
	padding: 2px 8px;
	font-size: 12.5px;
	font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
	font-variant-numeric: tabular-nums;
	width: 168px;
}

.inline-date-input.invalid {
	border-color: var(--danger);
}

.inline-date-error {
	font-size: 11.5px;
	color: var(--danger);
}

.modal-title {
	font-size: 16px;
	font-weight: 600;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.modal-title.selectable {
	cursor: pointer;
	user-select: none;
}

.modal-preview {
	height: 220px;
	border-radius: var(--radius-md);
	overflow: hidden;
	display: flex;
	align-items: center;
	justify-content: center;
	margin-bottom: 14px;
	color: rgba(255, 255, 255, 0.55);
}

.modal-viewer-card {
	position: relative;
}

.overlay-nav-btn {
	position: absolute;
	top: 50%;
	transform: translateY(-50%) scale(1);
	z-index: 10;
	width: 42px;
	height: 42px;
	border-radius: 50%;
	border: 1px solid var(--border-strong);
	background: var(--bg-surface);
	color: var(--text-primary);
	display: flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
	box-shadow: var(--shadow-md);
	transition:
		transform 0.18s cubic-bezier(0.22, 1, 0.36, 1),
		background 0.18s ease,
		border-color 0.18s ease,
		box-shadow 0.18s ease,
		color 0.18s ease;
}

.overlay-nav-prev {
	left: -58px;
}

.overlay-nav-next {
	right: -58px;
}

.overlay-nav-prev:hover {
	transform: translateY(-50%) translateX(-3px) scale(1.08);
	background: var(--bg-hover);
	border-color: var(--accent);
	color: var(--text-primary);
}

.overlay-nav-next:hover {
	transform: translateY(-50%) translateX(3px) scale(1.08);
	background: var(--bg-hover);
	border-color: var(--accent);
	color: var(--text-primary);
}

.overlay-nav-prev:active {
	transform: translateY(-50%) translateX(-5px) scale(0.94);
	background: var(--accent);
	border-color: var(--accent);
	color: #ffffff;
}

.overlay-nav-next:active {
	transform: translateY(-50%) translateX(5px) scale(0.94);
	background: var(--accent);
	border-color: var(--accent);
	color: #ffffff;
}

.icon-flip-x {
	transform: rotate(180deg);
}

.modal-preview img {
	width: 100%;
	height: 100%;
	object-fit: contain;
	background: var(--modal-img-bg);
}

.modal-actions {
	display: flex;
	justify-content: flex-end;
	gap: 10px;
	margin-top: 16px;
	padding-top: 14px;
	border-top: 1px solid var(--border-subtle);
}

.album-modal-card {
	max-width: 440px;
}

.album-create-form {
	display: flex;
	flex-direction: column;
	gap: 4px;
}

.album-picker-body {
	display: flex;
	flex-direction: column;
	gap: 8px;
}

.album-picker-list {
	display: flex;
	flex-direction: column;
	gap: 6px;
	max-height: 320px;
	overflow-y: auto;
}

.album-picker-row {
	display: flex;
	align-items: center;
	gap: 12px;
	width: 100%;
	padding: 8px 10px;
	border-radius: var(--radius-md);
	border: 1px solid var(--border-subtle);
	background: var(--bg-surface);
	color: var(--text-primary);
	text-align: left;
	cursor: pointer;
	transition:
		background 0.12s ease,
		border-color 0.12s ease;
}

.album-picker-row:hover:not(:disabled) {
	background: var(--bg-hover);
	border-color: var(--border-strong);
}

.album-picker-row:disabled {
	opacity: 0.6;
	cursor: not-allowed;
}

.album-picker-create {
	border-style: dashed;
}

.album-picker-thumb {
	width: 42px;
	height: 42px;
	border-radius: var(--radius-sm);
	overflow: hidden;
	display: flex;
	align-items: center;
	justify-content: center;
	color: rgba(255, 255, 255, 0.7);
	flex-shrink: 0;
}

.album-picker-thumb img {
	width: 100%;
	height: 100%;
	object-fit: contain;
}

.album-picker-plus {
	background: var(--accent-soft);
	color: var(--accent);
}

.album-picker-info {
	min-width: 0;
	flex: 1;
}

.album-picker-name {
	font-size: 13.5px;
	font-weight: 600;
	color: var(--text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.album-picker-sub {
	font-size: 12px;
	color: var(--text-muted);
	margin-top: 2px;
}

.album-picker-loading,
.album-picker-empty {
	display: flex;
	align-items: center;
	justify-content: center;
	gap: 8px;
	padding: 20px 12px;
	font-size: 13px;
	color: var(--text-muted);
}
</style>
