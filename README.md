# Google Photos - Rebuild

Desktop client for Google Photos built with Tauri v2, Rust, and Vue 3.

## Features

- In-window embedded Google sign-in (`EmbeddedSetup`) with theme-aware UI (`light`, `dark`, `system`)
- Multi-account management with quick top-bar account switcher, per-account labels, backup preferences, and in-window Google Account portal
- Device profile spoofing (`Pixel`, `Pixel XL`, `Pixel 2`) with Android GSF checkin
- Local SQLite media library, albums, search, and backup queue
- Full JSON export and import for settings, device identity, and accounts

## Development

```bash
npm install
npm run dev
```

## Build & Test

```bash
npm run typecheck
npm run test:rust
npm run tauri:build
```
