<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { api } from '../api';
import type { LockMode, LockStatusInfo, SanitizedTaskStatus } from '../types';
import { drawProceduralWallpaper } from '../utils/proceduralWallpaper';
import { validatePin } from '../utils/credentialValidator';
import LockTaskStack from './LockTaskStack.vue';

const props = defineProps<{
	isDark: boolean;
}>();

const emit = defineEmits<{
	unlocked: [status: LockStatusInfo];
}>();

const canvasRef = ref<HTMLCanvasElement | null>(null);
const tasks = ref<SanitizedTaskStatus[]>([]);
const mode = ref<LockMode>('pin');
const lockoutRemaining = ref(0);
const failedAttempts = ref(0);
const errorMessage = ref('');
const submitting = ref(false);
const forgotStep = ref(0);

const pinBoxes = ref<string[]>(['', '', '', '', '', '']);
const pinInputEls = ref<(HTMLInputElement | null)[]>([]);
const passwordValue = ref('');
const passwordInputEl = ref<HTMLInputElement | null>(null);
const showPassword = ref(false);

const clockTime = ref('');
const clockDate = ref('');

let taskUnlisten: UnlistenFn | null = null;
let clockTimer: number | null = null;
let resizeTimer: number | null = null;

const pinValue = computed(() => pinBoxes.value.join(''));
const pinValidation = computed(() => validatePin(pinValue.value));
const lockedOut = computed(() => lockoutRemaining.value > 0);

const badgeMeta = computed(() => {
	const badge = pinValidation.value.badge;
	if (badge === 'good') return { label: 'Good', color: '#34d399' };
	if (badge === 'moderate') return { label: 'Moderate', color: '#fbbf24' };
	if (badge === 'high') return { label: 'High Risk', color: '#f43f5e' };
	return { label: '', color: '' };
});

function setPinRef(el: unknown, index: number): void {
	pinInputEls.value[index] = el as HTMLInputElement | null;
}

function tickClock(): void {
	const now = new Date();
	clockTime.value = now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
	clockDate.value = now.toLocaleDateString([], { weekday: 'long', month: 'long', day: 'numeric' });
}

function redrawWallpaper(): void {
	const canvas = canvasRef.value;
	if (canvas) drawProceduralWallpaper(canvas, props.isDark);
}

function onResize(): void {
	if (resizeTimer !== null) window.clearTimeout(resizeTimer);
	resizeTimer = window.setTimeout(redrawWallpaper, 220);
}

function onPinInput(index: number, event: Event): void {
	const input = event.target as HTMLInputElement;
	const digits = input.value.replace(/\D/g, '');
	if (digits.length === 0) {
		pinBoxes.value[index] = '';
		input.value = '';
		return;
	}
	pinBoxes.value[index] = digits[digits.length - 1];
	input.value = pinBoxes.value[index];
	if (index < 5) pinInputEls.value[index + 1]?.focus();
	if (pinBoxes.value.every((v) => v !== '')) submit();
}

function onPinKeydown(index: number, event: KeyboardEvent): void {
	if (event.key === 'Backspace' && pinBoxes.value[index] === '' && index > 0) {
		pinInputEls.value[index - 1]?.focus();
	} else if (event.key === 'ArrowLeft' && index > 0) {
		event.preventDefault();
		pinInputEls.value[index - 1]?.focus();
	} else if (event.key === 'ArrowRight' && index < 5) {
		event.preventDefault();
		pinInputEls.value[index + 1]?.focus();
	}
}

function onPinPaste(event: ClipboardEvent): void {
	const text = event.clipboardData?.getData('text') ?? '';
	const digits = text.replace(/\D/g, '').slice(0, 6);
	if (!digits) return;
	event.preventDefault();
	for (let i = 0; i < 6; i++) pinBoxes.value[i] = digits[i] ?? '';
	const focusIndex = Math.min(5, digits.length - 1);
	nextTick(() => pinInputEls.value[focusIndex]?.focus());
	if (digits.length === 6) submit();
}

async function submit(): Promise<void> {
	if (submitting.value || lockedOut.value) return;
	const secret = mode.value === 'pin' ? pinValue.value : passwordValue.value;
	if (!secret) return;
	submitting.value = true;
	errorMessage.value = '';
	try {
		const status = await api.unlockApp(secret);
		emit('unlocked', status);
	} catch (err) {
		const msg = typeof err === 'string' ? err : err instanceof Error ? err.message : String(err);
		errorMessage.value = msg;
		const match = msg.match(/Try again in (\d+) second/);
		if (match) lockoutRemaining.value = Number(match[1]);
		failedAttempts.value += 1;
		if (mode.value === 'pin') {
			pinBoxes.value = ['', '', '', '', '', ''];
			nextTick(() => pinInputEls.value[0]?.focus());
		} else {
			passwordValue.value = '';
			nextTick(() => passwordInputEl.value?.focus());
		}
	} finally {
		submitting.value = false;
	}
}

function startForgot(): void {
	forgotStep.value = 1;
}

function cancelForgot(): void {
	forgotStep.value = 0;
}

async function confirmReset(): Promise<void> {
	if (submitting.value) return;
	submitting.value = true;
	try {
		const status = await api.resetVault();
		emit('unlocked', status);
	} catch (err) {
		const msg = typeof err === 'string' ? err : err instanceof Error ? err.message : String(err);
		errorMessage.value = msg;
		forgotStep.value = 0;
	} finally {
		submitting.value = false;
	}
}

onMounted(async () => {
	tickClock();
	clockTimer = window.setInterval(tickClock, 1000);
	window.addEventListener('resize', onResize);
	redrawWallpaper();

	listen<SanitizedTaskStatus[]>('lockscreen-task-update', (event) => {
		tasks.value = event.payload;
	})
		.then((fn) => {
			taskUnlisten = fn;
		})
		.catch(() => {});

	try {
		const [status, taskList] = await Promise.all([api.getLockStatus(), api.getLockscreenTasks()]);
		mode.value = status.mode ?? 'pin';
		lockoutRemaining.value = status.lockout_remaining_sec;
		failedAttempts.value = status.failed_attempts;
		tasks.value = taskList;
	} catch {
		mode.value = 'pin';
	}

	nextTick(() => {
		if (mode.value === 'pin') pinInputEls.value[0]?.focus();
		else passwordInputEl.value?.focus();
	});
});

onUnmounted(() => {
	if (clockTimer !== null) window.clearInterval(clockTimer);
	if (resizeTimer !== null) window.clearTimeout(resizeTimer);
	window.removeEventListener('resize', onResize);
	taskUnlisten?.();
});
</script>

<template>
	<div class="lock-screen" :class="{ dark: props.isDark }">
		<canvas ref="canvasRef" class="wallpaper" />
		<div class="wallpaper-shade" />

		<div class="lock-center">
			<div class="clock">
				<div class="clock-time">{{ clockTime }}</div>
				<div class="clock-date">{{ clockDate }}</div>
			</div>

			<div class="lock-panel">
				<div v-if="forgotStep === 0" class="panel-body">
					<div class="panel-heading">
						<svg class="lock-glyph" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
							<rect x="4.5" y="10.5" width="15" height="10" rx="2.5" />
							<path d="M8 10.5V7.5a4 4 0 0 1 8 0v3" />
						</svg>
						<span>{{ mode === 'pin' ? 'Enter your PIN' : 'Enter your password' }}</span>
						<span v-if="badgeMeta.label" class="pin-badge" :style="{ color: badgeMeta.color, borderColor: badgeMeta.color + '55' }">
							{{ badgeMeta.label }}
						</span>
					</div>

					<div v-if="mode === 'pin'" class="pin-row" @paste="onPinPaste">
						<input
							v-for="(box, index) in pinBoxes"
							:key="index"
							:ref="(el) => setPinRef(el, index)"
							class="pin-box"
							:class="{ filled: box !== '' }"
							type="password"
							inputmode="numeric"
							pattern="[0-9]*"
							maxlength="1"
							autocomplete="one-time-code"
							:value="box"
							:disabled="lockedOut || submitting"
							@input="onPinInput(index, $event)"
							@keydown="onPinKeydown(index, $event)"
						/>
					</div>

					<div v-else class="password-row">
						<input
							ref="passwordInputEl"
							class="password-input"
							:type="showPassword ? 'text' : 'password'"
							placeholder="Password"
							autocomplete="current-password"
							maxlength="128"
							:value="passwordValue"
							:disabled="lockedOut || submitting"
							@input="passwordValue = ($event.target as HTMLInputElement).value"
							@keydown.enter="submit()"
						/>
						<button class="reveal-btn" type="button" :aria-label="showPassword ? 'Hide password' : 'Show password'" @click="showPassword = !showPassword">
							<svg v-if="!showPassword" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
								<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12Z" />
								<circle cx="12" cy="12" r="3" />
							</svg>
							<svg v-else viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
								<path d="M3 3l18 18M10.6 6.1A9.7 9.7 0 0 1 12 6c6 0 9.5 6 9.5 6a17 17 0 0 1-3.3 3.9M6.2 8.3A16.8 16.8 0 0 0 2.5 12S6 18 12 18a9.6 9.6 0 0 0 3.4-.6" />
							</svg>
						</button>
					</div>

					<div v-if="lockedOut" class="lockout-note">
						<svg class="lockout-glyph" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round">
							<circle cx="12" cy="12" r="8.5" />
							<path d="M12 7.5V12l3 2" />
						</svg>
						Try again in {{ lockoutRemaining }}s
					</div>
					<div v-else-if="errorMessage" class="error-note">{{ errorMessage }}</div>

					<button v-if="mode === 'password' && passwordValue" class="unlock-btn" type="button" :disabled="submitting" @click="submit()">
						{{ submitting ? 'Unlocking…' : 'Unlock' }}
					</button>

					<button class="forgot-link" type="button" :disabled="submitting || lockedOut" @click="startForgot()">
						Forgot {{ mode === 'pin' ? 'PIN' : 'password' }}?
					</button>
				</div>

				<div v-else class="panel-body forgot-body">
					<div class="panel-heading forgot-heading">
						<svg class="lock-glyph warn" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
							<path d="M12 3.5 21 19.5H3L12 3.5Z" />
							<path d="M12 10v4.5M12 17.2v.1" />
						</svg>
						<span>{{ forgotStep === 1 ? 'Reset vault?' : 'Erase everything?' }}</span>
					</div>
					<p v-if="forgotStep === 1" class="forgot-copy">
						Your {{ mode === 'pin' ? 'PIN' : 'password' }} protects the vault key. If it is unrecoverable, the encrypted
						vault data can no longer be decrypted - a reset erases all stored data and starts the app fresh.
					</p>
					<p v-else class="forgot-copy danger">
						Permanently erased: accounts, sessions, media items, collections, and the backup queue. Unencrypted
						settings are kept. This cannot be undone.
					</p>
					<div class="forgot-actions">
						<button class="forgot-btn ghost" type="button" :disabled="submitting" @click="cancelForgot()">
							{{ forgotStep === 1 ? 'Back' : 'Cancel' }}
						</button>
						<button
							class="forgot-btn"
							:class="forgotStep === 2 ? 'danger' : 'primary'"
							type="button"
							:disabled="submitting"
							@click="forgotStep === 1 ? (forgotStep = 2) : confirmReset()"
						>
							{{ submitting ? 'Resetting…' : forgotStep === 1 ? 'Continue' : 'Erase and reset' }}
						</button>
					</div>
				</div>
			</div>
		</div>

		<LockTaskStack :tasks="tasks" />
	</div>
</template>

<style scoped>
.lock-screen {
	position: fixed;
	inset: 0;
	z-index: 1000;
	overflow: hidden;
	user-select: none;
	background: #07090f;
}

.wallpaper {
	position: absolute;
	inset: 0;
	transform-origin: center;
	animation: wallpaper-breathe 16s ease-in-out infinite alternate;
}

.wallpaper-shade {
	position: absolute;
	inset: 0;
	background: radial-gradient(ellipse at 50% 42%, rgba(0, 0, 0, 0.08) 0%, rgba(0, 0, 0, 0.32) 100%);
	pointer-events: none;
}

.lock-center {
	position: relative;
	z-index: 2;
	height: 100%;
	display: flex;
	flex-direction: column;
	align-items: center;
	justify-content: center;
	gap: 26px;
	padding: 24px;
}

.clock {
	text-align: center;
	color: #f2f4ff;
	text-shadow: 0 2px 24px rgba(0, 0, 0, 0.45);
}

.clock-time {
	font-size: 76px;
	font-weight: 250;
	letter-spacing: 0.01em;
	line-height: 1;
	font-variant-numeric: tabular-nums;
}

.clock-date {
	margin-top: 8px;
	font-size: 15px;
	color: rgba(242, 244, 255, 0.72);
	letter-spacing: 0.02em;
}

.lock-panel {
	width: min(400px, calc(100vw - 40px));
	border-radius: 20px;
	background: rgba(15, 18, 30, 0.68);
	backdrop-filter: blur(22px);
	-webkit-backdrop-filter: blur(22px);
	border: 1px solid rgba(255, 255, 255, 0.1);
	box-shadow: 0 24px 64px rgba(0, 0, 0, 0.4);
	padding: 22px;
	color: #e8ebf8;
}

.panel-heading {
	display: flex;
	align-items: center;
	gap: 9px;
	font-size: 14.5px;
	font-weight: 600;
	margin-bottom: 16px;
}

.lock-glyph {
	width: 19px;
	height: 19px;
	color: #a9c4ff;
	flex-shrink: 0;
}

.lock-glyph.warn {
	color: #fbbf24;
}

.pin-badge {
	margin-left: auto;
	font-size: 10px;
	font-weight: 600;
	letter-spacing: 0.08em;
	text-transform: uppercase;
	padding: 3px 9px;
	border-radius: 999px;
	border: 1px solid;
}

.pin-row {
	display: flex;
	gap: 9px;
	justify-content: center;
}

.pin-box {
	width: 44px;
	height: 56px;
	text-align: center;
	font-size: 24px;
	font-weight: 600;
	border-radius: 13px;
	border: 1px solid rgba(255, 255, 255, 0.14);
	background: rgba(255, 255, 255, 0.05);
	color: #f2f4ff;
	outline: none;
	caret-color: transparent;
	transition: border-color 160ms ease, box-shadow 160ms ease, background 160ms ease;
}

.pin-box.filled {
	border-color: rgba(138, 180, 255, 0.45);
	background: rgba(138, 180, 255, 0.09);
}

.pin-box:focus {
	border-color: #8ab4ff;
	box-shadow: 0 0 0 3px rgba(138, 180, 255, 0.22);
}

.password-row {
	display: flex;
	gap: 9px;
	align-items: center;
}

.password-input {
	flex: 1;
	height: 52px;
	padding: 0 14px;
	border-radius: 13px;
	border: 1px solid rgba(255, 255, 255, 0.14);
	background: rgba(255, 255, 255, 0.05);
	color: #f2f4ff;
	font-size: 15px;
	outline: none;
	transition: border-color 160ms ease, box-shadow 160ms ease;
}

.password-input:focus {
	border-color: #8ab4ff;
	box-shadow: 0 0 0 3px rgba(138, 180, 255, 0.22);
}

.password-input::placeholder {
	color: rgba(232, 235, 248, 0.38);
}

.reveal-btn {
	width: 52px;
	height: 52px;
	border-radius: 13px;
	border: 1px solid rgba(255, 255, 255, 0.14);
	background: rgba(255, 255, 255, 0.05);
	color: rgba(232, 235, 248, 0.75);
	display: flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
	transition: background 160ms ease, color 160ms ease;
}

.reveal-btn:hover {
	background: rgba(255, 255, 255, 0.1);
	color: #f2f4ff;
}

.reveal-btn svg {
	width: 20px;
	height: 20px;
}

.lockout-note,
.error-note {
	margin-top: 14px;
	font-size: 12.5px;
	display: flex;
	align-items: center;
	gap: 7px;
}

.lockout-note {
	color: #fbbf24;
	font-variant-numeric: tabular-nums;
}

.lockout-glyph {
	width: 15px;
	height: 15px;
}

.error-note {
	color: #fb7185;
}

.unlock-btn {
	margin-top: 16px;
	width: 100%;
	height: 46px;
	border-radius: 13px;
	border: 1px solid rgba(138, 180, 255, 0.4);
	background: linear-gradient(135deg, rgba(106, 140, 255, 0.9), rgba(138, 180, 255, 0.82));
	color: #0c1020;
	font-size: 14px;
	font-weight: 650;
	cursor: pointer;
	transition: filter 160ms ease, transform 120ms ease;
}

.unlock-btn:hover:not(:disabled) {
	filter: brightness(1.08);
}

.unlock-btn:active:not(:disabled) {
	transform: scale(0.985);
}

.unlock-btn:disabled {
	opacity: 0.6;
	cursor: default;
}

.forgot-link {
	margin-top: 14px;
	width: 100%;
	background: none;
	border: none;
	color: rgba(232, 235, 248, 0.5);
	font-size: 12px;
	cursor: pointer;
	text-align: center;
	transition: color 160ms ease;
}

.forgot-link:hover:not(:disabled) {
	color: rgba(232, 235, 248, 0.85);
}

.forgot-link:disabled {
	opacity: 0.45;
	cursor: default;
}

.forgot-heading {
	margin-bottom: 12px;
}

.forgot-copy {
	font-size: 12.8px;
	line-height: 1.55;
	color: rgba(232, 235, 248, 0.72);
	margin-bottom: 18px;
}

.forgot-copy.danger {
	color: rgba(253, 164, 175, 0.85);
}

.forgot-actions {
	display: flex;
	gap: 10px;
}

.forgot-btn {
	flex: 1;
	height: 42px;
	border-radius: 12px;
	font-size: 13px;
	font-weight: 600;
	cursor: pointer;
	border: 1px solid rgba(255, 255, 255, 0.14);
	transition: filter 160ms ease, transform 120ms ease;
}

.forgot-btn:active:not(:disabled) {
	transform: scale(0.985);
}

.forgot-btn:disabled {
	opacity: 0.6;
	cursor: default;
}

.forgot-btn.ghost {
	background: rgba(255, 255, 255, 0.05);
	color: rgba(232, 235, 248, 0.85);
}

.forgot-btn.ghost:hover:not(:disabled) {
	background: rgba(255, 255, 255, 0.1);
}

.forgot-btn.primary {
	background: linear-gradient(135deg, rgba(106, 140, 255, 0.9), rgba(138, 180, 255, 0.82));
	border-color: rgba(138, 180, 255, 0.4);
	color: #0c1020;
}

.forgot-btn.danger {
	background: linear-gradient(135deg, #e11d48, #fb7185);
	border-color: rgba(251, 113, 133, 0.5);
	color: #fff;
}

@keyframes wallpaper-breathe {
	from {
		transform: scale(1);
		filter: brightness(1);
	}
	to {
		transform: scale(1.03);
		filter: brightness(1.09);
	}
}
</style>