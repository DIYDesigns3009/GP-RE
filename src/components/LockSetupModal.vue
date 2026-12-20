<script setup lang="ts">
import { computed, nextTick, onMounted, ref, type Ref } from 'vue';
import { api } from '../api';
import type { LockMode, LockStatusInfo } from '../types';
import { validatePassword, validatePin, type PasswordValidation, type PinValidation } from '../utils/credentialValidator';

type SetupMode = 'enable' | 'disable' | 'change';

interface PinField {
	boxes: Ref<string[]>;
	els: Ref<(HTMLInputElement | null)[]>;
}

const props = defineProps<{
	mode: SetupMode;
	currentMode: LockMode | null;
	currentTimeoutSec: number;
}>();

const emit = defineEmits<{
	close: [];
	done: [status: LockStatusInfo];
}>();

const TIMEOUT_PRESETS = [
	{ sec: 30, label: '30s' },
	{ sec: 60, label: '1 min' },
	{ sec: 120, label: '2 min' },
	{ sec: 300, label: '5 min' },
	{ sec: 600, label: '10 min' },
	{ sec: 900, label: '15 min' },
	{ sec: 1800, label: '30 min' }
];

function emptyPin(): string[] {
	return ['', '', '', '', '', ''];
}

const currentPinBoxes = ref<string[]>(emptyPin());
const currentPinEls = ref<(HTMLInputElement | null)[]>([]);
const newPinBoxes = ref<string[]>(emptyPin());
const newPinEls = ref<(HTMLInputElement | null)[]>([]);

const currentPinValue = computed(() => currentPinBoxes.value.join(''));
const newPinValue = computed(() => newPinBoxes.value.join(''));

const currentPin = { boxes: currentPinBoxes, els: currentPinEls };
const newPin = { boxes: newPinBoxes, els: newPinEls };

function setPinRef(field: PinField, index: number, el: unknown): void {
	field.els.value[index] = el as HTMLInputElement | null;
}

function pinInput(field: PinField, index: number, event: Event, onComplete?: () => void): void {
	const input = event.target as HTMLInputElement;
	const digits = input.value.replace(/\D/g, '');
	if (digits.length === 0) {
		field.boxes.value[index] = '';
		input.value = '';
		return;
	}
	field.boxes.value[index] = digits[digits.length - 1];
	input.value = field.boxes.value[index];
	if (index < 5) field.els.value[index + 1]?.focus();
	if (field.boxes.value.every((v) => v !== '')) onComplete?.();
}

function pinKeydown(field: PinField, index: number, event: KeyboardEvent): void {
	if (event.key === 'Backspace' && field.boxes.value[index] === '' && index > 0) {
		field.els.value[index - 1]?.focus();
	} else if (event.key === 'ArrowLeft' && index > 0) {
		event.preventDefault();
		field.els.value[index - 1]?.focus();
	} else if (event.key === 'ArrowRight' && index < 5) {
		event.preventDefault();
		field.els.value[index + 1]?.focus();
	}
}

function pinPaste(field: PinField, event: ClipboardEvent, onComplete?: () => void): void {
	const text = event.clipboardData?.getData('text') ?? '';
	const digits = text.replace(/\D/g, '').slice(0, 6);
	if (!digits) return;
	event.preventDefault();
	for (let i = 0; i < 6; i++) field.boxes.value[i] = digits[i] ?? '';
	const focusIndex = Math.min(5, digits.length - 1);
	nextTick(() => field.els.value[focusIndex]?.focus());
	if (digits.length === 6) onComplete?.();
}

function focusPin(field: PinField): void {
	nextTick(() => field.els.value[0]?.focus());
}

function clearPin(field: PinField): void {
	field.boxes.value = emptyPin();
}

const currentMode = ref<LockMode>(props.currentMode ?? 'pin');
const newMode = ref<LockMode>(props.mode === 'change' ? (props.currentMode ?? 'pin') : 'pin');
const newPassword = ref('');
const newPasswordConfirm = ref('');
const currentPassword = ref('');
const showPassword = ref(false);
const timeoutSec = ref(props.currentTimeoutSec > 0 ? props.currentTimeoutSec : 120);
const customTimeout = ref(false);
const busy = ref(false);
const errorMessage = ref('');

const newPinValidation = computed<PinValidation>(() => validatePin(newPinValue.value));
const newPasswordValidation = computed<PasswordValidation>(() => validatePassword(newPassword.value));

const confirmMatches = computed(
	() => newPassword.value.length > 0 && newPassword.value === newPasswordConfirm.value
);

const canSubmit = computed(() => {
	if (props.mode === 'enable') {
		return newMode.value === 'pin'
			? newPinValidation.value.valid
			: newPasswordValidation.value.valid && confirmMatches.value;
	}
	return currentMode.value === 'pin' ? currentPinValue.value.length === 6 : currentPassword.value.length > 0;
});

function selectNewMode(mode: LockMode): void {
	newMode.value = mode;
	newPassword.value = '';
	newPasswordConfirm.value = '';
	clearPin(newPin);
	if (mode === 'pin') focusPin(newPin);
}

async function submit(): Promise<void> {
	if (busy.value) return;
	busy.value = true;
	errorMessage.value = '';
	try {
		if (props.mode === 'enable') {
			const secret = newMode.value === 'pin' ? newPinValue.value : newPassword.value;
			const status = await api.enableLockscreen(newMode.value, secret, timeoutSec.value);
			emit('done', status);
		} else if (props.mode === 'disable') {
			const secret = currentMode.value === 'pin' ? currentPinValue.value : currentPassword.value;
			const status = await api.disableLockscreen(secret);
			emit('done', status);
		} else {
			const currentSecret = currentMode.value === 'pin' ? currentPinValue.value : currentPassword.value;
			const newSecret = newMode.value === 'pin' ? newPinValue.value : newPassword.value;
			const status = await api.changeLockSecret(currentSecret, newMode.value, newSecret);
			emit('done', status);
		}
	} catch (err) {
		const msg = typeof err === 'string' ? err : err instanceof Error ? err.message : String(err);
		errorMessage.value = msg;
		if (props.mode === 'disable' || props.mode === 'change') {
			if (currentMode.value === 'pin') clearPin(currentPin);
			else currentPassword.value = '';
		}
		if (props.mode === 'enable' || props.mode === 'change') {
			if (newMode.value === 'pin') clearPin(newPin);
			else {
				newPassword.value = '';
				newPasswordConfirm.value = '';
			}
		}
	} finally {
		busy.value = false;
	}
}

function onTimeoutPreset(sec: number): void {
	timeoutSec.value = sec;
	customTimeout.value = false;
}

function onCustomTimeout(): void {
	customTimeout.value = true;
	timeoutSec.value = Math.min(3600, Math.max(30, Math.round(timeoutSec.value)));
}

function checkIcon(passed: boolean): string {
	return passed ? 'M5 12.5l4.5 4.5L19 7.5' : 'M7 7l10 10M17 7 7 17';
}

onMounted(() => {
	nextTick(() => {
		if (props.mode === 'enable' || props.mode === 'change') {
			if (newMode.value === 'pin') focusPin(newPin);
		} else if (currentMode.value === 'pin') {
			focusPin(currentPin);
		}
	});
});
</script>

<template>
	<div class="setup-overlay" @click.self="emit('close')">
		<div class="setup-card">
			<header class="setup-head">
				<div>
					<h2 class="setup-title">
						{{ mode === 'enable' ? 'Enable lockscreen' : mode === 'disable' ? 'Turn off lockscreen' : 'Change secret' }}
					</h2>
					<p class="setup-subtitle">
						{{
							mode === 'enable'
								? 'Encrypt your vault with a PIN or password via ML-KEM-1024.'
								: mode === 'disable'
									? 'Decrypt all vault data and remove the lockscreen.'
									: 'Re-wrap the vault key with a new PIN or password.'
						}}
					</p>
				</div>
				<button class="close-btn" type="button" aria-label="Close" @click="emit('close')">
					<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
						<path d="M6 6l12 12M18 6 6 18" />
					</svg>
				</button>
			</header>

			<div class="setup-body">
				<template v-if="mode === 'enable' || mode === 'change'">
					<div v-if="mode === 'change'" class="setup-section">
						<div class="section-label">Current {{ currentMode === 'pin' ? 'PIN' : 'password' }}</div>
						<div v-if="currentMode === 'pin'" class="pin-row" @paste="pinPaste(currentPin, $event)">
							<input
								v-for="(box, index) in currentPinBoxes"
								:key="index"
								:ref="(el) => setPinRef(currentPin, index, el)"
								class="pin-box"
								:class="{ filled: box !== '' }"
								type="password"
								inputmode="numeric"
								pattern="[0-9]*"
								maxlength="1"
								:value="box"
								:disabled="busy"
								@input="pinInput(currentPin, index, $event)"
								@keydown="pinKeydown(currentPin, index, $event)"
							/>
						</div>
						<div v-else class="password-row">
							<input
								class="text-input"
								:type="showPassword ? 'text' : 'password'"
								placeholder="Current password"
								autocomplete="current-password"
								:value="currentPassword"
								:disabled="busy"
								@input="currentPassword = ($event.target as HTMLInputElement).value"
								@keydown.enter="submit()"
							/>
							<button class="reveal-btn" type="button" @click="showPassword = !showPassword">
								<svg v-if="!showPassword" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
									<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12Z" />
									<circle cx="12" cy="12" r="3" />
								</svg>
								<svg v-else viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
									<path d="M3 3l18 18M10.6 6.1A9.7 9.7 0 0 1 12 6c6 0 9.5 6 9.5 6a17 17 0 0 1-3.3 3.9M6.2 8.3A16.8 16.8 0 0 0 2.5 12S6 18 12 18a9.6 9.6 0 0 0 3.4-.6" />
								</svg>
							</button>
						</div>
						<div class="section-divider" />
					</div>

					<div class="setup-section">
						<div class="section-label">New {{ newMode === 'pin' ? 'PIN' : 'password' }}</div>
						<div v-if="mode === 'change'" class="mode-tabs">
							<button
								class="mode-tab"
								:class="{ active: newMode === 'pin' }"
								type="button"
								:disabled="busy"
								@click="selectNewMode('pin')"
							>
								PIN
							</button>
							<button
								class="mode-tab"
								:class="{ active: newMode === 'password' }"
								type="button"
								:disabled="busy"
								@click="selectNewMode('password')"
							>
								Password
							</button>
						</div>

						<div v-if="newMode === 'pin'" class="pin-row" @paste="pinPaste(newPin, $event, submit)">
							<input
								v-for="(box, index) in newPinBoxes"
								:key="index"
								:ref="(el) => setPinRef(newPin, index, el)"
								class="pin-box"
								:class="{ filled: box !== '' }"
								type="password"
								inputmode="numeric"
								pattern="[0-9]*"
								maxlength="1"
								:value="box"
								:disabled="busy"
								@input="pinInput(newPin, index, $event, submit)"
								@keydown="pinKeydown(newPin, index, $event)"
							/>
							<span
								v-if="newPinValidation.badge !== 'none'"
								class="pin-badge"
								:style="{
									color:
										newPinValidation.badge === 'good'
											? '#34d399'
											: newPinValidation.badge === 'moderate'
												? '#fbbf24'
												: '#f43f5e'
								}"
							>
								{{ newPinValidation.badgeLabel }}
							</span>
						</div>
						<template v-else>
							<div class="password-row">
								<input
									class="text-input"
									:type="showPassword ? 'text' : 'password'"
									placeholder="New password"
									autocomplete="new-password"
									maxlength="128"
									:value="newPassword"
									:disabled="busy"
									@input="newPassword = ($event.target as HTMLInputElement).value"
								/>
								<button class="reveal-btn" type="button" @click="showPassword = !showPassword">
									<svg v-if="!showPassword" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
										<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12Z" />
										<circle cx="12" cy="12" r="3" />
									</svg>
									<svg v-else viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
										<path d="M3 3l18 18M10.6 6.1A9.7 9.7 0 0 1 12 6c6 0 9.5 6 9.5 6a17 17 0 0 1-3.3 3.9M6.2 8.3A16.8 16.8 0 0 0 2.5 12S6 18 12 18a9.6 9.6 0 0 0 3.4-.6" />
									</svg>
								</button>
							</div>
							<div class="password-row confirm-row">
								<input
									class="text-input"
									:class="{ mismatch: newPasswordConfirm !== '' && !confirmMatches }"
									:type="showPassword ? 'text' : 'password'"
									placeholder="Confirm password"
									autocomplete="new-password"
									maxlength="128"
									:value="newPasswordConfirm"
									:disabled="busy"
									@input="newPasswordConfirm = ($event.target as HTMLInputElement).value"
									@keydown.enter="canSubmit && submit()"
								/>
							</div>

							<div class="meter-block">
								<div class="meter-track">
									<div
										class="meter-fill"
										:style="{
											width: `${newPasswordValidation.strengthPct}%`,
											background: newPasswordValidation.tierMeta.color,
											boxShadow: `0 0 12px ${newPasswordValidation.tierMeta.glow}`
										}"
									/>
								</div>
								<div class="meter-meta">
									<span class="meter-tier" :style="{ color: newPasswordValidation.tierMeta.color }">
										{{ newPasswordValidation.tierMeta.label }}
									</span>
									<span class="meter-bits">{{ Math.round(newPasswordValidation.entropyBits) }} bits</span>
								</div>
							</div>

							<ul class="check-list">
								<li v-for="check in newPasswordValidation.checks" :key="check.id" :class="{ passed: check.passed }">
									<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
										<path :d="checkIcon(check.passed)" />
									</svg>
									{{ check.label }}
								</li>
							</ul>
						</template>
					</div>
				</template>

				<div v-if="mode === 'enable'" class="setup-section">
					<div class="section-label">Auto-lock after inactivity</div>
					<div class="preset-row">
						<button
							v-for="preset in TIMEOUT_PRESETS"
							:key="preset.sec"
							class="preset-chip"
							:class="{ active: !customTimeout && timeoutSec === preset.sec }"
							type="button"
							:disabled="busy"
							@click="onTimeoutPreset(preset.sec)"
						>
							{{ preset.label }}
						</button>
						<button
							class="preset-chip"
							:class="{ active: customTimeout }"
							type="button"
							:disabled="busy"
							@click="onCustomTimeout()"
						>
							Custom
						</button>
					</div>
					<div v-if="customTimeout" class="custom-row">
						<input
							class="text-input custom-input"
							type="number"
							min="30"
							max="3600"
							step="1"
							:value="timeoutSec"
							:disabled="busy"
							@input="timeoutSec = Number(($event.target as HTMLInputElement).value)"
						/>
						<span class="custom-unit">seconds (30–3600)</span>
					</div>
				</div>

				<div v-if="errorMessage" class="error-note">{{ errorMessage }}</div>

				<button class="submit-btn" type="button" :disabled="!canSubmit || busy" @click="submit()">
					{{
						busy
							? mode === 'enable'
								? 'Enabling…'
								: mode === 'disable'
									? 'Turning off…'
									: 'Changing…'
							: mode === 'enable'
								? 'Enable lockscreen'
								: mode === 'disable'
									? 'Turn off lockscreen'
									: 'Change secret'
					}}
				</button>

				<div class="crypto-badge">ML-KEM-1024 · Argon2id · XChaCha20-Poly1305</div>
			</div>
		</div>
	</div>
</template>

<style scoped>
.setup-overlay {
	position: fixed;
	inset: 0;
	z-index: 1100;
	background: rgba(5, 7, 13, 0.62);
	backdrop-filter: blur(6px);
	-webkit-backdrop-filter: blur(6px);
	display: flex;
	align-items: center;
	justify-content: center;
	padding: 24px;
}

.setup-card {
	width: min(480px, 100%);
	max-height: calc(100vh - 48px);
	overflow-y: auto;
	border-radius: 20px;
	background: rgba(16, 19, 31, 0.94);
	border: 1px solid rgba(255, 255, 255, 0.1);
	box-shadow: 0 32px 80px rgba(0, 0, 0, 0.5);
	color: #e8ebf8;
}

.setup-head {
	display: flex;
	align-items: flex-start;
	gap: 12px;
	padding: 20px 22px 14px;
	border-bottom: 1px solid rgba(255, 255, 255, 0.07);
}

.setup-title {
	font-size: 17px;
	font-weight: 650;
	margin: 0;
}

.setup-subtitle {
	margin: 5px 0 0;
	font-size: 12.3px;
	line-height: 1.5;
	color: rgba(232, 235, 248, 0.55);
}

.close-btn {
	margin-left: auto;
	width: 32px;
	height: 32px;
	border-radius: 9px;
	border: 1px solid rgba(255, 255, 255, 0.1);
	background: rgba(255, 255, 255, 0.04);
	color: rgba(232, 235, 248, 0.65);
	display: flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
	flex-shrink: 0;
	transition: background 150ms ease, color 150ms ease;
}

.close-btn:hover {
	background: rgba(255, 255, 255, 0.1);
	color: #fff;
}

.close-btn svg {
	width: 15px;
	height: 15px;
}

.setup-body {
	padding: 18px 22px 20px;
}

.setup-section {
	margin-bottom: 18px;
}

.section-label {
	font-size: 11px;
	font-weight: 650;
	letter-spacing: 0.09em;
	text-transform: uppercase;
	color: rgba(232, 235, 248, 0.5);
	margin-bottom: 10px;
}

.section-divider {
	height: 1px;
	background: rgba(255, 255, 255, 0.07);
	margin-top: 16px;
}

.mode-tabs {
	display: inline-flex;
	gap: 4px;
	padding: 4px;
	border-radius: 11px;
	background: rgba(255, 255, 255, 0.05);
	border: 1px solid rgba(255, 255, 255, 0.08);
	margin-bottom: 12px;
}

.mode-tab {
	padding: 6px 16px;
	border-radius: 8px;
	border: none;
	background: transparent;
	color: rgba(232, 235, 248, 0.6);
	font-size: 12.5px;
	font-weight: 600;
	cursor: pointer;
	transition: background 150ms ease, color 150ms ease;
}

.mode-tab.active {
	background: rgba(138, 180, 255, 0.18);
	color: #cfe0ff;
}

.pin-row {
	display: flex;
	gap: 9px;
	align-items: center;
}

.pin-box {
	width: 44px;
	height: 54px;
	text-align: center;
	font-size: 23px;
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

.pin-badge {
	margin-left: 6px;
	font-size: 10px;
	font-weight: 650;
	letter-spacing: 0.07em;
	text-transform: uppercase;
}

.password-row {
	display: flex;
	gap: 9px;
	align-items: center;
}

.confirm-row {
	margin-top: 9px;
}

.text-input {
	flex: 1;
	height: 48px;
	padding: 0 14px;
	border-radius: 13px;
	border: 1px solid rgba(255, 255, 255, 0.14);
	background: rgba(255, 255, 255, 0.05);
	color: #f2f4ff;
	font-size: 14.5px;
	outline: none;
	transition: border-color 160ms ease, box-shadow 160ms ease;
}

.text-input:focus {
	border-color: #8ab4ff;
	box-shadow: 0 0 0 3px rgba(138, 180, 255, 0.22);
}

.text-input::placeholder {
	color: rgba(232, 235, 248, 0.38);
}

.text-input.mismatch {
	border-color: rgba(251, 113, 133, 0.55);
}

.reveal-btn {
	width: 48px;
	height: 48px;
	border-radius: 13px;
	border: 1px solid rgba(255, 255, 255, 0.14);
	background: rgba(255, 255, 255, 0.05);
	color: rgba(232, 235, 248, 0.75);
	display: flex;
	align-items: center;
	justify-content: center;
	cursor: pointer;
	flex-shrink: 0;
	transition: background 150ms ease;
}

.reveal-btn:hover {
	background: rgba(255, 255, 255, 0.1);
}

.reveal-btn svg {
	width: 19px;
	height: 19px;
}

.meter-block {
	margin-top: 14px;
}

.meter-track {
	height: 6px;
	border-radius: 999px;
	background: rgba(255, 255, 255, 0.08);
	overflow: hidden;
}

.meter-fill {
	height: 100%;
	border-radius: 999px;
	transition: width 320ms cubic-bezier(0.22, 1, 0.36, 1), background 320ms ease;
}

.meter-meta {
	display: flex;
	justify-content: space-between;
	margin-top: 7px;
	font-size: 11.5px;
}

.meter-tier {
	font-weight: 650;
	letter-spacing: 0.05em;
	text-transform: uppercase;
}

.meter-bits {
	color: rgba(232, 235, 248, 0.55);
	font-variant-numeric: tabular-nums;
}

.check-list {
	list-style: none;
	margin: 14px 0 0;
	padding: 0;
	display: grid;
	grid-template-columns: 1fr 1fr;
	gap: 7px 14px;
}

.check-list li {
	display: flex;
	align-items: center;
	gap: 7px;
	font-size: 11.8px;
	color: rgba(232, 235, 248, 0.45);
	transition: color 200ms ease;
}

.check-list li svg {
	width: 13px;
	height: 13px;
	flex-shrink: 0;
	color: rgba(232, 235, 248, 0.35);
	transition: color 200ms ease;
}

.check-list li.passed {
	color: rgba(232, 235, 248, 0.9);
}

.check-list li.passed svg {
	color: #34d399;
}

.preset-row {
	display: flex;
	flex-wrap: wrap;
	gap: 7px;
}

.preset-chip {
	padding: 7px 13px;
	border-radius: 999px;
	border: 1px solid rgba(255, 255, 255, 0.12);
	background: rgba(255, 255, 255, 0.04);
	color: rgba(232, 235, 248, 0.65);
	font-size: 12px;
	font-weight: 550;
	cursor: pointer;
	transition: background 150ms ease, border-color 150ms ease, color 150ms ease;
}

.preset-chip:hover {
	background: rgba(255, 255, 255, 0.09);
}

.preset-chip.active {
	background: rgba(138, 180, 255, 0.18);
	border-color: rgba(138, 180, 255, 0.45);
	color: #cfe0ff;
}

.custom-row {
	display: flex;
	align-items: center;
	gap: 10px;
	margin-top: 10px;
}

.custom-input {
	flex: 0 0 110px;
	height: 42px;
}

.custom-unit {
	font-size: 11.5px;
	color: rgba(232, 235, 248, 0.5);
}

.error-note {
	margin-bottom: 14px;
	font-size: 12.5px;
	color: #fb7185;
}

.submit-btn {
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

.submit-btn:hover:not(:disabled) {
	filter: brightness(1.08);
}

.submit-btn:active:not(:disabled) {
	transform: scale(0.985);
}

.submit-btn:disabled {
	opacity: 0.45;
	cursor: default;
}

.crypto-badge {
	margin-top: 12px;
	text-align: center;
	font-size: 10px;
	letter-spacing: 0.09em;
	text-transform: uppercase;
	color: rgba(232, 235, 248, 0.35);
}
</style>