export type WallpaperStyle = 'aurora' | 'topo' | 'voronoi' | 'flow';

interface Rng {
	next(): number;
	range(min: number, max: number): number;
	int(maxExclusive: number): number;
	pick<T>(items: T[]): T;
}

function mulberry32(seed: number): Rng {
	let a = seed >>> 0;
	const rng: Rng = {
		next(): number {
			a |= 0;
			a = (a + 0x6d2b79f5) | 0;
			let t = Math.imul(a ^ (a >>> 15), 1 | a);
			t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
			return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
		},
		range(min: number, max: number): number {
			return min + rng.next() * (max - min);
		},
		int(maxExclusive: number): number {
			return Math.floor(rng.next() * maxExclusive);
		},
		pick<T>(items: T[]): T {
			return items[Math.floor(rng.next() * items.length)];
		}
	};
	return rng;
}

export function seedWallpaper(): Rng {
	const seeds = new Uint32Array(4);
	crypto.getRandomValues(seeds);
	let acc = 2166136261;
	for (const s of seeds) {
		acc ^= s & 0xff;
		acc = Math.imul(acc, 16777619);
		acc ^= (s >>> 8) & 0xff;
		acc = Math.imul(acc, 16777619);
		acc ^= (s >>> 16) & 0xff;
		acc = Math.imul(acc, 16777619);
		acc ^= (s >>> 24) & 0xff;
		acc = Math.imul(acc, 16777619);
	}
	return mulberry32(acc);
}

function noise2(ix: number, iy: number, salt: number): number {
	let h = (ix * 374761393 + iy * 668265263 + salt * 1442695041) | 0;
	h = (h ^ (h >>> 13)) | 0;
	h = Math.imul(h, 1274126177);
	h = (h ^ (h >>> 16)) >>> 0;
	return h / 4294967296;
}

function smooth(t: number): number {
	return t * t * (3 - 2 * t);
}

function valueNoise(x: number, y: number, salt: number): number {
	const ix = Math.floor(x);
	const iy = Math.floor(y);
	const fx = smooth(x - ix);
	const fy = smooth(y - iy);
	const a = noise2(ix, iy, salt);
	const b = noise2(ix + 1, iy, salt);
	const c = noise2(ix, iy + 1, salt);
	const d = noise2(ix + 1, iy + 1, salt);
	return a + (b - a) * fx + (c - a) * fy + (a - b - c + d) * fx * fy;
}

function fbm(x: number, y: number, octaves: number, salt: number): number {
	let sum = 0;
	let amp = 0.5;
	let freq = 1;
	let norm = 0;
	for (let i = 0; i < octaves; i++) {
		sum += valueNoise(x * freq, y * freq, salt + i * 101) * amp;
		norm += amp;
		amp *= 0.5;
		freq *= 2.03;
	}
	return sum / norm;
}

interface Palette {
	bgTop: string;
	bgBottom: string;
	accentA: [number, number, number];
	accentB: [number, number, number];
	accentC: [number, number, number];
	stroke: string;
	strokeGlow: string;
}

const DARK: Palette = {
	bgTop: '#07090f',
	bgBottom: '#101425',
	accentA: [64, 205, 220],
	accentB: [138, 106, 240],
	accentC: [236, 106, 168],
	stroke: 'rgba(180,210,255,0.34)',
	strokeGlow: 'rgba(140,190,255,0.85)'
};

const LIGHT: Palette = {
	bgTop: '#f4f2ee',
	bgBottom: '#e4e6ef',
	accentA: [38, 148, 168],
	accentB: [104, 88, 208],
	accentC: [208, 92, 148],
	stroke: 'rgba(48,64,110,0.30)',
	strokeGlow: 'rgba(58,88,170,0.80)'
};

function rgba(c: [number, number, number], alpha: number): string {
	return `rgba(${c[0]},${c[1]},${c[2]},${alpha})`;
}

function fillBackground(ctx: CanvasRenderingContext2D, w: number, h: number, pal: Palette): void {
	const grad = ctx.createLinearGradient(0, 0, w * 0.35, h);
	grad.addColorStop(0, pal.bgTop);
	grad.addColorStop(1, pal.bgBottom);
	ctx.fillStyle = grad;
	ctx.fillRect(0, 0, w, h);
}

function vignette(ctx: CanvasRenderingContext2D, w: number, h: number, isDark: boolean): void {
	const grad = ctx.createRadialGradient(w / 2, h / 2, Math.min(w, h) * 0.35, w / 2, h / 2, Math.max(w, h) * 0.75);
	grad.addColorStop(0, 'rgba(0,0,0,0)');
	grad.addColorStop(1, isDark ? 'rgba(0,0,0,0.42)' : 'rgba(30,36,60,0.16)');
	ctx.fillStyle = grad;
	ctx.fillRect(0, 0, w, h);
}

function drawAurora(ctx: CanvasRenderingContext2D, w: number, h: number, rng: Rng, pal: Palette, isDark: boolean): void {
	fillBackground(ctx, w, h, pal);
	ctx.save();
	ctx.globalCompositeOperation = isDark ? 'screen' : 'multiply';

	const ribbons = rng.int(3) + 5;
	const accents = [pal.accentA, pal.accentB, pal.accentC];
	for (let r = 0; r < ribbons; r++) {
		const color = accents[r % accents.length];
		const baseY = rng.range(h * 0.1, h * 0.9);
		const amp = rng.range(h * 0.06, h * 0.2);
		const thickness = rng.range(h * 0.035, h * 0.13);
		const phase = rng.range(0, Math.PI * 2);
		const freq = rng.range(1.2, 2.6);
		const alpha = rng.range(0.10, 0.26);

		ctx.beginPath();
		for (let x = 0; x <= w; x += 12) {
			const t = x / w;
			const y = baseY + Math.sin(phase + t * Math.PI * freq) * amp + Math.sin(phase * 1.7 + t * Math.PI * 5.1) * amp * 0.22;
			if (x === 0) ctx.moveTo(x, y - thickness / 2);
			else ctx.lineTo(x, y - thickness / 2);
		}
		for (let x = w; x >= 0; x -= 12) {
			const t = x / w;
			const y = baseY + Math.sin(phase + t * Math.PI * freq) * amp + Math.sin(phase * 1.7 + t * Math.PI * 5.1) * amp * 0.22;
			ctx.lineTo(x, y + thickness / 2);
		}
		ctx.closePath();

		const grad = ctx.createLinearGradient(0, baseY - amp - thickness, 0, baseY + amp + thickness);
		grad.addColorStop(0, rgba(color, 0));
		grad.addColorStop(0.5, rgba(color, alpha));
		grad.addColorStop(1, rgba(color, 0));
		ctx.fillStyle = grad;
		ctx.shadowColor = rgba(color, 0.5);
		ctx.shadowBlur = 40;
		ctx.fill();
	}

	const orbs = rng.int(2) + 2;
	for (let o = 0; o < orbs; o++) {
		const color = accents[o % accents.length];
		const ox = rng.range(w * 0.1, w * 0.9);
		const oy = rng.range(h * 0.1, h * 0.9);
		const orad = rng.range(Math.min(w, h) * 0.18, Math.min(w, h) * 0.4);
		const grad = ctx.createRadialGradient(ox, oy, 0, ox, oy, orad);
		grad.addColorStop(0, rgba(color, 0.2));
		grad.addColorStop(1, rgba(color, 0));
		ctx.shadowBlur = 0;
		ctx.fillStyle = grad;
		ctx.fillRect(ox - orad, oy - orad, orad * 2, orad * 2);
	}
	ctx.restore();
	vignette(ctx, w, h, isDark);
}

function drawTopo(ctx: CanvasRenderingContext2D, w: number, h: number, rng: Rng, pal: Palette, isDark: boolean): void {
	const scale = 0.5;
	const nw = Math.max(2, Math.floor(w * scale));
	const nh = Math.max(2, Math.floor(h * scale));
	const salt = rng.int(1 << 20);
	const levels = 14;
	const zoom = rng.range(2.2, 4.6);
	const field = new Float32Array(nw * nh);
	for (let y = 0; y < nh; y++) {
		for (let x = 0; x < nw; x++) {
			field[y * nw + x] = fbm((x / nw) * zoom, (y / nh) * zoom, 4, salt);
		}
	}

	const off = document.createElement('canvas');
	off.width = nw;
	off.height = nh;
	const octx = off.getContext('2d');
	if (!octx) return;
	const img = octx.createImageData(nw, nh);
	const data = img.data;
	const bgA = pal.bgTop;
	const bgB = pal.bgBottom;
	const topR = parseInt(bgA.slice(1, 3), 16);
	const topG = parseInt(bgA.slice(3, 5), 16);
	const topB = parseInt(bgA.slice(5, 7), 16);
	const botR = parseInt(bgB.slice(1, 3), 16);
	const botG = parseInt(bgB.slice(3, 5), 16);
	const botB = parseInt(bgB.slice(5, 7), 16);
	const lineR = parseInt(pal.strokeGlow.slice(4, 7), 16) & 0xff;
	const glowA = isDark ? 0.9 : 0.75;

	for (let y = 0; y < nh; y++) {
		for (let x = 0; x < nw; x++) {
			const idx = y * nw + x;
			const v = field[idx];
			const band = Math.floor(v * levels);
			const t = y / nh;
			let r = topR + (botR - topR) * t;
			let g = topG + (botG - topG) * t;
			let b = topB + (botB - topB) * t;

			const bandAmt = 0.045;
			r += (v * 2 - 1) * bandAmt * 255 * 0.35;
			g += (v * 2 - 1) * bandAmt * 255 * 0.3;
			b += (v * 2 - 1) * bandAmt * 255 * 0.5;

			const right = x + 1 < nw ? field[idx + 1] : v;
			const down = y + 1 < nh ? field[idx + nw] : v;
			const edge =
				Math.floor(right * levels) !== band || Math.floor(down * levels) !== band;
			if (edge) {
				const near = Math.abs(v * levels - band);
				const intensity = 1 - Math.min(1, near / 0.18);
				r += (lineR - r) * glowA * (0.5 + 0.5 * intensity);
				g += (190 - g) * glowA * (0.5 + 0.5 * intensity) * 0.9;
				b += (255 - b) * glowA * (0.5 + 0.5 * intensity) * 0.95;
			}
			const o = idx * 4;
			data[o] = Math.min(255, Math.max(0, r));
			data[o + 1] = Math.min(255, Math.max(0, g));
			data[o + 2] = Math.min(255, Math.max(0, b));
			data[o + 3] = 255;
		}
	}
	octx.putImageData(img, 0, 0);
	ctx.imageSmoothingEnabled = true;
	ctx.imageSmoothingQuality = 'high';
	ctx.drawImage(off, 0, 0, nw, nh, 0, 0, w, h);
	vignette(ctx, w, h, isDark);
}

function drawVoronoi(ctx: CanvasRenderingContext2D, w: number, h: number, rng: Rng, pal: Palette, isDark: boolean): void {
	const sites: { x: number; y: number; hue: number; light: number }[] = [];
	const siteCount = rng.int(10) + 34;
	const accents = [pal.accentA, pal.accentB, pal.accentC];
	for (let i = 0; i < siteCount; i++) {
		sites.push({
			x: rng.range(-0.05, 1.05) * w,
			y: rng.range(-0.05, 1.05) * h,
			hue: rng.int(3),
			light: rng.range(0.25, 0.95)
		});
	}

	const scale = 0.35;
	const vw = Math.max(2, Math.floor(w * scale));
	const vh = Math.max(2, Math.floor(h * scale));
	const off = document.createElement('canvas');
	off.width = vw;
	off.height = vh;
	const octx = off.getContext('2d');
	if (!octx) return;
	const img = octx.createImageData(vw, vh);
	const data = img.data;

	for (let y = 0; y < vh; y++) {
		for (let x = 0; x < vw; x++) {
			const px = x / scale;
			const py = y / scale;
			let d1 = Infinity;
			let d2 = Infinity;
			let best = 0;
			for (let i = 0; i < siteCount; i++) {
				const dx = px - sites[i].x;
				const dy = py - sites[i].y;
				const d = dx * dx + dy * dy;
				if (d < d1) {
					d2 = d1;
					d1 = d;
					best = i;
				} else if (d < d2) {
					d2 = d;
				}
			}
			const site = sites[best];
			const accent = accents[site.hue];
			const edge = Math.sqrt(d2) - Math.sqrt(d1);
			const edgeGlow = Math.max(0, 1 - edge / (14 / scale));
			const shade = isDark ? 0.16 + site.light * 0.2 : 0.55 + site.light * 0.3;
			const base = isDark ? 14 : 235;
			let r = base + (accent[0] - base) * shade * 0.6;
			let g = base + (accent[1] - base) * shade * 0.6;
			let b = base + (accent[2] - base) * shade * 0.6;
			const gx = (px - site.x) / (w * 0.5);
			const gy = (py - site.y) / (h * 0.5);
			const sheen = Math.max(0, 1 - Math.abs(gx + gy) * 1.4);
			r += accent[0] * sheen * 0.14;
			g += accent[1] * sheen * 0.14;
			b += accent[2] * sheen * 0.14;
			if (edgeGlow > 0) {
				const er = isDark ? 150 : 70;
				const eg = isDark ? 190 : 90;
				const eb = isDark ? 240 : 180;
				r += (er - r) * edgeGlow * 0.85;
				g += (eg - g) * edgeGlow * 0.85;
				b += (eb - b) * edgeGlow * 0.85;
			}
			const o = (y * vw + x) * 4;
			data[o] = Math.min(255, Math.max(0, r));
			data[o + 1] = Math.min(255, Math.max(0, g));
			data[o + 2] = Math.min(255, Math.max(0, b));
			data[o + 3] = 255;
		}
	}
	octx.putImageData(img, 0, 0);
	ctx.imageSmoothingEnabled = true;
	ctx.imageSmoothingQuality = 'high';
	ctx.drawImage(off, 0, 0, vw, vh, 0, 0, w, h);

	ctx.save();
	ctx.globalAlpha = isDark ? 0.5 : 0.35;
	for (const site of sites) {
		ctx.beginPath();
		ctx.arc(site.x, site.y, 1.4, 0, Math.PI * 2);
		ctx.fillStyle = rgba(accents[site.hue], 0.6);
		ctx.fill();
	}
	ctx.restore();
	vignette(ctx, w, h, isDark);
}

function drawFlow(ctx: CanvasRenderingContext2D, w: number, h: number, rng: Rng, pal: Palette, isDark: boolean): void {
	fillBackground(ctx, w, h, pal);
	const k1 = rng.range(1.5, 3.5);
	const k2 = rng.range(1.5, 3.5);
	const ph1 = rng.range(0, Math.PI * 2);
	const ph2 = rng.range(0, Math.PI * 2);
	const swirl = rng.range(0.8, 1.8);
	const accents = [pal.accentA, pal.accentB, pal.accentC];

	const fieldAngle = (x: number, y: number): number => {
		const nx = x / w;
		const ny = y / h;
		return (
			Math.sin(nx * k1 * Math.PI + ph1) * Math.cos(ny * k2 * Math.PI + ph2) * Math.PI +
			Math.sin((nx + ny) * swirl * Math.PI) * 1.2
		);
	};

	const lines = rng.int(120) + 420;
	const steps = rng.int(14) + 46;
	const stepLen = Math.max(w, h) / 240;
	ctx.save();
	ctx.globalCompositeOperation = isDark ? 'screen' : 'multiply';
	ctx.lineCap = 'round';

	for (let i = 0; i < lines; i++) {
		let x = rng.range(0, w);
		let y = rng.range(0, h);
		const color = accents[rng.int(3)];
		const alpha = rng.range(0.05, 0.22);
		const width = rng.range(0.5, 1.7);
		ctx.strokeStyle = rgba(color, alpha);
		ctx.lineWidth = width;
		ctx.beginPath();
		ctx.moveTo(x, y);
		for (let s = 0; s < steps; s++) {
			const a = fieldAngle(x, y);
			x += Math.cos(a) * stepLen;
			y += Math.sin(a) * stepLen;
			if (x < -20 || x > w + 20 || y < -20 || y > h + 20) break;
			ctx.lineTo(x, y);
		}
		ctx.stroke();
	}
	ctx.restore();
	vignette(ctx, w, h, isDark);
}

export function drawProceduralWallpaper(canvas: HTMLCanvasElement, isDark: boolean): WallpaperStyle {
	const rng = seedWallpaper();
	const style = rng.pick<WallpaperStyle>(['aurora', 'topo', 'voronoi', 'flow']);
	const pal = isDark ? DARK : LIGHT;

	const dpr = Math.min(window.devicePixelRatio || 1, 2);
	const w = window.innerWidth;
	const h = window.innerHeight;
	canvas.width = Math.round(w * dpr);
	canvas.height = Math.round(h * dpr);
	canvas.style.width = `${w}px`;
	canvas.style.height = `${h}px`;

	const ctx = canvas.getContext('2d');
	if (!ctx) return style;
	ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

	if (style === 'aurora') drawAurora(ctx, w, h, rng, pal, isDark);
	else if (style === 'topo') drawTopo(ctx, w, h, rng, pal, isDark);
	else if (style === 'voronoi') drawVoronoi(ctx, w, h, rng, pal, isDark);
	else drawFlow(ctx, w, h, rng, pal, isDark);

	return style;
}