<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { api, formatBytes } from '../api';
import type { BackupProgressEvent, BackupQueueItem, DeviceIdentity, SessionInfo } from '../types';
import AppIcon, { type IconName } from '../components/AppIcon.vue';

defineProps<{
	device: DeviceIdentity | null;
	tokens: SessionInfo | null;
}>();

const emit = defineEmits<{
	notify: [message: string];
}>();

const queue = ref<BackupQueueItem[]>([]);
const loading = ref(false);
const uploading = ref(false);
const paused = ref(false);
const stopConfirmOpen = ref(false);
const manualPath = ref('');
const isDragging = ref(false);
const error = ref<string | null>(null);
const itemProgress = ref<Record<number, BackupProgressEvent>>({});
const batchProgress = ref<BackupProgressEvent | null>(null);
const queueIndex = new Map<number, BackupQueueItem>();
const viewportRef = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const viewportHeight = ref(520);
const isScrolling = ref(false);
let scrollIdleTimer: ReturnType<typeof setTimeout> | null = null;
const ROW_HEIGHT = 60;
const OVERSCAN = 8;

let unlistenDragDrop: (() => void) | null = null;
let unlistenProgress: (() => void) | null = null;
let unlistenPaused: (() => void) | null = null;

type SortMode = 'natural' | 'natural-desc' | 'az' | 'za' | 'custom';

const SORT_STORAGE_KEY = 'gp-re:backup-sort-mode';
const loadSavedSortMode = (): SortMode => {
	try {
		const raw = localStorage.getItem(SORT_STORAGE_KEY);
		if (
			raw === 'natural' ||
			raw === 'natural-desc' ||
			raw === 'az' ||
			raw === 'za' ||
			raw === 'custom'
		) {
			return raw;
		}
	} catch {}
	return 'natural';
};

const sortMode = ref<SortMode>(loadSavedSortMode());
const naturalCollator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
const alphaCollator = new Intl.Collator(undefined, { numeric: false, sensitivity: 'base' });

const SORT_OPTIONS: Array<{
	value: Exclude<SortMode, 'custom'>;
	code: string;
	dir: 'down' | 'up';
	tooltip: string;
}> = [
	{ value: 'natural', code: '1-9', dir: 'down', tooltip: 'Natural (Windows Explorer)' },
	{ value: 'natural-desc', code: '1-9', dir: 'up', tooltip: 'Natural Reverse' },
	{ value: 'az', code: 'A-Z', dir: 'down', tooltip: 'Alphabetical' },
	{ value: 'za', code: 'A-Z', dir: 'up', tooltip: 'Reverse Alphabetical' },
];

const saveSortMode = (mode: SortMode) => {
	sortMode.value = mode;
	try {
		localStorage.setItem(SORT_STORAGE_KEY, mode);
	} catch {}
};

const fileName = (fullPath: string) => {
	const parts = fullPath.split(/[\\/]/);
	return parts[parts.length - 1] || fullPath;
};

const statusOrder = (status: string) => {
	if (status === 'uploading') return 0;
	if (status === 'pending') return 1;
	if (status === 'failed' || status === 'error') return 2;
	return 3;
};

const compareByMode = (a: BackupQueueItem, b: BackupQueueItem, mode: SortMode): number => {
	if (mode === 'custom') {
		const orderDiff = (a.sort_order ?? a.id) - (b.sort_order ?? b.id);
		if (orderDiff !== 0) return orderDiff;
		return a.id - b.id;
	}
	const na = fileName(a.local_path);
	const nb = fileName(b.local_path);
	if (mode === 'natural' || mode === 'natural-desc') {
		const cmp =
			naturalCollator.compare(na, nb) ||
			naturalCollator.compare(a.local_path, b.local_path) ||
			a.id - b.id;
		return mode === 'natural' ? cmp : -cmp;
	}
	const cmp =
		alphaCollator.compare(na, nb) ||
		alphaCollator.compare(a.local_path, b.local_path) ||
		a.id - b.id;
	return mode === 'az' ? cmp : -cmp;
};

const sortedQueue = computed(() => {
	const mode = sortMode.value;
	return [...queue.value].sort((a, b) => {
		const diff = statusOrder(a.status) - statusOrder(b.status);
		if (diff !== 0) return diff;
		return compareByMode(a, b, mode);
	});
});

const persistCurrentOrder = async () => {
	if (sortedQueue.value.length === 0) return;
	const ordered = sortedQueue.value;
	ordered.forEach((item, idx) => {
		item.sort_order = idx + 1;
	});
	try {
		await api.reorderBackupItems(ordered.map((i) => i.id));
	} catch (e) {
		emit('notify', `Failed to save queue order: ${String(e)}`);
	}
};

const setSortMode = async (mode: Exclude<SortMode, 'custom'>) => {
	saveSortMode(mode);
	await persistCurrentOrder();
};

const selectedIds = ref<Set<number>>(new Set());
const anchorId = ref<number | null>(null);

interface DragState {
	active: boolean;
	leadItem: BackupQueueItem;
	dragIds: Set<number>;
	bucketKey: number;
	insertIndex: number;
	startX: number;
	startY: number;
	pointerX: number;
	pointerY: number;
	offsetY: number;
	rowLeft: number;
	rowWidth: number;
	rowHeight: number;
}

const dragState = ref<DragState | null>(null);
let justDragged = false;
let autoScrollRaf: number | null = null;
let autoScrollVelocity = 0;

type DisplayRow =
	| { kind: 'item'; key: number; item: BackupQueueItem }
	| { kind: 'slot'; key: 'drag-slot'; count: number };

const displayQueue = computed<DisplayRow[]>(() => {
	const list = sortedQueue.value;
	const drag = dragState.value;
	if (!drag || !drag.active) {
		return list.map((item) => ({ kind: 'item', key: item.id, item }));
	}

	const rows: DisplayRow[] = [];
	const bucketItems: BackupQueueItem[] = [];
	let inserted = false;

	for (const item of list) {
		const key = statusOrder(item.status);
		if (key === drag.bucketKey) {
			if (!drag.dragIds.has(item.id)) {
				bucketItems.push(item);
			}
			continue;
		}
		if (!inserted && key > drag.bucketKey) {
			const clamped = Math.max(0, Math.min(drag.insertIndex, bucketItems.length));
			for (let i = 0; i < bucketItems.length; i++) {
				if (i === clamped) {
					rows.push({ kind: 'slot', key: 'drag-slot', count: drag.dragIds.size });
				}
				rows.push({ kind: 'item', key: bucketItems[i].id, item: bucketItems[i] });
			}
			if (clamped >= bucketItems.length) {
				rows.push({ kind: 'slot', key: 'drag-slot', count: drag.dragIds.size });
			}
			inserted = true;
		}
		rows.push({ kind: 'item', key: item.id, item });
	}

	if (!inserted) {
		const clamped = Math.max(0, Math.min(drag.insertIndex, bucketItems.length));
		for (let i = 0; i < bucketItems.length; i++) {
			if (i === clamped) {
				rows.push({ kind: 'slot', key: 'drag-slot', count: drag.dragIds.size });
			}
			rows.push({ kind: 'item', key: bucketItems[i].id, item: bucketItems[i] });
		}
		if (clamped >= bucketItems.length) {
			rows.push({ kind: 'slot', key: 'drag-slot', count: drag.dragIds.size });
		}
	}

	return rows;
});

const selectedCount = computed(() => selectedIds.value.size);
const allSelected = computed(
	() => sortedQueue.value.length > 0 && selectedIds.value.size === sortedQueue.value.length
);
const someSelected = computed(
	() => selectedIds.value.size > 0 && selectedIds.value.size < sortedQueue.value.length
);

const isSelected = (id: number) => selectedIds.value.has(id);

const pruneSelection = () => {
	const next = new Set<number>();
	for (const id of selectedIds.value) {
		if (queueIndex.has(id)) next.add(id);
	}
	selectedIds.value = next;
	if (anchorId.value !== null && !queueIndex.has(anchorId.value)) {
		anchorId.value = null;
	}
};

const toggleSelectAll = () => {
	if (allSelected.value) {
		selectedIds.value = new Set();
		anchorId.value = null;
	} else {
		selectedIds.value = new Set(sortedQueue.value.map((i) => i.id));
		anchorId.value = sortedQueue.value[0]?.id ?? null;
	}
};

const handleRowClick = (item: BackupQueueItem, event: MouseEvent) => {
	if (justDragged) return;
	const list = sortedQueue.value;
	const clickedIdx = list.findIndex((i) => i.id === item.id);
	if (clickedIdx < 0) return;

	const ctrl = event.ctrlKey || event.metaKey;
	const shift = event.shiftKey;

	if (shift && anchorId.value !== null) {
		const anchorIdx = list.findIndex((i) => i.id === anchorId.value);
		if (anchorIdx >= 0) {
			const lo = Math.min(anchorIdx, clickedIdx);
			const hi = Math.max(anchorIdx, clickedIdx);
			const next = ctrl ? new Set(selectedIds.value) : new Set<number>();
			for (let idx = lo; idx <= hi; idx++) {
				next.add(list[idx].id);
			}
			selectedIds.value = next;
			return;
		}
	}

	if (ctrl) {
		const next = new Set(selectedIds.value);
		if (next.has(item.id)) {
			next.delete(item.id);
		} else {
			next.add(item.id);
		}
		selectedIds.value = next;
		anchorId.value = item.id;
		return;
	}

	selectedIds.value = new Set([item.id]);
	anchorId.value = item.id;
};

const handleCheckboxToggle = (item: BackupQueueItem, event: MouseEvent) => {
	event.stopPropagation();
	if (event.shiftKey && anchorId.value !== null) {
		handleRowClick(item, event);
		return;
	}
	const next = new Set(selectedIds.value);
	if (next.has(item.id)) {
		next.delete(item.id);
	} else {
		next.add(item.id);
	}
	selectedIds.value = next;
	anchorId.value = item.id;
};

const movableGroup = (status: string) =>
	status === 'pending' || status === 'failed' || status === 'error';

const canMoveInDirection = (dir: 'up' | 'down'): boolean => {
	if (selectedIds.value.size === 0) return false;
	const buckets = new Map<number, BackupQueueItem[]>();
	for (const item of sortedQueue.value) {
		if (!movableGroup(item.status)) continue;
		const key = statusOrder(item.status);
		const arr = buckets.get(key) ?? [];
		arr.push(item);
		buckets.set(key, arr);
	}
	for (const arr of buckets.values()) {
		if (dir === 'up') {
			for (let i = 1; i < arr.length; i++) {
				if (selectedIds.value.has(arr[i].id) && !selectedIds.value.has(arr[i - 1].id)) {
					return true;
				}
			}
		} else {
			for (let i = 0; i < arr.length - 1; i++) {
				if (selectedIds.value.has(arr[i].id) && !selectedIds.value.has(arr[i + 1].id)) {
					return true;
				}
			}
		}
	}
	return false;
};

const canMoveUp = computed(() => canMoveInDirection('up'));
const canMoveDown = computed(() => canMoveInDirection('down'));

const selectedFailedIds = computed(() =>
	sortedQueue.value
		.filter((i) => selectedIds.value.has(i.id) && (i.status === 'failed' || i.status === 'error'))
		.map((i) => i.id)
);

const selectedRemovableIds = computed(() =>
	sortedQueue.value
		.filter((i) => selectedIds.value.has(i.id) && !(uploading.value && i.status === 'uploading'))
		.map((i) => i.id)
);

const applyMove = async (mode: 'top' | 'up' | 'down' | 'bottom') => {
	const buckets = new Map<number, BackupQueueItem[]>();
	for (const item of sortedQueue.value) {
		const key = statusOrder(item.status);
		const arr = buckets.get(key) ?? [];
		arr.push(item);
		buckets.set(key, arr);
	}

	const sel = selectedIds.value;
	for (const [key, arr] of buckets.entries()) {
		if (key !== 1 && key !== 2) continue;
		if (mode === 'top') {
			const picked = arr.filter((i) => sel.has(i.id));
			const rest = arr.filter((i) => !sel.has(i.id));
			buckets.set(key, [...picked, ...rest]);
		} else if (mode === 'bottom') {
			const rest = arr.filter((i) => !sel.has(i.id));
			const picked = arr.filter((i) => sel.has(i.id));
			buckets.set(key, [...rest, ...picked]);
		} else if (mode === 'up') {
			const next = [...arr];
			for (let i = 1; i < next.length; i++) {
				if (sel.has(next[i].id) && !sel.has(next[i - 1].id)) {
					[next[i - 1], next[i]] = [next[i], next[i - 1]];
				}
			}
			buckets.set(key, next);
		} else if (mode === 'down') {
			const next = [...arr];
			for (let i = next.length - 2; i >= 0; i--) {
				if (sel.has(next[i].id) && !sel.has(next[i + 1].id)) {
					[next[i + 1], next[i]] = [next[i], next[i + 1]];
				}
			}
			buckets.set(key, next);
		}
	}

	const ordered: BackupQueueItem[] = [];
	for (const key of [0, 1, 2, 3]) {
		const arr = buckets.get(key);
		if (arr) ordered.push(...arr);
	}
	ordered.forEach((item, idx) => {
		item.sort_order = idx + 1;
	});
	saveSortMode('custom');
	queue.value = [...ordered];
	rebuildQueueIndex();

	try {
		await api.reorderBackupItems(ordered.map((i) => i.id));
	} catch (e) {
		emit('notify', `Failed to save queue order: ${String(e)}`);
	}
};

const stopAutoScroll = () => {
	autoScrollVelocity = 0;
	if (autoScrollRaf !== null) {
		cancelAnimationFrame(autoScrollRaf);
		autoScrollRaf = null;
	}
};

const updateDragInsertIndex = (clientY: number) => {
	const drag = dragState.value;
	const vp = viewportRef.value;
	if (!drag || !drag.active || !vp) return;

	const rect = vp.getBoundingClientRect();
	const contentY = clientY - rect.top + vp.scrollTop;

	let beforeBucket = 0;
	let remainingInBucket = 0;
	for (const item of sortedQueue.value) {
		const key = statusOrder(item.status);
		if (key < drag.bucketKey) {
			beforeBucket++;
		} else if (key === drag.bucketKey && !drag.dragIds.has(item.id)) {
			remainingInBucket++;
		}
	}

	const relativeY = contentY - beforeBucket * ROW_HEIGHT;
	const idx = Math.max(0, Math.min(remainingInBucket, Math.floor(relativeY / ROW_HEIGHT)));
	if (drag.insertIndex !== idx) {
		drag.insertIndex = idx;
	}
};

const tickAutoScroll = () => {
	const vp = viewportRef.value;
	const drag = dragState.value;
	if (!vp || !drag || !drag.active || autoScrollVelocity === 0) {
		autoScrollRaf = null;
		return;
	}
	vp.scrollTop += autoScrollVelocity;
	scrollTop.value = vp.scrollTop;
	updateDragInsertIndex(drag.pointerY);
	autoScrollRaf = requestAnimationFrame(tickAutoScroll);
};

const updateAutoScroll = (clientY: number) => {
	const vp = viewportRef.value;
	if (!vp) {
		stopAutoScroll();
		return;
	}
	const rect = vp.getBoundingClientRect();
	const edge = 44;
	if (clientY < rect.top + edge) {
		const ratio = Math.min(1, (rect.top + edge - clientY) / edge);
		autoScrollVelocity = -Math.max(3, Math.round(ratio * 14));
	} else if (clientY > rect.bottom - edge) {
		const ratio = Math.min(1, (clientY - (rect.bottom - edge)) / edge);
		autoScrollVelocity = Math.max(3, Math.round(ratio * 14));
	} else {
		stopAutoScroll();
		return;
	}
	if (autoScrollRaf === null) {
		autoScrollRaf = requestAnimationFrame(tickAutoScroll);
	}
};

const detachDragListeners = () => {
	window.removeEventListener('pointermove', onDragPointerMove);
	window.removeEventListener('pointerup', onDragPointerUp);
	window.removeEventListener('pointercancel', onDragCancel);
	window.removeEventListener('keydown', onDragKeyDown);
	stopAutoScroll();
};

const onDragKeyDown = (event: KeyboardEvent) => {
	if (event.key === 'Escape') {
		onDragCancel();
	}
};

const onDragCancel = () => {
	detachDragListeners();
	dragState.value = null;
};

const onDragPointerMove = (event: PointerEvent) => {
	const drag = dragState.value;
	if (!drag) return;

	if (!drag.active) {
		const dist = Math.hypot(event.clientX - drag.startX, event.clientY - drag.startY);
		if (dist < 5) return;
		drag.active = true;
	}

	drag.pointerX = event.clientX;
	drag.pointerY = event.clientY;
	updateDragInsertIndex(event.clientY);
	updateAutoScroll(event.clientY);
};

const onDragPointerUp = async () => {
	const drag = dragState.value;
	detachDragListeners();
	if (!drag) return;

	if (!drag.active) {
		dragState.value = null;
		return;
	}

	justDragged = true;
	requestAnimationFrame(() => {
		justDragged = false;
	});

	const buckets = new Map<number, BackupQueueItem[]>();
	for (const item of sortedQueue.value) {
		const key = statusOrder(item.status);
		const arr = buckets.get(key) ?? [];
		arr.push(item);
		buckets.set(key, arr);
	}

	const bucketArr = buckets.get(drag.bucketKey) ?? [];
	const beforeOrder = bucketArr.map((i) => i.id);
	const draggedItems = bucketArr.filter((i) => drag.dragIds.has(i.id));
	const remaining = bucketArr.filter((i) => !drag.dragIds.has(i.id));
	const clamped = Math.max(0, Math.min(drag.insertIndex, remaining.length));
	const nextBucket = [
		...remaining.slice(0, clamped),
		...draggedItems,
		...remaining.slice(clamped),
	];
	buckets.set(drag.bucketKey, nextBucket);

	const changed = nextBucket.some((item, idx) => item.id !== beforeOrder[idx]);
	dragState.value = null;

	if (!changed) return;

	const ordered: BackupQueueItem[] = [];
	for (const key of [0, 1, 2, 3]) {
		const arr = buckets.get(key);
		if (arr) ordered.push(...arr);
	}
	ordered.forEach((item, idx) => {
		item.sort_order = idx + 1;
	});
	saveSortMode('custom');
	queue.value = [...ordered];
	rebuildQueueIndex();

	try {
		await api.reorderBackupItems(ordered.map((i) => i.id));
	} catch (e) {
		emit('notify', `Failed to save queue order: ${String(e)}`);
	}
};

const handleRowPointerDown = (item: BackupQueueItem, event: PointerEvent) => {
	if (event.button !== 0) return;
	if (!movableGroup(item.status)) return;
	const target = event.target as HTMLElement | null;
	if (target?.closest('input, button')) return;

	const rowEl = (event.currentTarget as HTMLElement | null)?.closest('.queue-item') as HTMLElement | null;
	const rect = rowEl?.getBoundingClientRect();
	const bucketKey = statusOrder(item.status);

	const dragIds = new Set<number>();
	if (selectedIds.value.has(item.id)) {
		for (const q of sortedQueue.value) {
			if (selectedIds.value.has(q.id) && statusOrder(q.status) === bucketKey) {
				dragIds.add(q.id);
			}
		}
	} else {
		dragIds.add(item.id);
	}

	let initialInsertIndex = 0;
	for (const q of sortedQueue.value) {
		if (q.id === item.id) break;
		if (statusOrder(q.status) === bucketKey && !dragIds.has(q.id)) {
			initialInsertIndex++;
		}
	}

	dragState.value = {
		active: false,
		leadItem: item,
		dragIds,
		bucketKey,
		insertIndex: initialInsertIndex,
		startX: event.clientX,
		startY: event.clientY,
		pointerX: event.clientX,
		pointerY: event.clientY,
		offsetY: rect ? event.clientY - rect.top : ROW_HEIGHT / 2,
		rowLeft: rect ? rect.left : 0,
		rowWidth: rect ? rect.width : 600,
		rowHeight: rect ? rect.height : 56,
	};

	window.addEventListener('pointermove', onDragPointerMove);
	window.addEventListener('pointerup', onDragPointerUp);
	window.addEventListener('pointercancel', onDragCancel);
	window.addEventListener('keydown', onDragKeyDown);
};

const handleRetrySelected = async () => {
	const ids = selectedFailedIds.value;
	if (ids.length === 0) return;
	try {
		const count = await api.retryBackupItems(ids);
		await loadQueue();
		if (count > 0) {
			emit('notify', `Reset ${count} selected item${count === 1 ? '' : 's'} to pending`);
		}
	} catch (e) {
		emit('notify', `Failed to retry selected items: ${String(e)}`);
	}
};

const handleRemoveSelected = async () => {
	const ids = selectedRemovableIds.value;
	if (ids.length === 0) return;
	const idSet = new Set(ids);
	try {
		const removed = await api.removeBackupItems(ids);
		queue.value = queue.value.filter((q) => !idSet.has(q.id));
		rebuildQueueIndex();
		pruneSelection();
		if (removed > 0) {
			emit('notify', `Removed ${removed} item${removed === 1 ? '' : 's'} from queue`);
		}
	} catch (e) {
		emit('notify', `Failed to remove selected items: ${String(e)}`);
	}
};

const visibleRange = computed(() => {
	const total = displayQueue.value.length;
	const start = Math.max(0, Math.floor(scrollTop.value / ROW_HEIGHT) - OVERSCAN);
	const count = Math.ceil(viewportHeight.value / ROW_HEIGHT) + OVERSCAN * 2;
	const end = Math.min(total, start + count);
	return { start, end, total };
});

const visibleQueue = computed(() =>
	displayQueue.value.slice(visibleRange.value.start, visibleRange.value.end)
);

const topSpacerHeight = computed(() => visibleRange.value.start * ROW_HEIGHT);
const bottomSpacerHeight = computed(
	() => Math.max(0, visibleRange.value.total - visibleRange.value.end) * ROW_HEIGHT
);

const handleViewportScroll = () => {
	isScrolling.value = true;
	if (scrollIdleTimer) clearTimeout(scrollIdleTimer);
	scrollIdleTimer = setTimeout(() => {
		isScrolling.value = false;
		scrollIdleTimer = null;
	}, 160);
	if (viewportRef.value) {
		scrollTop.value = viewportRef.value.scrollTop;
		viewportHeight.value = viewportRef.value.clientHeight || 520;
	}
};

const rebuildQueueIndex = () => {
	queueIndex.clear();
	for (const item of queue.value) {
		queueIndex.set(item.id, item);
	}
	pruneSelection();
};

const totalPercent = computed(() => {
	const bp = batchProgress.value;
	if (!bp) return 0;
	if (bp.total_bytes > 0) {
		return Math.min(100, Math.round((bp.total_bytes_sent / bp.total_bytes) * 100));
	}
	if (bp.total_files > 0) {
		return Math.min(100, Math.round((bp.completed_files / bp.total_files) * 100));
	}
	return 0;
});

const itemPercent = (id: number) => {
	const p = itemProgress.value[id];
	if (!p) return 0;
	if (p.status === 'uploaded') return 100;
	if (p.item_total_bytes > 0) {
		return Math.min(100, Math.round((p.item_bytes_sent / p.item_total_bytes) * 100));
	}
	return 0;
};

const formatBatchSpeed = (bps: number | undefined): string => {
	if (!bps || bps <= 0) return '';
	const mbps = (bps * 8) / 1_000_000;
	const mbs = bps / 1_048_576;
	return `${mbps.toFixed(1)} Mbps (${mbs.toFixed(1)} MB/s)`;
};

const formatItemSpeed = (bps: number | undefined): string => {
	if (!bps || bps <= 0) return '';
	if (bps >= 1_048_576) return `${(bps / 1_048_576).toFixed(1)} MB/s`;
	return `${Math.round(bps / 1024)} KB/s`;
};

const formatEta = (remainingBytes: number, bps: number | undefined): string => {
	if (!bps || bps <= 0 || remainingBytes <= 0) return '';
	const secs = Math.ceil(remainingBytes / bps);
	if (secs < 60) return `${secs}s left`;
	const mins = Math.floor(secs / 60);
	const remSecs = secs % 60;
	if (mins < 60) return `${mins}m ${remSecs}s left`;
	const hrs = Math.floor(mins / 60);
	return `${hrs}h ${mins % 60}m left`;
};

const stageLabel = (stage: string) => {
	if (stage?.startsWith('retrying:')) {
		const parts = stage.split(':');
		const attempt = parts[1] || '';
		const secs = parts[2] || '';
		return `Retry ${attempt} · ${secs}s`;
	}
	if (stage === 'fallback:http2') return 'HTTP/2 fallback';
	if (stage === 'hashing') return 'Hashing';
	if (stage === 'initiating') return 'Starting upload';
	if (stage === 'uploading') return 'Uploading';
	if (stage === 'committing') return 'Finalizing';
	if (stage === 'done') return 'Uploaded';
	if (stage === 'failed') return 'Failed';
	return 'Preparing';
};

const pendingCount = computed(() => queue.value.filter((q) => q.status === 'pending').length);
const resumablePendingCount = computed(
	() => queue.value.filter((q) => q.status === 'pending' && q.resumable).length
);
const nonResumableActiveItems = computed(() =>
	queue.value.filter((q) => {
		if (q.status !== 'uploading') return false;
		const p = itemProgress.value[q.id];
		return !p || !p.resumable;
	})
);
const failedCount = computed(() => queue.value.filter((q) => q.status === 'failed').length);
const finishedCount = computed(() => queue.value.filter((q) => q.status !== 'pending').length);

const loadQueue = async () => {
	loading.value = true;
	error.value = null;
	try {
		queue.value = await api.getBackupQueue();
		rebuildQueueIndex();
	} catch (e) {
		error.value = String(e);
	} finally {
		loading.value = false;
	}
};

const enqueuePaths = async (paths: string[]) => {
	if (paths.length === 0) return;
	try {
		const added = await api.queueBackup(paths);
		if (added > 0) {
			emit('notify', `Queued ${added} media file${added === 1 ? '' : 's'} for backup`);
			await loadQueue();
			if (sortMode.value !== 'custom') {
				await persistCurrentOrder();
			}
		} else {
			emit('notify', 'No supported image or video files found');
		}
	} catch (e) {
		error.value = String(e);
	}
};

const handleBrowseFiles = async () => {
	try {
		const paths = await api.pickBackupFiles();
		await enqueuePaths(paths);
	} catch (e) {
		error.value = String(e);
	}
};

const handleBrowseFolders = async () => {
	try {
		const paths = await api.pickBackupFolder();
		await enqueuePaths(paths);
	} catch (e) {
		error.value = String(e);
	}
};

const handleManualQueue = async () => {
	const trimmed = manualPath.value.trim();
	if (!trimmed) return;
	await enqueuePaths([trimmed]);
	manualPath.value = '';
};

const handleRemove = async (id: number) => {
	try {
		await api.removeBackupItem(id);
		queue.value = queue.value.filter((q) => q.id !== id);
		queueIndex.delete(id);
	} catch (e) {
		emit('notify', `Failed to remove item: ${String(e)}`);
	}
};

const handleStartUpload = async () => {
	uploading.value = true;
	paused.value = false;
	error.value = null;
	itemProgress.value = {};
	batchProgress.value = null;
	try {
		const res = await api.processBackupQueue();
		await loadQueue();
		if (res.paused) {
			paused.value = true;
			emit('notify', 'Backup stopped (resumable progress saved)');
		} else if (res.failed > 0 && res.uploaded === 0) {
			error.value = res.last_error || `${res.failed} upload(s) failed`;
			emit('notify', `Upload failed (${res.failed} item${res.failed === 1 ? '' : 's'})`);
		} else if (res.failed > 0) {
			emit('notify', `Uploaded ${res.uploaded}, failed ${res.failed}`);
		} else if (res.uploaded > 0) {
			emit(
				'notify',
				`Uploaded ${res.uploaded} item${res.uploaded === 1 ? '' : 's'} to Google Photos`
			);
		} else {
			emit('notify', 'No pending items to upload');
		}
	} catch (e) {
		error.value = String(e);
		emit('notify', `Upload failed: ${String(e)}`);
	} finally {
		uploading.value = false;
	}
};

const executeStop = async () => {
	stopConfirmOpen.value = false;
	if (uploading.value) {
		try {
			await api.pauseBackup();
			paused.value = true;
		} catch (e) {
			emit('notify', `Failed to stop backup: ${String(e)}`);
		}
	}
};

const handleRequestStop = async () => {
	if (!uploading.value) return;
	if (nonResumableActiveItems.value.length > 0) {
		stopConfirmOpen.value = true;
		return;
	}
	await executeStop();
};

const handleRetryFailed = async () => {
	try {
		const count = await api.retryFailedBackups();
		await loadQueue();
		if (count > 0) {
			emit('notify', `Reset ${count} failed item${count === 1 ? '' : 's'} to pending`);
		}
	} catch (e) {
		emit('notify', `Failed to retry items: ${String(e)}`);
	}
};

const handleClearFinished = async () => {
	try {
		const removed = await api.clearFinishedBackups();
		await loadQueue();
		if (removed > 0) {
			emit('notify', `Cleared ${removed} completed item${removed === 1 ? '' : 's'}`);
		}
	} catch (e) {
		emit('notify', `Failed to clear queue: ${String(e)}`);
	}
};

const itemStageKey = (item: BackupQueueItem): string => {
	if (item.status === 'uploaded' || item.status === 'completed') return 'done';
	if (item.status === 'failed' || item.status === 'error') return 'failed';
	if (item.status === 'uploading') {
		const raw = itemProgress.value[item.id]?.stage || 'starting';
		if (raw.startsWith('retrying:')) return 'retrying';
		if (raw.startsWith('fallback:')) return 'initiating';
		return raw;
	}
	return 'pending';
};

const statusBadgeLabel = (item: BackupQueueItem): string => {
	if (item.status === 'uploading') {
		return stageLabel(itemProgress.value[item.id]?.stage);
	}
	if (item.status === 'pending' && item.resumable) {
		return 'Resumable';
	}
	return item.status;
};

const statusBadgeClass = (item: BackupQueueItem): string => {
	if (item.status === 'pending' && item.resumable) {
		return 'badge-accent';
	}
	const key = itemStageKey(item);
	if (key === 'done') return 'badge-success';
	if (key === 'failed') return 'badge-danger';
	if (key === 'pending') return 'badge-neutral';
	return `badge-stage-${key}`;
};

const IMAGE_EXTS = new Set([
	'jpg',
	'jpeg',
	'png',
	'webp',
	'gif',
	'heic',
	'heif',
	'bmp',
	'tif',
	'tiff',
	'avif',
	'dng',
	'raw',
	'cr2',
	'nef',
	'arw',
]);

const VIDEO_EXTS = new Set([
	'mp4',
	'mov',
	'mkv',
	'webm',
	'avi',
	'm4v',
	'3gp',
	'3g2',
	'mts',
	'm2ts',
	'mpg',
	'mpeg',
	'wmv',
	'flv',
	'asf',
	'mmv',
	'mod',
	'tod',
]);

const fileKind = (fullPath: string): 'image' | 'video' | 'file' => {
	const name = fileName(fullPath);
	const dot = name.lastIndexOf('.');
	if (dot < 0) return 'file';
	const ext = name.slice(dot + 1).toLowerCase();
	if (IMAGE_EXTS.has(ext)) return 'image';
	if (VIDEO_EXTS.has(ext)) return 'video';
	return 'file';
};

const fileIconName = (fullPath: string): IconName => {
	const kind = fileKind(fullPath);
	if (kind === 'image') return 'photos';
	if (kind === 'video') return 'video';
	return 'file';
};

const parentFolder = (fullPath: string) => {
	const parts = fullPath.split(/[\\/]/).filter(Boolean);
	if (parts.length <= 1) return '';
	return parts[parts.length - 2];
};

onMounted(async () => {
	await loadQueue();
	try {
		uploading.value = await api.getBackupRunning();
	} catch {}
	try {
		unlistenProgress = await listen<BackupProgressEvent>('backup-progress', (event) => {
			const p = event.payload;
			batchProgress.value = p;
			if (p.status === 'uploading') {
				uploading.value = true;
				paused.value = false;
				itemProgress.value[p.item_id] = p;
			} else {
				delete itemProgress.value[p.item_id];
				if (p.stage === 'stopped') {
					paused.value = true;
					if (Object.keys(itemProgress.value).length === 0) {
						uploading.value = false;
					}
				} else if (p.total_files > 0 && p.completed_files >= p.total_files) {
					uploading.value = false;
				}
			}
			const existing = queueIndex.get(p.item_id);
			if (existing) {
				existing.status = p.status;
				if (typeof p.resumable === 'boolean') {
					existing.resumable = p.resumable;
				}
				if (p.error_message) {
					existing.error_message = p.error_message;
				}
			}
		});
	} catch {}
	try {
		unlistenPaused = await listen<boolean>('backup-paused', (event) => {
			paused.value = event.payload;
		});
	} catch {}
	try {
		const webview = getCurrentWebview();
		unlistenDragDrop = await webview.onDragDropEvent(async (event) => {
			if (event.payload.type === 'enter' || event.payload.type === 'over') {
				isDragging.value = true;
			} else if (event.payload.type === 'leave') {
				isDragging.value = false;
			} else if (event.payload.type === 'drop') {
				isDragging.value = false;
				await enqueuePaths(event.payload.paths);
			}
		});
	} catch {}
});

onUnmounted(() => {
	if (scrollIdleTimer) {
		clearTimeout(scrollIdleTimer);
		scrollIdleTimer = null;
	}
	detachDragListeners();
	if (unlistenProgress) {
		unlistenProgress();
		unlistenProgress = null;
	}
	if (unlistenPaused) {
		unlistenPaused();
		unlistenPaused = null;
	}
	if (unlistenDragDrop) {
		unlistenDragDrop();
		unlistenDragDrop = null;
	}
});
</script>

<template>
	<div class="upload-page">
		<div class="page-header">
			<div>
				<h2 class="page-title">Backup</h2>
				<p class="page-subtitle">
					Stage photos and videos into the local <span class="mono">backup_queue</span> for
					Original-Quality upload.
				</p>
			</div>

			<div class="header-actions">
				<button class="btn btn-secondary" :disabled="loading || uploading" @click="loadQueue">
					<AppIcon name="refresh" :size="15" />
					Refresh
				</button>
				<button class="btn btn-secondary" :disabled="uploading" @click="handleBrowseFiles">
					<AppIcon name="file" :size="15" />
					Browse Files...
				</button>
				<button class="btn btn-secondary" :disabled="uploading" @click="handleBrowseFolders">
					<AppIcon name="folder" :size="15" />
					Browse Folder...
				</button>
				<button
					v-if="uploading"
					class="btn btn-stop"
					@click="handleRequestStop"
				>
					<AppIcon name="stop" :size="14" />
					Stop
				</button>
				<button
					class="btn btn-primary"
					:disabled="uploading || pendingCount === 0 || !tokens"
					@click="handleStartUpload"
				>
					<span v-if="uploading" class="spinner" />
					<AppIcon
						v-else
						:name="paused || resumablePendingCount > 0 ? 'play' : 'upload'"
						:size="15"
					/>
					{{
						uploading
							? 'Uploading...'
							: paused || resumablePendingCount > 0
								? `Resume (${pendingCount})`
								: `Upload Now (${pendingCount})`
					}}
				</button>
			</div>
		</div>

		<div
			class="dropzone"
			:class="{ dragging: isDragging }"
			@click="handleBrowseFiles"
			@dragover.prevent="isDragging = true"
			@dragleave.prevent="isDragging = false"
			@drop.prevent="isDragging = false"
		>
			<div class="dropzone-icon">
				<AppIcon name="upload" :size="26" />
			</div>
			<h3>Drop photos, videos, or folders here to queue for backup</h3>
			<p>
				Folders are scanned recursively  non-image and non-video files are automatically skipped.
			</p>
		</div>

		<form class="card manual-row" @submit.prevent="handleManualQueue">
			<input
				v-model="manualPath"
				type="text"
				class="input"
				placeholder="Or paste a local file or folder path (e.g. C:\Users\You\Pictures)"
			/>
			<button type="submit" class="btn btn-secondary" :disabled="!manualPath.trim()">
				<AppIcon name="plus" :size="15" />
				Queue Path
			</button>
		</form>

		<div v-if="error" class="alert alert-error">
			<AppIcon name="alert" :size="16" />
			<span>{{ error }}</span>
		</div>

		<div
			v-if="batchProgress && (uploading || batchProgress.total_files > 0)"
			class="card progress-card"
		>
			<div class="progress-header">
				<div class="progress-title">
					Total Backup Progress · {{ batchProgress.completed_files }} /
					{{ batchProgress.total_files }}
					{{ batchProgress.total_files === 1 ? 'file' : 'files' }}
					<span v-if="paused" class="badge badge-warning" style="margin-left: 8px">Stopped</span>
				</div>
				<div class="progress-stats mono">
					<template v-if="uploading && !paused && (batchProgress.total_bytes_per_sec ?? 0) > 0">
						{{ formatBatchSpeed(batchProgress.total_bytes_per_sec) }}
						<template
							v-if="
								formatEta(
									batchProgress.total_bytes - batchProgress.total_bytes_sent,
									batchProgress.total_bytes_per_sec
								)
							"
						>
							·
							{{
								formatEta(
									batchProgress.total_bytes - batchProgress.total_bytes_sent,
									batchProgress.total_bytes_per_sec
								)
							}}
						</template>
						·
					</template>
					{{ formatBytes(batchProgress.total_bytes_sent) }} /
					{{ formatBytes(batchProgress.total_bytes) }} ({{ totalPercent }}%)
				</div>
			</div>
			<div class="progress-track">
				<div
					class="progress-fill"
					:class="{ paused, done: !uploading && totalPercent === 100 }"
					:style="{ width: `${totalPercent}%` }"
				/>
			</div>
		</div>

		<div class="card queue-card">
			<div class="card-header">
				<div>
					<div class="card-title">
						Backup Queue
						<span class="badge badge-neutral" style="margin-left: 8px"
							>{{ pendingCount }} pending</span
						>
					</div>
					<div class="card-desc">
						{{
							tokens
								? `Signed in as ${tokens.email || 'active account'} · Device: ${device?.model || 'Pixel'} (${device?.spoof || 'sailfish'})`
								: 'Sign in to upload queued items to Google Photos.'
						}}
					</div>
				</div>
				<div style="display: flex; gap: 8px; align-items: center">
					<button
						v-if="failedCount > 0"
						class="btn btn-secondary btn-sm"
						@click="handleRetryFailed"
					>
						Retry failed ({{ failedCount }})
					</button>
					<button
						v-if="finishedCount > 0"
						class="btn btn-ghost btn-sm"
						:disabled="uploading"
						@click="handleClearFinished"
					>
						Clear finished ({{ finishedCount }})
					</button>
				</div>
			</div>

			<div v-if="queue.length === 0" class="queue-empty">
				No files queued yet. Drop files above or click "Browse Files..." to get started.
			</div>

			<template v-else>
				<div class="queue-toolbar">
					<label class="queue-select-all">
						<input
							type="checkbox"
							class="queue-checkbox"
							:checked="allSelected"
							:indeterminate.prop="someSelected"
							@change="toggleSelectAll"
						/>
						<span>
							{{
								selectedCount > 0
									? `${selectedCount} selected`
									: `Select all (${sortedQueue.length})`
							}}
						</span>
					</label>

					<div class="queue-sort-bar" role="group" aria-label="Sort queue">
						<button
							v-for="opt in SORT_OPTIONS"
							:key="opt.value"
							type="button"
							class="sort-pill"
							:class="{ active: sortMode === opt.value }"
							:data-tooltip="opt.tooltip"
							:aria-label="opt.tooltip"
							@click="setSortMode(opt.value)"
						>
							<span class="sort-pill-code mono">{{ opt.code }}</span>
							<svg
								class="sort-pill-arrow"
								width="10"
								height="12"
								viewBox="0 0 10 12"
								fill="none"
								aria-hidden="true"
							>
								<path
									v-if="opt.dir === 'down'"
									d="M5 1V11M5 11L2 8M5 11L8 8"
									stroke="currentColor"
									stroke-width="1.5"
									stroke-linecap="round"
									stroke-linejoin="round"
								/>
								<path
									v-else
									d="M5 11V1M5 1L2 4M5 1L8 4"
									stroke="currentColor"
									stroke-width="1.5"
									stroke-linecap="round"
									stroke-linejoin="round"
								/>
							</svg>
						</button>
						<span
							v-if="sortMode === 'custom'"
							class="sort-pill active is-custom"
							data-tooltip="Custom (manually arranged)"
							aria-label="Custom (manually arranged)"
							aria-current="true"
						>
							<AppIcon name="grip" :size="12" />
							<span class="sort-pill-code mono">Custom</span>
						</span>
					</div>

					<div class="queue-toolbar-actions">
						<button
							class="btn btn-ghost btn-icon"
							data-tooltip="Move selected to top"
							aria-label="Move selected to top"
							:disabled="!canMoveUp"
							@click="applyMove('top')"
						>
							<AppIcon name="chevrons-up" :size="15" />
						</button>
						<button
							class="btn btn-ghost btn-icon"
							data-tooltip="Move selected up"
							aria-label="Move selected up"
							:disabled="!canMoveUp"
							@click="applyMove('up')"
						>
							<AppIcon name="arrow-up" :size="15" />
						</button>
						<button
							class="btn btn-ghost btn-icon"
							data-tooltip="Move selected down"
							aria-label="Move selected down"
							:disabled="!canMoveDown"
							@click="applyMove('down')"
						>
							<AppIcon name="arrow-down" :size="15" />
						</button>
						<button
							class="btn btn-ghost btn-icon"
							data-tooltip="Move selected to bottom"
							aria-label="Move selected to bottom"
							:disabled="!canMoveDown"
							@click="applyMove('bottom')"
						>
							<AppIcon name="chevrons-down" :size="15" />
						</button>
						<span class="toolbar-divider" />
						<button
							class="btn btn-ghost btn-icon"
							data-tooltip="Retry selected failed items"
							aria-label="Retry selected failed items"
							:disabled="selectedFailedIds.length === 0"
							@click="handleRetrySelected"
						>
							<AppIcon name="refresh" :size="15" />
						</button>
						<button
							class="btn btn-ghost btn-icon btn-icon-danger"
							data-tooltip="Remove selected from queue"
							data-tooltip-align="right"
							aria-label="Remove selected from queue"
							:disabled="selectedRemovableIds.length === 0"
							@click="handleRemoveSelected"
						>
							<AppIcon name="trash" :size="15" />
						</button>
					</div>
				</div>

				<div
					ref="viewportRef"
					class="queue-viewport"
					:class="{ 'is-dragging-list': dragState?.active }"
					@scroll.passive="handleViewportScroll"
				>
					<TransitionGroup
						:name="isScrolling ? undefined : 'queue-list'"
						:css="!isScrolling"
						tag="div"
						class="queue-list"
						:style="{ paddingTop: `${topSpacerHeight}px`, paddingBottom: `${bottomSpacerHeight}px` }"
					>
						<template v-for="entry in visibleQueue" :key="entry.key">
							<div v-if="entry.kind === 'slot'" class="queue-drop-slot">
								<span>
									{{
										entry.count > 1
											? `Drop ${entry.count} items here`
											: 'Drop here'
									}}
								</span>
							</div>
							<div
								v-else
								class="queue-item"
								:class="{
									'is-active': entry.item.status === 'uploading' && itemProgress[entry.item.id],
									'is-selected': isSelected(entry.item.id),
									'is-draggable': movableGroup(entry.item.status),
								}"
								:style="
									entry.item.status === 'uploading' && itemProgress[entry.item.id]
										? { '--p': `${itemPercent(entry.item.id)}%` }
										: undefined
								"
								@pointerdown="handleRowPointerDown(entry.item, $event)"
								@click="handleRowClick(entry.item, $event)"
							>
								<div
									v-if="entry.item.status === 'uploading' && itemProgress[entry.item.id]"
									class="queue-item-fill"
									:class="paused ? 'stage-paused' : `stage-${itemStageKey(entry.item)}`"
								/>
								<div class="queue-item-row">
									<span
										class="queue-drag-handle"
										:class="{ 'is-disabled': !movableGroup(entry.item.status) }"
										:title="movableGroup(entry.item.status) ? 'Drag to reorder' : ''"
									>
										<AppIcon name="grip" :size="14" />
									</span>
									<input
										type="checkbox"
										class="queue-checkbox"
										:checked="isSelected(entry.item.id)"
										@click="handleCheckboxToggle(entry.item, $event)"
									/>
									<div class="queue-item-icon" :class="`kind-${fileKind(entry.item.local_path)}`">
										<AppIcon :name="fileIconName(entry.item.local_path)" :size="16" />
									</div>
									<div class="queue-item-info">
										<div class="queue-item-filename" :title="entry.item.local_path">
											{{ fileName(entry.item.local_path) }}
										</div>
										<div class="queue-item-sub">
											<span
												v-if="parentFolder(entry.item.local_path)"
												class="queue-item-folder"
												:title="entry.item.local_path"
											>
												<AppIcon name="folder" :size="12" />
												{{ parentFolder(entry.item.local_path) }}
											</span>
											<span
												v-if="entry.item.status === 'uploading' && itemProgress[entry.item.id]"
												class="queue-item-live mono"
											>
												{{ formatBytes(itemProgress[entry.item.id]?.item_bytes_sent) }} /
												{{ formatBytes(itemProgress[entry.item.id]?.item_total_bytes) }} ·
												{{ itemPercent(entry.item.id) }}%<template
													v-if="(itemProgress[entry.item.id]?.item_bytes_per_sec ?? 0) > 0"
												>
													· {{ formatItemSpeed(itemProgress[entry.item.id]?.item_bytes_per_sec) }}
												</template>
											</span>
										</div>
										<div
											v-if="entry.item.error_message"
											class="queue-item-error"
											:title="entry.item.error_message"
										>
											{{ entry.item.error_message }}
										</div>
									</div>
									<span class="queue-item-size mono">{{ formatBytes(entry.item.file_size) }}</span>
									<span class="badge" :class="statusBadgeClass(entry.item)">{{
										statusBadgeLabel(entry.item)
									}}</span>
									<button
										class="btn btn-ghost btn-icon"
										title="Remove from queue"
										:disabled="uploading && entry.item.status === 'uploading'"
										@click.stop="handleRemove(entry.item.id)"
									>
										<AppIcon name="close" :size="14" />
									</button>
								</div>
							</div>
						</template>
					</TransitionGroup>
				</div>

				<Teleport to="body">
					<div
						v-if="dragState?.active"
						class="queue-drag-ghost"
						:style="{
							left: `${dragState.rowLeft}px`,
							top: `${dragState.pointerY - dragState.offsetY}px`,
							width: `${dragState.rowWidth}px`,
							minHeight: `${dragState.rowHeight}px`,
						}"
					>
						<div class="queue-item-row">
							<span class="queue-drag-handle is-grabbing">
								<AppIcon name="grip" :size="14" />
							</span>
							<div
								class="queue-item-icon"
								:class="`kind-${fileKind(dragState.leadItem.local_path)}`"
							>
								<AppIcon :name="fileIconName(dragState.leadItem.local_path)" :size="16" />
							</div>
							<div class="queue-item-info">
								<div class="queue-item-filename">
									{{ fileName(dragState.leadItem.local_path) }}
								</div>
								<div class="queue-item-sub">
									<span
										v-if="parentFolder(dragState.leadItem.local_path)"
										class="queue-item-folder"
									>
										<AppIcon name="folder" :size="12" />
										{{ parentFolder(dragState.leadItem.local_path) }}
									</span>
								</div>
							</div>
							<span v-if="dragState.dragIds.size > 1" class="badge badge-accent">
								+{{ dragState.dragIds.size - 1 }} more
							</span>
							<span class="queue-item-size mono">{{
								formatBytes(dragState.leadItem.file_size)
							}}</span>
							<span class="badge" :class="statusBadgeClass(dragState.leadItem)">{{
								statusBadgeLabel(dragState.leadItem)
							}}</span>
						</div>
					</div>
				</Teleport>

				<Teleport to="body">
					<div
						v-if="stopConfirmOpen"
						class="stop-modal-backdrop"
						@click.self="stopConfirmOpen = false"
					>
						<div class="stop-modal card" role="dialog" aria-modal="true" aria-labelledby="stop-modal-title">
							<div class="stop-modal-header">
								<div class="stop-modal-icon">
									<AppIcon name="alert" :size="18" />
								</div>
								<div>
									<h3 id="stop-modal-title" class="stop-modal-title">Stop active backup?</h3>
									<p class="stop-modal-desc">
										{{ nonResumableActiveItems.length }} active
										{{ nonResumableActiveItems.length === 1 ? 'file is' : 'files are' }} still
										preparing or hashing and cannot resume from partial progress. Any files already
										uploading will keep their resumable progress.
									</p>
								</div>
							</div>
							<ul v-if="nonResumableActiveItems.length > 0" class="stop-modal-list">
								<li v-for="item in nonResumableActiveItems.slice(0, 5)" :key="item.id">
									<span class="stop-modal-file">{{ fileName(item.local_path) }}</span>
									<span class="badge" :class="statusBadgeClass(item)">{{
										statusBadgeLabel(item)
									}}</span>
								</li>
								<li v-if="nonResumableActiveItems.length > 5" class="stop-modal-more">
									+{{ nonResumableActiveItems.length - 5 }} more
								</li>
							</ul>
							<div class="stop-modal-actions">
								<button
									type="button"
									class="btn btn-secondary"
									@click="stopConfirmOpen = false"
								>
									Keep Uploading
								</button>
								<button type="button" class="btn btn-danger" @click="executeStop">
									<AppIcon name="stop" :size="14" />
									Stop Anyway
								</button>
							</div>
						</div>
					</div>
				</Teleport>
			</template>
		</div>
	</div>
</template>

<style scoped>
.upload-page {
	max-width: 880px;
}

.btn-stop {
	background: var(--danger-soft);
	color: var(--danger);
	border: 1px solid var(--danger);
}

.btn-stop:hover {
	background: var(--danger);
	color: #fff;
}

.stop-modal-backdrop {
	position: fixed;
	inset: 0;
	z-index: 1500;
	display: flex;
	align-items: center;
	justify-content: center;
	padding: 20px;
	background: rgba(0, 0, 0, 0.55);
	backdrop-filter: blur(2px);
}

.stop-modal {
	width: 100%;
	max-width: 440px;
	padding: 20px;
	box-shadow: 0 20px 48px rgba(0, 0, 0, 0.4);
}

.stop-modal-header {
	display: flex;
	align-items: flex-start;
	gap: 12px;
	margin-bottom: 14px;
}

.stop-modal-icon {
	width: 36px;
	height: 36px;
	border-radius: 10px;
	background: var(--warning-soft);
	color: var(--warning);
	display: flex;
	align-items: center;
	justify-content: center;
	flex-shrink: 0;
}

.stop-modal-title {
	font-size: 15px;
	font-weight: 600;
	color: var(--text-primary);
	margin-bottom: 4px;
}

.stop-modal-desc {
	font-size: 12.5px;
	line-height: 1.45;
	color: var(--text-secondary);
}

.stop-modal-list {
	list-style: none;
	margin: 0 0 16px;
	padding: 8px 10px;
	border-radius: var(--radius-sm);
	background: var(--bg-elevated);
	border: 1px solid var(--border-subtle);
	display: flex;
	flex-direction: column;
	gap: 6px;
}

.stop-modal-list li {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 8px;
	font-size: 12px;
}

.stop-modal-file {
	color: var(--text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
	min-width: 0;
}

.stop-modal-more {
	color: var(--text-muted);
	font-size: 11.5px;
}

.stop-modal-actions {
	display: flex;
	justify-content: flex-end;
	gap: 8px;
}

.dropzone {
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: center;
	text-align: center;
	padding: 36px 24px;
	border-radius: var(--radius-lg);
	border: 2px dashed var(--border-strong);
	background: var(--bg-surface);
	cursor: pointer;
	transition:
		border-color 0.15s,
		background 0.15s;
	margin-bottom: 16px;
}

.dropzone:hover,
.dropzone.dragging {
	border-color: var(--accent);
	background: var(--accent-soft);
}

.dropzone-icon {
	width: 52px;
	height: 52px;
	border-radius: 14px;
	background: var(--bg-elevated);
	color: var(--accent-text);
	display: flex;
	align-items: center;
	justify-content: center;
	margin-bottom: 12px;
}

.dropzone h3 {
	font-size: 15.5px;
	font-weight: 600;
	color: var(--text-primary);
	margin-bottom: 4px;
}

.dropzone p {
	font-size: 13px;
	color: var(--text-secondary);
}

.manual-row {
	display: flex;
	align-items: center;
	gap: 10px;
	padding: 14px 16px;
	margin-bottom: 16px;
}

.queue-card {
	padding: 18px 20px;
}

.queue-empty {
	padding: 28px 16px;
	text-align: center;
	color: var(--text-muted);
	font-size: 13px;
}

.queue-toolbar {
	display: flex;
	align-items: center;
	gap: 12px;
	flex-wrap: wrap;
	padding: 8px 10px;
	margin-bottom: 6px;
	border-radius: var(--radius-sm);
	background: var(--bg-elevated);
	border: 1px solid var(--border-subtle);
}

.queue-select-all {
	display: inline-flex;
	align-items: center;
	gap: 8px;
	font-size: 12.5px;
	font-weight: 500;
	color: var(--text-secondary);
	cursor: pointer;
	user-select: none;
	flex-shrink: 0;
}

.queue-sort-bar {
	display: inline-flex;
	align-items: center;
	gap: 3px;
	padding: 3px;
	border-radius: 8px;
	background: var(--bg-surface);
	border: 1px solid var(--border-subtle);
}

.sort-pill {
	position: relative;
	appearance: none;
	border: none;
	background: transparent;
	color: var(--text-secondary);
	display: inline-flex;
	align-items: center;
	justify-content: center;
	gap: 3px;
	height: 26px;
	padding: 0 7px;
	border-radius: 6px;
	cursor: pointer;
	white-space: nowrap;
	transition:
		background-color 0.15s ease,
		color 0.15s ease;
}

.sort-pill-code {
	font-size: 11px;
	font-weight: 500;
	line-height: 1;
	letter-spacing: -0.02em;
}

.sort-pill-arrow {
	flex-shrink: 0;
}

.sort-pill:hover:not(.active):not(.is-custom) {
	background: var(--bg-hover);
	color: var(--text-primary);
}

.sort-pill.active {
	background: var(--accent-soft);
	color: var(--accent-text);
}

.sort-pill.active .sort-pill-code {
	font-weight: 700;
}

.sort-pill.is-custom {
	cursor: default;
	user-select: none;
	padding: 0 8px 0 6px;
}

.queue-toolbar [data-tooltip] {
	position: relative;
}

.queue-toolbar [data-tooltip]::after {
	content: attr(data-tooltip);
	position: absolute;
	left: 50%;
	bottom: calc(100% + 8px);
	transform: translateX(-50%) translateY(4px);
	padding: 4px 8px;
	border-radius: 6px;
	background: var(--bg-elevated);
	border: 1px solid var(--border-strong);
	color: var(--text-primary);
	font-family: var(--font-sans, inherit);
	font-size: 11px;
	font-weight: 500;
	line-height: 1.3;
	white-space: nowrap;
	box-shadow: 0 6px 18px rgba(0, 0, 0, 0.28);
	pointer-events: none;
	opacity: 0;
	z-index: 50;
	transition:
		opacity 0.14s ease,
		transform 0.14s ease;
}

.queue-toolbar [data-tooltip][data-tooltip-align='right']::after {
	left: auto;
	right: 0;
	transform: translateY(4px);
}

.queue-toolbar [data-tooltip]:hover::after,
.queue-toolbar [data-tooltip]:focus-visible::after {
	opacity: 1;
	transform: translateX(-50%) translateY(0);
}

.queue-toolbar [data-tooltip][data-tooltip-align='right']:hover::after,
.queue-toolbar [data-tooltip][data-tooltip-align='right']:focus-visible::after {
	opacity: 1;
	transform: translateY(0);
}

.queue-checkbox {
	width: 15px;
	height: 15px;
	accent-color: var(--accent);
	cursor: pointer;
	flex-shrink: 0;
}

.queue-toolbar-actions {
	display: flex;
	align-items: center;
	gap: 4px;
	margin-left: auto;
}

.toolbar-divider {
	width: 1px;
	height: 18px;
	background: var(--border-strong);
	margin: 0 4px;
}

.btn-icon-danger:not(:disabled) {
	color: var(--danger);
}

.btn-icon-danger:not(:disabled):hover {
	background: var(--danger-soft);
}

.queue-viewport {
	max-height: 520px;
	overflow-y: auto;
	overflow-anchor: none;
	contain: layout style;
}

.queue-viewport.is-dragging-list {
	cursor: grabbing;
}

.queue-list {
	display: flex;
	flex-direction: column;
	gap: 4px;
}

.queue-drop-slot {
	display: flex;
	align-items: center;
	justify-content: center;
	height: 56px;
	box-sizing: border-box;
	padding: 8px 10px;
	border-radius: var(--radius-sm);
	border: 2px dashed var(--accent);
	background: var(--accent-soft);
	color: var(--accent-text);
	font-size: 12px;
	font-weight: 600;
	letter-spacing: 0.01em;
	user-select: none;
}

.queue-drag-handle {
	display: inline-flex;
	align-items: center;
	justify-content: center;
	color: var(--text-muted);
	opacity: 0.45;
	cursor: grab;
	flex-shrink: 0;
	transition: opacity 0.15s ease, color 0.15s ease;
}

.queue-item.is-draggable:hover .queue-drag-handle {
	opacity: 0.9;
	color: var(--text-secondary);
}

.queue-drag-handle.is-disabled {
	opacity: 0.15;
	cursor: default;
}

.queue-drag-handle.is-grabbing {
	opacity: 1;
	color: var(--accent-text);
	cursor: grabbing;
}

.queue-drag-ghost {
	position: fixed;
	z-index: 1200;
	display: flex;
	align-items: center;
	padding: 8px 10px;
	border-radius: var(--radius-sm);
	background: var(--bg-surface);
	border: 1px solid var(--accent);
	box-shadow: 0 14px 32px rgba(0, 0, 0, 0.34);
	pointer-events: none;
	user-select: none;
	transform: scale(1.015);
	opacity: 0.96;
}

.queue-item {
	position: relative;
	display: flex;
	align-items: center;
	height: 56px;
	box-sizing: border-box;
	padding: 8px 10px;
	border-radius: var(--radius-sm);
	border: 1px solid transparent;
	border-bottom-color: var(--border-subtle);
	overflow: hidden;
	cursor: pointer;
	user-select: none;
	transition:
		--p 0.2s ease,
		background-color 0.2s ease,
		border-color 0.2s ease;
}

.queue-item:hover {
	background: var(--bg-hover);
}

.queue-item.is-selected {
	background: var(--accent-soft);
	border-color: var(--accent);
}

.queue-item.is-active {
	background: var(--bg-elevated);
	border-color: var(--border-strong);
}

.queue-item.is-active.is-selected {
	border-color: var(--accent);
}

.queue-item-fill {
	position: absolute;
	inset: 0 auto 0 0;
	width: var(--p, 0%);
	z-index: 0;
	background: var(--accent-soft);
	border-bottom: 2px solid var(--accent);
	transition:
		background-color 0.2s ease,
		border-color 0.2s ease;
	pointer-events: none;
}

.queue-item-fill.stage-starting {
	background: var(--stage-starting-soft);
	border-bottom-color: var(--stage-starting);
}

.queue-item-fill.stage-hashing {
	background: var(--stage-hashing-soft);
	border-bottom-color: var(--stage-hashing);
}

.queue-item-fill.stage-initiating {
	background: var(--stage-initiating-soft);
	border-bottom-color: var(--stage-initiating);
}

.queue-item-fill.stage-uploading {
	background: var(--accent-soft);
	border-bottom-color: var(--accent);
}

.queue-item-fill.stage-committing {
	background: var(--stage-committing-soft);
	border-bottom-color: var(--stage-committing);
}

.queue-item-fill.stage-done {
	background: var(--success-soft);
	border-bottom-color: var(--success);
}

.queue-item-fill.stage-failed {
	background: var(--danger-soft);
	border-bottom-color: var(--danger);
}

.queue-item-fill.stage-paused,
.queue-item-fill.stage-retrying {
	background: var(--warning-soft);
	border-bottom-color: var(--warning);
}

.queue-item-row {
	position: relative;
	z-index: 1;
	display: flex;
	align-items: center;
	gap: 12px;
	width: 100%;
}

.queue-item:last-child {
	border-bottom-color: transparent;
}

.queue-item-icon {
	width: 34px;
	height: 34px;
	border-radius: var(--radius-sm);
	background: var(--bg-elevated);
	color: var(--text-secondary);
	display: flex;
	align-items: center;
	justify-content: center;
	flex-shrink: 0;
}

.queue-item-icon.kind-image {
	background: var(--accent-soft);
	color: var(--accent-text);
}

.queue-item-icon.kind-video {
	background: var(--stage-committing-soft);
	color: var(--stage-committing-text);
}

.queue-item-info {
	min-width: 0;
	flex: 1;
}

.queue-item-filename {
	font-size: 13.5px;
	font-weight: 600;
	color: var(--text-primary);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.queue-item-sub {
	display: flex;
	align-items: center;
	gap: 10px;
	margin-top: 2px;
	font-size: 11.5px;
	color: var(--text-muted);
}

.queue-item-folder {
	display: inline-flex;
	align-items: center;
	gap: 4px;
	min-width: 0;
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.queue-item-live {
	color: var(--text-secondary);
	font-weight: 500;
	white-space: nowrap;
}

.queue-item-error {
	font-size: 11.5px;
	color: var(--danger);
	margin-top: 2px;
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.queue-item-size {
	font-size: 12px;
	color: var(--text-secondary);
	white-space: nowrap;
}

.queue-list-move {
	transition: transform 0.28s cubic-bezier(0.22, 1, 0.36, 1);
}

.queue-list-enter-active,
.queue-list-leave-active {
	transition:
		opacity 0.2s ease,
		transform 0.2s ease;
}

.queue-list-enter-from {
	opacity: 0;
	transform: translateY(-6px);
}

.queue-list-leave-to {
	opacity: 0;
	transform: translateX(18px);
}

.progress-card {
	padding: 16px 20px;
	margin-bottom: 16px;
}

.progress-header {
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 12px;
	margin-bottom: 10px;
}

.progress-title {
	font-size: 13.5px;
	font-weight: 600;
	color: var(--text-primary);
}

.progress-stats {
	font-size: 12px;
	color: var(--text-secondary);
}

.progress-bar {
	position: relative;
	width: 100%;
	border-radius: 999px;
	background: var(--bg-elevated);
	overflow: hidden;
	transition: --p 0.2s ease;
}

.progress-track {
	width: 100%;
	height: 8px;
	border-radius: 999px;
	background: var(--bg-elevated);
	overflow: hidden;
}

.progress-fill {
	height: 100%;
	border-radius: 999px;
	background: var(--accent);
	transition:
		width 0.2s ease,
		background-color 0.2s ease;
}

.progress-fill.paused {
	background: var(--warning);
}

.progress-fill.done,
.progress-fill-overlay.stage-done {
	background: var(--success);
}

.progress-fill.failed,
.progress-fill-overlay.stage-failed {
	background: var(--danger);
}

.progress-fill-overlay {
	position: absolute;
	inset: 0 auto 0 0;
	width: var(--p, 0%);
	border-radius: 999px;
	background: var(--accent);
	transition: background-color 0.2s ease;
	pointer-events: none;
}

.progress-fill-overlay.stage-starting {
	background: var(--stage-starting);
}

.progress-fill-overlay.stage-hashing {
	background: var(--stage-hashing);
}

.progress-fill-overlay.stage-initiating {
	background: var(--stage-initiating);
}

.progress-fill-overlay.stage-uploading {
	background: var(--accent);
}

.progress-fill-overlay.stage-committing {
	background: var(--stage-committing);
}

.badge-stage-starting {
	background: var(--stage-starting-soft);
	color: var(--stage-starting-text);
}

.badge-stage-hashing {
	background: var(--stage-hashing-soft);
	color: var(--stage-hashing-text);
}

.badge-stage-initiating {
	background: var(--stage-initiating-soft);
	color: var(--stage-initiating-text);
}

.badge-stage-uploading {
	background: var(--accent-soft);
	color: var(--accent-text);
}

.badge-stage-committing {
	background: var(--stage-committing-soft);
	color: var(--stage-committing-text);
}

.badge-stage-retrying {
	background: var(--warning-soft);
	color: var(--warning);
}

.item-progress-meta {
	position: relative;
	z-index: 1;
	display: flex;
	align-items: center;
	justify-content: space-between;
	gap: 8px;
	width: 100%;
	padding: 2px 16px;
	font-size: 11.5px;
	font-weight: 600;
	white-space: nowrap;
	background: linear-gradient(
		to right,
		var(--progress-fill-text) var(--p, 0%),
		var(--text-secondary) var(--p, 0%)
	);
	-webkit-background-clip: text;
	background-clip: text;
	color: transparent;
}
</style>
