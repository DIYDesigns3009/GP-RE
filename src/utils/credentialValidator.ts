export type CredentialMode = 'pin' | 'password';

export type RiskTier = 'critical' | 'weak' | 'fair' | 'strong' | 'quantum';

export interface RiskTierMeta {
	tier: RiskTier;
	label: string;
	color: string;
	glow: string;
}

export const RISK_TIERS: RiskTierMeta[] = [
	{ tier: 'critical', label: 'Critical', color: '#f43f5e', glow: 'rgba(244,63,94,0.45)' },
	{ tier: 'weak', label: 'Weak', color: '#fb923c', glow: 'rgba(251,146,60,0.42)' },
	{ tier: 'fair', label: 'Fair', color: '#fbbf24', glow: 'rgba(251,191,36,0.38)' },
	{ tier: 'strong', label: 'Strong', color: '#34d399', glow: 'rgba(52,211,153,0.38)' },
	{ tier: 'quantum', label: 'Quantum-Ready', color: '#818cf8', glow: 'rgba(129,140,248,0.45)' }
];

export const WEAK_PIN_BLOCKLIST = [
	'123456',
	'654321',
	'012345',
	'000000',
	'112233',
	'121212',
	'123123',
	'696969',
	'987654'
];

export const KEYBOARD_SEQUENCES = ['qwerty', 'asdfgh', 'zxcvbn', '12345', 'abcde', 'password'];

export const DICTIONARY_WORDS = [
	'password',
	'admin',
	'welcome',
	'hello',
	'love',
	'god',
	'monkey',
	'dragon',
	'master',
	'qwerty',
	'letmein',
	'sunshine',
	'princess',
	'football',
	'google',
	'photos',
	'backup',
	'access'
];

export interface CheckItem {
	id: string;
	label: string;
	passed: boolean;
}

export type PinBadge = 'none' | 'good' | 'moderate' | 'high';

export interface PinValidation {
	value: string;
	length: boolean;
	complete: boolean;
	checks: CheckItem[];
	valid: boolean;
	badge: PinBadge;
	badgeLabel: string;
}

export interface PasswordValidation {
	value: string;
	checks: CheckItem[];
	valid: boolean;
	entropyBits: number;
	tier: RiskTier;
	tierMeta: RiskTierMeta;
	strengthPct: number;
}

const PIN_REGEX = /^\d{6}$/;

function hasRepeatedRun(value: string, run: number): boolean {
	for (let i = 0; i + run <= value.length; i++) {
		let same = true;
		for (let j = i + 1; j < i + run; j++) {
			if (value[j] !== value[i]) {
				same = false;
				break;
			}
		}
		if (same) return true;
	}
	return false;
}

function isConsecutivePin(pin: string): boolean {
	if (pin.length !== 6) return false;
	for (let i = 0; i < 5; i++) {
		const a = pin.charCodeAt(i);
		const b = pin.charCodeAt(i + 1);
		if (a + 1 !== b && a - 1 !== b) return false;
	}
	return true;
}

export function validatePin(pin: string): PinValidation {
	const checks: CheckItem[] = [];
	const length = PIN_REGEX.test(pin);
	checks.push({ id: 'format', label: 'Exactly 6 digits', passed: length });

	let distinct = true;
	for (let i = 1; i < pin.length; i++) {
		if (pin[i] !== pin[0]) {
			distinct = false;
			break;
		}
	}
	checks.push({ id: 'distinct', label: 'Not all identical', passed: !distinct });
	checks.push({ id: 'sequence', label: 'Not a sequence (123456)', passed: !isConsecutivePin(pin) });
	checks.push({
		id: 'weak',
		label: 'Not a weak PIN (000000, 121212…)',
		passed: !WEAK_PIN_BLOCKLIST.includes(pin)
	});

	const valid = length && checks.slice(1).every((c) => c.passed);

	let badge: PinBadge = 'none';
	let badgeLabel = '';
	if (pin.length === 0) {
		badge = 'none';
	} else if (!length) {
		badge = 'high';
		badgeLabel = 'High Risk';
	} else if (!valid) {
		badge = 'moderate';
		badgeLabel = 'Moderate';
	} else {
		badge = 'good';
		badgeLabel = 'Good';
	}

	return { value: pin, length, complete: pin.length === 6, checks, valid, badge, badgeLabel };
}

export function estimateEntropyBits(password: string): number {
	if (!password) return 0;
	let pool = 0;
	if (/[a-z]/.test(password)) pool += 26;
	if (/[A-Z]/.test(password)) pool += 26;
	if (/[0-9]/.test(password)) pool += 10;
	if (/[^A-Za-z0-9\s]/.test(password)) pool += 33;
	if (/[\s]/.test(password)) pool += 1;
	if (pool === 0) return 0;

	let bits = password.length * Math.log2(pool);
	const lower = password.toLowerCase();

	if (hasRepeatedRun(lower, 3)) bits *= 0.72;
	if (KEYBOARD_SEQUENCES.some((seq) => lower.includes(seq))) bits *= 0.62;
	if (DICTIONARY_WORDS.some((word) => lower.includes(word))) bits *= 0.6;

	return Math.max(0, bits);
}

export function entropyTier(bits: number): RiskTier {
	if (bits < 35) return 'critical';
	if (bits < 55) return 'weak';
	if (bits < 75) return 'fair';
	if (bits < 100) return 'strong';
	return 'quantum';
}

export function tierMeta(tier: RiskTier): RiskTierMeta {
	return RISK_TIERS.find((t) => t.tier === tier) ?? RISK_TIERS[0];
}

export function strengthPercent(bits: number): number {
	return Math.min(100, Math.max(0, Math.round((bits / 128) * 100)));
}

export function validatePassword(password: string): PasswordValidation {
	const checks: CheckItem[] = [
		{ id: 'length', label: 'At least 10 characters', passed: password.length >= 10 },
		{ id: 'upper', label: 'One uppercase letter', passed: /[A-Z]/.test(password) },
		{ id: 'lower', label: 'One lowercase letter', passed: /[a-z]/.test(password) },
		{ id: 'digit', label: 'One digit', passed: /[0-9]/.test(password) },
		{ id: 'symbol', label: 'One symbol', passed: /[^A-Za-z0-9]/.test(password) },
		{
			id: 'repeat',
			label: 'No 3+ repeated characters',
			passed: !hasRepeatedRun(password.toLowerCase(), 3)
		},
		{
			id: 'sequence',
			label: 'No qwerty / 12345 sequences',
			passed: !KEYBOARD_SEQUENCES.some((seq) => password.toLowerCase().includes(seq))
		}
	];

	const valid =
		checks.every((c) => c.passed) &&
		!/password/i.test(password);

	const bits = estimateEntropyBits(password);
	const tier = entropyTier(bits);

	return {
		value: password,
		checks,
		valid,
		entropyBits: bits,
		tier,
		tierMeta: tierMeta(tier),
		strengthPct: strengthPercent(bits)
	};
}