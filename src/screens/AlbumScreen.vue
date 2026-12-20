<script setup lang="ts">
import { ref, computed, nextTick, onMounted, onUnmounted } from 'vue';
import {
	api,
	formatBytes,
	formatTimestamp,
	mediaImageSrc,
	mediaTitle,
	placeholderGradient,
} from '../api';
import type { Collection, CollectionItem, DeviceIdentity, MediaItem, SessionInfo } from '../types';
import AppIcon from '../components/AppIcon.vue';
import MediaViewerModal from '../components/MediaViewerModal.vue';

const props = defineProps<{
	device: DeviceIdentity | null;
	tokens: SessionInfo | null;
}>();

const emit = defineEmits<{
	notify: [message: string];
}>();

const collections = ref<Collection[]>([]);
const loading = ref(false);
const error = ref<string | null>(null);

const selectedAlbumIds = ref<Set<string>>(new Set());
const albumAnchorId = ref<string | null>(null);

const selectedAlbum = ref<Collection | null>(null);
const albumItems = ref<CollectionItem[]>([]);
const albumLoading = ref(false);
const activeItem = ref<MediaItem | null>(null);
const itemViewMode = ref<'grid' | 'list'>(
	localStorage.getItem('gp-re-album-view') === 'list' ? 'list' : 'grid'
);
const setItemViewMode = (mode: 'grid' | 'list') => {
	itemViewMode.value = mode;
	localStorage.setItem('gp-re-album-view', mode);
};
const selectedItemIds = ref<Set<string>>(new Set());
const itemAnchorId = ref<string | null>(null);
const settingCoverId = ref<string | null>(null);
const brokenCovers = ref<Record<string, boolean>>({});
const brokenThumbs = ref<Record<string, boolean>>({});

const showCreate = ref(false);
const newAlbumName = ref('');
const creating = ref(false);

const renameTarget = ref<Collection | null>(null);
const renameValue = ref('');
const renaming = ref(false);

const inlineEditingTitle = ref(false);
const inlineTitleValue = ref('');
const inlineTitleInputRef = ref<HTMLInputElement | null>(null);
const savingInlineTitle = ref(false);

const deleteTargets = ref<Collection[]>([]);
const deleting = ref(false);

const clearAlbumSelection = () => {
	selectedAlbumIds.value = new Set();
	albumAnchorId.value = null;
};

const selectAllAlbums = () => {
	if (collections.value.length === 0) return;
	selectedAlbumIds.value = new Set(collections.value.map((c) => c.id));
	albumAnchorId.value = collections.value[0].id;
};

const clearItemSelection = () => {
	selectedItemIds.value = new Set();
	itemAnchorId.value = null;
};

const selectAllItems = () => {
	if (albumItems.value.length === 0) return;
	selectedItemIds.value = new Set(albumItems.value.map((i) => i.item_id));
	itemAnchorId.value = albumItems.value[0].item_id;
};

const loadCollections = async (syncFromCloud = false) => {
	loading.value = true;
	error.value = null;
	try {
		if (syncFromCloud && props.tokens) {
			const res = await api.syncLibrary();
			collections.value = await api.getCollections();
			brokenCovers.value = {};
			emit(
				'notify',
				`Synced ${res.collections_synced} ${res.collections_synced === 1 ? 'album' : 'albums'} from Google Photos`
			);
		} else {
			collections.value = await api.getCollections();
			brokenCovers.value = {};
		}
		const valid = new Set(collections.value.map((c) => c.id));
		if (selectedAlbumIds.value.size > 0) {
			const next = new Set<string>();
			for (const id of selectedAlbumIds.value) {
				if (valid.has(id)) next.add(id);
			}
			selectedAlbumIds.value = next;
		}
	} catch (e) {
		error.value = String(e);
	} finally {
		loading.value = false;
	}
};

const openAlbum = async (album: Collection) => {
	selectedAlbum.value = album;
	clearItemSelection();
	brokenThumbs.value = {};
	albumLoading.value = true;
	try {
		albumItems.value = await api.getCollectionItems(album.id);
	} catch (e) {
		error.value = String(e);
	} finally {
		albumLoading.value = false;
	}
};

const closeAlbum = () => {
	inlineEditingTitle.value = false;
	inlineTitleValue.value = '';
	activeItem.value = null;
	selectedAlbum.value = null;
	albumItems.value = [];
	clearItemSelection();
};

const activeItemIndex = computed(() => {
	if (!activeItem.value) return -1;
	return albumItems.value.findIndex((i) => i.item_id === activeItem.value?.id);
});

const navigateActiveItem = (delta: number) => {
	const idx = activeItemIndex.value;
	if (idx === -1) return;
	const nextIdx = idx + delta;
	if (nextIdx < 0 || nextIdx >= albumItems.value.length) return;
	activeItem.value = albumItems.value[nextIdx].media;
};

const handleToggleFavoriteItem = async (item: MediaItem) => {
	try {
		const next = await api.toggleFavorite(item.id);
		item.favorite = next;
		const entry = albumItems.value.find((i) => i.item_id === item.id);
		if (entry) {
			entry.media.favorite = next;
		}
		if (activeItem.value?.id === item.id) {
			activeItem.value.favorite = next;
		}
	} catch (e) {
		emit('notify', `Failed to update favorite: ${String(e)}`);
	}
};

const handleTrashSingleItem = async (item: MediaItem) => {
	try {
		await api.trashMediaItems([item.id]);
		albumItems.value = albumItems.value.filter((i) => i.item_id !== item.id);
		if (activeItem.value?.id === item.id) {
			activeItem.value = null;
		}
		if (selectedItemIds.value.has(item.id)) {
			const next = new Set(selectedItemIds.value);
			next.delete(item.id);
			selectedItemIds.value = next;
		}
		emit('notify', 'Moved item to trash');
	} catch (e) {
		emit('notify', `Failed to trash item: ${String(e)}`);
	}
};

const handleItemDateUpdated = (itemId: string, timestamp: number) => {
	const entry = albumItems.value.find((i) => i.item_id === itemId);
	if (entry) {
		entry.media.timestamp = timestamp;
	}
	if (activeItem.value?.id === itemId) {
		activeItem.value.timestamp = timestamp;
	}
};

const handleSetCoverFromItem = (item: MediaItem) => {
	const entry = albumItems.value.find((i) => i.item_id === item.id);
	if (entry) {
		void handleSetCover(entry);
	}
};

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

const isAlbumCoverItem = (entry: CollectionItem): boolean => {
	if (!selectedAlbum.value) return false;
	if (selectedAlbum.value.cover_item_id === entry.item_id) return true;
	if (
		selectedAlbum.value.cover_url &&
		entry.media.product_url &&
		selectedAlbum.value.cover_url === entry.media.product_url
	) {
		return true;
	}
	return false;
};

const startInlineTitleEdit = async () => {
	if (!selectedAlbum.value || savingInlineTitle.value) return;
	inlineTitleValue.value = selectedAlbum.value.name;
	inlineEditingTitle.value = true;
	await nextTick();
	inlineTitleInputRef.value?.focus();
	inlineTitleInputRef.value?.select();
};

const cancelInlineTitleEdit = () => {
	if (savingInlineTitle.value) return;
	inlineEditingTitle.value = false;
	inlineTitleValue.value = '';
};

const saveInlineTitleEdit = async () => {
	const album = selectedAlbum.value;
	if (!album || !inlineEditingTitle.value || savingInlineTitle.value) return;
	const nextName = inlineTitleValue.value.trim();
	if (!nextName || nextName === album.name) {
		inlineEditingTitle.value = false;
		inlineTitleValue.value = '';
		return;
	}
	savingInlineTitle.value = true;
	try {
		const savedName = await api.renameCollection(album.id, nextName);
		const now = Math.floor(Date.now() / 1000);
		const idx = collections.value.findIndex((c) => c.id === album.id);
		if (idx !== -1) {
			collections.value[idx] = {
				...collections.value[idx],
				name: savedName,
				updated_at: now,
			};
		}
		if (selectedAlbum.value?.id === album.id) {
			selectedAlbum.value = {
				...selectedAlbum.value,
				name: savedName,
				updated_at: now,
			};
		}
		emit('notify', `Renamed album to "${savedName}"`);
	} catch (e) {
		emit('notify', `Failed to rename album: ${String(e)}`);
	} finally {
		savingInlineTitle.value = false;
		inlineEditingTitle.value = false;
		inlineTitleValue.value = '';
	}
};

const applyAlbumRangeSelection = (targetId: string, additive: boolean) => {
	const list = collections.value;
	const targetIdx = list.findIndex((c) => c.id === targetId);
	if (targetIdx === -1) return;
	const anchorIdx = albumAnchorId.value
		? list.findIndex((c) => c.id === albumAnchorId.value)
		: -1;
	const next = additive ? new Set(selectedAlbumIds.value) : new Set<string>();
	if (anchorIdx === -1) {
		next.add(targetId);
		albumAnchorId.value = targetId;
	} else {
		const start = Math.min(anchorIdx, targetIdx);
		const end = Math.max(anchorIdx, targetIdx);
		for (let i = start; i <= end; i++) {
			next.add(list[i].id);
		}
	}
	selectedAlbumIds.value = next;
};

const toggleSingleAlbumSelection = (id: string) => {
	const next = new Set(selectedAlbumIds.value);
	if (next.has(id)) {
		next.delete(id);
	} else {
		next.add(id);
	}
	selectedAlbumIds.value = next;
	albumAnchorId.value = id;
};

const handleAlbumCardClick = (album: Collection, event: MouseEvent) => {
	const ctrl = event.ctrlKey || event.metaKey;
	const shift = event.shiftKey;
	if (shift) {
		window.getSelection()?.removeAllRanges();
		applyAlbumRangeSelection(album.id, ctrl);
		return;
	}
	if (ctrl) {
		toggleSingleAlbumSelection(album.id);
		return;
	}
	void openAlbum(album);
};

const handleAlbumSelectToggle = (album: Collection, event: MouseEvent) => {
	event.stopPropagation();
	const ctrl = event.ctrlKey || event.metaKey;
	const shift = event.shiftKey;
	if (shift) {
		window.getSelection()?.removeAllRanges();
		applyAlbumRangeSelection(album.id, ctrl || selectedAlbumIds.value.size > 0);
		return;
	}
	toggleSingleAlbumSelection(album.id);
};

const applyItemRangeSelection = (targetId: string, additive: boolean) => {
	const list = albumItems.value;
	const targetIdx = list.findIndex((i) => i.item_id === targetId);
	if (targetIdx === -1) return;
	const anchorIdx = itemAnchorId.value
		? list.findIndex((i) => i.item_id === itemAnchorId.value)
		: -1;
	const next = additive ? new Set(selectedItemIds.value) : new Set<string>();
	if (anchorIdx === -1) {
		next.add(targetId);
		itemAnchorId.value = targetId;
	} else {
		const start = Math.min(anchorIdx, targetIdx);
		const end = Math.max(anchorIdx, targetIdx);
		for (let i = start; i <= end; i++) {
			next.add(list[i].item_id);
		}
	}
	selectedItemIds.value = next;
};

const toggleSingleItemSelection = (id: string) => {
	const next = new Set(selectedItemIds.value);
	if (next.has(id)) {
		next.delete(id);
	} else {
		next.add(id);
	}
	selectedItemIds.value = next;
	itemAnchorId.value = id;
};

const handleItemRowClick = (entry: CollectionItem, event: MouseEvent) => {
	const ctrl = event.ctrlKey || event.metaKey;
	const shift = event.shiftKey;
	if (shift) {
		window.getSelection()?.removeAllRanges();
		applyItemRangeSelection(entry.item_id, ctrl);
		return;
	}
	if (ctrl) {
		toggleSingleItemSelection(entry.item_id);
		return;
	}
	activeItem.value = entry.media;
};

const handleItemCheckboxClick = (itemId: string, event: MouseEvent) => {
	event.stopPropagation();
	const ctrl = event.ctrlKey || event.metaKey;
	const shift = event.shiftKey;
	if (shift) {
		window.getSelection()?.removeAllRanges();
		applyItemRangeSelection(itemId, ctrl || selectedItemIds.value.size > 0);
		return;
	}
	toggleSingleItemSelection(itemId);
};

const handleKeyDown = (event: KeyboardEvent) => {
	const target = event.target as HTMLElement | null;
	const isInput =
		target?.tagName === 'INPUT' ||
		target?.tagName === 'TEXTAREA' ||
		target?.isContentEditable === true;

	if (event.key === 'Escape') {
		if (inlineEditingTitle.value) {
			cancelInlineTitleEdit();
			return;
		}
		if (deleteTargets.value.length > 0 && !deleting.value) {
			deleteTargets.value = [];
			return;
		}
		if (renameTarget.value && !renaming.value) {
			renameTarget.value = null;
			return;
		}
		if (showCreate.value) {
			showCreate.value = false;
			return;
		}
		if (selectedAlbum.value) {
			if (selectedItemIds.value.size > 0) {
				clearItemSelection();
			}
		} else if (selectedAlbumIds.value.size > 0) {
			clearAlbumSelection();
		}
		return;
	}

	if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a' && !isInput) {
		if (renameTarget.value || deleteTargets.value.length > 0) return;
		if (selectedAlbum.value && albumItems.value.length > 0) {
			event.preventDefault();
			selectAllItems();
		} else if (!selectedAlbum.value && collections.value.length > 0) {
			event.preventDefault();
			selectAllAlbums();
		}
	}
};

onMounted(() => {
	window.addEventListener('keydown', handleKeyDown);
	void loadCollections();
});

onUnmounted(() => {
	window.removeEventListener('keydown', handleKeyDown);
});

const handleCreateAlbum = async () => {
	const name = newAlbumName.value.trim();
	if (!name) return;
	creating.value = true;
	try {
		const created = await api.createCollection(name);
		collections.value.unshift(created);
		newAlbumName.value = '';
		showCreate.value = false;
		emit('notify', `Created album "${created.name}"`);
	} catch (e) {
		emit('notify', `Failed to create album: ${String(e)}`);
	} finally {
		creating.value = false;
	}
};

const openRenameModal = (album: Collection) => {
	renameTarget.value = album;
	renameValue.value = album.name;
};

const openRenameSelected = () => {
	if (selectedAlbumIds.value.size !== 1) return;
	const [id] = Array.from(selectedAlbumIds.value);
	const album = collections.value.find((c) => c.id === id);
	if (album) {
		openRenameModal(album);
	}
};

const closeRenameModal = () => {
	if (renaming.value) return;
	renameTarget.value = null;
	renameValue.value = '';
};

const handleRenameConfirm = async () => {
	const target = renameTarget.value;
	const nextName = renameValue.value.trim();
	if (!target || !nextName || renaming.value) return;
	if (nextName === target.name) {
		closeRenameModal();
		return;
	}
	renaming.value = true;
	try {
		const savedName = await api.renameCollection(target.id, nextName);
		const now = Math.floor(Date.now() / 1000);
		const idx = collections.value.findIndex((c) => c.id === target.id);
		if (idx !== -1) {
			collections.value[idx] = {
				...collections.value[idx],
				name: savedName,
				updated_at: now,
			};
		}
		if (selectedAlbum.value?.id === target.id) {
			selectedAlbum.value = {
				...selectedAlbum.value,
				name: savedName,
				updated_at: now,
			};
		}
		emit('notify', `Renamed album to "${savedName}"`);
		renameTarget.value = null;
		renameValue.value = '';
	} catch (e) {
		emit('notify', `Failed to rename album: ${String(e)}`);
	} finally {
		renaming.value = false;
	}
};

const promptDeleteAlbums = (targets: Collection[]) => {
	if (targets.length === 0) return;
	deleteTargets.value = [...targets];
};

const promptDeleteSelectedAlbums = () => {
	const targets = collections.value.filter((c) => selectedAlbumIds.value.has(c.id));
	promptDeleteAlbums(targets);
};

const cancelDeleteAlbums = () => {
	if (deleting.value) return;
	deleteTargets.value = [];
};

const confirmDeleteAlbums = async () => {
	const targets = deleteTargets.value;
	if (targets.length === 0 || deleting.value) return;
	deleting.value = true;
	try {
		const ids = targets.map((c) => c.id);
		await api.deleteCollections(ids);
		const deletedSet = new Set(ids);
		collections.value = collections.value.filter((c) => !deletedSet.has(c.id));
		clearAlbumSelection();
		if (selectedAlbum.value && deletedSet.has(selectedAlbum.value.id)) {
			closeAlbum();
		}
		deleteTargets.value = [];
		emit(
			'notify',
			targets.length === 1
				? `Deleted album "${targets[0].name}"`
				: `Deleted ${targets.length} albums`
		);
	} catch (e) {
		emit('notify', `Failed to delete album: ${String(e)}`);
	} finally {
		deleting.value = false;
	}
};

const handleSetCover = async (entry: CollectionItem, event?: Event) => {
	event?.stopPropagation();
	if (!selectedAlbum.value || settingCoverId.value) return;
	const albumId = selectedAlbum.value.id;
	settingCoverId.value = entry.item_id;
	try {
		await api.setCollectionCover(albumId, entry.item_id);
		const nextCoverUrl = entry.media.product_url ?? null;
		selectedAlbum.value = {
			...selectedAlbum.value,
			cover_item_id: entry.item_id,
			cover_url: nextCoverUrl,
		};
		const idx = collections.value.findIndex((c) => c.id === albumId);
		if (idx !== -1) {
			collections.value[idx] = {
				...collections.value[idx],
				cover_item_id: entry.item_id,
				cover_url: nextCoverUrl,
			};
		}
		delete brokenCovers.value[albumId];
		emit('notify', `Updated cover for "${selectedAlbum.value.name}"`);
	} catch (e) {
		emit('notify', `Failed to set album cover: ${String(e)}`);
	} finally {
		settingCoverId.value = null;
	}
};

const setSingleSelectedAsCover = () => {
	if (selectedItemIds.value.size !== 1) return;
	const [id] = Array.from(selectedItemIds.value);
	const entry = albumItems.value.find((i) => i.item_id === id);
	if (entry) {
		void handleSetCover(entry);
	}
};

const trashSelectedItems = async () => {
	const ids = Array.from(selectedItemIds.value);
	if (ids.length === 0) return;
	try {
		await api.trashMediaItems(ids);
		albumItems.value = albumItems.value.filter((i) => !selectedItemIds.value.has(i.item_id));
		clearItemSelection();
		emit('notify', `Moved ${ids.length} ${ids.length === 1 ? 'item' : 'items'} to trash`);
	} catch (e) {
		emit('notify', `Failed to trash items: ${String(e)}`);
	}
};
</script>

<template>
	<div class="albums-page">
		<template v-if="selectedAlbum">
			<div class="sticky-header" :class="{ 'selection-active': selectedItemIds.size > 0 }">
				<div v-if="selectedItemIds.size > 0" class="page-header header-row">
					<div class="selection-bar-left">
						<button
							class="btn btn-ghost btn-icon btn-sm"
							title="Clear selection (Esc)"
							@click="clearItemSelection"
						>
							<AppIcon name="close" :size="16" />
						</button>
						<div>
							<div class="selection-count">
								{{ selectedItemIds.size }}
								{{ selectedItemIds.size === 1 ? 'item' : 'items' }} selected
							</div>
							<div class="selection-hint">
								<button
									v-if="selectedItemIds.size < albumItems.length"
									class="selection-link"
									@click="selectAllItems"
								>
									Select all ({{ albumItems.length }})
								</button>
								<span v-else>All {{ albumItems.length }} items selected</span>
							</div>
						</div>
					</div>

					<div class="header-actions">
						<button
							v-if="
								selectedItemIds.size === 1 &&
								!selectedItemIds.has(selectedAlbum.cover_item_id || '')
							"
							class="btn btn-secondary btn-sm"
							:disabled="settingCoverId !== null"
							@click="setSingleSelectedAsCover"
						>
							<AppIcon name="photos" :size="14" />
							Set as Cover
						</button>
						<button class="btn btn-danger btn-sm" @click="trashSelectedItems">
							<AppIcon name="trash" :size="14" />
							Trash ({{ selectedItemIds.size }})
						</button>
					</div>
				</div>

				<div v-else class="page-header header-row">
					<div class="detail-title-bar">
						<button class="btn btn-ghost btn-icon btn-sm" title="Back to Albums" @click="closeAlbum">
							<AppIcon name="chevron-left" :size="17" />
						</button>
						<div class="detail-title-text">
							<input
								v-if="inlineEditingTitle"
								ref="inlineTitleInputRef"
								v-model="inlineTitleValue"
								type="text"
								class="inline-title-input"
								:disabled="savingInlineTitle"
								@keydown.enter.prevent="saveInlineTitleEdit"
								@keydown.esc.stop.prevent="cancelInlineTitleEdit"
								@blur="saveInlineTitleEdit"
							/>
							<h2
								v-else
								class="page-title album-title-editable"
								title="Click to rename album"
								@click="startInlineTitleEdit"
							>
								<span>{{ selectedAlbum.name }}</span>
								<AppIcon name="edit" :size="14" class="title-edit-icon" />
							</h2>
							<p class="page-subtitle">
								{{ albumItems.length }} {{ albumItems.length === 1 ? 'item' : 'items' }} ·
								<span class="mono">{{ selectedAlbum.id }}</span>
							</p>
						</div>
					</div>

					<div class="header-actions">
						<div class="segmented">
							<button
								class="segmented-btn view-toggle-btn"
								:class="{ active: itemViewMode === 'grid' }"
								title="Grid view"
								@click="setItemViewMode('grid')"
							>
								<AppIcon name="grid" :size="15" />
							</button>
							<button
								class="segmented-btn view-toggle-btn"
								:class="{ active: itemViewMode === 'list' }"
								title="List view"
								@click="setItemViewMode('list')"
							>
								<AppIcon name="list" :size="15" />
							</button>
						</div>
						<button
							class="btn btn-danger btn-sm"
							@click="promptDeleteAlbums([selectedAlbum])"
						>
							<AppIcon name="trash" :size="14" />
							Delete Album
						</button>
					</div>
				</div>
			</div>

			<div v-if="albumLoading" class="empty-state">
				<span class="spinner" />
			</div>

			<div v-else-if="albumItems.length === 0" class="empty-state">
				<div class="empty-state-icon">
					<AppIcon name="photos" :size="24" />
				</div>
				<h3>This album is empty</h3>
				<p>Items added to this collection will appear here.</p>
			</div>

			<div
				v-else-if="itemViewMode === 'grid'"
				class="album-items-grid"
				:class="{ 'has-selection': selectedItemIds.size > 0 }"
			>
				<article
					v-for="entry in albumItems"
					:key="entry.item_id"
					class="media-card"
					:class="{ selected: selectedItemIds.has(entry.item_id) }"
					@click="handleItemRowClick(entry, $event)"
				>
					<div class="media-thumb" :style="{ background: placeholderGradient(entry.item_id) }">
						<img
							v-if="entry.media.product_url && !brokenThumbs[entry.item_id]"
							:src="
								mediaImageSrc(
									entry.media.product_url,
									isExtremeAspect(entry.media) ? 'w420-h320' : 'w420-h320-c'
								) || undefined
							"
							:class="{ 'fit-contain': isExtremeAspect(entry.media) }"
							:alt="mediaTitle(entry.media)"
							referrerpolicy="no-referrer"
							loading="lazy"
							@error="brokenThumbs[entry.item_id] = true"
						/>
						<div v-else class="thumb-placeholder">
							<AppIcon :name="isVideoItem(entry.media) ? 'video' : 'photos'" :size="28" />
						</div>

						<button
							class="select-btn"
							:class="{ active: selectedItemIds.has(entry.item_id) }"
							:title="
								selectedItemIds.has(entry.item_id)
									? 'Deselect (Ctrl+Click / Shift+Click)'
									: 'Select (Ctrl+Click / Shift+Click)'
							"
							@click="handleItemCheckboxClick(entry.item_id, $event)"
						>
							<AppIcon v-if="selectedItemIds.has(entry.item_id)" name="check" :size="14" />
						</button>

						<span
							v-if="isAlbumCoverItem(entry)"
							class="badge badge-accent card-cover-badge"
						>
							Cover
						</span>
						<button
							v-else
							class="card-cover-btn"
							:disabled="settingCoverId !== null"
							title="Set as album cover"
							@click="handleSetCover(entry, $event)"
						>
							<span v-if="settingCoverId === entry.item_id" class="spinner" />
							<span v-else>Set Cover</span>
						</button>
					</div>

					<div class="media-meta">
						<div class="media-title" :title="mediaTitle(entry.media)">
							{{ mediaTitle(entry.media) }}
						</div>
						<div class="media-sub">
							<span>{{ formatTimestamp(entry.media.timestamp) }}</span>
							<span v-if="entry.media.width && entry.media.height">
								{{ entry.media.width }}×{{ entry.media.height }}
							</span>
						</div>
					</div>
				</article>
			</div>

			<div v-else class="card item-list-card">
				<div
					v-for="entry in albumItems"
					:key="entry.item_id"
					class="album-item-row"
					:class="{ selected: selectedItemIds.has(entry.item_id) }"
					@click="handleItemRowClick(entry, $event)"
				>
					<input
						type="checkbox"
						:checked="selectedItemIds.has(entry.item_id)"
						@click="handleItemCheckboxClick(entry.item_id, $event)"
					/>
					<div class="row-thumb" :style="{ background: placeholderGradient(entry.item_id) }">
						<img
							v-if="entry.media.product_url && !brokenThumbs[entry.item_id]"
							:src="mediaImageSrc(entry.media.product_url, 'w120-h120') || undefined"
							:alt="mediaTitle(entry.media)"
							referrerpolicy="no-referrer"
							loading="lazy"
							@error="brokenThumbs[entry.item_id] = true"
						/>
						<AppIcon v-else name="photos" :size="16" />
					</div>
					<div class="row-info">
						<div class="row-title">
							<AppIcon
								v-if="entry.media.favorite"
								name="star-filled"
								:size="13"
								style="color: var(--warning)"
							/>
							{{ mediaTitle(entry.media) }}
						</div>
						<div class="row-sub">
							{{ formatTimestamp(entry.media.timestamp) }}
							· {{ entry.media.width ?? 0 }}×{{ entry.media.height ?? 0 }} ·
							{{ entry.media.mime_type || 'unknown' }} · {{ formatBytes(entry.media.size) }}
						</div>
					</div>
					<div class="row-actions">
						<span
							v-if="isAlbumCoverItem(entry)"
							class="badge badge-accent"
						>
							Cover
						</span>
						<button
							v-else
							class="btn btn-ghost btn-sm cover-action-btn"
							:disabled="settingCoverId !== null"
							@click="handleSetCover(entry, $event)"
						>
							<span v-if="settingCoverId === entry.item_id" class="spinner" />
							<AppIcon v-else name="photos" :size="13" />
							Set as Cover
						</button>
					</div>
				</div>
			</div>
		</template>

		<template v-else>
			<div class="sticky-header" :class="{ 'selection-active': selectedAlbumIds.size > 0 }">
				<div v-if="selectedAlbumIds.size > 0" class="page-header header-row">
					<div class="selection-bar-left">
						<button
							class="btn btn-ghost btn-icon btn-sm"
							title="Clear selection (Esc)"
							@click="clearAlbumSelection"
						>
							<AppIcon name="close" :size="16" />
						</button>
						<div>
							<div class="selection-count">
								{{ selectedAlbumIds.size }}
								{{ selectedAlbumIds.size === 1 ? 'album' : 'albums' }} selected
							</div>
							<div class="selection-hint">
								<button
									v-if="selectedAlbumIds.size < collections.length"
									class="selection-link"
									@click="selectAllAlbums"
								>
									Select all ({{ collections.length }})
								</button>
								<span v-else>All {{ collections.length }} albums selected</span>
							</div>
						</div>
					</div>

					<div class="header-actions">
						<button
							v-if="selectedAlbumIds.size === 1"
							class="btn btn-secondary btn-sm"
							@click="openRenameSelected"
						>
							<AppIcon name="edit" :size="14" />
							Rename
						</button>
						<button class="btn btn-danger btn-sm" @click="promptDeleteSelectedAlbums">
							<AppIcon name="trash" :size="14" />
							Delete {{ selectedAlbumIds.size === 1 ? 'Album' : `Albums (${selectedAlbumIds.size})` }}
						</button>
					</div>
				</div>

				<div v-else class="page-header header-row">
					<div>
						<h2 class="page-title">Albums</h2>
						<p class="page-subtitle">
							{{ collections.length }} {{ collections.length === 1 ? 'album' : 'albums' }} in local
							database
						</p>
					</div>

					<div class="header-actions">
						<button class="btn btn-secondary" :disabled="loading" @click="loadCollections(true)">
							<span v-if="loading" class="spinner" />
							<AppIcon v-else name="refresh" :size="15" />
							{{ loading ? (tokens ? 'Syncing...' : 'Refreshing...') : 'Refresh' }}
						</button>
						<button class="btn btn-primary" @click="showCreate = !showCreate">
							<AppIcon name="plus" :size="15" />
							New Album
						</button>
					</div>
				</div>
			</div>

			<form v-if="showCreate" class="card create-form" @submit.prevent="handleCreateAlbum">
				<input
					v-model="newAlbumName"
					type="text"
					class="input"
					placeholder="Album name (e.g. Summer Trip 2026)"
					autofocus
				/>
				<button type="submit" class="btn btn-primary" :disabled="creating || !newAlbumName.trim()">
					{{ creating ? 'Creating...' : 'Create' }}
				</button>
				<button type="button" class="btn btn-ghost" @click="showCreate = false">Cancel</button>
			</form>

			<div v-if="error" class="alert alert-error">
				<AppIcon name="alert" :size="16" />
				<span>{{ error }}</span>
			</div>

			<div v-if="loading && collections.length === 0" class="empty-state">
				<span class="spinner" />
			</div>

			<div v-else-if="collections.length === 0" class="empty-state">
				<div class="empty-state-icon">
					<AppIcon name="albums" :size="24" />
				</div>
				<h3>No albums yet</h3>
				<p>Organize your photos into collections or sync existing albums from Google Photos.</p>
				<button class="btn btn-primary" @click="showCreate = true">
					<AppIcon name="plus" :size="15" />
					Create your first album
				</button>
			</div>

			<div v-else class="album-grid" :class="{ 'has-selection': selectedAlbumIds.size > 0 }">
				<article
					v-for="album in collections"
					:key="album.id"
					class="album-card"
					:class="{ selected: selectedAlbumIds.has(album.id) }"
					@click="handleAlbumCardClick(album, $event)"
				>
					<div class="album-cover" :style="{ background: placeholderGradient(album.id) }">
						<img
							v-if="album.cover_url && !brokenCovers[album.id]"
							:src="mediaImageSrc(album.cover_url, 'w480-h300') || undefined"
							:alt="album.name"
							referrerpolicy="no-referrer"
							loading="lazy"
							@error="brokenCovers[album.id] = true"
						/>
						<AppIcon v-else name="albums" :size="30" />

						<button
							class="select-btn"
							:class="{ active: selectedAlbumIds.has(album.id) }"
							:title="
								selectedAlbumIds.has(album.id)
									? 'Deselect (Ctrl+Click / Shift+Click)'
									: 'Select (Ctrl+Click / Shift+Click)'
							"
							@click="handleAlbumSelectToggle(album, $event)"
						>
							<AppIcon v-if="selectedAlbumIds.has(album.id)" name="check" :size="14" />
						</button>
					</div>
					<div class="album-info">
						<div class="album-name">{{ album.name }}</div>
						<div class="album-meta">
							<span>{{ album.item_count }} {{ album.item_count === 1 ? 'item' : 'items' }}</span>
							<span v-if="album.updated_at">{{ formatTimestamp(album.updated_at) }}</span>
						</div>
					</div>
				</article>
			</div>
		</template>

		<MediaViewerModal
			v-if="activeItem && selectedAlbum"
			:item="activeItem"
			:can-prev="activeItemIndex > 0"
			:can-next="activeItemIndex >= 0 && activeItemIndex < albumItems.length - 1"
			:is-selected="selectedItemIds.has(activeItem.id)"
			:selected-count="selectedItemIds.size"
			:show-set-cover="true"
			:is-album-cover="
				selectedAlbum.cover_item_id === activeItem.id ||
				(Boolean(selectedAlbum.cover_url) && selectedAlbum.cover_url === activeItem.product_url)
			"
			:setting-cover="settingCoverId === activeItem.id"
			@close="activeItem = null"
			@navigate="navigateActiveItem"
			@toggle-select="toggleSingleItemSelection"
			@toggle-favorite="handleToggleFavoriteItem"
			@trash="handleTrashSingleItem"
			@set-cover="handleSetCoverFromItem"
			@date-updated="handleItemDateUpdated"
			@notify="(msg) => emit('notify', msg)"
		/>

		<div v-if="renameTarget" class="modal-backdrop" @click.self="closeRenameModal">
			<div class="modal-card">
				<div class="modal-header">
					<h3 class="modal-title">Rename Album</h3>
					<button class="btn btn-ghost btn-icon" :disabled="renaming" @click="closeRenameModal">
						<AppIcon name="close" :size="16" />
					</button>
				</div>

				<form class="modal-form" @submit.prevent="handleRenameConfirm">
					<input
						v-model="renameValue"
						type="text"
						class="input"
						placeholder="Album name"
						:disabled="renaming"
						autofocus
					/>
					<div class="modal-actions">
						<button
							type="button"
							class="btn btn-ghost"
							:disabled="renaming"
							@click="closeRenameModal"
						>
							Cancel
						</button>
						<button
							type="submit"
							class="btn btn-primary"
							:disabled="renaming || !renameValue.trim()"
						>
							<span v-if="renaming" class="spinner" />
							{{ renaming ? 'Saving...' : 'Save' }}
						</button>
					</div>
				</form>
			</div>
		</div>

		<div v-if="deleteTargets.length > 0" class="modal-backdrop" @click.self="cancelDeleteAlbums">
			<div class="modal-card">
				<div class="modal-header">
					<h3 class="modal-title">
						{{
							deleteTargets.length === 1
								? `Delete "${deleteTargets[0].name}"?`
								: `Delete ${deleteTargets.length} albums?`
						}}
					</h3>
					<button class="btn btn-ghost btn-icon" :disabled="deleting" @click="cancelDeleteAlbums">
						<AppIcon name="close" :size="16" />
					</button>
				</div>

				<p class="confirm-text">
					{{
						deleteTargets.length === 1
							? 'This album will be permanently deleted.'
							: `These ${deleteTargets.length} albums will be permanently deleted.`
					}}
					Photos and videos inside will remain untouched in your Library.
				</p>

				<div class="modal-actions">
					<button
						type="button"
						class="btn btn-ghost"
						:disabled="deleting"
						@click="cancelDeleteAlbums"
					>
						Cancel
					</button>
					<button
						type="button"
						class="btn btn-danger"
						:disabled="deleting"
						@click="confirmDeleteAlbums"
					>
						<span v-if="deleting" class="spinner" />
						<AppIcon v-else name="trash" :size="14" />
						{{
							deleting
								? 'Deleting...'
								: deleteTargets.length === 1
									? 'Delete Album'
									: `Delete ${deleteTargets.length} Albums`
						}}
					</button>
				</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.sticky-header {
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

.sticky-header.selection-active {
	background: color-mix(in srgb, var(--accent-soft) 55%, var(--bg-app));
	border-bottom-color: var(--accent);
}

.header-row {
	margin-bottom: 0;
	min-height: 50px;
}

.selection-bar-left {
	display: flex;
	align-items: center;
	gap: 10px;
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

.create-form {
	display: flex;
	align-items: center;
	gap: 10px;
	margin-bottom: 18px;
	padding: 14px 16px;
}

.album-grid {
	display: grid;
	grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
	gap: 16px;
}

.view-toggle-btn {
	padding: 6px 8px;
	display: inline-flex;
	align-items: center;
	justify-content: center;
}

.album-items-grid {
	display: grid;
	grid-template-columns: repeat(auto-fill, minmax(195px, 1fr));
	gap: 16px;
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
	object-fit: cover;
}

.media-thumb img.fit-contain {
	object-fit: contain;
	background: var(--modal-img-bg);
}

.thumb-placeholder {
	color: rgba(255, 255, 255, 0.55);
}

.media-card:hover .select-btn,
.album-items-grid.has-selection .select-btn {
	opacity: 1;
}

.card-cover-badge {
	position: absolute;
	top: 8px;
	right: 8px;
}

.card-cover-btn {
	position: absolute;
	top: 8px;
	right: 8px;
	height: 24px;
	padding: 0 8px;
	border-radius: 999px;
	border: none;
	background: rgba(15, 17, 23, 0.72);
	color: #f8fafc;
	font-size: 11px;
	font-weight: 600;
	cursor: pointer;
	opacity: 0;
	transition:
		opacity 0.15s ease,
		background 0.15s ease;
}

.media-card:hover .card-cover-btn,
.card-cover-btn:focus-visible {
	opacity: 1;
}

.card-cover-btn:hover {
	background: rgba(15, 17, 23, 0.92);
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

.album-card {
	background: var(--bg-surface);
	border: 1px solid var(--border-subtle);
	border-radius: var(--radius-lg);
	overflow: hidden;
	cursor: pointer;
	user-select: none;
	transition:
		transform 0.15s ease,
		border-color 0.15s ease,
		box-shadow 0.15s ease;
}

.album-card:hover {
	transform: translateY(-2px);
	border-color: var(--border-strong);
	box-shadow: var(--shadow-sm);
}

.album-card.selected {
	border-color: var(--accent);
	box-shadow: 0 0 0 2px var(--accent-soft);
}

.album-cover {
	position: relative;
	aspect-ratio: 16 / 10;
	display: flex;
	align-items: center;
	justify-content: center;
	color: rgba(255, 255, 255, 0.55);
	overflow: hidden;
}

.album-cover img {
	width: 100%;
	height: 100%;
	object-fit: contain;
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

.album-card:hover .select-btn,
.album-grid.has-selection .select-btn,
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

.album-info {
	padding: 12px 14px;
}

.album-name {
	font-size: 14.5px;
	font-weight: 600;
	color: var(--text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.album-meta {
	display: flex;
	justify-content: space-between;
	gap: 8px;
	font-size: 12px;
	color: var(--text-muted);
	margin-top: 4px;
}

.detail-title-bar {
	display: flex;
	align-items: center;
	gap: 10px;
	min-width: 0;
}

.detail-title-text {
	min-width: 0;
}

.album-title-editable {
	display: inline-flex;
	align-items: center;
	gap: 8px;
	cursor: text;
	padding: 2px 6px;
	margin: -2px -6px;
	border-radius: var(--radius-sm);
	transition: background 0.12s ease;
}

.album-title-editable:hover {
	background: var(--bg-hover);
}

.title-edit-icon {
	color: var(--text-muted);
	opacity: 0;
	transition: opacity 0.12s ease;
}

.album-title-editable:hover .title-edit-icon {
	opacity: 1;
}

.inline-title-input {
	font-size: 20px;
	font-weight: 700;
	line-height: 1.25;
	color: var(--text-primary);
	background: var(--bg-surface);
	border: 1px solid var(--accent);
	border-radius: var(--radius-sm);
	padding: 1px 6px;
	margin: -2px -7px;
	outline: none;
	min-width: 220px;
	max-width: 420px;
}

.item-list-card {
	padding: 6px;
}

.album-item-row {
	display: flex;
	align-items: center;
	gap: 12px;
	padding: 10px 12px;
	border-radius: var(--radius-sm);
	cursor: pointer;
	user-select: none;
	transition: background 0.12s;
}

.album-item-row:hover {
	background: var(--bg-hover);
}

.album-item-row.selected {
	background: var(--accent-soft);
}

.row-thumb {
	width: 40px;
	height: 40px;
	border-radius: var(--radius-sm);
	overflow: hidden;
	display: flex;
	align-items: center;
	justify-content: center;
	color: rgba(255, 255, 255, 0.6);
	flex-shrink: 0;
}

.row-thumb img {
	width: 100%;
	height: 100%;
	object-fit: contain;
}

.row-actions {
	display: flex;
	align-items: center;
	gap: 8px;
	flex-shrink: 0;
}

.cover-action-btn {
	opacity: 0;
	transition: opacity 0.12s ease;
}

.album-item-row:hover .cover-action-btn,
.album-item-row.selected .cover-action-btn,
.cover-action-btn:focus-visible {
	opacity: 1;
}

.row-info {
	min-width: 0;
	flex: 1;
}

.row-title {
	display: flex;
	align-items: center;
	gap: 6px;
	font-size: 13.5px;
	font-weight: 600;
	color: var(--text-primary);
}

.row-sub {
	font-size: 12px;
	color: var(--text-muted);
	margin-top: 2px;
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
	max-width: 420px;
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

.modal-title {
	font-size: 16px;
	font-weight: 600;
	overflow: hidden;
	text-overflow: ellipsis;
	white-space: nowrap;
}

.modal-form {
	display: flex;
	flex-direction: column;
	gap: 4px;
}

.confirm-text {
	font-size: 13.5px;
	line-height: 1.5;
	color: var(--text-secondary);
	margin: 0;
}

.modal-actions {
	display: flex;
	justify-content: flex-end;
	gap: 10px;
	margin-top: 16px;
	padding-top: 14px;
	border-top: 1px solid var(--border-subtle);
}
</style>
