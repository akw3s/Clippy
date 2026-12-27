# Studio — Rust-Native All-in-One Workbench

**Status:** Draft for approval  
**Date:** 2026-12-27  
**License:** GPL-3.0-or-later  
**Target location once implementation starts:** `/home/akw3s/OpenSource-Studio/plan.md`

> **Assumption:** “built on Rust” means a native Rust application: a Cargo workspace with a native Rust UI, no Electron, Tauri, JavaScript, or TypeScript frontend. This replaces the earlier Tauri + React proposal.

---

## 1. Product definition

Studio is one fast, local-first desktop app with four modules sharing a single workbench:

| Module | What it is |
|---|---|
| **Code** | A practical code editor with LSP, project search, Git, and a terminal |
| **Notes** | An Obsidian-style Markdown vault with wikilinks, backlinks, tags, and search |
| **Remote** | An SSH terminal and FileZilla-style SFTP client with a transfer queue and remote editing |
| **Music** | A focused music sketchpad: sequencing, built-in instruments, mixing, MIDI input, WAV export |

They share one activity rail, command palette, quick open, tabs/splits, file watching, search infrastructure, settings, keybindings, notifications, and crash recovery.

### Product principles

1. **Local-first, plain files.** Notes are Markdown, code is ordinary files, music projects are versioned JSON plus sample files. The app database is rebuildable.
2. **One shell, independent modules.** A user can disable Music and never pay its complexity cost.
3. **Focused v1s.** Studio should not be a worse clone of four mature apps at once. Each module must be genuinely usable for its narrow scope before the next one starts.
4. **Keyboard-first.** Every action is reachable through the command palette and can have a keybinding.
5. **Offline by default.** No account, cloud sync, telemetry, or network access unless the user opens a remote connection.
6. **Open source under GPL-3.0-or-later.** First-party code is free software: copyright and license notices must be preserved, modifications must be identified, and distributed derivatives must remain open under the same license.

### Non-goals for v1

- No own sync/cloud service. Use Git, Syncthing, etc.
- No audio recording, VST3/CLAP/LV2 hosting, time-stretching, or full DAW automation.
- No third-party plugin SDK in v1. Built-in modules use internal interfaces; the public SDK comes after 1.0.
- No debugger (DAP), Mermaid rendering, graph view, canvas/whiteboard, REST/DB clients, or AI features in v1.
- No FUSE filesystem mounts for remote files.

---

## 2. Architecture

```text
┌──────────────────────── studio-ui (GPUI) ────────────────────────┐
│ Shell: activity rail, tabs/splits, sidebars, bottom panel,        │
│        command palette, quick open, modals, toasts, keymaps       │
│ Views: Code · Notes · Remote · Music · Terminal                   │
└───────────────────────────────┬───────────────────────────────────┘
                                │ commands, handles, progress, events
┌───────────────────────────────▼───────────────────────────────────┐
│ studio-kernel                                                     │
│ command registry · workspace/session · file-provider abstraction  │
│ settings · secrets access · recovery · background-job tracking    │
└──────┬───────────┬─────────────┬─────────────┬─────────────┬──────┘
       │           │             │             │             │
  studio-     studio-       studio-       studio-       studio-
  editor      code          notes         terminal      remote
  buffer,     LSP, Git,     Markdown,     PTY, VT       SSH, SFTP,
  layout,     search        links, FTS    emulation     transfers
  undo, IME        │
                   └────────────── studio-audio ───────────────────┐
                                  RT engine, transport, sequencer,   │
                                  instruments, effects, WAV export   │
└───────────────────────────────────────────────────────────────────┘
       │
  studio-storage: SQLite/FTS5, migrations, crash snapshots
```

### 2.1 Crate layout

Start with this Cargo workspace:

```text
crates/
  studio-app/        binary, service startup, OS integration
  studio-ui/         GPUI shell, theme, docking, widgets, views
  studio-kernel/     commands, sessions, workspace/file providers, jobs
  studio-editor/     rope buffer, edits, selections, undo, layout, input/IME
  studio-code/       LSP manager, Git, project search, diagnostics
  studio-notes/      Markdown model, wiki links, backlinks, note indexing
  studio-terminal/   PTY sessions, terminal state, screen model
  studio-remote/     SSH hosts, known_hosts, SFTP, transfer queue
  studio-audio/      real-time engine, sequencing, DSP, offline export
  studio-storage/    SQLite, FTS5, schema migrations, recovery snapshots
```

Rules:

- `studio-editor`, `studio-notes`, `studio-remote`, and `studio-audio` must not depend on GPUI; they are testable headless Rust libraries.
- Only `studio-ui` knows about GPUI types. If the UI toolkit has to change, the domain crates survive.
- Modules talk through typed Rust traits. UI-triggered actions go through a command registry (stable string IDs for keybindings/palette); long-running jobs return handles with progress and cancellation.

### 2.2 UI toolkit: GPUI, tightly pinned

Use **GPUI**, the Rust UI framework behind Zed, because it is proven for high-performance text-heavy desktop tools and custom-drawn GPU interfaces.

Risks and controls:

- GPUI’s API is still moving quickly. Pin an exact revision, keep toolkit-specific code behind `studio-ui`, and budget a regular upgrade window.
- Validate Linux, macOS, and Windows early. If a target platform is not viable, choose between dropping that platform temporarily or switching `studio-ui` to a more stable Rust toolkit such as iced. Do not maintain two UI shells.
- Build simple docking first: left sidebar, center tabs/splits, right sidebar, bottom panel. Floating panes and drag-to-redock come after v1.
- Reuse code from Zed, Lapce, Helix, or other projects only when the exact files are compatible with GPL-3.0-or-later and notices are preserved. AGPL, SSPL, and proprietary code is never copied into Studio. Architecture ideas are fine to learn from; copied code is not.

### 2.3 Execution model

| Work | Where it runs |
|---|---|
| Rendering, input, layout, focus | UI thread / GPUI |
| Filesystem I/O, index writes, search | Tokio runtime + blocking pool |
| Language servers | Child processes, JSON-RPC over stdio |
| Shells | PTY child processes; terminal state in app |
| SSH/SFTP | Tokio tasks; `russh` + `russh-sftp` |
| Audio | Dedicated control thread + real-time callback thread |
| Plugins (post-1.0) | Separate sandboxed process / WASM, with capabilities |

No disk, network, or database call may block the UI thread. Long operations are cancellable.

---

## 3. Module plans

### 3.1 Workbench and text engine (shared foundation)

This is the most important and most underestimated part of an all-Rust app.

**Workbench v1**

- Activity rail switching Code / Notes / Remote / Music.
- Sidebar, center tab group with splits, bottom panel (terminal, problems, output), status bar.
- Command palette, quick open, keyboard shortcuts, settings UI backed by a typed settings schema.
- Session restore: layout, open files, cursor positions, scroll positions.
- Crash recovery: periodic snapshots of dirty buffers; atomic file saves.

**Text engine v1**

- Rope-backed buffer (`ropey` or equivalent), edit transactions, undo/redo tree, selection anchors, clipboard.
- Unicode grapheme handling, tabs/soft wrap, scrolling, IME preedit, mouse selection.
- Virtualized line rendering; syntax highlighting with tree-sitter; bracket matching; auto-indent; comment toggle.
- Find/replace in file, go-to-line, LSP overlays (diagnostics, hover, completion).
- Large-file mode: above a threshold, open read-only or disable expensive features instead of freezing.

**Phase 0 spike:** compare building on `ropey` + `tree-sitter` with reusing a proven Rust editing core/module from an existing editor, subject to license and integration fit. The UI/render layer remains ours either way.

**After v1:** multi-cursor, code folding, minimap, inline note live-preview.

### 3.2 Code

**v1**

- File explorer with ignore rules, file watching, external-change detection.
- LSP client using installed servers: start with `rust-analyzer`, `typescript-language-server`, and `pyright`/`basedpyright`. Servers are detected on `PATH` or configured by path.
- Completion, hover, go-to-definition, diagnostics, format document, rename.
- Project search using the `ignore` + `grep-searcher` crates.
- Problems panel, output/channel panel.
- Git: status, staged/unstaged diffs, stage/unstage, commit. Use `gix` (pure Rust) where practical; fall back to the installed `git` CLI for operations not yet supported.
- Integrated local terminal.

**Later:** debugger via DAP, hunk staging, git history UI, tasks/run configurations, editor extension API.

### 3.3 Notes

A vault is simply a folder of Markdown files. Opening a vault in Studio adds indexing and note UI, not a proprietary format.

**v1**

- Markdown source editing with rendered preview side by side. Inline “live preview” is post-v1.
- Supported Markdown subset: headings, emphasis, lists, task lists, tables, blockquotes, code blocks, images, links, footnotes, YAML frontmatter.
- Wikilinks: `[[Note]]`, `[[Note|alias]]`, heading links, and embeds such as `![[image.png]]`; autocomplete and unresolved-link handling.
- Backlinks panel, tags, quick switcher, full-text search, daily notes, templates.
- Attachments stored in the vault; image rendering in preview.
- SQLite/FTS5 index rebuilt from files; no source of truth in the database.

**Deliberately deferred:** graph view, canvas/whiteboard, query blocks, unlinked mentions, and inline live preview.

**Pure-Rust limit:** Mermaid needs a browser-grade renderer, so it is not in v1. Math support is included only if a Rust math renderer meets quality expectations; otherwise it is deferred. Do not silently embed a web browser.

### 3.4 Remote — SSH and SFTP

Goal: a fast, trustworthy SSH/SFTP client that also lets you edit remote files without leaving the app.

**v1**

- Host manager: bookmarks, groups, read `~/.ssh/config`, import from config into the app DB.
- Authentication: key files, ssh-agent, passwords. Secrets go to the OS keychain, never plaintext SQLite.
- Host-key verification is mandatory: show fingerprint on first connection; reject changed keys; persist known hosts in `known_hosts` format.
- SSH terminal tab built on the shared terminal engine (xterm-like VT parsing via a Rust terminal emulator crate; PTY for local, SSH channel for remote).
- SFTP dual-pane browser: local and remote panes, navigation, breadcrumbs, mkdir, rename, delete, chmod, refresh.
- Transfer queue: upload/download, drag-and-drop, progress, bounded concurrency, cancellation, retry, resume where the server supports it. Keep throughput close to wire speed using pipelined SFTP requests.
- Remote workspace: open a remote folder, edit files through the same editor, save back. Cache opened files locally; before overwriting, compare remote mtime/size with what was opened and show a conflict dialog if the file changed.

**Later:** folder compare/sync, jump hosts, port forwarding, SSH config editing, FTP/WebDAV/S3. No FUSE mounts in v1.

**Security:** no custom cryptography. Use `russh`/`russh-sftp`; validate host-key handling against OpenSSH behavior; never log secrets, passwords, or private-key material.

### 3.5 Music — sketchpad, not a DAW

A focused tool for sketching ideas and exporting a mix. It is separate from the code/notes data model but shares the shell.

**v1**

- Native Rust audio engine: device output via `cpal`, MIDI input via `midir`, decoding via `symphonia`, WAV export via `hound`.
- Sample-accurate transport: play/pause/stop, tempo, loop region, metronome.
- Timeline with multiple tracks and clips; step sequencer and piano-roll editing for MIDI patterns.
- Built-in instruments: subtractive synth, sampler, drum kit.
- Mixer: per-track volume/pan/mute/solo, master gain, level meters.
- Basic effects: filter, EQ, delay, reverb.
- MIDI input from hardware or virtual ports.
- Offline WAV export using the same graph as playback, at 16- or 24-bit.
- Project folder: `project.studio.json` (schema-versioned) plus `samples/` and `renders/`; auto-save and atomic writes.

**Real-time rules**

- The audio callback never allocates, locks, logs, or waits on the UI.
- UI-to-audio control uses lock-free queues and smoothed parameters; metering uses atomics.
- The engine must run identically in offline export mode for deterministic renders.
- Validate glitch-free playback at 48 kHz / 128-frame buffers on target hardware during Phase 0.

**Later:** audio recording, automation lanes, VST3/CLAP/LV2 hosting, time-stretching, advanced editing, collaboration.

---

## 4. Data, storage, and security

### App data

| Data | Location |
|---|---|
| Workspace content | User’s folders, untouched plain files |
| Settings, layout, recent workspaces, connection metadata | SQLite in OS app-data directory |
| Search indexes | SQLite/FTS5, rebuildable |
| Dirty-buffer recovery snapshots | App-data recovery folder, user-only permissions |
| Passwords, key passphrases, tokens | OS keychain only |

### File-safety rules

- Save atomically: write a temporary file in the same directory, flush, then rename. Preserve permissions where possible and document platform differences.
- Detect external edits with file watching and mtime/size checks; never silently overwrite a changed file.
- Recovery snapshots cover unsaved buffers only and are deleted after a clean save/discard.
- Remote saves use upload-to-temp + rename where the server supports it; otherwise upload directly and warn.
- No secrets, file contents, or terminal output in logs.

### Privacy

No telemetry, analytics, or network calls in v1. Update checks are manual or explicitly opt-in, and updates must be signed and verified.

---

## 5. Open-source and GPL licensing

Studio is released under the **GNU General Public License v3.0 or later (GPL-3.0-or-later)**. The default copyright line is `Copyright (c) 2026 Studio contributors` until a maintainer or legal entity is chosen.

Copies, forks, and modified versions must keep the original copyright and license notices, identify their changes, and remain under GPL-3.0-or-later with corresponding source available. Removing attribution or presenting Studio as someone else’s original work is not permitted.

### Repository setup

- Root `LICENSE` with the standard GPL-3.0 text; `license = "GPL-3.0-or-later"` in the workspace `Cargo.toml`.
- `README.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, issue/PR templates, `CHANGELOG.md`, and `docs/adr/` for architecture decisions.
- Contributions are accepted under GPL-3.0-or-later (inbound = outbound) with Developer Certificate of Origin sign-off (`Signed-off-by`). No CLA unless relicensing is planned; decide that before accepting outside contributions.
- Optional `// SPDX-License-Identifier: GPL-3.0-or-later` headers in source files.

### Dependency and code-reuse policy

- **Allowed:** licenses compatible with GPL-3.0-or-later, including MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unicode-3.0, MPL-2.0, LGPL-2.1/3.0, and GPL-3.0.
- **Allowed as separate dependencies with care:** weak-copyleft licenses such as MPL-2.0 and LGPL (used by some audio/terminal crates), provided we ship notices and offer corresponding source for those crates as required. Avoid patching and vendoring them unless we are prepared to publish those patches.
- **Not allowed:** AGPL, SSPL, proprietary, or any license incompatible with GPL-3.0-or-later.
- Enforce the policy with `cargo-deny` in CI (licenses + security advisories). Generate third-party notices with `cargo-about` and ship them with every installer.
- Before copying code from another project, record source, commit, license, and attribution in `docs/third-party.md`. Projects such as Zed, Lapce, and Helix mix licenses across crates; check each crate/file, not just the repository-level license.
- Never vendor code or assets with unclear provenance.

### Assets

- First-party icons, logo, and documentation are GPL-3.0-or-later (or CC0/CC-BY), recorded in `ASSETS.md`.
- Bundle fonts only under OFL/Apache-2.0 with their license files and attribution (verify each font at bundling time).
- Demo samples and drum kits must be original or CC0; no ripped or commercially licensed audio.

### Community and release hygiene

- Public roadmap mirrors this plan; issues are labeled by module.
- Releases include source tarballs, installers, checksums, and third-party notices.
- Security reports go through `SECURITY.md`, not public issues.
- The post-1.0 plugin SDK is GPL-3.0-or-later and sandboxed; plugins may use any GPL-3.0-compatible license, and the host must not require linking proprietary native code into Studio.

---

## 6. Performance targets

These are release gates, measured on reference hardware:

| Area | Target |
|---|---|
| Startup | Interactive under 1.5 s warm |
| Typing | p95 input-to-paint under 16 ms in a 5,000-line file |
| File open | 1 MB text under 100 ms; very large files enter reduced mode rather than stalling |
| Search | First useful results under 150 ms in a typical repo/vault; cancellation under 50 ms |
| UI during transfers | 60 fps while transferring a multi-GB file |
| Audio | No dropouts for 30 minutes at 48 kHz / 128 frames on supported hardware |
| Remote editing | Save round-trip dominated by network latency, not app overhead |

Track benchmarks in CI where possible; add a manual release checklist for audio and real-network transfers.

---

## 7. Delivery plan

Durations are focused engineering time, not calendar promises. All-Rust UI and a native editor make Phase 1 larger than the Tauri alternative.

| Phase | Focus | Estimate | Exit criteria |
|---|---|---:|---|
| **0. Spikes** | CI on target OSes; GPUI shell; IME/text editing prototype; evaluate reusable Rust editor core (license + fit); terminal render; SFTP throughput; audio callback + offline export; accessibility check; `cargo-deny` allowlist and third-party notice setup | 2–3 weeks | Each risky assumption demonstrated or explicitly abandoned with a written decision; GPL license gate and dependency policy active in CI |
| **1. Shell + text engine** | Workspace/kernel, command bus, sessions, GPUI shell, tabs/splits, palette, quick open, editor buffer/undo/input/rendering, save/recovery, find/replace, local terminal | 5–7 weeks | Edit a 10k-line file at 60 fps; kill the app and recover dirty buffers; use the local terminal |
| **2. Code + Notes MVP** | LSP manager, diagnostics/completion/format, project search, Git status/diff/commit, file tree; Markdown preview, wikilinks, backlinks, tags, templates, daily notes, FTS | 7–9 weeks | Use Studio for a real repo and a real 1,000-note vault for a week without data loss |
| **3. Remote** | Host manager, ssh-agent/keys/keychain, strict host keys, SSH terminal, SFTP dual-pane, transfer queue, remote editing with conflict checks | 5–6 weeks | Connect with key + agent, reject a changed host key, transfer multi-GB files with cancel/resume, edit a remote file and catch a conflict |
| **4. Music sketchpad** | RT engine, transport, timeline, step sequencer/piano roll, synth/sampler/drums, mixer/effects, MIDI input, WAV export, project save/load | 8–12 weeks | Compose and export a 2-minute, 8-track sketch; reopen the project identically; no dropouts in a 30-minute soak |
| **5. Beta hardening** | Performance, accessibility, crash recovery drills, OS packaging/signing, signed updates, docs, third-party notices, bug fixing | 6–8 weeks | Signed installers on target OSes; license notices bundled; no P0/P1 bugs; upgrade and recovery tested |

**Totals:** roughly **33–45 focused weeks** (about 8–10 months) for one experienced Rust engineer; **5–8 months** for a small team. Real-world solo delivery to a polished beta is more likely **10–14 months**.

**Post-1.0, in likely order:** sandboxed plugin SDK; debugger; graph/canvas; recording and audio-plugin hosting; API/DB clients; optional sync.

---

## 8. Testing and quality

- `cargo fmt`, `cargo clippy -D warnings`, `cargo test` on Linux, macOS, and Windows.
- `cargo-deny` enforces the GPL-3.0-or-later-compatible license allowlist and checks security advisories; `cargo-about` generates third-party notices and CI verifies they are current; pinned toolchain and lockfile.
- Property tests for editor transactions/undo/selection invariants, Markdown link extraction, transfer-queue state, and audio buffer behavior.
- Integration tests with temporary workspaces and throwaway SQLite databases.
- LSP tests against a stub server; SSH/SFTP tests against Dockerized OpenSSH; PTY tests with a simple shell.
- Crash-recovery test: kill the process with unsaved buffers and verify restore/discard.
- Fuzz targets for Markdown, SSH config, project JSON, and file-provider boundaries.
- Audio: offline render tests with deterministic fixtures; real-device smoke test checklist; dropout counters during soaks.
- UI: headless/snapshot tests where GPUI supports them; otherwise automated model tests plus a scripted manual OS matrix.

---

## 9. Risks and mitigations

| Risk | Mitigation |
|---|---|
| GPUI is young and its API changes | Pin revision, isolate in `studio-ui`, validate all target OSes in Phase 0, define fallback before building views |
| Native Rust editor is months of work | Spike reuse options; ship a narrow but solid editor first; property-test core invariants; defer minimap/multi-cursor/live preview |
| Accessibility gaps in a custom GPU UI | Test AccessKit/screen-reader path in Phase 0; if inadequate, budget dedicated work or reconsider toolkit |
| Scope explosion across four modules | Phase gates: no next module until the previous exit criteria pass; modules can be disabled; “etc.” waits until after 1.0 |
| Audio dropouts/device differences | Native engine designed around RT rules; buffer/device settings; soak tests; document supported setups |
| SSH/SFTP edge cases | Use OpenSSH config/agent/known_hosts behavior, test against real servers, no custom crypto |
| Markdown fidelity and unsupported embeds | Define a supported subset explicitly; defer Mermaid; no hidden webview |
| License incompatibility from reused code or assets | GPL-3.0-or-later is fixed; `cargo-deny` allowlist gates CI; audit each crate/file before copying; no AGPL/SSPL/proprietary code; record provenance in `docs/third-party.md`; verify font/sample licenses |
| Too much platform-specific code | Keep OS integration thin and behind small adapters; CI on all targets from commit one |

---

## 10. Decisions to confirm

1. **UI toolkit:** GPUI is the recommendation. Confirm, or choose iced/Slint before Phase 1.
2. **Platform priority:** Linux, macOS, and Windows from day one, or one primary platform first?
3. **Music scope:** Confirm “sketchpad with built-in instruments and WAV export” for v1; a full DAW needs a separate plan.
4. **Strictness of “Rust-native”:** This plan assumes no embedded WebView. If a WebView is acceptable for specific rendering features, that changes the Markdown/Mermaid and UI strategy.
5. **Team size:** Solo or small team determines whether the phases run sequentially or partly in parallel after Phase 1.
6. **Copyright holder:** Who is named in `LICENSE` — “Studio contributors” by default, or a person/organization?
