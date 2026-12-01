# src (Fadunar Frontend)

## Overview
Provides the vanilla HTML/CSS/JS desktop UI for Fadunar served via Tauri's `frontendDist` (`../src`) with `withGlobalTauri: true`. Manages user preferences in `localStorage`, handles native drag-and-drop ZIP classification, dispatches decoupled metadata resolution (`resolveQueue`) and extraction (`extractQueue`) queues, surfaces failed/incomplete lookups in a non-blocking held-items panel (`#held-panel`), renders real-time per-task progress bars, history entries (with fallback badges), and logs, and sends completion desktop notifications.

## Interface
- `[main.js:window.__TAURI__.core]` / `[main.js:window.__TAURI__.event]` — Global Tauri IPC (`invoke`) and event (`listen`) APIs.
- `[main.js:invoke('select_directory')]` — Opens the native output folder picker via `#btn-select-folder`.
- `[main.js:invoke('classify_dropped_files')]` — Sends dropped paths `{ paths }` to Rust and receives `{ valid, ignored_non_zip, ignored_unknown_id }`.
- `[main.js:invoke('resolve_metadata')]` — Dispatches `{ filePathStr, template }` and receives `{ work_id, ready, metadata, fallback_preview, issue_kind, issue_message }`.
- `[main.js:invoke('extract_work_zip')]` — Dispatches `{ taskId, filePathStr, outputBase, template, metadata, duplicateAction, deleteOriginal, isFallback }` per queued or confirmed-fallback ZIP.
- `[main.js:invoke('open_folder')]` — Opens an extracted folder from history item `.btn-open-folder` buttons (`{ path }`).
- `[main.js:invoke('plugin:notification|is_permission_granted' | 'request_permission' | 'notify')]` — Manages OS desktop notification permissions and notifications (`title: 'Fadunar'`).
- `[main.js:listen('tauri://drag-drop' | 'tauri://drag-enter' | 'tauri://drag-leave' | 'extract-progress')]` — Handles native window file drops and backend progress updates (`{ task_id, file, current, total }`).
- `[index.html]` — Defines settings inputs (`#btn-reset-settings`, `#default-folder`, `#btn-select-folder`, `#naming-template`, `#concurrency-limit`, `#duplicate-action`, `#delete-original`, `#notify-min-files`, `#notify-min-time`), `#drop-zone`, `#queue-status-container`, `#queue-progress-text`, `#progress-bars-container`, `#held-panel` (`#held-summary`, `#btn-held-retry-all`, `#btn-held-fallback-all`, `#btn-held-skip-all`, `#held-list`), `#history-panel` (`#history-list`, `#history-empty`), and `#task-queue`.
- `[main.js:localStorage]` — Keys: `defaultFolder`, `namingTemplate`, `concurrencyLimit`, `duplicateAction`, `deleteOriginal`, `notifyMinFiles`, `notifyMinTime`.
- `[main.js]` internal state & helpers — Queues/state (`resolveQueue`, `extractQueue`, `heldItems`, `inFlightPaths`, `activeProgressBars`), helpers (`clampInt`, `nextTaskId`, `extractFileName`, `updateQueueUI`, `renderHeldPanel`, `retryHeldItems`, `fallbackHeldItems`, `skipHeldItems`, `pumpResolveQueue`, `pumpExtractQueue`, `checkQueuesDrained`, `resolveSingleItem`, `createProgressElement`, `appendHistoryEntry`, `extractSingleZip`, `checkAndSendNotification`, `addTask`).

## Invariants
- `[main.js:contextmenu]` — Default browser context menu is suppressed globally via `e.preventDefault()`.
- `[index.html:#default-folder]` — Marked `readonly` so output paths are only populated through `select_directory` or persisted `localStorage`.
- `[main.js:clampInt]` — Parses numeric inputs in base 10 with fallback defaults and bounds: `concurrencyLimit` in `[1, 20]` (fallback `3`), `notifyMinFiles >= 1` (fallback `3`), and `notifyMinTime >= 1` (fallback `30`).
- `[main.js:tauri://drag-drop]` — Ignores drops when `rawFiles` is empty or `defaultFolderInput.value.trim()` is empty; filters `validFiles` against `inFlightPaths` so already-queued, active, or held paths cannot be double-enqueued.
- `[main.js:pumpResolveQueue]` / `[main.js:pumpExtractQueue]` — Caps concurrent `resolve_metadata` calls at `RESOLVE_CONCURRENCY = 8` independently of `extractQueue`, which is capped at `clampInt(concurrencyLimitInput.value, 3, 1, 20)`.
- `[main.js:heldItems]` — Snapshots `{ outputBase, template }` at resolve time so **フォールバック解凍** uses the exact settings matching `fallback_preview` (with live `#duplicate-action` and `#delete-original`), whereas **再試行** reads live `#default-folder` and `#naming-template`; removes items from `heldItems` on click before re-enqueueing to prevent duplicate clicks, keeping `filePath` in `inFlightPaths` on fallback extraction failure and deleting from `inFlightPaths` on extraction success, non-fallback extraction error, `resolve_metadata` rejection, or **スキップ**.
- `[main.js:extractSingleZip]` — Always removes `taskId` from `activeProgressBars`, detaches `progressEl`, decrements `activeExtractCount`, and checks batch drain in `finally`; appends to `#history-list` with a `フォールバック` badge when `result.is_fallback` is `true` (`result.success && !result.skipped && result.output_path`).
- `[main.js:checkQueuesDrained]` — Fires desktop summary notification (`${batchExtracted}件完了 / ${batchHeld}件が要確認` unconditionally when `batchHeld > 0`, otherwise threshold-gated by `minFiles` / `minTime`) only once per active drop batch (`isDropBatchActive === true`) when both queues and active counts reach `0`.
- `[main.js:MAX_HISTORY_ITEMS]` / `[main.js:MAX_LOG_ITEMS]` — Caps `#history-list` at `100` entries and `#task-queue` at `200` entries by pruning `lastElementChild`.
- `[main.js]` / `[styles.css]` — Strict CSP- and XSS-safe DOM rendering: all dynamic strings are assigned via `.textContent` (and `.title`), never `.innerHTML`; `#held-panel` and `#queue-status-container` toggle visibility via `.is-hidden`.

## Side Effects
- `[main.js:DOMContentLoaded]` — Reads and writes `localStorage` keys for all user settings; `#btn-reset-settings` triggers `confirm(...)`, `localStorage.clear()`, and `location.reload()`.
- `[main.js]` — Invokes Tauri IPC commands (`select_directory`, `classify_dropped_files`, `resolve_metadata`, `extract_work_zip`, `open_folder`, notification plugin commands) and logs errors to `console.error`.
- `[main.js]` — Mutates `#drop-zone` drag classes, `#queue-status-container` visibility/text, `#progress-bars-container` / `#held-panel` / `#held-list` / `#history-list` / `#task-queue` DOM trees, and triggers OS desktop notifications.

## Verification
- Run: `node --check src/main.js` (from repository root)
