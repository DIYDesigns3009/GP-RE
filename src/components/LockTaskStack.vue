<script setup lang="ts">
import { computed, ref } from 'vue';
import type { SanitizedTaskStatus } from '../types';

const props = defineProps<{
	tasks: SanitizedTaskStatus[];
}>();

const activeIndex = ref(0);

const ordered = computed(() => {
	const list = props.tasks;
	if (list.length === 0) return [];
	const start = ((activeIndex.value % list.length) + list.length) % list.length;
	return [...list.slice(start), ...list.slice(0, start)];
});

const visible = computed(() => ordered.value.slice(0, 3));
const moreCount = computed(() => Math.max(0, props.tasks.length - 3));

const STACK_STYLE = [
	{ ty: 0, scale: 1, opacity: 1, z: 30 },
	{ ty: -12, scale: 0.95, opacity: 0.78, z: 20 },
	{ ty: -22, scale: 0.9, opacity: 0.52, z: 10 }
];

function styleFor(index: number): Record<string, string> {
	const s = STACK_STYLE[index] ?? STACK_STYLE[2];
	return {
		transform: `translateY(${s.ty}px) scale(${s.scale})`,
		opacity: String(s.opacity),
		zIndex: String(s.z)
	};
}

function onWheel(event: WheelEvent): void {
	if (props.tasks.length <= 1) return;
	event.preventDefault();
	const dir = event.deltaY > 0 ? 1 : -1;
	activeIndex.value = (activeIndex.value + dir + props.tasks.length) % props.tasks.length;
}

function statusClass(status: string): string {
	if (status === 'completed') return 'done';
	if (status === 'error') return 'error';
	if (status === 'paused') return 'paused';
	return 'running';
}

function speedText(bps: number | null): string {
	if (bps === null || bps <= 0) return '';
	if (bps >= 1e9) return `${(bps / 1e9).toFixed(1)} GB/s`;
	if (bps >= 1e6) return `${(bps / 1e6).toFixed(1)} MB/s`;
	if (bps >= 1e3) return `${(bps / 1e3).toFixed(1)} KB/s`;
	return `${Math.round(bps)} B/s`;
}

function etaText(sec: number | null): string {
	if (sec === null || sec <= 0) return '';
	if (sec < 60) return `ETA ${Math.ceil(sec)}s`;
	const m = Math.floor(sec / 60);
	const s = Math.ceil(sec % 60);
	return `ETA ${m}m ${s}s`;
}

function kindGlyph(kind: string): string {
	if (kind === 'sync') return 'M4 12a8 8 0 0 1 13.7-5.6M20 12a8 8 0 0 1-13.7 5.6M17 3v4h-4M7 21v-4h4';
	return 'M12 3v12m0 0 4-4m-4 4-4-4M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2';
}
</script>

<template>
	<div v-if="tasks.length > 0" class="lock-task-deck" @wheel="onWheel">
		<div class="deck-hint">Unlock to manage tasks</div>
		<div class="deck-stack">
			<div
				v-for="(task, index) in visible"
				:key="task.id"
				class="task-card"
				:class="statusClass(task.status)"
				:style="styleFor(index)"
			>
				<div class="card-head">
					<svg class="task-glyph" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
						<path :d="kindGlyph(task.kind)" />
					</svg>
					<div class="card-title">{{ task.title }}</div>
					<div class="card-status">{{ task.status }}</div>
				</div>
				<div class="card-progress">
					<div class="progress-track">
						<div class="progress-fill" :style="{ width: `${Math.min(100, Math.max(0, task.progress_pct))}%` }" />
					</div>
					<div class="progress-label">{{ Math.round(task.progress_pct) }}%</div>
				</div>
				<div class="card-meta">
					<span v-if="task.total_items > 0">{{ task.completed_items }} / {{ task.total_items }}</span>
					<span v-if="speedText(task.speed_bps)">{{ speedText(task.speed_bps) }}</span>
					<span v-if="etaText(task.eta_sec)">{{ etaText(task.eta_sec) }}</span>
				</div>
				<div v-if="task.message" class="card-message">{{ task.message }}</div>
				<div v-if="task.error_code" class="card-error">{{ task.error_code }}</div>
			</div>
			<div v-if="moreCount > 0" class="task-card more-pill" :style="styleFor(3)">
				+{{ moreCount }} more
			</div>
		</div>
	</div>
</template>

<style scoped>
.lock-task-deck {
	position: fixed;
	right: 20px;
	bottom: 20px;
	max-width: 380px;
	width: min(380px, calc(100vw - 32px));
	z-index: 900;
}

.deck-hint {
	position: absolute;
	top: -26px;
	right: 4px;
	font-size: 10.5px;
	letter-spacing: 0.08em;
	text-transform: uppercase;
	color: rgba(226, 232, 255, 0.55);
	background: rgba(17, 20, 32, 0.6);
	backdrop-filter: blur(18px);
	padding: 3px 10px;
	border-radius: 999px;
	border: 1px solid rgba(255, 255, 255, 0.08);
	opacity: 0;
	transition: opacity 300ms ease;
	pointer-events: none;
}

.lock-task-deck:hover .deck-hint {
	opacity: 1;
}

.deck-stack {
	position: relative;
	min-height: 96px;
}

.task-card {
	position: absolute;
	bottom: 0;
	right: 0;
	width: 100%;
	padding: 12px 14px;
	border-radius: 16px;
	background: rgba(17, 20, 32, 0.72);
	backdrop-filter: blur(18px);
	-webkit-backdrop-filter: blur(18px);
	border: 1px solid rgba(255, 255, 255, 0.09);
	box-shadow: 0 12px 32px rgba(0, 0, 0, 0.35);
	transform-origin: bottom right;
	transition:
		transform 420ms cubic-bezier(0.22, 1, 0.36, 1),
		opacity 420ms cubic-bezier(0.22, 1, 0.36, 1);
	color: #e6e9f5;
}

.card-head {
	display: flex;
	align-items: center;
	gap: 8px;
}

.task-glyph {
	width: 18px;
	height: 18px;
	flex-shrink: 0;
	color: #8ab4ff;
}

.task-card.done .task-glyph {
	color: #34d399;
}

.task-card.error .task-glyph {
	color: #fb7185;
}

.card-title {
	font-size: 13px;
	font-weight: 600;
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
	flex: 1;
}

.card-status {
	font-size: 10px;
	letter-spacing: 0.07em;
	text-transform: uppercase;
	padding: 2px 8px;
	border-radius: 999px;
	background: rgba(138, 180, 255, 0.14);
	color: #a9c4ff;
}

.task-card.running .card-status {
	animation: task-pulse 1.8s ease-in-out infinite;
}

.task-card.done .card-status {
	background: rgba(52, 211, 153, 0.14);
	color: #6ee7b7;
}

.task-card.error .card-status {
	background: rgba(251, 113, 133, 0.14);
	color: #fda4af;
}

.card-progress {
	display: flex;
	align-items: center;
	gap: 10px;
	margin-top: 10px;
}

.progress-track {
	flex: 1;
	height: 4px;
	border-radius: 999px;
	background: rgba(255, 255, 255, 0.08);
	overflow: hidden;
}

.progress-fill {
	height: 100%;
	border-radius: 999px;
	background: linear-gradient(90deg, #6a8cff, #8ab4ff);
	transition: width 420ms cubic-bezier(0.22, 1, 0.36, 1);
}

.task-card.done .progress-fill {
	background: linear-gradient(90deg, #10b981, #34d399);
}

.task-card.error .progress-fill {
	background: linear-gradient(90deg, #e11d48, #fb7185);
}

.progress-label {
	font-size: 11px;
	font-variant-numeric: tabular-nums;
	color: rgba(230, 233, 245, 0.8);
	min-width: 34px;
	text-align: right;
}

.card-meta {
	display: flex;
	gap: 12px;
	margin-top: 8px;
	font-size: 11px;
	color: rgba(230, 233, 245, 0.6);
	font-variant-numeric: tabular-nums;
}

.card-message {
	margin-top: 8px;
	font-size: 11.5px;
	color: rgba(230, 233, 245, 0.75);
	white-space: nowrap;
	overflow: hidden;
	text-overflow: ellipsis;
}

.card-error {
	margin-top: 6px;
	font-size: 11px;
	color: #fda4af;
}

.more-pill {
	width: auto;
	padding: 8px 14px;
	font-size: 11px;
	letter-spacing: 0.05em;
	color: rgba(230, 233, 245, 0.75);
}

@keyframes task-pulse {
	0%,
	100% {
		opacity: 1;
	}
	50% {
		opacity: 0.55;
	}
}
</style>