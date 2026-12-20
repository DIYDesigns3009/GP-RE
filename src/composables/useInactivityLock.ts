import { onScopeDispose, ref } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { api } from '../api';
import type { LockStatusInfo } from '../types';

const ACTIVITY_EVENTS = ['mousemove', 'mousedown', 'keydown', 'wheel', 'touchstart'] as const;
const EVENT_THROTTLE_MS = 300;
const REPORT_THROTTLE_MS = 2500;

export function useInactivityLock() {
	const locked = ref(false);
	const idleRemainingSec = ref<number | null>(null);
	const active = ref(false);

	let enabled = false;
	let timeoutSec = 120;
	let lastActivity = Date.now();
	let lastEventAt = 0;
	let lastReportAt = 0;
	let ticking = false;
	let timer: number | null = null;
	let unlistens: UnlistenFn[] = [];
	let bound: ((ev: Event) => void) | null = null;

	function noteActivity(): void {
		const now = Date.now();
		lastActivity = now;
		if (now - lastEventAt < EVENT_THROTTLE_MS) return;
		lastEventAt = now;
		if (enabled && !locked.value && now - lastReportAt > REPORT_THROTTLE_MS) {
			lastReportAt = now;
			api.reportUserActivity().catch(() => {});
		}
	}

	function tick(): void {
		if (!enabled || !active.value || locked.value) return;
		const idleSec = (Date.now() - lastActivity) / 1000;
		if (idleSec >= timeoutSec) {
			api.lockApp().catch(() => {});
		} else {
			idleRemainingSec.value = Math.ceil(timeoutSec - idleSec);
		}
	}

	function applyStatus(status: LockStatusInfo): void {
		enabled = status.enabled;
		timeoutSec = status.timeout_sec;
		locked.value = status.locked;
		idleRemainingSec.value = status.locked ? null : Math.max(0, Math.ceil(timeoutSec - (Date.now() - lastActivity) / 1000));
	}

	function syncLocked(next: boolean): void {
		locked.value = next;
		lastActivity = Date.now();
		idleRemainingSec.value = next ? null : Math.max(0, Math.ceil(timeoutSec));
	}

	function start(): void {
		if (ticking) return;
		ticking = true;
		bound = () => noteActivity();
		for (const name of ACTIVITY_EVENTS) {
			window.addEventListener(name, bound, { passive: true, capture: true });
		}
		listen<boolean>('app-locked', () => syncLocked(true)).then((fn) => unlistens.push(fn)).catch(() => {});
		listen<boolean>('app-unlocked', () => syncLocked(false)).then((fn) => unlistens.push(fn)).catch(() => {});
		timer = window.setInterval(tick, 1000);
		active.value = true;
	}

	function stop(): void {
		if (!ticking) return;
		ticking = false;
		active.value = false;
		if (bound) {
			for (const name of ACTIVITY_EVENTS) {
				window.removeEventListener(name, bound, true);
			}
			bound = null;
		}
		if (timer !== null) {
			window.clearInterval(timer);
			timer = null;
		}
		for (const fn of unlistens) fn();
		unlistens = [];
	}

	onScopeDispose(stop);

	return {
		locked,
		idleRemainingSec,
		active,
		start,
		stop,
		noteActivity,
		applyStatus,
		setTimeoutSec: (sec: number) => {
			timeoutSec = sec;
		},
		setEnabled: (value: boolean) => {
			enabled = value;
		}
	};
}