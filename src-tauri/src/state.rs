//! 应用共享状态与 Tauri 命令。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Local;
use pdfium_render::prelude::Pdfium;
use rusqlite::Connection;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::content;
use crate::db;
use crate::error::AppError;
use crate::import::{self, ImportContext};
use crate::models::{ImportReport, Invoice, InvoiceFilter, InvoicePatch, Stats, DOC_ITINERARY};
use crate::nativeprint;
use crate::parser;
use crate::pdf::{self, bind_pdfium, render_pages_to_jpeg};

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Mutex<Connection>>,
    pub pdfium: Arc<Mutex<Option<Pdfium>>>,
    pub pdfium_path: Option<PathBuf>,
    pub invoices_dir: PathBuf,
    pub previews_dir: PathBuf,
}

impl AppState {
    pub fn import_context(&self) -> ImportContext {
        ImportContext {
            db: self.db.clone(),
            pdfium: self.pdfium.clone(),
            pdfium_path: self.pdfium_path.clone(),
            invoices_dir: self.invoices_dir.clone(),
            previews_dir: self.previews_dir.clone(),
        }
    }

    fn with_db<T>(&self, f: impl FnOnce(&Connection) -> Result<T, AppError>) -> Result<T, AppError> {
        let conn = self
            .db
            .lock()
            .map_err(|_| AppError::Internal("数据库锁异常".to_string()))?;
        f(&conn)
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub ready: bool,
    pub path: Option<String>,
    pub message: String,
}

#[tauri::command]
pub fn get_engine_status(state: State<'_, AppState>) -> EngineStatus {
    match &state.pdfium_path {
        Some(path) => EngineStatus {
            ready: true,
            path: Some(path.to_string_lossy().to_string()),
            message: "PDF 引擎已就绪".to_string(),
        },
        None => EngineStatus {
            ready: false,
            path: None,
            message: "未找到 pdfium.dll，PDF 解析与 JPG 渲染不可用".to_string(),
        },
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub folder: String,
    pub file_count: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

#[tauri::command]
pub async fn export_all_jpgs(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<ExportReport>, AppError> {
    let db = state.db.clone();
    let picked = tauri::async_runtime::spawn_blocking({
        let dialog_app = app.clone();
        move || dialog_app.dialog().file().blocking_pick_folder()
    })
    .await
    .map_err(|error| AppError::Internal(error.to_string()))?;

    let Some(folder) = picked else {
        return Ok(None);
    };
    let folder = folder
        .into_path()
        .map_err(|error| AppError::User(format!("无法读取目标目录：{error}")))?;

    let report = tauri::async_runtime::spawn_blocking(move || export_jpgs(&db, &folder))
        .await
        .map_err(|error| AppError::Internal(error.to_string()))??;

    if report.file_count > 0 {
        let _ = app
            .opener()
            .open_path(report.folder.clone(), None::<&str>);
    }

    Ok(Some(report))
}

fn export_jpgs(
    db: &Arc<Mutex<Connection>>,
    parent: &Path,
) -> Result<ExportReport, AppError> {
    let conn = db
        .lock()
        .map_err(|_| AppError::Internal("数据库锁异常".to_string()))?;
    let invoices = db::list_invoices(&conn, &InvoiceFilter::default())?;
    drop(conn);

    let folder = parent.join(format!("发票JPG_{}", Local::now().format("%Y%m%d_%H%M%S")));
    std::fs::create_dir_all(&folder)?;

    let mut file_count = 0usize;
    let mut skipped = 0usize;
    let mut errors = Vec::new();

    for invoice in &invoices {
        let number = invoice
            .invoice_number
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| {
                if invoice.document_type == DOC_ITINERARY {
                    format!("行程单{}", invoice.id)
                } else {
                    format!("发票{}", invoice.id)
                }
            });
        let date = invoice.invoice_date.as_deref().unwrap_or("无日期");
        for (index, preview) in invoice.previews.iter().enumerate() {
            let source = Path::new(preview);
            if !source.is_file() {
                skipped += 1;
                continue;
            }
            let file_name = sanitize_component(&format!(
                "{date}_{}_{}_{}_p{:03}.jpg",
                invoice.category, number, invoice.id, index + 1
            ));
            let target = folder.join(file_name);
            match std::fs::copy(source, &target) {
                Ok(_) => file_count += 1,
                Err(error) => errors.push(format!("{}：{error}", source.display())),
            }
        }
    }

    Ok(ExportReport {
        folder: folder.to_string_lossy().to_string(),
        file_count,
        skipped,
        errors,
    })
}

fn sanitize_component(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control()
            {
                '_'
            } else {
                ch
            }
        })
        .collect()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrinterList {
    pub printers: Vec<String>,
    pub default_printer: Option<String>,
}

#[tauri::command]
pub async fn list_printers() -> Result<PrinterList, AppError> {
    tauri::async_runtime::spawn_blocking(nativeprint::list_printers)
        .await
        .map_err(|error| AppError::Internal(error.to_string()))
        .map(|result| {
            result.map(|(printers, default_printer)| PrinterList {
                printers,
                default_printer,
            })
        })?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintPlanEntry {
    pub id: i64,
    pub page_count: usize,
    pub suggested_landscape: bool,
}

/// 分析版面方向。传入 `ids` 时只分析这些单据（单独打印时避免全量分析）。
#[tauri::command]
pub async fn print_plan(
    ids: Option<Vec<i64>>,
    state: State<'_, AppState>,
) -> Result<Vec<PrintPlanEntry>, AppError> {
    let invoices = state.with_db(|conn| db::list_invoices(conn, &InvoiceFilter::default()))?;
    let wanted: Option<std::collections::HashSet<i64>> =
        ids.map(|values| values.into_iter().collect());

    tauri::async_runtime::spawn_blocking(move || {
        invoices
            .into_iter()
            .filter(|invoice| match wanted.as_ref() {
                Some(set) => set.contains(&invoice.id),
                None => true,
            })
            .map(|invoice| PrintPlanEntry {
                id: invoice.id,
                page_count: invoice.page_count.max(invoice.previews.len() as i64) as usize,
                suggested_landscape: content::suggest_landscape(&invoice.previews),
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|error| AppError::Internal(error.to_string()))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintRequest {
    pub id: i64,
    pub landscape: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintSummary {
    pub invoices: usize,
    pub pages: usize,
    pub jobs: usize,
    pub errors: Vec<String>,
    pub notices: Vec<String>,
    pub printer: String,
}

#[tauri::command]
pub async fn print_documents(
    printer: Option<String>,
    items: Vec<PrintRequest>,
    color: Option<bool>,
    duplex: Option<bool>,
    state: State<'_, AppState>,
) -> Result<PrintSummary, AppError> {
    if items.is_empty() {
        return Err(AppError::User("没有选择要打印的单据".to_string()));
    }

    let invoices = state.with_db(|conn| db::list_invoices(conn, &InvoiceFilter::default()))?;

    let pdfium = state.pdfium.clone();
    let pdfium_path = state.pdfium_path.clone();

    tauri::async_runtime::spawn_blocking(move || {
        print_documents_blocking(
            &pdfium,
            &pdfium_path,
            printer,
            items,
            invoices,
            PrintSettings { color, duplex },
        )
    })
    .await
    .map_err(|error| AppError::Internal(error.to_string()))?
}

/// 与方向无关的打印设置：彩色／黑白、单面／双面。
#[derive(Debug, Clone, Copy, Default)]
struct PrintSettings {
    color: Option<bool>,
    duplex: Option<bool>,
}

fn print_documents_blocking(
    pdfium: &Arc<Mutex<Option<Pdfium>>>,
    pdfium_path: &Option<PathBuf>,
    printer: Option<String>,
    items: Vec<PrintRequest>,
    invoices: Vec<Invoice>,
    settings: PrintSettings,
) -> Result<PrintSummary, AppError> {
    let mut engine_guard = pdfium
        .lock()
        .map_err(|_| AppError::Internal("PDF 引擎锁异常".to_string()))?;
    if engine_guard.is_none() {
        if let Some(path) = pdfium_path.as_ref() {
            *engine_guard = Some(bind_pdfium(path)?);
        }
    }

    let mut summary = PrintSummary {
        invoices: 0,
        pages: 0,
        jobs: 0,
        errors: Vec::new(),
        notices: Vec::new(),
        printer: printer.clone().unwrap_or_else(|| {
            nativeprint::list_printers()
                .ok()
                .and_then(|(_, default)| default)
                .unwrap_or_default()
        }),
    };
    let mut downgrade_reported = false;

    for item in items {
        let Some(invoice) = invoices.iter().find(|invoice| invoice.id == item.id) else {
            summary.errors.push(format!("单据 {} 不存在", item.id));
            continue;
        };

        let label = invoice
            .invoice_number
            .clone()
            .unwrap_or_else(|| format!("{} {}", document_label(&invoice.document_type), invoice.id));
        let document_name = format!("发票管家 - {label}");

        let mut session = match nativeprint::PrintSession::open(
            printer.as_deref(),
            &document_name,
            nativeprint::PrintOptions {
                landscape: item.landscape,
                color: settings.color,
                duplex: settings.duplex,
            },
        ) {
            Ok(session) => session,
            Err(error) => {
                summary.errors.push(format!("{label}：{error}"));
                continue;
            }
        };

        if !downgrade_reported {
            if let Some(note) = downgrade_note(settings, session.applied_options()) {
                summary.notices.push(note);
                downgrade_reported = true;
            }
        }

        let mut printed_pages = 0usize;
        let pdf_path = Path::new(&invoice.file_path);

        let outcome = match engine_guard.as_ref() {
            Some(engine) if pdf_path.is_file() => {
                pdf::render_pages_for_print(engine, pdf_path, |image| {
                    session.add_page(&image)?;
                    printed_pages += 1;
                    Ok(())
                })
                .map(|_| ())
            }
            _ => {
                if invoice.previews.is_empty() {
                    Err(AppError::User("PDF 原件与 JPG 预览都不可用".to_string()))
                } else {
                    print_preview_pages(&mut session, &invoice.previews, &mut printed_pages)
                }
            }
        };

        if let Err(error) = outcome {
            summary.errors.push(format!("{label}：{error}"));
            continue;
        }
        if printed_pages == 0 {
            summary.errors.push(format!("{label}：没有可打印的页面"));
            continue;
        }

        match session.finish() {
            Ok(()) => {
                summary.jobs += 1;
                summary.invoices += 1;
                summary.pages += printed_pages;
            }
            Err(error) => summary.errors.push(format!("{label}：{error}")),
        }
    }

    Ok(summary)
}

/// 驱动没有接受所选色彩／单双面时给出的提示。
fn downgrade_note(
    settings: PrintSettings,
    applied: nativeprint::AppliedOptions,
) -> Option<String> {
    let mut items = Vec::new();
    if let (Some(wanted), Some(actual)) = (settings.color, applied.color) {
        if wanted != actual {
            items.push(if wanted { "彩印" } else { "黑白" });
        }
    }
    if let (Some(wanted), Some(actual)) = (settings.duplex, applied.duplex) {
        if wanted != actual {
            items.push(if wanted { "双面" } else { "单面" });
        }
    }
    if items.is_empty() {
        None
    } else {
        Some(format!(
            "打印机不支持所选{}，已按打印机默认设置输出",
            items.join("、")
        ))
    }
}

fn print_preview_pages(    session: &mut nativeprint::PrintSession,
    previews: &[String],
    printed_pages: &mut usize,
) -> Result<(), AppError> {
    for preview in previews {
        let Some(image) = nativeprint::decode_preview_image(preview) else {
            continue;
        };
        session.add_page(&image)?;
        *printed_pages += 1;
    }
    Ok(())
}

fn document_label(document_type: &str) -> &'static str {
    if document_type == DOC_ITINERARY {
        "行程单"
    } else {
        "发票"
    }
}

#[tauri::command]
pub async fn pick_pdfs(app: AppHandle) -> Result<Vec<String>, AppError> {
    let result = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("PDF 文件", &["pdf"])
            .blocking_pick_files()
    })
    .await
    .map_err(|error| AppError::Internal(error.to_string()))?;

    Ok(result
        .unwrap_or_default()
        .into_iter()
        .filter_map(|file| file.into_path().ok())
        .map(|path| path.to_string_lossy().to_string())
        .collect())
}

#[tauri::command]
pub async fn import_pdfs(
    paths: Vec<String>,
    state: State<'_, AppState>,
) -> Result<ImportReport, AppError> {
    if paths.is_empty() {
        return Ok(ImportReport::default());
    }
    let context = state.import_context();
    let db = state.db.clone();

    let mut report = tauri::async_runtime::spawn_blocking(move || import::import_files(&context, paths))
        .await
        .map_err(|error| AppError::Internal(error.to_string()))?;

    if let Ok(conn) = db.lock() {
        for result in &mut report.results {
            if result.outcome == "imported" {
                if let Some(id) = result.invoice_id {
                    if let Ok(Some(invoice)) = db::get_invoice(&conn, id) {
                        let icon = if invoice.status == crate::models::STATUS_PENDING {
                            "已导入，待确认"
                        } else {
                            "已导入"
                        };
                        result.message = format!("{icon} · {}", invoice.category);
                    }
                }
            }
        }
    }

    Ok(report)
}

#[tauri::command]
pub fn list_invoices(
    category: Option<String>,
    status: Option<String>,
    document_type: Option<String>,
    search: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<Invoice>, AppError> {
    let filter = InvoiceFilter {
        category,
        status,
        document_type,
        search,
    };
    state.with_db(|conn| db::list_invoices(conn, &filter))
}

#[tauri::command]
pub fn get_stats(state: State<'_, AppState>) -> Result<Stats, AppError> {
    state.with_db(db::stats)
}

#[tauri::command]
pub fn get_invoice(id: i64, state: State<'_, AppState>) -> Result<Invoice, AppError> {
    state
        .with_db(|conn| db::get_invoice(conn, id))?
        .ok_or_else(|| AppError::User("发票不存在或已删除".to_string()))
}

#[tauri::command]
pub fn update_invoice(
    id: i64,
    patch: InvoicePatch,
    state: State<'_, AppState>,
) -> Result<Invoice, AppError> {
    state.with_db(|conn| db::update_invoice(conn, id, &patch))
}

/// 启动时为旧数据补全行程明细（行程单 / 火车票 / 机票）。
pub fn backfill_trips(
    db: &Arc<Mutex<Connection>>,
    pdfium: &Arc<Mutex<Option<Pdfium>>>,
    pdfium_path: &Option<PathBuf>,
) {
    let targets = match db.lock() {
        Ok(conn) => match db::list_invoices(&conn, &InvoiceFilter::default()) {
            Ok(invoices) => invoices
                .into_iter()
                .filter(|invoice| {
                    let wants_trips = invoice.trips.is_empty()
                        && (invoice.document_type == DOC_ITINERARY
                            || matches!(
                                invoice.category.as_str(),
                                crate::models::CATEGORY_TRAIN | crate::models::CATEGORY_FLIGHT
                            ));
                    let item_has_unit_suffix = invoice
                        .stay_unit
                        .as_deref()
                        .zip(invoice.item_name.as_deref())
                        .map(|(unit, item)| item.ends_with(unit))
                        .unwrap_or(false);
                    let wants_stay = invoice.category == crate::models::CATEGORY_HOTEL
                        && (invoice.nights.is_none() || item_has_unit_suffix);
                    wants_trips || wants_stay
                })
                .collect::<Vec<_>>(),
            Err(_) => return,
        },
        Err(_) => return,
    };

    if targets.is_empty() {
        return;
    }

    let mut guard = match pdfium.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    if guard.is_none() {
        if let Some(path) = pdfium_path.as_ref() {
            if let Ok(engine) = bind_pdfium(path) {
                *guard = Some(engine);
            }
        }
    }
    let Some(engine) = guard.as_ref() else {
        return;
    };

    for invoice in targets {
        let Ok(extracted) = pdf::extract_document(engine, Path::new(&invoice.file_path)) else {
            continue;
        };
        let parsed = parser::parse(&extracted.text);
        if let Ok(conn) = db.lock() {
            if !parsed.trips.is_empty() {
                let _ = db::update_trips(&conn, invoice.id, &parsed.trips);
            }
            if parsed.nights.is_some() {
                let _ = db::update_stay(
                    &conn,
                    invoice.id,
                    parsed.nights,
                    parsed.stay_unit.as_deref(),
                    parsed.item_name.as_deref(),
                );
            }
        }
    }
}

#[tauri::command]
pub async fn refresh_invoice_trips(
    id: i64,
    state: State<'_, AppState>,
) -> Result<Invoice, AppError> {
    let invoice = state
        .with_db(|conn| db::get_invoice(conn, id))?
        .ok_or_else(|| AppError::User("发票不存在或已删除".to_string()))?;

    let db = state.db.clone();
    let pdfium = state.pdfium.clone();
    let pdfium_path = state.pdfium_path.clone();

    tauri::async_runtime::spawn_blocking(move || -> Result<Invoice, AppError> {
        let mut guard = pdfium
            .lock()
            .map_err(|_| AppError::Internal("PDF 引擎锁异常".to_string()))?;
        if guard.is_none() {
            if let Some(path) = pdfium_path.as_ref() {
                *guard = Some(bind_pdfium(path)?);
            }
        }
        let engine = guard
            .as_ref()
            .ok_or_else(|| AppError::User("未找到 PDFium 引擎，无法重新解析".to_string()))?;

        let extracted = pdf::extract_document(engine, Path::new(&invoice.file_path))?;
        let parsed = parser::parse(&extracted.text);
        drop(guard);

        let conn = db
            .lock()
            .map_err(|_| AppError::Internal("数据库锁异常".to_string()))?;
        db::update_trips(&conn, id, &parsed.trips)?;
        db::update_stay(
            &conn,
            id,
            parsed.nights,
            parsed.stay_unit.as_deref(),
            parsed.item_name.as_deref(),
        )?;
        db::get_invoice(&conn, id)?
            .ok_or_else(|| AppError::Internal("重新解析后无法读取发票".to_string()))
    })
    .await
    .map_err(|error| AppError::Internal(error.to_string()))?
}

#[tauri::command]
pub fn set_invoice_status(
    id: i64,
    status: String,
    state: State<'_, AppState>,
) -> Result<Invoice, AppError> {
    state.with_db(|conn| db::set_status(conn, id, &status))
}

#[tauri::command]
pub fn delete_invoice(id: i64, state: State<'_, AppState>) -> Result<(), AppError> {
    let deleted = state.with_db(|conn| db::delete_invoice(conn, id))?;
    let Some(invoice) = deleted else {
        return Ok(());
    };

    let file_path = PathBuf::from(&invoice.file_path);
    if file_path.starts_with(&state.invoices_dir) && file_path.is_file() {
        let _ = std::fs::remove_file(&file_path);
    }
    let preview_dir = state
        .previews_dir
        .join(&invoice.file_hash[..16.min(invoice.file_hash.len())]);
    if preview_dir.starts_with(&state.previews_dir) && preview_dir.is_dir() {
        let _ = std::fs::remove_dir_all(&preview_dir);
    }
    Ok(())
}

#[tauri::command]
pub fn get_preview(
    id: i64,
    page: usize,
    state: State<'_, AppState>,
) -> Result<String, AppError> {
    let invoice = state
        .with_db(|conn| db::get_invoice(conn, id))?
        .ok_or_else(|| AppError::User("发票不存在或已删除".to_string()))?;
    let path = invoice
        .previews
        .get(page)
        .ok_or_else(|| AppError::User("预览页码超出范围".to_string()))?;
    let bytes = std::fs::read(path).map_err(|_| {
        AppError::User("预览文件不存在，请点击“重新渲染预览”".to_string())
    })?;
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(format!("data:image/jpeg;base64,{encoded}"))
}

#[tauri::command]
pub async fn regenerate_previews(
    id: i64,
    state: State<'_, AppState>,
) -> Result<Invoice, AppError> {
    let db = state.db.clone();
    let pdfium = state.pdfium.clone();
    let pdfium_path = state.pdfium_path.clone();
    let previews_dir = state.previews_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let invoice = {
            let conn = db
                .lock()
                .map_err(|_| AppError::Internal("数据库锁异常".to_string()))?;
            db::get_invoice(&conn, id)?
                .ok_or_else(|| AppError::User("发票不存在或已删除".to_string()))?
        };

        let pdfium_path = pdfium_path
            .as_ref()
            .ok_or_else(|| AppError::User("未找到 PDFium 引擎，无法渲染预览".to_string()))?;
        let mut guard = pdfium
            .lock()
            .map_err(|_| AppError::Internal("PDF 引擎锁异常".to_string()))?;
        if guard.is_none() {
            *guard = Some(bind_pdfium(pdfium_path)?);
        }
        let engine = guard
            .as_ref()
            .ok_or_else(|| AppError::Internal("PDF 引擎未初始化".to_string()))?;

        let prefix = &invoice.file_hash[..16.min(invoice.file_hash.len())];
        let preview_dir = previews_dir.join(prefix);
        if preview_dir.exists() {
            std::fs::remove_dir_all(&preview_dir)?;
        }

        let outcome = match render_pages_to_jpeg(engine, std::path::Path::new(&invoice.file_path), &preview_dir) {
            Ok(outcome) => outcome,
            Err(error) => {
                drop(guard);
                if let Ok(conn) = db.lock() {
                    let _ = db::finalize_import(
                        &conn,
                        id,
                        &invoice.file_path,
                        0,
                        &[],
                        Some(&format!("JPG 预览生成失败：{error}")),
                    );
                }
                return Err(error);
            }
        };

        let previews = outcome
            .previews
            .iter()
            .map(|path| path.to_string_lossy().to_string())
            .collect::<Vec<_>>();
        let note = if outcome.errors.is_empty() {
            None
        } else {
            Some(format!("部分页面未能生成预览：{}", outcome.errors.join("；")))
        };

        drop(guard);

        let conn = db
            .lock()
            .map_err(|_| AppError::Internal("数据库锁异常".to_string()))?;
        db::finalize_import(
            &conn,
            id,
            &invoice.file_path,
            outcome.page_count,
            &previews,
            note.as_deref(),
        )?;

        db::get_invoice(&conn, id)?
            .ok_or_else(|| AppError::Internal("刷新预览后无法读取发票".to_string()))
    })
    .await
    .map_err(|error| AppError::Internal(error.to_string()))?
}

#[tauri::command]
pub fn open_invoice_file(
    id: i64,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let invoice = state
        .with_db(|conn| db::get_invoice(conn, id))?
        .ok_or_else(|| AppError::User("发票不存在或已删除".to_string()))?;
    app.opener()
        .open_path(invoice.file_path, None::<&str>)
        .map_err(|error| AppError::User(format!("无法打开 PDF：{error}")))
}

#[tauri::command]
pub fn reveal_invoice_file(
    id: i64,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let invoice = state
        .with_db(|conn| db::get_invoice(conn, id))?
        .ok_or_else(|| AppError::User("发票不存在或已删除".to_string()))?;
    app.opener()
        .reveal_item_in_dir(&invoice.file_path)
        .map_err(|error| AppError::User(format!("无法定位文件：{error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::NewInvoice;
    use crate::models::{InvoiceFilter, DOC_INVOICE};

    #[test]
    fn exports_all_jpgs_with_descriptive_names() {
        let temp = tempfile::tempdir().expect("temp dir");
        let conn = db::open(&temp.path().join("test.db")).expect("db");
        let previews_dir = temp.path().join("previews");
        std::fs::create_dir_all(&previews_dir).unwrap();
        let first = previews_dir.join("page-1.jpg");
        let second = previews_dir.join("page-2.jpg");
        std::fs::write(&first, [0xFF, 0xD8, 0x01]).unwrap();
        std::fs::write(&second, [0xFF, 0xD8, 0x02]).unwrap();

        let parsed = crate::parser::ParsedInvoice {
            invoice_number: Some("25347000000143912194".to_string()),
            invoice_date: Some("2025-08-14".to_string()),
            category: "打车".to_string(),
            document_type: DOC_INVOICE.to_string(),
            status: crate::models::STATUS_CONFIRMED.to_string(),
            ..Default::default()
        };
        let new = NewInvoice {
            file_name: "a.pdf",
            file_path: "a.pdf",
            file_hash: "hash-a",
            file_size: 10,
            source_path: "C:/a.pdf",
            dedup_key: "25347000000143912194",
            parsed: &parsed,
            raw_text: "",
        };
        let id = db::insert_invoice(&conn, &new).expect("insert");
        db::finalize_import(
            &conn,
            id,
            "a.pdf",
            2,
            &[
                first.to_string_lossy().to_string(),
                second.to_string_lossy().to_string(),
            ],
            None,
        )
        .expect("finalize");

        let db = Arc::new(Mutex::new(conn));
        let report = export_jpgs(&db, temp.path()).expect("export");
        assert_eq!(report.file_count, 2);
        assert_eq!(report.skipped, 0);
        assert!(report.folder.contains("发票JPG_"));

        let conn = db.lock().unwrap();
        let count = db::list_invoices(&conn, &InvoiceFilter::default())
            .unwrap()
            .len();
        drop(conn);
        assert_eq!(count, 1);

        let names = std::fs::read_dir(&report.folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        assert!(names.iter().any(|name| name.contains("2025-08-14_打车_25347000000143912194")
            && name.ends_with("p001.jpg")));
        assert!(names.iter().any(|name| name.ends_with("p002.jpg")));
    }
}
