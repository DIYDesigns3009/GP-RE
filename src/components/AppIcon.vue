<script setup lang="ts">
export type IconName =
	| 'photos'
	| 'albums'
	| 'search'
	| 'upload'
	| 'download'
	| 'settings'
	| 'account'
	| 'users'
	| 'logs'
	| 'refresh'
	| 'star'
	| 'star-filled'
	| 'trash'
	| 'plus'
	| 'close'
	| 'pause'
	| 'stop'
	| 'play'
	| 'folder'
	| 'shield'
	| 'check'
	| 'alert'
	| 'copy'
	| 'chevron-left'
	| 'chevron-down'
	| 'arrow-up'
	| 'arrow-down'
	| 'chevrons-up'
	| 'chevrons-down'
	| 'logout'
	| 'key'
	| 'globe'
	| 'lock'
	| 'file'
	| 'video'
	| 'sun'
	| 'moon'
	| 'monitor'
	| 'grip'
	| 'maximize'
	| 'minimize'
	| 'edit'
	| 'grid'
	| 'list';

withDefaults(
	defineProps<{
		name: IconName;
		size?: number;
	}>(),
	{ size: 17 }
);
</script>

<template>
	<svg
		:width="size"
		:height="size"
		viewBox="0 0 24 24"
		fill="none"
		stroke="currentColor"
		stroke-width="1.8"
		stroke-linecap="round"
		stroke-linejoin="round"
		aria-hidden="true"
		class="app-icon"
	>
		<template v-if="name === 'photos'">
			<rect x="3" y="3" width="18" height="18" rx="3" />
			<circle cx="8.5" cy="8.5" r="1.5" />
			<path d="M21 15l-5-5L5 21" />
		</template>
		<template v-else-if="name === 'albums'">
			<rect x="3" y="4" width="7" height="7" rx="1.5" />
			<rect x="14" y="4" width="7" height="7" rx="1.5" />
			<rect x="3" y="14" width="7" height="7" rx="1.5" />
			<rect x="14" y="14" width="7" height="7" rx="1.5" />
		</template>
		<template v-else-if="name === 'search'">
			<circle cx="11" cy="11" r="7" />
			<path d="M21 21l-4.35-4.35" />
		</template>
		<template v-else-if="name === 'upload'">
			<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
			<polyline points="17 8 12 3 7 8" />
			<line x1="12" y1="3" x2="12" y2="15" />
		</template>
		<template v-else-if="name === 'download'">
			<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
			<polyline points="7 10 12 15 17 10" />
			<line x1="12" y1="15" x2="12" y2="3" />
		</template>
		<template v-else-if="name === 'settings'">
			<circle cx="12" cy="12" r="3" />
			<path
				d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.604.852.997 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"
			/>
		</template>
		<template v-else-if="name === 'account'">
			<path d="M20 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2" />
			<circle cx="12" cy="7" r="4" />
		</template>
		<template v-else-if="name === 'users'">
			<path d="M17 21v-2a4 4 0 0 0-4-4H5a4 4 0 0 0-4 4v2" />
			<circle cx="9" cy="7" r="4" />
			<path d="M23 21v-2a4 4 0 0 0-3-3.87" />
			<path d="M16 3.13a4 4 0 0 1 0 7.75" />
		</template>
		<template v-else-if="name === 'logs'">
			<polyline points="4 17 10 11 4 5" />
			<line x1="12" y1="19" x2="20" y2="19" />
		</template>
		<template v-else-if="name === 'refresh'">
			<polyline points="23 4 23 10 17 10" />
			<path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10" />
		</template>
		<template v-else-if="name === 'star'">
			<polygon
				points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"
			/>
		</template>
		<template v-else-if="name === 'star-filled'">
			<polygon
				fill="currentColor"
				points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"
			/>
		</template>
		<template v-else-if="name === 'trash'">
			<polyline points="3 6 5 6 21 6" />
			<path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6" />
			<path d="M10 11v6" />
			<path d="M14 11v6" />
			<path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2" />
		</template>
		<template v-else-if="name === 'plus'">
			<line x1="12" y1="5" x2="12" y2="19" />
			<line x1="5" y1="12" x2="19" y2="12" />
		</template>
		<template v-else-if="name === 'close'">
			<line x1="18" y1="6" x2="6" y2="18" />
			<line x1="6" y1="6" x2="18" y2="18" />
		</template>
		<template v-else-if="name === 'pause'">
			<rect x="6" y="4" width="4" height="16" rx="1" />
			<rect x="14" y="4" width="4" height="16" rx="1" />
		</template>
		<template v-else-if="name === 'stop'">
			<rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor" stroke="none" />
		</template>
		<template v-else-if="name === 'play'">
			<polygon points="6 4 20 12 6 20 6 4" />
		</template>
		<template v-else-if="name === 'folder'">
			<path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" />
		</template>
		<template v-else-if="name === 'shield'">
			<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
		</template>
		<template v-else-if="name === 'check'">
			<polyline points="20 6 9 17 4 12" />
		</template>
		<template v-else-if="name === 'alert'">
			<circle cx="12" cy="12" r="10" />
			<line x1="12" y1="8" x2="12" y2="12" />
			<line x1="12" y1="16" x2="12.01" y2="16" />
		</template>
		<template v-else-if="name === 'copy'">
			<rect x="9" y="9" width="13" height="13" rx="2" />
			<path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
		</template>
		<template v-else-if="name === 'chevron-left'">
			<polyline points="15 18 9 12 15 6" />
		</template>
		<template v-else-if="name === 'chevron-down'">
			<polyline points="6 9 12 15 18 9" />
		</template>
		<template v-else-if="name === 'logout'">
			<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4" />
			<polyline points="16 17 21 12 16 7" />
			<line x1="21" y1="12" x2="9" y2="12" />
		</template>
		<template v-else-if="name === 'key'">
			<path
				d="M21 2l-2 2m-7.61 7.61a5.5 5.5 0 1 1-7.778 7.778 5.5 5.5 0 0 1 7.777-7.777zm0 0L15.5 7.5m0 0l3 3L22 7l-3-3m-3.5 3.5L19 4"
			/>
		</template>
		<template v-else-if="name === 'globe'">
			<circle cx="12" cy="12" r="10" />
			<line x1="2" y1="12" x2="22" y2="12" />
			<path
				d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"
			/>
		</template>
		<template v-else-if="name === 'lock'">
			<rect x="3" y="11" width="18" height="11" rx="2" />
			<path d="M7 11V7a5 5 0 0 1 10 0v4" />
		</template>
		<template v-else-if="name === 'file'">
			<path d="M13 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9z" />
			<polyline points="13 2 13 9 20 9" />
		</template>
		<template v-else-if="name === 'sun'">
			<circle cx="12" cy="12" r="5" />
			<line x1="12" y1="1" x2="12" y2="3" />
			<line x1="12" y1="21" x2="12" y2="23" />
			<line x1="4.22" y1="4.22" x2="5.64" y2="5.64" />
			<line x1="18.36" y1="18.36" x2="19.78" y2="19.78" />
			<line x1="1" y1="12" x2="3" y2="12" />
			<line x1="21" y1="12" x2="23" y2="12" />
			<line x1="4.22" y1="19.78" x2="5.64" y2="18.36" />
			<line x1="18.36" y1="5.64" x2="19.78" y2="4.22" />
		</template>
		<template v-else-if="name === 'moon'">
			<path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />
		</template>
		<template v-else-if="name === 'video'">
			<rect x="2" y="4" width="15" height="16" rx="2" />
			<polygon points="17 9 22 6 22 18 17 15 17 9" />
		</template>
		<template v-else-if="name === 'arrow-up'">
			<line x1="12" y1="19" x2="12" y2="5" />
			<polyline points="5 12 12 5 19 12" />
		</template>
		<template v-else-if="name === 'arrow-down'">
			<line x1="12" y1="5" x2="12" y2="19" />
			<polyline points="19 12 12 19 5 12" />
		</template>
		<template v-else-if="name === 'chevrons-up'">
			<polyline points="17 11 12 6 7 11" />
			<polyline points="17 18 12 13 7 18" />
		</template>
		<template v-else-if="name === 'chevrons-down'">
			<polyline points="7 6 12 11 17 6" />
			<polyline points="7 13 12 18 17 13" />
		</template>
		<template v-else-if="name === 'monitor'">
			<rect x="2" y="3" width="20" height="14" rx="2" />
			<line x1="8" y1="21" x2="16" y2="21" />
			<line x1="12" y1="17" x2="12" y2="21" />
		</template>
		<template v-else-if="name === 'grip'">
			<circle cx="9" cy="6" r="1.2" fill="currentColor" stroke="none" />
			<circle cx="15" cy="6" r="1.2" fill="currentColor" stroke="none" />
			<circle cx="9" cy="12" r="1.2" fill="currentColor" stroke="none" />
			<circle cx="15" cy="12" r="1.2" fill="currentColor" stroke="none" />
			<circle cx="9" cy="18" r="1.2" fill="currentColor" stroke="none" />
			<circle cx="15" cy="18" r="1.2" fill="currentColor" stroke="none" />
		</template>
		<template v-else-if="name === 'maximize'">
			<polyline points="15 3 21 3 21 9" />
			<polyline points="9 21 3 21 3 15" />
			<line x1="21" y1="3" x2="14" y2="10" />
			<line x1="3" y1="21" x2="10" y2="14" />
		</template>
		<template v-else-if="name === 'minimize'">
			<polyline points="4 14 10 14 10 20" />
			<polyline points="20 10 14 10 14 4" />
			<line x1="14" y1="10" x2="21" y2="3" />
			<line x1="3" y1="21" x2="10" y2="14" />
		</template>
		<template v-else-if="name === 'edit'">
			<path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7" />
			<path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z" />
		</template>
		<template v-else-if="name === 'grid'">
			<rect x="3" y="3" width="7" height="7" rx="1" />
			<rect x="14" y="3" width="7" height="7" rx="1" />
			<rect x="3" y="14" width="7" height="7" rx="1" />
			<rect x="14" y="14" width="7" height="7" rx="1" />
		</template>
		<template v-else-if="name === 'list'">
			<line x1="8" y1="6" x2="21" y2="6" />
			<line x1="8" y1="12" x2="21" y2="12" />
			<line x1="8" y1="18" x2="21" y2="18" />
			<line x1="3" y1="6" x2="3.01" y2="6" />
			<line x1="3" y1="12" x2="3.01" y2="12" />
			<line x1="3" y1="18" x2="3.01" y2="18" />
		</template>
	</svg>
</template>

<style scoped>
.app-icon {
	flex-shrink: 0;
	display: inline-block;
}
</style>
