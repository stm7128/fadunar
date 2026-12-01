# src-tauri (Tauri Application Crate & Configuration)

## Overview
Defines the Tauri v2 desktop application package (`fadunar` binary and `fadunar_lib` library), build-time codegen/resource script, window & CSP configuration, NSIS installer bundling settings, and capability permissions, delegating application implementation to `./src/README.md`.

## Interface
- `[Cargo.toml:package]` — Package `fadunar` (version `0.1.0`, edition `2021`).
- `[Cargo.toml:lib]` — Library target `fadunar_lib` (`crate-type = ["staticlib", "rlib"]`, `test = false`).
- `[Cargo.toml:dependencies]` / `[Cargo.toml:build-dependencies]` — Direct dependencies (`tauri`, `serde`, `serde_json`, `tauri-plugin-dialog`, `tauri-plugin-notification`, `zip`, `regex`, `reqwest`, `tokio`, `encoding_rs`, `trash`) and `tauri-build` (`2.7.6`).
- `[build.rs:main]` — Cargo build script calling `tauri_build::build()`.
- `[tauri.conf.json]` — Configures `productName = "Fadunar"`, `identifier = "com.fadunar.app"`, `frontendDist = "../src"`, `withGlobalTauri: true`, single window (`800x600`, title `"Fadunar"`), CSP, and NSIS bundling (`targets: ["nsis"]` with desktop icons).
- `[capabilities/default.json]` — Grants `core:default`, `dialog:default`, and `notification:default` to `windows: ["main"]`.
- Child package: [./src/README.md](./src/README.md) — Core Rust backend, Tauri commands, scraping, sanitization, and ZIP extraction.

## Invariants
- `[Cargo.toml:lib]` — Library name uses the `_lib` suffix (`fadunar_lib`) to avoid binary naming collisions on Windows, with `test = false` so Windows unit tests run via the binary target (`src/main.rs`) that links the ComCtl32 v6 manifest resource.
- `[tauri.conf.json:app.security.csp]` — Enforces `"default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:"` (disallowing inline scripts/styles and external WebView origins).
- `[tauri.conf.json:bundle.targets]` — Restricts installer bundling to `["nsis"]`.
- `[capabilities/default.json]` — Restricts `core:default`, `dialog:default`, and `notification:default` capabilities exclusively to window `"main"`.

## Side Effects
- `[build.rs:main]` — Executes `tauri_build::build()` at compile time to run Tauri build-script codegen, capability schema generation, and Windows resource/manifest embedding.

## Verification
- Run: `cargo test` (from `src-tauri/`)
- Run: `cargo clippy --all-targets -- -D warnings` (from `src-tauri/`)
