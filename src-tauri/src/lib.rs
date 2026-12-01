pub mod core;
pub mod metadata;

use core::{
    build_target_relative_path, extract_work_id, reserve_target_dir, resolve_zip_entry_path,
    sanitize_path_segment, WorkId, WorkMetadata,
};
use metadata::{
    build_fallback_metadata, evaluate_completeness, merge_dlsite_fields, parse_dlsite_ajax_json,
    parse_dlsite_html, parse_fanza_html, MetadataIssueKind, ParsedWorkFields,
};
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::Emitter;
use tauri_plugin_dialog::DialogExt;
use tokio::sync::Semaphore;

struct MetadataRuntimeState {
    client: reqwest::Client,
    dlsite_semaphore: Semaphore,
    fanza_semaphore: Semaphore,
}

// --- IPC Payloads ---

#[derive(Serialize)]
struct ResolveMetadataResult {
    work_id: String,
    ready: bool,
    metadata: Option<WorkMetadata>,
    fallback_preview: String,
    issue_kind: Option<MetadataIssueKind>,
    issue_message: Option<String>,
}

#[derive(Serialize)]
struct ProcessResult {
    success: bool,
    message: String,
    output_path: Option<String>,
    title: Option<String>,
    skipped: bool,
    is_fallback: bool,
}

#[derive(Clone, Serialize)]
struct ProgressPayload {
    task_id: String,
    zip_filename: String,
    file: String,
    current: usize,
    total: usize,
}

#[derive(Serialize)]
struct DropClassification {
    valid: Vec<String>,
    ignored_non_zip: usize,
    ignored_unknown_id: usize,
}

// --- ZIP Extraction ---

fn extract_zip_to_dir(
    app: &tauri::AppHandle,
    task_id: &str,
    zip_path: &Path,
    file_name: &str,
    target_dir: &Path,
) -> Result<(), String> {
    let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;

    let total_files = archive.len();
    let mut last_emit = Instant::now();
    for i in 0..total_files {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;

        // Shift-JIS decoding fallback for Japanese ZIP archives
        let raw_name = entry.name_raw();
        let decoded_name = if let Ok(s) = std::str::from_utf8(raw_name) {
            s.to_string()
        } else {
            let (cow, _, _) = encoding_rs::SHIFT_JIS.decode(raw_name);
            cow.into_owned()
        };

        let lower_name = decoded_name.to_lowercase();
        if lower_name.contains("__macosx")
            || lower_name.ends_with(".ds_store")
            || lower_name.ends_with("thumbs.db")
            || lower_name.ends_with("desktop.ini")
        {
            continue;
        }

        let Some(outpath) = resolve_zip_entry_path(target_dir, &decoded_name)? else {
            continue;
        };

        let is_boundary = i == 0 || i + 1 == total_files;
        if is_boundary || last_emit.elapsed() >= Duration::from_millis(80) {
            let _ = app.emit(
                "extract-progress",
                ProgressPayload {
                    task_id: task_id.to_string(),
                    zip_filename: file_name.to_string(),
                    file: decoded_name,
                    current: i + 1,
                    total: total_files,
                },
            );
            last_emit = Instant::now();
        }

        if entry.is_dir() {
            fs::create_dir_all(&outpath).map_err(|e| e.to_string())?;
        } else {
            if let Some(p) = outpath.parent() {
                if !p.exists() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
            }
            let mut outfile = fs::File::create(&outpath).map_err(|e| e.to_string())?;
            io::copy(&mut entry, &mut outfile).map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

// --- Metadata Fetchers ---

async fn fetch_text_with_retry(
    client: &reqwest::Client,
    semaphore: &Semaphore,
    url: &str,
    cookie: Option<&str>,
) -> Result<(String, String), MetadataIssueKind> {
    let _permit = semaphore
        .acquire()
        .await
        .map_err(|_| MetadataIssueKind::NetworkOrTimeout)?;

    for attempt in 0..=1 {
        let mut req = client.get(url);
        if let Some(cookie_val) = cookie {
            req = req.header("Cookie", cookie_val);
        }

        match req.send().await {
            Ok(response) => {
                let status = response.status();
                if status.is_success() {
                    let final_url = response.url().to_string();
                    let body = response
                        .text()
                        .await
                        .map_err(|_| MetadataIssueKind::NetworkOrTimeout)?;
                    return Ok((final_url, body));
                }

                let code = status.as_u16();
                if attempt == 0 && (code == 429 || code == 503) {
                    tokio::time::sleep(Duration::from_millis(1000)).await;
                    continue;
                }
                return Err(MetadataIssueKind::HttpStatus(code));
            }
            Err(err) => {
                if attempt == 0 && (err.is_timeout() || err.is_connect()) {
                    tokio::time::sleep(Duration::from_millis(1000)).await;
                    continue;
                }
                return Err(MetadataIssueKind::NetworkOrTimeout);
            }
        }
    }

    Err(MetadataIssueKind::NetworkOrTimeout)
}

async fn resolve_dlsite_fields(
    state: &MetadataRuntimeState,
    rj_code: &str,
) -> Result<ParsedWorkFields, MetadataIssueKind> {
    let api_url = format!(
        "https://www.dlsite.com/maniax/product/info/ajax?product_id={}",
        rj_code
    );
    let ajax_res = match fetch_text_with_retry(
        &state.client,
        &state.dlsite_semaphore,
        &api_url,
        None,
    )
    .await
    {
        Ok((_, json_text)) => parse_dlsite_ajax_json(rj_code, &json_text),
        Err(err) => Err(err),
    };

    let html_url = format!(
        "https://www.dlsite.com/maniax/work/=/product_id/{}.html",
        rj_code
    );
    let html_res = match fetch_text_with_retry(
        &state.client,
        &state.dlsite_semaphore,
        &html_url,
        Some("adultchecked=1"),
    )
    .await
    {
        Ok((final_url, html)) => parse_dlsite_html(&final_url, &html),
        Err(err) => Err(err),
    };

    if matches!(html_res, Err(MetadataIssueKind::AgeGateOrBlocked)) {
        return Err(MetadataIssueKind::AgeGateOrBlocked);
    }

    match (ajax_res, html_res) {
        (Ok(ajax_fields), Ok(html_fields)) => {
            Ok(merge_dlsite_fields(Some(ajax_fields), Some(html_fields)))
        }
        (Ok(ajax_fields), Err(_)) => Ok(merge_dlsite_fields(Some(ajax_fields), None)),
        (Err(_), Ok(html_fields)) => Ok(merge_dlsite_fields(None, Some(html_fields))),
        (Err(ajax_err), Err(_html_err)) => Err(ajax_err),
    }
}

async fn resolve_fanza_fields(
    state: &MetadataRuntimeState,
    fanza_id: &str,
) -> Result<ParsedWorkFields, MetadataIssueKind> {
    let url = format!("https://www.dmm.co.jp/dc/doujin/-/detail/=/cid={}/", fanza_id);
    let (final_url, html) = fetch_text_with_retry(
        &state.client,
        &state.fanza_semaphore,
        &url,
        Some("age_check_done=1"),
    )
    .await?;
    parse_fanza_html(&final_url, &html)
}

// --- Commands ---

#[tauri::command]
async fn select_directory(app_handle: tauri::AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app_handle.dialog().file().pick_folder(move |folder| {
        let _ = tx.send(folder);
    });

    let result = rx.await.map_err(|e| e.to_string())?;
    Ok(result.map(|path| path.to_string()))
}

#[tauri::command]
fn classify_dropped_files(paths: Vec<String>) -> DropClassification {
    let mut valid = Vec::new();
    let mut ignored_non_zip = 0usize;
    let mut ignored_unknown_id = 0usize;

    for path_str in paths {
        if !path_str.to_lowercase().ends_with(".zip") {
            ignored_non_zip += 1;
            continue;
        }

        let file_name = Path::new(&path_str)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if extract_work_id(file_name).is_some() {
            valid.push(path_str);
        } else {
            ignored_unknown_id += 1;
        }
    }

    DropClassification {
        valid,
        ignored_non_zip,
        ignored_unknown_id,
    }
}

#[tauri::command]
async fn resolve_metadata(
    state: tauri::State<'_, MetadataRuntimeState>,
    file_path_str: String,
    template: String,
) -> Result<ResolveMetadataResult, String> {
    let zip_path = PathBuf::from(&file_path_str);
    if !zip_path.exists() {
        return Err("File does not exist".into());
    }

    let file_name = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| String::from("Invalid file name"))?
        .to_string();

    let work_id = extract_work_id(&file_name).ok_or_else(|| {
        format!(
            "非対応のZIPファイルです (作品IDを検出できませんでした): {}",
            file_name
        )
    })?;

    let fallback_meta = build_fallback_metadata(&file_name, &work_id);
    let fallback_rel = build_target_relative_path(&template, work_id.as_str(), &fallback_meta)?;
    let fallback_preview = fallback_rel.to_string_lossy().into_owned();

    let fields_result = match &work_id {
        WorkId::Dlsite(rj_code) => resolve_dlsite_fields(state.inner(), rj_code).await,
        WorkId::Fanza(fanza_id) => resolve_fanza_fields(state.inner(), fanza_id).await,
    };

    let resolved = fields_result.and_then(|fields| {
        evaluate_completeness(&fields, &template)?;
        Ok(fields.into_work_metadata())
    });

    match resolved {
        Ok(metadata) => Ok(ResolveMetadataResult {
            work_id: work_id.as_str().to_string(),
            ready: true,
            metadata: Some(metadata),
            fallback_preview,
            issue_kind: None,
            issue_message: None,
        }),
        Err(issue) => {
            let issue_message = Some(issue.to_user_message());
            Ok(ResolveMetadataResult {
                work_id: work_id.as_str().to_string(),
                ready: false,
                metadata: None,
                fallback_preview,
                issue_kind: Some(issue),
                issue_message,
            })
        }
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn extract_work_zip(
    app: tauri::AppHandle,
    task_id: String,
    file_path_str: String,
    output_base: String,
    template: String,
    metadata: Option<WorkMetadata>,
    duplicate_action: String,
    delete_original: bool,
    is_fallback: bool,
) -> Result<ProcessResult, String> {
    if output_base.trim().is_empty() {
        return Err("デフォルト保存先フォルダが設定されていません".into());
    }

    let base_path = PathBuf::from(&output_base);
    let zip_path = PathBuf::from(&file_path_str);
    if !zip_path.exists() {
        return Err("File does not exist".into());
    }

    let file_name = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| String::from("Invalid file name"))?
        .to_string();

    let work_id = extract_work_id(&file_name).ok_or_else(|| {
        format!(
            "非対応のZIPファイルです (作品IDを検出できませんでした): {}",
            file_name
        )
    })?;

    let meta = if is_fallback {
        build_fallback_metadata(&file_name, &work_id)
    } else {
        metadata.ok_or_else(|| String::from("メタデータが指定されていません"))?
    };

    let rel_path = build_target_relative_path(&template, work_id.as_str(), &meta)?;
    let sanitized_title = sanitize_path_segment(&meta.title);
    let display_title = if sanitized_title.is_empty() {
        work_id.as_str().to_string()
    } else {
        sanitized_title
    };

    tokio::task::spawn_blocking(move || -> Result<ProcessResult, String> {
        if !base_path.exists() {
            fs::create_dir_all(&base_path).map_err(|e| e.to_string())?;
        }

        let Some(target_dir) = reserve_target_dir(&base_path, &rel_path, &duplicate_action)? else {
            return Ok(ProcessResult {
                success: true,
                message: format!("スキップしました: {}", file_name),
                output_path: None,
                title: Some(display_title),
                skipped: true,
                is_fallback,
            });
        };

        if let Err(err) = extract_zip_to_dir(&app, &task_id, &zip_path, &file_name, &target_dir) {
            let _ = fs::remove_dir_all(&target_dir);
            return Err(err);
        }

        let final_output_path = Some(target_dir.to_string_lossy().into_owned());
        let final_title = Some(display_title);

        if delete_original {
            if let Err(e) = trash::delete(&file_path_str) {
                return Ok(ProcessResult {
                    success: true,
                    message: format!(
                        "Processed {} successfully, but failed to move original to recycle bin: {}",
                        file_name, e
                    ),
                    output_path: final_output_path,
                    title: final_title,
                    skipped: false,
                    is_fallback,
                });
            }
        }

        Ok(ProcessResult {
            success: true,
            message: format!("Processed {} successfully.", file_name),
            output_path: final_output_path,
            title: final_title,
            skipped: false,
            is_fallback,
        })
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    let dir_path = Path::new(&path);
    if !dir_path.is_dir() {
        return Err("指定されたパスは有効なフォルダではありません".into());
    }

    #[cfg(target_os = "windows")]
    std::process::Command::new("explorer")
        .arg(path.replace('/', "\\"))
        .spawn()
        .map_err(|e| e.to_string())?;

    #[cfg(target_os = "macos")]
    std::process::Command::new("open")
        .arg(&path)
        .spawn()
        .map_err(|e| e.to_string())?;

    #[cfg(target_os = "linux")]
    std::process::Command::new("xdg-open")
        .arg(&path)
        .spawn()
        .map_err(|e| e.to_string())?;

    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let http_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let runtime_state = MetadataRuntimeState {
        client: http_client,
        dlsite_semaphore: Semaphore::new(2),
        fanza_semaphore: Semaphore::new(2),
    };

    tauri::Builder::default()
        .manage(runtime_state)
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            select_directory,
            classify_dropped_files,
            resolve_metadata,
            extract_work_zip,
            open_folder
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
