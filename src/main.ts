import { createApp } from 'vue';
import App from './App.vue';
import './styles.css';

try {
	const saved = localStorage.getItem('gphotos.theme');
	const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
	const resolved = saved === 'light' || saved === 'dark' ? saved : prefersDark ? 'dark' : 'light';
	document.documentElement.setAttribute('data-theme', resolved);
} catch {}

createApp(App).mount('#root');
