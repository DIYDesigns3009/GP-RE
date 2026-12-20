# APK Reverse Engineering & Re-Implementation Rules

## 1. Strict Workspace & System Safety Boundary
- **Workspace-only operations:** Perform ALL file reads, writes, downloads, tool installations, extractions, builds, and scratchpad notes strictly inside the current workspace directory (`./`).
- **Never access outside paths:** Do NOT read, write, move, delete, or inspect files outside the current workspace (no `~`, `$HOME`, `/tmp`, `/var`, `/opt`, `/usr/local`, parent directories `../`, or system-wide paths).
- **Never touch system-wide state:** Do NOT run global package installs (`npm install -g`, `pip install` outside a workspace venv, `apt`, `brew`, `choco`, `winget`, system environment edits, or registry/service changes).
- **System safety:** Never run destructive or system-altering commands (`sudo`, `rm -rf /`, `chmod -R 777`, firewall/network changes, killing unrelated processes, or modifying system binaries). If an operation risks affecting anything outside `./`, stop and ask first.

## 2. Workspace Directory Layout
Keep all artifacts organized in these workspace-local folders:
- `.apks/` - Raw input `.apk`, `.xapk`, `.apkm`, or `.aab` files placed in the workspace.
- `.apks-extracted/` - Decompiled/unpacked outputs (e.g., `apktool` resource/smali trees, `jadx` decompiled source/resources, unpacked zip/asset dumps). Organize by app/version subfolder.
- `.tools/` - Workspace-local reverse engineering and build tools (e.g., `apktool`, `jadx`, local JDK/JRE or SDK tools if needed). Always invoke binaries/scripts from `./.tools/` with `PATH` scoped to `./.tools/...` when running commands.
- `.temp/` - Ephemeral working files, intermediate archives, logs, and scratch builds. Safe to clean up once a step completes.
- `.scratchpad/` - Persistent reverse-engineering notes: manifest/permission findings, UI flows, data models, network endpoints/protocols, third-party SDK notes, and rebuild mapping checklists.
- `.rebuilt/` - Optional repackaged/signed test APKs if APK repackaging is needed; never overwrite originals in `.apks/`.
- `.src/` - Target tech-stack application source code (structure according to the chosen stack, e.g., web, Flutter, React Native, Tauri, desktop, or backend).

## 3. Tooling & Local Installation Protocol
- **Check workspace first:** Before running any reverse-engineering tool (such as `apktool` or `jadx`), check if it already exists inside `./.tools/`.
- **Install locally only:** If a required tool is not present in `./.tools/`, download/unpack it exclusively into `./.tools/` (and cache archives in `./.temp/`). Do NOT install tools globally on the host OS.
- **No external network surprises:** Only fetch tools or dependencies needed for the task, keep them inside `./.tools/` or the project's local dependency folder, and never write credentials, tokens, or secrets into tracked files.

## 4. Reverse Engineering & Rebuilding Workflow
1. **Inventory & Plan:** Inspect `./.apks/` first. Write an initial analysis plan and findings summary to `./.scratchpad/` before bulk extraction or code generation.
2. **Extract & Decompile:** Output unpacked resources, smali, and decompiled code into `./.apks-extracted/<app-name>/` using tools from `./.tools/`. Keep intermediate files in `./.temp/`.
3. **Document Behavior in `.scratchpad/`:** Record:
   - App identity, package name, permissions, and entry points (`AndroidManifest.xml`).
   - Screens, navigation flows, state/storage mechanisms, and assets.
   - External APIs/services and edge cases (flag any obfuscated or native/JNI code that requires manual verification).
4. **Rebuild in Target Tech Stack:** Implement the equivalent application cleanly in `./src/` (or agreed target directory) using the requested tech stack. Do not copy raw smali or unverified third-party blobs blindly; recreate behavior cleanly and idiomatically.
5. **Verify & Clean Up:** Run tests/builds for the new stack inside the workspace, keep `.scratchpad/` updated with what was built vs. what needs human review, and clear stale files from `./.temp/` when done.

## 5. Session & Context Hygiene
- Keep `CLAUDE.md` focused on durable rules and workspace conventions.
- Put evolving reverse-engineering notes, hypotheses, and checklists in `./.scratchpad/` rather than bloating `CLAUDE.md`.
- Never read or expose sensitive files (`.env`, keystores, signing keys, tokens) outside the workspace, and warn before committing any keys or secrets.