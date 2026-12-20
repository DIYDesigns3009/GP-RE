<script setup lang="ts">
import { ref, computed, watch, nextTick, onMounted, onUnmounted } from 'vue';
import IMask, { type InputMask } from 'imask';
import {
	api,
	formatBytes,
	formatTimestamp,
	mediaImageSrc,
	mediaTitle,
	mediaVideoSrc,
	placeholderGradient,
} from '../api';
import type { MediaItem } from '../types';
import AppIcon from './AppIcon.vue';

const props = defineProps<{
	item: MediaItem;
	canPrev: boolean;
	canNext: boolean;
	isSelected: boolean;
	selectedCount: number;
	showAddToAlbum?: boolean;
	isAlbumCover?: boolean;
	showSetCover?: boolean;
	settingCover?: boolean;
}>();

const emit = defineEmits<{
	close: [];
	navigate: [delta: number];
	toggleSelect: [itemId: string];
	toggleFavorite: [item: MediaItem];
	trash: [item: MediaItem];
	addToAlbum: [item: MediaItem];
	setCover: [item: MediaItem];
	dateUpdated: [itemId: string, timestamp: number];
	notify: [message: string];
}>();

const brokenImages = ref<Record<string, boolean>>({});
const brokenVideos = ref<Record<string, boolean>>({});
const editingDate = ref(false);
const editDateValue = ref('');
const savingDate = ref(false);
const dateInputRef = ref<HTMLInputElement | null>(null);
let dateMask: InputMask<any> | null = null;

const destroyDateMask = () => {
	if (dateMask) {
		dateMask.destroy();
		dateMask = null;
	}
};

watch(
	() => props.item.id,
	() => {
		destroyDateMask();
		editingDate.value = false;
		editDateValue.value = '';
	}
);

const isVideoItem = (item: MediaItem): boolean => {
	if (item.mime_type?.toLowerCase().startsWith('video/')) return true;
	const name = (item.filename || '').toLowerCase();
	return /\.(mp4|mov|mkv|webm|avi|m4v|3gp|mts|m2ts|mpg|mpeg|wmv)$/.test(name);
};

const quotaInfo = (item: MediaItem): { label: string; cls: string } => {
	if (item.quota_exempt === true || item.quota_charged_bytes === 0) {
		return { label: 'Unlimited (0 B used)', cls: 'badge-success' };
	}
	if (typeof item.quota_charged_bytes === 'number' && item.quota_charged_bytes > 0) {
		return {
			label: `Using storage quota (${formatBytes(item.quota_charged_bytes)})`,
			cls: 'badge-warning',
		};
	}
	if (item.quota_exempt === false) {
		return { label: 'Using storage quota', cls: 'badge-warning' };
	}
	return { label: 'Unknown', cls: 'badge-neutral' };
};

const toMaskedDateTime = (tsSec: number): string => {
	const d = new Date(tsSec * 1000);
	if (Number.isNaN(d.getTime())) return '';
	const pad = (n: number, len = 2) => String(n).padStart(len, '0');
	return `${pad(d.getDate())}-${pad(d.getMonth() + 1)}-${d.getFullYear()} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
};

const parseMaskedDateTime = (
	value: string
):
	| { ms: number; tzOffsetMin: number; error: null }
	| { ms: null; tzOffsetMin: null; error: string } => {
	const match = /^(\d{2})-(\d{2})-(\d{4}) (\d{2}):(\d{2}):(\d{2})$/.exec(value.trim());
	if (!match) {
		return { ms: null, tzOffsetMin: null, error: 'Use format DD-MM-YYYY hh:mm:ss' };
	}
	const day = Number(match[1]);
	const month = Number(match[2]);
	const year = Number(match[3]);
	const hour = Number(match[4]);
	const minute = Number(match[5]);
	const second = Number(match[6]);

	if (year < 1970 || year > 2100) {
		return { ms: null, tzOffsetMin: null, error: 'Year must be between 1970 and 2100' };
	}
	if (month < 1 || month > 12) {
		return { ms: null, tzOffsetMin: null, error: 'Month must be 01–12' };
	}
	const maxDay = new Date(year, month, 0).getDate();
	if (day < 1 || day > maxDay) {
		return {
			ms: null,
			tzOffsetMin: null,
			error: `Day must be 01–${String(maxDay).padStart(2, '0')} for this month`,
		};
	}
	if (hour > 23) {
		return { ms: null, tzOffsetMin: null, error: 'Hour must be 00–23' };
	}
	if (minute > 59) {
		return { ms: null, tzOffsetMin: null, error: 'Minute must be 00–59' };
	}
	if (second > 59) {
		return { ms: null, tzOffsetMin: null, error: 'Second must be 00–59' };
	}

	const d = new Date(year, month - 1, day, hour, minute, second, 0);
	if (
		d.getFullYear() !== year ||
		d.getMonth() !== month - 1 ||
		d.getDate() !== day ||
		d.getHours() !== hour ||
		d.getMinutes() !== minute ||
		d.getSeconds() !== second
	) {
		return { ms: null, tzOffsetMin: null, error: 'Invalid date or time' };
	}
	return { ms: d.getTime(), tzOffsetMin: -d.getTimezoneOffset(), error: null };
};

const dateValidation = computed(() => parseMaskedDateTime(editDateValue.value));

const startEditDate = async () => {
	if (savingDate.value) return;
	const initial = toMaskedDateTime(props.item.timestamp);
	editDateValue.value = initial;
	editingDate.value = true;
	await nextTick();
	destroyDateMask();
	const el = dateInputRef.value;
	if (!el) return;
	dateMask = IMask(el, {
		mask: 'd-m-Y H:M:S',
		lazy: false,
		overwrite: true,
		autofix: 'pad',
		placeholderChar: '0',
		blocks: {
			d: { mask: IMask.MaskedRange, from: 1, to: 31, maxLength: 2 },
			m: { mask: IMask.MaskedRange, from: 1, to: 12, maxLength: 2 },
			Y: { mask: IMask.MaskedRange, from: 1970, to: 2100, maxLength: 4 },
			H: { mask: IMask.MaskedRange, from: 0, to: 23, maxLength: 2 },
			M: { mask: IMask.MaskedRange, from: 0, to: 59, maxLength: 2 },
			S: { mask: IMask.MaskedRange, from: 0, to: 59, maxLength: 2 },
		},
	});
	dateMask.value = initial;
	editDateValue.value = dateMask.value;
	dateMask.on('accept', () => {
		if (dateMask) {
			editDateValue.value = dateMask.value;
		}
	});
	el.focus();
	el.setSelectionRange(0, 2);
};

const cancelEditDate = () => {
	if (savingDate.value) return;
	destroyDateMask();
	editingDate.value = false;
	editDateValue.value = '';
};

const saveEditDate = async () => {
	if (!editingDate.value || savingDate.value) return;
	const currentVal = dateMask ? dateMask.value : editDateValue.value;
	const parsed = parseMaskedDateTime(currentVal);
	if (parsed.error || parsed.ms === null || parsed.tzOffsetMin === null) {
		emit('notify', parsed.error || 'Invalid date/time');
		return;
	}
	savingDate.value = true;
	try {
		const updatedSec = await api.setItemDateTime(props.item.id, parsed.ms, parsed.tzOffsetMin);
		destroyDateMask();
		editingDate.value = false;
		emit('dateUpdated', props.item.id, updatedSec);
		emit('notify', 'Updated item date & time');
	} catch (e) {
		emit('notify', `Failed to update date & time: ${String(e)}`);
	} finally {
		savingDate.value = false;
	}
};

const handleKeyDown = (event: KeyboardEvent) => {
	const target = event.target as HTMLElement | null;
	const isInput =
		target?.tagName === 'INPUT' ||
		target?.tagName === 'TEXTAREA' ||
		target?.isContentEditable === true;

	if (event.key === 'Escape') {
		if (editingDate.value) {
			event.stopImmediatePropagation();
			cancelEditDate();
			return;
		}
		event.stopImmediatePropagation();
		emit('close');
		return;
	}

	if (isInput) return;

	if (event.key === 'ArrowLeft' && props.canPrev) {
		event.preventDefault();
		emit('navigate', -1);
		return;
	}
	if (event.key === 'ArrowRight' && props.canNext) {
		event.preventDefault();
		emit('navigate', 1);
		return;
	}
	if (event.key === ' ' && target?.tagName !== 'VIDEO') {
		event.preventDefault();
		emit('toggleSelect', props.item.id);
	}
};

onMounted(() => {
	window.addEventListener('keydown', handleKeyDown, true);
});

onUnmounted(() => {
	window.removeEventListener('keydown', handleKeyDown, true);
	destroyDateMask();
});
</script>

<template>
	<div class="modal-backdrop" @click.self="emit('close')">
		<div class="modal-card modal-viewer-card">
			<button
				v-if="canPrev"
				class="overlay-nav-btn overlay-nav-prev"
				title="Previous"
				@mousedown.prevent
				@click.stop="emit('navigate', -1)"
			>
				<AppIcon name="chevron-left" :size="20" />
			</button>

			<button
				v-if="canNext"
				class="overlay-nav-btn overlay-nav-next"
				title="Next"
				@mousedown.prevent
				@click.stop="emit('navigate', 1)"
			>
				<AppIcon name="chevron-left" :size="20" class="icon-flip-x" />
			</button>

			<div class="modal-header">
				<div class="modal-header-left">
					<button
						class="modal-select-btn"
						:class="{ active: isSelected }"
						:title="isSelected ? 'Deselect item (Space)' : 'Select item (Space)'"
						@click="emit('toggleSelect', item.id)"
					>
						<AppIcon v-if="isSelected" name="check" :size="13" />
					</button>
					<h3
						class="modal-title selectable"
						@click="emit('toggleSelect', item.id)"
					>
						{{ mediaTitle(item) }}
					</h3>
					<span v-if="selectedCount > 0" class="badge badge-accent modal-selected-badge">
						{{ selectedCount }} selected
					</span>
				</div>
				<button class="btn btn-ghost btn-icon" @click="emit('close')">
					<AppIcon name="close" :size="16" />
				</button>
			</div>

			<div class="modal-preview" :style="{ background: placeholderGradient(item.id) }">
				<video
					v-if="isVideoItem(item) && item.product_url && !brokenVideos[item.id]"
					:key="`v-${item.id}`"
					:src="mediaVideoSrc(item.product_url) || undefined"
					:poster="mediaImageSrc(item.product_url, 'w1200-h900') || undefined"
					controls
					autoplay
					muted
					playsinline
					class="modal-video"
					@error="brokenVideos[item.id] = true"
				/>
				<img
					v-else-if="item.product_url && !brokenImages[item.id]"
					:key="`i-${item.id}`"
					:src="mediaImageSrc(item.product_url, 'w1200-h900') || undefined"
					:alt="mediaTitle(item)"
					referrerpolicy="no-referrer"
					@error="brokenImages[item.id] = true"
				/>
				<AppIcon v-else :name="isVideoItem(item) ? 'video' : 'photos'" :size="44" />
			</div>

			<div class="kv-list">
				<div class="kv-row">
					<span class="kv-label">Item ID</span>
					<span class="kv-value">{{ item.id }}</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Filename</span>
					<span class="kv-value">{{ item.filename || '-' }}</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Captured</span>
					<div v-if="editingDate" class="inline-date-wrap">
						<div class="inline-date-editor">
							<input
								ref="dateInputRef"
								type="text"
								inputmode="numeric"
								class="input inline-date-input"
								:class="{ invalid: Boolean(dateValidation.error) }"
								:disabled="savingDate"
								@keydown.enter.prevent="saveEditDate"
								@keydown.esc.stop.prevent="cancelEditDate"
							/>
							<button
								class="btn btn-primary btn-sm"
								:disabled="savingDate || Boolean(dateValidation.error)"
								@click="saveEditDate"
							>
								<span v-if="savingDate" class="spinner" />
								<AppIcon v-else name="check" :size="13" />
							</button>
							<button
								class="btn btn-ghost btn-sm"
								:disabled="savingDate"
								@click="cancelEditDate"
							>
								<AppIcon name="close" :size="13" />
							</button>
						</div>
						<span v-if="dateValidation.error" class="inline-date-error">
							{{ dateValidation.error }}
						</span>
					</div>
					<span
						v-else
						class="kv-value kv-editable"
						title="Click to edit date & time"
						@click="startEditDate"
					>
						{{ formatTimestamp(item.timestamp) }}
						<AppIcon name="edit" :size="12" class="kv-edit-icon" />
					</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Dimensions</span>
					<span class="kv-value">
						{{ item.width && item.height ? `${item.width} × ${item.height}` : '-' }}
					</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Type &amp; Size</span>
					<span class="kv-value">
						{{ item.mime_type || 'unknown' }} · {{ formatBytes(item.size) }}
					</span>
				</div>
				<div class="kv-row">
					<span class="kv-label">Storage Quota</span>
					<span class="badge" :class="quotaInfo(item).cls">
						{{ quotaInfo(item).label }}
					</span>
				</div>
			</div>

			<div class="modal-actions">
				<button
					v-if="showSetCover && !isAlbumCover"
					class="btn btn-secondary"
					:disabled="settingCover"
					@click="emit('setCover', item)"
				>
					<span v-if="settingCover" class="spinner" />
					<AppIcon v-else name="photos" :size="15" />
					Set as Cover
				</button>
				<span v-else-if="showSetCover && isAlbumCover" class="badge badge-accent cover-pill">
					Album Cover
				</span>
				<button
					v-if="showAddToAlbum"
					class="btn btn-secondary"
					@click="emit('addToAlbum', item)"
				>
					<AppIcon name="albums" :size="15" />
					{{ selectedCount > 0 ? `Add to Album (${selectedCount})` : 'Add to Album' }}
				</button>
				<button class="btn btn-secondary" @click="emit('toggleFavorite', item)">
					<AppIcon :name="item.favorite ? 'star-filled' : 'star'" :size="15" />
					{{ item.favorite ? 'Favorited' : 'Favorite' }}
				</button>
				<button class="btn btn-danger" @click="emit('trash', item)">
					<AppIcon name="trash" :size="15" />
					Move to Trash
				</button>
			</div>
		</div>
	</div>
</template>

<style scoped>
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

.modal-preview img {
	width: 100%;
	height: 100%;
	object-fit: contain;
	background: var(--modal-img-bg);
}

.modal-video {
	width: 100%;
	height: 100%;
	object-fit: contain;
	background: var(--modal-img-bg);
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

.modal-actions {
	display: flex;
	align-items: center;
	justify-content: flex-end;
	gap: 10px;
	margin-top: 16px;
	padding-top: 14px;
	border-top: 1px solid var(--border-subtle);
	flex-wrap: wrap;
}

.cover-pill {
	margin-right: auto;
}
</style>
