import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';

export default defineConfig({
	plugins: [vue()],
	base: './',
	clearScreen: false,
	optimizeDeps: {
		include: [
			'vue',
			'@tauri-apps/api/core',
			'@tauri-apps/api/event',
			'@tauri-apps/api/webview',
		],
	},
	build: {
		outDir: 'dist',
		emptyOutDir: true,
		target: 'es2022',
	},
	server: {
		host: '127.0.0.1',
		port: 5173,
		strictPort: true,
		watch: {
			ignored: [
				'**/.apks/**',
				'**/.apks-extracted/**',
				'**/.tools/**',
				'**/.temp/**',
				'**/.scratchpad/**',
				'**/src-tauri/**',
				'**/release/**',
				'**/data/**',
				'**/dist/**',
			],
		},
		warmup: {
			clientFiles: ['./src/main.ts', './src/App.vue', './src/screens/*.vue'],
		},
	},
});
