# src-tauri/src (Fadunar Rust Backend)

## Overview
Implements the native Rust backend for Fadunar (`fadunar_lib` library and `fadunar` binary entrypoint). It isolates pure path/template helpers (`core.rs`) and offline-testable HTML/JSON metadata parsing (`metadata.rs`) from the Tauri command/HTTP/ZIP extraction orchestration layer (`lib.rs`).

## Interface
- `[main.rs:main]` — Binary entrypoint calling `fadunar_lib::run()` (with `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`) plus binary unit and offline fixture tests (`#[cfg(test)] mod tests`).
- `[lib.rs:pub mod core]` — Re-exports pure domain, token, sanitization, Zip Slip validation, and directory reservation helpers.
- `[lib.rs:pub mod metadata]` — Re-exports pure DLsite/FANZA metadata parsers, completeness validation, issue classification, and fallback metadata builders.
- `[lib.rs:MetadataRuntimeState]` — Tauri managed state `{ client: reqwest::Client, dlsite_semaphore: Semaphore, fanza_semaphore: Semaphore }`.
- `[lib.rs:run]` — `#[cfg_attr(mobile, tauri::mobile_entry_point)] pub fn run()`: configures `MetadataRuntimeState`, registers `tauri_plugin_notification::init()` and `tauri_plugin_dialog::init()`, registers Tauri commands, and launches the app loop.
- `[lib.rs:select_directory]` — `#[tauri::command] async fn select_directory(app_handle: tauri::AppHandle) -> Result<Option<String>, String>`.
- `[lib.rs:classify_dropped_files]` — `#[tauri::command] fn classify_dropped_files(paths: Vec<String>) -> DropClassification` (returns `{ valid, ignored_non_zip, ignored_unknown_id }`).
- `[lib.rs:resolve_metadata]` — `#[tauri::command] async fn resolve_metadata(state: tauri::State<'_, MetadataRuntimeState>, file_path_str: String, template: String) -> Result<ResolveMetadataResult, String>`.
- `[lib.rs:ResolveMetadataResult]` — Serialized resolve payload `{ work_id: String, ready: bool, metadata: Option<WorkMetadata>, fallback_preview: String, issue_kind: Option<MetadataIssueKind>, issue_message: Option<String> }`.
- `[lib.rs:extract_work_zip]` — `#[tauri::command] #[allow(clippy::too_many_arguments)] async fn extract_work_zip(app, task_id, file_path_str, output_base, template, metadata: Option<WorkMetadata>, duplicate_action, delete_original, is_fallback) -> Result<ProcessResult, String>`.
- `[lib.rs:ProcessResult]` — Serialized extraction payload `{ success: bool, message: String, output_path: Option<String>, title: Option<String>, skipped: bool, is_fallback: bool }`.
- `[lib.rs:open_folder]` — `#[tauri::command] fn open_folder(path: String) -> Result<(), String>`.
- `[lib.rs:extract-progress]` — Emitted Tauri IPC event carrying `ProgressPayload { task_id, zip_filename, file, current, total }`.
- `[core.rs:WorkId]` — `pub enum WorkId { Dlsite(String), Fanza(String) }` with `pub fn as_str(&self) -> &str`.
- `[core.rs:WorkMetadata]` — `#[derive(Debug, Clone, Serialize, Deserialize)] pub struct WorkMetadata { circle, author, title, date, cv, genre, series }` with `pub fn new(default_title: &str) -> Self`.
- `[core.rs:TEMPLATE_TOKENS]` / `[core.rs:extract_template_tokens]` — Shared template token table and deduplicated appearance-order extractor `pub fn extract_template_tokens(template: &str) -> Vec<&'static str>`.
- `[core.rs:extract_work_id]` — `pub fn extract_work_id(file_name: &str) -> Option<WorkId>`.
- `[core.rs:decode_html_entities]` — `pub fn decode_html_entities(input: &str) -> String`.
- `[core.rs:strip_html_tags]` — `pub fn strip_html_tags(s: &str) -> String`.
- `[core.rs:sanitize_path_segment]` — `pub fn sanitize_path_segment(s: &str) -> String`.
- `[core.rs:build_target_relative_path]` — `pub fn build_target_relative_path(template: &str, id: &str, meta: &WorkMetadata) -> Result<PathBuf, String>`.
- `[core.rs:resolve_zip_entry_path]` — `pub fn resolve_zip_entry_path(target_dir: &Path, entry_name: &str) -> Result<Option<PathBuf>, String>`.
- `[core.rs:reserve_target_dir]` — `pub fn reserve_target_dir(base_path: &Path, rel_path: &Path, duplicate_action: &str) -> Result<Option<PathBuf>, String>`.
- `[metadata.rs:MetadataIssueKind]` — `NetworkOrTimeout | HttpStatus(u16) | AgeGateOrBlocked | NotFoundPage | CoreParseMiss | TemplateFieldsMissing(Vec<String>)` with `pub fn to_user_message(&self) -> String`.
- `[metadata.rs:ParsedWorkFields]` — Intermediate `Option<String>` metadata struct with `pub fn into_work_metadata(self) -> WorkMetadata`.
- `[metadata.rs:parse_dlsite_ajax_json]` / `[metadata.rs:parse_dlsite_html]` / `[metadata.rs:parse_fanza_html]` — Pure store parsers returning `Result<ParsedWorkFields, MetadataIssueKind>`.
- `[metadata.rs:merge_dlsite_fields]` — Merges DLsite AJAX and HTML results with AJAX precedence for `title`/`circle`/`date`.
- `[metadata.rs:evaluate_completeness]` — Validates core identity (`title`/`circle`) and active `namingTemplate` tokens.
- `[metadata.rs:build_fallback_metadata]` — Builds sanitized fallback `WorkMetadata` from ZIP stem and `WorkId`.

## Invariants
- `[lib.rs:MetadataRuntimeState]` — Shared `reqwest::Client` enforces a 15s request timeout and 10s connect timeout; `dlsite_semaphore` and `fanza_semaphore` cap concurrent requests per store at `2`.
- `[lib.rs:fetch_text_with_retry]` — Holds 1 host semaphore permit across the initial attempt, a single fixed `1000ms` retry on HTTP `429`/`503` or `is_timeout()`/`is_connect()`, and final response read (`response.text().await` errors map to `NetworkOrTimeout` without retry).
- `[lib.rs:resolve_dlsite_fields]` — Queries DLsite AJAX JSON and HTML page sequentially (releasing permits in between); rejects immediately with `AgeGateOrBlocked` if HTML detects an age/block gate, allows single-endpoint fallback if the other endpoint fails without a gate error, and returns the AJAX error when both fail.
- `[lib.rs:resolve_metadata]` — Validates `zip_path.exists()`, `extract_work_id`, and `template` (`build_target_relative_path`) without creating directories or deleting files; computes relative `fallback_preview` via `build_fallback_metadata`.
- `[lib.rs:extract_work_zip]` — Re-validates non-empty `output_base`, `zip_path.exists()`, and `extract_work_id`; when `is_fallback == true`, recomputes metadata via `build_fallback_metadata` in Rust rather than accepting fallback metadata from JS, and rejects `!is_fallback && metadata.is_none()`; cleans up `target_dir` via `fs::remove_dir_all` on extraction failure and treats `trash::delete` failures as non-fatal (`success: true` with warning message), returning `is_fallback` on all paths.
- `[metadata.rs:parse_dlsite_html]` — Checks redirect `final_url` (`/age_check/` / `age_check`) and explicit age-gate / 404 HTML markers before matching field regexes.
- `[metadata.rs:parse_fanza_html]` — Checks redirect `final_url` (`/age_check/` / `age_check`) and explicit age-gate / 404 HTML markers before extraction; extracts `title` and `circle` primarily from `<script type="application/ld+json">` blocks (`Product` before `BreadcrumbList`, first valid value wins, stripping optional CDATA wrappers and trailing `;`, decoding HTML entities and filtering via `normalize_field` + `!sanitize_path_segment.is_empty()`), falling back to `FANZA_TITLE_REGEX` (capturing up to the final `(circle)` segment before `｜FANZA同人`) / `FANZA_TITLE_FALLBACK_REGEX` only for fields still `None`.
- `[metadata.rs:evaluate_completeness]` — Requires non-empty sanitized `title` and `circle` (`CoreParseMiss`), ignores optional tokens absent from `template`, accepts `$AUTHOR` via `$CIRCLE` fallback, and deduplicates missing tokens (`TemplateFieldsMissing`) in template appearance order.
- `[metadata.rs:ParsedWorkFields::into_work_metadata]` — Maps `author: None` to `"UnknownAuthor"`, `date: None` to `"UnknownDate"`, `circle: None` to `"UnknownCircle"`, and empty `cv`/`genre`/`series` to `""` so `core::expand_template_segment`'s `$AUTHOR -> $CIRCLE` fallback remains intact.
- `[core.rs]` / `[lib.rs:extract_zip_to_dir]` / `[lib.rs:open_folder]` — Maintain strict Zip Slip validation, UTF-8 / Shift-JIS filename decoding, `DIR_CREATE_LOCK` serialization, and `>= 80ms` / boundary `extract-progress` throttling.

## Side Effects
- `[lib.rs:run]` — Starts the Tauri event loop and initializes dialog, notification, and HTTP/semaphore state.
- `[lib.rs:select_directory]` — Opens a native OS folder picker dialog (`pick_folder`).
- `[lib.rs:resolve_metadata]` — Performs rate-limited HTTP GET requests to `dlsite.com/maniax/product/info/ajax`, `dlsite.com/maniax/work/=/product_id/{rj_code}.html` (`Cookie: adultchecked=1`), and `dmm.co.jp/dc/doujin/-/detail/=/cid={fanza_id}/` (`Cookie: age_check_done=1`).
- `[lib.rs:extract_zip_to_dir]` — Reads `zip_path`, creates directories/files under `target_dir`, and emits `"extract-progress"` IPC events.
- `[lib.rs:extract_work_zip]` — Runs filesystem extraction and cleanup on `tokio::task::spawn_blocking`, creates `base_path`, removes `target_dir` on error, and moves `file_path_str` to the OS recycle bin/trash via `trash::delete` when `delete_original` is `true`.
- `[lib.rs:open_folder]` — Spawns `explorer` (Windows), `open` (macOS), or `xdg-open` (Linux).

## Verification
- Run: `cargo test` (from `src-tauri/`, with `target\debug` prepended to `PATH` under MinGW GNU)
- Run: `cargo clippy --all-targets -- -D warnings` (from `src-tauri/`)
